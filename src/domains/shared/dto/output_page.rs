use super::identifiers::OutputCursor;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OutputStream {
    Stdout,
    Stderr,
    Pty,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputLine {
    pub sequence: u64,
    pub stream: OutputStream,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OutputPage {
    pub lines: Vec<OutputLine>,
    pub next_cursor: Option<OutputCursor>,
    pub has_more: bool,
    pub truncated: bool,
}

impl OutputPage {
    pub fn validate_shape(&self) -> Result<(), &'static str> {
        if self.lines.len() > 1000 {
            return Err("too many output lines");
        }
        if self.has_more && self.next_cursor.is_none() {
            return Err("continuation cursor required");
        }
        if self.lines.windows(2).any(|pair| pair[0].sequence >= pair[1].sequence) {
            return Err("output sequence must be strictly increasing");
        }
        if self
            .lines
            .iter()
            .any(|line| line.text.len() > 65_536 || line.sequence > 9_007_199_254_740_991)
        {
            return Err("output line exceeds contract limit");
        }
        Ok(())
    }
}
