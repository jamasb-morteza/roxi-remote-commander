use crate::{
    config::alpha_web,
    domains::identity::{actions::google_login, services::google_token},
    models::User,
};
use laravel::{auth::Auth, prelude::*};

#[laravel::input]
struct Credential {
    credential: String,
}

pub async fn login(auth: Auth<User>, request: Request) -> laravel::Result<Json<serde_json::Value>> {
    let audience = alpha_web::google_client_id().ok_or_else(|| laravel::abort(404))?;
    let session = request.session()?;
    let expected: (String, i64) = session.pull("roxi.google_nonce").ok_or_else(|| laravel::abort(403))?;
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    laravel::abort_unless(expected.1 <= now && expected.1 >= now.saturating_sub(600), 403)?;
    let input: Credential = request.json().map_err(|_| laravel::abort(400))?;
    let identity = google_token::verify(&input.credential, &audience, &expected.0).await?;
    let user = google_login::execute(identity).await?;
    auth.login(&user).await?;
    Ok(Json(serde_json::json!({"ok":true})))
}
