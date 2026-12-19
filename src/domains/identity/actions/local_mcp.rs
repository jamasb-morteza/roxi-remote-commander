//! Application-specific organization binding. OAuth protocol is delegated to
//! laravel-rust-oauth; these actions only enforce Roxi's identity boundary.
use crate::{
    domains::{identity::dto::mcp_principal::Principal, projects::policies::project::validate_id},
    models::User,
};
use laravel::{db, prelude::*};
use laravel_rust_api_tokens::{Ability, ApiToken, HasApiTokens};

pub const SCOPES: [Ability; 6] = [
    Ability::new("projects.read", "Discover authorized projects").preselected(),
    Ability::new("jobs.read", "Read authorized job status and results").preselected(),
    Ability::new("jobs.submit", "Request read and search jobs"),
    Ability::new("jobs.cancel", "Cancel your jobs"),
    Ability::new("files.write", "Request revision-guarded file creation and editing"),
    Ability::new(
        "process.request",
        "Request reviewed workspace probes, manifest checks or sandboxed executable/argv and stop approved jobs; exact local approval is still required",
    ),
];
#[derive(db::FromRow, serde::Serialize)]
pub struct AccountBinding {
    pub id: String,
    pub organization_id: String,
    pub organization_name: String,
    pub actor_id: i64,
    pub can_submit: bool,
    pub can_mutate: bool,
    pub can_request_process: bool,
}
pub async fn bindings(actor: u64) -> laravel::Result<Vec<AccountBinding>> {
    if !crate::mcp::local_oauth::enabled() {
        return Ok(Vec::new());
    }
    Ok(db::query!(
        "SELECT b.id::text AS id,b.organization_id::text AS organization_id,o.name AS organization_name,b.actor_id,b.can_submit,b.can_mutate,b.can_request_process
        FROM mcp_local_account_bindings b JOIN organization_memberships m ON m.organization_id=b.organization_id AND m.user_id=b.actor_id
        JOIN organizations o ON o.id=b.organization_id JOIN users u ON u.id=b.actor_id
        WHERE b.actor_id={actor} AND b.revoked_at IS NULL AND u.email_verified_at IS NOT NULL
        ORDER BY o.name ASC, o.id ASC"
    )
    .select_as()
    .await?)
}
pub async fn binding(actor: u64) -> laravel::Result<Option<AccountBinding>> {
    Ok(bindings(actor).await?.into_iter().next())
}
pub async fn binding_for_org(actor: u64, org: &str) -> laravel::Result<Option<AccountBinding>> {
    if !crate::mcp::local_oauth::enabled() {
        return Ok(None);
    }
    validate_id(org)?;
    Ok(db::query!(
        "SELECT b.id::text AS id,b.organization_id::text AS organization_id,o.name AS organization_name,b.actor_id,b.can_submit,b.can_mutate,b.can_request_process
        FROM mcp_local_account_bindings b JOIN organization_memberships m ON m.organization_id=b.organization_id AND m.user_id=b.actor_id
        JOIN organizations o ON o.id=b.organization_id JOIN users u ON u.id=b.actor_id
        WHERE b.actor_id={actor} AND b.organization_id=CAST({org} AS uuid) AND b.revoked_at IS NULL AND u.email_verified_at IS NOT NULL"
    )
    .select_one_as()
    .await?)
}
/// Trusted pilot provisioning, not a publicly accessible operation.
pub async fn admit(actor: u64, org: &str, can_submit: bool) -> laravel::Result<String> {
    admit_scoped(actor, org, can_submit, false, false).await
}
/// Explicit first-party write pilot admission; no implicit upgrade of old bindings.
pub async fn admit_mutation(actor: u64, org: &str) -> laravel::Result<String> {
    admit_scoped(actor, org, true, true, false).await
}
/// Trusted process admission; never upgrades a previously issued binding.
pub async fn admit_process(actor: u64, org: &str) -> laravel::Result<String> {
    admit_scoped(actor, org, true, false, true).await
}
/// Trusted full-capability owner admission (read, write, and process scopes).
pub async fn admit_full(actor: u64, org: &str) -> laravel::Result<String> {
    admit_scoped(actor, org, true, true, true).await
}
async fn admit_scoped(
    actor: u64,
    org: &str,
    can_submit: bool,
    can_mutate: bool,
    can_request_process: bool,
) -> laravel::Result<String> {
    laravel::abort_unless(crate::mcp::local_oauth::enabled(), 404)?;
    validate_id(org)?;
    db::query!(
        "INSERT INTO mcp_local_account_bindings(actor_id,organization_id,can_submit,can_mutate,can_request_process)
        SELECT m.user_id,m.organization_id,{can_submit},{can_mutate},{can_request_process} FROM organization_memberships m JOIN users u ON u.id=m.user_id
        WHERE m.user_id={actor} AND m.organization_id=CAST({org} AS uuid) AND u.email_verified_at IS NOT NULL
        AND NOT EXISTS (
            SELECT 1 FROM mcp_local_account_bindings prev
            WHERE prev.actor_id=m.user_id AND prev.organization_id=m.organization_id
        )
        RETURNING id::text"
    )
    .scalar::<String>()
    .await?
    .or_abort(409)
}

