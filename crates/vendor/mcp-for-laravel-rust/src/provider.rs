use laravel::config::{Config, Env};
use laravel::container::Registrar;
use laravel::foundation::ServiceProvider;

use crate::config::{McpConfig, SHORTEST_TOKEN};

/// Registers the `mcp:*` commands, and with a token set, the HTTP endpoint.
///
/// ```no_run
/// use laravel::Application;
///
/// Application::configure().with_providers(|providers| {
///     providers.add(mcp::McpServiceProvider);
/// });
/// ```
pub struct McpServiceProvider;

impl ServiceProvider for McpServiceProvider {
    fn config(&self, config: &mut Config, env: &Env) {
        config.discover(env!("CARGO_CRATE_NAME"), env);
    }

    fn register(&self, app: &mut Registrar) {
        app.discover(env!("CARGO_CRATE_NAME"));
        crate::skill("mcp", include_str!("../skills/mcp/SKILL.md"));

        let config = app.config().section::<McpConfig>().clone();
        let token = config.token.as_deref().unwrap_or_default().trim().len();
        if (1..SHORTEST_TOKEN).contains(&token) {
            tracing::warn!(
                target: "mcp",
                "MCP_TOKEN is shorter than {SHORTEST_TOKEN} characters, which can be guessed. It opens nothing."
            );
        }

        // There is an HTTP endpoint as soon as somebody could be let in: by a token of the
        // configuration, or by tokens the application checks itself.
        let has_tokens =
            !crate::caller::configured(config.token.as_deref(), config.tokens.as_deref())
                .is_empty();
        let has_servers = config
            .authorization_servers
            .as_deref()
            .is_some_and(|servers| !servers.trim().is_empty());
        if !config.http.unwrap_or(has_tokens || has_servers) {
            return;
        }

        let path = format!("/{}", config.path.trim_matches('/'));
        let named = format!("{path}/{{endpoint}}");
        app.routing().api(move |route| {
            for path in [path.as_str(), named.as_str()] {
                route.post(path, crate::http::handle);
                route.get(path, crate::http::unsupported);
                route.delete(path, crate::http::unsupported);
            }
        });
        if has_servers {
            app.routing().web(|route| {
                route
                    .without_middleware::<laravel::session::StartSession>()
                    .without_middleware::<laravel::http::middleware::PreventRequestForgery>()
                    .group(|route| {
                        route.get(
                            "/.well-known/oauth-protected-resource",
                            crate::http::metadata,
                        );
                        route.get(
                            "/.well-known/oauth-protected-resource/{*resource}",
                            crate::http::metadata,
                        );
                    });
            });
        }
    }
}
