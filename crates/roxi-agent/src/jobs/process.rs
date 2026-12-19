//! Local operator pilot only. Never converts an admitted Hub request into
//! executable authority. The fixed recipe has no caller-supplied program.
use crate::{Error, Result, journal::JobIdentity};
#[cfg(target_os = "linux")]
use crate::{
    filesystem::Workspace,
    journal::{Journal, Receipt},
    process::process_worker::{NativeProcessBackend, ProcessControl},
    profiles::Store,
};
use serde::{Deserialize, Serialize};
use std::path::Path;
#[cfg(target_os = "linux")]
use std::{path::PathBuf, sync::Arc};
use uuid::Uuid;
#[cfg(target_os = "linux")]
mod executable;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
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
    pub edits: Vec<crate::filesystem::BatchEditSpec>,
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
pub const TOOL_PROCESS_MAX_RUNTIME_MS: u32 = 60_000;
pub const OWNER_SHELL_MAX_RUNTIME_MS: u32 = 600_000;
pub const OWNER_SHELL_MAX_OUTPUT_BYTES: u32 = 1_048_576;
pub const OWNER_SHELL_CHUNK_BYTES: usize = 32_768;
pub const OWNER_SHELL_MAX_COMMAND_BYTES: usize = 16_384;

pub fn valid_shell_command(command: &str) -> bool {
    !command.trim().is_empty() && command.len() <= OWNER_SHELL_MAX_COMMAND_BYTES && !command.contains('\0')
}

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

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProcessRequest {
    StartProcess {
        recipe: ProcessRecipe,
        cwd: String,
        runtime_ms: u32,
        output_limit_bytes: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        executable: Option<ExecutableSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        shell_command: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        verify: Option<VerifySpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        git_ops: Option<GitOpsSpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        patch_verify: Option<PatchVerifySpec>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        service_inspect: Option<ServiceInspectSpec>,
    },
}
impl ProcessRequest {
    pub(crate) fn holds_for_interaction(&self) -> bool {
        matches!(
            self,
            Self::StartProcess {
                recipe: ProcessRecipe::WorkspaceProbeHoldV1,
                ..
            }
        )
    }
    pub(crate) fn dual_stream(&self) -> bool {
        matches!(
            self,
            Self::StartProcess {
                recipe: ProcessRecipe::WorkspaceProbeDualV1,
                ..
            }
        )
    }
    pub(crate) fn manifest_check(&self) -> bool {
        matches!(
            self,
            Self::StartProcess {
                recipe: ProcessRecipe::WorkspaceManifestCheckV1,
                ..
            }
        )
    }
    pub(crate) fn executable(&self) -> Option<&ExecutableSpec> {
        match self {
            Self::StartProcess {
                recipe: ProcessRecipe::WorkspaceExecutableV1,
                executable,
                ..
            } => executable.as_ref(),
            _ => None,
        }
    }
    pub(crate) fn shell_command(&self) -> Option<&str> {
        match self {
            Self::StartProcess {
                recipe: ProcessRecipe::OwnerShellV1,
                shell_command,
                ..
            } => shell_command.as_deref(),
            _ => None,
        }
    }
    pub(crate) fn verify(&self) -> Option<&VerifySpec> {
        match self {
            Self::StartProcess {
                recipe: ProcessRecipe::VerifyV1,
                verify,
                ..
            } => verify.as_ref(),
            _ => None,
        }
    }
    pub(crate) fn git_ops(&self) -> Option<&GitOpsSpec> {
        match self {
            Self::StartProcess {
                recipe: ProcessRecipe::GitOpsV1,
                git_ops,
                ..
            } => git_ops.as_ref(),
            _ => None,
        }
    }
    pub(crate) fn patch_verify(&self) -> Option<&PatchVerifySpec> {
        match self {
            Self::StartProcess {
                recipe: ProcessRecipe::PatchVerifyV1,
                patch_verify,
                ..
            } => patch_verify.as_ref(),
            _ => None,
        }
    }
    pub(crate) fn service_inspect(&self) -> Option<&ServiceInspectSpec> {
        match self {
            Self::StartProcess {
                recipe: ProcessRecipe::ServiceInspectV1,
                service_inspect,
                ..
            } => service_inspect.as_ref(),
            _ => None,
        }
    }
    pub(crate) fn durable_output(&self) -> bool {
        self.dual_stream()
            || self.manifest_check()
            || self.executable().is_some()
            || self.shell_command().is_some()
            || self.verify().is_some()
            || self.git_ops().is_some()
            || self.patch_verify().is_some()
            || self.service_inspect().is_some()
    }
    pub(crate) fn parameters(&self) -> (&str, u32, u32) {
        match self {
            Self::StartProcess {
                cwd,
                runtime_ms,
                output_limit_bytes,
                ..
            } => (cwd, *runtime_ms, *output_limit_bytes),
        }
    }
    pub fn validate(&self) -> Result<()> {
        let (cwd, runtime, output) = self.parameters();
        let Self::StartProcess {
            recipe,
            executable,
            shell_command,
            verify,
            git_ops,
            patch_verify,
            service_inspect,
            ..
        } = self;
        if *recipe == ProcessRecipe::WorkspaceExecutableV1 {
            if shell_command.is_some()
                || verify.is_some()
                || git_ops.is_some()
                || patch_verify.is_some()
                || service_inspect.is_some()
                || cwd != "."
                || !(1000..=30000).contains(&runtime)
                || runtime % 1000 != 0
                || !(1..=EXECUTABLE_OUTPUT_BYTES).contains(&output)
                || !executable.as_ref().is_some_and(ExecutableSpec::valid)
            {
                return Err(Error::Invalid);
            }
            return Ok(());
        }
        if *recipe == ProcessRecipe::OwnerShellV1 {
            if executable.is_some()
                || verify.is_some()
                || git_ops.is_some()
                || patch_verify.is_some()
                || service_inspect.is_some()
                || (cwd != "." && !crate::filesystem::valid_directory_path(cwd))
                || !(100..=OWNER_SHELL_MAX_RUNTIME_MS).contains(&runtime)
                || !(1..=OWNER_SHELL_MAX_OUTPUT_BYTES).contains(&output)
                || !shell_command.as_deref().is_some_and(valid_shell_command)
            {
                return Err(Error::Invalid);
            }
            return Ok(());
        }
        if *recipe == ProcessRecipe::VerifyV1 {
            if executable.is_some()
                || shell_command.is_some()
                || git_ops.is_some()
                || patch_verify.is_some()
                || service_inspect.is_some()
                || (cwd != "." && !crate::filesystem::valid_directory_path(cwd))
                || !(100..=TOOL_PROCESS_MAX_RUNTIME_MS).contains(&runtime)
                || !(1..=EXECUTABLE_OUTPUT_BYTES).contains(&output)
                || !verify.as_ref().is_some_and(VerifySpec::valid)
            {
                return Err(Error::Invalid);
            }
            return Ok(());
        }
        if *recipe == ProcessRecipe::GitOpsV1 {
            if executable.is_some()
                || shell_command.is_some()
                || verify.is_some()
                || patch_verify.is_some()
                || service_inspect.is_some()
                || (cwd != "." && !crate::filesystem::valid_directory_path(cwd))
                || !(100..=TOOL_PROCESS_MAX_RUNTIME_MS).contains(&runtime)
                || !(1..=EXECUTABLE_OUTPUT_BYTES).contains(&output)
                || !git_ops.as_ref().is_some_and(GitOpsSpec::valid)
            {
                return Err(Error::Invalid);
            }
            return Ok(());
        }
        if *recipe == ProcessRecipe::PatchVerifyV1 {
            if executable.is_some()
                || shell_command.is_some()
                || verify.is_some()
                || git_ops.is_some()
                || service_inspect.is_some()
                || (cwd != "." && !crate::filesystem::valid_directory_path(cwd))
                || !(100..=TOOL_PROCESS_MAX_RUNTIME_MS).contains(&runtime)
                || !(1..=EXECUTABLE_OUTPUT_BYTES).contains(&output)
                || !patch_verify.as_ref().is_some_and(PatchVerifySpec::valid)
            {
                return Err(Error::Invalid);
            }
            return Ok(());
        }
        if *recipe == ProcessRecipe::ServiceInspectV1 {
            if executable.is_some()
                || shell_command.is_some()
                || verify.is_some()
                || git_ops.is_some()
                || patch_verify.is_some()
                || cwd != "."
                || !(100..=TOOL_PROCESS_MAX_RUNTIME_MS).contains(&runtime)
                || !(1..=EXECUTABLE_OUTPUT_BYTES).contains(&output)
                || !service_inspect.as_ref().is_some_and(ServiceInspectSpec::valid)
            {
                return Err(Error::Invalid);
            }
            return Ok(());
        }
        if executable.is_some()
            || shell_command.is_some()
            || verify.is_some()
            || git_ops.is_some()
            || patch_verify.is_some()
            || service_inspect.is_some()
            || (cwd != "." && !crate::filesystem::valid_directory_path(cwd))
            || !(100..=8000).contains(&runtime)
            || !(1..=32768).contains(&output)
            || (self.manifest_check() && output < MANIFEST_REPORT_BYTES as u32)
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
pub(crate) struct PreparedProcess {
    pub(crate) request: ProcessRequest,
    root_path: PathBuf,
    root: Workspace,
    pub(crate) cwd: Workspace,
}
#[cfg(target_os = "linux")]
impl PreparedProcess {
    pub(crate) fn new(root: &Path, request: ProcessRequest) -> Result<Self> {
        request.validate()?;
        if !root.is_absolute() || root.to_str().is_none() || root.canonicalize()? != root {
            return Err(Error::Invalid);
        }
        let pinned = Workspace::open(root)?;
        let cwd = Workspace::from_pinned_fd(pinned.open_directory(request.parameters().0)?.into())?;
        Ok(Self {
            request,
            root_path: root.into(),
            root: pinned,
            cwd,
        })
    }
    pub(crate) fn revalidate(&self) -> Result<()> {
        if self.root_path.canonicalize()? != self.root_path {
            return Err(Error::Conflict);
        }
        let root = Workspace::open(&self.root_path)?;
        let cwd = Workspace::from_pinned_fd(root.open_directory(self.request.parameters().0)?.into())?;
        for (old, new) in [(&self.root, &root), (&self.cwd, &cwd)] {
            if old.lease_identity()? != new.lease_identity()? || old.lease_mount_id()? != new.lease_mount_id()? {
                return Err(Error::Conflict);
            }
        }
        Ok(())
    }
    fn approval(
        &self,
        profile: Uuid,
        job: JobIdentity,
        executable: &crate::process::process_worker::ExecutableIdentity,
    ) -> Result<Approval> {
        if profile.is_nil()
            || job.id.is_nil()
            || job.project_id.is_nil()
            || job.workspace_id.is_nil()
            || job.actor_id == 0
            || job.actor_id > i64::MAX as u64
        {
            return Err(Error::Invalid);
        }
        let body = serde_json::json!({"contract":"roxi-local-process-v1","profile":profile,
            "job":job.id,"project":job.project_id,"workspace":job.workspace_id,"actor":job.actor_id,
            "root":self.root_path,"root_identity":self.root.lease_identity()?,"root_mount":self.root.lease_mount_id()?,
            "cwd_identity":self.cwd.lease_identity()?,"cwd_mount":self.cwd.lease_mount_id()?,
            "operation":self.request,"executable":executable});
        let digest = hex::encode(ring::digest::digest(
            &ring::digest::SHA256,
            &serde_json::to_vec(&body).map_err(|_| Error::Invalid)?,
        ));
        Ok(Approval { body, digest })
    }
}
#[derive(Debug, Serialize)]
pub struct Approval {
    pub body: serde_json::Value,
    pub digest: String,
}

#[cfg(target_os = "linux")]
pub struct LocalProcessOwner {
    store: Arc<Store>,
    backend: Arc<NativeProcessBackend>,
    slot: Arc<tokio::sync::Semaphore>,
}
#[cfg(target_os = "linux")]
impl LocalProcessOwner {
    pub fn new(store: Store, binary: &Path) -> Result<Self> {
        Ok(Self::with_backend(
            Arc::new(store),
            Arc::new(NativeProcessBackend::new(binary)?),
        ))
    }

    pub(crate) fn with_backend(store: Arc<Store>, backend: Arc<NativeProcessBackend>) -> Self {
        Self {
            store,
            backend,
            slot: Arc::new(tokio::sync::Semaphore::new(1)),
        }
    }
    pub async fn execute(
        &self,
        profile: Uuid,
        job: JobIdentity,
        root: &Path,
        request: ProcessRequest,
        control: Arc<ProcessControl>,
        approve: impl FnOnce(&Approval) -> Result<()>,
    ) -> Result<Receipt> {
        self.execute_inner(profile, job, root, request, control, approve, |_| Ok(()))
            .await
    }

    pub(crate) async fn execute_inner(
        &self,
        profile: Uuid,
        job: JobIdentity,
        root: &Path,
        request: ProcessRequest,
        control: Arc<ProcessControl>,
        approve: impl FnOnce(&Approval) -> Result<()>,
        ready: impl FnOnce(&crate::process::read_worker::Evidence) -> Result<()> + Send + 'static,
    ) -> Result<Receipt> {
        let slot = self.slot.clone().try_acquire_owned().map_err(|_| Error::Capacity)?;
        self.store.load(profile)?;
        let prepared = PreparedProcess::new(root, request)?;
        let executable = self.backend.identity()?;
        let approval = prepared.approval(profile, job, &executable)?;
        approve(&approval)?;
        prepared.revalidate()?;
        let journal = Journal::open_process(&self.store.profile_dir(profile), profile).await?;
        journal.recover_after_process_restart().await?;
        journal.accept_new(job, &approval.digest).await?;
        journal.mark_running(job).await?;
        let store = self.store.clone();
        let backend = self.backend.clone();
        let runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let outcome = backend.run(prepared, &store, &executable, &control, ready);
            runtime.block_on(async {
                let receipt = match outcome {
                    Ok(r) => r,
                    Err(_) => {
                        let _ = journal.mark_unknown(job).await;
                        return Err(Error::ProcessOutcomeUnknown);
                    }
                };
                if journal.complete(job, &receipt).await.is_err() {
                    let _ = journal.mark_unknown(job).await;
                    return Err(Error::ProcessOutcomeUnknown);
                }
                Ok(receipt)
            })
        })
        .await
        .map_err(|_| Error::ProcessOutcomeUnknown)?
    }
    pub async fn receipt(&self, profile: Uuid, job: JobIdentity) -> Result<Option<Receipt>> {
        let _slot = self.slot.clone().try_acquire_owned().map_err(|_| Error::Capacity)?;
        self.store.load(profile)?;
        let journal = Journal::open_process(&self.store.profile_dir(profile), profile).await?;
        journal.recover_after_process_restart().await?;
        journal.receipt(job).await
    }
    pub async fn unknown(&self, profile: Uuid) -> Result<Vec<JobIdentity>> {
        let _slot = self.slot.clone().try_acquire_owned().map_err(|_| Error::Capacity)?;
        self.store.load(profile)?;
        let journal = Journal::open_process(&self.store.profile_dir(profile), profile).await?;
        journal.recover_after_process_restart().await?;
        journal.unknown_jobs().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contract_rejects_unreviewed_fields_and_invalid_budgets() {
        let body = serde_json::json!({"kind":"start_process","recipe":"workspace_probe_v1","cwd":".","runtime_ms":100,"output_limit_bytes":1});
        let r: ProcessRequest = serde_json::from_value(body.clone()).unwrap();
        r.validate().unwrap();
        for (key, value) in [
            ("cwd", serde_json::json!("../x")),
            ("cwd", serde_json::json!("/tmp")),
            ("runtime_ms", serde_json::json!(8001)),
            ("output_limit_bytes", serde_json::json!(0)),
        ] {
            let mut b = body.clone();
            b[key] = value;
            assert!(serde_json::from_value::<ProcessRequest>(b).unwrap().validate().is_err());
        }
        for key in ["command", "argv", "env", "pid", "stdin"] {
            let mut b = body.clone();
            b[key] = serde_json::json!("unsupported");
            assert!(serde_json::from_value::<ProcessRequest>(b).is_err());
        }
        let mut b = body;
        b["recipe"] = serde_json::json!("unknown");
        assert!(serde_json::from_value::<ProcessRequest>(b).is_err());
    }
}

/// Dedicated wire offer; a read offer cannot be decoded into this type.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedOffer {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Uuid,
    pub workspace_id: Uuid,
    pub binding_id: Uuid,
    pub device_id: Uuid,
    pub actor_id: u64,
    pub requested_root: String,
    pub operation_digest: String,
    pub operation: ProcessRequest,
    pub state: String,
    pub dispatch_id: Option<Uuid>,
}
fn digest(bytes: &[u8]) -> String {
    hex::encode(ring::digest::digest(&ring::digest::SHA256, bytes))
}
impl ManagedOffer {
    pub fn validate(&self, binding: &crate::profiles::ServerBinding) -> Result<()> {
        if [
            self.id,
            self.organization_id,
            self.project_id,
            self.workspace_id,
            self.binding_id,
            self.device_id,
        ]
        .iter()
        .any(Uuid::is_nil)
            || self.device_id != binding.device_id
            || self.actor_id == 0
            || self.actor_id > i64::MAX as u64
            || self.requested_root.len() > 4096
            || !Path::new(&self.requested_root).is_absolute()
            || self.requested_root.chars().any(char::is_control)
        {
            return Err(Error::Authentication);
        }
        self.operation.validate()?;
        let body = serde_json::to_vec(&self.operation).map_err(|_| Error::Invalid)?;
        if body.len() > 65536 || digest(&body) != self.operation_digest {
            return Err(Error::Authentication);
        }
        Ok(())
    }
    pub fn proof_message(&self) -> String {
        format!(
            "roxi-process-intent-v1\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
            self.id,
            self.organization_id,
            self.project_id,
            self.workspace_id,
            self.binding_id,
            self.device_id,
            self.actor_id,
            self.operation_digest,
            digest(self.requested_root.as_bytes())
        )
    }
    pub fn identity(&self) -> JobIdentity {
        JobIdentity {
            id: self.id,
            project_id: self.project_id,
            workspace_id: self.workspace_id,
            actor_id: self.actor_id,
        }
    }
    pub(crate) fn lease_digest(&self, dispatch: Uuid) -> String {
        digest(format!("roxi-managed-process-v1\n{}\n{dispatch}", self.proof_message()).as_bytes())
    }
}

