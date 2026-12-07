use laravel::{db, prelude::*};
use uuid::Uuid;

pub async fn execute(actor_id: u64, id: &str) -> laravel::Result<()> {
    laravel::abort_if(Uuid::parse_str(id).is_err(), 404)?;
    db::transaction(async |tx| {
        let org=db::query!(tx,"SELECT organization_id::text FROM organization_invitations WHERE id=CAST({id} AS uuid) AND invitee_id={actor_id}").scalar::<String>().await?.or_abort(404)?;
        db::query!(tx,"SELECT id::text FROM organizations WHERE id=CAST({org} AS uuid) FOR UPDATE").scalar::<String>().await?.or_abort(404)?;
        let role=db::query!(tx,"UPDATE organization_invitations i SET accepted_at=now() WHERE i.id=CAST({id} AS uuid) AND i.invitee_id={actor_id} AND i.accepted_at IS NULL AND i.expires_at>now() AND EXISTS(SELECT 1 FROM users u WHERE u.id={actor_id} AND u.email_verified_at IS NOT NULL) AND EXISTS(SELECT 1 FROM organization_memberships m JOIN users u ON u.id=m.user_id WHERE m.organization_id=i.organization_id AND m.user_id=i.invited_by AND m.role='owner' AND u.email_verified_at IS NOT NULL) RETURNING role").scalar::<String>().await?.or_abort(404)?;
        db::query!(tx,"INSERT INTO organization_memberships(organization_id,user_id,role) VALUES (CAST({org} AS uuid),{actor_id},{role})").insert().await?;
        Ok(())
    }).await
}
