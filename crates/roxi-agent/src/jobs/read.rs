//! Single explicitly approved read/search operation; no shell or file mutation.
use crate::{
    Error, Result,
    filesystem::Workspace,
    journal::{JobIdentity, Journal, Receipt, TerminalState, UnreconciledReceipt},
    profiles::ServerBinding,
};
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    ReadFile {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<i64>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        length: Option<u32>,
    },
    ReadMultipleFiles {
        paths: Vec<String>,
    },
    GetFileInfo {
        path: String,
    },
    GetRepoBrief {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_depth: Option<u8>,
    },
    GetCodeOutline {
        path: String,
    },
    ReadSymbol {
        path: String,
        symbol: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        include_doc: Option<bool>,
    },
    ListDirectory {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        depth: Option<u8>,
    },
    SearchFiles {
        paths: Vec<String>,
        query: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        search_type: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ignore_case: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file_pattern: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_results: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        offset: Option<u32>,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Offer {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Uuid,
    pub workspace_id: Uuid,
    pub binding_id: Uuid,
    pub device_id: Uuid,
    pub actor_id: u64,
    pub requested_root: String,
    pub operation_digest: String,
    pub operation: Operation,
    pub state: String,
    pub dispatch_id: Option<Uuid>,
}
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Lease {
    pub dispatch_id: Uuid,
    pub expires_in: u32,
}
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WireReceipt {
    pub state: String,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Completion {
    pub state: String,
    pub duplicate: bool,
}
fn digest(value: &[u8]) -> String {
    hex::encode(ring::digest::digest(&ring::digest::SHA256, value))
}
impl Offer {
    pub fn validate(&self, binding: &ServerBinding) -> Result<()> {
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
        {
            return Err(Error::Authentication);
        }
        if self.requested_root.len() > 4096
            || !Path::new(&self.requested_root).is_absolute()
            || self.requested_root.chars().any(char::is_control)
        {
            return Err(Error::Invalid);
        }
        let valid = |p: &str| {
            !p.is_empty()
                && p.len() <= 4096
                && !p.chars().any(char::is_control)
                && p.split('/').all(|c| !c.is_empty() && c != "." && c != "..")
        };
        match &self.operation {
            Operation::ReadFile { path, offset, length }
                if valid(path)
                    && offset.is_none_or(|v| (-100_000..=1_000_000).contains(&v))
                    && length.is_none_or(|v| (1..=10_000).contains(&v)) => {}
            Operation::ReadMultipleFiles { paths }
                if !paths.is_empty() && paths.len() <= 16 && paths.iter().all(|p| valid(p)) => {}
            Operation::GetFileInfo { path } if path == "." || crate::filesystem::valid_directory_path(path) => {}
            Operation::GetRepoBrief { path, max_depth }
                if (path == "." || crate::filesystem::valid_directory_path(path))
                    && max_depth.is_none_or(|d| (1..=3).contains(&d)) => {}
            Operation::GetCodeOutline { path } if valid(path) => {}
            Operation::ReadSymbol {
                path,
                symbol,
                include_doc: _,
            } if valid(path) && !symbol.is_empty() && symbol.len() <= 160 && !symbol.chars().any(char::is_control) => {}
            Operation::ListDirectory { path, depth }
                if (path == "." || crate::filesystem::valid_directory_path(path))
                    && depth.is_none_or(|d| (1..=crate::filesystem::MAX_LIST_DEPTH).contains(&d)) => {}
            Operation::SearchFiles {
                paths,
                query,
                search_type,
                ignore_case: _,
                file_pattern,
                max_results,
                offset,
            } if !paths.is_empty()
                && paths.len() <= 32
                && paths.iter().all(|p| p == "." || valid(p))
                && !query.is_empty()
                && query.len() <= 256
                && !query.chars().any(char::is_control)
                && search_type.as_deref().is_none_or(|t| matches!(t, "content" | "files"))
                && file_pattern
                    .as_deref()
                    .is_none_or(|pat| !pat.is_empty() && pat.len() <= 256 && !pat.chars().any(char::is_control))
                && max_results.is_none_or(|n| (1..=200).contains(&n))
                && offset.is_none_or(|n| n <= 10_000) => {}
            _ => return Err(Error::Invalid),
        }
        let body = serde_json::to_vec(&self.operation).map_err(|_| Error::Invalid)?;
        if body.len() > 16384 || digest(&body) != self.operation_digest {
            return Err(Error::Authentication);
        }
        Ok(())
    }
    pub fn proof_message(&self) -> String {
        format!(
            "roxi-read-intent-v1\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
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
    pub fn local_digest(&self, dispatch_id: Uuid) -> String {
        digest(format!("{}\n{}", self.operation_digest, dispatch_id).as_bytes())
    }
    /// Full authorization envelope for newly supervised executions. Keep the
    /// legacy digest for receipts created before the supervisor was introduced.
    pub fn supervised_digest(&self, dispatch_id: Uuid) -> String {
        digest(format!("roxi-read-lease-v2\n{}\n{dispatch_id}", self.proof_message()).as_bytes())
    }
    pub fn identity(&self) -> JobIdentity {
        JobIdentity {
            id: self.id,
            project_id: self.project_id,
            workspace_id: self.workspace_id,
            actor_id: self.actor_id,
        }
    }
}
pub struct PreparedRead {
    offer: Offer,
    workspace: Workspace,
    local_profile: Uuid,
}
impl PreparedRead {
    /// The operator independently supplies the local root; a server path is never used directly.
    /// Keep the pinned workspace open from consent through operation.
    pub fn prepare(local_profile: Uuid, binding: &ServerBinding, root: &Path, offer: Offer) -> Result<Self> {
        offer.validate(binding)?;
        if local_profile.is_nil()
            || offer.state != "pending_approval"
            || offer.dispatch_id.is_some()
            || !root.is_absolute()
        {
            return Err(Error::Invalid);
        }
        let canonical = std::fs::canonicalize(root)?;
        if canonical.to_str() != Some(offer.requested_root.as_str()) {
            return Err(Error::Authentication);
        }
        let workspace = Workspace::open(&canonical)?;
        Ok(Self {
            offer,
            workspace,
            local_profile,
        })
    }
    pub fn offer(&self) -> &Offer {
        &self.offer
    }
    /// Only after explicit operator confirmation and a freshly obtained single-use lease.
    /// No automatic retry of any accepted operation.
    pub async fn execute(self, journal: &Journal, lease: &Lease) -> Result<WireReceipt> {
        if journal.profile() != self.local_profile || lease.dispatch_id.is_nil() || lease.expires_in != 120 {
            return Err(Error::Authentication);
        }
        let id = self.offer.identity();
        // Operation digest also binds the one-use lease in the local journal; a new lease cannot
        // silently reuse a previously accepted ID.
        let local_digest = self.offer.local_digest(lease.dispatch_id);
        journal.accept_new(id, &local_digest).await?;
        journal.mark_running(id).await?;
        let receipt = self.run_local();
        journal.complete(id, &receipt).await?;
        wire(&receipt)
    }
    pub(crate) fn from_registered(local_profile: Uuid, offer: Offer, workspace: Workspace) -> Self {
        Self {
            offer,
            workspace,
            local_profile,
        }
    }
    pub(crate) fn into_worker_parts(self) -> (Operation, Workspace) {
        (self.offer.operation, self.workspace)
    }
    pub(crate) fn run_local(self) -> Receipt {
        execute_operation(&self.offer.operation, &self.workspace)
    }
}
pub(crate) fn execute_operation(operation: &Operation, workspace: &Workspace) -> Receipt {
    let result = match operation {
        Operation::ReadFile { path, offset, length } => workspace
            .read_range(path, *offset, *length)
            .and_then(|v| serde_json::to_string(&v).map_err(|_| Error::Invalid)),
        Operation::ReadMultipleFiles { paths } => workspace
            .read_multiple(paths)
            .and_then(|v| serde_json::to_string(&v).map_err(|_| Error::Invalid)),
        Operation::GetFileInfo { path } => workspace
            .file_info(path)
            .and_then(|v| serde_json::to_string(&v).map_err(|_| Error::Invalid)),
        Operation::GetRepoBrief { path, max_depth } => workspace
            .repo_brief(path, max_depth.unwrap_or(2))
            .and_then(|v| serde_json::to_string(&v).map_err(|_| Error::Invalid)),
        Operation::GetCodeOutline { path } => workspace
            .code_outline(path)
            .and_then(|v| serde_json::to_string(&v).map_err(|_| Error::Invalid)),
        Operation::ReadSymbol {
            path,
            symbol,
            include_doc,
        } => workspace
            .read_symbol(path, symbol, include_doc.unwrap_or(true))
            .and_then(|v| serde_json::to_string(&v).map_err(|_| Error::Invalid)),
        Operation::ListDirectory { path, depth } => workspace
            .list_directory_with_depth(path, depth.unwrap_or(1))
            .and_then(|v| serde_json::to_string(&v).map_err(|_| Error::Invalid)),
        Operation::SearchFiles {
            paths,
            query,
            search_type,
            ignore_case,
            file_pattern,
            max_results,
            offset,
        } => workspace
            .search_with_options(
                paths,
                query,
                &crate::filesystem::SearchOptions {
                    search_type: search_type.as_deref(),
                    ignore_case: ignore_case.unwrap_or(false),
                    file_pattern: file_pattern.as_deref(),
                    max_results: *max_results,
                    offset: *offset,
                },
            )
            .and_then(|v| serde_json::to_string(&v).map_err(|_| Error::Invalid)),
    };
    match result {
        Ok(stdout) if stdout.len() <= 65536 => Receipt {
            state: TerminalState::Succeeded,
            exit_code: Some(0),
            stdout,
            stderr: String::new(),
            truncated: false,
        },
        _ => Receipt {
            state: TerminalState::Failed,
            exit_code: Some(1),
            stdout: String::new(),
            stderr: "Read failed or result exceeded the bounded receipt limit".into(),
            truncated: false,
        },
    }
}
pub fn wire(r: &Receipt) -> Result<WireReceipt> {
    let (state, code) = match r.state {
        TerminalState::Succeeded => ("succeeded", 0),
        TerminalState::Failed => ("failed", 1),
        _ => return Err(Error::Invalid),
    };
    if r.exit_code != Some(code) {
        return Err(Error::Invalid);
    }
    Ok(WireReceipt {
        state: state.into(),
        exit_code: code,
        stdout: r.stdout.clone(),
        stderr: r.stderr.clone(),
        truncated: r.truncated,
    })
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReconciliationReport {
    pub reconciled: usize,
    pub permanently_rejected: usize,
    pub deferred: usize,
    pub unknown_jobs: Vec<JobIdentity>,
}
/// Submits durable terminal receipts after reconnect without ever re-executing an operation.
pub async fn reconcile_journal<F, Fut>(journal: &Journal, mut submit: F) -> Result<ReconciliationReport>
where
    F: FnMut(UnreconciledReceipt) -> Fut,
    Fut: std::future::Future<Output = Result<()>>,
{
    let pending = journal.unreconciled_receipts().await?;
    let mut reconciled = 0usize;
    let mut permanently_rejected = 0usize;
    let mut deferred = 0usize;
    for item in pending {
        let id = item.identity.id;
        match submit(item).await {
            Ok(()) => {
                journal.mark_reconciled(id).await?;
                reconciled += 1;
            }
            Err(Error::Authentication | Error::Conflict | Error::Invalid) => {
                journal.mark_reconciled(id).await?;
                permanently_rejected += 1;
            }
            Err(_) => {
                deferred += 1;
            }
        }
    }
    let unknown_jobs = journal.unknown_jobs().await?;
    Ok(ReconciliationReport {
        reconciled,
        permanently_rejected,
        deferred,
        unknown_jobs,
    })
}
