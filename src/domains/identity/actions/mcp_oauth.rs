//! Explicit identity binding. No email matching, auto-provisioning or caller-supplied account.
use crate::domains::{identity::dto::mcp_principal::Principal, projects::policies::project::validate_id};
use laravel::{db, prelude::*};

pub async fn bind(issuer: &str, subject: &str, actor: u64, org: &str, can_submit: bool) -> laravel::Result<String> {
    // Trusted isolated provisioning action only, not a public registration API.
    laravel::abort_unless(laravel::config().app.env.as_str() == "testing", 404)?;
    validate_id(org)?;
    laravel::abort_unless(
        issuer.starts_with("https://")
            && issuer.len() <= 512
            && !subject.is_empty()
            && subject.len() <= 255
            && !subject.chars().any(char::is_control),
        422,
    )?;
    db::query!(
        "INSERT INTO mcp_oauth_bindings(issuer,subject,organization_id,actor_id,can_submit)
        SELECT {issuer},{subject},m.organization_id,m.user_id,{can_submit}
        FROM organization_memberships m JOIN users u ON u.id=m.user_id
        WHERE m.organization_id=CAST({org} AS uuid) AND m.user_id={actor} AND u.email_verified_at IS NOT NULL
        ON CONFLICT(issuer,subject) WHERE revoked_at IS NULL DO NOTHING RETURNING id::text"
    )
    .scalar::<String>()
    .await?
    .or_abort(409)
}
pub async fn lookup(issuer: &str, subject: &str) -> laravel::Result<Option<Principal>> {
    Ok(db::query!("SELECT b.id::text AS id,b.organization_id::text AS organization_id,b.actor_id,b.can_submit
        FROM mcp_oauth_bindings b JOIN organization_memberships m ON m.organization_id=b.organization_id AND m.user_id=b.actor_id JOIN users u ON u.id=b.actor_id
        WHERE b.issuer={issuer} AND b.subject={subject} AND b.revoked_at IS NULL AND u.email_verified_at IS NOT NULL").select_one_as().await?)
}
pub async fn current(issuer: &str, id: &str, expires_at: i64) -> laravel::Result<Principal> {
    validate_id(id)?;
    db::query!("SELECT b.id::text AS id,b.organization_id::text AS organization_id,b.actor_id,b.can_submit
        FROM mcp_oauth_bindings b JOIN organization_memberships m ON m.organization_id=b.organization_id AND m.user_id=b.actor_id JOIN users u ON u.id=b.actor_id
        WHERE b.issuer={issuer} AND b.id=CAST({id} AS uuid) AND b.revoked_at IS NULL AND u.email_verified_at IS NOT NULL
        AND extract(epoch FROM clock_timestamp())<{expires_at} FOR SHARE OF b,m,u").select_one_as().await?.or_abort(401)
}
pub async fn revoke(id: &str) -> laravel::Result<()> {
    laravel::abort_unless(laravel::config().app.env.as_str() == "testing", 404)?;
    validate_id(id)?;
    let changed = db::query!(
        "UPDATE mcp_oauth_bindings SET revoked_at=clock_timestamp() WHERE id=CAST({id} AS uuid) AND revoked_at IS NULL"
    )
    .update()
    .await?;
    laravel::abort_unless(changed == 1, 404)
}
