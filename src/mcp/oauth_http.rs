//! Restrict the isolated OAuth resource to its exact HTTPS origin and endpoint.
//! The package still owns MCP transport, protocol, authentication and tool dispatch.
use crate::{config::mcp_oauth::McpOAuth, domains::identity::services::oauth_introspection::ABILITIES};
use laravel::http::{Next, Request, Response, middleware};
use serde_json::{Value, json};

pub const PATH: &str = "/api/mcp/projects";
const METADATA: &str = "/.well-known/oauth-protected-resource";

pub(crate) fn configured_resource() -> Option<String> {
    configured_resource_in(&laravel::config())
}

pub(crate) fn configured_resource_in(config: &laravel::config::Config) -> Option<String> {
    let mcp = config.section::<::mcp::McpConfig>();
    let oauth = config.section::<McpOAuth>();
    let resource = oauth.resource.as_ref()?;
    let parsed = reqwest::Url::parse(resource).ok()?;
    let issuer = oauth.issuer.as_ref()?;
    let issuer_url = reqwest::Url::parse(issuer).ok()?;
    let testing_oauth = config.app.env.as_str() == "testing" && oauth.test_enabled;
    let prod_local = crate::config::alpha_web::production_operations_enabled_in(config);
    let local_mode = (testing_oauth && oauth.local_test_enabled) || prod_local;

    if !(testing_oauth || prod_local)
        || mcp.http != Some(true)
        || mcp.token.as_deref().is_some_and(|s| !s.is_empty())
        || mcp.tokens.as_deref().is_some_and(|s| !s.is_empty())
        || mcp.path != "/mcp"
        || mcp.authorization_servers.as_deref() != oauth.issuer.as_deref()
        || issuer_url.scheme() != "https"
        || issuer_url.host_str().is_none()
        || !issuer_url.username().is_empty()
        || issuer_url.password().is_some()
        || issuer_url.query().is_some()
        || issuer_url.fragment().is_some()
        || issuer.ends_with('/')
        || (local_mode && issuer.as_str() != config.app.url.trim_end_matches('/'))
        || parsed.host_str().is_none()
        || parsed.as_str() != resource
        || parsed.scheme() != "https"
        || parsed.path() != PATH
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
        || resource != &format!("{}{PATH}", config.app.url.trim_end_matches('/'))
    {
        return None;
    }
    Some(resource.clone())
}
fn supported_abilities() -> Vec<&'static str> {
    #[cfg(feature = "local-mcp-oauth")]
    if crate::mcp::local_oauth::enabled() {
        return crate::domains::identity::actions::local_mcp::SCOPES
            .iter()
            .map(|a| a.name())
            .collect();
    }
    ABILITIES.to_vec()
}
pub(crate) fn scopes(ability: &str) -> Vec<&str> {
    if ability == "projects.read" {
        vec!["projects.read"]
    } else {
        vec!["projects.read", ability]
    }
}
pub(crate) fn tool_metadata(ability: &str) -> Value {
    json!({"securitySchemes":[{"type":"oauth2","scopes":scopes(ability)}]})
}
pub(crate) fn invalid_token_reply(ability: &str) -> Option<::mcp::Reply> {
    let resource = configured_resource()?;
    let origin = resource.strip_suffix(PATH)?;
    // All dynamic data is operator configuration validated as an exact URL.
    // Scope values originate only from the fixed registered tool abilities.
    if !supported_abilities().contains(&ability) || origin.contains(['"', '\\']) {
        return None;
    }
    let scope = scopes(ability).join(" ");
    let challenge = format!(
        "Bearer error=\"invalid_token\", error_description=\"Authorization is no longer valid\", resource_metadata=\"{origin}{METADATA}{PATH}\", scope=\"{scope}\""
    );
    Some(
        ::mcp::Reply::error("Authorization is no longer valid. Reconnect the authorized account.")
            .with_meta(json!({"mcp/www_authenticate":[challenge]})),
    )
}

#[middleware]
pub async fn project_oauth_resource(request: Request, next: Next) -> Response {
    if !crate::mcp::tools::oauth::selected() {
        return next.run(request).await;
    }
    let path = request.path();
    let config = laravel::config();
    let configured_path = format!("/api/{}", config.section::<::mcp::McpConfig>().path.trim_matches('/'));

    if !(path == "/api/mcp"
        || path.starts_with("/api/mcp/")
        || path == configured_path
        || path.starts_with(&format!("{configured_path}/"))
        || path == METADATA
        || path.starts_with(&format!("{METADATA}/")))
    {
        return next.run(request).await;
    }
    let Some(resource) = configured_resource() else {
        return Response::new("").with_status(404);
    };
    let origin = resource.strip_suffix(PATH).expect("canonical resource");
    // Prevent an audience-bound project token from reaching the package's
    // implicit all-tools endpoint or a forged metadata origin.
    if request.origin() != origin {
        return Response::new("").with_status(404);
    }
    if request.method() == laravel::axum::http::Method::GET && (path == METADATA || path == format!("{METADATA}{PATH}"))
    {
        let config = laravel::config();
        let oauth = config.section::<McpOAuth>();
        return Response::new(laravel::http::Json(json!({
            "resource":resource,"authorization_servers":[oauth.issuer],"bearer_methods_supported":["header"],
            "scopes_supported":supported_abilities()
        })))
        .with_header("cache-control", "no-store");
    }
    if path != PATH {
        return Response::new("").with_status(404);
    }
    let response = next.run(request).await;
    // The pinned package serializes native tool metadata under _meta. Mirror
    // only its own securitySchemes descriptor for legacy JSON clients. SSE
    // keeps the native _meta representation; never interpret tool output.
    if response.status().as_u16() != 200
        || !response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("application/json"))
    {
        return response;
    }
    let (mut parts, body) = response.into_http().into_parts();
    let Ok(bytes) = laravel::axum::body::to_bytes(body, 2 * 1024 * 1024).await else {
        return Response::new("").with_status(502);
    };
    let mut value = serde_json::from_slice::<Value>(&bytes).ok();
    let mut changed = false;
    if let Some(tools) = value
        .as_mut()
        .and_then(|v| v.get_mut("result"))
        .and_then(|v| v.get_mut("tools"))
        .and_then(Value::as_array_mut)
    {
        for tool in tools {
            if let Some(schemes) = tool.get("_meta").and_then(|m| m.get("securitySchemes")).cloned() {
                tool["securitySchemes"] = schemes;
                changed = true;
            }
        }
    }
    let bytes = if changed {
        parts.headers.remove("content-length");
        parts.headers.remove("etag");
        serde_json::to_vec(&value.expect("modified JSON"))
            .expect("serialize JSON")
            .into()
    } else {
        bytes
    };
    parts.headers.insert(
        "cache-control",
        laravel::axum::http::HeaderValue::from_static("no-store"),
    );
    Response::from_http(laravel::axum::http::Response::from_parts(
        parts,
        laravel::axum::body::Body::from(bytes),
    ))
}
