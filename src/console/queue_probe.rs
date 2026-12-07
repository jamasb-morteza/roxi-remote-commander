use crate::domains::system::jobs::queue_probe::QueueProbe;
use laravel::console::{Console, command};

/// Enqueue a harmless native worker diagnostic.
#[command("roxi:queue-probe")]
async fn queue_probe(console: &mut Console) -> laravel::Result<()> {
    QueueProbe {}.dispatch().on_queue("diagnostics").await?;
    console.line("Native worker probe queued.");
    Ok(())
}
