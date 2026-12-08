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
    if crate::config::alpha_web::google_only() {
        laravel::abort_unless(crate::config::alpha_web::google_client_id().is_some(), 422)?;
        if !console.confirm("Invite this Google account?").default(false).await? {
            return Ok(());
        }
        let password = crate::domains::identity::services::google_token::random_nonce()?;
        create!(User {
            name: name.trim(),
            email: &email,
            password: &password,
            google_invited: true
        })
        .await?;
        console.success("Google account invited. Sign in with the same verified Google email.");
        return Ok(());
    }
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
        password: &password,
        google_invited: false
    })
    .await?;
    if crate::config::alpha_web::local_auth() {
        console
            .success("Account created. Independently confirm the user's identity, then use roxi:user:approve-local.");
    } else {
        console.success(
            "Account created. Sign in and request email verification before creating or joining an organization.",
        );
    }
    Ok(())
}

/// Approve an independently verified local account and rotate its password.
/// Run only by the trusted deployment operator, never through a web route.
#[command("roxi:user:approve-local")]
async fn approve_local(console: &mut Console) -> laravel::Result<()> {
    laravel::abort_unless(
        laravel::config().app.env.as_str() == "production" && crate::config::alpha_web::local_auth(),
        403,
    )?;
    let email = console.ask("Account email").required(true).await?.trim().to_lowercase();
    let user = User::query()
        .filter(User::email.eq(&email))
        .first()
        .await?
        .ok_or_else(|| laravel::abort(404))?;
    laravel::abort_if(user.email_verified_at.is_some(), 409)?;
    if !console.confirm("I independently verified the identity and email ownership of this account holder. Approve and replace the password?")
        .default(false).await? {
        return Ok(());
    }
    let password = console
        .password("New password (at least 16 characters)")
        .required(true)
        .await?;
    laravel::abort_if(password.chars().count() < 16 || password.len() > 72, 422)?;
    let confirmation = console.password("Confirm password").required(true).await?;
    laravel::abort_unless(password == confirmation, 422)?;
    // Rotate the original registration password so an email-squatting account
    // cannot retain access when the intended holder is verified.
    let hash = laravel::hash::make(&password).await?;
    let id = user.id;
    let changed = laravel::db::query!("UPDATE users SET password={hash},email_verified_at=now(),remember_token=NULL,updated_at=now() WHERE id={id} AND email_verified_at IS NULL").update().await?;
    laravel::abort_unless(changed == 1, 409)?;
    console.success("Account approved. Previous password and sessions are invalidated. Share the new password securely with the verified account holder.");
    Ok(())
}
