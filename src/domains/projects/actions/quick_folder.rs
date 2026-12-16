use crate::domains::projects::{
    actions::manage_machine::valid_label,
    policies::project::{validate_id, validate_name},
};
use laravel::{db, prelude::*};
use std::path::{Component, Path};

fn sanitize_alias(display_name: &str) -> String {
    let mut out = String::new();
    let mut last_dash = false;
    for ch in display_name.chars() {
        let lower = ch.to_ascii_lowercase();
        if lower.is_ascii_lowercase() || lower.is_ascii_digit() {
            out.push(lower);
            last_dash = false;
        } else if !last_dash && !out.is_empty() {
            out.push('-');
            last_dash = true;
        }
    }
    let trimmed = out.trim_matches('-');
    let mut candidate = if trimmed.is_empty() || !trimmed.as_bytes()[0].is_ascii_lowercase() {
        format!("m-{trimmed}")
    } else {
        trimmed.to_string()
    };
    candidate.truncate(56);
    let candidate = candidate.trim_end_matches('-').to_string();
    if valid_label(&candidate) {
        candidate
    } else {
        "dev-machine".to_string()
    }
}

pub async fn execute(
    actor: u64,
    org: &str,
    project: &str,
    name: &str,
    device_id: &str,
    requested_root: &str,
    capability: &str,
) -> laravel::Result<String> {
    execute_with_capabilities(
        actor,
        org,
        project,
        name,
        device_id,
        requested_root,
        Some(capability),
        None,
    )
    .await
}

pub async fn execute_with_capabilities(
    actor: u64,
    org: &str,
    project: &str,
    name: &str,
    device_id: &str,
    requested_root: &str,
    capability: Option<&str>,
    capabilities: Option<&[String]>,
) -> laravel::Result<String> {
    for id in [org, project, device_id] {
        validate_id(id)?;
    }
    let name = validate_name(name)?;
    let root = requested_root.trim();
    let path = Path::new(root);
    laravel::abort_if(
        !path.is_absolute()
            || !path.components().any(|c| matches!(c, Component::Normal(_)))
            || root.len() > 4096
            || root.chars().any(char::is_control)
            || path.components().any(|c| matches!(c, Component::ParentDir)),
        422,
    )?;
    let caps = super::manage_grant::normalize_capabilities(capability, capabilities)?;
    if caps.iter().any(|c| c == "write") {
        laravel::abort_unless(crate::config::alpha_web::operations_enabled(), 404)?;
    }
    let primary = super::manage_grant::primary_capability(&caps).to_string();
    let caps_json = serde_json::to_string(&caps).map_err(|_| laravel::abort(500))?;

    db::transaction(async |tx| {
        db::query!(
            tx,
            "SELECT p.id::text FROM projects p JOIN project_memberships m ON m.organization_id=p.organization_id AND m.project_id=p.id JOIN organization_memberships o ON o.organization_id=m.organization_id AND o.user_id=m.user_id JOIN users u ON u.id=m.user_id WHERE p.organization_id=CAST({org} AS uuid) AND p.id=CAST({project} AS uuid) AND m.user_id={actor} AND m.role='owner' AND o.role IN ('owner','admin') AND u.email_verified_at IS NOT NULL FOR UPDATE OF p FOR SHARE OF m,o,u"
        )
        .scalar::<String>()
        .await?
        .or_abort(404)?;

        let display_name = db::query!(
            tx,
            "SELECT d.display_name FROM devices d WHERE d.organization_id=CAST({org} AS uuid) AND d.id=CAST({device_id} AS uuid) AND d.revoked_at IS NULL FOR SHARE OF d"
        )
        .scalar::<String>()
        .await?
        .or_abort(404)?;

        let workspace_id = db::query!(
            tx,
            "INSERT INTO workspaces(organization_id,project_id,name) VALUES (CAST({org} AS uuid),CAST({project} AS uuid),{name}) RETURNING id::text"
        )
        .scalar::<String>()
        .await?
        .or_abort(500)?;

        let binding_id = db::query!(
            tx,
            "INSERT INTO workspace_device_bindings(organization_id,project_id,workspace_id,device_id,requested_root) VALUES (CAST({org} AS uuid),CAST({project} AS uuid),CAST({workspace_id} AS uuid),CAST({device_id} AS uuid),{root}) RETURNING id::text"
        )
        .scalar::<String>()
        .await?
        .or_abort(500)?;

        db::query!(
            tx,
            "INSERT INTO workspace_grants(organization_id,project_id,binding_id,user_id,capability,capabilities) VALUES (CAST({org} AS uuid),CAST({project} AS uuid),CAST({binding_id} AS uuid),{actor},{primary},CAST({caps_json} AS jsonb))"
        )
        .insert()
        .await?;

        let has_context = db::query!(
            tx,
            "SELECT EXISTS(SELECT 1 FROM project_machine_context WHERE organization_id=CAST({org} AS uuid) AND project_id=CAST({project} AS uuid) AND device_id=CAST({device_id} AS uuid))"
        )
        .scalar::<bool>()
        .await?
        .unwrap_or(false);

        if !has_context {
            let base_alias = sanitize_alias(&display_name);
            let mut chosen_alias = base_alias.clone();
            for suffix in 2..=99u32 {
                let taken = db::query!(
                    tx,
                    "SELECT EXISTS(SELECT 1 FROM project_machine_context WHERE organization_id=CAST({org} AS uuid) AND project_id=CAST({project} AS uuid) AND alias={chosen_alias})"
                )
                .scalar::<bool>()
                .await?
                .unwrap_or(true);
                if !taken {
                    break;
                }
                chosen_alias = format!("{base_alias}-{suffix}");
            }
            db::query!(
                tx,
                "INSERT INTO project_machine_context(organization_id,project_id,device_id,alias,machine_role,environment,description) VALUES (CAST({org} AS uuid),CAST({project} AS uuid),CAST({device_id} AS uuid),{chosen_alias},'development','development','') ON CONFLICT (organization_id,project_id,device_id) DO NOTHING"
            )
            .update()
            .await?;
        }

        Ok(binding_id)
    })
    .await
}
