use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IssueRequest {
    pub request_id: String,
    pub organization_id: String,
    pub device_id: String,
    pub previous_fingerprint: Option<String>,
    pub csr_hex: String,
    pub signature: String,
}
impl IssueRequest {
    pub fn csr_digest(&self) -> laravel::Result<String> {
        laravel::abort_if(self.csr_hex.is_empty() || self.csr_hex.len() > 16384, 422)?;
        let der = hex::decode(&self.csr_hex).map_err(|_| laravel::abort(422))?;
        Ok(hex::encode(ring::digest::digest(&ring::digest::SHA256, &der)))
    }
    pub fn proof_message(&self) -> laravel::Result<String> {
        Ok(format!(
            "roxi-managed-certificate-v1\n{}\n{}\n{}\n{}\n{}",
            self.request_id,
            self.organization_id,
            self.device_id,
            self.previous_fingerprint.as_deref().unwrap_or("-"),
            self.csr_digest()?
        ))
    }
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct IssuedCertificate {
    pub request_id: String,
    pub fingerprint: String,
    pub certificate_hex: String,
    pub chain_hex: Vec<String>,
    pub not_after: i64,
}
