use serde::{Deserialize, Serialize};

/// Versioned, built-in recipe identifier. No shell text, arbitrary executable,
/// argv, environment overrides, stdin or host PID in the admission contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessRecipe {
    WorkspaceProbeV1,
    WorkspaceProbeHoldV1,
    WorkspaceProbeDualV1,
}

pub(crate) const PROBE_STDOUT: &str = "workspace_probe_v1: ready\n";
pub(crate) const PROBE_STDERR: &str = "workspace_probe_v1: diagnostic\n";

pub(crate) fn expected_streams(recipe: ProcessRecipe, limit: usize) -> (&'static str, &'static str, bool) {
    let stderr = if recipe == ProcessRecipe::WorkspaceProbeDualV1 {
        PROBE_STDERR
    } else {
        ""
    };
    let n = PROBE_STDOUT.len().min(limit);
    let m = stderr.len().min(limit - n);
    (
        &PROBE_STDOUT[..n],
        &stderr[..m],
        n < PROBE_STDOUT.len() || m < stderr.len(),
    )
}

pub const MAX_RUNTIME_MS: u32 = 8_000;
pub const MAX_OUTPUT_BYTES: u32 = 32_768;

pub fn validate_request(cwd: &str, runtime_ms: u32, output_limit_bytes: u32) -> laravel::Result<()> {
    let relative = !cwd.is_empty()
        && cwd.len() <= 4096
        && !cwd.chars().any(char::is_control)
        && cwd
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != ".." && c.len() <= 255 && !c.starts_with(".roxi-edit-"));
    laravel::abort_unless(
        (cwd == "." || relative)
            && (100..=MAX_RUNTIME_MS).contains(&runtime_ms)
            && (1..=MAX_OUTPUT_BYTES).contains(&output_limit_bytes),
        422,
    )
}

// Non-secret admission provenance. Not a bearer token or a local execution
// grant. Only the trusted first-party OAuth path may construct this value.
#[derive(Clone, Debug, PartialEq, Eq, laravel::db::FromRow)]
pub(crate) struct OAuthOrigin {
    pub binding_id: String,
    pub grant_id: i64,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Interaction {
    Continue,
    Stop,
}
impl Interaction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Continue => "continue",
            Self::Stop => "stop",
        }
    }
}