/// Explicitly enable MCP client access for the authenticated verified member's own account in an organization.
/// Idempotent if already enabled; creates a fresh immutable binding row if previously disabled.
pub async fn enable_for_web(actor: u64, org: &str) -> laravel::Result<String> {
    laravel::abort_unless(crate::mcp::local_oauth::enabled(), 404)?;
    validate_id(org)?;
    db::transaction(async |tx| {
        let verified_member = db::query!(
            tx,
            "SELECT m.user_id FROM organization_memberships m JOIN users u ON u.id=m.user_id
            WHERE m.user_id={actor} AND m.organization_id=CAST({org} AS uuid) AND u.email_verified_at IS NOT NULL
            FOR SHARE OF m,u"
        )
        .scalar::<i64>()
        .await?;
        laravel::abort_unless(verified_member.is_some(), 403)?;
        if let Some(existing) = db::query!(
            tx,
            "SELECT id::text FROM mcp_local_account_bindings
            WHERE actor_id={actor} AND organization_id=CAST({org} AS uuid) AND revoked_at IS NULL"
        )
        .scalar::<String>()
        .await?
        {
            return Ok(existing);
        }
        db::query!(
            tx,
            "INSERT INTO mcp_local_account_bindings(actor_id,organization_id,can_submit,can_mutate,can_request_process)
            VALUES ({actor}, CAST({org} AS uuid), true, true, true)
            RETURNING id::text"
        )
        .scalar::<String>()
        .await?
        .or_abort(409)
    })
    .await
}

/// Explicitly disable MCP client access for the authenticated member's own account in an organization.
/// Idempotent if already disabled; preserves existing revoked rows for audit integrity.
pub async fn disable_for_web(actor: u64, org: &str) -> laravel::Result<()> {
    laravel::abort_unless(crate::mcp::local_oauth::enabled(), 404)?;
    validate_id(org)?;
    db::query!(
        "UPDATE mcp_local_account_bindings SET revoked_at=clock_timestamp()
        WHERE actor_id={actor} AND organization_id=CAST({org} AS uuid) AND revoked_at IS NULL"
    )
    .update()
    .await?;
    Ok(())
}
/// Trusted registration boundary for reviewed public clients. No network
/// metadata fetch, dynamic registration, wildcard redirect or secret issuance.
pub async fn register_public_client(name: &str, redirects: &[String]) -> laravel::Result<String> {
    laravel::abort_unless(crate::mcp::local_oauth::enabled(), 404)?;
    laravel::abort_unless(
        !name.trim().is_empty()
            && name.len() <= 100
            && !name.chars().any(char::is_control)
            && (1..=8).contains(&redirects.len()),
        422,
    )?;
    let mut seen = std::collections::BTreeSet::new();
    for redirect in redirects {
        let url = reqwest::Url::parse(redirect).map_err(|_| laravel::abort(422))?;
        let scheme_ok = url.scheme() == "https"
            || (url.scheme() == "http" && url.host_str() == Some("127.0.0.1") && url.port().is_some());
        laravel::abort_unless(
            scheme_ok
                && url.host_str().is_some()
                && url.as_str() == redirect
                && redirect.len() <= 2048
                && url.username().is_empty()
                && url.password().is_none()
                && url.fragment().is_none()
                && url.query().is_none()
                && !redirect.contains('*')
                && !url.path().eq("/")
                && seen.insert(redirect),
            422,
        )?;
    }
    let registered = laravel_rust_oauth::Client::public(name, redirects.iter().cloned()).await?;
    Ok(registered.client.client_id)
}

