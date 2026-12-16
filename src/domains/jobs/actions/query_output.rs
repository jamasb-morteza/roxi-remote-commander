//! Hub-side structured query and filtering over durable job outputs (`query_output`).
//! Uses `job_id` as the durable output handle so models can summarize, slice, or
//! grep large receipts/observed outputs without transferring raw logs into context.
use super::get_project_job;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct QueryMatch {
    pub stream: &'static str,
    pub line: usize,
    pub text: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub context_before: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub context_after: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct OutputQueryResult {
    pub job_id: String,
    pub state: String,
    pub mode: String,
    pub total_lines: usize,
    pub total_bytes: usize,
    pub error_lines: usize,
    pub warn_lines: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tail: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matches: Option<Vec<QueryMatch>>,
    pub has_more: bool,
}

#[derive(Debug, Clone)]
pub struct QueryParams {
    pub stream: String,
    pub mode: String,
    pub pattern: Option<String>,
    pub ignore_case: bool,
    pub context_lines: usize,
    pub max_matches: usize,
    pub offset: usize,
    pub start_line: Option<i64>,
    pub line_count: Option<usize>,
}

fn clip_line(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_owned();
    }
    let mut end = max;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_owned()
}

pub async fn execute(
    actor: u64,
    org: &str,
    project: &str,
    job_id: &str,
    can_read_process: bool,
    params: QueryParams,
) -> laravel::Result<OutputQueryResult> {
    laravel::abort_unless(
        matches!(params.stream.as_str(), "stdout" | "stderr" | "both")
            && matches!(params.mode.as_str(), "summary" | "search" | "slice")
            && params.context_lines <= 10
            && (1..=100).contains(&params.max_matches)
            && params.offset <= 10_000
            && params.line_count.is_none_or(|n| (1..=200).contains(&n)),
        422,
    )?;
    if params.mode == "search" {
        let pat = params.pattern.as_deref().unwrap_or("");
        laravel::abort_unless(
            !pat.is_empty() && pat.len() <= 256 && !pat.chars().any(char::is_control),
            422,
        )?;
    }

    let page = get_project_job::mcp_result(actor, org, project, job_id, can_read_process).await?;
    let state = page.status.state.clone();
    let (stdout, stderr) = if let Some(receipt) = page.receipt {
        (receipt.stdout, receipt.stderr)
    } else {
        (page.status.observed_stdout, page.status.observed_stderr)
    };

    let mut tagged: Vec<(&'static str, usize, &str)> = Vec::new();
    let mut total_bytes = 0usize;
    if matches!(params.stream.as_str(), "stdout" | "both") {
        total_bytes += stdout.len();
        for (i, line) in stdout.lines().enumerate() {
            tagged.push(("stdout", i + 1, line));
        }
    }
    if matches!(params.stream.as_str(), "stderr" | "both") {
        total_bytes += stderr.len();
        for (i, line) in stderr.lines().enumerate() {
            tagged.push(("stderr", i + 1, line));
        }
    }

    let total_lines = tagged.len();
    let mut error_lines = 0usize;
    let mut warn_lines = 0usize;
    for (_, _, line) in &tagged {
        let lower = line.to_ascii_lowercase();
        if lower.contains("error") || lower.contains("panic") || lower.contains("failed") || lower.contains("fatal") {
            error_lines += 1;
        } else if lower.contains("warn") {
            warn_lines += 1;
        }
    }

    match params.mode.as_str() {
        "summary" => {
            let head_n = params.line_count.unwrap_or(10).min(50);
            let tail_n = params.line_count.unwrap_or(20).min(50);
            let head: Vec<String> = tagged
                .iter()
                .take(head_n)
                .map(|(s, ln, t)| format!("[{s}:{ln}] {}", clip_line(t, 400)))
                .collect();
            let tail_start = total_lines.saturating_sub(tail_n);
            let tail: Vec<String> = tagged
                .iter()
                .skip(tail_start)
                .map(|(s, ln, t)| format!("[{s}:{ln}] {}", clip_line(t, 400)))
                .collect();
            Ok(OutputQueryResult {
                job_id: job_id.to_owned(),
                state,
                mode: "summary".into(),
                total_lines,
                total_bytes,
                error_lines,
                warn_lines,
                head: Some(head),
                tail: Some(tail),
                lines: None,
                matches: None,
                has_more: total_lines > head_n + tail_n,
            })
        }
        "slice" => {
            let count = params.line_count.unwrap_or(50);
            let (start, end) = match params.start_line {
                Some(neg) if neg < 0 => {
                    let tail_len = neg.unsigned_abs() as usize;
                    (total_lines.saturating_sub(tail_len), total_lines)
                }
                _ => {
                    let s = (params.start_line.unwrap_or(0).max(0) as usize).min(total_lines);
                    let e = s.saturating_add(count).min(total_lines);
                    (s, e)
                }
            };
            let lines: Vec<String> = tagged[start..end]
                .iter()
                .map(|(s, ln, t)| format!("[{s}:{ln}] {}", clip_line(t, 600)))
                .collect();
            Ok(OutputQueryResult {
                job_id: job_id.to_owned(),
                state,
                mode: "slice".into(),
                total_lines,
                total_bytes,
                error_lines,
                warn_lines,
                head: None,
                tail: None,
                lines: Some(lines),
                matches: None,
                has_more: end < total_lines,
            })
        }
        _ => {
            let pat = params.pattern.as_deref().unwrap_or("");
            let terms: Vec<String> = pat
                .split('|')
                .filter(|s| !s.is_empty())
                .map(|s| {
                    if params.ignore_case {
                        s.to_lowercase()
                    } else {
                        s.to_owned()
                    }
                })
                .collect();
            let mut matches = Vec::new();
            let mut skipped = 0usize;
            let mut has_more = false;
            for (idx, &(stream, line_no, text)) in tagged.iter().enumerate() {
                let hit = if params.ignore_case {
                    let lower = text.to_lowercase();
                    terms.iter().any(|t| lower.contains(t))
                } else {
                    terms.iter().any(|t| text.contains(t))
                };
                if !hit {
                    continue;
                }
                if skipped < params.offset {
                    skipped += 1;
                    continue;
                }
                if matches.len() >= params.max_matches {
                    has_more = true;
                    break;
                }
                let before_start = idx.saturating_sub(params.context_lines);
                let after_end = (idx + 1 + params.context_lines).min(total_lines);
                let context_before = tagged[before_start..idx]
                    .iter()
                    .map(|(_, _, t)| clip_line(t, 400))
                    .collect();
                let context_after = tagged[idx + 1..after_end]
                    .iter()
                    .map(|(_, _, t)| clip_line(t, 400))
                    .collect();
                matches.push(QueryMatch {
                    stream,
                    line: line_no,
                    text: clip_line(text, 600),
                    context_before,
                    context_after,
                });
            }
            Ok(OutputQueryResult {
                job_id: job_id.to_owned(),
                state,
                mode: "search".into(),
                total_lines,
                total_bytes,
                error_lines,
                warn_lines,
                head: None,
                tail: None,
                lines: None,
                matches: Some(matches),
                has_more,
            })
        }
    }
}
