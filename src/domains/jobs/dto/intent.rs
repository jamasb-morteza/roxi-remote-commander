use laravel::db;
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateIntent {
    pub binding_id: String,
    pub request_id: String,
    pub operation: Operation,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    ReadFile { path: String },
    SearchFiles { paths: Vec<String>, query: String },
}
impl Operation {
    pub fn validate(&self) -> laravel::Result<()> {
        let valid = |p: &str| {
            !p.is_empty()
                && p.len() <= 4096
                && !p.chars().any(char::is_control)
                && p.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
        };
        match self {
            Self::ReadFile { path } => laravel::abort_unless(valid(path), 422),
            Self::SearchFiles { paths, query } => laravel::abort_unless(
                !paths.is_empty()
                    && paths.len() <= 32
                    && paths.iter().all(|p| valid(p))
                    && !query.is_empty()
                    && query.len() <= 256
                    && !query.chars().any(char::is_control),
                422,
            ),
        }
    }
}
#[derive(Debug, Serialize, db::FromRow)]
pub struct Intent {
    pub id: String,
    pub state: String,
    pub binding_id: String,
    pub request_id: String,
    pub operation_digest: String,
    pub project_target: Option<serde_json::Value>,
}

#[laravel::input]
#[validate(authenticated)]
pub struct ReadIntentInput {
    #[validate(required, max_length(36))]
    pub binding_id: String,
    #[validate(required, max_length(36))]
    pub request_id: String,
    #[validate(required, max_length(4096))]
    pub path: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct RoutedReadIntentInput {
    #[validate(required, max_length(80))]
    pub machine: String,
    #[validate(max_length(480))]
    pub workspace: Option<String>,
    #[validate(required, max_length(36))]
    pub request_id: String,
    #[validate(required, max_length(4096))]
    pub path: String,
}
