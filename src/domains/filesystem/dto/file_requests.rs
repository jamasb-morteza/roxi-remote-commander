//! Compatibility input shapes only; runtime path confinement is a separate policy.
use crate::domains::shared::dto::identifiers::OutputCursor;
use serde::Deserialize;
use std::num::NonZeroU32;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadFileRequest {
    pub path: String,
    #[serde(rename = "isUrl", default)]
    pub is_url: bool,
    pub offset: Option<i64>,
    pub cursor: Option<OutputCursor>,
    pub length: Option<NonZeroU32>,
}

#[derive(Deserialize, Default, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum WriteMode {
    #[default]
    Rewrite,
    Append,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WriteFileRequest {
    pub path: String,
    pub content: String,
    #[serde(default)]
    pub mode: WriteMode,
    pub expected_revision: Option<String>,
}

fn validate_path_shape(path: &str) -> Result<(), &'static str> {
    if path.trim().is_empty() || path.contains('\0') {
        return Err("path is blank or invalid");
    }
    Ok(())
}

impl ReadFileRequest {
    pub fn validate_shape(&self) -> Result<(), &'static str> {
        if self.offset.is_some() && self.cursor.is_some() {
            return Err("offset and cursor are mutually exclusive");
        }
        validate_path_shape(&self.path)?;
        if self.is_url {
            return Err("URL reads are not supported in the initial contract");
        }
        if self.length.is_some_and(|length| length.get() > 1000) {
            return Err("length exceeds 1000 lines");
        }
        Ok(())
    }
}

impl WriteFileRequest {
    pub fn validate_shape(&self) -> Result<(), &'static str> {
        validate_path_shape(&self.path)?;
        if self.content.len() > 1_048_576 {
            return Err("content exceeds 1 MiB");
        }
        Ok(())
    }
}
