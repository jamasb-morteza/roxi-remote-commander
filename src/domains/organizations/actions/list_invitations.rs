use crate::domains::organizations::models::organization::InvitationSummary;
use laravel::db;
pub async fn execute(actor_id: u64) -> laravel::Result<Vec<InvitationSummary>> {
    Ok(db::query!("SELECT i.id::text AS id,o.name AS organization_name,i.role FROM organization_invitations i JOIN organizations o ON o.id=i.organization_id JOIN users u ON u.id=i.invitee_id WHERE i.invitee_id={actor_id} AND u.email_verified_at IS NOT NULL AND i.expires_at>now() AND i.accepted_at IS NULL ORDER BY i.created_at").select_as().await?)
}
