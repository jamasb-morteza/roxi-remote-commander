use crate::{Error, Result, profiles::Store};
use std::sync::Arc;
use tokio_rustls::rustls::{self, pki_types::CertificateDer};
use uuid::Uuid;
/// TLS 1.3, normal hostname validation. Explicit profile CA replaces (not augments) system roots.
#[allow(deprecated)]
pub fn profile_tls(store: &Store, id: Uuid) -> Result<Arc<rustls::ClientConfig>> {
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
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| Error::Invalid)?
        .with_root_certificates(roots)
        .with_no_client_auth();
    Ok(Arc::new(config))
}
