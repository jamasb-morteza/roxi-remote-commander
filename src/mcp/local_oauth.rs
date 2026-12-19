//! Explicit test-only first-party authorization provider. Normal configure()
//! never registers these providers or routes, regardless of environment flags.
use crate::{
    config::mcp_oauth::McpOAuth,
    domains::identity::actions::local_mcp::{self, SCOPES},
    models::User,
};
use laravel::{
    foundation::ApplicationBuilder,
    http::{Next, Request, Response, middleware},
    prelude::*,
};
use laravel_rust_api_tokens::{Abilities, ApiTokensServiceProvider};
use laravel_rust_oauth::{Client, ClientKind, OAuthServiceProvider};
use serde_json::json;

laravel::db::migrations!(fn local_migrations = "database/local_mcp_oauth_migrations");

pub fn enabled() -> bool {
    enabled_in(&laravel::config())
}

pub fn enabled_in(config: &laravel::config::Config) -> bool {
    let oauth = config.section::<McpOAuth>();
    let testing_local = config.app.env.as_str() == "testing" && oauth.local_test_enabled && oauth.test_enabled;
    let prod_local = crate::config::alpha_web::production_operations_enabled_in(config);
    (testing_local || prod_local) && super::oauth_http::configured_resource_in(config).is_some()
}
pub fn resource() -> String {
    crate::mcp::oauth_http::configured_resource().unwrap_or_default()
}
pub fn configure(builder: ApplicationBuilder) -> ApplicationBuilder {
    builder
        .with_migrations(local_migrations())
        .with_providers(|providers| {
            providers.add(
                ApiTokensServiceProvider::new::<User>()
                    .prefix("roximcp")
                    .abilities(Abilities::new(SCOPES)),
            );
            providers.add(
                OAuthServiceProvider::new::<User>(resource)
                    .scopes(SCOPES)
                    .access_token_minutes(15)
                    .refresh_token_idle_days(7)
                    .grant_days(30)
                    // Keep in sync with fence_local_mcp_grant_admission migration.
                    .max_grants_per_holder(5),
            );
        })
        .with_routing(|routing, _| {
            routing
                .web(|route| {
                    route
                        .middleware(require_local_pilot)
                        .middleware(laravel::http::middleware::Throttle::per_minute(60).bucket("local-oauth-browser"))
                        .group(laravel_rust_oauth::routes)
                })
                .routes(|route| {
                    route
                        .post("/oauth/register", register_client)
                        .middleware(require_local_pilot)
                        .middleware(laravel::http::middleware::Throttle::per_minute(15).bucket("local-oauth-dcr"));
                    route
                        .middleware(require_local_pilot)
                        .middleware(laravel::http::middleware::Throttle::per_minute(120).bucket("local-oauth-protocol"))
                        .group(laravel_rust_oauth::client_routes)
                });
        })
}

