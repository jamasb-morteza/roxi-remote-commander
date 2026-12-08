use crate::{
    domains::identity::{
        actions::{authenticate_user, register_user},
        dto::credentials::{Login, Registration},
    },
    models::User,
};
use laravel::{
    auth::Auth,
    inertia::{self, Inertia, Page, props},
    prelude::*,
};

#[laravel::auth::page(login)]
pub async fn show_login(session: Session) -> laravel::Result<Page> {
    let google_client_id = crate::config::alpha_web::google_client_id();
    let google_nonce = if google_client_id.is_some() {
        let nonce = crate::domains::identity::services::google_token::random_nonce()?;
        session.put(
            "roxi.google_nonce",
            (&nonce, time::OffsetDateTime::now_utc().unix_timestamp()),
        );
        Some(nonce)
    } else {
        None
    };
    Ok(inertia::render(
        "auth/Login",
        props! { registrationOpen => crate::config::alpha_web::registration_open(), googleOnly => crate::config::alpha_web::google_only(), googleClientId => google_client_id, googleNonce => google_nonce },
    ))
}
pub async fn show_register() -> laravel::Result<Page> {
    laravel::abort_unless(crate::config::alpha_web::registration_open(), 404)?;
    Ok(inertia::render(
        "auth/Register",
        props! { localAuth => crate::config::alpha_web::local_auth() },
    ))
}

pub async fn login(auth: Auth<User>, Valid(input): Valid<Login>) -> laravel::Result<Redirect> {
    laravel::abort_if(crate::config::alpha_web::google_only(), 404)?;
    authenticate_user::execute(&auth, &input).await?;
    Ok(Redirect::intended(
        crate::domains::organizations::http::handlers::organizations::index,
        (),
    ))
}

pub async fn register(auth: Auth<User>, Valid(input): Valid<Registration>) -> laravel::Result<Redirect> {
    laravel::abort_unless(crate::config::alpha_web::registration_open(), 404)?;
    let user = register_user::execute(input).await?;
    auth.login(&user).await?;
    Ok(Redirect::to("/dashboard"))
}

pub async fn logout(auth: Auth<User>, inertia: Inertia) -> laravel::Result<Redirect> {
    auth.logout().await?;
    inertia.clear_history();
    Ok(Redirect::to("/login"))
}
