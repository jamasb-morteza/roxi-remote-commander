//! Bounded owner shell execution (`owner_shell_v1`).
//! Only invoked when the local `owner-policy.json` explicitly sets `allow_owner_shell = true`.
//! Runs `/usr/bin/bash -lc <command>` inside the pinned canonical workspace `cwd`, in its own
//! process group (`setpgid(0, 0)`), with hard runtime and combined UTF-8 output caps and live
//! streaming chunks.
use crate::{
    Error, Result,
    filesystem::Workspace,
    jobs::process::{
        OWNER_SHELL_CHUNK_BYTES, OWNER_SHELL_MAX_OUTPUT_BYTES, OWNER_SHELL_MAX_RUNTIME_MS, valid_shell_command,
    },
    journal::TerminalState,
};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    process::Command,
    sync::{mpsc, watch},
};

#[derive(Debug, Clone)]
pub struct ShellChunk {
    pub stderr: bool,
    pub data: String,
}

#[derive(Debug, Clone)]
pub struct OwnerShellOutcome {
    pub state: TerminalState,
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}

fn resolve_confined_cwd(root: &Path, cwd: &str) -> Result<PathBuf> {
    if !root.is_absolute() || fs::canonicalize(root)? != root {
        return Err(Error::Invalid);
    }
    let workspace = Workspace::open(root)?;
    let _pinned_cwd = workspace.open_directory(cwd)?;
    let target = if cwd == "." { root.to_path_buf() } else { root.join(cwd) };
    let canonical = fs::canonicalize(&target)?;
    if !canonical.starts_with(root) || !fs::symlink_metadata(&canonical)?.is_dir() {
        return Err(Error::Isolation);
    }
    Ok(canonical)
}

struct Utf8Collector {
    pending: Vec<u8>,
}

impl Utf8Collector {
    fn new() -> Self {
        Self { pending: Vec::new() }
    }

    fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        self.drain(false)
    }

    fn finish(&mut self) -> String {
        self.drain(true)
    }

    fn drain(&mut self, eof: bool) -> String {
        let mut out = String::new();
        loop {
            match std::str::from_utf8(&self.pending) {
                Ok(valid) => {
                    out.push_str(valid);
                    self.pending.clear();
                    break;
                }
                Err(err) => {
                    let valid_len = err.valid_up_to();
                    if valid_len > 0 {
                        out.push_str(std::str::from_utf8(&self.pending[..valid_len]).unwrap());
                        self.pending.drain(..valid_len);
                    }
                    match err.error_len() {
                        Some(invalid_len) => {
                            out.push('\u{FFFD}');
                            self.pending.drain(..invalid_len);
                        }
                        None => {
                            if eof && !self.pending.is_empty() {
                                out.push('\u{FFFD}');
                                self.pending.clear();
                            }
                            break;
                        }
                    }
                }
            }
        }
        if out.contains('\0') {
            out = out.replace('\0', "\u{FFFD}");
        }
        out
    }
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

