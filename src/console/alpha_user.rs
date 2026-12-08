use crate::models::User;
use laravel::console::{Console, command};
use laravel::model::create;

/// Provision an invited account; email ownership must still be verified in the browser.
#[command("roxi:user:create")]
async fn create_user(console: &mut Console) -> laravel::Result<()> {
    laravel::abort_unless(laravel::config().app.env.as_str() == "production", 403)?;
    let name = console.ask("Name").required(true).await?;
    let email = console.ask("Email").required(true).await?.trim().to_lowercase();
    laravel::abort_if(
        name.trim().is_empty() || name.chars().count() > 120 || email.len() > 254 || !email.contains('@'),
        422,
    )?;
    let password = console
        .password("Choose a password (at least 16 characters)")
        .required(true)
        .await?;
    laravel::abort_if(password.chars().count() < 16 || password.len() > 72, 422)?;
    let confirmation = console.password("Confirm password").required(true).await?;
    laravel::abort_unless(password == confirmation, 422)?;
    if !console
        .confirm("Create this unverified account?")
        .default(false)
        .await?
    {
        return Ok(());
    }
    create!(User {
        name: name.trim(),
        email: &email,
        password: &password
    })
    .await?;
    console
        .success("Account created. Sign in and request email verification before creating or joining an organization.");
    Ok(())
}
