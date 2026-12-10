//! Application-specific organization binding. OAuth protocol is delegated to
//! laravel-rust-oauth; these actions only enforce Roxi's identity boundary.
use crate::{
    domains::{identity::dto::mcp_principal::Principal, projects::policies::project::validate_id},
    models::User,
};
use laravel::{db, prelude::*};
use laravel_rust_api_tokens::{Ability, ApiToken, HasApiTokens};

pub const SCOPES: [Ability; 5] = [
    Ability::new("projects.read", "Discover authorized projects").preselected(),
    Ability::new("jobs.read", "Read authorized job status and results").preselected(),
    Ability::new("jobs.submit", "Request read and search jobs"),
    Ability::new("jobs.cancel", "Cancel your jobs"),
    Ability::new("files.write", "Request revision-guarded file creation and editing"),
];
#[derive(db::FromRow, serde::Serialize)]
pub struct AccountBinding {
    pub id: String,
    pub organization_id: String,
    pub organization_name: String,
    pub actor_id: i64,
    pub can_submit: bool,
    pub can_mutate: bool,
}
pub async fn binding(actor: u64) -> laravel::Result<Option<AccountBinding>> {
    if !crate::mcp::local_oauth::enabled() {
        return Ok(None);
    }
    Ok(db::query!("SELECT b.id::text AS id,b.organization_id::text AS organization_id,o.name AS organization_name,b.actor_id,b.can_submit,b.can_mutate
        FROM mcp_local_account_bindings b JOIN organization_memberships m ON m.organization_id=b.organization_id AND m.user_id=b.actor_id
        JOIN organizations o ON o.id=b.organization_id JOIN users u ON u.id=b.actor_id
        WHERE b.actor_id={actor} AND b.revoked_at IS NULL AND u.email_verified_at IS NOT NULL").select_one_as().await?)
}
/// Trusted pilot provisioning, not a publicly accessible operation.
pub async fn admit(actor: u64, org: &str, can_submit: bool) -> laravel::Result<String> {
    admit_scoped(actor, org, can_submit, false).await
}
/// Explicit first-party write pilot admission; no implicit upgrade of old bindings.
pub async fn admit_mutation(actor: u64, org: &str) -> laravel::Result<String> {
    admit_scoped(actor, org, true, true).await
}
async fn admit_scoped(actor: u64, org: &str, can_submit: bool, can_mutate: bool) -> laravel::Result<String> {
    laravel::abort_unless(crate::mcp::local_oauth::enabled(), 404)?;
    validate_id(org)?;
    db::query!(
        "INSERT INTO mcp_local_account_bindings(actor_id,organization_id,can_submit,can_mutate)
        SELECT m.user_id,m.organization_id,{can_submit},{can_mutate} FROM organization_memberships m JOIN users u ON u.id=m.user_id
        WHERE m.user_id={actor} AND m.organization_id=CAST({org} AS uuid) AND u.email_verified_at IS NOT NULL
        ON CONFLICT(actor_id) DO NOTHING RETURNING id::text"
    )
    .scalar::<String>()
    .await?
    .or_abort(409)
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

pub async fn current(token_id: i64, ability: &str, resource: &str) -> laravel::Result<Principal> {
    laravel::abort_unless(crate::mcp::local_oauth::enabled(), 404)?;
    // Verify a live OAuth grant, not any personal API token, and the same
    // active token after refresh. Shared locks fence grant/binding revocation
    // during the existing domain action transaction.
    db::query!(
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
        AND (b.can_submit OR {ability} NOT IN ('jobs.submit','jobs.cancel','files.write'))
        AND (b.can_mutate OR {ability}<>'files.write')
        FOR SHARE OF g,t,c,b,m,u"
    )
    .select_one_as()
    .await?
    .or_abort(401)
}
pub async fn authenticate(token: &str, resource: &str) -> Option<(i64, Vec<&'static str>)> {
    if token.len() > 1024 || !token.starts_with("roximcp_") {
        return None;
    }
    let token = ApiToken::find_token(token).await.ok()??;
    let p = current(token.id, "projects.read", resource).await.ok()?;
    let may_mutate = current(token.id, "files.write", resource).await.is_ok();
    let scopes = SCOPES
        .into_iter()
        .filter(|a| {
            token.abilities.0.iter().any(|s| s == a.name())
                && (p.can_submit || !matches!(a.name(), "jobs.submit" | "jobs.cancel" | "files.write"))
                && (a.name() != "files.write" || may_mutate)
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
        Ok(self.email_verified_at.is_some() && binding(self.id).await?.is_some())
    }
    async fn may_grant(&self, ability: &Ability) -> laravel::Result<bool> {
        let Some(b) = binding(self.id).await? else {
            return Ok(false);
        };
        Ok(SCOPES.contains(ability)
            && (b.can_submit || !matches!(ability.name(), "jobs.submit" | "jobs.cancel" | "files.write"))
            && (ability.name() != "files.write" || b.can_mutate))
    }
}
