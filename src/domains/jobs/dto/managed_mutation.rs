//! Separate wire types and consent signature domain for the write pilot.
use super::{
    intent::Operation,
    read_lease::{Completion, Lease, OfferRow, ReadReceipt},
};
use crate::domains::devices::services::enrollment_crypto as crypto;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MutationOffer {
    pub id: String,
    pub organization_id: String,
    pub project_id: String,
    pub workspace_id: String,
    pub binding_id: String,
    pub device_id: String,
    pub actor_id: i64,
    pub requested_root: String,
    pub operation_digest: String,
    pub operation: Operation,
    pub state: String,
    pub dispatch_id: Option<String>,
}
impl MutationOffer {
    pub fn from_row(row: OfferRow) -> laravel::Result<Self> {
        let operation: Operation = serde_json::from_str(&row.operation_json).map_err(|_| laravel::abort(500))?;
        operation.validate()?;
        laravel::abort_unless(operation.is_mutation(), 404)?;
        let body = serde_json::to_string(&operation).map_err(|_| laravel::abort(500))?;
        laravel::abort_unless(
            body.len() <= 65536 && crypto::digest_hex(&body) == row.operation_digest,
            409,
        )?;
        Ok(Self {
            id: row.id,
            organization_id: row.organization_id,
            project_id: row.project_id,
            workspace_id: row.workspace_id,
            binding_id: row.binding_id,
            device_id: row.device_id,
            actor_id: row.actor_id,
            requested_root: row.requested_root,
            operation_digest: row.operation_digest,
            operation,
            state: row.state,
            dispatch_id: row.dispatch_id,
        })
    }
    pub fn proof_message(&self) -> String {
        format!(
            "roxi-mutation-intent-v1\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
            self.id,
            self.organization_id,
            self.project_id,
            self.workspace_id,
            self.binding_id,
            self.device_id,
            self.actor_id,
            self.operation_digest,
            crypto::digest_hex(&self.requested_root)
        )
    }
    pub fn validate_receipt(&self, receipt: &ReadReceipt) -> laravel::Result<()> {
        receipt.validate()?;
        laravel::abort_unless(!receipt.truncated, 422)?;
        if receipt.state == "failed" {
            let valid_stderr = receipt.stderr == "Mutation failed"
                || (receipt.stderr.starts_with("Mutation failed: ") && receipt.stderr.len() <= 4096);
            laravel::abort_unless(valid_stderr, 422)?;
            return Ok(());
        }
        if matches!(
            &self.operation,
            Operation::CreateDirectory { .. } | Operation::Move { .. }
        ) {
            #[derive(Deserialize)]
            #[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
            enum DirectoryMetadata {
                Created {
                    path: String,
                },
                Moved {
                    path: String,
                    destination: String,
                    entry_kind: String,
                },
            }
            let meta: DirectoryMetadata = serde_json::from_str(&receipt.stdout).map_err(|_| laravel::abort(422))?;
            return laravel::abort_unless(
                match (&self.operation, meta) {
                    (Operation::CreateDirectory { path, .. }, DirectoryMetadata::Created { path: actual }) => {
                        *path == actual
                    }
                    (
                        Operation::Move { path, destination },
                        DirectoryMetadata::Moved {
                            path: actual,
                            destination: dest,
                            entry_kind,
                        },
                    ) => *path == actual && *destination == dest && matches!(entry_kind.as_str(), "file" | "directory"),
                    _ => false,
                },
                422,
            );
        }
        if let Operation::ApplyBatchEdits { edits } = &self.operation {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct Entry {
                path: String,
                bytes: usize,
                revision: String,
                #[serde(default)]
                snippet: Option<String>,
            }
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct BatchReceipt {
                edits: Vec<Entry>,
                count: usize,
            }
            let meta: BatchReceipt = serde_json::from_str(&receipt.stdout).map_err(|_| laravel::abort(422))?;
            let expected_paths: std::collections::HashSet<&str> = edits.iter().map(|e| e.path.as_str()).collect();
            return laravel::abort_unless(
                meta.count == edits.len()
                    && !meta.edits.is_empty()
                    && meta.edits.len() <= expected_paths.len()
                    && meta.edits.iter().all(|e| {
                        expected_paths.contains(e.path.as_str())
                            && e.bytes <= 1048576
                            && e.snippet.as_deref().is_none_or(|s| s.len() <= 4096)
                            && e.revision.len() == 64
                            && e.revision
                                .bytes()
                                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
                    }),
                422,
            );
        }
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Metadata {
            path: String,
            bytes: usize,
            revision: String,
            #[serde(default)]
            snippet: Option<String>,
        }
        let meta: Metadata = serde_json::from_str(&receipt.stdout).map_err(|_| laravel::abort(422))?;
        let path = match &self.operation {
            Operation::WriteFile {
                path, content, mode, ..
            } => {
                if mode.as_deref() == Some("append") {
                    laravel::abort_unless(meta.bytes >= content.len(), 422)?;
                } else {
                    laravel::abort_unless(
                        meta.bytes == content.len() && meta.revision == crypto::digest_hex(content),
                        422,
                    )?;
                }
                path
            }
            Operation::EditFile { path, .. } => path,
            _ => return Err(laravel::abort(422)),
        };
        laravel::abort_unless(
            meta.path == *path
                && meta.bytes <= 1048576
                && meta.snippet.as_deref().is_none_or(|s| s.len() <= 4096)
                && meta.revision.len() == 64
                && meta
                    .revision
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')),
            422,
        )
    }
}
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub session_id: Uuid,
    pub generation: u64,
    pub sequence: u64,
    pub request_id: Uuid,
    pub command: Command,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Offer {
        job_id: Uuid,
    },
    Claim {
        job_id: Uuid,
        signature: String,
    },
    Check {
        job_id: Uuid,
        dispatch_id: Uuid,
    },
    Authorize {
        job_id: Uuid,
        dispatch_id: Uuid,
    },
    CancelAck {
        job_id: Uuid,
        dispatch_id: Uuid,
    },
    Unknown {
        job_id: Uuid,
        dispatch_id: Uuid,
    },
    Complete {
        job_id: Uuid,
        dispatch_id: Uuid,
        receipt: ReadReceipt,
    },
}
impl Command {
    pub fn job(&self) -> Uuid {
        match self {
            Self::Offer { job_id }
            | Self::Claim { job_id, .. }
            | Self::Check { job_id, .. }
            | Self::Authorize { job_id, .. }
            | Self::CancelAck { job_id, .. }
            | Self::Unknown { job_id, .. }
            | Self::Complete { job_id, .. } => *job_id,
        }
    }
}
#[derive(Debug, Serialize)]
pub struct Reply {
    pub session_id: Uuid,
    pub generation: u64,
    pub sequence: u64,
    pub request_id: Uuid,
    pub result: Outcome,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "data", rename_all = "snake_case")]
pub enum Outcome {
    Offer(MutationOffer),
    Lease(Lease),
    Authorized,
    Current,
    CancelRequested,
    Completion(Completion),
    Rejected,
}
