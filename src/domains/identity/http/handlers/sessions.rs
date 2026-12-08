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
pub async fn show_login() -> Page {
    inertia::render(
        "auth/Login",
        props! { registrationOpen => crate::config::alpha_web::registration_open() },
    )
}
pub async fn show_register() -> laravel::Result<Page> {
    laravel::abort_unless(crate::config::alpha_web::registration_open(), 404)?;
    Ok(inertia::render("auth/Register", props! {}))
}

pub async fn login(auth: Auth<User>, Valid(input): Valid<Login>) -> laravel::Result<Redirect> {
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
