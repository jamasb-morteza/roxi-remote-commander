use laravel::queue::{Queueable, job};

#[derive(Queueable)]
pub struct QueueProbe {}

#[job]
impl QueueProbe {
    async fn handle(self) -> laravel::Result<()> {
        crate::domains::system::actions::record_queue_probe::execute();
        Ok(())
    }
}
