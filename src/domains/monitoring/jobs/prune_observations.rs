use laravel::queue::{Queueable, job};

#[derive(Queueable)]
pub struct PruneObservations {}

#[job]
impl PruneObservations {
    pub async fn handle(self) -> laravel::Result<()> {
        crate::domains::monitoring::actions::prune::execute().await?;
        Ok(())
    }
}
