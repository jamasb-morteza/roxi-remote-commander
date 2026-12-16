//! Test-only managed mutation lane; the gateway supplies the authenticated peer.
use crate::domains::{
    connections::dto::session::SessionIdentity,
    credentials::dto::credential::DevicePrincipal,
    devices::services::enrollment_crypto as crypto,
    jobs::{
        actions::managed_read::lock_session,
        dto::{
            managed_mutation::{Command, MutationOffer, Outcome},
            read_lease::{Completion, Lease, OfferRow},
        },
    },
};
use laravel::{db, prelude::*};

async fn load(
    tx: &mut db::AnyTransaction<'_>,
    p: &DevicePrincipal,
    id: &str,
) -> laravel::Result<(MutationOffer, String)> {
    let org = &p.organization_id;
    let device = &p.device_id;
    let row:OfferRow=db::query!(tx,"SELECT j.id::text AS id,j.organization_id::text AS organization_id,j.project_id::text AS project_id,b.workspace_id::text AS workspace_id,j.binding_id::text AS binding_id,j.device_id::text AS device_id,j.actor_id,b.requested_root,j.operation_digest,j.operation::text AS operation_json,d.public_key,j.state,j.dispatch_id::text AS dispatch_id
        FROM remote_job_intents j JOIN workspace_device_bindings b ON b.organization_id=j.organization_id AND b.project_id=j.project_id AND b.id=j.binding_id AND b.device_id=j.device_id
        JOIN workspace_grants g ON g.binding_id=b.id AND g.organization_id=b.organization_id AND g.project_id=b.project_id AND g.user_id=j.actor_id
        JOIN project_memberships m ON m.organization_id=j.organization_id AND m.project_id=j.project_id AND m.user_id=j.actor_id
        JOIN organization_memberships om ON om.organization_id=j.organization_id AND om.user_id=j.actor_id
        JOIN users u ON u.id=j.actor_id JOIN devices d ON d.id=j.device_id AND d.organization_id=j.organization_id
        JOIN project_machine_context mc ON mc.organization_id=j.organization_id AND mc.project_id=j.project_id AND mc.device_id=j.device_id
        WHERE j.id=CAST({id} AS uuid) AND j.organization_id=CAST({org} AS uuid) AND j.device_id=CAST({device} AS uuid)
        AND b.state='pending' AND (g.capabilities @> jsonb_build_array('write') OR g.capability='write') AND m.role IN ('owner','developer') AND u.email_verified_at IS NOT NULL AND d.revoked_at IS NULL
        AND mc.environment IN ('development','testing') AND j.project_target->>'environment' IN ('development','testing')
        AND (j.project_target->'workspace'->>'requested_capability'='write' OR COALESCE(j.project_target->'workspace'->'requested_capabilities', '[]'::jsonb) @> jsonb_build_array('write'))
        AND j.project_target->'workspace'->>'requested_root'=b.requested_root
        AND j.project_target->'workspace'->>'workspace_id'=b.workspace_id::text
        AND j.operation->>'kind' IN ('write_file','edit_file','apply_batch_edits','create_directory','move')
        FOR UPDATE OF j FOR SHARE OF b,g,m,om,u,mc").select_one_as().await?.or_abort(404)?;
    let key = row.public_key.clone();
    Ok((MutationOffer::from_row(row)?, key))
}
async fn audit(tx: &mut db::AnyTransaction<'_>, id: &str, event: &str) -> laravel::Result<()> {
    db::query!(
        tx,
        "INSERT INTO remote_job_intent_events(intent_id,event) VALUES(CAST({id} AS uuid),{event})"
    )
    .insert()
    .await?;
    Ok(())
}
pub(crate) async fn execute(s: &SessionIdentity, peer: &str, command: Command) -> laravel::Result<Outcome> {
    laravel::abort_unless(crate::config::alpha_web::operations_enabled(), 404)?;
    let job = command.job();
    laravel::abort_if(job.is_nil(), 422)?;
    let id = job.to_string();
    let session = &s.session_id;
    db::transaction(async |tx|{
        let p=lock_session(tx,s,peer).await?;
        let (offer,key)=load(tx,&p,&id).await?;
        match command{
            Command::Offer{..}=>Ok(Outcome::Offer(offer)),
            Command::Claim{signature,..}=>{
                laravel::abort_unless(offer.state=="pending_approval" && offer.dispatch_id.is_none(),409)?;
                crypto::verify(&key,&signature,&offer.proof_message())?;
                let dispatch_id=db::query!(tx,"UPDATE remote_job_intents SET state='claimed',mutation_managed=true,
                    managed_session_id=CAST({session} AS uuid),dispatch_id=gen_random_uuid(),claimed_at=statement_timestamp(),
                    lease_expires_at=statement_timestamp()+interval '120 seconds'
                    WHERE id=CAST({id} AS uuid) AND state='pending_approval' AND created_at>clock_timestamp()-interval '24 hours'
                    RETURNING dispatch_id::text").scalar::<String>().await?.or_abort(409)?;
                audit(tx,&id,"claimed").await?;
                #[cfg(feature = "qa-restricted-runtime")]
                crate::domains::jobs::services::authority::qa_pause_at_crash_boundary("mutation_claim_uncommitted", &id);
                Ok(Outcome::Lease(Lease{dispatch_id,expires_in:120}))
            },
            Command::Check{dispatch_id,..}=>{
                let dispatch=dispatch_id.to_string();
                let cancelled=db::query!(tx,"SELECT cancel_requested_at IS NOT NULL FROM remote_job_intents
                    WHERE id=CAST({id} AS uuid) AND state='claimed' AND mutation_managed
                    AND dispatch_id=CAST({dispatch} AS uuid) AND managed_session_id=CAST({session} AS uuid)
                    AND lease_expires_at>clock_timestamp() AND mutation_commit_at IS NULL").scalar::<bool>().await?.or_abort(409)?;
                Ok(if cancelled{Outcome::CancelRequested}else{Outcome::Current})
            },
            Command::Authorize{dispatch_id,..}=>{
                let dispatch=dispatch_id.to_string();
                let n=db::query!(tx,"UPDATE remote_job_intents SET mutation_commit_at=statement_timestamp()
                    WHERE id=CAST({id} AS uuid) AND state='claimed' AND mutation_managed
                    AND dispatch_id=CAST({dispatch} AS uuid) AND managed_session_id=CAST({session} AS uuid)
                    AND cancel_requested_at IS NULL AND mutation_commit_at IS NULL
                    AND lease_expires_at>clock_timestamp()+interval '10 seconds'").update().await?;
                laravel::abort_unless(n==1,409)?;
                audit(tx,&id,"mutation_commit_authorized").await?;
                #[cfg(feature = "qa-restricted-runtime")]
                crate::domains::jobs::services::authority::qa_pause_at_crash_boundary("mutation_authorize_uncommitted", &id);
                Ok(Outcome::Authorized)
            },
            Command::CancelAck{dispatch_id,..}|Command::Unknown{dispatch_id,..}=>{
                let state=if matches!(command,Command::CancelAck{..}){"cancelled"}else{"unknown"};
                let dispatch=dispatch_id.to_string();
                laravel::abort_unless(offer.dispatch_id.as_deref()==Some(dispatch.as_str()),409)?;
                if offer.state==state {return Ok(Outcome::Completion(Completion{state:state.into(),duplicate:true}));}
                let cancellation=state=="cancelled";
                let n=db::query!(tx,"UPDATE remote_job_intents SET state={state},finished_at=clock_timestamp()
                    WHERE id=CAST({id} AS uuid) AND state='claimed' AND mutation_managed
                    AND dispatch_id=CAST({dispatch} AS uuid) AND (NOT {cancellation} OR mutation_commit_at IS NULL)").update().await?;
                laravel::abort_unless(n==1,409)?;
                audit(tx,&id,state).await?;
                Ok(Outcome::Completion(Completion{state:state.into(),duplicate:false}))
            },
            Command::Complete{dispatch_id,receipt,..}=>{
                let dispatch=dispatch_id.to_string();
                laravel::abort_unless(offer.dispatch_id.as_deref()==Some(dispatch.as_str()),409)?;
                offer.validate_receipt(&receipt)?;
                let body=serde_json::to_string(&receipt).map_err(|_|laravel::abort(422))?;
                let digest=crypto::digest_hex(&body);
                let state=&receipt.state;
                if matches!(offer.state.as_str(),"succeeded"|"failed"){
                    let prior=db::query!(tx,"SELECT receipt_digest FROM remote_job_intents WHERE id=CAST({id} AS uuid)").scalar::<String>().await?.or_abort(409)?;
                    laravel::abort_unless(prior==digest && offer.state==*state,409)?;
                    return Ok(Outcome::Completion(Completion{state:state.clone(),duplicate:true}));
                }
                if offer.state=="cancelled"{
                    let prior=db::query!(tx,"SELECT mutation_cancelled_failure_digest FROM remote_job_intents WHERE id=CAST({id} AS uuid) AND mutation_cancelled_failure_digest IS NOT NULL").scalar::<String>().await?;
                    laravel::abort_unless(state=="failed" && prior.as_deref()==Some(digest.as_str()),409)?;
                    return Ok(Outcome::Completion(Completion{state:"cancelled".into(),duplicate:true}));
                }
                // Cancellation and completion serialize on the same row. A
                // trusted failed receipt proves the worker has stopped. Only
                // a pre-commit cancellation may win over that failure.
                if state=="failed"{
                    let cancelled=db::query!(tx,"UPDATE remote_job_intents SET state='cancelled',
                        mutation_cancelled_failure_digest={digest},finished_at=clock_timestamp()
                        WHERE id=CAST({id} AS uuid) AND state='claimed' AND mutation_managed
                        AND dispatch_id=CAST({dispatch} AS uuid) AND cancel_requested_at IS NOT NULL
                        AND mutation_commit_at IS NULL AND lease_expires_at>clock_timestamp()").update().await?;
                    if cancelled==1{
                        audit(tx,&id,"cancelled").await?;
                        return Ok(Outcome::Completion(Completion{state:"cancelled".into(),duplicate:false}));
                    }
                }
                let success=state=="succeeded";
                let n=db::query!(tx,"UPDATE remote_job_intents SET state={state},receipt=CAST({body} AS jsonb),
                    receipt_digest={digest},finished_at=clock_timestamp()
                    WHERE id=CAST({id} AS uuid) AND state='claimed' AND mutation_managed AND dispatch_id=CAST({dispatch} AS uuid)
                    AND lease_expires_at>clock_timestamp() AND cancel_requested_at IS NULL
                    AND (NOT {success} OR mutation_commit_at IS NOT NULL)").update().await?;
                laravel::abort_unless(n==1,409)?;
                audit(tx,&id,state).await?;
                #[cfg(feature = "qa-restricted-runtime")]
                if success {
                    crate::domains::jobs::services::authority::qa_pause_at_crash_boundary("mutation_completion_uncommitted", &id);
                }
                Ok(Outcome::Completion(Completion{state:state.clone(),duplicate:false}))
            },
        }
    }).await
}
