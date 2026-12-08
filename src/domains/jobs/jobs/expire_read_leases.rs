use laravel::queue::{Queueable, job};

#[derive(Queueable)]
pub struct ExpireReadLeases {}

#[job]
impl ExpireReadLeases {
    pub async fn handle(self) -> laravel::Result<()> {
        crate::domains::jobs::actions::read_lease::expire().await?;
        Ok(())
    }
}
