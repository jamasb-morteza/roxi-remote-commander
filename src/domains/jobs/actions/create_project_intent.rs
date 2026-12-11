use crate::domains::{
    jobs::{
        actions::create_intent,
        dto::intent::{CreateIntent, Intent, Operation},
    },
    projects::{
        actions::project_context,
        dto::context::{ResolvedTarget, TargetSelector},
    },
};
use laravel::{db, prelude::*};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct RoutedIntent {
    pub intent: Intent,
    pub target: ResolvedTarget,
}

/// Resolve exactly one granted target. Only a durable pending intent is
/// created; the existing claim/consent/transport gates still own execution.
pub async fn execute(
    actor: u64,
    org: &str,
    project: &str,
    target: TargetSelector,
    request_id: String,
    operation: Operation,
) -> laravel::Result<RoutedIntent> {
    execute_with_origin(actor, org, project, target, request_id, operation, None).await
}

pub(crate) async fn execute_with_origin(
    actor: u64,
    org: &str,
    project: &str,
    target: TargetSelector,
    request_id: String,
    operation: Operation,
    origin: Option<&crate::domains::jobs::dto::process::OAuthOrigin>,
) -> laravel::Result<RoutedIntent> {
    db::transaction(async |_tx| {
        let resolved = project_context::resolve(actor, org, project, &target).await?;
        let intent = create_intent::execute_with_target(
            actor,
            &resolved.organization_id,
            &resolved.project_id,
            CreateIntent {
                binding_id: resolved.workspace.binding_id.clone(),
                request_id,
                operation,
            },
            Some(&resolved),
            origin,
        )
        .await?;
        // Exact retries return the original snapshot; never rewrite history.
        // Legacy intents without a routing snapshot are not project-route replays.
        let saved = intent.project_target.clone().or_abort(409)?;
        let saved: ResolvedTarget = serde_json::from_value(saved).map_err(|_| laravel::abort(500))?;
        Ok(RoutedIntent { intent, target: saved })
    })
    .await
}
