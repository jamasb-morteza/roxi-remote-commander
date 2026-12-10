//! RFC 7662: trust only the configured authorization server over verified TLS.
//! The authorization server validates the token; never decode an untrusted JWT.
use crate::config::mcp_oauth::McpOAuth;
use reqwest::{Client, Url};
use serde::Deserialize;
use std::time::Duration;

const MAX_BODY: usize = 32768;
pub const ABILITIES: [&str; 4] = ["projects.read", "jobs.read", "jobs.submit", "jobs.cancel"];

#[derive(Clone)]
pub struct Settings {
    pub issuer: String,
    pub resource: String,
    endpoint: Url,
    client_id: String,
    secret: String,
    allowed_client: String,
    client: Client,
}
fn https(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    (url.scheme() == "https"
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}
fn credential(value: &str) -> bool {
    !value.is_empty() && value.len() <= 1024 && value.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~".contains(&b))
}
impl Settings {
    pub fn from_config(c: &McpOAuth, testing: bool) -> Option<Self> {
        let issuer = c.issuer.clone()?;
        let resource = c.resource.clone()?;
        let issuer_url = https(&issuer)?;
        let resource_url = https(&resource)?;
        let endpoint = https(c.introspection_url.as_deref()?)?;
        // No dynamically discovered or token-supplied introspection target.
        if issuer.len() > 512
            || resource.len() > 1024
            || endpoint.origin() != issuer_url.origin()
            || resource_url.path() != "/api/mcp/projects"
            || issuer.ends_with('/')
        {
            return None;
        }
        let client_id = c.introspection_client.clone()?;
        let secret = c.introspection_secret.clone()?;
        let allowed_client = c.allowed_client.clone()?;
        if !credential(&client_id)
            || !credential(&secret)
            || !credential(&allowed_client)
            || secret.len() < 32
            || client_id == allowed_client
        {
            return None;
        }
        let _ = tokio_rustls::rustls::crypto::ring::default_provider().install_default();
        let mut builder = Client::builder()
            .https_only(true)
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(5));
        if let Some(pem) = c.test_ca_pem.as_deref() {
            if !testing || issuer_url.host_str() != Some("127.0.0.1") {
                return None;
            }
            builder = builder.tls_certs_only([reqwest::Certificate::from_pem(pem.as_bytes()).ok()?]);
        }
        let client = builder.build().ok()?;
        Some(Self {
            issuer,
            resource,
            endpoint,
            client_id,
            secret,
            allowed_client,
            client,
        })
    }
    pub async fn verify(&self, token: &str) -> Option<VerifiedAccess> {
        if token.len() < 16
            || token.len() > 8192
            || token.starts_with("rxp_")
            || !token.bytes().all(|b| b.is_ascii_graphic())
        {
            return None;
        }
        let mut form = Url::parse("https://form.invalid/").ok()?;
        form.query_pairs_mut()
            .append_pair("token", token)
            .append_pair("token_type_hint", "access_token");
        let body = form.query()?.to_owned();
        let mut response = self
            .client
            .post(self.endpoint.clone())
            .basic_auth(&self.client_id, Some(&self.secret))
            .header("content-type", "application/x-www-form-urlencoded")
            .header("accept", "application/json")
            .body(body)
            .send()
            .await
            .ok()?;
        if !response.status().is_success() || response.content_length().is_some_and(|n| n > MAX_BODY as u64) {
            return None;
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response.chunk().await.ok()? {
            if bytes.len().saturating_add(chunk.len()) > MAX_BODY {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        let claims: Claims = serde_json::from_slice(&bytes).ok()?;
        self.validate(claims, time::OffsetDateTime::now_utc().unix_timestamp())
    }
    fn validate(&self, c: Claims, now: i64) -> Option<VerifiedAccess> {
        if !c.active
            || c.iss.as_deref() != Some(&self.issuer)
            || c.client_id.as_deref() != Some(&self.allowed_client)
            || !c
                .token_type
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("bearer"))
            || !c.aud.as_ref().is_some_and(|aud| aud.contains(&self.resource))
            || c.nbf.is_some_and(|nbf| nbf > now)
            || c.iat.is_some_and(|iat| iat > now)
        {
            return None;
        }
        let exp = c.exp?;
        if exp <= now {
            return None;
        }
        let subject = c.sub?;
        if subject.is_empty() || subject.len() > 255 || subject.chars().any(char::is_control) {
            return None;
        }
        let scopes = c.scope?;
        if scopes.len() > 4096 {
            return None;
        }
        let scopes: Vec<_> = ABILITIES
            .into_iter()
            .filter(|ability| scopes.split_ascii_whitespace().any(|s| s == *ability))
            .collect();
        if !scopes.contains(&"projects.read") {
            return None;
        }
        Some(VerifiedAccess {
            subject,
            expires_at: exp,
            scopes,
        })
    }
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Audience {
    One(String),
    Many(Vec<String>),
}
impl Audience {
    fn contains(&self, resource: &str) -> bool {
        match self {
            Self::One(a) => a == resource,
            Self::Many(a) => a.iter().any(|a| a == resource),
        }
    }
}
#[derive(Deserialize)]
struct Claims {
    active: bool,
    iss: Option<String>,
    sub: Option<String>,
    aud: Option<Audience>,
    exp: Option<i64>,
    nbf: Option<i64>,
    iat: Option<i64>,
    scope: Option<String>,
    client_id: Option<String>,
    token_type: Option<String>,
}
pub struct VerifiedAccess {
    pub subject: String,
    pub expires_at: i64,
    pub scopes: Vec<&'static str>,
}
