use crate::{
    domains::jobs::{
        actions::{cancel_intent, create_intent, list_intents},
        dto::intent::{CreateIntent, Operation, ReadIntentInput},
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
    let actor = user.id.to_string();
    let bindings: Vec<_> = detail
        .bindings
        .into_iter()
        .filter(|b| b.state == "pending" && detail.grants.iter().any(|g| g.binding_id == b.id && g.user_id == actor))
        .collect();
    Ok(inertia::render(
        "JobIntents",
        props! {organizationId=>org,project=>detail.project,bindings=>bindings,intents=>intents,requestQuota=>request_quota,canSubmit=>user.email_verified_at.is_some()},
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
            operation: Operation::ReadFile { path: input.path },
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
    let receipt = crate::domains::jobs::actions::show_receipt::execute(user.id, &org, &project, &id).await?;
    Ok(inertia::render(
        "JobResult",
        props! {organizationId=>org,projectId=>project,jobId=>id,receipt=>receipt},
    )
    .with_header("cache-control", "no-store, private"))
}
