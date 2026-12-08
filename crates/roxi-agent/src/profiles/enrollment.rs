//! Durable managed enrollment journal. Only same-UID CLI/daemon may access it.
use super::{
    CsrRequest, ServerBinding, Store,
    store::{read_private, write_new},
};
use crate::{
    Error, Result,
    connections::{
        bootstrap::{Configuration, csr_digest},
        credentials::{CredentialClient, EnrollmentOffer},
        managed_tls::ensure_certificate,
        tls::bootstrap_web_tls,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    path::PathBuf,
};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Phase {
    AwaitingApproval,
    Claiming,
    Claimed,
    Cancelling,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    binding: ServerBinding,
    organization_id: Uuid,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    config: Configuration,
    generation: Uuid,
    csr_digest: String,
    offer: EnrollmentOffer,
    phase: Phase,
    receipt: Option<Receipt>,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Step {
    Running,
    AwaitingApproval {
        authorization_url: String,
        fingerprint: String,
        csr_digest: String,
        root_sha256: String,
    },
    Progress,
    NeedsCertificateApproval {
        authorization_url: String,
        fingerprint: String,
        csr_digest: String,
    },
    Complete {
        device_id: Uuid,
    },
    Cancelled,
    Retryable,
}

impl Store {
    fn enrollment_path(&self, id: Uuid) -> PathBuf {
        self.profile_dir(id).join("pending-enrollment.json")
    }
    fn read_enrollment(&self, id: Uuid) -> Result<Option<Pending>> {
        self.load(id)?;
        match read_private(&self.enrollment_path(id), 140000) {
            Ok(bytes) => Ok(Some(
                serde_json::from_slice(&Zeroizing::new(bytes)).map_err(|_| Error::Invalid)?,
            )),
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    pub fn enrollment_pending(&self, id: Uuid) -> Result<bool> {
        Ok(self.read_enrollment(id)?.is_some())
    }
    fn save_enrollment(&self, id: Uuid, value: &Pending) -> Result<()> {
        let dir = self.profile_dir(id);
        let tmp = dir.join(format!(".enrollment-{}", Uuid::new_v4()));
        let body = Zeroizing::new(serde_json::to_vec(value).map_err(|_| Error::Invalid)?);
        write_new(&tmp, &body)?;
        if let Err(e) = fs::rename(&tmp, self.enrollment_path(id)) {
            let _ = fs::remove_file(tmp);
            return Err(e.into());
        }
        File::open(dir)?.sync_all()?;
        Ok(())
    }
    fn clear_enrollment(&self, id: Uuid) -> Result<()> {
        fs::remove_file(self.enrollment_path(id))?;
        File::open(self.profile_dir(id))?.sync_all()?;
        Ok(())
    }
    fn enrollment_csr(&self, id: Uuid, generation: Uuid) -> Result<CsrRequest> {
        let der = read_private(&self.tls_generation(id, generation)?.join("request.der"), 8192)?;
        Ok(CsrRequest {
            generation,
            csr_hex: hex::encode(der),
        })
    }
}

pub async fn advance(store: &Store, id: Uuid) -> Result<Step> {
    let profile = store.load(id)?;
    let client = CredentialClient::new(&profile.origin, (*bootstrap_web_tls()?).clone())?;
    advance_with_client(store, id, &client).await
}

async fn advance_with_client(store: &Store, id: Uuid, client: &CredentialClient) -> Result<Step> {
    let profile = store.load(id)?;
    if store.enabled(id)? {
        return Err(Error::Conflict);
    }
    let mut p = match store.read_enrollment(id)? {
        Some(p) => p,
        None => {
            if let Some(b) = store.binding(id)? {
                if store.managed_config(id)?.is_some() {
                    if store.pending_managed(id)?.is_some() {
                        ensure_certificate(store, id).await?;
                    }
                    if store.tls_status(id)?.is_some() {
                        return Ok(Step::Complete { device_id: b.device_id });
                    }
                }
                return Err(Error::Conflict);
            }
            let config = client.bootstrap_configuration().await?;
            let root = config.validate(&profile.origin)?;
            if let Some(existing) = store.trust_anchor(id)? {
                if existing != root {
                    return Err(Error::Authentication);
                }
            } else {
                store.set_trust_anchor(id, &root)?;
            }
            let csr = store.create_tls_csr(id)?;
            let offer = match client.begin_managed(store, id, &csr).await {
                Ok(offer) => offer,
                Err(e) => {
                    let _ = store.discard_tls_generation(id, csr.generation);
                    return Err(e);
                }
            };
            let pending = Pending {
                config,
                generation: csr.generation,
                csr_digest: csr_digest(&csr)?,
                offer,
                phase: Phase::AwaitingApproval,
                receipt: None,
            };
            store.save_enrollment(id, &pending)?;
            return waiting(client, &pending, &csr);
        }
    };
    let root = p.config.validate(&profile.origin)?;
    if store.trust_anchor(id)?.as_deref() != Some(root.as_slice()) {
        return Err(Error::Authentication);
    }
    let csr = store.enrollment_csr(id, p.generation)?;
    if csr_digest(&csr)? != p.csr_digest {
        return Err(Error::Authentication);
    }
    if p.phase == Phase::Cancelling {
        return cancel_with_client(store, id, client).await;
    }
    if p.phase == Phase::AwaitingApproval || p.phase == Phase::Claiming {
        if p.phase == Phase::AwaitingApproval {
            if !client.approved(store, id, &p.offer).await? {
                return waiting(client, &p, &csr);
            }
            p.phase = Phase::Claiming;
            store.save_enrollment(id, &p)?;
        }
        // Exact signed claim replay can recover a lost response; never create a new offer here.
        let (binding, organization_id) = client.claim_managed(store, id, &p.offer).await?;
        p.receipt = Some(Receipt {
            binding,
            organization_id,
        });
        p.phase = Phase::Claimed;
        store.save_enrollment(id, &p)?;
        return Ok(Step::Progress);
    }
    let receipt = p.receipt.as_ref().ok_or(Error::Invalid)?;
    store.record_binding(id, &receipt.binding)?;
    if let Some(config) = store.managed_config(id)? {
        if config.organization_id != receipt.organization_id
            || config.issuer_origin != p.config.issuer_origin
            || config.gateway_origin.as_deref() != Some(p.config.gateway_origin.as_str())
        {
            return Err(Error::Authentication);
        }
    } else {
        store.configure_bootstrap_tls(
            id,
            receipt.organization_id,
            &p.config.issuer_origin,
            &p.config.gateway_origin,
        )?;
    }
    if store.pending_managed(id)?.is_some() {
        let pending = store.pending_managed(id)?.ok_or(Error::Conflict)?;
        if pending.request_id != p.generation || pending.previous_fingerprint.is_some() {
            return Err(Error::Authentication);
        }
        if let Err(e) = ensure_certificate(store, id).await {
            if matches!(e, Error::Authentication) {
                return Ok(Step::NeedsCertificateApproval {
                    authorization_url: format!("{}&reapprove=1", client.managed_authorization_url(&p.offer, &csr)?),
                    fingerprint: p.offer.fingerprint.clone(),
                    csr_digest: p.csr_digest.clone(),
                });
            }
            return Err(e);
        }
    } else if store.tls_expiry(id)?.is_none() {
        store.prepare_initial_managed(id, p.generation)?;
        if let Err(e) = ensure_certificate(store, id).await {
            if matches!(e, Error::Authentication) {
                return Ok(Step::NeedsCertificateApproval {
                    authorization_url: format!("{}&reapprove=1", client.managed_authorization_url(&p.offer, &csr)?),
                    fingerprint: p.offer.fingerprint.clone(),
                    csr_digest: p.csr_digest.clone(),
                });
            }
            return Err(e);
        }
    }
    let status = store.tls_status(id)?.ok_or(Error::Authentication)?;
    if status.generation != p.generation {
        return Err(Error::Authentication);
    }
    store.clear_enrollment(id)?;
    Ok(Step::Complete {
        device_id: receipt.binding.device_id,
    })
}

fn waiting(client: &CredentialClient, p: &Pending, csr: &CsrRequest) -> Result<Step> {
    Ok(Step::AwaitingApproval {
        authorization_url: client.managed_authorization_url(&p.offer, csr)?,
        fingerprint: p.offer.fingerprint.clone(),
        csr_digest: p.csr_digest.clone(),
        root_sha256: p.config.root_sha256.clone(),
    })
}

pub async fn cancel(store: &Store, id: Uuid) -> Result<Step> {
    let profile = store.load(id)?;
    let client = CredentialClient::new(&profile.origin, (*bootstrap_web_tls()?).clone())?;
    cancel_with_client(store, id, &client).await
}

async fn cancel_with_client(store: &Store, id: Uuid, client: &CredentialClient) -> Result<Step> {
    if store.enabled(id)? || store.binding(id)?.is_some() {
        return Err(Error::Conflict);
    }
    let Some(mut p) = store.read_enrollment(id)? else {
        return Ok(Step::Cancelled);
    };
    if !matches!(p.phase, Phase::AwaitingApproval | Phase::Cancelling) {
        return Err(Error::Conflict);
    }
    p.phase = Phase::Cancelling;
    store.save_enrollment(id, &p)?;
    client.cancel_managed(store, id, &p.offer).await?;
    // Clear only after authenticated server cancellation. A crash here may leave an unused CSR.
    store.clear_enrollment(id)?;
    store.discard_tls_generation(id, p.generation)?;
    Ok(Step::Cancelled)
}

pub async fn step(store: &Store, id: Uuid, cancel_requested: bool) -> Result<Step> {
    match if cancel_requested {
        cancel(store, id).await
    } else {
        advance(store, id).await
    } {
        Err(Error::Transport | Error::Capacity) => Ok(Step::Retryable),
        other => other,
    }
}

#[cfg(test)]
#[path = "../../tests/support/mod.rs"]
mod tls_support;

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::{BasicConstraints, CertificateParams, IsCa, KeyPair, KeyUsagePurpose};
    use serde_json::{Value, json};
    use std::{os::unix::fs::MetadataExt, time::Duration};
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
        time::timeout,
    };

    async fn request<S: AsyncReadExt + Unpin>(s: &mut S) -> (String, Value) {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(s.read_u8().await.unwrap());
            assert!(head.len() < 8192);
        }
        let text = String::from_utf8(head).unwrap();
        let line = text.lines().next().unwrap().to_owned();
        let n = text
            .lines()
            .find_map(|line| {
                let (k, v) = line.split_once(':')?;
                if k.eq_ignore_ascii_case("content-length") {
                    v.trim().parse::<usize>().ok()
                } else {
                    None
                }
            })
            .unwrap_or(0);
        assert!(n < 4096);
        let mut bytes = vec![0; n];
        s.read_exact(&mut bytes).await.unwrap();
        (
            line,
            if n == 0 {
                Value::Null
            } else {
                serde_json::from_slice(&bytes).unwrap()
            },
        )
    }

    async fn reply<S: AsyncWriteExt + Unpin>(s: &mut S, body: Value) {
        let body = body.to_string();
        s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body).as_bytes()).await.unwrap();
        s.shutdown().await.unwrap();
    }

    #[tokio::test]
    async fn lost_claim_reply_replays_same_offer_after_store_reopen() {
        let (acceptor, tls) = tls_support::tls_fixture();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("https://localhost:{}", listener.local_addr().unwrap().port());
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state");
        let s = Store::open(&path).unwrap();
        let p = s.create(&origin, "Recovery fixture").unwrap();
        let id = p.id;
        let fingerprint = crate::connections::bootstrap::digest(&hex::decode(&p.public_key).unwrap());
        let install = s.installation_id().unwrap();
        let remote = ServerBinding {
            profile_id: Uuid::new_v4(),
            device_id: Uuid::new_v4(),
            installation_id: Uuid::new_v4(),
        };
        let expected = remote.clone();
        let org = Uuid::new_v4();
        let enrollment = Uuid::new_v4();
        let secret = "ef".repeat(32);
        let server_secret = secret.clone();
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(1));
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let root = params
            .self_signed(&KeyPair::generate().unwrap())
            .unwrap()
            .der()
            .to_vec();
        let root_hash = crate::connections::bootstrap::digest(&root);
        let server = tokio::spawn(async move {
            let mut first_claim = None;
            for i in 0..5 {
                let (tcp, _) = listener.accept().await.unwrap();
                let mut stream = acceptor.accept(tcp).await.unwrap();
                let (line, data) = request(&mut stream).await;
                let answer = match i {
                    0 => {
                        assert!(line.starts_with("GET /api/agent/v1/bootstrap "));
                        json!({"root_hex":hex::encode(&root),"root_sha256":root_hash,"issuer_origin":"https://localhost:1","gateway_origin":"https://localhost:2"})
                    }
                    1 => {
                        assert!(line.starts_with("POST /api/agent/v1/pairing/managed/begin "));
                        assert_eq!(data["installation_id"], install.to_string());
                        json!({"enrollment_id":enrollment,"code":"ab".repeat(12),"claim_secret":server_secret,"fingerprint":fingerprint})
                    }
                    2 => {
                        assert!(line.starts_with("POST /api/agent/v1/pairing/status "));
                        json!({"state":"approved"})
                    }
                    3 => {
                        assert!(line.starts_with("POST /api/agent/v1/pairing/managed/claim "));
                        first_claim = Some(data);
                        continue;
                    }
                    _ => {
                        assert!(line.starts_with("POST /api/agent/v1/pairing/managed/claim "));
                        assert_eq!(Some(data), first_claim);
                        json!({"binding":remote,"organization_id":org})
                    }
                };
                reply(&mut stream, answer).await;
            }
        });
        let client = CredentialClient::new(&origin, (*tls).clone()).unwrap();
        let step = advance_with_client(&s, id, &client).await.unwrap();
        match step {
            Step::AwaitingApproval { authorization_url, .. } => assert!(!authorization_url.contains(&secret)),
            _ => panic!("expected authorization link"),
        }
        let journal = s.enrollment_path(id);
        assert_eq!(fs::metadata(&journal).unwrap().mode() & 0o777, 0o600);
        let generation = s.read_enrollment(id).unwrap().unwrap().generation;
        assert!(advance_with_client(&s, id, &client).await.is_err());
        assert!(s.read_enrollment(id).unwrap().unwrap().phase == Phase::Claiming);
        assert!(s.binding(id).unwrap().is_none());
        drop(s);
        let s = Store::open(&path).unwrap();
        assert!(matches!(
            advance_with_client(&s, id, &client).await.unwrap(),
            Step::Progress
        ));
        assert_eq!(s.read_enrollment(id).unwrap().unwrap().generation, generation);
        assert!(s.read_enrollment(id).unwrap().unwrap().phase == Phase::Claimed);
        drop(s);
        let s = Store::open(&path).unwrap();
        // The issuer is unavailable, but the binding and original CSR request are durable.
        assert!(advance_with_client(&s, id, &client).await.is_err());
        assert_eq!(s.binding(id).unwrap(), Some(expected));
        assert_eq!(s.pending_managed(id).unwrap().unwrap().request_id, generation);
        assert!(s.set_enabled(id, true).is_err());
        assert!(s.enrollment_pending(id).unwrap());
        timeout(Duration::from_secs(8), server).await.unwrap().unwrap();
    }
}
