use crate::{Error, Result, profiles::Store};
use std::sync::Arc;
use tokio_rustls::rustls::{self, pki_types::CertificateDer};
use uuid::Uuid;
/// TLS 1.3, normal hostname validation. Explicit profile CA replaces (not augments) system roots.
#[allow(deprecated)]
pub fn profile_tls(store: &Store, id: Uuid) -> Result<Arc<rustls::ClientConfig>> {
    build_tls(store, id, true)
}
/// Only for the issuer's approved bootstrap/recovery lane. Never for WSS or access tokens.
pub(super) fn issuer_recovery_tls(store: &Store, id: Uuid) -> Result<Arc<rustls::ClientConfig>> {
    if store.managed_config(id)?.is_none() || store.trust_anchor(id)?.is_none() {
        return Err(Error::Authentication);
    }
    build_tls(store, id, false)
}
#[allow(deprecated)]
fn build_tls(store: &Store, id: Uuid, with_identity: bool) -> Result<Arc<rustls::ClientConfig>> {
    let mut roots = rustls::RootCertStore::empty();
    if let Some(der) = store.trust_anchor(id)? {
        roots.add(CertificateDer::from(der)).map_err(|_| Error::Invalid)?;
    } else {
        let loaded = rustls_native_certs::load_native_certs();
        let (added, _) = roots.add_parsable_certificates(loaded.certs);
        if added == 0 {
            return Err(Error::Authentication);
        }
    }
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let builder = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| Error::Invalid)?
        .with_root_certificates(roots);
    let mut config = match if with_identity {
        store.tls_client_identity(id)?
    } else {
        None
    } {
        Some((chain, key)) => builder
            .with_client_auth_cert(chain, key)
            .map_err(|_| Error::Authentication)?,
        None => builder.with_no_client_auth(),
    };
    // Do not resume a prior connection across identity rotation.
    config.resumption = rustls::client::Resumption::disabled();
    Ok(Arc::new(config))
}

/// Public WebPKI only; never send a private transport certificate to the web origin.
#[allow(deprecated)]
pub fn bootstrap_web_tls() -> Result<Arc<rustls::ClientConfig>> {
    let mut roots = rustls::RootCertStore::empty();
    let loaded = rustls_native_certs::load_native_certs();
    if roots.add_parsable_certificates(loaded.certs).0 == 0 {
        return Err(Error::Authentication);
    }
    let mut config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| Error::Invalid)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.resumption = rustls::client::Resumption::disabled();
    Ok(Arc::new(config))
}
