use crate::domains::{
    credentials::dto::credential::DevicePrincipal, devices::services::enrollment_crypto as crypto,
    jobs::dto::read_lease::*, projects::policies::project::validate_id,
};
use laravel::{db, prelude::*};
async fn lock_device(tx: &mut db::AnyTransaction<'_>, token: &str) -> laravel::Result<DevicePrincipal> {
    let token = crypto::normalize_hex(token, 32).map_err(|_| laravel::abort(401))?;
    let digest = crypto::digest_hex(&token);
    let p:DevicePrincipal=db::query!(tx,"SELECT d.organization_id::text AS organization_id,p.id::text AS profile_id,d.id::text AS device_id,p.user_id,d.connection_generation AS generation FROM device_credentials c JOIN devices d ON d.id=c.device_id AND d.organization_id=c.organization_id JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN organization_memberships m ON m.organization_id=p.organization_id AND m.user_id=p.user_id JOIN users u ON u.id=p.user_id WHERE c.token_digest={digest} AND c.certificate_fingerprint IS NULL AND NOT EXISTS(SELECT 1 FROM device_certificate_pins pin WHERE pin.device_id=d.id AND pin.not_after IS NOT NULL) AND c.revoked_at IS NULL AND c.expires_at>clock_timestamp() AND d.revoked_at IS NULL AND p.revoked_at IS NULL AND u.email_verified_at IS NOT NULL FOR UPDATE OF d FOR SHARE OF m,u").select_one_as().await?.or_abort(401)?;
    let device = &p.device_id;
    let valid=db::query!(tx,"SELECT EXISTS(SELECT 1 FROM device_credentials WHERE device_id=CAST({device} AS uuid) AND token_digest={digest} AND revoked_at IS NULL AND expires_at>clock_timestamp())").scalar::<bool>().await?.unwrap_or(false);
    laravel::abort_unless(valid, 401)?;
    Ok(p)
}
async fn load(tx: &mut db::AnyTransaction<'_>, p: &DevicePrincipal, id: &str) -> laravel::Result<OfferRow> {
    let org = &p.organization_id;
    let device = &p.device_id;
    db::query!(tx,"SELECT j.id::text AS id,j.organization_id::text AS organization_id,j.project_id::text AS project_id,b.workspace_id::text AS workspace_id,j.binding_id::text AS binding_id,j.device_id::text AS device_id,j.actor_id,b.requested_root,j.operation_digest,j.operation::text AS operation_json,d.public_key,j.state,j.dispatch_id::text AS dispatch_id FROM remote_job_intents j JOIN workspace_device_bindings b ON b.organization_id=j.organization_id AND b.project_id=j.project_id AND b.id=j.binding_id AND b.device_id=j.device_id JOIN workspace_grants g ON g.binding_id=b.id AND g.organization_id=b.organization_id AND g.project_id=b.project_id AND g.user_id=j.actor_id JOIN project_memberships m ON m.organization_id=j.organization_id AND m.project_id=j.project_id AND m.user_id=j.actor_id JOIN users u ON u.id=j.actor_id JOIN devices d ON d.id=j.device_id AND d.organization_id=j.organization_id WHERE j.id=CAST({id} AS uuid) AND j.organization_id=CAST({org} AS uuid) AND j.device_id=CAST({device} AS uuid) AND b.state='pending' AND d.revoked_at IS NULL AND u.email_verified_at IS NOT NULL FOR UPDATE OF j FOR SHARE OF b,g,m,u").select_one_as().await?.or_abort(404)
}
/// Reads are single-job consent, not activation of a workspace or execution grant.
pub async fn offer(token: &str, id: &str) -> laravel::Result<ReadOffer> {
    validate_id(id)?;
    db::transaction(async |tx| {
        let p = lock_device(tx, token).await?;
        let row = load(tx, &p, id).await?;
        laravel::abort_unless(
            matches!(
                row.state.as_str(),
                "pending_approval" | "claimed" | "succeeded" | "failed"
            ),
            409,
        )?;
        row.offer()
    })
    .await
}
pub async fn claim(token: &str, id: &str, signature: &str) -> laravel::Result<Lease> {
    validate_id(id)?;
    db::transaction(async |tx|{
  let p=lock_device(tx,token).await?;let row=load(tx,&p,id).await?;
  laravel::abort_unless(row.state=="pending_approval",409)?;
  crypto::verify(&row.public_key,signature,&row.offer()?.proof_message())?;
  let dispatch_id=db::query!(tx,"UPDATE remote_job_intents SET state='claimed',dispatch_id=gen_random_uuid(),claimed_at=clock_timestamp(),lease_expires_at=clock_timestamp()+interval '120 seconds' WHERE id=CAST({id} AS uuid) AND state='pending_approval' AND created_at>clock_timestamp()-interval '24 hours' RETURNING dispatch_id::text").scalar::<String>().await?.or_abort(409)?;
  db::query!(tx,"INSERT INTO remote_job_intent_events(intent_id,event) VALUES(CAST({id} AS uuid),'claimed')").insert().await?;
  Ok(Lease{dispatch_id,expires_in:120})
 }).await
}
pub async fn complete(token: &str, id: &str, input: CompleteRead) -> laravel::Result<Completion> {
    validate_id(id)?;
    validate_id(&input.dispatch_id)?;
    input.receipt.validate()?;
    let body = serde_json::to_string(&input.receipt).map_err(|_| laravel::abort(422))?;
    let digest = crypto::digest_hex(&body);
    let dispatch = &input.dispatch_id;
    let state = &input.receipt.state;
    db::transaction(async |tx|{
  let p=lock_device(tx,token).await?;let row=load(tx,&p,id).await?;
  laravel::abort_unless(row.dispatch_id.as_deref()==Some(dispatch.as_str()),409)?;
  if matches!(row.state.as_str(),"succeeded"|"failed"){
    let prior=db::query!(tx,"SELECT receipt_digest FROM remote_job_intents WHERE id=CAST({id} AS uuid)").scalar::<String>().await?.or_abort(409)?;
    laravel::abort_unless(prior==digest&&row.state==*state,409)?;
    return Ok(Completion{state:row.state,duplicate:true});
  }
  laravel::abort_unless(row.state=="claimed",409)?;
  let n=db::query!(tx,"UPDATE remote_job_intents SET state={state},receipt=CAST({body} AS jsonb),receipt_digest={digest},finished_at=clock_timestamp() WHERE id=CAST({id} AS uuid) AND state='claimed' AND dispatch_id=CAST({dispatch} AS uuid) AND lease_expires_at>clock_timestamp()").update().await?;
  laravel::abort_unless(n==1,409)?;
  db::query!(tx,"INSERT INTO remote_job_intent_events(intent_id,event) VALUES(CAST({id} AS uuid),{state})").insert().await?;
  Ok(Completion{state:state.clone(),duplicate:false})
 }).await
}
/// Only a native maintenance owner calls this; expired leases never become pending again.
pub async fn expire() -> laravel::Result<u64> {
    db::transaction(async |tx|{
  let count=db::query!(tx,"WITH expired AS (UPDATE remote_job_intents SET state='unknown',finished_at=clock_timestamp() WHERE state='claimed' AND lease_expires_at<=clock_timestamp() RETURNING id) INSERT INTO remote_job_intent_events(intent_id,event) SELECT id,'unknown' FROM expired").update().await?;
  Ok(count)
 }).await
}
