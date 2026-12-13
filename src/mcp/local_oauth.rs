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
    // disables that flow. Return truthful discovery, not a second OAuth server.
    let (mut parts, body) = response.into_http().into_parts();
    let bytes = laravel::axum::body::to_bytes(body, 65536)
        .await
        .map_err(|_| laravel::abort(502))?;
    let mut value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|_| laravel::abort(502))?;
    value["client_id_metadata_document_supported"] = false.into();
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
pub async fn authenticate(token: String) -> Option<::mcp::Caller> {
    if !enabled() {
        return None;
    }
    let (id, scopes) = local_mcp::authenticate(&token, &resource()).await?;
    Some(::mcp::Caller::new(format!("roxi-local:{id}")).allow(scopes))
}
pub async fn principal(ability: &str) -> laravel::Result<crate::domains::identity::dto::mcp_principal::Principal> {
    laravel::abort_unless(enabled(), 404)?;
    let caller = ::mcp::caller().or_abort(401)?;
    laravel::abort_unless(caller.can(ability), 403)?;
    let id = caller
        .name()
        .strip_prefix("roxi-local:")
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v > 0)
        .or_abort(401)?;
    local_mcp::current(id, ability, &resource()).await
}