fn kill_process_group(pid: Option<u32>) {
    #[cfg(unix)]
    if let Some(pid) = pid.and_then(|p| i32::try_from(p).ok()).filter(|p| *p > 1) {
        unsafe {
            let _ = libc::kill(-pid, libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    let _ = pid;
}

pub async fn run(
    root: &Path,
    cwd: &str,
    command: &str,
    runtime_ms: u32,
    output_limit_bytes: u32,
    mut cancel_rx: watch::Receiver<bool>,
    chunk_tx: Option<mpsc::Sender<ShellChunk>>,
) -> Result<OwnerShellOutcome> {
    if !valid_shell_command(command)
        || !(100..=OWNER_SHELL_MAX_RUNTIME_MS).contains(&runtime_ms)
        || !(1..=OWNER_SHELL_MAX_OUTPUT_BYTES).contains(&output_limit_bytes)
    {
        return Err(Error::Invalid);
    }
    let cwd_path = resolve_confined_cwd(root, cwd)?;

    #[cfg(unix)]
    let mut cmd = {
        let mut c = Command::new("/usr/bin/bash");
        c.arg("-lc").arg(command);
        unsafe {
            c.pre_exec(|| {
                if libc::setpgid(0, 0) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        c
    };
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new("powershell.exe");
        c.args(["-NoProfile", "-NonInteractive", "-Command", command]);
        c
    };
    cmd.current_dir(&cwd_path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let mut child = cmd.spawn()?;
    let child_pid = child.id();
    #[cfg(windows)]
    let win_job = child_pid.and_then(crate::platform::ProcessJob::attach_pid);
    let stdout_pipe = child.stdout.take().ok_or(Error::Isolation)?;
    let stderr_pipe = child.stderr.take().ok_or(Error::Isolation)?;

    let (raw_tx, mut raw_rx) = mpsc::channel::<(bool, Vec<u8>)>(32);
    let out_task = tokio::spawn({
        let mut pipe = stdout_pipe;
        let tx = raw_tx.clone();
        async move {
            let mut buf = [0u8; 16384];
            loop {
                match pipe.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.send((false, buf[..n].to_vec())).await.is_err() {
                            break;
                        }
                    }
                }
            }
        }
    });
    let err_task = tokio::spawn({
        let mut pipe = stderr_pipe;
        let tx = raw_tx;
        async move {
            let mut buf = [0u8; 16384];
            loop {
                match pipe.read(&mut buf).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if tx.send((true, buf[..n].to_vec())).await.is_err() {
                            break;
                        }
                    }
                }
            }
        }
    });

    let limit = output_limit_bytes as usize;
    let mut out_decoder = Utf8Collector::new();
    let mut err_decoder = Utf8Collector::new();
    let mut stdout = String::new();
    let mut stderr = String::new();
    let mut truncated = false;
    let mut killed = false;

    let deadline = tokio::time::sleep(Duration::from_millis(u64::from(runtime_ms)));
    tokio::pin!(deadline);

    let append_text =
        |is_err: bool, text: &str, truncated: &mut bool, stdout: &mut String, stderr: &mut String| -> Option<String> {
            if text.is_empty() {
                return None;
            }
            let used = stdout.len() + stderr.len();
            if used >= limit {
                *truncated = true;
                return None;
            }
            let remaining = limit - used;
            let accepted = truncate_utf8_prefix(text, remaining);
            if accepted.len() < text.len() {
                *truncated = true;
            }
            if accepted.is_empty() {
                return None;
            }
            if is_err {
                stderr.push_str(accepted);
            } else {
                stdout.push_str(accepted);
            }
            Some(accepted.to_owned())
        };

    loop {
        tokio::select! {
            biased;
            _ = &mut deadline, if !killed => {
                killed = true;
                kill_process_group(child_pid);
                #[cfg(windows)]
                if let Some(ref job) = win_job {
                    job.terminate();
                }
                let _ = child.start_kill();
            }
            changed = cancel_rx.changed(), if !killed => {
                if changed.is_ok() && *cancel_rx.borrow() {
                    killed = true;
                    kill_process_group(child_pid);
                    #[cfg(windows)]
                    if let Some(ref job) = win_job {
                        job.terminate();
                    }
                    let _ = child.start_kill();
                }
            }
            msg = raw_rx.recv() => {
                match msg {
                    Some((is_err, bytes)) => {
                        let decoded = if is_err { err_decoder.push(&bytes) } else { out_decoder.push(&bytes) };
                        if let Some(piece) = append_text(is_err, &decoded, &mut truncated, &mut stdout, &mut stderr) {
                            if let Some(tx) = &chunk_tx {
                                let mut slice = piece.as_str();
                                while !slice.is_empty() {
                                    let part = truncate_utf8_prefix(slice, OWNER_SHELL_CHUNK_BYTES);
                                    let _ = tx.send(ShellChunk { stderr: is_err, data: part.to_owned() }).await;
                                    slice = &slice[part.len()..];
                                }
                            }
                        }
                    }
                    None => break,
                }
            }
        }
    }

    for (is_err, tail) in [(false, out_decoder.finish()), (true, err_decoder.finish())] {
        if let Some(piece) = append_text(is_err, &tail, &mut truncated, &mut stdout, &mut stderr) {
            if let Some(tx) = &chunk_tx {
                let mut slice = piece.as_str();
                while !slice.is_empty() {
                    let part = truncate_utf8_prefix(slice, OWNER_SHELL_CHUNK_BYTES);
                    let _ = tx
                        .send(ShellChunk {
                            stderr: is_err,
                            data: part.to_owned(),
                        })
                        .await;
                    slice = &slice[part.len()..];
                }
            }
        }
    }

    let _ = out_task.await;
    let _ = err_task.await;
    let status = match tokio::time::timeout(Duration::from_secs(2), child.wait()).await {
        Ok(Ok(s)) => Some(s),
        _ => {
            kill_process_group(child_pid);
            child.wait().await.ok()
        }
    };

    let (state, exit_code) = if killed {
        (TerminalState::Failed, -1)
    } else if let Some(code) = status.and_then(|s| s.code()) {
        if code == 0 {
            (TerminalState::Succeeded, 0)
        } else if (1..=255).contains(&code) {
            (TerminalState::Failed, code)
        } else {
            (TerminalState::Failed, -1)
        }
    } else {
        (TerminalState::Failed, -1)
    };

    Ok(OwnerShellOutcome {
        state,
        exit_code,
        stdout,
        stderr,
        truncated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn owner_shell_runs_bounded_command_enforces_timeout_and_truncation() {
        let dir = tempfile::tempdir().unwrap();
        let root = fs::canonicalize(dir.path()).unwrap();
        fs::create_dir(root.join("sub")).unwrap();

        let (_tx, rx) = watch::channel(false);
        let ok = run(
            &root,
            "sub",
            "pwd && printf 'out\n' && printf 'err\n' >&2",
            5000,
            4096,
            rx,
            None,
        )
        .await
        .unwrap();
        assert_eq!(ok.state, TerminalState::Succeeded);
        assert_eq!(ok.exit_code, 0);
        assert!(ok.stdout.contains("/sub\n") && ok.stdout.ends_with("out\n"));
        assert_eq!(ok.stderr, "err\n");
        assert!(!ok.truncated);

        let (_tx2, rx2) = watch::channel(false);
        let timed = run(&root, ".", "sleep 30", 250, 1024, rx2, None).await.unwrap();
        assert_eq!(timed.state, TerminalState::Failed);
        assert_eq!(timed.exit_code, -1);

        let (_tx3, rx3) = watch::channel(false);
        let capped = run(&root, ".", "printf 'abcdef\\0ghij'", 5000, 8, rx3, None)
            .await
            .unwrap();
        assert_eq!(capped.state, TerminalState::Succeeded);
        assert!(capped.stdout.len() <= 8);
        assert!(!capped.stdout.contains('\0'));
        assert!(capped.truncated);

        let (_tx4, rx4) = watch::channel(false);
        assert!(run(&root, "../etc", "echo hi", 5000, 1024, rx4, None).await.is_err());

        // Large output (>64 KiB) with 32 KiB chunks and >4 KiB shell command
        let (_tx5, rx5) = watch::channel(false);
        let (chunk_tx, mut chunk_rx) = mpsc::channel::<ShellChunk>(64);
        let pad = "# ".to_owned() + &"a".repeat(5000) + "\n";
        let big_cmd = format!("{pad}head -c 98304 /dev/zero | tr '\\0' 'x'");
        assert!(big_cmd.len() > 4096 && big_cmd.len() <= crate::jobs::process::OWNER_SHELL_MAX_COMMAND_BYTES);
        let big_task = tokio::spawn(async move {
            let mut total = 0usize;
            let mut max_chunk = 0usize;
            while let Some(c) = chunk_rx.recv().await {
                assert!(!c.stderr);
                total += c.data.len();
                max_chunk = max_chunk.max(c.data.len());
            }
            (total, max_chunk)
        });
        let big = run(
            &root,
            ".",
            &big_cmd,
            crate::jobs::process::OWNER_SHELL_MAX_RUNTIME_MS,
            131_072,
            rx5,
            Some(chunk_tx),
        )
        .await
        .unwrap();
        let (streamed, max_chunk) = big_task.await.unwrap();
        assert_eq!(big.state, TerminalState::Succeeded);
        assert_eq!(big.exit_code, 0);
        assert_eq!(big.stdout.len(), 98_304);
        assert_eq!(streamed, 98_304);
        assert!(max_chunk <= crate::jobs::process::OWNER_SHELL_CHUNK_BYTES);
        assert!(!big.truncated);
    }
}
