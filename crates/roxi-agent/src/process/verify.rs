//! Cross-platform structured verifier (`verify_v1`) for `run_verify`.
//! Detects project stack (`auto`) or executes a reviewed verifier directly
//! (Cargo, TypeScript `tsc`, npm test, Pytest, Go test) without a shell,
//! parses compiler/test output into compact JSON diagnostics, and returns
//! an `OwnerShellOutcome` whose `stdout` is bounded structured JSON.
use crate::{
    Error, Result,
    filesystem::Workspace,
    jobs::process::{EXECUTABLE_CHUNK_BYTES, EXECUTABLE_OUTPUT_BYTES, TOOL_PROCESS_MAX_RUNTIME_MS, VerifySpec},
    journal::TerminalState,
    process::owner_shell::{OwnerShellOutcome, ShellChunk},
};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::{Duration, Instant},
};
use tokio::{
    io::AsyncReadExt,
    process::Command,
    sync::{mpsc, watch},
};

const MAX_RAW_CAPTURE: usize = 512 * 1024;
const MAX_DIAGNOSTICS: usize = 40;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyDiagnostic {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub level: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VerifySummary {
    pub passed: u32,
    pub failed: u32,
    pub warnings: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VerifyReport {
    pub ok: bool,
    pub kind: String,
    pub command: Vec<String>,
    pub exit_code: i32,
    pub duration_ms: u64,
    pub summary: VerifySummary,
    pub errors: Vec<VerifyDiagnostic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tail: Option<String>,
    pub truncated: bool,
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

fn detect_verifier_kind(cwd: &Path) -> &'static str {
    if cwd.join("Cargo.toml").is_file() {
        "cargo_check"
    } else if cwd.join("tsconfig.json").is_file() {
        "tsc"
    } else if cwd.join("pyproject.toml").is_file()
        || cwd.join("pytest.ini").is_file()
        || cwd.join("requirements.txt").is_file()
    {
        "pytest"
    } else if cwd.join("go.mod").is_file() {
        "go_test"
    } else if cwd.join("package.json").is_file() {
        "npm_test"
    } else {
        "cargo_check"
    }
}

fn resolve_tool_binary(name: &str) -> String {
    #[cfg(windows)]
    {
        match name {
            "npm" => return "npm.cmd".into(),
            "npx" => return "npx.cmd".into(),
            other => return format!("{other}.exe"),
        }
    }
    #[cfg(not(windows))]
    {
        if name == "cargo" {
            if let Ok(home) = std::env::var("HOME") {
                let cargo_bin = PathBuf::from(home).join(".cargo/bin/cargo");
                if cargo_bin.is_file() {
                    return cargo_bin.to_string_lossy().into_owned();
                }
            }
        }
        name.to_owned()
    }
}

fn build_command_args(kind: &str, target: Option<&str>) -> (String, Vec<String>) {
    match kind {
        "cargo_check" => {
            let mut args = vec!["check".into(), "--message-format=json".into(), "--color=never".into()];
            if let Some(t) = target {
                args.push("-p".into());
                args.push(t.into());
            }
            (resolve_tool_binary("cargo"), args)
        }
        "cargo_test" => {
            let mut args = vec!["test".into(), "--message-format=json".into(), "--color=never".into()];
            if let Some(t) = target {
                args.push(t.into());
            }
            (resolve_tool_binary("cargo"), args)
        }
        "tsc" => {
            let mut args = vec!["tsc".into(), "--noEmit".into(), "--pretty".into(), "false".into()];
            if let Some(t) = target {
                args.push("-p".into());
                args.push(t.into());
            }
            (resolve_tool_binary("npx"), args)
        }
        "npm_test" => {
            let mut args = vec!["test".into(), "--".into()];
            if let Some(t) = target {
                args.push(t.into());
            }
            (resolve_tool_binary("npm"), args)
        }
        "pytest" => {
            let mut args = vec!["-q".into(), "--tb=short".into(), "--color=no".into()];
            if let Some(t) = target {
                args.push(t.into());
            }
            (resolve_tool_binary("pytest"), args)
        }
        "go_test" => {
            let mut args = vec!["test".into(), "-json".into()];
            if let Some(t) = target {
                args.push(t.into());
            } else {
                args.push("./...".into());
            }
            (resolve_tool_binary("go"), args)
        }
        _ => (resolve_tool_binary("cargo"), vec!["check".into()]),
    }
}

pub fn parse_cargo_output(stdout: &str, stderr: &str) -> (VerifySummary, Vec<VerifyDiagnostic>) {
    let mut summary = VerifySummary::default();
    let mut diagnostics = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('{') {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
                if val.get("reason").and_then(|v| v.as_str()) == Some("compiler-message") {
                    if let Some(msg) = val.get("message") {
                        let level = msg.get("level").and_then(|v| v.as_str()).unwrap_or("info");
                        if level == "warning" {
                            summary.warnings += 1;
                        } else if level == "error" {
                            summary.failed += 1;
                            if diagnostics.len() < MAX_DIAGNOSTICS {
                                let primary = msg.get("spans").and_then(|v| v.as_array()).and_then(|arr| {
                                    arr.iter()
                                        .find(|s| s.get("is_primary").and_then(|b| b.as_bool()) == Some(true))
                                        .or_else(|| arr.first())
                                });
                                diagnostics.push(VerifyDiagnostic {
                                    file: primary
                                        .and_then(|s| s.get("file_name"))
                                        .and_then(|v| v.as_str())
                                        .map(ToOwned::to_owned),
                                    line: primary
                                        .and_then(|s| s.get("line_start"))
                                        .and_then(|v| v.as_u64())
                                        .map(|n| n as u32),
                                    code: msg
                                        .get("code")
                                        .and_then(|c| c.get("code"))
                                        .and_then(|v| v.as_str())
                                        .map(ToOwned::to_owned),
                                    level: "error".into(),
                                    message: msg
                                        .get("message")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("compiler error")
                                        .chars()
                                        .take(300)
                                        .collect(),
                                });
                            }
                        }
                    }
                }
                continue;
            }
        }
        // Parse libtest summary lines: `test result: ok. 12 passed; 0 failed; ...`
        if trimmed.starts_with("test result:") {
            for part in trimmed.split(';') {
                let words: Vec<&str> = part.split_whitespace().collect();
                if words.len() >= 2 {
                    if words.last() == Some(&"passed") {
                        if let Ok(n) = words[words.len() - 2].parse::<u32>() {
                            summary.passed += n;
                        }
                    } else if words.last() == Some(&"failed") {
                        if let Ok(n) = words[words.len() - 2].parse::<u32>() {
                            summary.failed += n;
                        }
                    }
                }
            }
        } else if trimmed.starts_with("test ") && trimmed.ends_with("... FAILED") {
            if diagnostics.len() < MAX_DIAGNOSTICS {
                diagnostics.push(VerifyDiagnostic {
                    file: None,
                    line: None,
                    code: Some("test_failed".into()),
                    level: "error".into(),
                    message: trimmed.chars().take(300).collect(),
                });
            }
        }
    }
    if diagnostics.is_empty() {
        for line in stderr.lines() {
            let t = line.trim();
            if t.starts_with("error") && diagnostics.len() < MAX_DIAGNOSTICS {
                diagnostics.push(VerifyDiagnostic {
                    file: None,
                    line: None,
                    code: None,
                    level: "error".into(),
                    message: t.chars().take(300).collect(),
                });
            }
        }
    }
    (summary, diagnostics)
}

