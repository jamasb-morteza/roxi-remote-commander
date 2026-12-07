use crate::{domains::identity::dto::credentials::Login, models::User};
use laravel::auth::Auth;

pub async fn execute(auth: &Auth<User>, input: &Login) -> laravel::Result<()> {
    auth.attempt(&input.email, &input.password).await?;
    Ok(())
}
