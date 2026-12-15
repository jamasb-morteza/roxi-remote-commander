use crate::{
    domains::jobs::{
        actions::{cancel_intent, create_intent, create_project_intent, list_intents},
        dto::intent::{CreateIntent, Operation, ReadIntentInput, RoutedReadIntentInput},
    },
    models::User,
};
use laravel::{
    auth::Authenticated,
    inertia::{self, Page, props},
    prelude::*,
};
fn back(org: &str, project: &str) -> Redirect {
    Redirect::to(format!("/organizations/{org}/projects/{project}/jobs"))
}
pub async fn show(
    user: Authenticated<User>,
    Params((org, project)): Params<(String, String)>,
) -> laravel::Result<Page> {
    let intents = list_intents::execute(user.id, &org, &project).await?;
    let detail = crate::domains::projects::actions::show_project::execute(user.id, &org, &project).await?;
    let request_quota = if user.email_verified_at.is_some() {
        Some(crate::domains::quota::actions::request_quota::own_usage(user.id, &org).await?)
    } else {
        None
    };
    let context = if user.email_verified_at.is_some() {
        Some(crate::domains::projects::actions::project_context::get(user.id, &org, &project).await?)
    } else {
        None
    };
    Ok(inertia::render(
        "JobIntents",
        props! {organizationId=>org,project=>detail.project,projectContext=>context,intents=>intents,requestQuota=>request_quota,canSubmit=>user.email_verified_at.is_some(),operationsEnabled=>crate::config::alpha_web::operations_enabled()},
    ))
}
pub async fn store(
    user: Authenticated<User>,
    Params((org, project)): Params<(String, String)>,
    Valid(input): Valid<ReadIntentInput>,
) -> laravel::Result<Redirect> {
    create_intent::execute(
        user.id,
        &org,
        &project,
        CreateIntent {
            binding_id: input.binding_id,
            request_id: input.request_id,
            operation: Operation::ReadFile {
                path: input.path,
                offset: None,
                length: None,
            },
        },
    )
    .await?;
    Ok(back(&org, &project))
}
pub async fn store_routed(
    user: Authenticated<User>,
    Params((org, project)): Params<(String, String)>,
    Valid(input): Valid<RoutedReadIntentInput>,
) -> laravel::Result<Redirect> {
    create_project_intent::execute(
        user.id,
        &org,
        &project,
        crate::domains::projects::dto::context::TargetSelector {
            machine: input.machine,
            workspace: input.workspace,
        },
        input.request_id,
        Operation::ReadFile {
            path: input.path,
            offset: None,
            length: None,
        },
    )
    .await?;
    Ok(back(&org, &project))
}

pub async fn cancel(
    user: Authenticated<User>,
    Params((org, project, id)): Params<(String, String, String)>,
) -> laravel::Result<Redirect> {
    cancel_intent::execute(user.id, &org, &project, &id).await?;
    Ok(back(&org, &project))
}

pub async fn result(
    user: Authenticated<User>,
    Params((org, project, id)): Params<(String, String, String)>,
) -> laravel::Result<Page> {
    let (receipt, project_target) =
        crate::domains::jobs::actions::show_receipt::execute_with_target(user.id, &org, &project, &id).await?;
    Ok(inertia::render(
        "JobResult",
        props! {organizationId=>org,projectId=>project,jobId=>id,receipt=>receipt,projectTarget=>project_target},
    )
    .with_header("cache-control", "no-store, private"))
}
