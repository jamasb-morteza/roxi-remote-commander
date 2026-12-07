use crate::models::User;
use laravel::auth::EmailVerification;

pub async fn send(verification: &EmailVerification<User>, user: &User) -> laravel::Result<()> {
    verification.send_link(user).await?;
    Ok(())
}

pub async fn verify(verification: EmailVerification<User>) -> laravel::Result<()> {
    verification.verify().await?;
    Ok(())
}