#[cfg(target_os = "linux")]
impl LocalProcessOwner {
    pub fn store(&self) -> &Store {
        &self.store
    }

    pub(crate) fn preview_managed(
        &self,
        session: &crate::connections::managed_process::ManagedProcessSession,
        offer: &ManagedOffer,
        root: &Path,
    ) -> Result<Approval> {
        self.prepare_managed(session, offer, root)
            .map(|(_, _, approval)| approval)
    }

    fn prepare_managed(
        &self,
        session: &crate::connections::managed_process::ManagedProcessSession,
        offer: &ManagedOffer,
        root: &Path,
    ) -> Result<(
        PreparedProcess,
        crate::process::process_worker::ExecutableIdentity,
        Approval,
    )> {
        let profile = session.profile();
        let binding = self.store.binding(profile)?.ok_or(Error::Authentication)?;
        offer.validate(&binding)?;
        if self.store.enabled(profile)?
            || offer.organization_id != session.principal().organization_id
            || offer.state != "pending_approval"
            || offer.dispatch_id.is_some()
            || root.to_str() != Some(offer.requested_root.as_str())
        {
            return Err(Error::Authentication);
        }
        let job = offer.identity();
        let prepared = PreparedProcess::new(root, offer.operation.clone())?;
        if prepared.request.executable().is_some() {
            let private = self.store.root().canonicalize()?;
            if private.starts_with(root) || root.starts_with(&private) {
                return Err(Error::Authentication);
            }
        }
        let executable = self.backend.identity()?;
        let mut approval = prepared.approval(profile, job, &executable)?;
        approval.body["contract"] = "roxi-managed-process-v1".into();
        approval.body["organization"] = offer.organization_id.to_string().into();
        approval.body["binding"] = offer.binding_id.to_string().into();
        approval.body["device"] = offer.device_id.to_string().into();
        approval.body["operation_digest"] = offer.operation_digest.clone().into();
        approval.digest = digest(&serde_json::to_vec(&approval.body).map_err(|_| Error::Invalid)?);
        Ok((prepared, executable, approval))
    }

