//! Cross-platform service inspector (`service_inspect_v1`) for `inspect_service`.
//! - On Linux (Omarchy/Ubuntu): queries `systemctl show` + bounded `journalctl` errors/logs.
//! - On Windows: queries Windows Service Control Manager (`sc.exe` / PowerShell `Get-Service`)
//!   and recent Windows Event Log errors for the service.
use crate::{
    Error, Result,
    jobs::process::{EXECUTABLE_CHUNK_BYTES, EXECUTABLE_OUTPUT_BYTES, ServiceInspectSpec, TOOL_PROCESS_MAX_RUNTIME_MS},
    journal::TerminalState,
    process::owner_shell::{OwnerShellOutcome, ShellChunk},
};
use serde::Serialize;
use std::{process::Stdio, time::Duration};
use tokio::{
    process::Command,
    sync::{mpsc, watch},
};

#[derive(Debug, Serialize)]
pub struct ServiceInspectReport {
    pub ok: bool,
    pub platform: &'static str,
    pub service: String,
    pub scope: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub load_state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sub_state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main_pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory_bytes: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub restarts: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_since: Option<String>,
    pub recent_logs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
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

async fn run_cmd(
    program: &str,
    args: &[&str],
    timeout_ms: u32,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<(i32, String, String)> {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = cmd.spawn().map_err(Error::Io)?;
    let fut = child.wait_with_output();
    let deadline = tokio::time::sleep(Duration::from_millis(u64::from(timeout_ms)));
    tokio::pin!(deadline);
    tokio::pin!(fut);
    let out = tokio::select! {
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
    Ok((
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).replace('\0', "\u{FFFD}"),
        String::from_utf8_lossy(&out.stderr).replace('\0', "\u{FFFD}"),
    ))
}

pub fn parse_systemd_show(output: &str, service: &str, scope: &str, recent_logs: Vec<String>) -> ServiceInspectReport {
    let mut load_state = None;
    let mut active_state = None;
    let mut sub_state = None;
    let mut main_pid = None;
    let mut memory_bytes = None;
    let mut restarts = None;
    let mut active_since = None;

    for line in output.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim();
        if v.is_empty() || v == "[not set]" {
            continue;
        }
        match k {
            "LoadState" => load_state = Some(v.to_owned()),
            "ActiveState" => active_state = Some(v.to_owned()),
            "SubState" => sub_state = Some(v.to_owned()),
            "MainPID" => main_pid = v.parse::<u32>().ok().filter(|n| *n > 0),
            "MemoryCurrent" => memory_bytes = v.parse::<u64>().ok().filter(|n| *n != u64::MAX),
            "NRestarts" => restarts = v.parse::<u32>().ok(),
            "ActiveEnterTimestamp" => active_since = Some(v.to_owned()),
            _ => {}
        }
    }
    let ok = load_state.as_deref() != Some("not-found") && active_state.is_some();
    ServiceInspectReport {
        ok,
        platform: "linux",
        service: service.to_owned(),
        scope: scope.to_owned(),
        load_state,
        active_state,
        sub_state,
        main_pid,
        memory_bytes,
        restarts,
        active_since,
        recent_logs,
        error: if ok {
            None
        } else {
            Some("service not found or status unavailable".into())
        },
    }
}

pub async fn run(
    spec: &ServiceInspectSpec,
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
    let scope = spec.scope.as_deref().unwrap_or("system");
    let log_lines = spec.log_lines.unwrap_or(20).min(100);
    let report = inspect_platform(&spec.service, scope, log_lines, runtime_ms, &mut cancel_rx).await;

    let limit = output_limit_bytes as usize;
    let mut json = serde_json::to_string(&report).map_err(|_| Error::Invalid)?;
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
        state: if report.ok {
            TerminalState::Succeeded
        } else {
            TerminalState::Failed
        },
        exit_code: if report.ok { 0 } else { 1 },
        stdout: json,
        stderr: String::new(),
        truncated,
    })
}

#[cfg(not(windows))]
async fn inspect_platform(
    service: &str,
    scope: &str,
    log_lines: u32,
    runtime_ms: u32,
    cancel_rx: &mut watch::Receiver<bool>,
) -> ServiceInspectReport {
    let mut args = Vec::new();
    if scope == "user" {
        args.push("--user");
    }
    args.extend([
        "show",
        service,
        "--no-pager",
        "--property=LoadState,ActiveState,SubState,MainPID,MemoryCurrent,NRestarts,ActiveEnterTimestamp",
    ]);
    let show = run_cmd("systemctl", &args, runtime_ms, cancel_rx).await;
    let Ok((_code, out, err)) = show else {
        return ServiceInspectReport {
            ok: false,
            platform: "linux",
            service: service.to_owned(),
            scope: scope.to_owned(),
            load_state: None,
            active_state: None,
            sub_state: None,
            main_pid: None,
            memory_bytes: None,
            restarts: None,
            active_since: None,
            recent_logs: Vec::new(),
            error: Some("systemctl unavailable or timed out".into()),
        };
    };
    if out.trim().is_empty() && !err.trim().is_empty() {
        return ServiceInspectReport {
            ok: false,
            platform: "linux",
            service: service.to_owned(),
            scope: scope.to_owned(),
            load_state: None,
            active_state: None,
            sub_state: None,
            main_pid: None,
            memory_bytes: None,
            restarts: None,
            active_since: None,
            recent_logs: Vec::new(),
            error: Some(err.trim().chars().take(300).collect()),
        };
    }

    let mut recent_logs = Vec::new();
    if log_lines > 0 {
        let n_str = log_lines.to_string();
        let mut j_args = Vec::new();
        if scope == "user" {
            j_args.push("--user");
        }
        j_args.extend(["-u", service, "-n", &n_str, "--no-pager", "--output=short-iso"]);
        if let Ok((0, j_out, _)) = run_cmd("journalctl", &j_args, runtime_ms.min(5000), cancel_rx).await {
            for line in j_out.lines().take(log_lines as usize) {
                let t = line.trim();
                if !t.is_empty() && !t.starts_with("-- No entries --") {
                    recent_logs.push(t.chars().take(300).collect());
                }
            }
        }
    }
    parse_systemd_show(&out, service, scope, recent_logs)
}

