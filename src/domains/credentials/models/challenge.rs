use laravel::db;
#[derive(db::FromRow)]
pub struct AuthChallenge {
    pub device_id: String,
    pub organization_id: String,
    pub public_key: String,
    pub nonce: String,
}