fn valid_client_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 255 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}
#[middleware]
pub async fn require_local_pilot(request: Request, next: Next) -> laravel::Result<Response> {
    laravel::abort_unless(enabled(), 404)?;
    let resource = resource();
    let origin = resource.strip_suffix(super::oauth_http::PATH).or_abort(404)?;
    laravel::abort_unless(request.origin() == origin, 404)?;
    // Only explicitly registered public clients in the initial pilot. Do not
    // fetch a remote client metadata document or relax loopback redirect ports.
    if request.path() == "/oauth/authorize" && request.method() == laravel::axum::http::Method::GET {
        let fields: Vec<_> = form_urlencoded::parse(request.uri().query().unwrap_or_default().as_bytes())
            .into_owned()
            .collect();
        let unique = |key: &str| {
            let mut matching = fields.iter().filter(|(k, _)| k == key);
            let value = matching.next().map(|(_, v)| v.as_str());
            if matching.next().is_some() { None } else { value }
        };
        let id = unique("client_id").or_abort(400)?;
        let redirect = unique("redirect_uri").or_abort(400)?;
        laravel::abort_unless(
            unique("resource") == Some(resource.as_str()) && valid_client_id(id),
            400,
        )?;
        let client = Client::query()
            .filter(Client::client_id.eq(id))
            .first()
            .await?
            .or_abort(400)?;
        laravel::abort_unless(
            client.kind == ClientKind::Public && client.redirect_uris.0.iter().any(|v| v == redirect),
            400,
        )?;
    }
    if matches!(request.path(), "/oauth/token" | "/oauth/revoke") {
        laravel::abort_unless(!request.headers().contains_key("authorization"), 400)?;
        let body = request.content().map_or(&[][..], |b| b.as_ref());
        laravel::abort_unless(body.len() <= 32768, 413)?;
        let fields: Vec<_> = form_urlencoded::parse(body).into_owned().collect();
        let mut ids = fields.iter().filter(|(k, _)| k == "client_id");
        let id = ids.next().map(|(_, v)| v.as_str()).or_abort(400)?;
        laravel::abort_unless(ids.next().is_none() && valid_client_id(id), 400)?;
        let client = Client::query()
            .filter(Client::client_id.eq(id))
            .first()
            .await?
            .or_abort(400)?;
        laravel::abort_unless(client.kind == ClientKind::Public, 400)?;
    }
    let metadata = request.path() == "/.well-known/oauth-authorization-server";
    let browser_page =
        request.path().starts_with("/oauth/authorize") || request.path().starts_with("/oauth/connections");
    let mut response = next
        .run(request)
        .await
        .with_header("cache-control", "no-store")
        .with_header("pragma", "no-cache")
        .with_header("referrer-policy", "no-referrer");
    if browser_page {
        response = response
            .with_header("x-frame-options", "DENY")
            .with_header("content-security-policy", "frame-ancestors 'none'");
    }
    if !metadata || response.status().as_u16() != 200 {
        return Ok(response);
    }
    // The package advertises CIMD; our explicitly registered client pilot
    // disables that flow, while exposing a strict RFC 7591 public PKCE
    // registration endpoint (/oauth/register) for MCP clients.
    let (mut parts, body) = response.into_http().into_parts();
    let bytes = laravel::axum::body::to_bytes(body, 65536)
        .await
        .map_err(|_| laravel::abort(502))?;
    let mut value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| laravel::abort(502))?;
    value["client_id_metadata_document_supported"] = false.into();
    value["registration_endpoint"] = format!("{origin}/oauth/register").into();
    value["token_endpoint_auth_methods_supported"] = serde_json::json!(["none"]);
    value["revocation_endpoint_auth_methods_supported"] = serde_json::json!(["none"]);
    parts.headers.remove("content-length");
    parts.headers.insert(
        "cache-control",
        laravel::axum::http::HeaderValue::from_static("no-store"),
    );
    Ok(Response::from_http(laravel::axum::http::Response::from_parts(
        parts,
        laravel::axum::body::Body::from(serde_json::to_vec(&value).map_err(|_| laravel::abort(500))?),
    )))
}

fn valid_dcr_redirect(redirect: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(redirect) else {
        return false;
    };
    let scheme_ok = url.scheme() == "https"
        || (url.scheme() == "http" && url.host_str() == Some("127.0.0.1") && url.port().is_some());
    scheme_ok
        && url.host_str().is_some()
        && url.as_str() == redirect
        && redirect.len() <= 2048
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.query().is_none()
        && !redirect.contains('*')
        && !url.path().eq("/")
}

