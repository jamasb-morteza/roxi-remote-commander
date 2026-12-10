use crate::domains::projects::{
    dto::context::{MachineContextInput, MachineMetadata},
    policies::project::validate_id,
};
use laravel::{db, prelude::*};

pub(crate) fn valid_label(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 63
        && value.as_bytes()[0].is_ascii_lowercase()
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub async fn list(actor: u64, org: &str, project: &str) -> laravel::Result<Vec<MachineMetadata>> {
    validate_id(org)?;
    validate_id(project)?;
    Ok(db::query!("SELECT d.id::text AS device_id,d.display_name,c.alias,c.machine_role,c.environment,c.description
        FROM devices d LEFT JOIN project_machine_context c ON c.organization_id=d.organization_id AND c.device_id=d.id AND c.project_id=CAST({project} AS uuid)
        WHERE d.organization_id=CAST({org} AS uuid) AND d.revoked_at IS NULL
        AND EXISTS(SELECT 1 FROM workspace_device_bindings b WHERE b.organization_id=d.organization_id AND b.project_id=CAST({project} AS uuid) AND b.device_id=d.id AND b.state='pending')
        AND EXISTS(SELECT 1 FROM project_memberships m JOIN organization_memberships o ON o.organization_id=m.organization_id AND o.user_id=m.user_id JOIN users u ON u.id=m.user_id WHERE m.organization_id=d.organization_id AND m.project_id=CAST({project} AS uuid) AND m.user_id={actor} AND m.role='owner' AND o.role IN ('owner','admin') AND u.email_verified_at IS NOT NULL)
        ORDER BY d.display_name,d.id").select_as().await?)
}

pub async fn set(actor: u64, org: &str, project: &str, input: MachineContextInput) -> laravel::Result<()> {
    for id in [org, project, &input.device_id] {
        validate_id(id)?;
    }
    let alias = &input.alias;
    let role = &input.machine_role;
    let environment = &input.environment;
    let description = input.description.as_deref().unwrap_or("").trim();
    let device = &input.device_id;
    laravel::abort_unless(
        valid_label(alias)
            && valid_label(role)
            && matches!(
                environment.as_str(),
                "development" | "testing" | "staging" | "production" | "other"
            )
            && description.chars().count() <= 500
            && !description.chars().any(char::is_control),
        422,
    )?;
    db::transaction(async |tx| {
        // Serialize metadata changes per project and check current management authority.
        db::query!(tx,"SELECT p.id::text FROM projects p JOIN project_memberships m ON m.organization_id=p.organization_id AND m.project_id=p.id JOIN organization_memberships o ON o.organization_id=m.organization_id AND o.user_id=m.user_id JOIN users u ON u.id=m.user_id
            WHERE p.organization_id=CAST({org} AS uuid) AND p.id=CAST({project} AS uuid) AND m.user_id={actor} AND m.role='owner' AND o.role IN ('owner','admin') AND u.email_verified_at IS NOT NULL FOR UPDATE OF p FOR SHARE OF m,o,u").scalar::<String>().await?.or_abort(404)?;
        db::query!(tx,"SELECT d.id::text FROM devices d WHERE d.organization_id=CAST({org} AS uuid) AND d.id=CAST({device} AS uuid) AND d.revoked_at IS NULL AND EXISTS(SELECT 1 FROM workspace_device_bindings b WHERE b.organization_id=d.organization_id AND b.project_id=CAST({project} AS uuid) AND b.device_id=d.id AND b.state='pending') FOR SHARE OF d").scalar::<String>().await?.or_abort(404)?;
        let duplicate=db::query!(tx,"SELECT EXISTS(SELECT 1 FROM project_machine_context WHERE organization_id=CAST({org} AS uuid) AND project_id=CAST({project} AS uuid) AND alias={alias} AND device_id<>CAST({device} AS uuid))").scalar::<bool>().await?.unwrap_or(true);
        if duplicate { return Err(laravel::abort_with(409,"machine_alias_already_used")); }
        db::query!(tx,"INSERT INTO project_machine_context(organization_id,project_id,device_id,alias,machine_role,environment,description)
            VALUES(CAST({org} AS uuid),CAST({project} AS uuid),CAST({device} AS uuid),{alias},{role},{environment},{description})
            ON CONFLICT(organization_id,project_id,device_id) DO UPDATE SET alias=EXCLUDED.alias,machine_role=EXCLUDED.machine_role,environment=EXCLUDED.environment,description=EXCLUDED.description,updated_at=clock_timestamp()").update().await?;
        Ok(())
    }).await
}
