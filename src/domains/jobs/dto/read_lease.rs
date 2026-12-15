use crate::domains::{devices::services::enrollment_crypto as crypto, jobs::dto::intent::Operation};
use laravel::db;
use serde::{Deserialize, Serialize};
#[derive(db::FromRow)]
pub struct OfferRow {
    pub id: String,
    pub organization_id: String,
    pub project_id: String,
    pub workspace_id: String,
    pub binding_id: String,
    pub device_id: String,
    pub actor_id: i64,
    pub requested_root: String,
    pub operation_digest: String,
    pub operation_json: String,
    pub public_key: String,
    pub state: String,
    pub dispatch_id: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadOffer {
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
impl OfferRow {
    pub fn offer(&self) -> laravel::Result<ReadOffer> {
        let operation: Operation = serde_json::from_str(&self.operation_json).map_err(|_| laravel::abort(500))?;
        operation.validate()?;
        laravel::abort_unless(operation.is_read(), 404)?;
        let body = serde_json::to_string(&operation).map_err(|_| laravel::abort(500))?;
        laravel::abort_unless(crypto::digest_hex(&body) == self.operation_digest, 409)?;
        Ok(ReadOffer {
            id: self.id.clone(),
            organization_id: self.organization_id.clone(),
            project_id: self.project_id.clone(),
            workspace_id: self.workspace_id.clone(),
            binding_id: self.binding_id.clone(),
            device_id: self.device_id.clone(),
            actor_id: self.actor_id,
            requested_root: self.requested_root.clone(),
            operation_digest: self.operation_digest.clone(),
            operation,
            state: self.state.clone(),
            dispatch_id: self.dispatch_id.clone(),
        })
    }
}
impl ReadOffer {
    pub fn validate_directory_receipt(&self, receipt: &ReadReceipt) -> laravel::Result<()> {
        if let Operation::ListDirectory { path, depth } = &self.operation {
            if receipt.state == "succeeded" {
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Entry {
                    name: String,
                    kind: String,
                }
                #[derive(Deserialize)]
                #[serde(deny_unknown_fields)]
                struct Listing {
                    path: String,
                    entries: Vec<Entry>,
                    truncated: bool,
                }
                let listing: Listing = serde_json::from_str(&receipt.stdout).map_err(|_| laravel::abort(422))?;
                let recursive = depth.unwrap_or(1) > 1;
                let max_entries = if recursive { 256 } else { 96 };
                laravel::abort_unless(
                    listing.path == *path && listing.entries.len() <= max_entries && !receipt.truncated,
                    422,
                )?;
                // Truncation belongs to the structured result, not a cut-off JSON receipt.
                let _ = listing.truncated;
                let mut last: Option<&str> = None;
                for e in &listing.entries {
                    let valid_name = if recursive {
                        !e.name.is_empty()
                            && e.name.len() <= 4096
                            && !e.name.chars().any(char::is_control)
                            && e.name.split('/').all(|c| {
                                !c.is_empty()
                                    && c.len() <= 255
                                    && c != "."
                                    && c != ".."
                                    && !c.starts_with(".roxi-edit-")
                            })
                    } else {
                        !e.name.is_empty()
                            && e.name.len() <= 255
                            && e.name != "."
                            && e.name != ".."
                            && !e.name.contains('/')
                            && !e.name.starts_with(".roxi-edit-")
                            && !e.name.chars().any(char::is_control)
                    };
                    laravel::abort_unless(
                        valid_name
                            && matches!(e.kind.as_str(), "file" | "directory")
                            && last.is_none_or(|n| n < e.name.as_str()),
                        422,
                    )?;
                    last = Some(&e.name);
                }
            }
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
            crypto::digest_hex(&self.requested_root)
        )
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimRead {
    pub signature: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Lease {
    pub dispatch_id: String,
    pub expires_in: u32,
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadReceipt {
    pub state: String,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}
impl ReadReceipt {
    pub fn validate(&self) -> laravel::Result<()> {
        laravel::abort_if(self.stdout.len() + self.stderr.len() > 65536, 422)?;
        laravel::abort_unless(
            (self.state == "succeeded" && self.exit_code == 0 && self.stderr.is_empty())
                || (self.state == "failed" && self.exit_code == 1 && self.stdout.is_empty()),
            422,
        )?;
        Ok(())
    }
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CompleteRead {
    pub dispatch_id: String,
    pub receipt: ReadReceipt,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Completion {
    pub state: String,
    pub duplicate: bool,
}
