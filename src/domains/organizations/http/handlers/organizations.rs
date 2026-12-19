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
    #[cfg(feature = "local-mcp-oauth")]
    let (mcp_oauth_enabled, mcp_enabled_org_ids) = if crate::mcp::local_oauth::enabled() {
        let ids: Vec<String> = crate::domains::identity::actions::local_mcp::bindings(user.id)
            .await?
            .into_iter()
            .map(|b| b.organization_id)
            .collect();
        (true, ids)
    } else {
        (false, Vec::new())
    };
    #[cfg(not(feature = "local-mcp-oauth"))]
    let (mcp_oauth_enabled, mcp_enabled_org_ids): (bool, Vec<String>) = (false, Vec::new());
    Ok(inertia::render(
        "Dashboard",
        props! {
            user => &*user,
            organizations => organizations,
            invitations => invitations,
            localAuth => crate::config::alpha_web::local_auth(),
            mcpOAuthEnabled => mcp_oauth_enabled,
            mcpEnabledOrgIds => mcp_enabled_org_ids,
        },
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
    #[cfg(feature = "local-mcp-oauth")]
    let (mcp_oauth_enabled, mcp_binding, mcp_resource_url) = if crate::mcp::local_oauth::enabled() {
        let binding = crate::domains::identity::actions::local_mcp::binding_for_org(user.id, &id).await?;
        let resource = crate::mcp::oauth_http::configured_resource();
        (true, binding, resource)
    } else {
        (false, None, None)
    };
    #[cfg(not(feature = "local-mcp-oauth"))]
    let (mcp_oauth_enabled, mcp_binding, mcp_resource_url): (bool, Option<String>, Option<String>) =
        (false, None, None);
    Ok(inertia::render(
        "Organization",
        props! {
            organization => organization,
            devices => devices,
            canManage => can_manage,
            members => members,
            canManageMembers => can_manage_members,
            projects => projects,
            transferOrganizations => transfer_organizations,
            profiles => profiles,
            verified => verified,
            mcpOAuthEnabled => mcp_oauth_enabled,
            mcpBinding => mcp_binding,
            mcpResourceUrl => mcp_resource_url,
        },
    ))
}

pub async fn enable_mcp(user: Authenticated<User>, Params(id): Params<String>) -> laravel::Result<Redirect> {
    #[cfg(feature = "local-mcp-oauth")]
    {
        crate::domains::identity::actions::local_mcp::enable_for_web(user.id, &id).await?;
        Ok(Redirect::to(&format!("/organizations/{id}"))
            .with("status", "MCP client access enabled for this organization."))
    }
    #[cfg(not(feature = "local-mcp-oauth"))]
    {
        let _ = (user, id);
        Err(laravel::abort(404))
    }
}

pub async fn disable_mcp(user: Authenticated<User>, Params(id): Params<String>) -> laravel::Result<Redirect> {
    #[cfg(feature = "local-mcp-oauth")]
    {
        crate::domains::identity::actions::local_mcp::disable_for_web(user.id, &id).await?;
        Ok(Redirect::to(&format!("/organizations/{id}"))
            .with("status", "MCP client access disabled for this organization."))
    }
    #[cfg(not(feature = "local-mcp-oauth"))]
    {
        let _ = (user, id);
        Err(laravel::abort(404))
    }
}
