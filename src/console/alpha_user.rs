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
        .password("Choose a password (at least 8 characters)")
        .required(true)
        .await?;
    laravel::abort_if(!valid_local_password(&password), 422)?;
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
    verify_local_account(console).await
}

/// Verify a local account without SMTP; rotate its initial password.
#[command("roxi:user:verify")]
async fn verify_user(console: &mut Console) -> laravel::Result<()> {
    verify_local_account(console).await
}

async fn verify_local_account(console: &mut Console) -> laravel::Result<()> {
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
    if user.email_verified_at.is_some() {
        console.success("Account is already verified.");
        return Ok(());
    }
    if !console.confirm("I independently verified the identity and email ownership of this account holder. Approve and replace the password?")
        .default(false).await? {
        return Ok(());
    }
    let password = console
        .password("New password (at least 8 characters)")
        .required(true)
        .await?;
    laravel::abort_if(!valid_local_password(&password), 422)?;
    let confirmation = console.password("Confirm password").required(true).await?;
    laravel::abort_unless(password == confirmation, 422)?;
    // Rotate the original registration password so an email-squatting account
    // cannot retain access when the intended holder is verified.
    let hash = laravel::hash::make(&password).await?;
    let id = user.id;
    laravel::db::transaction(async |tx| {
        let changed = laravel::db::query!(tx,"UPDATE users SET password={hash},email_verified_at=now(),remember_token=NULL,updated_at=now() WHERE id={id} AND email_verified_at IS NULL").update().await?;
        laravel::abort_unless(changed == 1, 409)?;
        laravel::db::query!(tx,"DELETE FROM sessions WHERE user_id={id}").delete().await?;
        Ok(())
    }).await?;
    console.success("Account approved. Previous password and sessions are invalidated. Share the new password securely with the verified account holder.");
    Ok(())
}

/// Create or promote a verified organization administrator (local authentication).
#[command("roxi:user:admin")]
async fn admin(console: &mut Console) -> laravel::Result<()> {
    use crate::domains::identity::actions::provision_admin::{self, Account, Organization};
    laravel::abort_unless(
        laravel::config().app.env.as_str() == "production" && crate::config::alpha_web::local_auth(),
        403,
    )?;
    let email = console.ask("Account email").required(true).await?.trim().to_lowercase();
    laravel::abort_if(
        email.len() > 254
            || email.chars().any(char::is_whitespace)
            || !email
                .split_once('@')
                .is_some_and(|(a, b)| !a.is_empty() && !b.is_empty() && !b.contains('@')),
        422,
    )?;
    let existing = User::query().filter(User::email.eq(&email)).first().await?;
    let name = if existing.is_none() {
        let name = console.ask("New account name").required(true).await?;
        laravel::abort_if(name.trim().is_empty() || name.chars().count() > 120, 422)?;
        Some(name.trim().to_owned())
    } else {
        console.info("Existing account found.");
        None
    };
    #[derive(laravel::db::FromRow)]
    struct Org {
        id: String,
        name: String,
    }
    let organizations: Vec<Org> = laravel::db::query!("SELECT id::text AS id,name FROM organizations ORDER BY name,id")
        .select_as()
        .await?;
    if !organizations.is_empty() {
        console.table(
            ["Organization ID", "Name"],
            organizations.iter().map(|org| [&org.id, &org.name]),
        );
    }
    let selected = console
        .ask("Organization UUID (or 'new' to create an organization)")
        .default("new")
        .await?;
    let organization = if selected.trim() == "new" {
        Organization::New(console.ask("New organization name").required(true).await?)
    } else {
        let id = uuid::Uuid::parse_str(selected.trim()).map_err(|_| laravel::abort(422))?;
        laravel::abort_unless(organizations.iter().any(|org| org.id == id.to_string()), 404)?;
        Organization::Existing(id)
    };
    if !console.confirm("I verified the account holder's identity and email ownership independently and authorize the selected organization role. Continue?")
        .default(false).await? { return Ok(()); }
    let password = if existing.as_ref().is_none_or(|user| user.email_verified_at.is_none()) {
        let password = console
            .password("Set password (at least 8 characters)")
            .required(true)
            .await?;
        laravel::abort_if(!valid_local_password(&password), 422)?;
        let confirmation = console.password("Confirm password").required(true).await?;
        laravel::abort_unless(password == confirmation, 422)?;
        Some(laravel::hash::make(&password).await?)
    } else {
        None
    };
    let account = match existing {
        Some(user) => Account::Existing { id: user.id, password },
        None => Account::New {
            name: name.ok_or_else(|| laravel::abort(422))?,
            email,
            password: password.ok_or_else(|| laravel::abort(422))?,
        },
    };
    let (id, role) = provision_admin::execute(account, organization).await?;
    console.success(format!("Account verified. Organization {id}; role: {role}."));
    Ok(())
}

fn valid_local_password(password: &str) -> bool {
    password.chars().count() >= 8 && password.len() <= 72
}

#[cfg(test)]
mod tests {
    use super::valid_local_password;

    #[test]
    fn local_cli_password_accepts_eight_characters_and_respects_bcrypt_limit() {
        assert!(!valid_local_password("1234567"));
        assert!(valid_local_password("12345678"));
        assert!(valid_local_password(&"a".repeat(72)));
        assert!(!valid_local_password(&"a".repeat(73)));
    }
}
