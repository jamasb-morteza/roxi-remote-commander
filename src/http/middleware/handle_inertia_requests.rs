use laravel::inertia::{self, Props, props};
use laravel::prelude::*;

pub struct HandleInertiaRequests;

impl inertia::Middleware for HandleInertiaRequests {
    async fn share(&self, request: &Request) -> laravel::Result<Props> {
        #[cfg(feature = "local-mcp-oauth")]
        let local_mcp_organizations = if crate::mcp::local_oauth::enabled() && request.path().starts_with("/oauth/") {
            if let Some(user) = request.user::<crate::models::User>().await? {
                crate::domains::identity::actions::local_mcp::bindings(user.id).await?
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        #[cfg(feature = "local-mcp-oauth")]
        let local_mcp_organization = local_mcp_organizations.first();
        #[cfg(not(feature = "local-mcp-oauth"))]
        let local_mcp_organizations: Vec<String> = Vec::new();
        #[cfg(not(feature = "local-mcp-oauth"))]
        let local_mcp_organization: Option<String> = None;
        Ok(props! {
            name => laravel::config().app.name.clone(),
            localMcpOrganization => local_mcp_organization,
            localMcpOrganizations => local_mcp_organizations,
            status => request.session().ok().and_then(|session| session.get::<String>("status")),
        })
    }

    fn configure(&self, config: inertia::Config) -> inertia::Config {
        config.encrypt_history(true)
    }

    fn error_page(&self) -> Option<&str> {
        Some("Error")
    }
}
