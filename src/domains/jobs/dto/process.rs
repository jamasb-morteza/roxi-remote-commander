use serde::{Deserialize, Serialize};

/// Versioned, built-in recipe identifier. No shell text, arbitrary executable,
/// argv, environment overrides, stdin or host PID in the admission contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessRecipe {
    WorkspaceProbeV1,
    WorkspaceProbeHoldV1,
    WorkspaceProbeDualV1,
    WorkspaceManifestCheckV1,
    WorkspaceExecutableV1,
    OwnerShellV1,
    VerifyV1,
    GitOpsV1,
    PatchVerifyV1,
    ServiceInspectV1,
}

/// Structured cross-platform verifier contract for `run_verify` (`verify_v1`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VerifySpec {
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}
impl VerifySpec {
    pub fn valid(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "auto" | "cargo_check" | "cargo_test" | "tsc" | "npm_test" | "pytest" | "go_test"
        ) && self.target.as_deref().is_none_or(|t| {
            !t.is_empty()
                && t.len() <= 128
                && !t.starts_with('-')
                && t.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/' | b':' | b'@'))
                && !t.contains("..")
        })
    }
}

/// Cross-platform structured git inspection & checkpoint contract (`git_ops_v1`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GitOpsSpec {
    pub action: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stat_only: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_lines: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint: Option<String>,
}
impl GitOpsSpec {
    pub fn valid(&self) -> bool {
        let safe_ref = |s: &str| {
            !s.is_empty()
                && s.len() <= 128
                && !s.starts_with('-')
                && !s.contains("..")
                && !s.contains("//")
                && s.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'/' | b'~' | b'^'))
        };
        let safe_label = |s: &str| {
            !s.is_empty() && s.len() <= 64 && s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        };
        let safe_path = |p: &str| {
            !p.is_empty()
                && p.len() <= 1024
                && !p.starts_with('-')
                && !p.chars().any(char::is_control)
                && p.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
        };
        match self.action.as_str() {
            "smart_diff" => {
                self.label.is_none()
                    && self.checkpoint.is_none()
                    && self.base.as_deref().is_none_or(safe_ref)
                    && self.path.as_deref().is_none_or(safe_path)
                    && self.max_lines.is_none_or(|n| (1..=1000).contains(&n))
            }
            "checkpoint_create" => {
                self.base.is_none()
                    && self.path.is_none()
                    && self.stat_only.is_none()
                    && self.max_lines.is_none()
                    && self.checkpoint.is_none()
                    && self.label.as_deref().is_none_or(safe_label)
            }
            "checkpoint_list" => {
                self.base.is_none()
                    && self.path.is_none()
                    && self.stat_only.is_none()
                    && self.max_lines.is_none()
                    && self.label.is_none()
                    && self.checkpoint.is_none()
            }
            "checkpoint_restore" => {
                self.base.is_none()
                    && self.path.is_none()
                    && self.stat_only.is_none()
                    && self.max_lines.is_none()
                    && self.label.is_none()
                    && self.checkpoint.as_deref().is_some_and(safe_label)
            }
            _ => false,
        }
    }
}

/// Combined atomic multi-file patch + structured verify contract (`patch_verify_v1`).
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchVerifySpec {
    pub edits: Vec<super::intent::BatchEditSpec>,
    pub verify: VerifySpec,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rollback_on_fail: Option<bool>,
}
impl PatchVerifySpec {
    pub fn valid(&self) -> bool {
        let valid_path = |p: &str| {
            !p.is_empty()
                && p.len() <= 4096
                && !p.chars().any(char::is_control)
                && p.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
        };
        let valid_rev = |r: &str| r.len() == 64 && r.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'));
        self.verify.valid()
            && !self.edits.is_empty()
            && self.edits.len() <= 16
            && self.edits.iter().all(|e| {
                valid_path(&e.path)
                    && e.expected_revision.as_deref().is_none_or(valid_rev)
                    && !e.old_text.is_empty()
                    && e.old_text != e.new_text
                    && e.old_text.len() <= 65536
                    && e.new_text.len() <= 65536
                    && e.expected_replacements.is_none_or(|n| (1..=100).contains(&n))
            })
    }
}

