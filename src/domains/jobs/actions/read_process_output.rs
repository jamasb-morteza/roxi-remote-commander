use super::get_project_job;
use crate::domains::jobs::dto::process::{PROBE_STDERR, PROBE_STDOUT};
use serde::{Deserialize, Serialize};

const MAX_PAGE: usize = 16_384;
const MAX_OUTPUT: usize = crate::domains::jobs::dto::process::OWNER_SHELL_MAX_OUTPUT_BYTES as usize;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Serialize)]
pub struct OutputPage {
    pub state: String,
    /// A prefix observed before verified exit is never a terminal receipt.
    pub source: Option<&'static str>,
    pub available: bool,
    pub data: Option<String>,
    pub next_cursor: Option<usize>,
    pub eof: bool,
    pub truncated: bool,
}

/// Stable cursor over the durable observed prefix or verified terminal receipt.
pub async fn execute(
    actor: u64,
    org: &str,
    project: &str,
    id: &str,
    stream: Stream,
    cursor: usize,
    max_bytes: usize,
) -> laravel::Result<OutputPage> {
    laravel::abort_unless(crate::config::alpha_web::operations_enabled(), 404)?;
    laravel::abort_unless((4..=MAX_PAGE).contains(&max_bytes) && cursor <= MAX_OUTPUT, 422)?;
    let result = get_project_job::process_result(actor, org, project, id).await?;
    let state = result.status.state;
    let terminal = matches!(state.as_str(), "succeeded" | "failed" | "cancelled" | "unknown");
    let observed = result.status.observed_stdout;
    let limit = result.status.process_output_limit as usize;
    let observed_err = result.status.observed_stderr;
    let dual = result.status.dual_stream;
    let stdout_limit = limit.min(PROBE_STDOUT.len());
    let stderr_limit = limit.saturating_sub(stdout_limit).min(PROBE_STDERR.len());
    let (output, source, truncated) = match (stream, result.receipt) {
        (Stream::Stdout, Some(receipt)) if result.status.executable => (receipt.stdout, "receipt", receipt.truncated),
        (Stream::Stderr, Some(receipt)) if result.status.executable => (receipt.stderr, "receipt", receipt.truncated),
        (Stream::Stdout, Some(receipt)) if receipt.state == "succeeded" => {
            laravel::abort_unless(receipt.stdout.starts_with(&observed), 500)?;
            (
                receipt.stdout,
                "receipt",
                if dual {
                    stdout_limit < PROBE_STDOUT.len()
                } else {
                    receipt.truncated
                },
            )
        }
        (Stream::Stdout, _) if !observed.is_empty() => {
            let truncated = !result.status.executable
                && !result.status.manifest_check
                && observed.len() == stdout_limit
                && stdout_limit < PROBE_STDOUT.len();
            (observed, "observed", truncated)
        }
        (Stream::Stdout, Some(receipt)) => (receipt.stdout, "receipt", receipt.truncated),
        (Stream::Stderr, Some(receipt)) if receipt.state == "succeeded" => {
            laravel::abort_unless(receipt.stderr.starts_with(&observed_err), 500)?;
            (
                receipt.stderr,
                "receipt",
                if dual {
                    stderr_limit < PROBE_STDERR.len()
                } else {
                    receipt.truncated
                },
            )
        }
        (Stream::Stderr, _) if !observed_err.is_empty() => {
            let truncated = dual && observed_err.len() == stderr_limit && stderr_limit < PROBE_STDERR.len();
            (observed_err, "observed", truncated)
        }
        (Stream::Stderr, Some(receipt)) => (receipt.stderr, "receipt", receipt.truncated),
        _ => {
            laravel::abort_unless(cursor == 0, 422)?;
            return Ok(OutputPage {
                state,
                source: None,
                available: false,
                data: None,
                next_cursor: None,
                eof: terminal,
                truncated: false,
            });
        }
    };
    laravel::abort_unless(output.len() <= MAX_OUTPUT, 500)?;
    laravel::abort_unless(output.is_char_boundary(cursor), 422)?;
    let end = output.floor_char_boundary((cursor + max_bytes).min(output.len()));
    let eof = terminal && end == output.len();
    Ok(OutputPage {
        state,
        source: Some(source),
        available: true,
        data: Some(output[cursor..end].to_owned()),
        next_cursor: (!eof).then_some(end),
        eof,
        truncated,
    })
}
