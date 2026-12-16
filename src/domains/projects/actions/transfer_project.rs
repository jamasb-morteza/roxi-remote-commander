use crate::domains::projects::{
    actions::manage_machine::valid_label,
    policies::project::validate_id,
};
use laravel::{db, prelude::*};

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

pub async fn execute(actor: u64, source_org: &str, project: &str, target_org: &str) -> laravel::Result<()> {
    for id in [source_org, project, target_org] {
        validate_id(id)?;
    }
    if source_org == target_org {
        return Ok(());
    }

    db::transaction(async |tx| {
        db::query!(
            tx,
            "SELECT m.user_id FROM project_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=CAST({source_org} AS uuid) AND m.project_id=CAST({project} AS uuid) AND m.user_id={actor} AND m.role='owner' AND u.email_verified_at IS NOT NULL FOR UPDATE OF m FOR SHARE OF u"
        )
        .scalar::<i64>()
        .await?
        .or_abort(404)?;

        db::query!(
            tx,
            "SELECT o.id::text FROM organizations o JOIN organization_memberships om ON om.organization_id=o.id JOIN users u ON u.id=om.user_id WHERE o.id=CAST({target_org} AS uuid) AND om.user_id={actor} AND om.role IN ('owner','admin') AND u.email_verified_at IS NOT NULL FOR SHARE OF o,om,u"
        )
        .scalar::<String>()
        .await?
        .or_abort(404)?;

        let has_intents = db::query!(
            tx,
            "SELECT EXISTS(SELECT 1 FROM remote_job_intents WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid))"
        )
        .scalar::<bool>()
        .await?
        .unwrap_or(false);
        laravel::abort_if(has_intents, 409)?;

        let project_name = db::query!(
            tx,
            "SELECT name FROM projects WHERE organization_id=CAST({source_org} AS uuid) AND id=CAST({project} AS uuid) FOR UPDATE"
        )
        .scalar::<String>()
        .await?
        .or_abort(404)?;

        // Reconcile project_memberships with target organization memberships first.
        // Actor becomes project owner in target org; any other member must also belong to target org.
        let non_owner_members: Vec<(i64, String)> = db::query!(
            tx,
            "SELECT m.user_id, m.role FROM project_memberships m WHERE m.organization_id=CAST({source_org} AS uuid) AND m.project_id=CAST({project} AS uuid) AND m.user_id <> {actor}"
        )
        .select_as::<(i64, String)>()
        .await?;

        for (member_user_id, _role) in &non_owner_members {
            let in_target = db::query!(
                tx,
                "SELECT EXISTS(SELECT 1 FROM organization_memberships WHERE organization_id=CAST({target_org} AS uuid) AND user_id={member_user_id})"
            )
            .scalar::<bool>()
            .await?
            .unwrap_or(false);
            laravel::abort_unless(in_target, 409)?;
        }

        // Check that every bound device exists in target org (or can be matched by public_key_fingerprint).
        let bound_devices: Vec<(String, String, String)> = db::query!(
            tx,
            "SELECT DISTINCT b.device_id::text AS device_id, d.display_name, d.public_key_fingerprint FROM workspace_device_bindings b JOIN devices d ON d.id=b.device_id AND d.organization_id=b.organization_id WHERE b.organization_id=CAST({source_org} AS uuid) AND b.project_id=CAST({project} AS uuid)"
        )
        .select_as::<(String, String, String)>()
        .await?;

        let mut device_map: Vec<(String, String, String)> = Vec::with_capacity(bound_devices.len());
        for (old_dev_id, display_name, fp) in bound_devices {
            let same_org_dev = db::query!(
                tx,
                "SELECT id::text FROM devices WHERE organization_id=CAST({target_org} AS uuid) AND id=CAST({old_dev_id} AS uuid)"
            )
            .scalar::<String>()
            .await?;
            let new_dev_id = if let Some(found) = same_org_dev {
                found
            } else {
                db::query!(
                    tx,
                    "SELECT id::text FROM devices WHERE organization_id=CAST({target_org} AS uuid) AND public_key_fingerprint={fp} AND revoked_at IS NULL LIMIT 1"
                )
                .scalar::<String>()
                .await?
                .or_abort(409)?
            };
            device_map.push((old_dev_id, new_dev_id, display_name));
        }

        let map_device = |old_id: &str| -> laravel::Result<String> {
            device_map
                .iter()
                .find(|(o, _, _)| o == old_id)
                .map(|(_, n, _)| n.clone())
                .ok_or_else(|| laravel::abort(409))
        };

        // Insert transferred project row with the same project UUID so external references remain valid.
        let inserted = db::query!(
            tx,
            "INSERT INTO projects(id, organization_id, name) VALUES(CAST({project} AS uuid), CAST({target_org} AS uuid), {project_name}) ON CONFLICT DO NOTHING"
        )
        .update()
        .await?;
        laravel::abort_unless(inserted == 1, 409)?;

        // Owner membership in target org
        db::query!(
            tx,
            "INSERT INTO project_memberships(organization_id, project_id, user_id, role) VALUES(CAST({target_org} AS uuid), CAST({project} AS uuid), {actor}, 'owner')"
        )
        .insert()
        .await?;

        for (member_user_id, role) in non_owner_members {
            let effective_role = if role == "owner" { "developer".to_string() } else { role };
            db::query!(
                tx,
                "INSERT INTO project_memberships(organization_id, project_id, user_id, role) VALUES(CAST({target_org} AS uuid), CAST({project} AS uuid), {member_user_id}, {effective_role})"
            )
            .insert()
            .await?;
        }

        // Move workspaces keeping workspace UUIDs
        db::query!(
            tx,
            "INSERT INTO workspaces(id, organization_id, project_id, name, created_at) SELECT id, CAST({target_org} AS uuid), project_id, name, created_at FROM workspaces WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid)"
        )
        .insert()
        .await?;

        // Move bindings keeping binding UUIDs and mapping device_id to target org device
        let source_bindings: Vec<(String, String, String, String, String)> = db::query!(
            tx,
            "SELECT id::text AS id, workspace_id::text AS workspace_id, device_id::text AS device_id, requested_root, state FROM workspace_device_bindings WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid)"
        )
        .select_as::<(String, String, String, String, String)>()
        .await?;

        for (binding_id, workspace_id, old_device_id, requested_root, state) in source_bindings {
            let new_device_id = map_device(&old_device_id)?;
            db::query!(
                tx,
                "INSERT INTO workspace_device_bindings(id, organization_id, project_id, workspace_id, device_id, requested_root, state) VALUES(CAST({binding_id} AS uuid), CAST({target_org} AS uuid), CAST({project} AS uuid), CAST({workspace_id} AS uuid), CAST({new_device_id} AS uuid), {requested_root}, {state})"
            )
            .insert()
            .await?;
        }

        // Move grants
        db::query!(
            tx,
            "INSERT INTO workspace_grants(organization_id, project_id, binding_id, user_id, capability, capabilities) SELECT CAST({target_org} AS uuid), project_id, binding_id, user_id, capability, capabilities FROM workspace_grants WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid)"
        )
        .insert()
        .await?;

        // Move machine context records mapped to target org devices
        let source_contexts: Vec<(String, String, String, String, Option<String>)> = db::query!(
            tx,
            "SELECT device_id::text AS device_id, alias, machine_role, environment, description FROM project_machine_context WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid)"
        )
        .select_as::<(String, String, String, String, Option<String>)>()
        .await?;

        for (old_device_id, alias, machine_role, environment, description) in source_contexts {
            let new_device_id = map_device(&old_device_id)?;
            let mut chosen_alias = if valid_label(&alias) {
                alias
            } else {
                sanitize_alias(&alias)
            };
            for suffix in 2..=99u32 {
                let taken = db::query!(
                    tx,
                    "SELECT EXISTS(SELECT 1 FROM project_machine_context WHERE organization_id=CAST({target_org} AS uuid) AND project_id=CAST({project} AS uuid) AND alias={chosen_alias})"
                )
                .scalar::<bool>()
                .await?
                .unwrap_or(true);
                if !taken {
                    break;
                }
                chosen_alias = format!("{chosen_alias}-{suffix}");
            }
            db::query!(
                tx,
                "INSERT INTO project_machine_context(organization_id, project_id, device_id, alias, machine_role, environment, description) VALUES(CAST({target_org} AS uuid), CAST({project} AS uuid), CAST({new_device_id} AS uuid), {chosen_alias}, {machine_role}, {environment}, {description})"
            )
            .insert()
            .await?;
        }

        // Clean up source organization project & child rows cleanly (bindings/grants/context/memberships/workspaces/project)
        db::query!(
            tx,
            "DELETE FROM workspace_grants WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid)"
        )
        .update()
        .await?;
        db::query!(
            tx,
            "DELETE FROM workspace_device_bindings WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid)"
        )
        .update()
        .await?;
        db::query!(
            tx,
            "DELETE FROM project_machine_context WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid)"
        )
        .update()
        .await?;
        db::query!(
            tx,
            "DELETE FROM workspaces WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid)"
        )
        .update()
        .await?;
        db::query!(
            tx,
            "DELETE FROM project_memberships WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid)"
        )
        .update()
        .await?;
        let removed_old = db::query!(
            tx,
            "DELETE FROM projects WHERE organization_id=CAST({source_org} AS uuid) AND id=CAST({project} AS uuid)"
        )
        .update()
        .await?;
        laravel::abort_unless(removed_old == 1, 500)?;

        Ok(())
    })
    .await
}
