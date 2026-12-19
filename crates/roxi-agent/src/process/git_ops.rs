//! Cross-platform structured git operations (`git_ops_v1`) for `git_smart_diff`
//! and `git_checkpoint`. Invokes `git` directly (never a shell) so it works
//! identically on Linux (Omarchy/Ubuntu) and Windows.
use crate::{
    Error, Result,
    filesystem::Workspace,
    jobs::process::{EXECUTABLE_CHUNK_BYTES, EXECUTABLE_OUTPUT_BYTES, GitOpsSpec, TOOL_PROCESS_MAX_RUNTIME_MS},
    journal::TerminalState,
    process::owner_shell::{OwnerShellOutcome, ShellChunk},
};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    process::Command,
    sync::{mpsc, watch},
};
use uuid::Uuid;

const CHECKPOINT_PREFIX: &str = "refs/roxi-checkpoints/";
const NOISY_FILES: [&str; 9] = [
    "Cargo.lock",
    "package-lock.json",
    "pnpm-lock.yaml",
    "yarn.lock",
    "composer.lock",
    "poetry.lock",
    "Gemfile.lock",
    "go.sum",
    "bun.lockb",
];

#[derive(Debug, Serialize)]
struct DiffFileStat {
    path: String,
    added: Option<u32>,
    deleted: Option<u32>,
    binary: bool,
    excluded_from_patch: bool,
}

#[derive(Debug, Serialize)]
struct SmartDiffReport {
    ok: bool,
    branch: Option<String>,
    base: String,
    files_changed: usize,
    total_added: u32,
    total_deleted: u32,
    untracked: Vec<String>,
    files: Vec<DiffFileStat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    patch: Option<String>,
    patch_truncated: bool,
}

#[derive(Debug, Serialize)]
struct CheckpointEntry {
    name: String,
    commit: String,
    created_at: String,
    message: String,
}

#[derive(Debug, Serialize)]
struct CheckpointReport {
    ok: bool,
    action: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    checkpoint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    checkpoints: Option<Vec<CheckpointEntry>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

fn git_binary() -> &'static str {
    #[cfg(windows)]
    {
        "git.exe"
    }
    #[cfg(not(windows))]
    {
        "git"
    }
}

fn resolve_confined_cwd(root: &Path, cwd: &str) -> Result<PathBuf> {
    if !root.is_absolute() || fs::canonicalize(root)? != root {
        return Err(Error::Invalid);
    }
    let workspace = Workspace::open(root)?;
    let _pinned = workspace.open_directory(cwd)?;
    let target = if cwd == "." { root.to_path_buf() } else { root.join(cwd) };
    let canonical = fs::canonicalize(&target)?;
    if !canonical.starts_with(root) || !fs::symlink_metadata(&canonical)?.is_dir() {
        return Err(Error::Isolation);
    }
    Ok(canonical)
}

fn is_noisy_path(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    NOISY_FILES.contains(&name) || name.ends_with(".min.js") || name.ends_with(".min.css") || name.ends_with(".map")
}

