//! Native signer with fixed client-only leaf policy. The private issuer key is supplied
//! by a trusted service owner, never by HTTP input or from the database.
use ::time::{Duration, OffsetDateTime};
use rcgen::{
    CertificateParams, CertificateSigningRequestParams, DnType, ExtendedKeyUsagePurpose, Issuer, KeyPair,
    KeyUsagePurpose, PKCS_ECDSA_P256_SHA256,
};
use std::sync::Arc;
use tokio_rustls::rustls::{
    self,
    pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, UnixTime},
};
use x509_parser::prelude::*;
pub const RENEW_BEFORE_SECS: i64 = 48 * 3600;
const VALIDITY_DAYS: i64 = 7;
pub struct NativeIssuer {
    issuer: Issuer<'static, KeyPair>,
    roots: rustls::RootCertStore,
    chain: Vec<CertificateDer<'static>>,
    expires: i64,
    validity_seconds: i64,
}
pub struct SignedLeaf {
    pub der: Vec<u8>,
    pub public_key_digest: String,
    pub not_after: i64,
    pub chain_hex: Vec<String>,
}
impl NativeIssuer {
    #[allow(deprecated)]
    pub fn new(ca: Vec<u8>, key: PrivatePkcs8KeyDer<'static>) -> laravel::Result<Self> {
        let (rest, cert) = parse_x509_certificate(&ca).map_err(|_| laravel::abort(422))?;
        laravel::abort_unless(
            rest.is_empty() && cert.is_ca() && cert.validity().is_valid() && cert.subject() == cert.issuer(),
            422,
        )?;
        laravel::abort_unless(
            cert.key_usage()
                .ok()
                .flatten()
                .is_some_and(|ku| ku.value.key_cert_sign()),
            422,
        )?;
        cert.verify_signature(None).map_err(|_| laravel::abort(422))?;
        let expires = cert.validity().not_after.timestamp();
        let provider = rustls::crypto::ring::default_provider();
        let private = PrivateKeyDer::Pkcs8(key);
        let signing = provider
            .key_provider
            .load_private_key(private.clone_key())
            .map_err(|_| laravel::abort(422))?;
        let leaf = CertificateDer::from(ca.clone());
        rustls::sign::CertifiedKey::new(vec![leaf.clone()], signing)
            .keys_match()
            .map_err(|_| laravel::abort(422))?;
        let key =
            KeyPair::from_der_and_sign_algo(&private, &PKCS_ECDSA_P256_SHA256).map_err(|_| laravel::abort(422))?;
        let issuer = Issuer::from_ca_cert_der(&leaf, key).map_err(|_| laravel::abort(422))?;
        let mut roots = rustls::RootCertStore::empty();
        roots.add(leaf).map_err(|_| laravel::abort(422))?;
        Ok(Self {
            issuer,
            roots,
            chain: vec![],
            expires,
            validity_seconds: VALIDITY_DAYS * 86400,
        })
    }
    /// Production-shaped trust: offline root, dedicated online pathLen=0 issuer.
    /// No root signing key is needed by this constructor.
    #[allow(deprecated)]
    pub fn from_intermediate(
        root: Vec<u8>,
        intermediate: Vec<u8>,
        key: PrivatePkcs8KeyDer<'static>,
    ) -> laravel::Result<Self> {
        let (r, root_cert) = parse_x509_certificate(&root).map_err(|_| laravel::abort(422))?;
        let (i, ca) = parse_x509_certificate(&intermediate).map_err(|_| laravel::abort(422))?;
        laravel::abort_unless(
            r.is_empty()
                && i.is_empty()
                && root_cert.is_ca()
                && ca.is_ca()
                && root_cert.subject() == root_cert.issuer()
                && ca.issuer() == root_cert.subject()
                && root_cert.validity().is_valid()
                && ca.validity().is_valid(),
            422,
        )?;
        root_cert.verify_signature(None).map_err(|_| laravel::abort(422))?;
        ca.verify_signature(Some(root_cert.public_key()))
            .map_err(|_| laravel::abort(422))?;
        laravel::abort_unless(
            root_cert
                .key_usage()
                .ok()
                .flatten()
                .is_some_and(|v| v.critical && v.value.key_cert_sign())
                && ca
                    .key_usage()
                    .ok()
                    .flatten()
                    .is_some_and(|v| v.critical && v.value.key_cert_sign()),
            422,
        )?;
        laravel::abort_unless(
            ca.basic_constraints()
                .ok()
                .flatten()
                .is_some_and(|v| v.critical && v.value.ca && v.value.path_len_constraint == Some(0)),
            422,
        )?;
        laravel::abort_unless(
            root_cert
                .basic_constraints()
                .ok()
                .flatten()
                .is_some_and(|v| v.critical && v.value.ca && v.value.path_len_constraint == Some(1)),
            422,
        )?;
        let expires = ca
            .validity()
            .not_after
            .timestamp()
            .min(root_cert.validity().not_after.timestamp());
        let provider = rustls::crypto::ring::default_provider();
        let private = PrivateKeyDer::Pkcs8(key);
        let signing = provider
            .key_provider
            .load_private_key(private.clone_key())
            .map_err(|_| laravel::abort(422))?;
        let cert = CertificateDer::from(intermediate);
        rustls::sign::CertifiedKey::new(vec![cert.clone()], signing)
            .keys_match()
            .map_err(|_| laravel::abort(422))?;
        let key =
            KeyPair::from_der_and_sign_algo(&private, &PKCS_ECDSA_P256_SHA256).map_err(|_| laravel::abort(422))?;
        let issuer = Issuer::from_ca_cert_der(&cert, key).map_err(|_| laravel::abort(422))?;
        let mut roots = rustls::RootCertStore::empty();
        roots.add(CertificateDer::from(root)).map_err(|_| laravel::abort(422))?;
        Ok(Self {
            issuer,
            roots,
            chain: vec![cert],
            expires,
            validity_seconds: VALIDITY_DAYS * 86400,
        })
    }

