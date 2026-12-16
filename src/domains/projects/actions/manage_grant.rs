use crate::domains::projects::policies::project::{target_user, validate_id};
use laravel::db;

pub(crate) fn normalize_capabilities(
    capability: Option<&str>,
    capabilities: Option<&[String]>,
) -> laravel::Result<Vec<String>> {
    let mut has_read = false;
    let mut has_write = false;
    let mut has_execute = false;

    if let Some(list) = capabilities {
        laravel::abort_if(list.is_empty() || list.len() > 8, 422)?;
        for item in list {
            match item.trim() {
                "read" => has_read = true,
                "write" | "edit" => has_write = true,
                "execute" | "shell" => has_execute = true,
                _ => return Err(laravel::abort(422)),
            }
        }
    } else if let Some(cap) = capability {
        match cap.trim() {
            "read" => has_read = true,
            "write" | "edit" => has_write = true,
            "execute" | "shell" => has_execute = true,
            _ => return Err(laravel::abort(422)),
        }
    } else {
        return Err(laravel::abort(422));
    }

    // Ensure at least one capability is selected; when write or execute is selected,
    // preserve explicit selection while normalizing canonical order: read, write, execute.
    if !has_read && !has_write && !has_execute {
        return Err(laravel::abort(422));
    }
    if has_write || has_execute {
        has_read = true;
    }

    let mut out = Vec::with_capacity(3);
    if has_read {
        out.push("read".to_string());
    }
    if has_write {
        out.push("write".to_string());
    }
    if has_execute {
        out.push("execute".to_string());
    }
    Ok(out)
}

pub(crate) fn primary_capability(caps: &[String]) -> &str {
    if caps.iter().any(|c| c == "execute") {
        "execute"
    } else if caps.iter().any(|c| c == "write") {
        "write"
    } else {
        "read"
    }
}

pub async fn set(
    actor: u64,
    org: &str,
    project: &str,
    binding: &str,
    user: &str,
    capability: &str,
) -> laravel::Result<()> {
    set_capabilities(actor, org, project, binding, user, Some(capability), None).await
}

pub async fn set_capabilities(
    actor: u64,
    org: &str,
    project: &str,
    binding: &str,
    user: &str,
    capability: Option<&str>,
    capabilities: Option<&[String]>,
) -> laravel::Result<()> {
    for id in [org, project, binding] {
        validate_id(id)?;
    }
    let target = target_user(user)?;
    let caps = normalize_capabilities(capability, capabilities)?;
    let needs_write = caps.iter().any(|c| c == "write");
    let needs_execute = caps.iter().any(|c| c == "execute");
    if needs_write {
        laravel::abort_unless(crate::config::alpha_web::operations_enabled(), 404)?;
    }
    let primary = primary_capability(&caps).to_string();
    let caps_json = serde_json::to_string(&caps).map_err(|_| laravel::abort(500))?;
    let owner = crate::domains::projects::policies::project::role(actor, org, project).await?;
    laravel::abort_unless(owner == "owner", 404)?;
    db::transaction(async |tx| {
        let role=db::query!(tx,"SELECT m.role FROM project_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=CAST({org} AS uuid) AND m.project_id=CAST({project} AS uuid) AND m.user_id={target} AND u.email_verified_at IS NOT NULL FOR UPDATE OF m FOR SHARE OF u").scalar::<String>().await?.ok_or_else(||laravel::abort(404))?;
        laravel::abort_if(role=="viewer" && (needs_write || needs_execute), 403)?;
        let n=db::query!(tx,"INSERT INTO workspace_grants(organization_id,project_id,binding_id,user_id,capability,capabilities) SELECT b.organization_id,b.project_id,b.id,{target},{primary},CAST({caps_json} AS jsonb) FROM workspace_device_bindings b JOIN devices d ON d.organization_id=b.organization_id AND d.id=b.device_id WHERE b.organization_id=CAST({org} AS uuid) AND b.project_id=CAST({project} AS uuid) AND b.id=CAST({binding} AS uuid) AND b.state='pending' AND d.revoked_at IS NULL AND EXISTS(SELECT 1 FROM project_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=b.organization_id AND m.project_id=b.project_id AND m.user_id={actor} AND m.role='owner' AND u.email_verified_at IS NOT NULL) ON CONFLICT(binding_id,user_id) DO UPDATE SET capability=EXCLUDED.capability,capabilities=EXCLUDED.capabilities").update().await?;
        laravel::abort_unless(n==1,404)?;Ok(())
    }).await
}

pub async fn remove(actor: u64, org: &str, project: &str, binding: &str, user: &str) -> laravel::Result<()> {
    for id in [org, project, binding] {
        validate_id(id)?;
    }
    let target = target_user(user)?;
    let n=db::query!("DELETE FROM workspace_grants g WHERE g.organization_id=CAST({org} AS uuid) AND g.project_id=CAST({project} AS uuid) AND g.binding_id=CAST({binding} AS uuid) AND g.user_id={target} AND EXISTS(SELECT 1 FROM project_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=g.organization_id AND m.project_id=g.project_id AND m.user_id={actor} AND m.role='owner' AND u.email_verified_at IS NOT NULL)").delete().await?;
    laravel::abort_unless(n == 1, 404)?;
    Ok(())
}