async fn run_git(
    cwd: &Path,
    args: &[&str],
    extra_env: &[(&str, &str)],
    timeout_ms: u32,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<(i32, String, String)> {
    let mut cmd = Command::new(git_binary());
    cmd.args(args)
        .current_dir(cwd)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let child = cmd.spawn().map_err(Error::Io)?;
    let fut = child.wait_with_output();
    let deadline = tokio::time::sleep(Duration::from_millis(u64::from(timeout_ms)));
    tokio::pin!(deadline);
    tokio::pin!(fut);
    let output = tokio::select! {
        biased;
        res = &mut fut => res.map_err(Error::Io)?,
        _ = &mut deadline => return Err(Error::Conflict),
        changed = cancel_rx.changed() => {
            if changed.is_ok() && *cancel_rx.borrow() {
                return Err(Error::Conflict);
            }
            fut.await.map_err(Error::Io)?
        }
    };
    let code = output.status.code().unwrap_or(-1);
    let stdout = String::from_utf8_lossy(&output.stdout).replace('\0', "\u{FFFD}");
    let stderr = String::from_utf8_lossy(&output.stderr).replace('\0', "\u{FFFD}");
    Ok((code, stdout, stderr))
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

async fn emit_json(
    ok: bool,
    exit_code: i32,
    mut json: String,
    limit: usize,
    chunk_tx: Option<mpsc::Sender<ShellChunk>>,
) -> Result<OwnerShellOutcome> {
    let truncated = json.len() > limit;
    if truncated {
        json = truncate_utf8_prefix(&json, limit).to_owned();
    }
    if let Some(tx) = &chunk_tx {
        let mut slice = json.as_str();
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
        state: if ok {
            TerminalState::Succeeded
        } else {
            TerminalState::Failed
        },
        exit_code,
        stdout: json,
        stderr: String::new(),
        truncated,
    })
}

pub async fn run(
    root: &Path,
    cwd: &str,
    spec: &GitOpsSpec,
    runtime_ms: u32,
    output_limit_bytes: u32,
    mut cancel_rx: watch::Receiver<bool>,
    chunk_tx: Option<mpsc::Sender<ShellChunk>>,
) -> Result<OwnerShellOutcome> {
    if !spec.valid()
        || !(100..=TOOL_PROCESS_MAX_RUNTIME_MS).contains(&runtime_ms)
        || !(1..=EXECUTABLE_OUTPUT_BYTES).contains(&output_limit_bytes)
    {
        return Err(Error::Invalid);
    }
    let cwd_path = resolve_confined_cwd(root, cwd)?;
    let limit = output_limit_bytes as usize;

    match spec.action.as_str() {
        "smart_diff" => run_smart_diff(&cwd_path, spec, runtime_ms, limit, &mut cancel_rx, chunk_tx).await,
        "checkpoint_create" => {
            run_checkpoint_create(
                &cwd_path,
                spec.label.as_deref(),
                runtime_ms,
                limit,
                &mut cancel_rx,
                chunk_tx,
            )
            .await
        }
        "checkpoint_list" => run_checkpoint_list(&cwd_path, runtime_ms, limit, &mut cancel_rx, chunk_tx).await,
        "checkpoint_restore" => {
            let name = spec.checkpoint.as_deref().ok_or(Error::Invalid)?;
            run_checkpoint_restore(&cwd_path, name, runtime_ms, limit, &mut cancel_rx, chunk_tx).await
        }
        _ => Err(Error::Invalid),
    }
}

async fn run_smart_diff(
    cwd: &Path,
    spec: &GitOpsSpec,
    runtime_ms: u32,
    limit: usize,
    cancel_rx: &mut watch::Receiver<bool>,
    chunk_tx: Option<mpsc::Sender<ShellChunk>>,
) -> Result<OwnerShellOutcome> {
    let (_, branch_out, _) = run_git(cwd, &["rev-parse", "--abbrev-ref", "HEAD"], &[], runtime_ms, cancel_rx).await?;
    let branch = {
        let b = branch_out.trim();
        if b.is_empty() { None } else { Some(b.to_owned()) }
    };
    let (_, status_out, _) = run_git(
        cwd,
        &["status", "--porcelain=v1", "--untracked-files=normal"],
        &[],
        runtime_ms,
        cancel_rx,
    )
    .await?;
    let mut untracked = Vec::new();
    for line in status_out.lines() {
        if let Some(p) = line.strip_prefix("?? ") {
            if untracked.len() < 50 {
                untracked.push(p.trim().to_owned());
            }
        }
    }

    let base_ref = spec.base.as_deref().unwrap_or("HEAD");
    let mut numstat_args = vec!["diff", "--numstat", base_ref];
    if let Some(p) = spec.path.as_deref() {
        numstat_args.push("--");
        numstat_args.push(p);
    }
    let (code, numstat_out, err_out) = run_git(cwd, &numstat_args, &[], runtime_ms, cancel_rx).await?;
    if code != 0 {
        let json = serde_json::json!({
            "ok": false,
            "error": err_out.trim(),
        })
        .to_string();
        return emit_json(false, if code > 0 { code } else { 1 }, json, limit, chunk_tx).await;
    }

    let mut files = Vec::new();
    let mut total_added = 0u32;
    let mut total_deleted = 0u32;
    let mut included_paths = Vec::new();
    for line in numstat_out.lines() {
        let mut parts = line.splitn(3, '\t');
        let Some(a_str) = parts.next() else { continue };
        let Some(d_str) = parts.next() else { continue };
        let Some(file_path) = parts.next() else { continue };
        let binary = a_str == "-" || d_str == "-";
        let added = a_str.parse::<u32>().ok();
        let deleted = d_str.parse::<u32>().ok();
        total_added = total_added.saturating_add(added.unwrap_or(0));
        total_deleted = total_deleted.saturating_add(deleted.unwrap_or(0));
        let excluded = binary || is_noisy_path(file_path);
        if !excluded {
            included_paths.push(file_path.to_owned());
        }
        files.push(DiffFileStat {
            path: file_path.to_owned(),
            added,
            deleted,
            binary,
            excluded_from_patch: excluded,
        });
    }

    let mut patch = None;
    let mut patch_truncated = false;
    if !spec.stat_only.unwrap_or(false) && !included_paths.is_empty() {
        let mut diff_args: Vec<&str> = vec!["diff", "--no-color", "-U3", base_ref, "--"];
        for p in &included_paths {
            diff_args.push(p.as_str());
        }
        let (d_code, d_out, _) = run_git(cwd, &diff_args, &[], runtime_ms, cancel_rx).await?;
        if d_code == 0 {
            let max_lines = spec.max_lines.unwrap_or(300) as usize;
            let all_lines: Vec<&str> = d_out.lines().collect();
            if all_lines.len() > max_lines {
                patch_truncated = true;
            }
            let joined = all_lines[..all_lines.len().min(max_lines)].join("\n");
            let budget = limit.saturating_sub(2048).max(1024);
            if joined.len() > budget {
                patch_truncated = true;
                patch = Some(truncate_utf8_prefix(&joined, budget).to_owned());
            } else {
                patch = Some(joined);
            }
        }
    }

    let mut report = SmartDiffReport {
        ok: true,
        branch,
        base: base_ref.to_owned(),
        files_changed: files.len(),
        total_added,
        total_deleted,
        untracked,
        files,
        patch,
        patch_truncated,
    };
    let mut json = serde_json::to_string(&report).map_err(|_| Error::Invalid)?;
    if json.len() > limit {
        report.patch = None;
        report.patch_truncated = true;
        json = serde_json::to_string(&report).map_err(|_| Error::Invalid)?;
    }
    emit_json(true, 0, json, limit, chunk_tx).await
}

async fn run_checkpoint_create(
    cwd: &Path,
    label: Option<&str>,
    runtime_ms: u32,
    limit: usize,
    cancel_rx: &mut watch::Receiver<bool>,
    chunk_tx: Option<mpsc::Sender<ShellChunk>>,
) -> Result<OwnerShellOutcome> {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let name = match label {
        Some(l) => format!("{ts}-{l}"),
        None => format!("cp-{ts}"),
    };
    let ref_name = format!("{CHECKPOINT_PREFIX}{name}");
    let tmp_index = std::env::temp_dir().join(format!("roxi-git-idx-{}.tmp", Uuid::new_v4()));
    let tmp_idx_str = tmp_index.to_string_lossy().into_owned();
    let idx_env = [("GIT_INDEX_FILE", tmp_idx_str.as_str())];

    let (head_code, head_oid, _) = run_git(cwd, &["rev-parse", "--verify", "HEAD"], &[], runtime_ms, cancel_rx).await?;
    if head_code == 0 {
        let _ = run_git(cwd, &["read-tree", "HEAD"], &idx_env, runtime_ms, cancel_rx).await?;
    }
    let (add_code, _, add_err) = run_git(cwd, &["add", "-A"], &idx_env, runtime_ms, cancel_rx).await?;
    if add_code != 0 {
        let _ = fs::remove_file(&tmp_index);
        let json = serde_json::to_string(&CheckpointReport {
            ok: false,
            action: "create".into(),
            checkpoint: None,
            commit: None,
            checkpoints: None,
            error: Some(add_err.trim().to_owned()),
        })
        .map_err(|_| Error::Invalid)?;
        return emit_json(false, 1, json, limit, chunk_tx).await;
    }
    let (tree_code, tree_out, tree_err) = run_git(cwd, &["write-tree"], &idx_env, runtime_ms, cancel_rx).await?;
    let _ = fs::remove_file(&tmp_index);
    if tree_code != 0 {
        let json = serde_json::to_string(&CheckpointReport {
            ok: false,
            action: "create".into(),
            checkpoint: None,
            commit: None,
            checkpoints: None,
            error: Some(tree_err.trim().to_owned()),
        })
        .map_err(|_| Error::Invalid)?;
        return emit_json(false, 1, json, limit, chunk_tx).await;
    }
    let tree = tree_out.trim();
    let msg = format!("roxi checkpoint {name}");
    let commit_env = [
        ("GIT_AUTHOR_NAME", "Roxi Checkpoint"),
        ("GIT_AUTHOR_EMAIL", "checkpoint@roxi.local"),
        ("GIT_COMMITTER_NAME", "Roxi Checkpoint"),
        ("GIT_COMMITTER_EMAIL", "checkpoint@roxi.local"),
    ];
    let head_trimmed = head_oid.trim();
    let commit_args: Vec<&str> = if head_code == 0 && !head_trimmed.is_empty() {
        vec!["commit-tree", tree, "-p", head_trimmed, "-m", &msg]
    } else {
        vec!["commit-tree", tree, "-m", &msg]
    };
    let (c_code, commit_out, c_err) = run_git(cwd, &commit_args, &commit_env, runtime_ms, cancel_rx).await?;
    if c_code != 0 {
        let json = serde_json::to_string(&CheckpointReport {
            ok: false,
            action: "create".into(),
            checkpoint: None,
            commit: None,
            checkpoints: None,
            error: Some(c_err.trim().to_owned()),
        })
        .map_err(|_| Error::Invalid)?;
        return emit_json(false, 1, json, limit, chunk_tx).await;
    }
    let commit = commit_out.trim().to_owned();
    let (u_code, _, u_err) = run_git(cwd, &["update-ref", &ref_name, &commit], &[], runtime_ms, cancel_rx).await?;
    if u_code != 0 {
        let json = serde_json::to_string(&CheckpointReport {
            ok: false,
            action: "create".into(),
            checkpoint: None,
            commit: None,
            checkpoints: None,
            error: Some(u_err.trim().to_owned()),
        })
        .map_err(|_| Error::Invalid)?;
        return emit_json(false, 1, json, limit, chunk_tx).await;
    }
    let json = serde_json::to_string(&CheckpointReport {
        ok: true,
        action: "create".into(),
        checkpoint: Some(name),
        commit: Some(commit.chars().take(12).collect()),
        checkpoints: None,
        error: None,
    })
    .map_err(|_| Error::Invalid)?;
    emit_json(true, 0, json, limit, chunk_tx).await
}

async fn run_checkpoint_list(
    cwd: &Path,
    runtime_ms: u32,
    limit: usize,
    cancel_rx: &mut watch::Receiver<bool>,
    chunk_tx: Option<mpsc::Sender<ShellChunk>>,
) -> Result<OwnerShellOutcome> {
    let (code, out, err) = run_git(
        cwd,
        &[
            "for-each-ref",
            "--sort=-committerdate",
            "--format=%(refname:short)\t%(objectname:short)\t%(committerdate:iso-strict)\t%(contents:subject)",
            CHECKPOINT_PREFIX,
        ],
        &[],
        runtime_ms,
        cancel_rx,
    )
    .await?;
    if code != 0 {
        let json = serde_json::to_string(&CheckpointReport {
            ok: false,
            action: "list".into(),
            checkpoint: None,
            commit: None,
            checkpoints: None,
            error: Some(err.trim().to_owned()),
        })
        .map_err(|_| Error::Invalid)?;
        return emit_json(false, 1, json, limit, chunk_tx).await;
    }
    let mut entries = Vec::new();
    for line in out.lines().take(50) {
        let parts: Vec<&str> = line.splitn(4, '\t').collect();
        if parts.len() == 4 {
            let short_name = parts[0]
                .strip_prefix("roxi-checkpoints/")
                .unwrap_or(parts[0])
                .to_owned();
            entries.push(CheckpointEntry {
                name: short_name,
                commit: parts[1].to_owned(),
                created_at: parts[2].to_owned(),
                message: parts[3].to_owned(),
            });
        }
    }
    let json = serde_json::to_string(&CheckpointReport {
        ok: true,
        action: "list".into(),
        checkpoint: None,
        commit: None,
        checkpoints: Some(entries),
        error: None,
    })
    .map_err(|_| Error::Invalid)?;
    emit_json(true, 0, json, limit, chunk_tx).await
}

async fn run_checkpoint_restore(
    cwd: &Path,
    name: &str,
    runtime_ms: u32,
    limit: usize,
    cancel_rx: &mut watch::Receiver<bool>,
    chunk_tx: Option<mpsc::Sender<ShellChunk>>,
) -> Result<OwnerShellOutcome> {
    let ref_name = format!("{CHECKPOINT_PREFIX}{name}");
    let (v_code, oid_out, v_err) =
        run_git(cwd, &["rev-parse", "--verify", &ref_name], &[], runtime_ms, cancel_rx).await?;
    if v_code != 0 {
        let json = serde_json::to_string(&CheckpointReport {
            ok: false,
            action: "restore".into(),
            checkpoint: Some(name.into()),
            commit: None,
            checkpoints: None,
            error: Some(format!("checkpoint not found: {}", v_err.trim())),
        })
        .map_err(|_| Error::Invalid)?;
        return emit_json(false, 1, json, limit, chunk_tx).await;
    }
    let oid = oid_out.trim().to_owned();
    let (r_code, _, r_err) = run_git(cwd, &["checkout", &oid, "--", "."], &[], runtime_ms, cancel_rx).await?;
    if r_code != 0 {
        let json = serde_json::to_string(&CheckpointReport {
            ok: false,
            action: "restore".into(),
            checkpoint: Some(name.into()),
            commit: Some(oid.chars().take(12).collect()),
            checkpoints: None,
            error: Some(r_err.trim().to_owned()),
        })
        .map_err(|_| Error::Invalid)?;
        return emit_json(false, 1, json, limit, chunk_tx).await;
    }
    let json = serde_json::to_string(&CheckpointReport {
        ok: true,
        action: "restore".into(),
        checkpoint: Some(name.into()),
        commit: Some(oid.chars().take(12).collect()),
        checkpoints: None,
        error: None,
    })
    .map_err(|_| Error::Invalid)?;
    emit_json(true, 0, json, limit, chunk_tx).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn smart_diff_excludes_lockfiles_and_checkpoints_create_list_restore() {
        let tmp = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(tmp.path()).unwrap();
        let (_tx, mut rx) = watch::channel(false);
        assert_eq!(run_git(&root, &["init"], &[], 5000, &mut rx).await.unwrap().0, 0);
        let env = [
            ("GIT_AUTHOR_NAME", "Test"),
            ("GIT_AUTHOR_EMAIL", "test@example.com"),
            ("GIT_COMMITTER_NAME", "Test"),
            ("GIT_COMMITTER_EMAIL", "test@example.com"),
        ];
        fs::write(root.join("app.rs"), "fn main() { println!(\"v1\"); }\n").unwrap();
        fs::write(root.join("Cargo.lock"), "lock v1\n").unwrap();
        assert_eq!(run_git(&root, &["add", "."], &[], 5000, &mut rx).await.unwrap().0, 0);
        assert_eq!(
            run_git(&root, &["commit", "-m", "init"], &env, 5000, &mut rx)
                .await
                .unwrap()
                .0,
            0
        );

        // Modify both source and lockfile
        fs::write(root.join("app.rs"), "fn main() { println!(\"v2\"); }\n").unwrap();
        fs::write(root.join("Cargo.lock"), "lock v2\n").unwrap();

        let diff_spec = GitOpsSpec {
            action: "smart_diff".into(),
            base: None,
            path: None,
            stat_only: Some(false),
            max_lines: Some(100),
            label: None,
            checkpoint: None,
        };
        let out = run(&root, ".", &diff_spec, 10_000, 16_384, rx.clone(), None)
            .await
            .unwrap();
        assert_eq!(out.state, TerminalState::Succeeded);
        let val: serde_json::Value = serde_json::from_str(&out.stdout).unwrap();
        assert_eq!(val["files_changed"], 2);
        let patch = val["patch"].as_str().unwrap();
        assert!(patch.contains("v2"));
        assert!(!patch.contains("lock v2"));

        // Create checkpoint at v2
        let cp_create = GitOpsSpec {
            action: "checkpoint_create".into(),
            base: None,
            path: None,
            stat_only: None,
            max_lines: None,
            label: Some("before_refactor".into()),
            checkpoint: None,
        };
        let created = run(&root, ".", &cp_create, 10_000, 16_384, rx.clone(), None)
            .await
            .unwrap();
        assert_eq!(created.state, TerminalState::Succeeded);
        let c_val: serde_json::Value = serde_json::from_str(&created.stdout).unwrap();
        let cp_name = c_val["checkpoint"].as_str().unwrap().to_owned();

        // Overwrite app.rs with v3
        fs::write(root.join("app.rs"), "fn main() { println!(\"v3\"); }\n").unwrap();

        // List checkpoints
        let cp_list = GitOpsSpec {
            action: "checkpoint_list".into(),
            base: None,
            path: None,
            stat_only: None,
            max_lines: None,
            label: None,
            checkpoint: None,
        };
        let listed = run(&root, ".", &cp_list, 10_000, 16_384, rx.clone(), None)
            .await
            .unwrap();
        let l_val: serde_json::Value = serde_json::from_str(&listed.stdout).unwrap();
        assert!(
            l_val["checkpoints"]
                .as_array()
                .unwrap()
                .iter()
                .any(|c| c["name"] == cp_name)
        );

        // Restore checkpoint -> v2 returns
        let cp_restore = GitOpsSpec {
            action: "checkpoint_restore".into(),
            base: None,
            path: None,
            stat_only: None,
            max_lines: None,
            label: None,
            checkpoint: Some(cp_name),
        };
        let restored = run(&root, ".", &cp_restore, 10_000, 16_384, rx, None).await.unwrap();
        assert_eq!(restored.state, TerminalState::Succeeded);
        assert_eq!(
            fs::read_to_string(root.join("app.rs")).unwrap(),
            "fn main() { println!(\"v2\"); }\n"
        );
    }
}