    pub fn is_intermediate(&self) -> bool {
        self.chain.len() == 1
    }
    /// The online signer reads only its intermediate key from a private operator-owned
    /// directory. Root key must stay elsewhere.
    pub fn from_private_directory(dir: &std::path::Path) -> laravel::Result<Self> {
        Self::from_intermediate(
            read_owned_file(dir, "root.der", false, 32768)?,
            read_owned_file(dir, "issuer.der", false, 32768)?,
            PrivatePkcs8KeyDer::from(read_owned_file(dir, "issuer.pkcs8", true, 4096)?),
        )
    }
    /// Short-lived real leaves for integration fixtures only.
    pub fn with_test_validity(mut self, seconds: i64) -> laravel::Result<Self> {
        laravel::abort_unless(
            laravel::config().app.env.as_str() == "testing" && (2..=86400).contains(&seconds),
            422,
        )?;
        self.validity_seconds = seconds;
        Ok(self)
    }
    pub fn roots(&self) -> rustls::RootCertStore {
        self.roots.clone()
    }
    #[allow(deprecated)]
    pub fn sign(&self, device: &str, der: &[u8]) -> laravel::Result<SignedLeaf> {
        laravel::abort_if(der.is_empty() || der.len() > 8192, 422)?;
        let (rest, parsed) = X509CertificationRequest::from_der(der).map_err(|_| laravel::abort(422))?;
        laravel::abort_unless(rest.is_empty(), 422)?;
        parsed.verify_signature().map_err(|_| laravel::abort(422))?;
        let public_key_digest = hex::encode(ring::digest::digest(
            &ring::digest::SHA256,
            parsed.certification_request_info.subject_pki.raw,
        ));
        let mut csr = CertificateSigningRequestParams::from_der(&der.into()).map_err(|_| laravel::abort(422))?;
        laravel::abort_unless(csr.public_key.algorithm() == &PKCS_ECDSA_P256_SHA256, 422)?;
        let now = OffsetDateTime::now_utc();
        let until = now + Duration::seconds(self.validity_seconds);
        laravel::abort_if(until.unix_timestamp() >= self.expires, 503)?;
        // Ignore all requested names and extensions, including CA and serverAuth.
        let mut params = CertificateParams::default();
        params
            .distinguished_name
            .push(DnType::CommonName, format!("roxi-device-{device}"));
        params.not_before = now - Duration::seconds(60);
        params.not_after = until;
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        params.serial_number = Some(
            hex::decode(crate::domains::devices::services::enrollment_crypto::random_hex::<16>()?)
                .map_err(|_| laravel::abort(500))?
                .into(),
        );
        csr.params = params;
        let cert = csr.signed_by(&self.issuer).map_err(|_| laravel::abort(500))?;
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(self.roots()), provider)
            .build()
            .map_err(|_| laravel::abort(500))?;
        verifier
            .verify_client_cert(cert.der(), &self.chain, UnixTime::now())
            .map_err(|_| laravel::abort(500))?;
        Ok(SignedLeaf {
            der: cert.der().to_vec(),
            public_key_digest,
            not_after: until.unix_timestamp(),
            chain_hex: self.chain.iter().map(|c| hex::encode(c.as_ref())).collect(),
        })
    }
}

fn read_owned_file(dir: &std::path::Path, name: &str, private: bool, max: usize) -> laravel::Result<Vec<u8>> {
    use std::{
        fs,
        io::Read,
        os::unix::fs::{MetadataExt, OpenOptionsExt},
    };
    let m = fs::symlink_metadata(dir).map_err(|_| laravel::abort(422))?;
    laravel::abort_unless(
        dir.is_absolute()
            && dir.canonicalize().ok().as_deref() == Some(dir)
            && m.is_dir()
            && m.uid() == unsafe { libc::geteuid() }
            && m.mode() & 0o077 == 0,
        422,
    )?;
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(dir.join(name))
        .map_err(|_| laravel::abort(422))?;
    let st = file.metadata().map_err(|_| laravel::abort(422))?;
    laravel::abort_unless(
        st.is_file()
            && st.uid() == m.uid()
            && st.nlink() == 1
            && st.mode() & 0o022 == 0
            && (!private || st.mode() & 0o077 == 0)
            && st.len() > 0
            && st.len() <= max as u64,
        422,
    )?;
    let mut out = Vec::new();
    file.take(max as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| laravel::abort(422))?;
    laravel::abort_if(out.len() > max, 422)?;
    Ok(out)
}
pub fn load_server_identity(
    dir: &std::path::Path,
) -> laravel::Result<(Vec<CertificateDer<'static>>, PrivateKeyDer<'static>)> {
    let mut chain = vec![CertificateDer::from(read_owned_file(dir, "server.der", false, 32768)?)];
    match std::fs::symlink_metadata(dir.join("server-chain.der")) {
        Ok(_) => chain.push(CertificateDer::from(read_owned_file(
            dir,
            "server-chain.der",
            false,
            32768,
        )?)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(_) => return Err(laravel::abort(422)),
    }
    let key = PrivatePkcs8KeyDer::from(read_owned_file(dir, "server.pkcs8", true, 4096)?).into();
    Ok((chain, key))
}
