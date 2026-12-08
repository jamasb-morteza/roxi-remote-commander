mod handle_inertia_requests;

use laravel::http::{Next, middleware};
use laravel::prelude::*;

pub use handle_inertia_requests::HandleInertiaRequests;

#[middleware]
pub async fn example_middleware(request: Request, next: Next) -> Response {
    next.run(request).await
}

#[middleware]
pub async fn allow_public_registration(request: Request, next: Next) -> laravel::Result<Response> {
    laravel::abort_unless(crate::config::alpha_web::registration_open(), 404)?;
    Ok(next.run(request).await)
}

#[middleware]
pub async fn allow_password_auth(request: Request, next: Next) -> laravel::Result<Response> {
    laravel::abort_if(crate::config::alpha_web::google_only(), 404)?;
    Ok(next.run(request).await)
}

#[middleware]
pub async fn allow_mail_verification(request: Request, next: Next) -> laravel::Result<Response> {
    laravel::abort_unless(crate::config::alpha_web::mail_verification_enabled(), 404)?;
    Ok(next.run(request).await)
}

#[middleware]
pub async fn allow_enrollment(request: Request, next: Next) -> laravel::Result<Response> {
    laravel::abort_unless(crate::config::alpha_web::enrollment_allowed(&request), 404)?;
    Ok(next.run(request).await)
}
