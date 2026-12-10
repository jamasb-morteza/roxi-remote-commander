//! Typed local mutation contract. Not connected to the read worker or network.
use super::{EditReceipt, Workspace, staging::StageEvent};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

const MAX_FILE: usize = 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Mutation {
    WriteFile {
        path: String,
        expected_revision: Option<String>,
        content: String,
    },
    EditFile {
        path: String,
        expected_revision: String,
        old_text: String,
        new_text: String,
    },
}

impl Mutation {
    pub(crate) fn path(&self) -> &str {
        match self {
            Self::WriteFile { path, .. } | Self::EditFile { path, .. } => path,
        }
    }
    pub(crate) fn with_leaf(mut self, leaf: String) -> Self {
        match &mut self {
            Self::WriteFile { path, .. } | Self::EditFile { path, .. } => *path = leaf,
        }
        self
    }

    pub fn apply_local(&self, workspace: &Workspace) -> Result<EditReceipt> {
        self.apply_guarded(workspace, |_| Ok(()))
    }

    pub(crate) fn apply_guarded(
        &self,
        workspace: &Workspace,
        gate: impl FnMut(StageEvent<'_>) -> Result<()>,
    ) -> Result<EditReceipt> {
        match self {
            Self::WriteFile {
                path,
                expected_revision,
                content,
            } => workspace.edit_guarded(path, expected_revision.as_deref(), content, gate),
            Self::EditFile {
                path,
                expected_revision,
                old_text,
                new_text,
            } => workspace.replace_text_guarded(path, expected_revision, old_text, new_text, gate),
        }
    }
}

impl Workspace {
    /// Replace exactly one literal occurrence in the expected file revision.
    /// The final edit_local CAS rechecks the revision under its directory lock.
    pub fn replace_text_local(&self, path: &str, expected: &str, old: &str, new: &str) -> Result<EditReceipt> {
        self.replace_text_guarded(path, expected, old, new, |_| Ok(()))
    }
    fn replace_text_guarded(
        &self,
        path: &str,
        expected: &str,
        old: &str,
        new: &str,
        gate: impl FnMut(StageEvent<'_>) -> Result<()>,
    ) -> Result<EditReceipt> {
        if old.is_empty() || old == new || old.len() > MAX_FILE || new.len() > MAX_FILE {
            return Err(Error::Invalid);
        }
        let page = self.read(path)?;
        if page.revision != expected {
            return Err(Error::Conflict);
        }
        let at = page.content.find(old).ok_or(Error::Conflict)?;
        let next = at + old.chars().next().ok_or(Error::Invalid)?.len_utf8();
        // Reject even overlapping matches, not just match_indices' disjoint ones.
        if page.content[next..].contains(old) {
            return Err(Error::Conflict);
        }
        let length = page.bytes - old.len() + new.len();
        if length > MAX_FILE {
            return Err(Error::Capacity);
        }
        let mut content = String::with_capacity(length);
        content.push_str(&page.content[..at]);
        content.push_str(new);
        content.push_str(&page.content[at + old.len()..]);
        self.edit_guarded(path, Some(expected), &content, gate)
    }
}
