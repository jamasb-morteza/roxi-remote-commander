//! The server over HTTP: one endpoint that answers `POST`, as the protocol's Streamable HTTP
//! transport describes it.

use std::net::IpAddr;
use std::time::Duration;

use laravel::config::Section;
use laravel::http::{Request, Response, Streamed};
use laravel::prelude::IntoResponse;
use serde_json::{Value, json};

use crate::caller::Caller;
use crate::config::McpConfig;
use crate::endpoint::{self, Endpoint};
use crate::protocol::{
    self, Era, HEADER_MISMATCH, METHOD_NOT_FOUND, VERSION_KEY, failure, failure_with,
};
use crate::server::{Exchange, Server};

/// How often a line that means nothing is written to a stream that is otherwise silent, so
/// that proxies in between don't close it.
const KEEP_ALIVE: Duration = Duration::from_secs(15);

/// Why a request isn't answered.
enum Refused {
    /// As if there were no endpoint: nothing tells that there is one.
    Hidden,
    /// A page of another site asked.
    Origin,
    /// No token, or one that isn't known, where clients are told how to get one: where the
    /// document about it is, and which scopes to ask for.
    Unauthorized(String, String),
    /// A token that is known, but may not use this endpoint.
    Forbidden(String, String),
}

impl Refused {
    fn into_response(self) -> Response {
        match self {
            Self::Hidden => Response::new("").with_status(404),
            Self::Origin => answered(
                403,
                &failure(Value::Null, -32600, "The request comes from a page that may not call this server."),
            ),
            Self::Unauthorized(metadata, scopes) => {
                let scope = match scopes.is_empty() {
                    true => String::new(),
                    false => format!(r#", scope="{scopes}""#),
                };
                Response::new("").with_status(401).with_header(
                    "www-authenticate",
                    format!(r#"Bearer resource_metadata="{metadata}"{scope}"#),
                )
            }
            Self::Forbidden(metadata, scope) => Response::new("").with_status(403).with_header(
                "www-authenticate",
                format!(r#"Bearer error="insufficient_scope", scope="{scope}", resource_metadata="{metadata}""#),
            ),
        }
    }
}

fn answered(status: u16, answer: &Value) -> Response {
    Response::new(answer.to_string())
        .with_status(status)
        .with_header("content-type", "application/json")
        .with_header("cache-control", "no-store")
}

/// The authorization servers the configuration names.
fn authorization_servers(config: &McpConfig) -> Vec<String> {
    config
        .authorization_servers
        .as_deref()
        .unwrap_or_default()
        .split(',')
        .map(|server| server.trim().trim_end_matches('/').to_owned())
        .filter(|server| !server.is_empty())
        .collect()
}

/// Where the document that tells clients how to get a token is, for the endpoint asked for.
fn metadata_url(request: &Request) -> String {
    format!(
        "{}/.well-known/oauth-protected-resource{}",
        request.origin(),
        request.path()
    )
}

/// Decides who is asking, and whether they are answered at all.
async fn admitted(
    config: &McpConfig,
    request: &Request,
    endpoint: &Endpoint,
) -> Result<Caller, Refused> {
    // A page in a browser can make the browser send requests here, also to a server that only
    // the developer's machine reaches. The browser names the page, though.
    if let Some(origin) = request.header("origin")
        && !is_allowed_origin(
            origin,
            &request.origin(),
            config.origins.as_deref().unwrap_or_default(),
        )
    {
        tracing::warn!(target: "mcp", origin, "refused: a page of another site asked");
        return Err(Refused::Origin);
    }
    let from_allowed = config
        .allow
        .as_deref()
        .is_none_or(|allowed| is_within(request.ip(), allowed));
    let offers_tokens = !authorization_servers(config).is_empty();
    let refused = || match offers_tokens {
        true => Refused::Unauthorized(
            metadata_url(request),
            config
                .scopes
                .as_deref()
                .unwrap_or_default()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" "),
        ),
        false => Refused::Hidden,
    };

    let configured = crate::caller::configured(config.token.as_deref(), config.tokens.as_deref());
    let caller = match request.bearer_token() {
        Some(presented) if from_allowed => crate::caller::of(presented, &configured).await,
        _ => None,
    };
    let Some(caller) = caller else {
        tracing::warn!(target: "mcp", ip = %request.ip(), from_allowed, "refused");
        return Err(refused());
    };

    match endpoint.required_ability() {
        Some(ability) if !caller.can(ability) => {
            tracing::warn!(target: "mcp", caller = caller.name(), endpoint = endpoint.name(), "refused: the caller may not use this endpoint");
            Err(match offers_tokens {
                true => Refused::Forbidden(metadata_url(request), ability.to_owned()),
                false => Refused::Hidden,
            })
        }
        _ => Ok(caller),
    }
}

/// Whether a page may call the server from a browser: the application's own pages, and those
/// of the origins that are listed.
fn is_allowed_origin(origin: &str, own: &str, listed: &str) -> bool {
    let origin = origin.trim_end_matches('/');

    origin.eq_ignore_ascii_case(own.trim_end_matches('/'))
        || listed
            .split(',')
            .map(|allowed| allowed.trim().trim_end_matches('/'))
            .any(|allowed| !allowed.is_empty() && allowed.eq_ignore_ascii_case(origin))
}

/// A header's value as it was meant: values that aren't plain text are sent as
/// `=?base64?...?=`.
fn header_value(value: &str) -> String {
    value
        .strip_prefix("=?base64?")
        .and_then(|rest| rest.strip_suffix("?="))
        .and_then(protocol::decoded)
        .unwrap_or_else(|| value.to_owned())
}

/// Checks that a request of the stateless revision says in its headers what it says in its
/// body, which is what lets proxies route and limit it without reading the body.
fn check_headers(request: &Request, message: &Value) -> Result<(), String> {
    let params = &message["params"];
    let said = |header: &str| request.header(header).map(header_value);
    let method = message["method"].as_str().unwrap_or_default();
    let name = match method {
        "tools/call" | "prompts/get" => params["name"].as_str(),
        "resources/read" => params["uri"].as_str(),
        _ => None,
    };

    let expected = [
        (
            "mcp-protocol-version",
            params["_meta"][VERSION_KEY].as_str(),
        ),
        ("mcp-method", Some(method)),
        ("mcp-name", name),
    ];
    for (header, body) in expected {
        let Some(body) = body else {
            continue;
        };
        match said(header) {
            None => return Err(format!("Header mismatch: the `{header}` header is missing")),
            Some(value) if value != body => {
                return Err(format!(
                    "Header mismatch: `{header}` header value '{value}' does not match body value '{body}'"
                ));
            }
            Some(_) => {}
        }
    }

    Ok(())
}

/// `POST <path>`: answers one message.
pub async fn handle(config: Section<McpConfig>, request: Request) -> Response {
    let Some(endpoint) = endpoint::asked_for(&request, &config) else {
        return Refused::Hidden.into_response();
    };
    let caller = match admitted(&config, &request, &endpoint).await {
        Ok(caller) => caller,
        Err(refused) => return refused.into_response(),
    };
    let Ok(message) = request.json::<Value>() else {
        return answered(
            400,
            &failure(Value::Null, -32700, "The message isn't JSON."),
        );
    };
    let server = endpoint.server(&config);
    let id = message.get("id").cloned().filter(|id| !id.is_null());

    // What every request of the stateless revision has to get right before it is looked at.
    if let (Some(id), Some(method)) = (&id, message["method"].as_str()) {
        match protocol::era_of(&message["params"]) {
            Err((code, problem, data)) => {
                return answered(400, &failure_with(id.clone(), code, &problem, data));
            }
            Ok(Era::Modern) => {
                if let Err(problem) = check_headers(&request, &message) {
                    return answered(400, &failure(id.clone(), HEADER_MISMATCH, &problem));
                }
                if !Server::knows(method) {
                    let problem = format!("The method `{method}` isn't supported.");
                    return answered(404, &failure(id.clone(), METHOD_NOT_FOUND, &problem));
                }
            }
            Ok(Era::Legacy) => {
                let version = request.header("mcp-protocol-version");
                if version.is_some_and(|version| !protocol::supported().contains(&version)) {
                    let problem = "The `MCP-Protocol-Version` header names a revision the server doesn't speak.";
                    return answered(400, &failure(id.clone(), -32600, problem));
                }
            }
        }
    }

    let streams = (message["method"] == "subscriptions/listen"
        || !message["params"]["_meta"]["progressToken"].is_null())
        && request
            .header("accept")
            .is_some_and(|accept| accept.contains("text/event-stream"));
    if streams && id.is_some() {
        return stream(server, message, Exchange::from(caller));
    }

    match server.answer_for(message, &Exchange::from(caller)).await {
        Some(answer) => {
            let status = match answer["error"]["code"].as_i64() {
                Some(protocol::MISSING_CAPABILITY | protocol::UNSUPPORTED_VERSION) => 400,
                _ => 200,
            };
            answered(status, &answer)
        }
        None => Response::new("").with_status(202),
    }
}

/// Answers on a stream: what the server has to say while it works, then the answer.
fn stream(server: Server, message: Value, exchange: Exchange) -> Response {
    let (exchange, mut notifications) = exchange.streaming();
    let context = laravel::context::Context::current();

    let streamed = Streamed::channel(async move |sender| {
        let event = |message: &Value| format!("data: {message}\n\n");
        let work = async {
            let answering = server.answer_for(message, &exchange);
            tokio::pin!(answering);
            let mut silence = tokio::time::interval(KEEP_ALIVE);
            silence.tick().await;

            let answer = loop {
                let written = tokio::select! {
                    answer = &mut answering => break answer,
                    Some(notification) = notifications.recv() => sender.send(event(&notification)).await,
                    _ = silence.tick() => sender.send(": waiting\n\n").await,
                };
                // The client hung up: that is how it cancels over HTTP.
                if written.is_err() {
                    exchange.cancel();
                    return;
                }
            };
            // What was said just before the answer still comes before it.
            while let Ok(notification) = notifications.try_recv() {
                let _ = sender.send(event(&notification)).await;
            }
            if let Some(answer) = answer {
                let _ = sender.send(event(&answer)).await;
            }
        };
        match context {
            Some(context) => context.scope(work).await,
            None => work.await,
        }

        Ok(())
    })
    .content_type("text/event-stream");

    streamed
        .into_response()
        .with_header("cache-control", "no-store")
}

/// `GET` and `DELETE <path>`: clients of earlier revisions ask this way for a stream of their
/// own, or to end a session. The server has neither.
pub async fn unsupported(config: Section<McpConfig>, request: Request) -> Response {
    let Some(endpoint) = endpoint::asked_for(&request, &config) else {
        return Refused::Hidden.into_response();
    };
    match admitted(&config, &request, &endpoint).await {
        Ok(_) => Response::new("")
            .with_status(405)
            .with_header("allow", "POST"),
        Err(refused) => refused.into_response(),
    }
}

/// `GET /.well-known/oauth-protected-resource/...`: tells clients which authorization servers
/// issue tokens for an endpoint, as RFC 9728 describes it.
pub async fn metadata(config: Section<McpConfig>, request: Request) -> Response {
    let servers = authorization_servers(&config);
    let resource = request
        .path()
        .strip_prefix("/.well-known/oauth-protected-resource")
        .unwrap_or_default();
    // Without a path, the document is for the application's first endpoint.
    let resource = if resource.is_empty() {
        endpoint::default_path(&config)
    } else {
        resource.to_owned()
    };
    if servers.is_empty() || !endpoint::is_served_at(&resource, &config) {
        return Refused::Hidden.into_response();
    }

    let mut document = json!({
        "resource": format!("{}{resource}", request.origin()),
        "authorization_servers": servers,
        "bearer_methods_supported": ["header"],
    });
    let scopes: Vec<&str> = config
        .scopes
        .as_deref()
        .unwrap_or_default()
        .split_whitespace()
        .collect();
    if !scopes.is_empty() {
        document["scopes_supported"] = json!(scopes);
    }

    Response::new(document.to_string())
        .with_header("content-type", "application/json")
        .with_header("cache-control", "max-age=3600")
        .with_header("access-control-allow-origin", "*")
}

/// Whether an address is one of the addresses or in one of the networks of a list. An entry
/// that can't be read allows nobody.
fn is_within(ip: IpAddr, allowed: &str) -> bool {
    allowed
        .split(',')
        .map(str::trim)
        .filter(|entry| !entry.is_empty())
        .any(|entry| {
            let (network, prefix) = match entry.split_once('/') {
                Some((network, prefix)) => (network, prefix.parse::<u32>().ok()),
                None => (entry, Some(128)),
            };
            let (Ok(network), Some(prefix)) = (network.parse::<IpAddr>(), prefix) else {
                return false;
            };

            match (ip, network) {
                (IpAddr::V4(ip), IpAddr::V4(network)) => {
                    let prefix = prefix.min(32);
                    let mask = if prefix == 0 {
                        0
                    } else {
                        u32::MAX << (32 - prefix)
                    };
                    u32::from(ip) & mask == u32::from(network) & mask
                }
                (IpAddr::V6(ip), IpAddr::V6(network)) => {
                    let prefix = prefix.min(128);
                    let mask = if prefix == 0 {
                        0
                    } else {
                        u128::MAX << (128 - prefix)
                    };
                    u128::from(ip) & mask == u128::from(network) & mask
                }
                _ => false,
            }
        })
}

#[cfg(test)]
mod tests {
    use super::is_within;

    #[test]
    fn addresses_are_matched_against_addresses_and_networks() {
        let ip = |text: &str| text.parse().expect("an address");

        assert!(is_within(ip("203.0.113.7"), "198.51.100.1, 203.0.113.7"));
        assert!(is_within(ip("10.1.2.3"), "10.0.0.0/8"));
        assert!(!is_within(ip("11.1.2.3"), "10.0.0.0/8"));
        assert!(is_within(ip("2001:db8::1"), "2001:db8::/32"));
        assert!(!is_within(ip("203.0.113.7"), "2001:db8::/32"));
        assert!(!is_within(ip("203.0.113.7"), "nonsense, 203.0.113.0/x"));
        assert!(!is_within(ip("203.0.113.7"), ""));
    }
}
