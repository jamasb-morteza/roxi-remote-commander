use laravel::foundation::ApplicationBuilder;
use laravel::{Application, inertia, model};

use crate::http::middleware::{HandleInertiaRequests, example_middleware};
use crate::models::User;
use crate::routes;

laravel::db::migrations!(fn migrations = "database/migrations");

pub fn configure() -> ApplicationBuilder {
    let builder = Application::configure()
        .with_migrations(migrations())
        .with_schema(laravel::db::schema!("database/schema"))
        .with_auth(|auth, _| {
            auth.session::<model::Users<User>>();
        })
        .with_routing(|routing, _| {
            routing
                .web(routes::web::routes)
                .api(routes::api::routes)
                .channels(routes::channels::routes)
                .health("/up");
        })
        .with_middleware(|middleware, config| {
            let alpha = config.section::<crate::config::alpha_web::AlphaWeb>();
            if let Some(proxy) = crate::config::alpha_web::trusted_proxy(alpha.trusted_proxy.as_deref()) {
                middleware.trust_proxies([proxy]);
            }
            if let Some(host) = &alpha.trusted_host {
                middleware.trust_hosts([host.clone()]);
            }
            #[cfg(feature = "mcp-for-laravel-rust")]
            middleware.append(crate::mcp::oauth_http::project_oauth_resource);
            middleware.web(|web| {
                web.append(inertia::middleware(HandleInertiaRequests))
                    .append(example_middleware);
            });
        });

    #[cfg(feature = "mcp-for-laravel-rust")]
    let builder = builder
        .with_envs([("MCP_HTTP", "false"), ("MCP_ALLOW_WRITES", "false")])
        .with_providers(|providers| {
            providers.add(::mcp::McpServiceProvider);
            providers.add(crate::mcp::provider::RoxiMcpServiceProvider);
        });

    builder
}

pub fn create() -> Application {
    configure().create()
}