#[cfg(windows)]
async fn inspect_platform(
    service: &str,
    scope: &str,
    log_lines: u32,
    runtime_ms: u32,
    cancel_rx: &mut watch::Receiver<bool>,
) -> ServiceInspectReport {
    let sc = run_cmd("sc.exe", &["queryex", service], runtime_ms, cancel_rx).await;
    let Ok((code, out, err)) = sc else {
        return ServiceInspectReport {
            ok: false,
            platform: "windows",
            service: service.to_owned(),
            scope: scope.to_owned(),
            load_state: None,
            active_state: None,
            sub_state: None,
            main_pid: None,
            memory_bytes: None,
            restarts: None,
            active_since: None,
            recent_logs: Vec::new(),
            error: Some("sc.exe unavailable or timed out".into()),
        };
    };
    if code != 0 {
        return ServiceInspectReport {
            ok: false,
            platform: "windows",
            service: service.to_owned(),
            scope: scope.to_owned(),
            load_state: Some("not-found".into()),
            active_state: None,
            sub_state: None,
            main_pid: None,
            memory_bytes: None,
            restarts: None,
            active_since: None,
            recent_logs: Vec::new(),
            error: Some(if err.trim().is_empty() {
                out.trim().chars().take(300).collect()
            } else {
                err.trim().chars().take(300).collect()
            }),
        };
    }
    let mut active_state = None;
    let mut main_pid = None;
    for line in out.lines() {
        let t = line.trim();
        if let Some((_, rhs)) = t.split_once("STATE") {
            if let Some((_, val)) = rhs.split_once(':') {
                active_state = val.split_whitespace().last().map(|s| s.to_ascii_lowercase());
            }
        } else if let Some((_, rhs)) = t.split_once("PID") {
            if let Some((_, val)) = rhs.split_once(':') {
                main_pid = val.trim().parse::<u32>().ok().filter(|n| *n > 0);
            }
        }
    }
    let mut recent_logs = Vec::new();
    if log_lines > 0 {
        let ps_cmd = format!(
            "Get-WinEvent -FilterHashtable @{{LogName='System','Application'; ProviderName='{}'}} -MaxEvents {} -ErrorAction SilentlyContinue | ForEach-Object {{ \"$($_.TimeCreated.ToString('s')) [$($_.LevelDisplayName)] $($_.Message -replace '\\r?\\n',' ')\" }}",
            service, log_lines
        );
        if let Ok((0, ps_out, _)) = run_cmd(
            "powershell.exe",
            &["-NoProfile", "-NonInteractive", "-Command", &ps_cmd],
            runtime_ms.min(5000),
            cancel_rx,
        )
        .await
        {
            for line in ps_out.lines().take(log_lines as usize) {
                let t = line.trim();
                if !t.is_empty() {
                    recent_logs.push(t.chars().take(300).collect());
                }
            }
        }
    }
    ServiceInspectReport {
        ok: true,
        platform: "windows",
        service: service.to_owned(),
        scope: scope.to_owned(),
        load_state: Some("loaded".into()),
        active_state,
        sub_state: None,
        main_pid,
        memory_bytes: None,
        restarts: None,
        active_since: None,
        recent_logs,
        error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_systemd_properties_cleanly() {
        let sample = "\
LoadState=loaded
ActiveState=active
SubState=running
MainPID=12345
MemoryCurrent=54525952
NRestarts=2
ActiveEnterTimestamp=Mon 2026-12-15 19:22:58 UTC
";
        let rep = parse_systemd_show(sample, "roxi-alpha-web.service", "system", vec!["ok".into()]);
        assert!(rep.ok);
        assert_eq!(rep.active_state.as_deref(), Some("active"));
        assert_eq!(rep.sub_state.as_deref(), Some("running"));
        assert_eq!(rep.main_pid, Some(12345));
        assert_eq!(rep.memory_bytes, Some(54525952));
        assert_eq!(rep.restarts, Some(2));
        assert_eq!(rep.recent_logs, vec!["ok"]);
    }
}
