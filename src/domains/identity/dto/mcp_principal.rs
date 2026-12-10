use laravel::db;

#[derive(Debug, db::FromRow)]
pub struct Principal {
    pub id: String,
    pub organization_id: String,
    pub actor_id: i64,
    pub can_submit: bool,
}
