use crate::domains::organizations::dto::organization::InviteMember;
use laravel::{db, prelude::*};
use uuid::Uuid;

pub async fn execute(actor_id: u64, org: &str, input: InviteMember) -> laravel::Result<()> {
    laravel::abort_if(Uuid::parse_str(org).is_err(), 404)?;
    laravel::abort_unless(matches!(input.role.as_str(), "member" | "admin"), 422)?;
    db::transaction(async |tx| {
        db::query!(tx,"SELECT o.id::text FROM organizations o JOIN organization_memberships m ON m.organization_id=o.id JOIN users u ON u.id=m.user_id WHERE o.id=CAST({org} AS uuid) AND m.user_id={actor_id} AND m.role='owner' AND u.email_verified_at IS NOT NULL FOR UPDATE OF o").scalar::<String>().await?.or_abort(404)?;
        let target=db::query!(tx,"SELECT id FROM users WHERE email={input.email} AND email_verified_at IS NOT NULL").scalar::<i64>().await?.or_abort(404)?;
        laravel::abort_if(target as u64==actor_id,422)?;
        let updated=db::query!(tx,"INSERT INTO organization_invitations(organization_id,invitee_id,invited_by,role,expires_at) SELECT CAST({org} AS uuid),{target},{actor_id},{input.role},now()+interval '7 days' WHERE NOT EXISTS (SELECT 1 FROM organization_memberships WHERE organization_id=CAST({org} AS uuid) AND user_id={target}) ON CONFLICT(organization_id,invitee_id) DO UPDATE SET id=gen_random_uuid(),role=EXCLUDED.role,invited_by=EXCLUDED.invited_by,expires_at=EXCLUDED.expires_at,accepted_at=NULL,created_at=now() WHERE organization_invitations.accepted_at IS NOT NULL OR organization_invitations.expires_at<=now()").update().await?;
        laravel::abort_unless(updated==1,409)?;
        Ok(())
    }).await
}
