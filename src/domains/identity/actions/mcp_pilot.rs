//! Dedicated short-lived account credentials for isolated MCP integration only.
//! No public issuance, no production OAuth claims, no shared master token.
use crate::domains::{devices::services::enrollment_crypto as crypto, projects::policies::project::validate_id};
use laravel::{db, prelude::*};

pub use crate::domains::identity::dto::mcp_principal::Principal;
fn testing() -> laravel::Result<()> {
    laravel::abort_unless(laravel::config().app.env.as_str() == "testing", 404)
}
pub async fn issue(actor: u64, org: &str, can_submit: bool, ttl_seconds: i64) -> laravel::Result<String> {
    issue_scoped(actor, org, can_submit, false, false, ttl_seconds).await
}
/// Separate, explicitly provisioned test credential. Existing submit tokens
/// must never acquire filesystem mutation authority.
pub async fn issue_mutation(actor: u64, org: &str, ttl_seconds: i64) -> laravel::Result<String> {
    issue_scoped(actor, org, true, true, false, ttl_seconds).await
}
/// Admission-only test credential. Does not confer filesystem write or
/// authorize a local executable. No public issuance route.
pub async fn issue_process(actor: u64, org: &str, ttl_seconds: i64) -> laravel::Result<String> {
    issue_scoped(actor, org, true, false, true, ttl_seconds).await
}
async fn issue_scoped(
    actor: u64,
    org: &str,
    can_submit: bool,
    can_mutate: bool,
    can_request_process: bool,
    ttl_seconds: i64,
) -> laravel::Result<String> {
    testing()?;
    validate_id(org)?;
    laravel::abort_unless((1..=3600).contains(&ttl_seconds), 422)?;
    let token = format!("rxp_{}", crypto::random_hex::<32>()?);
    let digest = crypto::digest_hex(&token);
    db::query!("INSERT INTO mcp_pilot_credentials(organization_id,actor_id,token_digest,can_submit,can_mutate,can_request_process,created_at,expires_at)
        SELECT m.organization_id,m.user_id,{digest},{can_submit},{can_mutate},{can_request_process},statement_timestamp(),statement_timestamp()+({ttl_seconds} * interval '1 second')
        FROM organization_memberships m JOIN users u ON u.id=m.user_id
        WHERE m.organization_id=CAST({org} AS uuid) AND m.user_id={actor} AND u.email_verified_at IS NOT NULL")
        .insert().await?;
    // Refuse to hand out a credential when membership or verification is missing.
    authenticate(&token).await?.or_abort(404)?;
    Ok(token)
}
pub async fn authenticate(token: &str) -> laravel::Result<Option<Principal>> {
    testing()?;
    if !token
        .strip_prefix("rxp_")
        .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)))
    {
        return Ok(None);
    }
    let digest = crypto::digest_hex(token);
    Ok(db::query!("SELECT c.id::text AS id,c.organization_id::text AS organization_id,c.actor_id,c.can_submit
        FROM mcp_pilot_credentials c JOIN organization_memberships m ON m.organization_id=c.organization_id AND m.user_id=c.actor_id
        JOIN users u ON u.id=c.actor_id WHERE c.token_digest={digest} AND c.revoked_at IS NULL AND c.expires_at>clock_timestamp() AND u.email_verified_at IS NOT NULL").select_one_as().await?)
}
pub async fn current(id: &str) -> laravel::Result<Principal> {
    testing()?;
    validate_id(id)?;
    // Called within each tool transaction: lock the credential, with a fresh
    // membership/verification check. Revocation and new admissions serialize.
    db::query!("SELECT c.id::text AS id,c.organization_id::text AS organization_id,c.actor_id,c.can_submit
        FROM mcp_pilot_credentials c JOIN organization_memberships m ON m.organization_id=c.organization_id AND m.user_id=c.actor_id
        JOIN users u ON u.id=c.actor_id WHERE c.id=CAST({id} AS uuid) AND c.revoked_at IS NULL AND c.expires_at>clock_timestamp() AND u.email_verified_at IS NOT NULL FOR SHARE OF c,m,u").select_one_as().await?.or_abort(401)
}
pub async fn may_mutate(id: &str) -> laravel::Result<bool> {
    testing()?;
    validate_id(id)?;
    Ok(db::query!(
        "SELECT can_mutate AND can_submit FROM mcp_pilot_credentials
        WHERE id=CAST({id} AS uuid) AND revoked_at IS NULL AND expires_at>clock_timestamp() FOR SHARE"
    )
    .scalar::<bool>()
    .await?
    .unwrap_or(false))
}
pub async fn may_request_process(id: &str) -> laravel::Result<bool> {
    testing()?;
    validate_id(id)?;
    Ok(db::query!(
        "SELECT can_request_process AND can_submit FROM mcp_pilot_credentials
        WHERE id=CAST({id} AS uuid) AND revoked_at IS NULL AND expires_at>clock_timestamp() FOR SHARE"
    )
    .scalar::<bool>()
    .await?
    .unwrap_or(false))
}
pub async fn revoke(actor: u64, org: &str, id: &str) -> laravel::Result<()> {
    testing()?;
    validate_id(org)?;
    validate_id(id)?;
    let changed=db::query!("UPDATE mcp_pilot_credentials SET revoked_at=clock_timestamp() WHERE organization_id=CAST({org} AS uuid) AND actor_id={actor} AND id=CAST({id} AS uuid) AND revoked_at IS NULL").update().await?;
    laravel::abort_unless(changed == 1, 404)
}
