use laravel::db;
use serde::Serialize;

#[derive(Debug, Serialize, db::FromRow)]
pub struct Usage {
    pub request_limit: Option<i64>,
    pub window_unit: String,
    pub used: i64,
    pub remaining: Option<i64>,
    pub window_start: String,
    pub resets_at: String,
    #[serde(skip)]
    pub accepted_at: String,
}
impl Usage {
    pub fn exhausted(&self) -> bool {
        self.remaining == Some(0)
    }
}