/// Cross-platform service inspection contract (`service_inspect_v1`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServiceInspectSpec {
    pub service: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub log_lines: Option<u32>,
}
impl ServiceInspectSpec {
    pub fn valid(&self) -> bool {
        !self.service.is_empty()
            && self.service.len() <= 128
            && !self.service.starts_with('-')
            && self
                .service
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'@' | b':'))
            && self.scope.as_deref().is_none_or(|s| matches!(s, "system" | "user"))
            && self.log_lines.is_none_or(|n| n <= 100)
    }
}

/// Exact local image and executable contract; no shell expansion or host env.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExecutableSpec {
    pub image: String,
    pub entry: String,
    pub argv: Vec<String>,
}
impl ExecutableSpec {
    pub fn valid(&self) -> bool {
        self.image
            .strip_prefix("sha256:")
            .is_some_and(|id| id.len() == 64 && id.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')))
            && self.entry.starts_with('/')
            && self.entry.len() <= 1024
            && !self.entry.chars().any(char::is_control)
            && self.entry[1..]
                .split('/')
                .all(|c| !c.is_empty() && c != "." && c != "..")
            && self.argv.len() <= 64
            && self
                .argv
                .iter()
                .all(|a| a.len() <= 4096 && !a.chars().any(char::is_control))
            && self.argv.iter().map(|a| a.len()).sum::<usize>() <= 8192
    }
}
pub const EXECUTABLE_CHUNK_BYTES: usize = 4096;
pub const EXECUTABLE_OUTPUT_BYTES: u32 = 32768;

pub const MANIFEST_FILES: [&str; 4] = ["composer.json", "composer.lock", "package.json", "package-lock.json"];
pub const MANIFEST_RECORD_BYTES: usize = 32;
pub const MANIFEST_REPORT_BYTES: usize = MANIFEST_FILES.len() * MANIFEST_RECORD_BYTES;
pub const MANIFEST_STATES: [&str; 4] = ["valid", "missing", "invalid", "refused"];
pub fn manifest_record(name: &str, state: &str) -> String {
    format!("{name:<23} {state:>7}\n")
}
pub fn valid_manifest_record(cursor: usize, data: &str) -> bool {
    cursor.is_multiple_of(MANIFEST_RECORD_BYTES)
        && data.len() == MANIFEST_RECORD_BYTES
        && MANIFEST_FILES
            .get(cursor / MANIFEST_RECORD_BYTES)
            .is_some_and(|name| MANIFEST_STATES.iter().any(|state| manifest_record(name, state) == data))
}
pub fn valid_manifest_report(data: &str) -> bool {
    data.is_ascii()
        && data.len() == MANIFEST_REPORT_BYTES
        && data
            .as_bytes()
            .chunks(MANIFEST_RECORD_BYTES)
            .enumerate()
            .all(|(i, part)| valid_manifest_record(i * MANIFEST_RECORD_BYTES, std::str::from_utf8(part).unwrap_or("")))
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
pub const TOOL_PROCESS_MAX_RUNTIME_MS: u32 = 60_000;
pub const OWNER_SHELL_MAX_RUNTIME_MS: u32 = 600_000;
pub const OWNER_SHELL_MAX_OUTPUT_BYTES: u32 = 1_048_576;
pub const OWNER_SHELL_CHUNK_BYTES: usize = 32_768;
pub const OWNER_SHELL_MAX_COMMAND_BYTES: usize = 16_384;

pub fn valid_shell_command(command: &str) -> bool {
    !command.trim().is_empty() && command.len() <= OWNER_SHELL_MAX_COMMAND_BYTES && !command.contains('\0')
}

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

/// -1 means no verified workload exit code (deadline/output limit/runtime stop).
pub(crate) fn validate_executable_receipt(
    receipt: &super::read_lease::ReadReceipt,
    limit: usize,
) -> laravel::Result<()> {
    laravel::abort_unless(
        receipt.stdout.len() + receipt.stderr.len() <= limit
            && !receipt.stdout.contains('\0')
            && !receipt.stderr.contains('\0')
            && match receipt.state.as_str() {
                "succeeded" => receipt.exit_code == 0,
                "failed" => receipt.exit_code == -1 || (1..=255).contains(&receipt.exit_code),
                _ => false,
            },
        422,
    )
}
