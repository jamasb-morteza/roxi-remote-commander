use crate::{
    domains::organizations::{
        actions::{create_organization, get_organization, list_organizations},
        dto::organization::CreateOrganization,
    },
    models::User,
};
use laravel::{
    auth::Authenticated,
    inertia::{self, Page, props},
    prelude::*,
};

#[laravel::auth::page(home)]
pub async fn index(user: Authenticated<User>) -> laravel::Result<Page> {
    let organizations = list_organizations::execute(user.id).await?;
    let invitations = crate::domains::organizations::actions::list_invitations::execute(user.id).await?;
    Ok(inertia::render(
        "Dashboard",
        props! { user => &*user, organizations => organizations, invitations => invitations, localAuth => crate::config::alpha_web::local_auth() },
    ))
}

pub async fn store(user: Authenticated<User>, Valid(input): Valid<CreateOrganization>) -> laravel::Result<Redirect> {
    create_organization::execute(user.id, input).await?;
    Ok(Redirect::to("/dashboard"))
}

pub async fn show(user: Authenticated<User>, Params(id): Params<String>) -> laravel::Result<Page> {
    let organization = get_organization::execute(user.id, &id).await?;
    let members = crate::domains::organizations::actions::list_members::execute(user.id, &id).await?;
    let projects = crate::domains::projects::actions::list_projects::execute(user.id, &id).await?;
    let can_manage_members = user.email_verified_at.is_some() && organization.role == "owner";
    let profiles = crate::domains::profiles::actions::list_profiles::execute(user.id, &id).await?;
    let verified = user.email_verified_at.is_some();
    let devices = crate::domains::devices::actions::list_devices::execute(user.id, &id).await?;
    let can_manage = user.email_verified_at.is_some()
        && crate::domains::organizations::policies::membership::Role::from_db(&organization.role)
            .is_some_and(|role| role.manages_devices());
    let transfer_organizations = list_organizations::execute(user.id)
        .await?
        .into_iter()
        .filter(|o| o.id != id && matches!(o.role.as_str(), "owner" | "admin"))
        .collect::<Vec<_>>();
    Ok(inertia::render(
        "Organization",
        props! { organization => organization, devices => devices, canManage => can_manage, members => members, canManageMembers => can_manage_members, projects => projects, transferOrganizations => transfer_organizations, profiles => profiles, verified => verified },
    ))
}
