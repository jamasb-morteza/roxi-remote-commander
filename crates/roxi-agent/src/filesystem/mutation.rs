//! Typed local mutation contract. Not connected to the read worker or network.
use super::{DirectoryReceipt, EditReceipt, Workspace, directory, staging::StageEvent};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

const MAX_FILE: usize = 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Mutation {
    CreateDirectory {
        path: String,
    },
    Move {
        path: String,
        destination: String,
    },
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

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum MutationReceipt {
    File(EditReceipt),
    Directory(DirectoryReceipt),
}
impl Mutation {
    pub(crate) fn path(&self) -> &str {
        match self {
            Self::WriteFile { path, .. }
            | Self::EditFile { path, .. }
            | Self::CreateDirectory { path }
            | Self::Move { path, .. } => path,
        }
    }
    pub(crate) fn validate_paths(&self) -> Result<()> {
        if !directory::valid_path(self.path()) {
            return Err(Error::Invalid);
        }
        if let Self::Move { path, destination } = self {
            if !directory::valid_move(path, destination) {
                return Err(Error::Invalid);
            }
        }
        Ok(())
    }
    pub(crate) fn with_leaf(mut self, leaf: String) -> Self {
        match &mut self {
            Self::WriteFile { path, .. } | Self::EditFile { path, .. } | Self::CreateDirectory { path } => *path = leaf,
            Self::Move { path, destination } => {
                *path = leaf;
                *destination = destination.rsplit('/').next().unwrap().into();
            }
        }
        self
    }

    /// Retain the existing file-only local API and wire receipt shape.
    pub fn apply_local(&self, workspace: &Workspace) -> Result<EditReceipt> {
        if matches!(self, Self::CreateDirectory { .. } | Self::Move { .. }) {
            return Err(Error::Invalid);
        }
        match self.apply_guarded(workspace, None, |_| Ok(()))? {
            MutationReceipt::File(receipt) => Ok(receipt),
            _ => Err(Error::Invalid),
        }
    }

    pub(crate) fn apply_guarded(
        &self,
        workspace: &Workspace,
        destination_parent: Option<&Workspace>,
        mut gate: impl FnMut(StageEvent<'_>) -> Result<()>,
    ) -> Result<MutationReceipt> {
        if destination_parent.is_some() {
            if !matches!(self,Self::Move{path,destination} if directory::valid_path(path)&&directory::valid_path(destination)&&!path.contains('/')&&!destination.contains('/'))
            {
                return Err(Error::Invalid);
            }
        } else {
            self.validate_paths()?;
        }
        match self {
            Self::WriteFile {
                path,
                expected_revision,
                content,
            } => workspace
                .edit_guarded(path, expected_revision.as_deref(), content, gate)
                .map(MutationReceipt::File),
            Self::EditFile {
                path,
                expected_revision,
                old_text,
                new_text,
            } => workspace
                .replace_text_guarded(path, expected_revision, old_text, new_text, gate)
                .map(MutationReceipt::File),
            Self::CreateDirectory { path } => workspace
                .create_directory_guarded(path, || gate(StageEvent::Authorize))
                .map(MutationReceipt::Directory),
            Self::Move { path, destination } => workspace
                .move_guarded(destination_parent, path, destination, || gate(StageEvent::Authorize))
                .map(MutationReceipt::Directory),
        }
    }
}
impl MutationReceipt {
    /// Match exact operation-specific worker output, then restore full
    /// workspace-relative paths for the durable Hub receipt.
    pub(crate) fn bind_paths(&mut self, leaf: &Mutation, full: &Mutation) -> Result<()> {
        match (self, leaf, full) {
            (
                Self::File(r),
                Mutation::WriteFile { path, .. } | Mutation::EditFile { path, .. },
                Mutation::WriteFile { path: target, .. } | Mutation::EditFile { path: target, .. },
            ) if r.path == *path
                && r.bytes <= MAX_FILE
                && r.revision.len() == 64
                && r.revision
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')) =>
            {
                r.path = target.clone();
                Ok(())
            }
            (
                Self::Directory(DirectoryReceipt::Created { path }),
                Mutation::CreateDirectory { path: expected },
                Mutation::CreateDirectory { path: target },
            ) if path == expected => {
                *path = target.clone();
                Ok(())
            }
            (
                Self::Directory(DirectoryReceipt::Moved { path, destination, .. }),
                Mutation::Move {
                    path: expected,
                    destination: dest,
                },
                Mutation::Move {
                    path: target,
                    destination: full_dest,
                },
            ) if path == expected && destination == dest => {
                *path = target.clone();
                *destination = full_dest.clone();
                Ok(())
            }
            _ => Err(Error::Isolation),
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
