use crate::domains::{
    connections::{actions::session_liveness, dto::session::SessionIdentity},
    projects::{dto::context::*, policies::project::validate_id},
};
use laravel::{db, prelude::*};
use std::collections::BTreeMap;

const MAX_PROJECTS: usize = 200;
const MAX_BINDINGS: usize = 200;

/// All projects visible to the verified caller, not the organization-wide registry.
pub async fn list(actor: u64, organization: Option<&str>) -> laravel::Result<Vec<DiscoveredProject>> {
    if let Some(org) = organization {
        validate_id(org)?;
    }
    let rows:Vec<DiscoveredProject>=db::query!("SELECT p.id::text AS id,p.name,m.role,p.organization_id::text AS organization_id,o.name AS organization_name
        FROM project_memberships m JOIN projects p ON p.organization_id=m.organization_id AND p.id=m.project_id
        JOIN organizations o ON o.id=p.organization_id JOIN users u ON u.id=m.user_id
        WHERE m.user_id={actor} AND u.email_verified_at IS NOT NULL AND (CAST({organization} AS uuid) IS NULL OR p.organization_id=CAST({organization} AS uuid))
        ORDER BY o.name,o.id,p.name,p.id LIMIT 201").select_as().await?;
    if rows.len() > MAX_PROJECTS {
        return Err(laravel::abort_with(422, "project_discovery_limit_choose_organization"));
    }
    Ok(rows)
}

async fn find_project(actor: u64, org: &str, selector: &str) -> laravel::Result<DiscoveredProject> {
    validate_id(org)?;
    laravel::abort_if(
        selector.is_empty() || selector.len() > 480 || selector.chars().any(char::is_control),
        422,
    )?;
    // UUIDs never fall back to a name; exact name matches must be unique.
    let id = uuid::Uuid::parse_str(selector).ok().map(|id| id.to_string());
    let name = if id.is_none() { Some(selector) } else { None };
    let mut rows: Vec<DiscoveredProject> = db::query!(
        "SELECT p.id::text AS id,p.name,m.role,p.organization_id::text AS organization_id,o.name AS organization_name
        FROM project_memberships m JOIN projects p ON p.organization_id=m.organization_id AND p.id=m.project_id
        JOIN organizations o ON o.id=p.organization_id JOIN users u ON u.id=m.user_id
        WHERE p.organization_id=CAST({org} AS uuid) AND m.user_id={actor} AND u.email_verified_at IS NOT NULL
        AND (p.id=CAST({id} AS uuid) OR p.name={name}) ORDER BY p.id LIMIT 2"
    )
    .select_as()
    .await?;
    if rows.len() > 1 {
        return Err(laravel::abort_with(409, "ambiguous_project_use_id"));
    }
    rows.pop().or_abort(404)
}

#[derive(db::FromRow)]
struct BindingRow {
    device_id: String,
    display_name: String,
    alias: Option<String>,
    machine_role: Option<String>,
    environment: Option<String>,
    description: Option<String>,
    binding_id: String,
    workspace_id: String,
    workspace_name: String,
    requested_root: String,
    requested_capability: String,
    #[db(json)]
    requested_capabilities: Vec<String>,
}

pub async fn get(actor: u64, org: &str, selector: &str) -> laravel::Result<ProjectContext> {
    let project = find_project(actor, org, selector).await?;
    let id = &project.id;
    let rows:Vec<BindingRow>=db::query!("SELECT d.id::text AS device_id,d.display_name,c.alias,c.machine_role,c.environment,c.description,
        b.id::text AS binding_id,w.id::text AS workspace_id,w.name AS workspace_name,b.requested_root,g.capability AS requested_capability,g.capabilities AS requested_capabilities
        FROM workspace_device_bindings b JOIN devices d ON d.organization_id=b.organization_id AND d.id=b.device_id
        JOIN workspaces w ON w.organization_id=b.organization_id AND w.project_id=b.project_id AND w.id=b.workspace_id
        JOIN workspace_grants g ON g.organization_id=b.organization_id AND g.project_id=b.project_id AND g.binding_id=b.id
        JOIN project_memberships m ON m.organization_id=b.organization_id AND m.project_id=b.project_id AND m.user_id=g.user_id
        JOIN users u ON u.id=m.user_id
        LEFT JOIN agent_profiles p ON p.organization_id=d.organization_id AND p.id=d.profile_id
        LEFT JOIN project_machine_context c ON c.organization_id=b.organization_id AND c.project_id=b.project_id AND c.device_id=b.device_id
        WHERE b.organization_id=CAST({org} AS uuid) AND b.project_id=CAST({id} AS uuid) AND g.user_id={actor}
        AND u.email_verified_at IS NOT NULL AND b.state='pending' AND d.revoked_at IS NULL AND p.revoked_at IS NULL
        AND (g.capabilities @> jsonb_build_array('read') OR ((g.capabilities @> jsonb_build_array('execute') OR g.capabilities @> jsonb_build_array('write')) AND m.role IN ('owner','developer')))
        ORDER BY d.id,w.name,w.id,b.id LIMIT 201").select_as().await?;
    if rows.len() > MAX_BINDINGS {
        return Err(laravel::abort_with(422, "project_context_limit_exceeded"));
    }
    let mut grouped: BTreeMap<String, ProjectMachine> = BTreeMap::new();
    for row in rows {
        let machine = grouped.entry(row.device_id.clone()).or_insert_with(|| ProjectMachine {
            device_id: row.device_id,
            display_name: row.display_name,
            alias: row.alias,
            machine_role: row.machine_role,
            environment: row.environment,
            description: row.description,
            online: false,
            workspaces: Vec::new(),
        });
        let caps = if row.requested_capabilities.is_empty() {
            vec![row.requested_capability.clone()]
        } else {
            row.requested_capabilities
        };
        machine.workspaces.push(WorkspaceTarget {
            binding_id: row.binding_id,
            workspace_id: row.workspace_id,
            workspace_name: row.workspace_name,
            requested_root: row.requested_root,
            requested_capability: row.requested_capability,
            requested_capabilities: caps,
        });
    }
    let mut machines: Vec<_> = grouped.into_values().collect();
    for machine in &mut machines {
        let device = &machine.device_id;
        let session:Option<SessionIdentity>=db::query!("SELECT s.id::text AS session_id,s.organization_id::text AS organization_id,s.device_id::text AS device_id,d.profile_id::text AS profile_id,s.generation
            FROM device_sessions s JOIN devices d ON d.id=s.device_id AND d.organization_id=s.organization_id
            WHERE s.organization_id=CAST({org} AS uuid) AND s.device_id=CAST({device} AS uuid) AND s.closed_at IS NULL AND d.profile_id IS NOT NULL").select_one_as().await?;
        if let Some(session) = session {
            machine.online = session_liveness::is_current(&session).await?;
        }
    }
    machines.sort_by(|a, b| {
        a.alias
            .cmp(&b.alias)
            .then(a.display_name.cmp(&b.display_name))
            .then(a.device_id.cmp(&b.device_id))
    });
    Ok(ProjectContext {
        project,
        machines,
        local_approval_required: true,
        remote_execution_enabled: false,
        supported_intent_operations: if crate::config::alpha_web::operations_enabled() {
            vec![
                "read_file",
                "read_multiple_files",
                "get_file_info",
                "get_repo_brief",
                "get_code_outline",
                "read_symbol",
                "search_files",
                "list_directory",
            ]
        } else {
            vec!["read_file", "search_files"]
        },
    })
}

pub async fn resolve(actor: u64, org: &str, project: &str, target: &TargetSelector) -> laravel::Result<ResolvedTarget> {
    let context = get(actor, org, project).await?;
    resolve_context(context, target)
}

fn resolve_context(context: ProjectContext, target: &TargetSelector) -> laravel::Result<ResolvedTarget> {
    laravel::abort_if(
        target.machine.len() > 80
            || target
                .workspace
                .as_deref()
                .is_some_and(|w| w.is_empty() || w.len() > 480 || w.chars().any(char::is_control)),
        422,
    )?;
    let selector = target.machine.as_str();
    let id = selector
        .strip_prefix("id:")
        .map(|v| {
            uuid::Uuid::parse_str(v)
                .map(|id| id.to_string())
                .map_err(|_| laravel::abort(422))
        })
        .transpose()?;
    let role = selector.strip_prefix("role:");
    if let Some(role) = role {
        laravel::abort_unless(super::manage_machine::valid_label(role), 422)?;
    } else if id.is_none() {
        laravel::abort_unless(super::manage_machine::valid_label(selector), 422)?;
    }
    let mut matches = context.machines.into_iter().filter(|machine| {
        if let Some(id) = &id {
            machine.device_id == *id
        } else if let Some(role) = role {
            machine.machine_role.as_deref() == Some(role)
        } else {
            machine.alias.as_deref() == Some(selector)
        }
    });
    let machine = matches.next().or_abort(404)?;
    if matches.next().is_some() {
        return Err(laravel::abort_with(409, "ambiguous_machine_use_alias"));
    }
    // An offline candidate is never skipped in favor of another machine.
    let workspace_id = target
        .workspace
        .as_deref()
        .and_then(|v| uuid::Uuid::parse_str(v).ok())
        .map(|v| v.to_string());
    let mut workspaces = machine
        .workspaces
        .into_iter()
        .filter(|w| match (&target.workspace, &workspace_id) {
            (None, _) => true,
            (Some(_), Some(id)) => w.workspace_id == *id,
            (Some(name), None) => w.workspace_name == *name,
        });
    let workspace = workspaces.next().or_abort(404)?;
    if workspaces.next().is_some() {
        return Err(laravel::abort_with(409, "ambiguous_workspace_use_id"));
    }
    if !machine.online {
        return Err(laravel::abort_with(409, "target_runner_offline"));
    }
    Ok(ResolvedTarget {
        organization_id: context.project.organization_id,
        project_id: context.project.id,
        device_id: machine.device_id,
        display_name: machine.display_name,
        alias: machine.alias,
        machine_role: machine.machine_role,
        environment: machine.environment,
        workspace,
        local_approval_required: true,
    })
}