/// Explicit trusted pilot removal. Existing access tokens must no longer map
/// to an active client/grant. Do not mount this action as a public route.
pub async fn remove_public_client(client_id: &str) -> laravel::Result<()> {
    use laravel_rust_oauth::{Client, ClientKind};
    laravel::abort_unless(crate::mcp::local_oauth::enabled(), 404)?;
    let client = Client::query()
        .filter(Client::client_id.eq(client_id))
        .first()
        .await?
        .or_abort(404)?;
    laravel::abort_unless(client.kind == ClientKind::Public, 404)?;
    client.remove().await
}

pub async fn revoke_binding(actor: u64, org: &str) -> laravel::Result<()> {
    laravel::abort_unless(crate::mcp::local_oauth::enabled(), 404)?;
    validate_id(org)?;
    let changed = db::query!(
        "UPDATE mcp_local_account_bindings SET revoked_at=clock_timestamp()
        WHERE actor_id={actor} AND organization_id=CAST({org} AS uuid) AND revoked_at IS NULL"
    )
    .update()
    .await?;
    laravel::abort_unless(changed == 1, 404)
}

pub async fn current_all(token_id: i64, ability: &str, resource: &str) -> laravel::Result<Vec<Principal>> {
    laravel::abort_unless(crate::mcp::local_oauth::enabled(), 404)?;
    // Verify a live OAuth grant, not any personal API token, and the same
    // active token after refresh. Shared locks fence grant/binding revocation
    // during the existing domain action transaction.
    let rows: Vec<Principal> = db::query!(
        "SELECT b.id::text AS id,b.organization_id::text AS organization_id,b.actor_id,b.can_submit
        FROM oauth_grants g JOIN api_tokens t ON t.id=g.api_token_id
        JOIN oauth_clients c ON c.id=g.oauth_client_id
        JOIN mcp_local_account_bindings b ON b.actor_id=g.holder_id
        JOIN organization_memberships m ON m.organization_id=b.organization_id AND m.user_id=b.actor_id
        JOIN users u ON u.id=b.actor_id
        WHERE t.id={token_id} AND g.holder_type='user' AND t.holder_type='user' AND t.holder_id=g.holder_id
        AND c.kind='public' AND g.resource={resource} AND t.resource={resource}
        AND g.expires_at>clock_timestamp() AND t.expires_at>clock_timestamp()
        AND b.revoked_at IS NULL AND u.email_verified_at IS NOT NULL
        AND t.abilities @> jsonb_build_array(CAST({ability} AS text))
        AND t.abilities @> jsonb_build_array('projects.read'::text)
        AND (b.can_submit OR {ability} NOT IN ('jobs.submit','jobs.cancel','files.write','process.request'))
        AND (b.can_mutate OR {ability}<>'files.write')
        AND (b.can_request_process OR {ability}<>'process.request')
        ORDER BY b.created_at ASC, b.id ASC
        FOR SHARE OF g,t,c,b,m,u"
    )
    .select_as()
    .await?;
    laravel::abort_if(rows.is_empty(), 401)?;
    Ok(rows)
}

pub async fn current(token_id: i64, ability: &str, resource: &str) -> laravel::Result<Principal> {
    current_all(token_id, ability, resource)
        .await?
        .into_iter()
        .next()
        .or_abort(401)
}
/// Capture the grant (not a rotating access token) at the admission boundary.
pub(crate) async fn process_origin(
    actor: u64,
    org: &str,
) -> laravel::Result<crate::domains::jobs::dto::process::OAuthOrigin> {
    validate_id(org)?;
    let caller = ::mcp::caller().or_abort(401)?;
    let token_id = caller
        .name()
        .strip_prefix("roxi-local:")
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|v| *v > 0)
        .or_abort(401)?;
    let resource = crate::mcp::local_oauth::resource();
    let principals = current_all(token_id, "process.request", &resource).await?;
    let matched = principals
        .into_iter()
        .find(|p| p.actor_id == actor as i64 && p.organization_id == org)
        .or_abort(401)?;
    let _ = matched;
    db::query!(
        "SELECT b.id::text AS binding_id,g.id AS grant_id FROM oauth_grants g
        JOIN mcp_local_account_bindings b ON b.actor_id=g.holder_id
        WHERE g.api_token_id={token_id} AND g.holder_type='user' AND b.actor_id={actor}
        AND b.organization_id=CAST({org} AS uuid) AND g.resource={resource}
        AND g.scopes @> jsonb_build_array('process.request'::text)
        AND b.can_request_process AND b.revoked_at IS NULL
        FOR SHARE OF g,b"
    )
    .select_one_as()
    .await?
    .or_abort(401)
}

