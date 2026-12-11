use crate::domains::projects::policies::project::validate_id;
use laravel::{db, prelude::*};
pub async fn execute(actor: u64, org: &str, project: &str, id: &str) -> laravel::Result<()> {
    for v in [org, project, id] {
        validate_id(v)?;
    }
    db::transaction(async |tx|{
  let state=db::query!(tx,"SELECT j.state FROM remote_job_intents j JOIN project_memberships m ON m.organization_id=j.organization_id AND m.project_id=j.project_id AND m.user_id={actor} JOIN users u ON u.id=m.user_id WHERE j.organization_id=CAST({org} AS uuid) AND j.project_id=CAST({project} AS uuid) AND j.id=CAST({id} AS uuid) AND j.actor_id={actor} AND u.email_verified_at IS NOT NULL FOR UPDATE OF j FOR SHARE OF m,u").scalar::<String>().await?.or_abort(404)?;
  if state=="cancelled"{return Ok(())}
  if state=="claimed" {
    let managed=db::query!(tx,"SELECT managed_session_id IS NOT NULL AND lease_expires_at>clock_timestamp() AND mutation_commit_at IS NULL AND process_authorized_at IS NULL FROM remote_job_intents WHERE id=CAST({id} AS uuid)").scalar::<bool>().await?.unwrap_or(false);
    laravel::abort_unless(managed,409)?;
    let n=db::query!(tx,"UPDATE remote_job_intents SET cancel_requested_at=clock_timestamp() WHERE id=CAST({id} AS uuid) AND cancel_requested_at IS NULL").update().await?;
    if n==1 { db::query!(tx,"INSERT INTO remote_job_intent_events(intent_id,event) VALUES(CAST({id} AS uuid),'cancel_requested')").insert().await?; }
    return Ok(());
  }
  laravel::abort_unless(state=="pending_approval",409)?;
  db::query!(tx,"UPDATE remote_job_intents SET state='cancelled',finished_at=clock_timestamp() WHERE id=CAST({id} AS uuid)").update().await?;
  db::query!(tx,"INSERT INTO remote_job_intent_events(intent_id,event) VALUES(CAST({id} AS uuid),'cancelled')").insert().await?;
  Ok(())
 }).await
}