    /// Explicit local approval of an authenticated remote request. The
    /// backend never takes a caller-selected command or executable.
    pub async fn execute_managed(
        &self,
        mut session: crate::connections::managed_process::ManagedProcessSession,
        offer: ManagedOffer,
        root: &Path,
        control: Arc<ProcessControl>,
        approve: impl FnOnce(&Approval) -> Result<()>,
    ) -> Result<Receipt> {
        use crate::journal::TerminalState;
        use crate::process::process_worker::terminal;
        let slot = self.slot.clone().try_acquire_owned().map_err(|_| Error::Capacity)?;
        let profile = session.profile();
        let job = offer.identity();
        let (prepared, executable, approval) = self.prepare_managed(&session, &offer, root)?;
        approve(&approval)?;
        prepared.revalidate()?;
        if self.backend.identity()? != executable {
            return Err(Error::Isolation);
        }
        let sandbox = if let Some(spec) = prepared.request.executable() {
            Some(crate::process::ManagedSandbox::prepare(
                &prepared.root_path,
                &prepared.root,
                spec,
                (prepared.request.parameters().1 / 1000) as u64,
            )?)
        } else {
            None
        };
        let journal = Arc::new(Journal::open_process(&self.store.profile_dir(profile), profile).await?);
        journal.recover_after_process_restart().await?;
        crate::process::recover_managed_sandboxes(&journal).await?;
        if !journal.audit(job).await?.is_empty() {
            return Err(Error::Conflict);
        }
        let (lease, _) = session.claim(&self.store, &offer).await?;
        let dispatch = lease.dispatch_id;
        let proof = offer.lease_digest(dispatch);
        if journal.accept_new(job, &proof).await.is_err() || journal.mark_running(job).await.is_err() {
            let _ = journal.mark_unknown(job).await;
            let _ = session.unknown(job.id, dispatch).await;
            return Err(Error::ProcessOutcomeUnknown);
        }
        match session.check(job.id, dispatch).await {
            Ok(true) => {}
            Ok(false) => control.cancel(),
            Err(_) => {
                journal.mark_unknown(job).await?;
                let _ = session.unknown(job.id, dispatch).await;
                return Err(Error::ProcessOutcomeUnknown);
            }
        }
        let output = offer.operation.parameters().2;
        if let Some(sandbox) = sandbox {
            return tokio::spawn(async move {
                let _slot = slot;
                executable::execute(sandbox, session, journal, job, dispatch, proof, output, control).await
            })
            .await
            .map_err(|_| Error::ProcessOutcomeUnknown)?;
        }
        let interactive = offer.operation.holds_for_interaction();
        let dual = offer.operation.durable_output();
        let manifest = offer.operation.manifest_check();
        let chunk_size = if manifest { MANIFEST_RECORD_BYTES } else { 16 };
        let store = self.store.clone();
        let backend = self.backend.clone();
        let panic_fence = backend.clone();
        let runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let mut attempted = false;
            let mut confirmed = false;
            let mut session = Some(session);
            let mut publisher = None;
            // Legacy recipes have at most two frames. The dual recipe
            // uses a capacity-one wakeup, not an in-memory output queue.
            let (send, mut receive) = tokio::sync::mpsc::channel::<(bool, u32, String)>(if dual { 1 } else { 2 });
            let spool = journal.clone();
            let spool_proof = proof.clone();
            let outcome = backend.run_streaming(
                prepared,
                &store,
                &executable,
                &control,
                |_| {
                    attempted = true;
                    runtime.block_on(session.as_mut().ok_or(Error::Conflict)?.authorize(job.id, dispatch))?;
                    confirmed = true;
                    let mut connected = session.take().ok_or(Error::Conflict)?;
                    let interaction_control = control.clone();
                    publisher = Some(runtime.spawn(async move {
                        use crate::connections::managed_process::ControlRequest;
                        if dual {
                            let mut cursors = [0usize; 2];
                            let mut tick = tokio::time::interval_at(
                                tokio::time::Instant::now() + std::time::Duration::from_millis(250),
                                std::time::Duration::from_millis(250),
                            );
                            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                            loop {
                                tokio::select! {
                                    biased;
                                    item=receive.recv()=>{if item.is_none(){break;}},
                                    _=tick.tick(),if manifest=>{
                                        match connected.poll_control(job.id,dispatch).await{
                                            Ok(ControlRequest::Current)=>continue,
                                            Ok(ControlRequest::Stop)=>{interaction_control.cancel();continue;},
                                            _=>{interaction_control.cancel();break;},
                                        }
                                    }
                                }
                                let result = async {
                                    if let Some((stdout, stderr)) = spool.process_spool(job, &spool_proof).await? {
                                        for (index, data) in [stdout, stderr].into_iter().enumerate() {
                                            if cursors[index] > data.len() {
                                                return Err(Error::Conflict);
                                            }
                                            for chunk in data.as_bytes()[cursors[index]..].chunks(chunk_size) {
                                                let data = std::str::from_utf8(chunk).map_err(|_| Error::Invalid)?;
                                                connected
                                                    .append_stream(
                                                        job.id,
                                                        dispatch,
                                                        index == 1,
                                                        cursors[index] as u32,
                                                        data,
                                                    )
                                                    .await?;
                                                cursors[index] += data.len();
                                            }
                                        }
                                    }
                                    Ok::<(), Error>(())
                                }
                                .await;
                                if result.is_err() {
                                    break;
                                }
                            }
                            return connected;
                        }

                        let mut tick = tokio::time::interval(std::time::Duration::from_millis(250));
                        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
                        loop {
                            tokio::select! {
                                biased;
                                item=receive.recv()=>{
                                    let Some((stderr,cursor,data))=item else{break;};
                                    if connected.append_stream(job.id,dispatch,stderr,cursor,&data).await.is_err(){
                                        if interactive{interaction_control.cancel();}
                                        break;
                                    }
                                },
                                _=tick.tick(),if interactive=>{
                                    match connected.poll_control(job.id,dispatch).await {
                                        Ok(ControlRequest::Current)=>{},
                                        Ok(ControlRequest::Continue)=>interaction_control.resume(),
                                        Ok(ControlRequest::Stop)=>interaction_control.cancel(),
                                        Err(_)=>{interaction_control.cancel();break;}
                                    }
                                }
                            }
                        }
                        connected
                    }));
                    Ok(())
                },
                |stderr, cursor, data| {
                    // If the connection was lost, capture still proceeds to a
                    // verified terminal receipt. Never retry execution for output.
                    if dual {
                        runtime.block_on(journal.append_process_output(job, &proof, stderr, cursor, data, output))?;
                    }
                    // Coalesce wakeups when the publisher is slow. A full
                    // queue cannot discard durable output; the next wakeup
                    // reads both stored prefixes. Network failure preserves
                    // the spool for explicit reconciliation.
                    let _ = send.try_send(if dual {
                        (false, 0, String::new())
                    } else {
                        (stderr, cursor, data.to_owned())
                    });
                    Ok(())
                },
            );
            drop(send);
            runtime.block_on(async {
                // Capture and cleanup are complete. Persist the verified
                // result before joining a potentially stalled publisher.
                let saved = if confirmed {
                    match &outcome {
                        Ok(receipt) => journal.complete(job, receipt).await,
                        Err(_) => journal.mark_unknown(job).await,
                    }
                } else {
                    Ok(())
                };
                let mut session = match publisher {
                    Some(task) => match task.await {
                        Ok(s) => s,
                        Err(_) => {
                            journal.mark_unknown(job).await?;
                            return Err(Error::ProcessOutcomeUnknown);
                        }
                    },
                    None => session.ok_or(Error::Conflict)?,
                };
                if saved.is_err() {
                    let _ = journal.mark_unknown(job).await;
                    let _ = session.unknown(job.id, dispatch).await;
                    return Err(Error::ProcessOutcomeUnknown);
                }
                let mut receipt = match outcome {
                    Ok(r) => r,
                    Err(_) => {
                        journal.mark_unknown(job).await?;
                        let _ = session.unknown(job.id, dispatch).await;
                        return Err(Error::ProcessOutcomeUnknown);
                    }
                };
                if attempted && !confirmed {
                    // A missing GO authorization reply is not proof of denial.
                    match session.check(job.id, dispatch).await {
                        Ok(false) => receipt = terminal(TerminalState::Cancelled, "Cancelled", output),
                        Ok(true) => receipt = terminal(TerminalState::Failed, "Probe refused", output),
                        Err(_) => {
                            journal.mark_unknown(job).await?;
                            let _ = session.unknown(job.id, dispatch).await;
                            return Err(Error::ProcessOutcomeUnknown);
                        }
                    }
                }
                if !confirmed && journal.complete(job, &receipt).await.is_err() {
                    let _ = journal.mark_unknown(job).await;
                    let _ = session.unknown(job.id, dispatch).await;
                    return Err(Error::ProcessOutcomeUnknown);
                }
                let state = deliver_process(&mut session, job.id, dispatch, &receipt, false)
                    .await
                    .map_err(|_| Error::ProcessOutcomeUnknown)?;
                journal.mark_reconciled(job.id).await?;
                Ok(if state == TerminalState::Cancelled {
                    terminal(TerminalState::Cancelled, "Cancelled", output)
                } else {
                    receipt
                })
            })
        })
        .await
        .map_err(|_| {
            panic_fence.fence();
            Error::ProcessOutcomeUnknown
        })?
    }

    /// Reconcile only an already durable matching result or unknown marker.
    /// No approval, new claim, or subprocess launch occurs here.
    pub async fn reconcile_managed(
        &self,
        mut session: crate::connections::managed_process::ManagedProcessSession,
        job: Uuid,
    ) -> Result<()> {
        let _slot = self.slot.clone().try_acquire_owned().map_err(|_| Error::Capacity)?;
        let profile = session.profile();
        let journal = Journal::open_process(&self.store.profile_dir(profile), profile).await?;
        journal.recover_after_process_restart().await?;
        crate::process::recover_managed_sandboxes(&journal).await?;
        let offer = session.offer(job).await?;
        let dispatch = offer.dispatch_id.ok_or(Error::Conflict)?;
        let identity = offer.identity();
        let proof = offer.lease_digest(dispatch);
        let receipt = journal.receipt_bound(identity, &proof).await?;
        let unknown = journal.unknown_bound(identity, &proof).await?;
        if offer.operation.durable_output() && offer.state == "claimed" && (receipt.is_some() || unknown) {
            if let Some((stdout, stderr)) = journal.process_spool(identity, &proof).await? {
                let chunk_size = if offer.operation.manifest_check() {
                    MANIFEST_RECORD_BYTES
                } else {
                    16
                };
                'replay: for (err, data) in [(false, stdout), (true, stderr)] {
                    if offer.operation.executable().is_some() {
                        let mut cursor = 0;
                        while cursor < data.len() {
                            let end = data.floor_char_boundary((cursor + EXECUTABLE_CHUNK_BYTES).min(data.len()));
                            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
                            if !session
                                .recover_stream(job, dispatch, err, cursor as u32, &data[cursor..end])
                                .await?
                            {
                                break 'replay;
                            }
                            cursor = end;
                        }
                        continue;
                    }
                    for (i, chunk) in data.as_bytes().chunks(chunk_size).enumerate() {
                        if !session
                            .recover_stream(
                                job,
                                dispatch,
                                err,
                                (i * chunk_size) as u32,
                                std::str::from_utf8(chunk).map_err(|_| Error::Invalid)?,
                            )
                            .await?
                        {
                            // Current origin may be revoked; never publish further
                            // observed output, but settlement is still independently
                            // authorized by the existing completion/unknown gate.
                            break 'replay;
                        }
                    }
                }
            }
        }
        if let Some(receipt) = receipt {
            deliver_process(
                &mut session,
                job,
                dispatch,
                &receipt,
                offer.operation.executable().is_some(),
            )
            .await?;
            journal.mark_reconciled(job).await?;
        } else if unknown && matches!(offer.state.as_str(), "claimed" | "unknown") {
            session.unknown(job, dispatch).await?;
        } else {
            return Err(Error::Conflict);
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
async fn deliver_process(
    session: &mut crate::connections::managed_process::ManagedProcessSession,
    job: Uuid,
    dispatch: Uuid,
    receipt: &Receipt,
    real_exit: bool,
) -> Result<crate::journal::TerminalState> {
    use crate::journal::TerminalState;
    if receipt.state == TerminalState::Cancelled {
        session.cancel_ack(job, dispatch).await?;
        return Ok(TerminalState::Cancelled);
    }
    receipt.validate()?;
    // The existing Hub receipt wire uses 1 for a refused/failed operation;
    // a locally stopped worker has no successful child exit code.
    let wire = crate::jobs::read::WireReceipt {
        state: if receipt.state == TerminalState::Succeeded {
            "succeeded"
        } else {
            "failed"
        }
        .into(),
        exit_code: if real_exit {
            receipt.exit_code.unwrap_or(-1)
        } else if receipt.state == TerminalState::Succeeded {
            0
        } else {
            1
        },
        stdout: receipt.stdout.clone(),
        stderr: receipt.stderr.clone(),
        truncated: receipt.truncated,
    };
    let ack = session.complete(job, dispatch, &wire).await?;
    Ok(if ack.state == "cancelled" {
        TerminalState::Cancelled
    } else {
        receipt.state
    })
}
