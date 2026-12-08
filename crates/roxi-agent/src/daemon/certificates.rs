use crate::{Error, Result, profiles::Store};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "operation", rename_all = "snake_case", deny_unknown_fields)]
pub enum CertificateRequest {
    ConfigureManaged {
        profile_id: Uuid,
        organization_id: Uuid,
        issuer_origin: String,
    },
    PrepareRecovery {
        profile_id: Uuid,
        expected_fingerprint: Option<String>,
    },
    PrepareManaged {
        profile_id: Uuid,
    },
    Expiry {
        profile_id: Uuid,
    },
    Csr {
        profile_id: Uuid,
    },
    Status {
        profile_id: Uuid,
    },
    Import {
        profile_id: Uuid,
        generation: Uuid,
        certificate_hex: String,
    },
    PinProof {
        profile_id: Uuid,
        generation: Uuid,
        organization_id: Uuid,
    },
    RotationProof {
        profile_id: Uuid,
        generation: Uuid,
        organization_id: Uuid,
        old_fingerprint: String,
    },
    Activate {
        profile_id: Uuid,
        generation: Uuid,
        fingerprint: String,
    },
    Discard {
        profile_id: Uuid,
        generation: Uuid,
    },
}
impl CertificateRequest {
    pub fn profile_id(&self) -> Uuid {
        match self {
            Self::ConfigureManaged { profile_id, .. }
            | Self::PrepareRecovery { profile_id, .. }
            | Self::PrepareManaged { profile_id }
            | Self::Expiry { profile_id }
            | Self::Csr { profile_id }
            | Self::Status { profile_id }
            | Self::Import { profile_id, .. }
            | Self::PinProof { profile_id, .. }
            | Self::RotationProof { profile_id, .. }
            | Self::Activate { profile_id, .. }
            | Self::Discard { profile_id, .. } => *profile_id,
        }
    }
    pub fn activation_target(&self) -> Option<Uuid> {
        match self {
            Self::Activate { profile_id, .. } => Some(*profile_id),
            _ => None,
        }
    }
    pub fn execute(&self, store: &Store) -> Result<Value> {
        let id = self.profile_id();
        if store.enrollment_pending(id)? {
            return Err(Error::Conflict);
        }
        if store.managed_config(id)?.is_some() {
            if store.enabled(id)? && !matches!(self, Self::Status { .. } | Self::Expiry { .. }) {
                return Err(Error::Conflict);
            }
            if matches!(
                self,
                Self::Activate { .. } | Self::Discard { .. } | Self::Import { .. } | Self::Csr { .. }
            ) {
                return Err(Error::Conflict);
            }
        }
        let result = match self {
            Self::ConfigureManaged {
                profile_id,
                organization_id,
                issuer_origin,
            } => serde_json::to_value(store.configure_managed_tls(*profile_id, *organization_id, issuer_origin)?),
            Self::PrepareRecovery {
                profile_id,
                expected_fingerprint,
            } => serde_json::to_value(store.prepare_managed_recovery(*profile_id, expected_fingerprint.clone())?),
            Self::PrepareManaged { profile_id } => serde_json::to_value(store.prepare_managed(*profile_id)?),
            Self::Expiry { profile_id } => serde_json::to_value(store.tls_expiry(*profile_id)?),

            Self::Csr { profile_id } => serde_json::to_value(store.create_tls_csr(*profile_id)?),
            Self::Status { profile_id } => serde_json::to_value(store.tls_status(*profile_id)?),
            Self::Import {
                profile_id,
                generation,
                certificate_hex,
            } => {
                if certificate_hex.len() > 65536 {
                    return Err(Error::Capacity);
                }
                let der = hex::decode(certificate_hex).map_err(|_| Error::Invalid)?;
                serde_json::to_value(store.import_tls_certificate(*profile_id, *generation, &der)?)
            }
            Self::PinProof {
                profile_id,
                generation,
                organization_id,
            } => serde_json::to_value(store.tls_pin_proof(*profile_id, *generation, *organization_id)?),
            Self::RotationProof {
                profile_id,
                generation,
                organization_id,
                old_fingerprint,
            } => serde_json::to_value(store.tls_rotation_proof(
                *profile_id,
                *generation,
                *organization_id,
                old_fingerprint,
            )?),
            Self::Activate {
                profile_id,
                generation,
                fingerprint,
            } => serde_json::to_value(store.activate_tls_certificate(*profile_id, *generation, fingerprint)?),
            Self::Discard { profile_id, generation } => {
                store.discard_tls_generation(*profile_id, *generation)?;
                Ok(Value::Null)
            }
        };
        result.map_err(|_| Error::Invalid)
    }
}
/// Use exclusive offline store ownership when available; otherwise the running same-UID daemon.
/// No retry after an IPC request: a lost response may follow a completed mutation.
pub async fn local_request(root: &std::path::Path, request: CertificateRequest) -> Result<Value> {
    match Store::open(root) {
        Ok(store) => request.execute(&store),
        Err(Error::Conflict) => {
            let reply = super::control::request(root, &super::control::Request::Certificate { request }).await?;
            if !reply.ok {
                if let Some(message) = reply.error {
                    eprintln!("Certificate control: {message}");
                }
                return Err(Error::Conflict);
            }
            reply
                .data
                .and_then(|v| v.get("certificate").cloned())
                .ok_or(Error::Transport)
        }
        Err(e) => Err(e),
    }
}
