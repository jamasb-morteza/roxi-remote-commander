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
