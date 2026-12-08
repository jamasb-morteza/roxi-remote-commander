//! Operator-provisioned, per-profile TLS identities. Keys never leave the local store.
//! Issuer authorization and activation are explicit separate operations.
use super::{
    Store,
    store::{check_dir, read_private, write_new},
};
use crate::{Error, Result};
use rcgen::{CertificateParams, DnType, ExtendedKeyUsagePurpose, KeyPair, KeyUsagePurpose};
use serde::Serialize;
use std::{
    fs::{self, File},
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    sync::Arc,
};
use tokio_rustls::rustls::{
    self,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, UnixTime},
};
use uuid::Uuid;
use zeroize::Zeroizing;
const MAX_CERT: usize = 32768;
const MAX_GENERATIONS: usize = 16;

#[derive(Debug, Serialize)]
pub struct CsrRequest {
    pub generation: Uuid,
    pub csr_hex: String,
}
#[derive(Debug, Serialize)]
pub struct CertificateStatus {
    pub generation: Uuid,
    pub fingerprint: String,
    pub not_after: i64,
}
#[derive(Debug, Serialize)]
pub struct PinProof {
    pub device_id: Uuid,
    pub organization_id: Uuid,
    pub fingerprint: String,
    pub signature: String,
}
pub fn fingerprint(der: &[u8]) -> String {
    hex::encode(ring::digest::digest(&ring::digest::SHA256, der))
}
impl Store {
    pub(super) fn tls_dir(&self, id: Uuid) -> Result<PathBuf> {
        self.load(id)?;
        let dir = self.profile_dir(id).join("tls");
        match fs::DirBuilder::new().mode(0o700).create(&dir) {
            Ok(()) => {
                File::open(self.profile_dir(id))?.sync_all()?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e.into()),
        }
        check_dir(&dir)?;
        Ok(dir)
    }
    pub(super) fn tls_generation(&self, id: Uuid, generation: Uuid) -> Result<PathBuf> {
        if generation.is_nil() {
            return Err(Error::Invalid);
        }
        let dir = self.tls_dir(id)?.join(generation.to_string());
        check_dir(&dir)?;
        Ok(dir)
    }
    /// Creates a new independent key and signed PKCS#10 request.
    pub fn create_tls_csr(&self, id: Uuid) -> Result<CsrRequest> {
        let dir = self.tls_dir(id)?;
        let mut count = 0;
        for entry in fs::read_dir(&dir)? {
            let entry = entry?;
            if Uuid::parse_str(&entry.file_name().to_string_lossy()).is_ok() {
                count += 1;
            }
        }
        if count >= MAX_GENERATIONS {
            return Err(Error::Capacity);
        }
        let generation = Uuid::new_v4();
        let staged = dir.join(generation.to_string());
        fs::DirBuilder::new().mode(0o700).create(&staged)?;
        let result = (|| {
            let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256).map_err(|_| Error::Invalid)?;
            let mut params = CertificateParams::new(Vec::<String>::new()).map_err(|_| Error::Invalid)?;
            params
                .distinguished_name
                .push(DnType::CommonName, format!("roxi-profile-{id}"));
            params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
            params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
            let csr = params.serialize_request(&key).map_err(|_| Error::Invalid)?;
            let secret = Zeroizing::new(key.serialize_der());
            write_new(&staged.join("key.pkcs8"), &secret)?;
            write_new(&staged.join("request.der"), csr.der().as_ref())?;
            File::open(&staged)?.sync_all()?;
            File::open(&dir)?.sync_all()?;
            Ok(CsrRequest {
                generation,
                csr_hex: hex::encode(csr.der().as_ref()),
            })
        })();
        if result.is_err() {
            let _ = fs::remove_dir_all(&staged);
        }
        result
    }
    fn read_chain(&self, dir: &Path) -> Result<Vec<CertificateDer<'static>>> {
        match read_private(&dir.join("chain.json"), 73728) {
            Ok(bytes) => {
                let encoded: Vec<String> = serde_json::from_slice(&bytes).map_err(|_| Error::Invalid)?;
                Self::decode_chain(&encoded)
            }
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(vec![]),
            Err(e) => Err(e),
        }
    }
    fn decode_chain(encoded: &[String]) -> Result<Vec<CertificateDer<'static>>> {
        if encoded.len() > 1 {
            return Err(Error::Capacity);
        }
        encoded
            .iter()
            .map(|value| {
                if value.is_empty() || value.len() > 65536 {
                    return Err(Error::Capacity);
                }
                let bytes = hex::decode(value).map_err(|_| Error::Invalid)?;
                Ok(CertificateDer::from(bytes))
            })
            .collect()
    }
    fn validate_tls_leaf(
        &self,
        id: Uuid,
        dir: &Path,
        der: &[u8],
    ) -> Result<(CertificateDer<'static>, PrivateKeyDer<'static>)> {
        self.validate_tls_chain(id, dir, der, &self.read_chain(dir)?)
    }
    fn validate_tls_chain(
        &self,
        id: Uuid,
        dir: &Path,
        der: &[u8],
        chain: &[CertificateDer<'static>],
    ) -> Result<(CertificateDer<'static>, PrivateKeyDer<'static>)> {
        if der.is_empty() || der.len() > MAX_CERT {
            return Err(Error::Invalid);
        }
        // Explicit private CA only; do not authorize client identity via public system roots.
        let ca = self.trust_anchor(id)?.ok_or(Error::Authentication)?;
        let mut roots = rustls::RootCertStore::empty();
        roots.add(CertificateDer::from(ca)).map_err(|_| Error::Authentication)?;
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider.clone())
            .build()
            .map_err(|_| Error::Authentication)?;
        let leaf = CertificateDer::from(der.to_vec());
        verifier
            .verify_client_cert(&leaf, chain, UnixTime::now())
            .map_err(|_| Error::Authentication)?;
        let bytes = Zeroizing::new(read_private(&dir.join("key.pkcs8"), 4096)?);
        let private = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(bytes.to_vec()));
        let signing = provider
            .key_provider
            .load_private_key(private.clone_key())
            .map_err(|_| Error::Authentication)?;
        rustls::sign::CertifiedKey::new(vec![leaf.clone()], signing)
            .keys_match()
            .map_err(|_| Error::Authentication)?;
        Ok((leaf, private))
    }
    /// Import only an issuer-signed leaf matching the locally generated key. Immutable.
    pub fn import_tls_certificate(&self, id: Uuid, generation: Uuid, der: &[u8]) -> Result<CertificateStatus> {
        self.import_tls_certificate_with_chain(id, generation, der, &[])
    }
    pub fn import_tls_certificate_with_chain(
        &self,
        id: Uuid,
        generation: Uuid,
        der: &[u8],
        encoded: &[String],
    ) -> Result<CertificateStatus> {
        let dir = self.tls_generation(id, generation)?;
        let chain = Self::decode_chain(encoded)?;
        self.validate_tls_chain(id, &dir, der, &chain)?;
        let existing = self.read_chain(&dir)?;
        let path = dir.join("certificate.der");
        if existing != chain {
            // A staged chain is immutable; only create before the first leaf import.
            if !existing.is_empty() || fs::symlink_metadata(&path).is_ok() {
                return Err(Error::Conflict);
            }
            write_new(
                &dir.join("chain.json"),
                &serde_json::to_vec(encoded).map_err(|_| Error::Invalid)?,
            )?;
            File::open(&dir)?.sync_all()?;
        }

        match read_private(&path, MAX_CERT) {
            Ok(old) if old == der => {}
            Ok(_) => return Err(Error::Conflict),
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                write_new(&path, der)?;
                File::open(&dir)?.sync_all()?;
            }
            Err(e) => return Err(e),
        }
        Ok(CertificateStatus {
            generation,
            fingerprint: fingerprint(der),
            not_after: certificate_expiry(der)?,
        })
    }
    /// Produce proof of the exact imported certificate using the enrolled identity key.
    /// This is not an issuer approval; the server must independently authorize the owner.
    pub fn tls_pin_proof(&self, id: Uuid, generation: Uuid, organization_id: Uuid) -> Result<PinProof> {
        if organization_id.is_nil() {
            return Err(Error::Invalid);
        }
        let binding = self.binding(id)?.ok_or(Error::Authentication)?;
        let dir = self.tls_generation(id, generation)?;
        let der = read_private(&dir.join("certificate.der"), MAX_CERT)?;
        self.validate_tls_leaf(id, &dir, &der)?;
        let fp = fingerprint(&der);
        let proof = format!(
            "roxi-device-certificate-pin-v1\n{organization_id}\n{}\n{fp}",
            binding.device_id
        );
        Ok(PinProof {
            device_id: binding.device_id,
            organization_id,
            fingerprint: fp,
            signature: self.sign(id, proof.as_bytes())?,
        })
    }
    pub fn tls_rotation_proof(
        &self,
        id: Uuid,
        generation: Uuid,
        organization_id: Uuid,
        expected: &str,
    ) -> Result<PinProof> {
        if organization_id.is_nil() {
            return Err(Error::Invalid);
        }
        // The enrollment key, not the expiring TLS key, authorizes rotation.
        // Expiration of the old leaf must not prevent recovery via the trusted issuer.
        let old_generation = self.active_generation(id)?.ok_or(Error::Authentication)?;
        let old_dir = self.tls_generation(id, old_generation)?;
        let old_fingerprint = fingerprint(&read_private(&old_dir.join("certificate.der"), MAX_CERT)?);
        if old_fingerprint != expected {
            return Err(Error::Conflict);
        }
        let binding = self.binding(id)?.ok_or(Error::Authentication)?;
        let dir = self.tls_generation(id, generation)?;
        let der = read_private(&dir.join("certificate.der"), MAX_CERT)?;
        self.validate_tls_leaf(id, &dir, &der)?;
        let fp = fingerprint(&der);
        if fp == old_fingerprint {
            return Err(Error::Conflict);
        }
        let message = format!(
            "roxi-device-certificate-rotation-v1\n{organization_id}\n{}\n{}\n{fp}",
            binding.device_id, old_fingerprint
        );
        Ok(PinProof {
            device_id: binding.device_id,
            organization_id,
            fingerprint: fp,
            signature: self.sign(id, message.as_bytes())?,
        })
    }
    /// Explicit local activation after server pin approval. Active pointer replaced atomically.
    /// Requires exclusive store ownership, either directly or through the local daemon.
    pub fn activate_tls_certificate(&self, id: Uuid, generation: Uuid, expected: &str) -> Result<CertificateStatus> {
        let dir = self.tls_generation(id, generation)?;
        let der = read_private(&dir.join("certificate.der"), MAX_CERT)?;
        self.validate_tls_leaf(id, &dir, &der)?;
        let fp = fingerprint(&der);
        if expected != fp {
            return Err(Error::Authentication);
        }
        let root = self.tls_dir(id)?;
        let path = root.join("active");
        let stage = root.join(format!(".active-{}", Uuid::new_v4()));
        write_new(&stage, generation.to_string().as_bytes())?;
        if let Err(e) = fs::rename(&stage, &path) {
            let _ = fs::remove_file(&stage);
            return Err(e.into());
        }
        File::open(root)?.sync_all()?;
        Ok(CertificateStatus {
            generation,
            fingerprint: fp,
            not_after: certificate_expiry(&der)?,
        })
    }
    pub(super) fn active_generation(&self, id: Uuid) -> Result<Option<Uuid>> {
        self.load(id)?;
        let dir = self.profile_dir(id).join("tls");
        match fs::symlink_metadata(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
            Ok(_) => check_dir(&dir)?,
        }
        match read_private(&dir.join("active"), 36) {
            Ok(v) => {
                let id = Uuid::parse_str(std::str::from_utf8(&v).map_err(|_| Error::Invalid)?)
                    .map_err(|_| Error::Invalid)?;
                if id.is_nil() {
                    return Err(Error::Invalid);
                }
                Ok(Some(id))
            }
            Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }
    /// Local explicit disposal of an inactive generation only. The caller must ensure
    /// it is not an issuer-approved candidate awaiting activation. No automatic deletion.
    pub fn discard_tls_generation(&self, id: Uuid, generation: Uuid) -> Result<()> {
        if self.active_generation(id)? == Some(generation) {
            return Err(Error::Conflict);
        }
        let dir = self.tls_generation(id, generation)?;
        fs::remove_dir_all(&dir)?;
        File::open(self.tls_dir(id)?)?.sync_all()?;
        Ok(())
    }
    pub fn tls_status(&self, id: Uuid) -> Result<Option<CertificateStatus>> {
        let Some(generation) = self.active_generation(id)? else {
            return Ok(None);
        };
        let dir = self.tls_generation(id, generation)?;
        let der = read_private(&dir.join("certificate.der"), MAX_CERT)?;
        self.validate_tls_leaf(id, &dir, &der)?;
        Ok(Some(CertificateStatus {
            generation,
            fingerprint: fingerprint(&der),
            not_after: certificate_expiry(&der)?,
        }))
    }
    pub(crate) fn tls_client_identity(
        &self,
        id: Uuid,
    ) -> Result<Option<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)>> {
        let Some(generation) = self.active_generation(id)? else {
            return Ok(None);
        };
        let dir = self.tls_generation(id, generation)?;
        let der = read_private(&dir.join("certificate.der"), MAX_CERT)?;
        let (leaf, key) = self.validate_tls_leaf(id, &dir, &der)?;
        let mut chain = vec![leaf];
        chain.extend(self.read_chain(&dir)?);
        Ok(Some((chain, key)))
    }
}

pub(super) fn certificate_expiry(der: &[u8]) -> Result<i64> {
    let (rest, cert) = x509_parser::parse_x509_certificate(der).map_err(|_| Error::Invalid)?;
    if !rest.is_empty() {
        return Err(Error::Invalid);
    }
    Ok(cert.validity().not_after.timestamp())
}
