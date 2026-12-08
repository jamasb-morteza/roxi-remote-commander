use crate::{domains::identity::actions::verify_email, models::User};
use laravel::{
    auth::{Authenticated, EmailVerification, MustVerifyEmail},
    inertia::{self, props},
    prelude::*,
};

#[laravel::auth::page(verification_notice)]
pub async fn notice(user: Authenticated<User>) -> Response {
    if user.has_verified_email() {
        return Redirect::to("/dashboard").into_response();
    }
    inertia::render(
        "auth/VerifyEmail",
        props! { email => &user.email, googleOnly => crate::config::alpha_web::google_only(), localAuth => crate::config::alpha_web::local_auth() },
    )
    .into_response()
}

pub async fn resend(user: Authenticated<User>, verification: EmailVerification<User>) -> laravel::Result<Redirect> {
    if user.has_verified_email() {
        return Ok(Redirect::to("/dashboard"));
    }
    verify_email::send(&verification, &user).await?;
    Ok(Redirect::back().with("status", "Verification link requested."))
}

#[laravel::auth::page(verify_email)]
pub async fn verify(verification: EmailVerification<User>) -> laravel::Result<Redirect> {
    verify_email::verify(verification).await?;
    Ok(Redirect::to("/dashboard"))
}
