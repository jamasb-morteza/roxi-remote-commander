pub struct BeginProfile {
    pub installation_id: String,
    pub display_name: String,
    pub public_key: String,
}
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ProfileIdentity {
    pub profile_id: String,
    pub device_id: String,
    pub installation_id: String,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CertificateCommitment {
    pub request_id: String,
    pub csr_digest: String,
    pub signature: String,
}

#[derive(serde::Serialize)]
pub struct ManagedProfileIdentity {
    pub binding: ProfileIdentity,
    pub organization_id: String,
}
