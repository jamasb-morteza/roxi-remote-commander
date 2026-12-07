use crate::domains::organizations::dto::organization::CreateOrganization;
use laravel::db;

pub async fn execute(actor_id: u64, input: CreateOrganization) -> laravel::Result<String> {
    let name = input.name.trim();
    laravel::abort_if(name.is_empty() || name.chars().count() > 120, 422)?;
    db::transaction(async |tx| {
        let id=db::query!(tx,"INSERT INTO organizations(name) VALUES ({name}) RETURNING id::text").scalar::<String>().await?.ok_or_else(||laravel::abort(500))?;
        db::query!(tx,"INSERT INTO organization_memberships(organization_id,user_id,role) VALUES (CAST({id} AS uuid),{actor_id},'owner')").insert().await?;
        Ok(id)
    }).await
}
