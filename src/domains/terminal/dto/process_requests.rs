//! Compatibility input shapes only. These DTOs grant no execution authority.
use crate::domains::shared::dto::identifiers::{OutputCursor, ProcessHandle};
use serde::Deserialize;
use std::num::NonZeroU32;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StartProcessRequest {
    pub command: String,
    pub timeout_ms: Option<u64>,
    pub shell: Option<String>,
    pub verbose_timing: Option<bool>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadProcessOutputRequest {
    pub pid: Option<NonZeroU32>,
    pub process_handle: Option<ProcessHandle>,
    pub cursor: Option<OutputCursor>,
    pub offset: Option<i64>,
    pub length: Option<NonZeroU32>,
    pub timeout_ms: Option<u64>,
    pub verbose_timing: Option<bool>,
}

impl StartProcessRequest {
    pub fn wait_ms(&self) -> u64 {
        self.timeout_ms.unwrap_or(3000).min(3000)
    }

    pub fn validate_shape(&self) -> Result<(), &'static str> {
        if self.command.trim().is_empty() {
            return Err("command must not be blank");
        }
        if self.command.len() > 65_536 || self.command.contains('\0') {
            return Err("invalid command length or content");
        }
        Ok(())
    }
}

impl ReadProcessOutputRequest {
    pub fn validate_shape(&self) -> Result<(), &'static str> {
        if self.pid.is_some() == self.process_handle.is_some() {
            return Err("exactly one process selector required");
        }
        if self.offset.is_some() && self.cursor.is_some() {
            return Err("offset and cursor are mutually exclusive");
        }
        if self.length.is_some_and(|length| length.get() > 1000) {
            return Err("length exceeds 1000 lines");
        }
        Ok(())
    }
}
