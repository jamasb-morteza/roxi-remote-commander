use laravel::{db, prelude::*};
use uuid::Uuid;
pub fn validate_id(id: &str) -> laravel::Result<()> {
    laravel::abort_if(Uuid::parse_str(id).is_err(), 404)?;
    Ok(())
}
pub fn validate_name(name: &str) -> laravel::Result<&str> {
    let name = name.trim();
    laravel::abort_if(name.is_empty() || name.chars().count() > 120, 422)?;
    Ok(name)
}
pub fn target_user(id: &str) -> laravel::Result<i64> {
    let id = id.parse::<i64>().map_err(|_| laravel::abort(422))?;
    laravel::abort_if(id <= 0, 422)?;
    Ok(id)
}
pub async fn role(actor: u64, org: &str, project: &str) -> laravel::Result<String> {
    validate_id(org)?;
    validate_id(project)?;
    db::query!("SELECT m.role FROM project_memberships m WHERE m.organization_id=CAST({org} AS uuid) AND m.project_id=CAST({project} AS uuid) AND m.user_id={actor}").scalar::<String>().await?.or_abort(404)
}
/// Local approval and active device authorization are not implemented. Always deny.
pub fn has_active_execution_grant(_actor: u64, _org: &str, _project: &str, _binding: &str) -> bool {
    false
}
