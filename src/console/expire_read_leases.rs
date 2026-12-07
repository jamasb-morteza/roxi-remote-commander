use laravel::console::{Console, command};
/// Fence expired read leases. Never reschedule an outcome with unknown state.
#[command("roxi:expire-read-leases")]
async fn expire_read_leases(console: &mut Console) -> laravel::Result<()> {
    let count = crate::domains::jobs::actions::read_lease::expire().await?;
    console.line(format!("Expired read leases: {count}"));
    Ok(())
}
