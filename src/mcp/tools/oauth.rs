//! Explicit test-only OAuth resource-server integration. No production route.
use crate::{
    config::mcp_oauth::McpOAuth,
    domains::identity::{actions::mcp_oauth, dto::mcp_principal::Principal, services::oauth_introspection::Settings},
};
use laravel::prelude::*;

pub fn selected() -> bool {
    let config = laravel::config();
    (config.app.env.as_str() == "testing" && config.section::<McpOAuth>().test_enabled)
        || crate::config::alpha_web::production_operations_enabled_in(&config)
}
fn settings() -> Option<Settings> {
    let config = laravel::config();
    crate::mcp::oauth_http::configured_resource()?;
    let oauth = config.section::<McpOAuth>();
    Settings::from_config(oauth, true)
}
pub async fn authenticate(token: String) -> Option<::mcp::Caller> {
    #[cfg(feature = "local-mcp-oauth")]
    if laravel::config().section::<McpOAuth>().local_test_enabled
        || crate::config::alpha_web::production_operations_enabled()
    {
        return crate::mcp::local_oauth::authenticate(token).await;
    }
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
    principals(ability).await?.into_iter().next().or_abort(401)
}
pub async fn principals(ability: &str) -> laravel::Result<Vec<Principal>> {
    #[cfg(feature = "local-mcp-oauth")]
    if laravel::config().section::<McpOAuth>().local_test_enabled
        || crate::config::alpha_web::production_operations_enabled()
    {
        return crate::mcp::local_oauth::principals(ability).await;
    }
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
    Ok(vec![p])
}
