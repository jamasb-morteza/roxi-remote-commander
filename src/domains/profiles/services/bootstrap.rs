use laravel::prelude::*;
use x509_parser::prelude::*;

#[derive(serde::Serialize)]
pub struct BootstrapConfiguration {
    pub root_hex: String,
    pub root_sha256: String,
    pub issuer_origin: String,
    pub gateway_origin: String,
}

fn origin(value: &str) -> laravel::Result<String> {
    let uri: hyper::Uri = value.parse().map_err(|_| laravel::abort(503))?;
    laravel::abort_unless(
        uri.scheme_str() == Some("https")
            && uri.authority().is_some_and(|a| !a.as_str().contains('@'))
            && uri.host().is_some()
            && uri.path() == "/"
            && uri.query().is_none(),
        503,
    )?;
    Ok(format!("https://{}", uri.authority().or_abort(503)?))
}

pub fn configuration() -> laravel::Result<BootstrapConfiguration> {
    let config = laravel::config();
    let alpha = config.section::<crate::config::alpha_web::AlphaWeb>();
    let root_hex = alpha.bootstrap_root_hex.as_ref().or_abort(503)?;
    let issuer_origin = origin(alpha.bootstrap_issuer_origin.as_deref().or_abort(503)?)?;
    let gateway_origin = origin(alpha.bootstrap_gateway_origin.as_deref().or_abort(503)?)?;
    laravel::abort_if(
        root_hex.is_empty() || root_hex.len() > 65536 || issuer_origin == gateway_origin,
        503,
    )?;
    let der = hex::decode(root_hex).map_err(|_| laravel::abort(503))?;
    validate_root(&der)?;
    Ok(BootstrapConfiguration {
        root_hex: hex::encode(&der),
        root_sha256: hex::encode(ring::digest::digest(&ring::digest::SHA256, &der)),
        issuer_origin,
        gateway_origin,
    })
}

pub fn validate_root(der: &[u8]) -> laravel::Result<()> {
    let (rest, cert) = parse_x509_certificate(der).map_err(|_| laravel::abort(503))?;
    laravel::abort_unless(
        rest.is_empty() && cert.is_ca() && cert.subject() == cert.issuer() && cert.validity().is_valid(),
        503,
    )?;
    laravel::abort_unless(
        cert.key_usage()
            .ok()
            .flatten()
            .is_some_and(|ku| ku.critical && ku.value.key_cert_sign()),
        503,
    )?;
    laravel::abort_unless(
        cert.basic_constraints()
            .ok()
            .flatten()
            .is_some_and(|bc| bc.critical && bc.value.ca && bc.value.path_len_constraint == Some(1)),
        503,
    )?;
    cert.verify_signature(None).map_err(|_| laravel::abort(503))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::{BasicConstraints, CertificateParams, IsCa, KeyPair, KeyUsagePurpose};

    #[test]
    fn bootstrap_rejects_bad_origins_and_unsuitable_root() {
        assert_eq!(
            origin("https://issuer.example.test").unwrap(),
            "https://issuer.example.test"
        );
        for value in [
            "http://issuer.example.test",
            "https://user@issuer.example.test",
            "https://issuer.example.test/path",
            "https://issuer.example.test/?x=1",
        ] {
            assert!(origin(value).is_err());
        }
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(1));
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let cert = params.self_signed(&KeyPair::generate().unwrap()).unwrap();
        assert!(validate_root(cert.der()).is_ok());
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        let cert = params.self_signed(&KeyPair::generate().unwrap()).unwrap();
        assert!(validate_root(cert.der()).is_err());
        assert!(validate_root(b"not a certificate").is_err());
    }
}
