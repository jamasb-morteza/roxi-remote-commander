//! Strict HTTPS adapter for the existing versioned server pairing and challenge API.
//! The caller supplies verified TLS roots. No redirects, implicit proxy, persisted bearer or logging.
use crate::{
    Error, Result,
    profiles::{ServerBinding, Store},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;
use std::time::Duration;
use tokio_rustls::rustls;
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;
const MAX_RESPONSE: usize = 140000;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EnrollmentOffer {
    pub enrollment_id: Uuid,
    pub code: String,
    pub fingerprint: String,
    claim_secret: String,
}
impl Drop for EnrollmentOffer {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.claim_secret.zeroize();
        self.code.zeroize();
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Challenge {
    challenge_id: Uuid,
    device_id: Uuid,
    nonce: String,
    expires_in: u32,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Token {
    access_token: String,
    token_type: String,
    expires_in: u32,
}
#[derive(Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Principal {
    pub organization_id: Uuid,
    pub profile_id: Uuid,
    pub device_id: Uuid,
    pub user_id: i64,
    pub generation: i64,
}
pub struct Access {
    pub token: Zeroizing<String>,
    pub expires_in: u32,
    pub principal: Principal,
}
pub struct CredentialClient {
    http: reqwest::Client,
    origin: String,
}
fn hex_len(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}
impl CredentialClient {
    pub fn new(origin: &str, tls: rustls::ClientConfig) -> Result<Self> {
        let u = Url::parse(origin).map_err(|_| Error::Invalid)?;
        if u.scheme() != "https"
            || u.host_str().is_none()
            || !u.username().is_empty()
            || u.password().is_some()
            || u.path() != "/"
            || u.query().is_some()
            || u.fragment().is_some()
        {
            return Err(Error::Invalid);
        }
        let http = reqwest::Client::builder()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(8))
            .tls_backend_preconfigured(tls)
            .build()
            .map_err(|_| Error::Transport)?;
        Ok(Self {
            http,
            origin: u.origin().ascii_serialization(),
        })
    }
    fn check_profile(&self, store: &Store, id: Uuid) -> Result<crate::profiles::Profile> {
        let p = store.load(id)?;
        if p.origin != self.origin {
            return Err(Error::Authentication);
        }
        Ok(p)
    }
    async fn decode<T: DeserializeOwned>(&self, mut response: reqwest::Response) -> Result<T> {
        if !response.status().is_success() {
            return Err(match response.status().as_u16() {
                401 | 403 | 404 => Error::Authentication,
                409 => Error::Conflict,
                429 => Error::Capacity,
                _ => Error::Transport,
            });
        }
        if response.content_length().is_some_and(|n| n > MAX_RESPONSE as u64) {
            return Err(Error::Capacity);
        }
        if !response
            .headers()
            .get("cache-control")
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.split(',').any(|p| p.trim().eq_ignore_ascii_case("no-store")))
        {
            return Err(Error::Authentication);
        }
        let mut bytes = Zeroizing::new(Vec::new());
        while let Some(chunk) = response.chunk().await.map_err(|_| Error::Transport)? {
            if bytes.len() + chunk.len() > MAX_RESPONSE {
                return Err(Error::Capacity);
            }
            bytes.extend_from_slice(&chunk);
        }
        serde_json::from_slice(&bytes).map_err(|_| Error::Authentication)
    }
    async fn post<T: DeserializeOwned>(&self, path: &str, data: serde_json::Value) -> Result<T> {
        // All paths come from fixed internal API methods, not callers.
        let r = self
            .http
            .post(format!("{}{path}", self.origin))
            .json(&data)
            .send()
            .await
            .map_err(|_| Error::Transport)?;
        self.decode(r).await
    }
    pub async fn bootstrap_configuration(&self) -> Result<super::bootstrap::Configuration> {
        let response = self
            .http
            .get(format!("{}/api/agent/v1/bootstrap", self.origin))
            .send()
            .await
            .map_err(|_| Error::Transport)?;
        let config: super::bootstrap::Configuration = self.decode(response).await?;
        config.validate(&self.origin)?;
        Ok(config)
    }

    pub async fn begin_managed(
        &self,
        store: &Store,
        id: Uuid,
        csr: &crate::profiles::CsrRequest,
    ) -> Result<EnrollmentOffer> {
        let p = self.check_profile(store, id)?;
        if store.binding(id)?.is_some() {
            return Err(Error::Conflict);
        }
        let digest = super::bootstrap::csr_digest(csr)?;
        let installation_id = store.installation_id()?;
        let proof = format!(
            "roxi-enrollment-csr-v1\n{installation_id}\n{}\n{digest}",
            csr.generation
        );
        let offer:EnrollmentOffer=self.post("/api/agent/v1/pairing/managed/begin",json!({"installation_id":installation_id,"display_name":p.label,"public_key":p.public_key,"certificate":{"request_id":csr.generation,"csr_digest":digest,"signature":store.sign(id,proof.as_bytes())?}})).await?;
        self.validate_offer(&p.public_key, offer)
    }

    pub fn managed_authorization_url(
        &self,
        offer: &EnrollmentOffer,
        csr: &crate::profiles::CsrRequest,
    ) -> Result<String> {
        Ok(format!(
            "{}&csr_digest={}",
            self.authorization_url(offer),
            super::bootstrap::csr_digest(csr)?
        ))
    }

    pub async fn claim_managed(
        &self,
        store: &Store,
        id: Uuid,
        offer: &EnrollmentOffer,
    ) -> Result<(ServerBinding, Uuid)> {
        self.check_profile(store, id)?;
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Claim {
            binding: ServerBinding,
            organization_id: Uuid,
        }
        let proof = Zeroizing::new(format!(
            "roxi-profile-enrollment-v1\n{}\n{}\n{}",
            offer.enrollment_id,
            store.installation_id()?,
            offer.claim_secret
        ));
        let signature = store.sign(id, proof.as_bytes())?;
        let response: Claim = self
            .post(
                "/api/agent/v1/pairing/managed/claim",
                json!({"enrollment_id":offer.enrollment_id,"claim_secret":offer.claim_secret,"signature":signature}),
            )
            .await?;
        if response.organization_id.is_nil() {
            return Err(Error::Authentication);
        }
        Ok((response.binding, response.organization_id))
    }

    pub async fn cancel_managed(&self, store: &Store, id: Uuid, offer: &EnrollmentOffer) -> Result<()> {
        self.check_profile(store, id)?;
        let proof = Zeroizing::new(format!(
            "roxi-profile-cancel-v1\n{}\n{}\n{}",
            offer.enrollment_id,
            store.installation_id()?,
            offer.claim_secret
        ));
        let signature = store.sign(id, proof.as_bytes())?;
        let result: serde_json::Value = self
            .post(
                "/api/agent/v1/pairing/managed/cancel",
                json!({"enrollment_id":offer.enrollment_id,"claim_secret":offer.claim_secret,"signature":signature}),
            )
            .await?;
        if result["state"] != "cancelled" {
            return Err(Error::Authentication);
        }
        Ok(())
    }

    pub async fn begin(&self, store: &Store, id: Uuid) -> Result<EnrollmentOffer> {
        let p = self.check_profile(store, id)?;
        if store.binding(id)?.is_some() {
            return Err(Error::Conflict);
        }
        let offer: EnrollmentOffer = self
            .post(
                "/api/agent/v1/pairing/begin",
                json!({"installation_id":store.installation_id()?,"display_name":p.label,"public_key":p.public_key}),
            )
            .await?;
        self.validate_offer(&p.public_key, offer)
    }
    pub(crate) fn validate_offer(&self, public_key: &str, offer: EnrollmentOffer) -> Result<EnrollmentOffer> {
        let fingerprint = hex::encode(ring::digest::digest(
            &ring::digest::SHA256,
            &hex::decode(public_key).map_err(|_| Error::Invalid)?,
        ));
        if offer.enrollment_id.is_nil()
            || !hex_len(&offer.code, 24)
            || !hex_len(&offer.claim_secret, 64)
            || offer.fingerprint != fingerprint
        {
            return Err(Error::Authentication);
        }
        Ok(offer)
    }
    pub fn authorization_url(&self, offer: &EnrollmentOffer) -> String {
        // Only the browser approval code and public fingerprint are in the fragment.
        format!(
            "{}/connect#code={}&fingerprint={}",
            self.origin, offer.code, offer.fingerprint
        )
    }

    pub async fn approved(&self, store: &Store, id: Uuid, offer: &EnrollmentOffer) -> Result<bool> {
        self.check_profile(store, id)?;
        if store.binding(id)?.is_some() {
            return Err(Error::Conflict);
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Status {
            state: String,
        }
        let proof = Zeroizing::new(format!(
            "roxi-profile-status-v1\n{}\n{}\n{}",
            offer.enrollment_id,
            store.installation_id()?,
            offer.claim_secret
        ));
        let signature = store.sign(id, proof.as_bytes())?;
        let result: Status = self
            .post(
                "/api/agent/v1/pairing/status",
                json!({"enrollment_id":offer.enrollment_id,"claim_secret":offer.claim_secret,"signature":signature}),
            )
            .await?;
        match result.state.as_str() {
            "pending" => Ok(false),
            "approved" => Ok(true),
            _ => Err(Error::Authentication),
        }
    }

    /// Bounded poll. Never retry a claim after an ambiguous response.
    pub async fn wait_for_approval(&self, store: &Store, id: Uuid, offer: &EnrollmentOffer) -> Result<()> {
        let waiting = async {
            loop {
                if self.approved(store, id, offer).await? {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_secs(6)).await;
            }
        };
        tokio::select! {
            result = tokio::time::timeout(Duration::from_secs(540),waiting) => result.map_err(|_|Error::Authentication)?,
            _ = tokio::signal::ctrl_c() => Err(Error::Authentication),
        }
    }

    /// Invoke only after the human has approved the displayed code and fingerprint.
    pub async fn claim(&self, store: &Store, id: Uuid, offer: &EnrollmentOffer) -> Result<ServerBinding> {
        self.check_profile(store, id)?;
        if store.binding(id)?.is_some() {
            return Err(Error::Conflict);
        }
        let proof = Zeroizing::new(format!(
            "roxi-profile-enrollment-v1\n{}\n{}\n{}",
            offer.enrollment_id,
            store.installation_id()?,
            offer.claim_secret
        ));
        let signature = store.sign(id, proof.as_bytes())?;
        let binding: ServerBinding = self
            .post(
                "/api/agent/v1/pairing/claim",
                json!({"enrollment_id":offer.enrollment_id,"claim_secret":offer.claim_secret,"signature":signature}),
            )
            .await?;
        store.record_binding(id, &binding)?;
        Ok(binding)
    }
    pub async fn refresh(&self, store: &Store, id: Uuid) -> Result<Access> {
        self.check_profile(store, id)?;
        if store.managed_config(id)?.is_some() {
            return Err(Error::Authentication);
        }
        self.refresh_inner(store, id, None).await
    }
    pub async fn refresh_managed(&self, store: &Store, id: Uuid) -> Result<Access> {
        let c = store.managed_config(id)?.ok_or(Error::Authentication)?;
        if self.origin != c.issuer_origin {
            return Err(Error::Authentication);
        }
        let status = store.tls_status(id)?.ok_or(Error::Authentication)?;
        let access = self.refresh_inner(store, id, Some(&status.fingerprint)).await?;
        if access.principal.organization_id != c.organization_id {
            return Err(Error::Authentication);
        }
        Ok(access)
    }
    async fn refresh_inner(&self, store: &Store, id: Uuid, certificate: Option<&str>) -> Result<Access> {
        let binding = store.binding(id)?.ok_or(Error::Authentication)?;
        let c: Challenge = self
            .post("/api/agent/v1/auth/challenge", json!({"device_id":binding.device_id}))
            .await?;
        if c.challenge_id.is_nil() || c.device_id != binding.device_id || !hex_len(&c.nonce, 64) || c.expires_in != 60 {
            return Err(Error::Authentication);
        }
        let proof = match certificate {
            Some(fp) => format!(
                "roxi-device-access-mtls-v1\n{}\n{}\n{}\n{fp}",
                c.challenge_id, c.device_id, c.nonce
            ),
            None => format!(
                "roxi-device-access-v1\n{}\n{}\n{}",
                c.challenge_id, c.device_id, c.nonce
            ),
        };
        let sig = store.sign(id, proof.as_bytes())?;
        let t: Token = self
            .post(
                "/api/agent/v1/auth/exchange",
                json!({"challenge_id":c.challenge_id,"signature":sig}),
            )
            .await?;
        let token = Zeroizing::new(t.access_token);
        if !hex_len(&token, 64) || t.token_type != "Bearer" || t.expires_in != 300 {
            return Err(Error::Authentication);
        }
        let r = self
            .http
            .get(format!("{}/api/agent/v1/auth/identity", self.origin))
            .bearer_auth(token.as_str())
            .send()
            .await
            .map_err(|_| Error::Transport)?;
        let principal: Principal = self.decode(r).await?;
        if principal.device_id != binding.device_id
            || principal.profile_id != binding.profile_id
            || principal.organization_id.is_nil()
            || principal.user_id <= 0
            || principal.generation <= 0
        {
            return Err(Error::Authentication);
        }
        Ok(Access {
            token,
            expires_in: t.expires_in,
            principal,
        })
    }
}

/// Agent-cgroup observation. No project, worker, host identifier, or local path is transmitted.
/// Use only after the local operator has selected an account to receive the sample.
#[derive(Clone, Debug, Serialize)]
pub struct Observation {
    sample_id: Uuid,
    observed_at_ms: i64,
    cpu_usage_usec: Option<i64>,
    memory_current_bytes: Option<i64>,
    memory_peak_bytes: Option<i64>,
    swap_current_bytes: Option<i64>,
    pids_current: Option<i64>,
    io_read_bytes: Option<i64>,
    io_write_bytes: Option<i64>,
    oom_kills: Option<i64>,
    disk_available_bytes: Option<i64>,
    disk_total_bytes: Option<i64>,
}
impl Observation {
    pub fn from_sample(id: Uuid, sample: &crate::resources::Sample) -> Result<Self> {
        if id.is_nil() || sample.scope != "own_cgroup_not_worker" || sample.timestamp_unix_ms == 0 {
            return Err(Error::Invalid);
        }
        let checked = |v: Option<u64>| v.map(|n| i64::try_from(n).map_err(|_| Error::Invalid)).transpose();
        Ok(Self {
            sample_id: id,
            observed_at_ms: i64::try_from(sample.timestamp_unix_ms).map_err(|_| Error::Invalid)?,
            cpu_usage_usec: checked(sample.cpu_usage_usec)?,
            memory_current_bytes: checked(sample.memory_current_bytes)?,
            memory_peak_bytes: checked(sample.memory_peak_bytes)?,
            swap_current_bytes: checked(sample.swap_current_bytes)?,
            pids_current: checked(sample.pids_current)?,
            io_read_bytes: checked(sample.io_read_bytes)?,
            io_write_bytes: checked(sample.io_write_bytes)?,
            oom_kills: checked(sample.oom_kills)?,
            disk_available_bytes: checked(sample.disk_available_bytes)?,
            disk_total_bytes: checked(sample.disk_total_bytes)?,
        })
    }
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TelemetryAck {
    pub inserted: usize,
    pub duplicates: usize,
}
impl CredentialClient {
    pub async fn submit_observations(
        &self,
        store: &Store,
        id: Uuid,
        access: &Access,
        samples: &[Observation],
    ) -> Result<TelemetryAck> {
        self.check_profile(store, id)?;
        let b = store.binding(id)?.ok_or(Error::Authentication)?;
        if b.profile_id != access.principal.profile_id || b.device_id != access.principal.device_id {
            return Err(Error::Authentication);
        }
        if samples.is_empty() || samples.len() > 32 {
            return Err(Error::Capacity);
        }
        let r = self
            .http
            .post(format!("{}/api/agent/v1/telemetry", self.origin))
            .bearer_auth(access.token.as_str())
            .json(&json!({"samples":samples}))
            .send()
            .await
            .map_err(|_| Error::Transport)?;
        let ack: TelemetryAck = self.decode(r).await?;
        if ack.inserted.checked_add(ack.duplicates) != Some(samples.len()) {
            return Err(Error::Authentication);
        }
        Ok(ack)
    }
}

impl CredentialClient {
    fn check_access(&self, store: &Store, id: Uuid, access: &Access) -> Result<ServerBinding> {
        self.check_profile(store, id)?;
        let b = store.binding(id)?.ok_or(Error::Authentication)?;
        if b.profile_id != access.principal.profile_id || b.device_id != access.principal.device_id {
            return Err(Error::Authentication);
        }
        Ok(b)
    }
    pub async fn read_offer(
        &self,
        store: &Store,
        id: Uuid,
        access: &Access,
        job: Uuid,
    ) -> Result<crate::jobs::read::Offer> {
        let binding = self.check_access(store, id, access)?;
        let r = self
            .http
            .get(format!("{}/api/agent/v1/jobs/{job}", self.origin))
            .bearer_auth(access.token.as_str())
            .send()
            .await
            .map_err(|_| Error::Transport)?;
        let offer: crate::jobs::read::Offer = self.decode(r).await?;
        offer.validate(&binding)?;
        if offer.id != job || offer.organization_id != access.principal.organization_id {
            return Err(Error::Authentication);
        }
        Ok(offer)
    }
    pub async fn claim_read(
        &self,
        store: &Store,
        id: Uuid,
        access: &Access,
        offer: &crate::jobs::read::Offer,
    ) -> Result<crate::jobs::read::Lease> {
        let binding = self.check_access(store, id, access)?;
        offer.validate(&binding)?;
        if offer.organization_id != access.principal.organization_id
            || offer.state != "pending_approval"
            || offer.dispatch_id.is_some()
        {
            return Err(Error::Authentication);
        }
        let signature = store.sign(id, offer.proof_message().as_bytes())?;
        let r = self
            .http
            .post(format!("{}/api/agent/v1/jobs/{}/claim", self.origin, offer.id))
            .bearer_auth(access.token.as_str())
            .json(&json!({"signature":signature}))
            .send()
            .await
            .map_err(|_| Error::Transport)?;
        let lease: crate::jobs::read::Lease = self.decode(r).await?;
        if lease.dispatch_id.is_nil() || lease.expires_in != 120 {
            return Err(Error::Authentication);
        }
        Ok(lease)
    }
    pub async fn complete_read(
        &self,
        store: &Store,
        id: Uuid,
        access: &Access,
        job: Uuid,
        lease: Uuid,
        receipt: &crate::jobs::read::WireReceipt,
    ) -> Result<crate::jobs::read::Completion> {
        self.check_access(store, id, access)?;
        let r = self
            .http
            .post(format!("{}/api/agent/v1/jobs/{job}/complete", self.origin))
            .bearer_auth(access.token.as_str())
            .json(&json!({"dispatch_id":lease,"receipt":receipt}))
            .send()
            .await
            .map_err(|_| Error::Transport)?;
        let ack: crate::jobs::read::Completion = self.decode(r).await?;
        if ack.state != receipt.state {
            return Err(Error::Authentication);
        }
        Ok(ack)
    }
}

impl CredentialClient {
    pub async fn issue_managed(
        &self,
        store: &Store,
        id: Uuid,
        request: &crate::profiles::ManagedRequest,
    ) -> Result<crate::profiles::IssuedCertificate> {
        let config = store.managed_config(id)?.ok_or(Error::Authentication)?;
        let pending = store.pending_managed(id)?.ok_or(Error::Conflict)?;
        if self.origin != config.issuer_origin
            || pending.signature != request.signature
            || pending.proof_message()? != request.proof_message()?
        {
            return Err(Error::Authentication);
        }
        self.post(
            "/api/agent/v1/certificates/issue",
            serde_json::to_value(request).map_err(|_| Error::Invalid)?,
        )
        .await
    }
}
