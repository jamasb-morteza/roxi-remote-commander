//! Loopback acceptance lane. Current certificate, execute grant and originating
//! OAuth authority are independently required at the release boundary.
use crate::domains::{
    connections::dto::session::SessionIdentity,
    credentials::dto::credential::DevicePrincipal,
    devices::services::enrollment_crypto as crypto,
    identity::actions::local_mcp,
    jobs::{
        actions::managed_read::lock_session,
        dto::{
            managed_process::{Command, Outcome, ProcessOffer},
            read_lease::{Completion, Lease, OfferRow},
        },
    },
};
use laravel::{db, prelude::*};

#[derive(db::FromRow)]
struct ExecutableObserved {
    stdout: String,
    stderr: String,
    authorized: bool,
}
async fn load(
    tx: &mut db::AnyTransaction<'_>,
    p: &DevicePrincipal,
    id: &str,
) -> laravel::Result<(ProcessOffer, String)> {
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
        AND b.state='pending' AND (g.capabilities @> jsonb_build_array('execute') OR g.capability='execute') AND m.role IN ('owner','developer') AND u.email_verified_at IS NOT NULL AND d.revoked_at IS NULL
        AND mc.environment IN ('development','testing') AND j.project_target->>'environment' IN ('development','testing')
        AND (j.project_target->'workspace'->>'requested_capability'='execute' OR COALESCE(j.project_target->'workspace'->'requested_capabilities', '[]'::jsonb) @> jsonb_build_array('execute'))
        AND j.project_target->'workspace'->>'requested_root'=b.requested_root
        AND j.project_target->'workspace'->>'workspace_id'=b.workspace_id::text
        AND j.operation->>'kind'='start_process' AND j.process_oauth_binding_id IS NOT NULL AND j.process_oauth_grant_id IS NOT NULL
        FOR UPDATE OF j FOR SHARE OF b,g,m,om,u,mc").select_one_as().await?.or_abort(404)?;
    let key = row.public_key.clone();
    Ok((ProcessOffer::from_row(row)?, key))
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
    laravel::abort_unless(crate::mcp::local_oauth::enabled(), 404)?;
    let job = command.job();
    laravel::abort_if(job.is_nil(), 422)?;
    let id = job.to_string();
    let session = &s.session_id;
    db::transaction(async |tx|{
        let p=lock_session(tx,s,peer).await?;
        let (offer,key)=load(tx,&p,&id).await?;
        let recovery=matches!(&command,Command::RecoverOutput{..});
        match command{
            Command::Offer{..}=>{
                if offer.state=="pending_approval"{local_mcp::verify_process_origin(&id).await?;}
                Ok(Outcome::Offer(offer))
            },
            Command::Claim{signature,..}=>{
                laravel::abort_unless(offer.state=="pending_approval"&&offer.dispatch_id.is_none(),409)?;
                local_mcp::verify_process_origin(&id).await?;
                crypto::verify(&key,&signature,&offer.proof_message())?;
                let lease_secs: i32 = if offer.owner_shell() {
                    if let crate::domains::jobs::dto::intent::Operation::StartProcess { runtime_ms, .. } = &offer.operation {
                        (((*runtime_ms as i32) + 999) / 1000 + 90).max(120)
                    } else {
                        120
                    }
                } else {
                    120
                };
                let dispatch_id=db::query!(tx,"UPDATE remote_job_intents SET state='claimed',process_managed=true,
                    managed_session_id=CAST({session} AS uuid),dispatch_id=gen_random_uuid(),claimed_at=statement_timestamp(),
                    lease_expires_at=statement_timestamp()+make_interval(secs => CAST({lease_secs} AS double precision))
                    WHERE id=CAST({id} AS uuid) AND state='pending_approval' AND created_at>clock_timestamp()-interval '24 hours'
                    RETURNING dispatch_id::text").scalar::<String>().await?.or_abort(409)?;
                audit(tx,&id,"claimed").await?;
                Ok(Outcome::Lease(Lease{dispatch_id,expires_in:lease_secs as u32}))
            },
            Command::Check{dispatch_id,..}=>{
                let dispatch=dispatch_id.to_string();
                let cancelled=db::query!(tx,"SELECT cancel_requested_at IS NOT NULL FROM remote_job_intents
                    WHERE id=CAST({id} AS uuid) AND state='claimed' AND process_managed
                    AND dispatch_id=CAST({dispatch} AS uuid) AND managed_session_id=CAST({session} AS uuid)
                    AND lease_expires_at>clock_timestamp() AND process_authorized_at IS NULL").scalar::<bool>().await?.or_abort(409)?;
                if !cancelled{local_mcp::verify_process_origin(&id).await?;}
                Ok(if cancelled{Outcome::CancelRequested}else{Outcome::Current})
            },
            Command::Authorize{dispatch_id,..}=>{
                let dispatch=dispatch_id.to_string();
                local_mcp::verify_process_origin(&id).await?;
                let n=db::query!(tx,"UPDATE remote_job_intents SET process_authorized_at=statement_timestamp()
                    WHERE id=CAST({id} AS uuid) AND state='claimed' AND process_managed
                    AND dispatch_id=CAST({dispatch} AS uuid) AND managed_session_id=CAST({session} AS uuid)
                    AND cancel_requested_at IS NULL AND process_authorized_at IS NULL
                    AND lease_expires_at>clock_timestamp()+interval '10 seconds'").update().await?;
                laravel::abort_unless(n==1,409)?;
                audit(tx,&id,"process_authorized").await?;
                #[cfg(feature = "qa-restricted-runtime")]
                crate::domains::jobs::services::authority::qa_pause_at_crash_boundary("go_uncommitted", &id);
                Ok(Outcome::Authorized)
            },
            Command::PollControl{dispatch_id,..}=>{
                let dispatch=dispatch_id.to_string();
                local_mcp::verify_process_origin(&id).await?;
                let action=db::query!(tx,"SELECT COALESCE(process_control_request,'current') FROM remote_job_intents
                    WHERE id=CAST({id} AS uuid) AND state='claimed' AND process_managed
                    AND operation->>'recipe' IN ('workspace_probe_hold_v1','workspace_manifest_check_v1','workspace_executable_v1','owner_shell_v1','verify_v1','git_ops_v1','patch_verify_v1','service_inspect_v1') AND process_authorized_at IS NOT NULL
                    AND dispatch_id=CAST({dispatch} AS uuid) AND (managed_session_id=CAST({session} AS uuid) OR operation->>'recipe'='owner_shell_v1')
                    AND lease_expires_at>clock_timestamp()").scalar::<String>().await?.or_abort(409)?;
                Ok(match action.as_str(){"continue"=>Outcome::ContinueRequested,"stop"=>Outcome::StopRequested,"current"=>Outcome::Current,_=>return Err(laravel::abort(409))})
            },
            Command::Output{dispatch_id,stderr,cursor,data,..}|Command::RecoverOutput{dispatch_id,stderr,cursor,data,..}=>{

                let dispatch=dispatch_id.to_string();
                offer.validate_output_chunk(stderr,cursor,&data)?;
                local_mcp::verify_process_origin(&id).await?;
                let prior=db::query!(tx,"SELECT CASE WHEN {stderr} THEN process_observed_stderr ELSE process_observed_stdout END FROM remote_job_intents
                    WHERE id=CAST({id} AS uuid) AND state='claimed' AND process_managed
                    AND process_authorized_at IS NOT NULL AND cancel_requested_at IS NULL
                    AND dispatch_id=CAST({dispatch} AS uuid) AND (
                       (NOT {recovery} AND managed_session_id=CAST({session} AS uuid))
                       OR ({recovery} AND managed_session_id<>CAST({session} AS uuid) AND operation->>'recipe' IN ('workspace_probe_dual_v1','workspace_manifest_check_v1','workspace_executable_v1','owner_shell_v1','verify_v1','git_ops_v1','patch_verify_v1','service_inspect_v1')))
                    AND lease_expires_at>clock_timestamp()").scalar::<String>().await?.or_abort(409)?;
                let start=cursor as usize;
                let end=start+data.len();
                let mut data=data;
                if start<prior.len(){
                    let common=end.min(prior.len());
                    laravel::abort_unless(prior.get(start..common).is_some_and(|prefix| Some(prefix)==data.get(..common-start)),409)?;
                    if end<=prior.len(){return Ok(Outcome::OutputAccepted{next_cursor:end as u32});}
                    laravel::abort_unless(recovery && offer.streaming_freeform(),409)?;
                    data=data.get(common-start..).ok_or_else(||laravel::abort(409))?.to_owned();
                } else {
                    laravel::abort_unless(start==prior.len(),409)?;
                }
                let n=db::query!(tx,"UPDATE remote_job_intents SET process_observed_stdout=process_observed_stdout||CASE WHEN {stderr} THEN '' ELSE {data} END,process_observed_stderr=process_observed_stderr||CASE WHEN {stderr} THEN {data} ELSE '' END
                    WHERE id=CAST({id} AS uuid) AND state='claimed' AND lease_expires_at>clock_timestamp()").update().await?;
                laravel::abort_unless(n==1,409)?;
                #[cfg(feature = "qa-restricted-runtime")]
                if !recovery {
                    crate::domains::jobs::services::authority::qa_pause_at_crash_boundary(
                        if stderr {"stderr_uncommitted"} else {"stdout_uncommitted"}, &id);
                    if offer.executable() && !stderr && cursor > 0 {
                        crate::domains::jobs::services::authority::qa_pause_at_crash_boundary(
                            "executable_stdout_after_prefix_uncommitted", &id);
                    }
                }
                Ok(Outcome::OutputAccepted{next_cursor:end as u32})
            },
            Command::CancelAck{dispatch_id,..}|Command::Unknown{dispatch_id,..}=>{
                let state=if matches!(command,Command::CancelAck{..}){"cancelled"}else{"unknown"};
                let dispatch=dispatch_id.to_string();
                laravel::abort_unless(offer.dispatch_id.as_deref()==Some(dispatch.as_str()),409)?;
                if offer.state==state{return Ok(Outcome::Completion(Completion{state:state.into(),duplicate:true}));}
                let n=db::query!(tx,"UPDATE remote_job_intents SET state={state},finished_at=clock_timestamp()
                    WHERE id=CAST({id} AS uuid) AND state='claimed' AND process_managed
                    AND dispatch_id=CAST({dispatch} AS uuid) AND ({state}='unknown' OR lease_expires_at>clock_timestamp())").update().await?;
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
                    laravel::abort_unless(prior==digest&&offer.state==*state,409)?;
                    return Ok(Outcome::Completion(Completion{state:state.clone(),duplicate:true}));
                }
                if offer.state=="cancelled"{
                    let prior=db::query!(tx,"SELECT process_cancelled_failure_digest FROM remote_job_intents WHERE id=CAST({id} AS uuid) AND process_cancelled_failure_digest IS NOT NULL").scalar::<String>().await?;
                    laravel::abort_unless(state=="failed"&&prior.as_deref()==Some(digest.as_str()),409)?;
                    return Ok(Outcome::Completion(Completion{state:"cancelled".into(),duplicate:true}));
                }
                if state=="failed"{
                    let n=db::query!(tx,"UPDATE remote_job_intents SET state='cancelled',process_cancelled_failure_digest={digest},finished_at=clock_timestamp()
                        WHERE id=CAST({id} AS uuid) AND state='claimed' AND process_managed AND dispatch_id=CAST({dispatch} AS uuid)
                        AND process_authorized_at IS NULL AND cancel_requested_at IS NOT NULL AND lease_expires_at>clock_timestamp()").update().await?;
                    if n==1{
                        audit(tx,&id,"cancelled").await?;
                        return Ok(Outcome::Completion(Completion{state:"cancelled".into(),duplicate:false}));
                    }
                }
                let success=state=="succeeded";
                if offer.streaming_freeform() {
                    let observed:ExecutableObserved=db::query!(tx,"SELECT process_observed_stdout AS stdout,process_observed_stderr AS stderr,process_authorized_at IS NOT NULL AS authorized FROM remote_job_intents WHERE id=CAST({id} AS uuid)").select_one_as().await?.or_abort(409)?;
                    laravel::abort_unless(observed.authorized && receipt.stdout==observed.stdout && receipt.stderr==observed.stderr,409)?;
                }
                let n=db::query!(tx,"UPDATE remote_job_intents SET state={state},receipt=CAST({body} AS jsonb),
                    receipt_digest={digest},finished_at=clock_timestamp()
                    WHERE id=CAST({id} AS uuid) AND state='claimed' AND process_managed AND dispatch_id=CAST({dispatch} AS uuid)
                    AND lease_expires_at>clock_timestamp() AND cancel_requested_at IS NULL
                    AND (NOT {success} OR (process_authorized_at IS NOT NULL AND (operation->>'recipe' IS DISTINCT FROM 'workspace_probe_hold_v1' OR process_continue_requested)))").update().await?;
                laravel::abort_unless(n==1,409)?;
                audit(tx,&id,state).await?;
                Ok(Outcome::Completion(Completion{state:state.clone(),duplicate:false}))
            }
        }
    }).await
}
