use laravel::db;
use uuid::Uuid;
pub async fn execute(actor_id: u64, org: &str, target: i64) -> laravel::Result<()> {
    laravel::abort_if(Uuid::parse_str(org).is_err(), 404)?;
    let changed=db::query!("DELETE FROM organization_memberships m WHERE m.organization_id=CAST({org} AS uuid) AND m.user_id={target} AND m.role<>'owner' AND EXISTS(SELECT 1 FROM organization_memberships a JOIN users u ON u.id=a.user_id WHERE a.organization_id=m.organization_id AND a.user_id={actor_id} AND a.role='owner' AND u.email_verified_at IS NOT NULL)").delete().await?;
    laravel::abort_unless(changed == 1, 404)?;
    Ok(())
}
