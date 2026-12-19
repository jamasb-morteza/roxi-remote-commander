//! Dedicated fixed-recipe process wire contract, not a shell protocol.
use super::{
    intent::Operation,
    read_lease::{Completion, Lease, OfferRow, ReadReceipt},
};
use crate::domains::devices::services::enrollment_crypto as crypto;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProcessOffer {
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
impl ProcessOffer {
    pub fn from_row(row: OfferRow) -> laravel::Result<Self> {
        let operation: Operation = serde_json::from_str(&row.operation_json).map_err(|_| laravel::abort(500))?;
        operation.validate()?;
        laravel::abort_unless(operation.is_process(), 404)?;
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
            "roxi-process-intent-v1\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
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
    pub fn executable(&self) -> bool {
        matches!(
            self.operation,
            Operation::StartProcess {
                recipe: super::process::ProcessRecipe::WorkspaceExecutableV1,
                ..
            }
        )
    }
    pub fn owner_shell(&self) -> bool {
        matches!(
            self.operation,
            Operation::StartProcess {
                recipe: super::process::ProcessRecipe::OwnerShellV1,
                ..
            }
        )
    }
    pub fn verify(&self) -> bool {
        matches!(
            self.operation,
            Operation::StartProcess {
                recipe: super::process::ProcessRecipe::VerifyV1,
                ..
            }
        )
    }
    pub fn git_ops(&self) -> bool {
        matches!(
            self.operation,
            Operation::StartProcess {
                recipe: super::process::ProcessRecipe::GitOpsV1,
                ..
            }
        )
    }
    pub fn patch_verify(&self) -> bool {
        matches!(
            self.operation,
            Operation::StartProcess {
                recipe: super::process::ProcessRecipe::PatchVerifyV1,
                ..
            }
        )
    }
    pub fn service_inspect(&self) -> bool {
        matches!(
            self.operation,
            Operation::StartProcess {
                recipe: super::process::ProcessRecipe::ServiceInspectV1,
                ..
            }
        )
    }
    pub fn streaming_freeform(&self) -> bool {
        self.executable()
            || self.owner_shell()
            || self.verify()
            || self.git_ops()
            || self.patch_verify()
            || self.service_inspect()
    }
    pub fn expected_streams(&self) -> laravel::Result<(&'static str, &'static str, bool)> {
        let Operation::StartProcess {
            recipe,
            output_limit_bytes,
            ..
        } = &self.operation
        else {
            return Err(laravel::abort(422));
        };
        Ok(super::process::expected_streams(*recipe, *output_limit_bytes as usize))
    }
    pub fn validate_output_chunk(&self, stderr: bool, cursor: u32, data: &str) -> laravel::Result<()> {
        if self.streaming_freeform() {
            let Operation::StartProcess { output_limit_bytes, .. } = &self.operation else {
                return Err(laravel::abort(422));
            };
            let max_chunk = if self.owner_shell() {
                super::process::OWNER_SHELL_CHUNK_BYTES
            } else {
                super::process::EXECUTABLE_CHUNK_BYTES
            };
            return laravel::abort_unless(
                !data.is_empty()
                    && !data.contains('\0')
                    && data.len() <= max_chunk
                    && (cursor as usize)
                        .checked_add(data.len())
                        .is_some_and(|end| end <= *output_limit_bytes as usize),
                422,
            );
        }
        if matches!(
            self.operation,
            Operation::StartProcess {
                recipe: super::process::ProcessRecipe::WorkspaceManifestCheckV1,
                ..
            }
        ) {
            return laravel::abort_unless(
                !stderr && super::process::valid_manifest_record(cursor as usize, data),
                422,
            );
        }

        let (out, err, _) = self.expected_streams()?;
        let expected = if stderr { err } else { out };
        let start = cursor as usize;
        let end = start.checked_add(data.len()).ok_or_else(|| laravel::abort(422))?;
        laravel::abort_unless(
            !data.is_empty() && data.len() <= 16 && expected.get(start..end) == Some(data),
            422,
        )
    }
    pub fn validate_receipt(&self, receipt: &ReadReceipt) -> laravel::Result<()> {
        if self.streaming_freeform() {
            let Operation::StartProcess { output_limit_bytes, .. } = &self.operation else {
                return Err(laravel::abort(422));
            };
            return super::process::validate_executable_receipt(receipt, *output_limit_bytes as usize);
        }
        if matches!(
            self.operation,
            Operation::StartProcess {
                recipe: super::process::ProcessRecipe::WorkspaceManifestCheckV1,
                ..
            }
        ) && receipt.state == "succeeded"
        {
            return laravel::abort_unless(
                receipt.exit_code == 0
                    && receipt.stderr.is_empty()
                    && !receipt.truncated
                    && super::process::valid_manifest_report(&receipt.stdout),
                422,
            );
        }
        let (out, err, truncated) = self.expected_streams()?;
        let Operation::StartProcess { output_limit_bytes, .. } = &self.operation else {
            return Err(laravel::abort(422));
        };
        let limit = *output_limit_bytes as usize;
        laravel::abort_unless(
            match receipt.state.as_str() {
                "succeeded" => {
                    receipt.exit_code == 0
                        && receipt.stdout == out
                        && receipt.stderr == err
                        && receipt.truncated == truncated
                }
                "failed" => {
                    receipt.exit_code == 1
                        && receipt.stdout.is_empty()
                        && ["Probe refused", "Deadline exceeded"].iter().any(|reason| {
                            let n = limit.min(reason.len());
                            receipt.stderr == reason[..n] && receipt.truncated == (n < reason.len())
                        })
                }
                _ => false,
            },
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
    PollControl {
        job_id: Uuid,
        dispatch_id: Uuid,
    },
    Output {
        job_id: Uuid,
        dispatch_id: Uuid,
        #[serde(default)]
        stderr: bool,
        cursor: u32,
        data: String,
    },
    RecoverOutput {
        job_id: Uuid,
        dispatch_id: Uuid,
        stderr: bool,
        cursor: u32,
        data: String,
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
            | Self::PollControl { job_id, .. }
            | Self::Output { job_id, .. }
            | Self::RecoverOutput { job_id, .. }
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
    Offer(ProcessOffer),
    Lease(Lease),
    Authorized,
    ContinueRequested,
    StopRequested,
    OutputAccepted { next_cursor: u32 },
    Current,
    CancelRequested,
    Completion(Completion),
    Rejected,
}
