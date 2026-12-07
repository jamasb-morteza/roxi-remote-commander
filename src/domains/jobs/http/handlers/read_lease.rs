use crate::domains::jobs::{
    actions::read_lease,
    dto::read_lease::{ClaimRead, CompleteRead},
};
use laravel::prelude::*;
fn token(req: &Request) -> laravel::Result<&str> {
    laravel::abort_unless(laravel::config().app.env.as_str() == "testing", 404)?;
    req.bearer_token().or_abort(401)
}
fn parse<T: serde::de::DeserializeOwned>(req: &Request, max: usize) -> laravel::Result<T> {
    laravel::abort_unless(
        req.header("content-type").and_then(|v| v.split(';').next()) == Some("application/json"),
        415,
    )?;
    let body = req.content().or_abort(400)?;
    laravel::abort_if(body.len() > max, 413)?;
    serde_json::from_slice(body.as_ref()).map_err(|_| laravel::abort(422))
}
pub async fn offer(Params(id): Params<String>, req: Request) -> laravel::Result<Response> {
    let t = token(&req)?;
    Ok(Json(read_lease::offer(t, &id).await?).with_header("cache-control", "no-store"))
}
pub async fn claim(Params(id): Params<String>, req: Request) -> laravel::Result<Response> {
    let t = token(&req)?;
    let input: ClaimRead = parse(&req, 4096)?;
    Ok(Json(read_lease::claim(t, &id, &input.signature).await?).with_header("cache-control", "no-store"))
}
pub async fn complete(Params(id): Params<String>, req: Request) -> laravel::Result<Response> {
    let t = token(&req)?;
    let input: CompleteRead = parse(&req, 400000)?;
    Ok(Json(read_lease::complete(t, &id, input).await?).with_header("cache-control", "no-store"))
}
