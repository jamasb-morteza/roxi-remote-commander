use crate::{
    domains::{
        devices::actions::list_devices,
        organizations::actions::{list_members, list_organizations},
        projects::{
            actions::{
                create_project, create_workspace, delete_project, manage_binding, manage_grant, manage_member,
                quick_folder, rename_project, show_project, transfer_project,
            },
            dto::{
                context::MachineContextInput,
                project::{
                    BindingInput, CreateNamedResource, GrantInput, ProjectMemberInput, QuickFolderInput,
                    TransferProjectInput,
                },
            },
        },
    },
    models::User,
};
use laravel::{
    auth::Authenticated,
    inertia::{self, Page, props},
    prelude::*,
};
fn back(org: &str, project: &str) -> Redirect {
    Redirect::to(format!("/organizations/{org}/projects/{project}"))
}
pub async fn store(
    user: Authenticated<User>,
    Params(org): Params<String>,
    Valid(input): Valid<CreateNamedResource>,
) -> laravel::Result<Redirect> {
    let id = create_project::execute(user.id, &org, &input.name).await?;
    Ok(back(&org, &id))
}
pub async fn rename(
    user: Authenticated<User>,
    Params((org, id)): Params<(String, String)>,
    Valid(input): Valid<CreateNamedResource>,
) -> laravel::Result<Redirect> {
    rename_project::execute(user.id, &org, &id, &input.name).await?;
    Ok(back(&org, &id))
}
pub async fn transfer(
    user: Authenticated<User>,
    Params((org, id)): Params<(String, String)>,
    Valid(input): Valid<TransferProjectInput>,
) -> laravel::Result<Redirect> {
    transfer_project::execute(user.id, &org, &id, &input.target_organization_id).await?;
    Ok(Redirect::to(format!(
        "/organizations/{}/projects/{id}",
        input.target_organization_id
    )))
}
pub async fn destroy(
    user: Authenticated<User>,
    Params((org, id)): Params<(String, String)>,
) -> laravel::Result<Redirect> {
    delete_project::execute(user.id, &org, &id).await?;
    Ok(Redirect::to(format!("/organizations/{org}")))
}
pub async fn show(user: Authenticated<User>, Params((org, id)): Params<(String, String)>) -> laravel::Result<Page> {
    let detail = show_project::execute(user.id, &org, &id).await?;
    let can_manage = user.email_verified_at.is_some() && detail.project.role == "owner";
    let (eligible_members, devices) = if can_manage {
        (
            list_members::execute(user.id, &org).await?,
            list_devices::execute(user.id, &org).await?,
        )
    } else {
        (vec![], vec![])
    };
    let machines = if can_manage {
        crate::domains::projects::actions::manage_machine::list(user.id, &org, &id).await?
    } else {
        vec![]
    };
    let transfer_organizations = if can_manage {
        list_organizations::execute(user.id)
            .await?
            .into_iter()
            .filter(|o| o.id != org && matches!(o.role.as_str(), "owner" | "admin"))
            .collect::<Vec<_>>()
    } else {
        vec![]
    };
    let context = if user.email_verified_at.is_some() {
        Some(crate::domains::projects::actions::project_context::get(user.id, &org, &id).await?)
    } else {
        None
    };
    Ok(inertia::render(
        "Project",
        props! { organizationId => org, detail => detail, canManage => can_manage, eligibleMembers => eligible_members, devices => devices, machines => machines, transferOrganizations => transfer_organizations, projectContext => context, operationsEnabled => crate::config::alpha_web::operations_enabled() },
    ))
}
pub async fn set_member(
    user: Authenticated<User>,
    Params((org, id)): Params<(String, String)>,
    Valid(input): Valid<ProjectMemberInput>,
) -> laravel::Result<Redirect> {
    manage_member::set(user.id, &org, &id, &input.user_id, &input.role).await?;
    Ok(back(&org, &id))
}
pub async fn remove_member(
    user: Authenticated<User>,
    Params((org, id, target)): Params<(String, String, String)>,
) -> laravel::Result<Redirect> {
    manage_member::remove(user.id, &org, &id, &target).await?;
    Ok(back(&org, &id))
}
pub async fn workspace(
    user: Authenticated<User>,
    Params((org, id)): Params<(String, String)>,
    Valid(input): Valid<CreateNamedResource>,
) -> laravel::Result<Redirect> {
    create_workspace::execute(user.id, &org, &id, &input.name).await?;
    Ok(back(&org, &id))
}
pub async fn add_folder(
    user: Authenticated<User>,
    Params((org, id)): Params<(String, String)>,
    Valid(input): Valid<QuickFolderInput>,
) -> laravel::Result<Redirect> {
    quick_folder::execute_with_capabilities(
        user.id,
        &org,
        &id,
        &input.name,
        &input.device_id,
        &input.requested_root,
        input.capability.as_deref(),
        input.capabilities.as_deref(),
    )
    .await?;
    Ok(back(&org, &id))
}
pub async fn bind(
    user: Authenticated<User>,
    Params((org, id, workspace)): Params<(String, String, String)>,
    Valid(input): Valid<BindingInput>,
) -> laravel::Result<Redirect> {
    manage_binding::create(user.id, &org, &id, &workspace, &input.device_id, &input.requested_root).await?;
    Ok(back(&org, &id))
}
pub async fn revoke_binding(
    user: Authenticated<User>,
    Params((org, id, binding)): Params<(String, String, String)>,
) -> laravel::Result<Redirect> {
    manage_binding::revoke(user.id, &org, &id, &binding).await?;
    Ok(back(&org, &id))
}
pub async fn grant(
    user: Authenticated<User>,
    Params((org, id, binding)): Params<(String, String, String)>,
    Valid(input): Valid<GrantInput>,
) -> laravel::Result<Redirect> {
    manage_grant::set_capabilities(
        user.id,
        &org,
        &id,
        &binding,
        &input.user_id,
        input.capability.as_deref(),
        input.capabilities.as_deref(),
    )
    .await?;
    Ok(back(&org, &id))
}
pub async fn remove_grant(
    user: Authenticated<User>,
    Params((org, id, binding, target)): Params<(String, String, String, String)>,
) -> laravel::Result<Redirect> {
    manage_grant::remove(user.id, &org, &id, &binding, &target).await?;
    Ok(back(&org, &id))
}

pub async fn machine_context(
    user: Authenticated<User>,
    Params((org, id)): Params<(String, String)>,
    Valid(input): Valid<MachineContextInput>,
) -> laravel::Result<Redirect> {
    crate::domains::projects::actions::manage_machine::set(user.id, &org, &id, input).await?;
    Ok(back(&org, &id))
}
