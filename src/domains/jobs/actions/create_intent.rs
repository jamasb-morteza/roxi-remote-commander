use crate::domains::{
    devices::services::enrollment_crypto as crypto,
    jobs::dto::intent::{CreateIntent, Intent},
    projects::policies::project::validate_id,
    quota::actions::request_quota,
};
use laravel::{db, prelude::*};
/// Durable intent only. Pending bindings cannot be dispatched. No command execution.
pub async fn execute(actor: u64, org: &str, project: &str, input: CreateIntent) -> laravel::Result<Intent> {
    for id in [org, project, &input.binding_id, &input.request_id] {
        validate_id(id)?;
    }
    input.operation.validate()?;
    let operation = serde_json::to_string(&input.operation).map_err(|_| laravel::abort(422))?;
    laravel::abort_if(operation.len() > 16384, 422)?;
    let digest = crypto::digest_hex(&operation);
    let binding = uuid::Uuid::parse_str(&input.binding_id).map_err(|_| laravel::abort(422))?;
    let request = uuid::Uuid::parse_str(&input.request_id).map_err(|_| laravel::abort(422))?;
    laravel::abort_if(binding.is_nil() || request.is_nil(), 422)?;
    let binding = &binding.to_string();
    let request = &request.to_string();
    db::transaction(async |tx|{
  // Serialize all submissions to a binding. Read grants and membership are explicit, not inferred from ownership.
  let device=db::query!(tx,"SELECT b.device_id::text FROM workspace_device_bindings b JOIN workspace_grants g ON g.binding_id=b.id AND g.organization_id=b.organization_id AND g.project_id=b.project_id JOIN project_memberships m ON m.project_id=b.project_id AND m.organization_id=b.organization_id AND m.user_id=g.user_id JOIN users u ON u.id=g.user_id JOIN devices d ON d.id=b.device_id AND d.organization_id=b.organization_id WHERE b.id=CAST({binding} AS uuid) AND b.organization_id=CAST({org} AS uuid) AND b.project_id=CAST({project} AS uuid) AND b.state='pending' AND g.user_id={actor} AND u.email_verified_at IS NOT NULL AND d.revoked_at IS NULL FOR UPDATE OF b FOR SHARE OF g,m,u,d").scalar::<String>().await?.or_abort(404)?;
  request_quota::lock(tx,org,actor).await?;
  let prior:Option<Intent>=db::query!(tx,"SELECT id::text AS id,state,binding_id::text AS binding_id,request_id::text AS request_id,operation_digest FROM remote_job_intents WHERE organization_id=CAST({org} AS uuid) AND project_id=CAST({project} AS uuid) AND actor_id={actor} AND request_id=CAST({request} AS uuid)").select_one_as().await?;
  if let Some(prior)=prior{laravel::abort_unless(prior.binding_id==*binding && prior.operation_digest==digest,409)?;return Ok(prior)}
  let count=db::query!(tx,"SELECT count(*) FROM remote_job_intents WHERE binding_id=CAST({binding} AS uuid) AND state='pending_approval'").scalar::<i64>().await?.unwrap_or(0);
  if count>=100 {return Err(laravel::abort_with(429,"pending_request_capacity_exceeded"));}
  let total=db::query!(tx,"SELECT count(*) FROM remote_job_intents WHERE binding_id=CAST({binding} AS uuid)").scalar::<i64>().await?.unwrap_or(0);
  if total>=10000 {return Err(laravel::abort_with(429,"binding_history_capacity_exceeded"));}
  let usage=request_quota::snapshot(tx,org,actor).await?;
  if usage.exhausted(){return Err(laravel::abort_with(429,"request_quota_exhausted"));}
  let accepted_at=&usage.accepted_at;
  let intent:Intent=db::query!(tx,"INSERT INTO remote_job_intents(organization_id,project_id,binding_id,device_id,actor_id,request_id,operation_digest,operation,created_at) VALUES(CAST({org} AS uuid),CAST({project} AS uuid),CAST({binding} AS uuid),CAST({device} AS uuid),{actor},CAST({request} AS uuid),{digest},CAST({operation} AS jsonb),CAST({accepted_at} AS timestamptz)) ON CONFLICT(organization_id,project_id,actor_id,request_id) DO NOTHING RETURNING id::text AS id,state,binding_id::text AS binding_id,request_id::text AS request_id,operation_digest").select_one_as().await?.or_abort(409)?;
  let id=&intent.id;
  db::query!(tx,"INSERT INTO remote_job_intent_events(intent_id,event) VALUES(CAST({id} AS uuid),'created')").insert().await?;
  Ok(intent)
 }).await
}
