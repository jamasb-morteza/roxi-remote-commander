use crate::{Error, Result, profiles::CsrRequest};
use serde::{Deserialize, Serialize};
use url::Url;
use x509_parser::prelude::*;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Configuration {
    pub root_hex: String,
    pub root_sha256: String,
    pub issuer_origin: String,
    pub gateway_origin: String,
}

fn checked_origin(value: &str) -> Result<()> {
    let url = Url::parse(value).map_err(|_| Error::Invalid)?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || url.origin().ascii_serialization() != value
    {
        return Err(Error::Invalid);
    }
    Ok(())
}

pub fn digest(der: &[u8]) -> String {
    hex::encode(ring::digest::digest(&ring::digest::SHA256, der))
}

pub fn csr_digest(csr: &CsrRequest) -> Result<String> {
    if csr.generation.is_nil() || csr.csr_hex.is_empty() || csr.csr_hex.len() > 16384 {
        return Err(Error::Invalid);
    }
    Ok(digest(&hex::decode(&csr.csr_hex).map_err(|_| Error::Invalid)?))
}

impl Configuration {
    pub fn validate(&self, web_origin: &str) -> Result<Vec<u8>> {
        checked_origin(&self.issuer_origin)?;
        checked_origin(&self.gateway_origin)?;
        if self.issuer_origin == self.gateway_origin
            || self.issuer_origin == web_origin
            || self.gateway_origin == web_origin
            || self.root_hex.is_empty()
            || self.root_hex.len() > 65536
        {
            return Err(Error::Authentication);
        }
        let der = hex::decode(&self.root_hex).map_err(|_| Error::Invalid)?;
        if digest(&der) != self.root_sha256 {
            return Err(Error::Authentication);
        }
        let (rest, cert) = parse_x509_certificate(&der).map_err(|_| Error::Invalid)?;
        if !rest.is_empty()
            || !cert.is_ca()
            || cert.subject() != cert.issuer()
            || !cert.validity().is_valid()
            || !cert
                .key_usage()
                .ok()
                .flatten()
                .is_some_and(|ku| ku.critical && ku.value.key_cert_sign())
            || !cert
                .basic_constraints()
                .ok()
                .flatten()
                .is_some_and(|bc| bc.critical && bc.value.ca && bc.value.path_len_constraint == Some(1))
        {
            return Err(Error::Authentication);
        }
        cert.verify_signature(None).map_err(|_| Error::Authentication)?;
        Ok(der)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::{BasicConstraints, CertificateParams, IsCa, KeyPair, KeyUsagePurpose};

    fn root(path_len: u8) -> Vec<u8> {
        let mut params = CertificateParams::default();
        params.is_ca = IsCa::Ca(BasicConstraints::Constrained(path_len));
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        params
            .self_signed(&KeyPair::generate().unwrap())
            .unwrap()
            .der()
            .to_vec()
    }

    #[test]
    fn bootstrap_requires_exact_root_and_separate_https_origins() {
        let der = root(1);
        let mut c = Configuration {
            root_hex: hex::encode(&der),
            root_sha256: digest(&der),
            issuer_origin: "https://issuer.example.test".into(),
            gateway_origin: "https://agent.example.test".into(),
        };
        assert_eq!(c.validate("https://web.example.test").unwrap(), der);
        c.root_sha256 = "00".repeat(32);
        assert!(c.validate("https://web.example.test").is_err());
        c.root_sha256 = digest(&der);
        c.gateway_origin = "http://agent.example.test".into();
        assert!(c.validate("https://web.example.test").is_err());
        c.gateway_origin = "https://web.example.test".into();
        assert!(c.validate("https://web.example.test").is_err());
        c.gateway_origin = "https://agent.example.test".into();
        let unsuitable = root(0);
        c.root_hex = hex::encode(&unsuitable);
        c.root_sha256 = digest(&unsuitable);
        assert!(c.validate("https://web.example.test").is_err());
    }
}
