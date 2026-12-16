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
    let listing_enabled = crate::config::alpha_web::operations_enabled();
    db::query!(tx,"SELECT j.id::text AS id,j.organization_id::text AS organization_id,j.project_id::text AS project_id,b.workspace_id::text AS workspace_id,j.binding_id::text AS binding_id,j.device_id::text AS device_id,j.actor_id,b.requested_root,j.operation_digest,j.operation::text AS operation_json,d.public_key,j.state,j.dispatch_id::text AS dispatch_id FROM remote_job_intents j JOIN workspace_device_bindings b ON b.organization_id=j.organization_id AND b.project_id=j.project_id AND b.id=j.binding_id AND b.device_id=j.device_id JOIN workspace_grants g ON g.binding_id=b.id AND g.organization_id=b.organization_id AND g.project_id=b.project_id AND g.user_id=j.actor_id JOIN project_memberships m ON m.organization_id=j.organization_id AND m.project_id=j.project_id AND m.user_id=j.actor_id JOIN organization_memberships om ON om.organization_id=j.organization_id AND om.user_id=j.actor_id JOIN users u ON u.id=j.actor_id JOIN devices d ON d.id=j.device_id AND d.organization_id=j.organization_id WHERE j.id=CAST({id} AS uuid) AND j.organization_id=CAST({org} AS uuid) AND j.device_id=CAST({device} AS uuid) AND b.state='pending' AND d.revoked_at IS NULL AND u.email_verified_at IS NOT NULL AND (j.operation->>'kind' IN ('read_file','search_files') OR ({listing_enabled} AND j.operation->>'kind' IN ('list_directory','read_multiple_files','get_file_info','get_repo_brief','get_code_outline','read_symbol'))) FOR UPDATE OF j FOR SHARE OF b,g,m,om,u").select_one_as().await?.or_abort(404)
}
/// Reads are single-job consent, not activation of a workspace or execution grant.
pub async fn offer(token: &str, id: &str) -> laravel::Result<ReadOffer> {
    validate_id(id)?;
    db::transaction(async |tx| {
        let p = lock_device(tx, token).await?;
        offer_locked(tx, &p, id).await
    })
    .await
}
pub async fn claim(token: &str, id: &str, signature: &str) -> laravel::Result<Lease> {
    validate_id(id)?;
    db::transaction(async |tx| {
        let p = lock_device(tx, token).await?;
        claim_locked(tx, &p, id, signature).await
    })
    .await
}
pub async fn complete(token: &str, id: &str, input: CompleteRead) -> laravel::Result<Completion> {
    validate_id(id)?;
    db::transaction(async |tx| {
        let p = lock_device(tx, token).await?;
        complete_locked(tx, &p, id, input).await
    })
    .await
}
pub(super) async fn offer_locked(
    tx: &mut db::AnyTransaction<'_>,
    p: &DevicePrincipal,
    id: &str,
) -> laravel::Result<ReadOffer> {
    let row = load(tx, p, id).await?;
    laravel::abort_unless(
        matches!(
            row.state.as_str(),
            "pending_approval" | "claimed" | "succeeded" | "failed"
        ),
        409,
    )?;
    row.offer()
}
pub(super) async fn claim_locked(
    tx: &mut db::AnyTransaction<'_>,
    p: &DevicePrincipal,
    id: &str,
    signature: &str,
) -> laravel::Result<Lease> {
    let row = load(tx, p, id).await?;
    laravel::abort_unless(row.state == "pending_approval", 409)?;
    crypto::verify(&row.public_key, signature, &row.offer()?.proof_message())?;
    let dispatch_id=db::query!(tx,"UPDATE remote_job_intents SET state='claimed',dispatch_id=gen_random_uuid(),claimed_at=clock_timestamp(),lease_expires_at=clock_timestamp()+interval '120 seconds' WHERE id=CAST({id} AS uuid) AND state='pending_approval' AND created_at>clock_timestamp()-interval '24 hours' RETURNING dispatch_id::text").scalar::<String>().await?.or_abort(409)?;
    db::query!(
        tx,
        "INSERT INTO remote_job_intent_events(intent_id,event) VALUES(CAST({id} AS uuid),'claimed')"
    )
    .insert()
    .await?;
    Ok(Lease {
        dispatch_id,
        expires_in: 120,
    })
}
pub(super) async fn complete_locked(
    tx: &mut db::AnyTransaction<'_>,
    p: &DevicePrincipal,
    id: &str,
    input: CompleteRead,
) -> laravel::Result<Completion> {
    validate_id(&input.dispatch_id)?;
    input.receipt.validate()?;
    let body = serde_json::to_string(&input.receipt).map_err(|_| laravel::abort(422))?;
    let digest = crypto::digest_hex(&body);
    let dispatch = &input.dispatch_id;
    let state = &input.receipt.state;
    let row = load(tx, p, id).await?;
    row.offer()?.validate_directory_receipt(&input.receipt)?;
    laravel::abort_unless(row.dispatch_id.as_deref() == Some(dispatch.as_str()), 409)?;
    if matches!(row.state.as_str(), "succeeded" | "failed") {
        let prior = db::query!(
            tx,
            "SELECT receipt_digest FROM remote_job_intents WHERE id=CAST({id} AS uuid)"
        )
        .scalar::<String>()
        .await?
        .or_abort(409)?;
        laravel::abort_unless(prior == digest && row.state == *state, 409)?;
        return Ok(Completion {
            state: row.state,
            duplicate: true,
        });
    }
    laravel::abort_unless(row.state == "claimed", 409)?;
    let n=db::query!(tx,"UPDATE remote_job_intents SET state={state},receipt=CAST({body} AS jsonb),receipt_digest={digest},finished_at=clock_timestamp() WHERE id=CAST({id} AS uuid) AND state='claimed' AND dispatch_id=CAST({dispatch} AS uuid) AND cancel_requested_at IS NULL AND lease_expires_at>clock_timestamp()").update().await?;
    laravel::abort_unless(n == 1, 409)?;
    db::query!(
        tx,
        "INSERT INTO remote_job_intent_events(intent_id,event) VALUES(CAST({id} AS uuid),{state})"
    )
    .insert()
    .await?;
    Ok(Completion {
        state: state.clone(),
        duplicate: false,
    })
}
pub(super) async fn managed_claim_locked(
    tx: &mut db::AnyTransaction<'_>,
    p: &DevicePrincipal,
    id: &str,
    signature: &str,
    session: &str,
) -> laravel::Result<Lease> {
    let lease = claim_locked(tx, p, id, signature).await?;
    let n=db::query!(tx,"UPDATE remote_job_intents SET managed_session_id=CAST({session} AS uuid) WHERE id=CAST({id} AS uuid) AND state='claimed'").update().await?;
    laravel::abort_unless(n == 1, 409)?;
    Ok(lease)
}
pub(super) async fn managed_offer_locked(
    tx: &mut db::AnyTransaction<'_>,
    p: &DevicePrincipal,
    id: &str,
) -> laravel::Result<ReadOffer> {
    let row = load(tx, p, id).await?;
    laravel::abort_unless(
        matches!(
            row.state.as_str(),
            "pending_approval" | "claimed" | "succeeded" | "failed" | "cancelled"
        ),
        409,
    )?;
    if row.state != "pending_approval" {
        let managed = db::query!(
            tx,
            "SELECT managed_session_id IS NOT NULL FROM remote_job_intents WHERE id=CAST({id} AS uuid)"
        )
        .scalar::<bool>()
        .await?
        .unwrap_or(false);
        laravel::abort_unless(managed, 409)?;
    }
    row.offer()
}
pub(super) async fn managed_check_locked(
    tx: &mut db::AnyTransaction<'_>,
    p: &DevicePrincipal,
    id: &str,
    dispatch: &str,
    session: &str,
) -> laravel::Result<bool> {
    validate_id(dispatch)?;
    let row = load(tx, p, id).await?;
    laravel::abort_unless(
        row.state == "claimed" && row.dispatch_id.as_deref() == Some(dispatch),
        409,
    )?;
    let cancel=db::query!(tx,"SELECT cancel_requested_at IS NOT NULL FROM remote_job_intents WHERE id=CAST({id} AS uuid) AND managed_session_id=CAST({session} AS uuid) AND lease_expires_at>clock_timestamp()").scalar::<bool>().await?.or_abort(409)?;
    Ok(cancel)
}
pub(super) async fn managed_complete_locked(
    tx: &mut db::AnyTransaction<'_>,
    p: &DevicePrincipal,
    id: &str,
    input: CompleteRead,
) -> laravel::Result<Completion> {
    let row = managed_offer_locked(tx, p, id).await?;
    laravel::abort_unless(matches!(row.state.as_str(), "claimed" | "succeeded" | "failed"), 409)?;
    complete_locked(tx, p, id, input).await
}
/// The agent sends this only after a durable local cancelled receipt and worker join.
/// A cancellation request alone is not a terminal outcome.
pub(super) async fn managed_cancel_locked(
    tx: &mut db::AnyTransaction<'_>,
    p: &DevicePrincipal,
    id: &str,
    dispatch: &str,
) -> laravel::Result<Completion> {
    validate_id(dispatch)?;
    let row = managed_offer_locked(tx, p, id).await?;
    laravel::abort_unless(row.dispatch_id.as_deref() == Some(dispatch), 409)?;
    if row.state == "cancelled" {
        return Ok(Completion {
            state: "cancelled".into(),
            duplicate: true,
        });
    }
    laravel::abort_unless(row.state == "claimed", 409)?;
    let n=db::query!(tx,"UPDATE remote_job_intents SET state='cancelled',finished_at=clock_timestamp() WHERE id=CAST({id} AS uuid) AND state='claimed' AND managed_session_id IS NOT NULL AND dispatch_id=CAST({dispatch} AS uuid) AND lease_expires_at>clock_timestamp()").update().await?;
    laravel::abort_unless(n == 1, 409)?;
    db::query!(
        tx,
        "INSERT INTO remote_job_intent_events(intent_id,event) VALUES(CAST({id} AS uuid),'cancelled')"
    )
    .insert()
    .await?;
    Ok(Completion {
        state: "cancelled".into(),
        duplicate: false,
    })
}
/// Only a native maintenance owner calls this; expired leases never become pending again.
pub async fn expire() -> laravel::Result<u64> {
    #[cfg(feature = "qa-restricted-runtime")]
    {
        use crate::domains::shared::actions::maintenance_authority::{self, Task};
        if let Some(count) = maintenance_authority::execute(Task::ReadLeases).await? {
            return Ok(count);
        }
    }
    db::transaction(async |tx|{
  let count=db::query!(tx,"WITH expired AS (UPDATE remote_job_intents SET state='unknown',finished_at=clock_timestamp() WHERE state='claimed' AND lease_expires_at<=clock_timestamp() RETURNING id) INSERT INTO remote_job_intent_events(intent_id,event) SELECT id,'unknown' FROM expired").update().await?;
  Ok(count)
 }).await
}
