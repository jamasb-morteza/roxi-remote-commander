use crate::{
    domains::{
        monitoring::{
            actions::{ingest, overview, rollup as load_rollup},
            dto::observation::Batch,
        },
        organizations::actions::get_organization,
    },
    models::User,
};
use laravel::{
    auth::Authenticated,
    inertia::{self, Page, props},
    prelude::*,
};
pub async fn show(user: Authenticated<User>, Params(org): Params<String>) -> laravel::Result<Page> {
    let organization = get_organization::execute(user.id, &org).await?;
    let devices = overview::execute(user.id, &org).await?;
    Ok(inertia::render(
        "Monitoring",
        props! { organization=>organization, devices=>devices,certificateApprovalEnabled=>crate::config::managed_transport::enabled() && user.email_verified_at.is_some(), operationsEnabled=>crate::config::alpha_web::operations_enabled() },
    ))
}
pub async fn rollup(
    user: Authenticated<User>,
    Params((org, device)): Params<(String, String)>,
) -> laravel::Result<Response> {
    let summary = load_rollup::execute(user.id, &org, &device).await?;
    Ok(Json(summary).with_header("cache-control", "no-store"))
}
pub async fn submit(request: Request) -> laravel::Result<Response> {
    laravel::abort_unless(laravel::config().app.env.as_str() == "testing", 404)?;
    let token = request.bearer_token().or_abort(401)?;
    laravel::abort_unless(
        request.header("content-type").and_then(|v| v.split(';').next()) == Some("application/json"),
        415,
    )?;
    let body = request.content().or_abort(400)?;
    laravel::abort_if(body.len() > 32768, 413)?;
    let batch: Batch = serde_json::from_slice(body.as_ref()).map_err(|_| laravel::abort(422))?;
    Ok(Json(ingest::execute(token, batch).await?).with_header("cache-control", "no-store"))
}
