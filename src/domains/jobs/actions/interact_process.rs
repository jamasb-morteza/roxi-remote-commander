use crate::domains::{
    identity::actions::local_mcp,
    jobs::{
        actions::get_project_job::{self, Status},
        dto::process::Interaction,
    },
    projects::policies::project::validate_id,
};
use laravel::{db, prelude::*};

pub async fn execute(
    actor: u64,
    org: &str,
    project: &str,
    id: &str,
    interaction: Interaction,
) -> laravel::Result<Status> {
    laravel::abort_unless(crate::mcp::local_oauth::enabled(), 404)?;
    for v in [org, project, id] {
        validate_id(v)?;
    }
    let action = interaction.as_str();
    db::transaction(async |tx|{
        // Serialize intent changes before checking origin, as in managed GO.
        let found=db::query!(tx,"SELECT j.id::text FROM remote_job_intents j
            JOIN workspace_device_bindings b ON b.id=j.binding_id AND b.organization_id=j.organization_id AND b.project_id=j.project_id AND b.device_id=j.device_id
            JOIN workspace_grants g ON g.binding_id=b.id AND g.organization_id=b.organization_id AND g.project_id=b.project_id AND g.user_id={actor}
            JOIN project_memberships m ON m.project_id=j.project_id AND m.organization_id=j.organization_id AND m.user_id={actor}
            JOIN organization_memberships om ON om.organization_id=j.organization_id AND om.user_id={actor}
            JOIN users u ON u.id={actor} JOIN devices d ON d.id=j.device_id AND d.organization_id=j.organization_id
            JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id
            JOIN project_machine_context mc ON mc.project_id=j.project_id AND mc.organization_id=j.organization_id AND mc.device_id=j.device_id
            WHERE j.id=CAST({id} AS uuid) AND j.organization_id=CAST({org} AS uuid) AND j.project_id=CAST({project} AS uuid)
            AND j.actor_id={actor} AND j.operation->>'kind'='start_process' AND (j.operation->>'recipe'='workspace_probe_hold_v1' OR (j.operation->>'recipe' IN ('workspace_manifest_check_v1','workspace_executable_v1','owner_shell_v1','verify_v1','git_ops_v1','patch_verify_v1','service_inspect_v1') AND {action}='stop'))
            AND b.state='pending' AND (g.capabilities @> jsonb_build_array('execute') OR g.capability='execute') AND m.role IN ('owner','developer') AND u.email_verified_at IS NOT NULL
            AND d.revoked_at IS NULL AND p.revoked_at IS NULL AND mc.environment IN ('development','testing')
            AND j.project_target->>'environment' IN ('development','testing')
            AND (j.project_target->'workspace'->>'requested_capability'='execute' OR COALESCE(j.project_target->'workspace'->'requested_capabilities', '[]'::jsonb) @> jsonb_build_array('execute'))
            AND j.project_target->'workspace'->>'requested_root'=b.requested_root
            AND j.project_target->'workspace'->>'workspace_id'=b.workspace_id::text
            FOR UPDATE OF j FOR SHARE OF b,g,m,om,u,mc").scalar::<String>().await?.or_abort(404)?;
        let origin=local_mcp::process_origin(actor,org).await?;
        let grant=origin.grant_id;
        let binding=&origin.binding_id;
        local_mcp::verify_process_origin(&found).await?;
        let allowed=db::query!(tx,"SELECT process_managed AND state='claimed' AND process_authorized_at IS NOT NULL
            AND lease_expires_at>clock_timestamp() AND process_oauth_grant_id={grant}
            AND process_oauth_binding_id=CAST({binding} AS uuid)
            AND (process_control_request IS DISTINCT FROM 'stop' OR {action}='stop')
            AND ({action}='stop' OR process_observed_stdout<>'')
            FROM remote_job_intents WHERE id=CAST({id} AS uuid)").scalar::<bool>().await?.unwrap_or(false);
        laravel::abort_unless(allowed,409)?;
        let n=db::query!(tx,"UPDATE remote_job_intents SET process_control_request={action},process_continue_requested=process_continue_requested OR {action}='continue'
            WHERE id=CAST({id} AS uuid) AND process_control_request IS DISTINCT FROM {action}").update().await?;
        if n==1{
            let event=if action=="stop"{"process_stop_requested"}else{"process_continue_requested"};
            db::query!(tx,"INSERT INTO remote_job_intent_events(intent_id,event) VALUES(CAST({id} AS uuid),{event})").insert().await?;
        }
        get_project_job::status(actor,org,project,id).await
    }).await
}
