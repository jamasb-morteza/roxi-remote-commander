use crate::domains::projects::{actions::manage_machine::valid_label, policies::project::validate_id};
use laravel::{db, prelude::*};
use std::collections::HashSet;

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

        let (project_name, project_created_at): (String, String) = db::query!(
            tx,
            "SELECT name, created_at::text FROM projects WHERE organization_id=CAST({source_org} AS uuid) AND id=CAST({project} AS uuid) FOR UPDATE"
        )
        .select_as::<(String, String)>()
        .await?
        .into_iter()
        .next()
        .or_abort(404)?;

        // Lock existing intents and block transfer only while active/in-flight jobs exist.
        let intent_states: Vec<String> = db::query!(
            tx,
            "SELECT state FROM remote_job_intents WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid) FOR UPDATE"
        )
        .select_as::<String>()
        .await?;
        if intent_states
            .iter()
            .any(|state| matches!(state.as_str(), "pending_approval" | "claimed"))
        {
            return Err(laravel::abort_with(409, "active_jobs_in_progress"));
        }

        // Preserve non-owner project members who also belong to the destination organization.
        let non_owner_members: Vec<(i64, String)> = db::query!(
            tx,
            "SELECT m.user_id, m.role FROM project_memberships m WHERE m.organization_id=CAST({source_org} AS uuid) AND m.project_id=CAST({project} AS uuid) AND m.user_id <> {actor}"
        )
        .select_as::<(i64, String)>()
        .await?;

        let mut kept_members: Vec<(i64, String)> = Vec::new();
        for (member_user_id, role) in non_owner_members {
            let in_target = db::query!(
                tx,
                "SELECT EXISTS(SELECT 1 FROM organization_memberships WHERE organization_id=CAST({target_org} AS uuid) AND user_id={member_user_id})"
            )
            .scalar::<bool>()
            .await?
            .unwrap_or(false);
            if in_target {
                let effective_role = if role == "owner" { "developer".to_string() } else { role };
                kept_members.push((member_user_id, effective_role));
            }
        }
        let mut kept_user_ids: HashSet<i64> = kept_members.iter().map(|(uid, _)| *uid).collect();
        kept_user_ids.insert(actor as i64);

        // Snapshot workspaces before removing the source-organization project rows.
        let workspaces: Vec<(String, String, String)> = db::query!(
            tx,
            "SELECT id::text, name, created_at::text FROM workspaces WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid) ORDER BY created_at, id"
        )
        .select_as::<(String, String, String)>()
        .await?;

        // Match bound devices in the destination organization when available; unmatched source-org
        // devices are detached cleanly so workspaces remain intact and ready to re-link.
        let bound_devices: Vec<(String, String)> = db::query!(
            tx,
            "SELECT DISTINCT b.device_id::text AS device_id, d.public_key_fingerprint FROM workspace_device_bindings b JOIN devices d ON d.id=b.device_id AND d.organization_id=b.organization_id WHERE b.organization_id=CAST({source_org} AS uuid) AND b.project_id=CAST({project} AS uuid)"
        )
        .select_as::<(String, String)>()
        .await?;

        let mut device_map: Vec<(String, String)> = Vec::new();
        for (old_dev_id, fp) in bound_devices {
            let target_dev = db::query!(
                tx,
                "SELECT id::text FROM devices WHERE organization_id=CAST({target_org} AS uuid) AND (id=CAST({old_dev_id} AS uuid) OR (public_key_fingerprint={fp} AND revoked_at IS NULL)) ORDER BY (id=CAST({old_dev_id} AS uuid)) DESC LIMIT 1"
            )
            .scalar::<String>()
            .await?;
            if let Some(new_dev_id) = target_dev {
                device_map.push((old_dev_id, new_dev_id));
            }
        }
        let map_device = |old_id: &str| -> Option<String> {
            device_map
                .iter()
                .find(|(o, _)| o == old_id)
                .map(|(_, n)| n.clone())
        };

        let source_bindings: Vec<(String, String, String, String, String, String)> = db::query!(
            tx,
            "SELECT id::text, workspace_id::text, device_id::text, requested_root, state, created_at::text FROM workspace_device_bindings WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid) ORDER BY created_at, id"
        )
        .select_as::<(String, String, String, String, String, String)>()
        .await?;

        let mut kept_bindings: Vec<(String, String, String, String, String, String)> = Vec::new();
        let mut kept_binding_ids: HashSet<String> = HashSet::new();
        let mut seen_pending_ws_dev: HashSet<(String, String)> = HashSet::new();
        for (binding_id, workspace_id, old_device_id, requested_root, state, created_at) in source_bindings {
            if let Some(new_device_id) = map_device(&old_device_id) {
                if state == "pending" && !seen_pending_ws_dev.insert((workspace_id.clone(), new_device_id.clone())) {
                    continue;
                }
                kept_binding_ids.insert(binding_id.clone());
                kept_bindings.push((binding_id, workspace_id, new_device_id, requested_root, state, created_at));
            }
        }

        let source_grants: Vec<(String, i64, String, String)> = db::query!(
            tx,
            "SELECT binding_id::text, user_id, capability, capabilities::text FROM workspace_grants WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid)"
        )
        .select_as::<(String, i64, String, String)>()
        .await?;
        let kept_grants: Vec<(String, i64, String, String)> = source_grants
            .into_iter()
            .filter(|(binding_id, user_id, _, _)| {
                kept_binding_ids.contains(binding_id) && kept_user_ids.contains(user_id)
            })
            .collect();

        let source_contexts: Vec<(String, String, String, String, String)> = db::query!(
            tx,
            "SELECT device_id::text, alias, machine_role, environment, description FROM project_machine_context WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid)"
        )
        .select_as::<(String, String, String, String, String)>()
        .await?;
        let mut kept_contexts: Vec<(String, String, String, String, String)> = Vec::new();
        let mut seen_context_devices: HashSet<String> = HashSet::new();
        for (old_device_id, alias, machine_role, environment, description) in source_contexts {
            if let Some(new_device_id) = map_device(&old_device_id)
                && seen_context_devices.insert(new_device_id.clone())
            {
                kept_contexts.push((new_device_id, alias, machine_role, environment, description));
            }
        }

        // Remove source-organization rows first inside this atomic transaction so global UUID
        // primary keys (projects.id, workspaces.id, workspace_device_bindings.id, memberships,
        // grants) can be re-inserted cleanly under target_org without PK collisions.
        if !intent_states.is_empty() {
            db::query!(
                tx,
                "DELETE FROM remote_job_intent_events WHERE intent_id IN (SELECT id FROM remote_job_intents WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid))"
            )
            .update()
            .await?;
            db::query!(
                tx,
                "DELETE FROM remote_job_intents WHERE organization_id=CAST({source_org} AS uuid) AND project_id=CAST({project} AS uuid)"
            )
            .update()
            .await?;
        }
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

        // Re-insert transferred project & preserved child rows under target_org with identical UUIDs.
        let inserted = db::query!(
            tx,
            "INSERT INTO projects(id, organization_id, name, created_at) VALUES(CAST({project} AS uuid), CAST({target_org} AS uuid), {project_name}, CAST({project_created_at} AS timestamptz)) ON CONFLICT DO NOTHING"
        )
        .update()
        .await?;
        laravel::abort_unless(inserted == 1, 409)?;

        db::query!(
            tx,
            "INSERT INTO project_memberships(organization_id, project_id, user_id, role) VALUES(CAST({target_org} AS uuid), CAST({project} AS uuid), {actor}, 'owner')"
        )
        .insert()
        .await?;

        for (member_user_id, effective_role) in kept_members {
            db::query!(
                tx,
                "INSERT INTO project_memberships(organization_id, project_id, user_id, role) VALUES(CAST({target_org} AS uuid), CAST({project} AS uuid), {member_user_id}, {effective_role})"
            )
            .insert()
            .await?;
        }

        for (workspace_id, name, created_at) in workspaces {
            db::query!(
                tx,
                "INSERT INTO workspaces(id, organization_id, project_id, name, created_at) VALUES(CAST({workspace_id} AS uuid), CAST({target_org} AS uuid), CAST({project} AS uuid), {name}, CAST({created_at} AS timestamptz))"
            )
            .insert()
            .await?;
        }

        for (binding_id, workspace_id, new_device_id, requested_root, state, created_at) in kept_bindings {
            db::query!(
                tx,
                "INSERT INTO workspace_device_bindings(id, organization_id, project_id, workspace_id, device_id, requested_root, state, created_at) VALUES(CAST({binding_id} AS uuid), CAST({target_org} AS uuid), CAST({project} AS uuid), CAST({workspace_id} AS uuid), CAST({new_device_id} AS uuid), {requested_root}, {state}, CAST({created_at} AS timestamptz))"
            )
            .insert()
            .await?;
        }

        for (binding_id, user_id, capability, capabilities_json) in kept_grants {
            db::query!(
                tx,
                "INSERT INTO workspace_grants(organization_id, project_id, binding_id, user_id, capability, capabilities) VALUES(CAST({target_org} AS uuid), CAST({project} AS uuid), CAST({binding_id} AS uuid), {user_id}, {capability}, CAST({capabilities_json} AS jsonb))"
            )
            .insert()
            .await?;
        }

        let mut used_aliases: HashSet<String> = HashSet::new();
        for (new_device_id, alias, machine_role, environment, description) in kept_contexts {
            let base_alias = if valid_label(&alias) {
                alias
            } else {
                sanitize_alias(&alias)
            };
            let mut chosen_alias = base_alias.clone();
            if !used_aliases.insert(chosen_alias.clone()) {
                for suffix in 2..=99u32 {
                    let candidate = format!("{base_alias}-{suffix}");
                    if used_aliases.insert(candidate.clone()) {
                        chosen_alias = candidate;
                        break;
                    }
                }
            }
            db::query!(
                tx,
                "INSERT INTO project_machine_context(organization_id, project_id, device_id, alias, machine_role, environment, description) VALUES(CAST({target_org} AS uuid), CAST({project} AS uuid), CAST({new_device_id} AS uuid), {chosen_alias}, {machine_role}, {environment}, {description})"
            )
            .insert()
            .await?;
        }

        Ok(())
    })
    .await
}
