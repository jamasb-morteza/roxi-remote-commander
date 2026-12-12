use laravel::console::{Console, command};

/// Close stale device sessions whose heartbeat exceeded the offline threshold.
#[command("roxi:prune-sessions")]
async fn prune_sessions(console: &mut Console) -> laravel::Result<()> {
    let count = crate::domains::connections::actions::prune_sessions::execute().await?;
    console.line(format!("Pruned stale sessions: {count}"));
    Ok(())
}

/// Delete expired auth challenges and expired/revoked device credentials past retention.
#[command("roxi:prune-credentials")]
async fn prune_credentials(console: &mut Console) -> laravel::Result<()> {
    let count = crate::domains::credentials::actions::prune_credentials::execute().await?;
    console.line(format!(
        "Pruned expired credentials/challenges/abandoned enrollments: {count}"
    ));
    Ok(())
}

/// Delete expired telemetry observations past the 7-day retention window.
#[command("roxi:prune-observations")]
async fn prune_observations(console: &mut Console) -> laravel::Result<()> {
    let count = crate::domains::monitoring::actions::prune::execute().await?;
    console.line(format!("Pruned expired observations: {count}"));
    Ok(())
}

/// Remove expired Google browser credential replay receipts.
#[command("roxi:prune-google-logins")]
async fn prune_google_logins(console: &mut Console) -> laravel::Result<()> {
    #[cfg(feature = "qa-restricted-runtime")]
    {
        use crate::domains::shared::actions::maintenance_authority::{self, Task};
        if let Some(count) = maintenance_authority::execute(Task::GoogleLogins).await? {
            console.line(format!("Pruned Google login receipts: {count}"));
            return Ok(());
        }
    }
    let count = laravel::db::query!("DELETE FROM google_login_replays WHERE expires_at<=now()")
        .delete()
        .await?;
    console.line(format!("Pruned Google login receipts: {count}"));
    Ok(())
}

/// Validate Google-only deployment configuration without exposing credentials.
#[command("roxi:google-login-ready")]
async fn google_login_ready(console: &mut Console) -> laravel::Result<()> {
    laravel::abort_unless(
        crate::config::alpha_web::google_only() && crate::config::alpha_web::google_client_id().is_some(),
        422,
    )?;
    console.success("Google-only login is configured.");
    Ok(())
}

/// Validate explicitly configured local authentication.
#[command("roxi:local-login-ready")]
async fn local_login_ready(console: &mut Console) -> laravel::Result<()> {
    laravel::abort_unless(crate::config::alpha_web::local_auth(), 422)?;
    console.success("Local authentication is configured. Email delivery disabled.");
    Ok(())
}

/// Validate public CA and separate managed transport origins without starting any listener.
#[command("roxi:enrollment-bootstrap-ready")]
async fn enrollment_bootstrap_ready(console: &mut Console) -> laravel::Result<()> {
    let config = laravel::config();
    laravel::abort_unless(
        config
            .section::<crate::config::alpha_web::AlphaWeb>()
            .enrollment_enabled,
        422,
    )?;
    let c = crate::domains::profiles::services::bootstrap::configuration()?;
    console.line(format!("Root CA SHA-256: {}", c.root_sha256));
    console.line(format!("Issuer: {}", c.issuer_origin));
    console.line(format!("Gateway: {}", c.gateway_origin));
    console.success("Managed enrollment configuration is valid; external connectivity is a separate acceptance gate.");
    Ok(())
}
