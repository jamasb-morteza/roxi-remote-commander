use crate::models::User;
use laravel::{
    http::Request,
    inertia::{self, Page, props},
    prelude::*,
};

pub async fn show(request: Request) -> laravel::Result<Page> {
    let authenticated = request.user::<User>().await?.is_some();
    let configured = laravel::config().app.url.trim_end_matches('/').to_string();
    let origin = if configured.starts_with("https://") {
        configured
    } else {
        let req_origin = request.origin().trim_end_matches('/').to_string();
        if req_origin.starts_with("https://") || req_origin.starts_with("http://") {
            req_origin
        } else {
            configured
        }
    };
    let mcp_url = format!("{origin}/api/mcp/projects");
    let operations_enabled = crate::config::alpha_web::operations_enabled();

    Ok(inertia::render(
        "Docs",
        props! {
            authenticated => authenticated,
            serverOrigin => origin,
            mcpUrl => mcp_url,
            operationsEnabled => operations_enabled,
        },
    ))
}