pub fn parse_tsc_output(combined: &str) -> (VerifySummary, Vec<VerifyDiagnostic>) {
    let mut summary = VerifySummary::default();
    let mut diagnostics = Vec::new();
    for line in combined.lines() {
        let t = line.trim();
        // Format: path/to/file.ts(12,5): error TS2322: Type ...
        if let Some((loc, rest)) = t.split_once("): error ") {
            summary.failed += 1;
            if diagnostics.len() < MAX_DIAGNOSTICS {
                let (file, line_no) = match loc.rsplit_once('(') {
                    Some((f, coords)) => (
                        Some(f.to_owned()),
                        coords.split(',').next().and_then(|n| n.parse::<u32>().ok()),
                    ),
                    None => (None, None),
                };
                let (code, message) = match rest.split_once(": ") {
                    Some((c, m)) => (Some(c.to_owned()), m.chars().take(300).collect()),
                    None => (None, rest.chars().take(300).collect()),
                };
                diagnostics.push(VerifyDiagnostic {
                    file,
                    line: line_no,
                    code,
                    level: "error".into(),
                    message,
                });
            }
        }
    }
    (summary, diagnostics)
}

pub fn parse_pytest_output(combined: &str) -> (VerifySummary, Vec<VerifyDiagnostic>) {
    let mut summary = VerifySummary::default();
    let mut diagnostics = Vec::new();
    for line in combined.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("FAILED ") {
            if diagnostics.len() < MAX_DIAGNOSTICS {
                let file = rest.split("::").next().map(ToOwned::to_owned);
                diagnostics.push(VerifyDiagnostic {
                    file,
                    line: None,
                    code: Some("pytest_failed".into()),
                    level: "error".into(),
                    message: rest.chars().take(300).collect(),
                });
            }
        } else if t.contains(" passed") || t.contains(" failed") {
            let tokens: Vec<&str> = t
                .split(|c: char| !c.is_alphanumeric())
                .filter(|s| !s.is_empty())
                .collect();
            for win in tokens.windows(2) {
                if let Ok(n) = win[0].parse::<u32>() {
                    if win[1] == "passed" {
                        summary.passed = n;
                    } else if win[1] == "failed" {
                        summary.failed = n;
                    } else if win[1] == "warnings" || win[1] == "warning" {
                        summary.warnings = n;
                    }
                }
            }
        }
    }
    (summary, diagnostics)
}