fn parse_dcr_payload(request: &Request) -> laravel::Result<(String, Vec<String>)> {
    let body = request.content().map_or(&[][..], |b| b.as_ref());
    laravel::abort_if(body.is_empty(), 400)?;
    laravel::abort_if(body.len() > 8192, 413)?;

    let content_type = request
        .headers()
        .get(laravel::axum::http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    let (client_name, redirect_uris, auth_method, has_secret, grant_types) = if content_type == "application/json" {
        let val: serde_json::Value = serde_json::from_slice(body).map_err(|_| laravel::abort(400))?;
        let obj = val.as_object().ok_or_else(|| laravel::abort(400))?;
        let name = obj
            .get("client_name")
            .and_then(|v| v.as_str())
            .unwrap_or("MCP Client")
            .trim()
            .to_string();
        let redirects: Vec<String> = obj
            .get("redirect_uris")
            .and_then(|v| v.as_array())
            .ok_or_else(|| laravel::abort(400))?
            .iter()
            .map(|item| item.as_str().map(str::to_string).ok_or_else(|| laravel::abort(400)))
            .collect::<laravel::Result<Vec<_>>>()?;
        let method = obj
            .get("token_endpoint_auth_method")
            .and_then(|v| v.as_str())
            .map(str::to_string);
        let secret = obj.contains_key("client_secret");
        let grants: Option<Vec<String>> = obj
            .get("grant_types")
            .map(|v| {
                v.as_array().ok_or_else(|| laravel::abort(400)).and_then(|arr| {
                    arr.iter()
                        .map(|g| g.as_str().map(str::to_string).ok_or_else(|| laravel::abort(400)))
                        .collect::<laravel::Result<Vec<_>>>()
                })
            })
            .transpose()?;
        (name, redirects, method, secret, grants)
    } else {
        let fields: Vec<(String, String)> = form_urlencoded::parse(body).into_owned().collect();
        let name = fields
            .iter()
            .find(|(k, _)| k == "client_name")
            .map(|(_, v)| v.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "MCP Client".to_string());
        let mut redirects: Vec<String> = fields
            .iter()
            .filter(|(k, _)| k == "redirect_uris[]" || k == "redirect_uris")
            .map(|(_, v)| v.clone())
            .collect();
        if redirects.len() == 1 && redirects[0].starts_with('[') {
            if let Ok(parsed) = serde_json::from_str::<Vec<String>>(&redirects[0]) {
                redirects = parsed;
            }
        }
        let method = fields
            .iter()
            .find(|(k, _)| k == "token_endpoint_auth_method")
            .map(|(_, v)| v.clone());
        let secret = fields.iter().any(|(k, _)| k == "client_secret");
        let grants_vec: Vec<String> = fields
            .iter()
            .filter(|(k, _)| k == "grant_types[]" || k == "grant_types")
            .map(|(_, v)| v.clone())
            .collect();
        let grants = if grants_vec.is_empty() { None } else { Some(grants_vec) };
        (name, redirects, method, secret, grants)
    };

    laravel::abort_if(has_secret, 400)?;
    if let Some(ref m) = auth_method {
        laravel::abort_unless(m == "none", 400)?;
    }
    if let Some(ref grants) = grant_types {
        laravel::abort_if(grants.is_empty(), 400)?;
        for g in grants {
            laravel::abort_unless(matches!(g.as_str(), "authorization_code" | "refresh_token"), 400)?;
        }
    }

    laravel::abort_unless(
        !client_name.is_empty()
            && client_name.len() <= 100
            && !client_name.chars().any(char::is_control)
            && (1..=8).contains(&redirect_uris.len()),
        400,
    )?;

    let mut seen = std::collections::BTreeSet::new();
    for r in &redirect_uris {
        laravel::abort_unless(valid_dcr_redirect(r) && seen.insert(r.as_str()), 400)?;
    }

    Ok((client_name, redirect_uris))
}

async fn register_client(request: Request) -> laravel::Result<Response> {
    let (client_name, redirect_uris) = parse_dcr_payload(&request)?;
    let registered = Client::public(&client_name, redirect_uris.iter().cloned())
        .await
        .map_err(|_| laravel::abort(400))?;
    let client_id = registered.client.client_id;
    laravel::abort_unless(valid_client_id(&client_id), 500)?;

    let payload = json!({
        "client_id": client_id,
        "client_name": client_name,
        "redirect_uris": redirect_uris,
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });

    let mut response =
        Response::new(serde_json::to_string(&payload).map_err(|_| laravel::abort(500))?).with_status(201);
    response = response
        .with_header("content-type", "application/json")
        .with_header("cache-control", "no-store")
        .with_header("pragma", "no-cache");
    Ok(response)
}
pub async fn authenticate(token: String) -> Option<::mcp::Caller> {
    if !enabled() {
        return None;
    }
    let (id, scopes) = local_mcp::authenticate(&token, &resource()).await?;
    Some(::mcp::Caller::new(format!("roxi-local:{id}")).allow(scopes))
}
pub async fn principal(ability: &str) -> laravel::Result<crate::domains::identity::dto::mcp_principal::Principal> {
    principals(ability).await?.into_iter().next().or_abort(401)
}
pub async fn principals(
    ability: &str,
) -> laravel::Result<Vec<crate::domains::identity::dto::mcp_principal::Principal>> {
    laravel::abort_unless(enabled(), 404)?;
    let caller = ::mcp::caller().or_abort(401)?;
    laravel::abort_unless(caller.can(ability), 403)?;
    let id = caller
        .name()
        .strip_prefix("roxi-local:")
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v > 0)
        .or_abort(401)?;
    local_mcp::current_all(id, ability, &resource()).await
}
