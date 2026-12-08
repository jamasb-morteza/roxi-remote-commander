use crate::{domains::identity::services::google_token::VerifiedGoogleIdentity, models::User};
use laravel::db;

pub async fn execute(identity: VerifiedGoogleIdentity) -> laravel::Result<User> {
    let VerifiedGoogleIdentity { subject, email, nonce } = identity;
    let id = db::transaction(async |tx| {
        let consumed = db::query!(tx, "INSERT INTO google_login_replays(nonce,expires_at) VALUES ({nonce},now()+interval '2 hours') ON CONFLICT DO NOTHING RETURNING nonce").scalar::<String>().await?;
        laravel::abort_unless(consumed.is_some(), 403)?;
        // The unique subject and conditional update serialize first login. No ordinary user can be auto-linked.
        let id = db::query!(tx, "UPDATE users SET google_subject={subject},email_verified_at=COALESCE(email_verified_at,now()),updated_at=now()
            WHERE email={email} AND google_invited AND (google_subject IS NULL OR google_subject={subject})
            AND NOT EXISTS (SELECT 1 FROM users linked WHERE linked.google_subject={subject} AND linked.email<>{email})
            RETURNING id").scalar::<u64>().await?;
        Ok(id)
    }).await?;
    let id = id.ok_or_else(|| laravel::abort(403))?;
    User::query()
        .filter(User::id.eq(id))
        .first()
        .await?
        .ok_or_else(|| laravel::abort(403).into())
}
