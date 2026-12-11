//! Bounded two-stream capture. Each UTF-8 fragment is durable before it can
//! be published. Slow network acknowledgements never block the child pipes.
use super::{OUTPUT_BUDGET, Outcome, Termination, bounded_command, podman};
use crate::{
    Error, Result,
    journal::{JobIdentity, Journal},
};
use std::{path::Path, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::AsyncReadExt,
    sync::watch,
    time::{Instant, sleep_until},
};

pub(crate) struct DeveloperOutput {
    pub(crate) journal: Arc<Journal>,
    pub(crate) job: JobIdentity,
    pub(crate) proof: String,
    pub(crate) limit: u32,
}

#[derive(Default)]
struct Stream {
    data: String,
    carry: Vec<u8>,
}
impl Stream {
    // Only incomplete trailing UTF-8 is deferred. Invalid bytes and NUL are
    // replaced, never encoded as PostgreSQL-incompatible text.
    fn decode(&mut self, data: &[u8], eof: bool) -> (String, bool) {
        self.carry.extend_from_slice(data);
        let mut cursor = 0;
        let mut result = String::new();
        let mut lossy = false;
        while cursor < self.carry.len() {
            match std::str::from_utf8(&self.carry[cursor..]) {
                Ok(valid) => {
                    result.push_str(valid);
                    cursor = self.carry.len();
                }
                Err(error) => {
                    let end = cursor + error.valid_up_to();
                    result.push_str(std::str::from_utf8(&self.carry[cursor..end]).expect("valid prefix"));
                    cursor = end;
                    if let Some(n) = error.error_len() {
                        result.push('\u{fffd}');
                        lossy = true;
                        cursor += n;
                    } else if eof {
                        result.push('\u{fffd}');
                        lossy = true;
                        cursor = self.carry.len();
                    } else {
                        break;
                    }
                }
            }
        }
        self.carry.drain(..cursor);
        if result.contains('\0') {
            result = result.replace('\0', "\u{fffd}");
            lossy = true;
        }
        (result, lossy)
    }
}

pub(super) async fn execute(
    id: &str,
    cancel: &mut watch::Receiver<bool>,
    seconds: u64,
    work_dir: &Path,
    output: &DeveloperOutput,
) -> Result<Outcome> {
    if *cancel.borrow() {
        return Ok((None, String::new(), String::new(), false, Termination::Cancelled));
    }
    let mut child = podman()
        .args(["start", "--attach", id])
        .current_dir(work_dir)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    let mut stdout = child.stdout.take().ok_or(Error::Transport)?;
    let mut stderr = child.stderr.take().ok_or(Error::Transport)?;
    let mut buffers = [[0u8; 1024]; 2];
    let [out_buf, err_buf] = &mut buffers;
    let mut streams = [Stream::default(), Stream::default()];
    let mut eof = [false; 2];
    let mut exited = false;
    let mut raw = 0usize;
    let mut remaining = output.limit as usize;
    let mut truncated = false;
    let deadline = Instant::now() + Duration::from_secs(seconds + 8);
    let reason = loop {
        if exited && eof[0] && eof[1] {
            break None;
        }
        enum Event {
            Stop,
            Deadline,
            Exit(std::io::Result<std::process::ExitStatus>),
            Data(usize, std::io::Result<usize>),
        }
        let event = tokio::select! {
            biased;
            _ = cancel.changed() => Event::Stop,
            _ = sleep_until(deadline) => Event::Deadline,
            status = child.wait(), if !exited => Event::Exit(status),
            n = stdout.read(out_buf), if !eof[0] => Event::Data(0, n),
            n = stderr.read(err_buf), if !eof[1] => Event::Data(1, n),
        };
        let (index, n) = match event {
            Event::Stop => break Some(Termination::Cancelled),
            Event::Deadline => break Some(Termination::Deadline),
            Event::Exit(status) => {
                status?;
                exited = true;
                continue;
            }
            Event::Data(index, n) => (index, n?),
        };
        raw += n;
        if raw > OUTPUT_BUDGET * 2 {
            truncated = true;
            break Some(Termination::OutputLimit);
        }
        eof[index] = n == 0;
        let bytes = if index == 0 { &out_buf[..n] } else { &err_buf[..n] };
        let (decoded, lossy) = streams[index].decode(bytes, eof[index]);
        let keep = decoded.floor_char_boundary(remaining.min(decoded.len()));
        // Once the combined prefix budget is exhausted, never resume capture
        // after dropping part of a stream.
        truncated |= lossy || keep < decoded.len();
        if keep != 0 {
            let stream = &mut streams[index];
            let data = &decoded[..keep];
            output
                .journal
                .append_executable_output(
                    output.job,
                    &output.proof,
                    index == 1,
                    stream.data.len() as u32,
                    data,
                    output.limit,
                )
                .await?;
            stream.data.push_str(data);
            remaining -= keep;
        }
        if keep < decoded.len() {
            remaining = 0;
        }
    };
    let (exit, termination) = if let Some(reason) = reason {
        let _ = child.kill().await;
        // An incomplete codepoint on interrupted streams is not published.
        truncated |= streams.iter().any(|s| !s.carry.is_empty());
        (None, reason)
    } else {
        let bytes = bounded_command(podman().args(["container", "inspect", "--format",
            r#"{"running":{{json .State.Running}},"exit":{{json .State.ExitCode}},"oom":{{json .State.OOMKilled}},"status":{{json .State.Status}}}"#, id]), 4096).await?;
        #[derive(serde::Deserialize)]
        struct State {
            running: bool,
            exit: i32,
            oom: bool,
            status: String,
        }
        let state: State = serde_json::from_slice(&bytes).map_err(|_| Error::Isolation)?;
        if state.running || state.status != "exited" || state.exit > 255 {
            return Err(Error::Isolation);
        }
        (
            (state.exit >= 0).then_some(state.exit),
            if state.oom {
                Termination::OomKilled
            } else if state.exit < 0 {
                Termination::RuntimeStopped
            } else {
                Termination::Exited
            },
        )
    };
    let [out, err] = streams;
    Ok((exit, out.data, err.data, truncated, termination))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decoder_preserves_split_unicode_and_replaces_invalid_bytes() {
        let mut stream = Stream::default();
        assert_eq!(stream.decode(&[0xe2, 0x82], false), (String::new(), false));
        assert_eq!(stream.decode(&[0xac, b'!', 0], false), ("€!�".into(), true));
        assert_eq!(stream.decode(&[0xff, 0xe2], false), ("�".into(), true));
        assert_eq!(stream.decode(&[], true), ("�".into(), true));
    }
}
