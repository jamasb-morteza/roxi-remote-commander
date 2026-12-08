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
    console.line(format!("Pruned expired credentials/challenges: {count}"));
    Ok(())
}

/// Delete expired telemetry observations past the 7-day retention window.
#[command("roxi:prune-observations")]
async fn prune_observations(console: &mut Console) -> laravel::Result<()> {
    let count = crate::domains::monitoring::actions::prune::execute().await?;
    console.line(format!("Pruned expired observations: {count}"));
    Ok(())
}
