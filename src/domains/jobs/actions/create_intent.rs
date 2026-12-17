use crate::domains::{
    devices::services::enrollment_crypto as crypto,
    jobs::dto::intent::{CreateIntent, Intent},
    projects::{dto::context::ResolvedTarget, policies::project::validate_id},
    quota::actions::request_quota,
};
use laravel::{db, prelude::*};
/// Durable intent only. Pending bindings cannot be dispatched. No command execution.
pub async fn execute(actor: u64, org: &str, project: &str, input: CreateIntent) -> laravel::Result<Intent> {
    execute_with_target(actor, org, project, input, None, None).await
}
pub(crate) async fn execute_with_target(
    actor: u64,
    org: &str,
    project: &str,
    mut input: CreateIntent,
    target: Option<&ResolvedTarget>,
    origin: Option<&crate::domains::jobs::dto::process::OAuthOrigin>,
) -> laravel::Result<Intent> {
    let project_target = target
        .map(serde_json::to_string)
        .transpose()
        .map_err(|_| laravel::abort(500))?;

    for id in [org, project, &input.binding_id] {
        validate_id(id)?;
    }
    input.operation.normalize();
    input.operation.validate()?;
    if matches!(
        &input.operation,
        crate::domains::jobs::dto::intent::Operation::StartProcess {
            recipe: crate::domains::jobs::dto::process::ProcessRecipe::WorkspaceExecutableV1
                | crate::domains::jobs::dto::process::ProcessRecipe::OwnerShellV1
                | crate::domains::jobs::dto::process::ProcessRecipe::VerifyV1
                | crate::domains::jobs::dto::process::ProcessRecipe::GitOpsV1
                | crate::domains::jobs::dto::process::ProcessRecipe::PatchVerifyV1
                | crate::domains::jobs::dto::process::ProcessRecipe::ServiceInspectV1,
            ..
        }
    ) {
        #[cfg(feature = "local-mcp-oauth")]
        laravel::abort_unless(origin.is_some() && crate::mcp::local_oauth::enabled(), 404)?;
        #[cfg(not(feature = "local-mcp-oauth"))]
        return Err(laravel::abort(404));
    }
    let mutation = input.operation.is_mutation();
    let process = input.operation.is_process();
    laravel::abort_unless(origin.is_none() || process, 422)?;
    let oauth_binding = origin.map(|o| o.binding_id.as_str());
    let oauth_grant = origin.map(|o| o.grant_id);
    if process
        && !(crate::config::alpha_web::operations_enabled()
            && target.is_some_and(|t| {
                (t.workspace.requested_capability == "execute"
                    || t.workspace.requested_capabilities.iter().any(|c| c == "execute"))
                    && matches!(t.environment.as_deref(), Some("development" | "testing"))
            }))
    {
        return Err(laravel::abort_with(404, "execute_permission_required"));
    }
    if matches!(
        &input.operation,
        crate::domains::jobs::dto::intent::Operation::ListDirectory { .. }
            | crate::domains::jobs::dto::intent::Operation::ReadMultipleFiles { .. }
            | crate::domains::jobs::dto::intent::Operation::GetFileInfo { .. }
            | crate::domains::jobs::dto::intent::Operation::GetRepoBrief { .. }
            | crate::domains::jobs::dto::intent::Operation::GetCodeOutline { .. }
            | crate::domains::jobs::dto::intent::Operation::ReadSymbol { .. }
    ) {
        laravel::abort_unless(crate::config::alpha_web::operations_enabled() && target.is_some(), 404)?;
    }
    // Pending mutation contracts are available only when operations are enabled.
    // No unscoped legacy submission or dispatch.
    if mutation
        && !(crate::config::alpha_web::operations_enabled()
            && target.is_some_and(|t| {
                (t.workspace.requested_capability == "write"
                    || t.workspace.requested_capabilities.iter().any(|c| c == "write"))
                    && matches!(t.environment.as_deref(), Some("development" | "testing"))
            }))
    {
        return Err(laravel::abort_with(404, "write_permission_required"));
    }
    let operation = serde_json::to_string(&input.operation).map_err(|_| laravel::abort(422))?;
    if operation.len() > 16384 {
        return Err(laravel::abort_with(422, "operation_payload_too_large"));
    }
    let digest = crypto::digest_hex(&operation);
    let binding = uuid::Uuid::parse_str(&input.binding_id).map_err(|_| laravel::abort(422))?;
    let request =
        uuid::Uuid::parse_str(&input.request_id).map_err(|_| laravel::abort_with(422, "invalid_request_id"))?;
    if binding.is_nil() {
        return Err(laravel::abort(422));
    }
    if request.is_nil() {
        return Err(laravel::abort_with(422, "invalid_request_id"));
    }
    let binding = &binding.to_string();
    let request = &request.to_string();
    db::transaction(async |tx|{
  // Serialize all submissions to a binding. Read grants and membership are explicit, not inferred from ownership.
  let device=db::query!(tx,"SELECT b.device_id::text FROM workspace_device_bindings b JOIN workspace_grants g ON g.binding_id=b.id AND g.organization_id=b.organization_id AND g.project_id=b.project_id JOIN project_memberships m ON m.project_id=b.project_id AND m.organization_id=b.organization_id AND m.user_id=g.user_id JOIN users u ON u.id=g.user_id JOIN devices d ON d.id=b.device_id AND d.organization_id=b.organization_id WHERE b.id=CAST({binding} AS uuid) AND b.organization_id=CAST({org} AS uuid) AND b.project_id=CAST({project} AS uuid) AND b.state='pending' AND g.user_id={actor} AND u.email_verified_at IS NOT NULL AND d.revoked_at IS NULL AND (NOT {mutation} OR ((g.capabilities @> jsonb_build_array('write') OR g.capability='write') AND m.role IN ('owner','developer'))) AND (NOT {process} OR ((g.capabilities @> jsonb_build_array('execute') OR g.capability='execute') AND m.role IN ('owner','developer'))) FOR UPDATE OF b FOR SHARE OF g,m,u,d").scalar::<String>().await?.or_abort(404)?;
  if let Some(target)=target {laravel::abort_unless(target.device_id==device && target.workspace.binding_id==*binding && target.organization_id==org && target.project_id==project,409)?;}
  if process {
    // Recheck the live machine environment under a shared lock; the
    // routing snapshot alone is not current authorization.
    let environment=db::query!(tx,"SELECT c.environment FROM project_machine_context c JOIN devices d ON d.id=c.device_id AND d.organization_id=c.organization_id JOIN agent_profiles p ON p.id=d.profile_id AND p.organization_id=d.organization_id JOIN organization_memberships om ON om.organization_id=c.organization_id AND om.user_id={actor} WHERE c.organization_id=CAST({org} AS uuid) AND c.project_id=CAST({project} AS uuid) AND c.device_id=CAST({device} AS uuid) AND p.revoked_at IS NULL FOR SHARE OF c,p,om").scalar::<String>().await?.or_abort(404)?;
    if !matches!(environment.as_str(),"development"|"testing") {
        return Err(laravel::abort_with(404, "execute_permission_required"));
    }
  }
  request_quota::lock(tx,org,actor).await?;
  let prior:Option<Intent>=db::query!(tx,"SELECT id::text AS id,state,binding_id::text AS binding_id,request_id::text AS request_id,operation_digest,project_target FROM remote_job_intents WHERE organization_id=CAST({org} AS uuid) AND project_id=CAST({project} AS uuid) AND actor_id={actor} AND request_id=CAST({request} AS uuid)").select_one_as().await?;
  if let Some(prior)=prior{
    if !(prior.binding_id==*binding && prior.operation_digest==digest) {
        return Err(laravel::abort_with(409, "request_id_conflict"));
    }
    if process {
        let id=&prior.id;
        let same=db::query!(tx,"SELECT process_oauth_binding_id IS NOT DISTINCT FROM CAST({oauth_binding} AS uuid) AND process_oauth_grant_id IS NOT DISTINCT FROM CAST({oauth_grant} AS bigint) FROM remote_job_intents WHERE id=CAST({id} AS uuid)").scalar::<bool>().await?.unwrap_or(false);
        if !same {
            return Err(laravel::abort_with(409, "request_id_conflict"));
        }
    }
    return Ok(prior)
  }
  let count=db::query!(tx,"SELECT count(*) FROM remote_job_intents WHERE binding_id=CAST({binding} AS uuid) AND state='pending_approval'").scalar::<i64>().await?.unwrap_or(0);
  if count>=100 {return Err(laravel::abort_with(429,"pending_request_capacity_exceeded"));}
  let total=db::query!(tx,"SELECT count(*) FROM remote_job_intents WHERE binding_id=CAST({binding} AS uuid)").scalar::<i64>().await?.unwrap_or(0);
  if total>=10000 {return Err(laravel::abort_with(429,"binding_history_capacity_exceeded"));}
  let usage=request_quota::snapshot(tx,org,actor).await?;
  if usage.exhausted(){return Err(laravel::abort_with(429,"request_quota_exhausted"));}
  let accepted_at=&usage.accepted_at;
  let intent:Intent=db::query!(tx,"INSERT INTO remote_job_intents(organization_id,project_id,binding_id,device_id,actor_id,request_id,operation_digest,operation,created_at,project_target,process_oauth_binding_id,process_oauth_grant_id) VALUES(CAST({org} AS uuid),CAST({project} AS uuid),CAST({binding} AS uuid),CAST({device} AS uuid),{actor},CAST({request} AS uuid),{digest},CAST({operation} AS jsonb),CAST({accepted_at} AS timestamptz),CAST({project_target} AS jsonb),CAST({oauth_binding} AS uuid),{oauth_grant}) ON CONFLICT(organization_id,project_id,actor_id,request_id) DO NOTHING RETURNING id::text AS id,state,binding_id::text AS binding_id,request_id::text AS request_id,operation_digest,project_target").select_one_as().await?.or_abort(409)?;
  let id=&intent.id;
  db::query!(tx,"INSERT INTO remote_job_intent_events(intent_id,event) VALUES(CAST({id} AS uuid),'created')").insert().await?;
  Ok(intent)
 }).await
}
