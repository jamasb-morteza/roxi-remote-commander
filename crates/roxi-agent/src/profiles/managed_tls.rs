use super::{
    Store,
    store::{read_private, write_new},
    tls_identity::{certificate_expiry, fingerprint},
};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    time::{SystemTime, UNIX_EPOCH},
};
use url::Url;
use uuid::Uuid;
pub const RENEW_BEFORE_SECS: i64 = 48 * 3600;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedConfig {
    pub issuer_origin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gateway_origin: Option<String>,
    pub organization_id: Uuid,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedRequest {
    pub request_id: Uuid,
    pub organization_id: Uuid,
    pub device_id: Uuid,
    pub previous_fingerprint: Option<String>,
    pub csr_hex: String,
    pub signature: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IssuedCertificate {
    pub request_id: Uuid,
    pub fingerprint: String,
    pub certificate_hex: String,
    pub chain_hex: Vec<String>,
    pub not_after: i64,
}
#[derive(Clone, Debug, Serialize)]
pub struct ExpiryStatus {
    pub fingerprint: String,
    pub not_after: i64,
    pub expired: bool,
    pub renewal_due: bool,
}
pub fn now() -> Result<i64> {
    i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Invalid)?
            .as_secs(),
    )
    .map_err(|_| Error::Invalid)
}
fn origin(value: &str) -> Result<String> {
    let u = Url::parse(value).map_err(|_| Error::Invalid)?;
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
    Ok(u.origin().ascii_serialization())
}
impl ManagedRequest {
    pub fn proof_message(&self) -> Result<String> {
        let der = hex::decode(&self.csr_hex).map_err(|_| Error::Invalid)?;
        if der.is_empty() || der.len() > 8192 {
            return Err(Error::Invalid);
        }
        Ok(format!(
            "roxi-managed-certificate-v1\n{}\n{}\n{}\n{}\n{}",
            self.request_id,
            self.organization_id,
            self.device_id,
            self.previous_fingerprint.as_deref().unwrap_or("-"),
            fingerprint(&der)
        ))
    }
}
impl Store {
    pub fn managed_config(&self, id: Uuid) -> Result<Option<ManagedConfig>> {
        self.load(id)?;
        let path = self.profile_dir(id).join("managed-tls.json");
        match read_private(&path, 4096) {
            Ok(bytes) => {
                let c: ManagedConfig = serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?;
                if origin(&c.issuer_origin)? != c.issuer_origin
                    || c.organization_id.is_nil()
                    || c.gateway_origin
                        .as_ref()
                        .is_some_and(|g| origin(g).ok().as_ref() != Some(g))
                {
                    return Err(Error::Invalid);
                }
                Ok(Some(c))
            }
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    /// Explicit one-time opt-in. The selected issuer must use the profile's private CA.
    pub fn configure_managed_tls(&self, id: Uuid, organization_id: Uuid, issuer_origin: &str) -> Result<ManagedConfig> {
        self.configure_managed(id, organization_id, issuer_origin, None)
    }

    pub fn configure_bootstrap_tls(
        &self,
        id: Uuid,
        organization_id: Uuid,
        issuer_origin: &str,
        gateway_origin: &str,
    ) -> Result<ManagedConfig> {
        let gateway = origin(gateway_origin)?;
        if gateway == origin(issuer_origin)? {
            return Err(Error::Invalid);
        }
        self.configure_managed(id, organization_id, issuer_origin, Some(gateway))
    }

    fn configure_managed(
        &self,
        id: Uuid,
        organization_id: Uuid,
        issuer_origin: &str,
        gateway_origin: Option<String>,
    ) -> Result<ManagedConfig> {
        if self.enabled(id)?
            || self.binding(id)?.is_none()
            || self.trust_anchor(id)?.is_none()
            || organization_id.is_nil()
        {
            return Err(Error::Authentication);
        }
        if self.managed_config(id)?.is_some() {
            return Err(Error::Conflict);
        }
        let c = ManagedConfig {
            issuer_origin: origin(issuer_origin)?,
            gateway_origin,
            organization_id,
        };
        let dir = self.profile_dir(id);
        write_new(
            &dir.join("managed-tls.json"),
            &serde_json::to_vec(&c).map_err(|_| Error::Invalid)?,
        )?;
        crate::platform::sync_dir(&dir)?;
        Ok(c)
    }
    pub fn tls_expiry(&self, id: Uuid) -> Result<Option<ExpiryStatus>> {
        let Some(g) = self.active_generation(id)? else {
            return Ok(None);
        };
        let der = read_private(&self.tls_generation(id, g)?.join("certificate.der"), 32768)?;
        let not_after = certificate_expiry(&der)?;
        let now = now()?;
        Ok(Some(ExpiryStatus {
            fingerprint: fingerprint(&der),
            not_after,
            expired: not_after <= now,
            renewal_due: not_after - now <= RENEW_BEFORE_SECS,
        }))
    }
    pub fn pending_managed(&self, id: Uuid) -> Result<Option<ManagedRequest>> {
        let c = self.managed_config(id)?.ok_or(Error::Authentication)?;
        let b = self.binding(id)?.ok_or(Error::Authentication)?;
        let path = self.profile_dir(id).join("pending-certificate.json");
        match read_private(&path, 20000) {
            Ok(bytes) => {
                let req: ManagedRequest = serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?;
                if req.organization_id != c.organization_id || req.device_id != b.device_id || req.request_id.is_nil() {
                    return Err(Error::Authentication);
                }
                let csr = read_private(&self.tls_generation(id, req.request_id)?.join("request.der"), 8192)?;
                if hex::encode(csr) != req.csr_hex || self.sign(id, req.proof_message()?.as_bytes())? != req.signature {
                    return Err(Error::Authentication);
                }
                Ok(Some(req))
            }
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    /// Persist exactly one request before network I/O. Reuse it across crashes.
    pub fn prepare_managed(&self, id: Uuid) -> Result<ManagedRequest> {
        if let Some(req) = self.pending_managed(id)? {
            return Ok(req);
        }
        let old = self.tls_expiry(id)?.map(|s| s.fingerprint);
        self.new_managed_request(id, old, false)
    }
    /// Operator-reviewed recovery of a lost/expired issuance receipt, or revoked pin.
    /// Must be disabled. The server independently checks the exact active fingerprint,
    /// signature and fresh owner approval; local override grants no server authority.
    pub fn prepare_managed_recovery(&self, id: Uuid, expected: Option<String>) -> Result<ManagedRequest> {
        if self.enabled(id)? {
            return Err(Error::Conflict);
        }
        if expected
            .as_ref()
            .is_some_and(|v| v.len() != 64 || !v.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')))
        {
            return Err(Error::Invalid);
        }
        self.new_managed_request(id, expected, true)
    }
    fn new_managed_request(&self, id: Uuid, old: Option<String>, replace: bool) -> Result<ManagedRequest> {
        let csr = self.create_tls_csr(id)?;
        self.persist_managed_request(id, csr, old, replace)
    }

    /// Use the original locally generated CSR already approved during pairing.
    pub fn prepare_initial_managed(&self, id: Uuid, generation: Uuid) -> Result<ManagedRequest> {
        if self.enabled(id)? || self.tls_expiry(id)?.is_some() {
            return Err(Error::Conflict);
        }
        if let Some(req) = self.pending_managed(id)? {
            if req.request_id != generation || req.previous_fingerprint.is_some() {
                return Err(Error::Conflict);
            }
            return Ok(req);
        }
        let der = read_private(&self.tls_generation(id, generation)?.join("request.der"), 8192)?;
        self.persist_managed_request(
            id,
            super::CsrRequest {
                generation,
                csr_hex: hex::encode(der),
            },
            None,
            false,
        )
    }

    fn persist_managed_request(
        &self,
        id: Uuid,
        csr: super::CsrRequest,
        old: Option<String>,
        replace: bool,
    ) -> Result<ManagedRequest> {
        let c = self.managed_config(id)?.ok_or(Error::Authentication)?;
        let b = self.binding(id)?.ok_or(Error::Authentication)?;
        let mut req = ManagedRequest {
            request_id: csr.generation,
            organization_id: c.organization_id,
            device_id: b.device_id,
            previous_fingerprint: old,
            csr_hex: csr.csr_hex,
            signature: String::new(),
        };
        req.signature = self.sign(id, req.proof_message()?.as_bytes())?;
        let dir = self.profile_dir(id);
        let body = serde_json::to_vec(&req).map_err(|_| Error::Invalid)?;
        let path = dir.join("pending-certificate.json");
        if replace {
            let staging = dir.join(format!(".pending-{}", Uuid::new_v4()));
            write_new(&staging, &body)?;
            if let Err(e) = crate::platform::atomic_rename_replace(&staging, &path) {
                let _ = fs::remove_file(staging);
                return Err(e);
            }
        } else {
            write_new(&path, &body)?;
        }
        crate::platform::sync_dir(&dir)?;
        Ok(req)
    }
    /// After an authenticated response, verify DER/key/CA and exact fingerprint before activation.
    /// If the response was lost, the persistent request can be replayed; no second CSR is needed.
    pub fn finish_managed(&self, id: Uuid, reply: &IssuedCertificate) -> Result<()> {
        let req = self.pending_managed(id)?.ok_or(Error::Conflict)?;
        if req.request_id != reply.request_id {
            return Err(Error::Authentication);
        }
        if reply.certificate_hex.len() > 65536 {
            return Err(Error::Capacity);
        }
        let der = hex::decode(&reply.certificate_hex).map_err(|_| Error::Invalid)?;
        if fingerprint(&der) != reply.fingerprint || certificate_expiry(&der)? != reply.not_after {
            return Err(Error::Authentication);
        }
        let status = self.import_tls_certificate_with_chain(id, req.request_id, &der, &reply.chain_hex)?;
        let marker = self.tls_generation(id, req.request_id)?.join("managed-issued");
        match read_private(&marker, 1) {
            Ok(v) if v == b"1" => {}
            Ok(_) => return Err(Error::Invalid),
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                write_new(&marker, b"1")?;
                crate::platform::sync_dir(&self.tls_generation(id, req.request_id)?)?;
            }
            Err(e) => return Err(e),
        }
        self.activate_tls_certificate(id, req.request_id, &status.fingerprint)?;
        let dir = self.profile_dir(id);
        fs::remove_file(dir.join("pending-certificate.json"))?;
        crate::platform::sync_dir(&dir)?;
        // Retire only old successfully managed generations, after durable activation.
        // Operator-provisioned keys and unissued staging directories are not touched.
        for entry in fs::read_dir(self.tls_dir(id)?)? {
            let entry = entry?;
            let Ok(g) = Uuid::parse_str(&entry.file_name().to_string_lossy()) else {
                continue;
            };
            if g == req.request_id {
                continue;
            }
            let old = self.tls_generation(id, g)?;
            if read_private(&old.join("managed-issued"), 1).is_ok_and(|v| v == b"1") {
                self.discard_tls_generation(id, g)?;
            }
        }
        Ok(())
    }
}
