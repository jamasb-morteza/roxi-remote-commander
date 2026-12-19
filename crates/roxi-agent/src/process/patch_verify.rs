//! Combined atomic multi-file patch + structured verification (`patch_verify_v1`).
//! Applies revision-guarded batch edits in one round-trip, immediately runs the
//! cross-platform verifier, and optionally rolls back edited files if verification fails.
use crate::{
    Error, Result,
    filesystem::{BatchEditReceipt, Workspace},
    jobs::process::{EXECUTABLE_CHUNK_BYTES, EXECUTABLE_OUTPUT_BYTES, PatchVerifySpec, TOOL_PROCESS_MAX_RUNTIME_MS},
    journal::TerminalState,
    process::{
        owner_shell::{OwnerShellOutcome, ShellChunk},
        verify::{self, VerifyReport},
    },
};
use serde::Serialize;
use std::{collections::HashMap, path::Path, time::Instant};
use tokio::sync::{mpsc, watch};

#[derive(Debug, Serialize)]
struct PatchVerifyReport {
    ok: bool,
    edits_applied: usize,
    rolled_back: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    patch: Option<BatchEditReceipt>,
    #[serde(skip_serializing_if = "Option::is_none")]
    patch_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    verify: Option<VerifyReport>,
    truncated: bool,
}

fn truncate_utf8_prefix(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

async fn emit_report(
    mut report: PatchVerifyReport,
    exit_code: i32,
    limit: usize,
    chunk_tx: Option<mpsc::Sender<ShellChunk>>,
) -> Result<OwnerShellOutcome> {
    let mut json = serde_json::to_string(&report).map_err(|_| Error::Invalid)?;
    if json.len() > limit {
        if let Some(ref mut v) = report.verify {
            v.tail = None;
            v.truncated = true;
        }
        report.truncated = true;
        json = serde_json::to_string(&report).map_err(|_| Error::Invalid)?;
        while json.len() > limit {
            if let Some(ref mut v) = report.verify {
                if v.errors.pop().is_some() {
                    json = serde_json::to_string(&report).map_err(|_| Error::Invalid)?;
                    continue;
                }
            }
            break;
        }
    }
    let truncated = report.truncated || json.len() > limit;
    let stdout = truncate_utf8_prefix(&json, limit).to_owned();
    if let Some(tx) = &chunk_tx {
        let mut slice = stdout.as_str();
        while !slice.is_empty() {
            let part = truncate_utf8_prefix(slice, EXECUTABLE_CHUNK_BYTES);
            let _ = tx
                .send(ShellChunk {
                    stderr: false,
                    data: part.to_owned(),
                })
                .await;
            slice = &slice[part.len()..];
        }
    }
    Ok(OwnerShellOutcome {
        state: if report.ok {
            TerminalState::Succeeded
        } else {
            TerminalState::Failed
        },
        exit_code,
        stdout,
        stderr: String::new(),
        truncated,
    })
}

pub async fn run(
    root: &Path,
    cwd: &str,
    spec: &PatchVerifySpec,
    runtime_ms: u32,
    output_limit_bytes: u32,
    cancel_rx: watch::Receiver<bool>,
    chunk_tx: Option<mpsc::Sender<ShellChunk>>,
) -> Result<OwnerShellOutcome> {
    if !spec.valid()
        || !(100..=TOOL_PROCESS_MAX_RUNTIME_MS).contains(&runtime_ms)
        || !(1..=EXECUTABLE_OUTPUT_BYTES).contains(&output_limit_bytes)
    {
        return Err(Error::Invalid);
    }
    let started = Instant::now();
    let limit = output_limit_bytes as usize;
    let rollback = spec.rollback_on_fail.unwrap_or(false);

    // Phase 1: snapshot originals & apply all-or-nothing batch edits in blocking pool
    let root_owned = root.to_path_buf();
    let edits_owned = spec.edits.clone();
    let patch_stage = tokio::task::spawn_blocking(
        move || -> std::result::Result<(BatchEditReceipt, HashMap<String, String>), String> {
            let ws = Workspace::open(&root_owned).map_err(|e| e.to_string())?;
            let mut originals = HashMap::new();
            if rollback {
                for e in &edits_owned {
                    if !originals.contains_key(&e.path) {
                        let page = ws.read(&e.path).map_err(|err| err.to_string())?;
                        originals.insert(e.path.clone(), page.content);
                    }
                }
            }
            match ws.apply_batch_edits_local(&edits_owned) {
                Ok(receipt) => Ok((receipt, originals)),
                Err(Error::Conflict) => Err(crate::filesystem::diagnose_batch_conflict(&ws, &edits_owned)
                    .unwrap_or_else(|| Error::Conflict.to_string())),
                Err(err) => Err(err.to_string()),
            }
        },
    )
    .await
    .map_err(|_| Error::Invalid)?;

    let (patch_receipt, originals) = match patch_stage {
        Ok(pair) => pair,
        Err(err) => {
            let report = PatchVerifyReport {
                ok: false,
                edits_applied: 0,
                rolled_back: false,
                patch: None,
                patch_error: Some(err),
                verify: None,
                truncated: false,
            };
            return emit_report(report, 1, limit, chunk_tx).await;
        }
    };

    // Phase 2: run structured verifier with remaining budget
    let elapsed_ms = started.elapsed().as_millis().min(u128::from(runtime_ms)) as u32;
    let remaining_ms = runtime_ms.saturating_sub(elapsed_ms).max(100);
    let verify_outcome = verify::run(
        root,
        cwd,
        &spec.verify,
        remaining_ms,
        output_limit_bytes,
        cancel_rx,
        None,
    )
    .await?;
    let verify_report: Option<VerifyReport> = serde_json::from_str(&verify_outcome.stdout).ok();
    let verify_ok = verify_outcome.state == TerminalState::Succeeded;

    // Phase 3: optional rollback if verify failed
    let mut rolled_back = false;
    if !verify_ok && rollback && !originals.is_empty() {
        let root_rb = root.to_path_buf();
        let edited_revs: Vec<(String, String)> = patch_receipt
            .edits
            .iter()
            .map(|r| (r.path.clone(), r.revision.clone()))
            .collect();
        let rb_ok = tokio::task::spawn_blocking(move || -> Result<()> {
            let ws = Workspace::open(&root_rb)?;
            for (path, post_rev) in edited_revs {
                if let Some(orig) = originals.get(&path) {
                    ws.edit_local(&path, Some(&post_rev), orig)?;
                }
            }
            Ok(())
        })
        .await
        .ok()
        .and_then(|r| r.ok())
        .is_some();
        rolled_back = rb_ok;
    }

    let report = PatchVerifyReport {
        ok: verify_ok,
        edits_applied: patch_receipt.count,
        rolled_back,
        patch: Some(patch_receipt),
        patch_error: None,
        verify: verify_report,
        truncated: false,
    };
    emit_report(report, verify_outcome.exit_code, limit, chunk_tx).await
}