pub fn parse_go_test_json(stdout: &str) -> (VerifySummary, Vec<VerifyDiagnostic>) {
    let mut summary = VerifySummary::default();
    let mut diagnostics = Vec::new();
    for line in stdout.lines() {
        let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim()) else {
            continue;
        };
        let action = val.get("Action").and_then(|v| v.as_str()).unwrap_or("");
        let test_name = val.get("Test").and_then(|v| v.as_str());
        match action {
            "pass" if test_name.is_some() => summary.passed += 1,
            "fail" if test_name.is_some() => {
                summary.failed += 1;
                if diagnostics.len() < MAX_DIAGNOSTICS {
                    let pkg = val.get("Package").and_then(|v| v.as_str()).unwrap_or("");
                    diagnostics.push(VerifyDiagnostic {
                        file: if pkg.is_empty() { None } else { Some(pkg.to_owned()) },
                        line: None,
                        code: Some("go_test_fail".into()),
                        level: "error".into(),
                        message: format!("FAIL {}", test_name.unwrap_or("")),
                    });
                }
            }
            _ => {}
        }
    }
    (summary, diagnostics)
}

fn kill_child_tree(pid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pid) = pid.and_then(|p| i32::try_from(p).ok()).filter(|p| *p > 1) {
        unsafe {
            let _ = libc::kill(-pid, libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    let _ = pid;
}

fn compact_tail(stdout: &str, stderr: &str, max_bytes: usize) -> Option<String> {
    let source = if !stderr.trim().is_empty() { stderr } else { stdout };
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.len() <= max_bytes {
        return Some(trimmed.to_owned());
    }
    let mut start = trimmed.len().saturating_sub(max_bytes);
    while start < trimmed.len() && !trimmed.is_char_boundary(start) {
        start += 1;
    }
    Some(trimmed[start..].to_owned())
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

pub async fn run(
    root: &Path,
    cwd: &str,
    spec: &VerifySpec,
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
    let resolved_kind = if spec.kind == "auto" {
        detect_verifier_kind(&cwd_path).to_owned()
    } else {
        spec.kind.clone()
    };
    let (program, args) = build_command_args(&resolved_kind, spec.target.as_deref());
    let mut display_cmd = Vec::with_capacity(args.len() + 1);
    display_cmd.push(program.clone());
    display_cmd.extend(args.iter().cloned());

    let started = Instant::now();
    let mut cmd = Command::new(&program);
    cmd.args(&args)
        .current_dir(&cwd_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(unix)]
    unsafe {
        cmd.pre_exec(|| {
            if libc::setpgid(0, 0) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }

    let spawn_res = cmd.spawn();
    let (exit_code, raw_stdout, raw_stderr, killed) = match spawn_res {
        Err(io_err) => {
            let report = VerifyReport {
                ok: false,
                kind: resolved_kind,
                command: display_cmd,
                exit_code: 127,
                duration_ms: started.elapsed().as_millis() as u64,
                summary: VerifySummary {
                    passed: 0,
                    failed: 1,
                    warnings: 0,
                },
                errors: vec![VerifyDiagnostic {
                    file: None,
                    line: None,
                    code: Some("tool_unavailable".into()),
                    level: "error".into(),
                    message: format!("Failed to start verifier `{program}`: {io_err}"),
                }],
                tail: None,
                truncated: false,
            };
            return finalize_report(report, output_limit_bytes as usize, chunk_tx).await;
        }
        Ok(mut child) => {
            let child_pid = child.id();
            #[cfg(windows)]
            let win_job = child_pid.and_then(crate::platform::ProcessJob::attach_pid);
            let mut stdout_pipe = child.stdout.take().ok_or(Error::Isolation)?;
            let mut stderr_pipe = child.stderr.take().ok_or(Error::Isolation)?;
            let out_task = tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                while let Ok(n) = stdout_pipe.read(&mut chunk).await {
                    if n == 0 {
                        break;
                    }
                    let take = n.min(MAX_RAW_CAPTURE.saturating_sub(buf.len()));
                    if take > 0 {
                        buf.extend_from_slice(&chunk[..take]);
                    }
                }
                buf
            });
            let err_task = tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = [0u8; 4096];
                while let Ok(n) = stderr_pipe.read(&mut chunk).await {
                    if n == 0 {
                        break;
                    }
                    let take = n.min(MAX_RAW_CAPTURE.saturating_sub(buf.len()));
                    if take > 0 {
                        buf.extend_from_slice(&chunk[..take]);
                    }
                }
                buf
            });

            let mut killed = false;
            let deadline = tokio::time::sleep(Duration::from_millis(u64::from(runtime_ms)));
            tokio::pin!(deadline);
            let status = loop {
                tokio::select! {
                    biased;
                    res = child.wait() => break res.ok(),
                    _ = &mut deadline, if !killed => {
                        killed = true;
                        kill_child_tree(child_pid);
                        #[cfg(windows)]
                        if let Some(ref job) = win_job {
                            job.terminate();
                        }
                        let _ = child.kill().await;
                    }
                    changed = cancel_rx.changed(), if !killed => {
                        if changed.is_ok() && *cancel_rx.borrow() {
                            killed = true;
                            kill_child_tree(child_pid);
                            #[cfg(windows)]
                            if let Some(ref job) = win_job {
                                job.terminate();
                            }
                            let _ = child.kill().await;
                        }
                    }
                }
            };
            let out_bytes = out_task.await.unwrap_or_default();
            let err_bytes = err_task.await.unwrap_or_default();
            let code = if killed {
                -1
            } else if let Some(c) = status.and_then(|s| s.code()) {
                if (0..=255).contains(&c) { c } else { -1 }
            } else {
                -1
            };
            (
                code,
                String::from_utf8_lossy(&out_bytes).replace('\0', "\u{FFFD}"),
                String::from_utf8_lossy(&err_bytes).replace('\0', "\u{FFFD}"),
                killed,
            )
        }
    };

    let combined = format!("{raw_stdout}\n{raw_stderr}");
    let (summary, mut errors) = match resolved_kind.as_str() {
        "cargo_check" | "cargo_test" => parse_cargo_output(&raw_stdout, &raw_stderr),
        "tsc" => parse_tsc_output(&combined),
        "pytest" => parse_pytest_output(&combined),
        "go_test" => parse_go_test_json(&raw_stdout),
        _ => (VerifySummary::default(), Vec::new()),
    };
    if killed && errors.len() < MAX_DIAGNOSTICS {
        errors.push(VerifyDiagnostic {
            file: None,
            line: None,
            code: Some("timeout_or_cancelled".into()),
            level: "error".into(),
            message: "Verifier timed out or was cancelled".into(),
        });
    }
    let ok = !killed && exit_code == 0;
    let tail = if ok && errors.is_empty() {
        None
    } else {
        compact_tail(&raw_stdout, &raw_stderr, 1500)
    };
    let report = VerifyReport {
        ok,
        kind: resolved_kind,
        command: display_cmd,
        exit_code,
        duration_ms: started.elapsed().as_millis() as u64,
        summary,
        errors,
        tail,
        truncated: false,
    };
    finalize_report(report, output_limit_bytes as usize, chunk_tx).await
}

async fn finalize_report(
    mut report: VerifyReport,
    limit: usize,
    chunk_tx: Option<mpsc::Sender<ShellChunk>>,
) -> Result<OwnerShellOutcome> {
    let mut json = serde_json::to_string(&report).map_err(|_| Error::Invalid)?;
    if json.len() > limit {
        report.tail = None;
        report.truncated = true;
        json = serde_json::to_string(&report).map_err(|_| Error::Invalid)?;
        while json.len() > limit && !report.errors.is_empty() {
            report.errors.pop();
            json = serde_json::to_string(&report).map_err(|_| Error::Invalid)?;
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
    let state = if report.ok {
        TerminalState::Succeeded
    } else {
        TerminalState::Failed
    };
    Ok(OwnerShellOutcome {
        state,
        exit_code: report.exit_code,
        stdout,
        stderr: String::new(),
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cargo_json_and_tsc_and_pytest_and_go() {
        let cargo = concat!(
            r#"{"reason":"compiler-message","message":{"level":"warning","message":"unused var","code":{"code":"unused_variables"},"spans":[]}}"#,
            "\n",
            r#"{"reason":"compiler-message","message":{"level":"error","message":"mismatched types","code":{"code":"E0308"},"spans":[{"file_name":"src/lib.rs","line_start":42,"is_primary":true}]}}"#,
            "\n",
            "test result: FAILED. 3 passed; 1 failed; 0 ignored;\n"
        );
        let (sum, errs) = parse_cargo_output(cargo, "");
        assert_eq!((sum.passed, sum.failed, sum.warnings), (3, 2, 1));
        assert_eq!(errs.len(), 1);
        assert_eq!(errs[0].file.as_deref(), Some("src/lib.rs"));
        assert_eq!(errs[0].line, Some(42));
        assert_eq!(errs[0].code.as_deref(), Some("E0308"));

        let tsc = "src/app.ts(14,3): error TS2322: Type 'string' is not assignable to type 'number'.\n";
        let (ts_sum, ts_errs) = parse_tsc_output(tsc);
        assert_eq!(ts_sum.failed, 1);
        assert_eq!(ts_errs[0].file.as_deref(), Some("src/app.ts"));
        assert_eq!(ts_errs[0].line, Some(14));
        assert_eq!(ts_errs[0].code.as_deref(), Some("TS2322"));

        let py = "FAILED tests/test_math.py::test_add - assert 1 == 2\n1 failed, 4 passed, 2 warnings in 0.12s\n";
        let (py_sum, py_errs) = parse_pytest_output(py);
        assert_eq!((py_sum.passed, py_sum.failed, py_sum.warnings), (4, 1, 2));
        assert_eq!(py_errs[0].file.as_deref(), Some("tests/test_math.py"));

        let go = concat!(
            r#"{"Action":"pass","Package":"example/pkg","Test":"TestOk"}"#,
            "\n",
            r#"{"Action":"fail","Package":"example/pkg","Test":"TestBad"}"#,
            "\n"
        );
        let (go_sum, go_errs) = parse_go_test_json(go);
        assert_eq!((go_sum.passed, go_sum.failed), (1, 1));
        assert_eq!(go_errs[0].message, "FAIL TestBad");
    }
}
