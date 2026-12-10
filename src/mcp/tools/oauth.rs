//! Explicit test-only OAuth resource-server integration. No production route.
use crate::{
    config::mcp_oauth::McpOAuth,
    domains::identity::{actions::mcp_oauth, dto::mcp_principal::Principal, services::oauth_introspection::Settings},
};
use laravel::prelude::*;

pub fn selected() -> bool {
    laravel::config().section::<McpOAuth>().test_enabled
}
fn settings() -> Option<Settings> {
    let config = laravel::config();
    let mcp = config.section::<::mcp::McpConfig>();
    let oauth = config.section::<McpOAuth>();
    if config.app.env.as_str() != "testing"
        || !oauth.test_enabled
        || mcp.http != Some(true)
        || mcp.token.as_deref().is_some_and(|s| !s.is_empty())
        || mcp.tokens.as_deref().is_some_and(|s| !s.is_empty())
        || mcp.path != "/mcp"
        || mcp.authorization_servers.as_deref() != oauth.issuer.as_deref()
        || oauth.resource.as_deref()
            != Some(format!("{}/api/mcp/projects", config.app.url.trim_end_matches('/')).as_str())
    {
        return None;
    }
    Settings::from_config(oauth, true)
}
pub async fn authenticate(token: String) -> Option<::mcp::Caller> {
    let settings = settings()?;
    let verified = settings.verify(&token).await?;
    let p = mcp_oauth::lookup(&settings.issuer, &verified.subject).await.ok()??;
    let scopes = verified
        .scopes
        .into_iter()
        .filter(|s| p.can_submit || !matches!(*s, "jobs.submit" | "jobs.cancel"));
    Some(::mcp::Caller::new(format!("roxi-oauth:{}:{}", p.id, verified.expires_at)).allow(scopes))
}
pub async fn principal(ability: &str) -> laravel::Result<Principal> {
    let settings = settings().or_abort(404)?;
    let caller = ::mcp::caller().or_abort(401)?;
    laravel::abort_unless(caller.can(ability), 403)?;
    let (id, expiry) = caller
        .name()
        .strip_prefix("roxi-oauth:")
        .and_then(|s| s.split_once(':'))
        .or_abort(401)?;
    let expiry = expiry.parse::<i64>().map_err(|_| laravel::abort(401))?;
    let p = mcp_oauth::current(&settings.issuer, id, expiry).await?;
    laravel::abort_unless(!matches!(ability, "jobs.submit" | "jobs.cancel") || p.can_submit, 403)?;
    Ok(p)
}