/// Future managed claim/GO gate: demand the same originating, still-live
/// grant and its current access token. Refresh can preserve consent, while
/// revocation, expired tokens or narrowed scopes block new execution.
pub async fn verify_process_origin(job_id: &str) -> laravel::Result<()> {
    laravel::abort_unless(crate::mcp::local_oauth::enabled(), 404)?;
    validate_id(job_id)?;
    let resource = crate::mcp::local_oauth::resource();
    db::transaction(async |tx|{
        let live=db::query!(tx,"SELECT t.id FROM remote_job_intents j
            JOIN mcp_local_account_bindings b ON b.id=j.process_oauth_binding_id AND b.actor_id=j.actor_id AND b.organization_id=j.organization_id
            JOIN oauth_grants g ON g.id=j.process_oauth_grant_id AND g.holder_id=j.actor_id
            JOIN api_tokens t ON t.id=g.api_token_id AND t.holder_id=j.actor_id
            JOIN oauth_clients c ON c.id=g.oauth_client_id
            JOIN users u ON u.id=j.actor_id
            JOIN organization_memberships m ON m.organization_id=j.organization_id AND m.user_id=j.actor_id
            WHERE j.id=CAST({job_id} AS uuid) AND j.operation->>'kind'='start_process'
            AND b.can_submit AND b.can_request_process AND b.revoked_at IS NULL AND u.email_verified_at IS NOT NULL
            AND c.kind='public' AND g.holder_type='user' AND t.holder_type='user'
            AND g.resource={resource} AND t.resource={resource}
            AND g.expires_at>clock_timestamp() AND t.expires_at>clock_timestamp()
            AND g.scopes @> jsonb_build_array('process.request'::text)
            AND t.abilities @> jsonb_build_array('projects.read'::text,'process.request'::text)
            FOR SHARE OF g,t,c,b,m,u").scalar::<i64>().await?;
        laravel::abort_unless(live.is_some(),401)
    }).await
}

pub async fn authenticate(token: &str, resource: &str) -> Option<(i64, Vec<&'static str>)> {
    if token.len() > 1024 || !token.starts_with("roximcp_") {
        return None;
    }
    let token = ApiToken::find_token(token).await.ok()??;
    let principals = current_all(token.id, "projects.read", resource).await.ok()?;
    let any_submit = principals.iter().any(|p| p.can_submit);
    let may_mutate = current_all(token.id, "files.write", resource).await.is_ok();
    let may_request_process = current_all(token.id, "process.request", resource).await.is_ok();
    let scopes = SCOPES
        .into_iter()
        .filter(|a| {
            token.abilities.0.iter().any(|s| s == a.name())
                && (any_submit
                    || !matches!(
                        a.name(),
                        "jobs.submit" | "jobs.cancel" | "files.write" | "process.request"
                    ))
                && (a.name() != "files.write" || may_mutate)
                && (a.name() != "process.request" || may_request_process)
        })
        .map(|a| a.name())
        .collect();
    Some((token.id, scopes))
}
impl HasApiTokens for User {
    type Key = u64;
    async fn find_token_holder(kind: &str, id: u64) -> laravel::Result<Option<Self>> {
        if kind != laravel_rust_api_tokens::USER {
            return Ok(None);
        }
        Self::query().find(id).await
    }
    fn token_holder_id(&self) -> u64 {
        self.id
    }
    async fn may_use_tokens(&self) -> laravel::Result<bool> {
        Ok(self.email_verified_at.is_some() && !bindings(self.id).await?.is_empty())
    }
    async fn may_grant(&self, ability: &Ability) -> laravel::Result<bool> {
        let active = bindings(self.id).await?;
        if active.is_empty() || !SCOPES.contains(ability) {
            return Ok(false);
        }
        Ok(active.iter().any(|b| {
            (b.can_submit
                || !matches!(
                    ability.name(),
                    "jobs.submit" | "jobs.cancel" | "files.write" | "process.request"
                ))
                && (ability.name() != "files.write" || b.can_mutate)
                && (ability.name() != "process.request" || b.can_request_process)
        }))
    }
}
