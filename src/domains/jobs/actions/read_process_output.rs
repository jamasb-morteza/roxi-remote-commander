use super::get_project_job;
use serde::{Deserialize, Serialize};

const MAX_PAGE: usize = 4096;
const MAX_OUTPUT: usize = 32768;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stream {
    Stdout,
    Stderr,
}

#[derive(Serialize)]
pub struct OutputPage {
    pub state: String,
    pub available: bool,
    pub data: Option<String>,
    pub next_cursor: Option<usize>,
    pub eof: bool,
    pub truncated: bool,
}

/// Project only a durable, actor-scoped Process receipt, never live buffers or a host stream.
pub async fn execute(
    actor: u64,
    org: &str,
    project: &str,
    id: &str,
    stream: Stream,
    cursor: usize,
    max_bytes: usize,
) -> laravel::Result<OutputPage> {
    laravel::abort_unless(laravel::config().app.env.as_str() == "testing", 404)?;
    laravel::abort_unless((4..=MAX_PAGE).contains(&max_bytes) && cursor <= MAX_OUTPUT, 422)?;
    let result = get_project_job::process_result(actor, org, project, id).await?;
    let state = result.status.state;
    let Some(receipt) = result.receipt else {
        laravel::abort_unless(cursor == 0, 422)?;
        return Ok(OutputPage {
            eof: matches!(state.as_str(), "cancelled" | "unknown"),
            state,
            available: false,
            data: None,
            next_cursor: None,
            truncated: false,
        });
    };
    let output = match stream {
        Stream::Stdout => receipt.stdout,
        Stream::Stderr => receipt.stderr,
    };
    laravel::abort_unless(output.len() <= MAX_OUTPUT, 500)?;
    laravel::abort_unless(output.is_char_boundary(cursor), 422)?;
    let end = output.floor_char_boundary((cursor + max_bytes).min(output.len()));
    let eof = end == output.len();
    Ok(OutputPage {
        state,
        available: true,
        data: Some(output[cursor..end].to_owned()),
        next_cursor: (!eof).then_some(end),
        eof,
        truncated: receipt.truncated,
    })
}
