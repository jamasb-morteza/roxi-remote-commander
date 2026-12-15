//! Typed local mutation contract. Not connected to the read worker or network.
use super::{DirectoryReceipt, EditReceipt, Workspace, directory, staging::StageEvent};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

const MAX_FILE: usize = 1024 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchEditSpec {
    pub path: String,
    pub expected_revision: String,
    pub old_text: String,
    pub new_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_replacements: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchEditReceipt {
    pub edits: Vec<EditReceipt>,
    pub count: usize,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Mutation {
    CreateDirectory {
        path: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        recursive: Option<bool>,
    },
    Move {
        path: String,
        destination: String,
    },
    WriteFile {
        path: String,
        expected_revision: Option<String>,
        content: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mode: Option<String>,
    },
    EditFile {
        path: String,
        expected_revision: String,
        old_text: String,
        new_text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_replacements: Option<u32>,
    },
    ApplyBatchEdits {
        edits: Vec<BatchEditSpec>,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum MutationReceipt {
    File(EditReceipt),
    Directory(DirectoryReceipt),
    Batch(BatchEditReceipt),
}
impl Mutation {
    pub(crate) fn path(&self) -> &str {
        match self {
            Self::WriteFile { path, .. }
            | Self::EditFile { path, .. }
            | Self::CreateDirectory { path, .. }
            | Self::Move { path, .. } => path,
            Self::ApplyBatchEdits { edits } => edits.first().map(|e| e.path.as_str()).unwrap_or(""),
        }
    }
    pub(crate) fn validate_paths(&self) -> Result<()> {
        if let Self::ApplyBatchEdits { edits } = self {
            if edits.is_empty() || edits.len() > 16 {
                return Err(Error::Invalid);
            }
            for e in edits {
                if !directory::valid_path(&e.path) {
                    return Err(Error::Invalid);
                }
            }
            return Ok(());
        }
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
            Self::WriteFile { path, .. } | Self::EditFile { path, .. } | Self::CreateDirectory { path, .. } => {
                *path = leaf
            }
            Self::Move { path, destination } => {
                *path = leaf;
                *destination = destination.rsplit('/').next().unwrap().into();
            }
            Self::ApplyBatchEdits { .. } => {}
        }
        self
    }

    /// Retain the existing file-only local API and wire receipt shape.
    pub fn apply_local(&self, workspace: &Workspace) -> Result<EditReceipt> {
        if matches!(
            self,
            Self::CreateDirectory { .. } | Self::Move { .. } | Self::ApplyBatchEdits { .. }
        ) {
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
                mode,
            } => match mode.as_deref() {
                None | Some("rewrite") => workspace
                    .edit_guarded(path, expected_revision.as_deref(), content, gate)
                    .map(MutationReceipt::File),
                Some("append") => {
                    let expected = expected_revision.as_deref().ok_or(Error::Invalid)?;
                    workspace
                        .append_guarded(path, expected, content, gate)
                        .map(MutationReceipt::File)
                }
                Some(_) => Err(Error::Invalid),
            },
            Self::EditFile {
                path,
                expected_revision,
                old_text,
                new_text,
                expected_replacements,
            } => workspace
                .replace_text_guarded(
                    path,
                    expected_revision,
                    old_text,
                    new_text,
                    *expected_replacements,
                    gate,
                )
                .map(MutationReceipt::File),
            Self::ApplyBatchEdits { edits } => workspace
                .apply_batch_edits_guarded(edits, gate)
                .map(MutationReceipt::Batch),
            Self::CreateDirectory { path, recursive } => {
                if recursive.unwrap_or(false) {
                    workspace
                        .create_directory_recursive_guarded(path, || gate(StageEvent::Authorize))
                        .map(MutationReceipt::Directory)
                } else {
                    workspace
                        .create_directory_guarded(path, || gate(StageEvent::Authorize))
                        .map(MutationReceipt::Directory)
                }
            }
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
                Mutation::CreateDirectory { path: expected, .. },
                Mutation::CreateDirectory { path: target, .. },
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
        self.replace_text_guarded(path, expected, old, new, None, |_| Ok(()))
    }
    /// Replace an exact number of literal occurrences (`expected_replacements`, default 1)
    /// in the expected file revision.
    pub fn replace_text_n_local(
        &self,
        path: &str,
        expected: &str,
        old: &str,
        new: &str,
        expected_replacements: Option<u32>,
    ) -> Result<EditReceipt> {
        self.replace_text_guarded(path, expected, old, new, expected_replacements, |_| Ok(()))
    }
    fn replace_text_guarded(
        &self,
        path: &str,
        expected: &str,
        old: &str,
        new: &str,
        expected_replacements: Option<u32>,
        gate: impl FnMut(StageEvent<'_>) -> Result<()>,
    ) -> Result<EditReceipt> {
        if old.is_empty() || old == new || old.len() > MAX_FILE || new.len() > MAX_FILE {
            return Err(Error::Invalid);
        }
        let expected_count = match expected_replacements {
            None => 1usize,
            Some(n) if (1..=100).contains(&n) => n as usize,
            Some(_) => return Err(Error::Invalid),
        };
        let page = self.read(path)?;
        if page.revision != expected {
            return Err(Error::Conflict);
        }
        if expected_count == 1 {
            let at = page.content.find(old).ok_or(Error::Conflict)?;
            let next = at + old.chars().next().ok_or(Error::Invalid)?.len_utf8();
            // Reject even overlapping matches, not just match_indices' disjoint ones.
            if page.content[next..].contains(old) {
                return Err(Error::Conflict);
            }
            let length = page
                .bytes
                .checked_sub(old.len())
                .and_then(|v| v.checked_add(new.len()))
                .ok_or(Error::Capacity)?;
            if length > MAX_FILE {
                return Err(Error::Capacity);
            }
            let mut content = String::with_capacity(length);
            content.push_str(&page.content[..at]);
            content.push_str(new);
            content.push_str(&page.content[at + old.len()..]);
            return self.edit_guarded(path, Some(expected), &content, gate);
        }
        let matches: Vec<usize> = page.content.match_indices(old).map(|(at, _)| at).collect();
        if matches.len() != expected_count {
            return Err(Error::Conflict);
        }
        let removed = old.len().checked_mul(expected_count).ok_or(Error::Capacity)?;
        let added = new.len().checked_mul(expected_count).ok_or(Error::Capacity)?;
        let length = page
            .bytes
            .checked_sub(removed)
            .and_then(|v| v.checked_add(added))
            .ok_or(Error::Capacity)?;
        if length > MAX_FILE {
            return Err(Error::Capacity);
        }
        let mut content = String::with_capacity(length);
        let mut cursor = 0usize;
        for at in matches {
            content.push_str(&page.content[cursor..at]);
            content.push_str(new);
            cursor = at + old.len();
        }
        content.push_str(&page.content[cursor..]);
        self.edit_guarded(path, Some(expected), &content, gate)
    }

    /// Pre-validate all edits and file revisions in memory, then atomically write
    /// each affected file. If any edit fails validation, revision check, or match
    /// count check, no file on disk is modified.
    pub fn apply_batch_edits_local(&self, edits: &[BatchEditSpec]) -> Result<BatchEditReceipt> {
        self.apply_batch_edits_guarded(edits, |_| Ok(()))
    }

    pub(crate) fn apply_batch_edits_guarded(
        &self,
        edits: &[BatchEditSpec],
        mut gate: impl FnMut(StageEvent<'_>) -> Result<()>,
    ) -> Result<BatchEditReceipt> {
        if edits.is_empty() || edits.len() > 16 {
            return Err(Error::Invalid);
        }
        // Preserve insertion order for deterministic atomic commit
        let mut order: Vec<String> = Vec::new();
        let mut states: std::collections::HashMap<String, (String, String)> = std::collections::HashMap::new();
        for spec in edits {
            if !directory::valid_path(&spec.path)
                || spec.old_text.is_empty()
                || spec.old_text == spec.new_text
                || spec.old_text.len() > MAX_FILE
                || spec.new_text.len() > MAX_FILE
                || spec.expected_revision.len() != 64
                || !spec
                    .expected_revision
                    .bytes()
                    .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
            {
                return Err(Error::Invalid);
            }
            let expected_count = match spec.expected_replacements {
                None => 1usize,
                Some(n) if (1..=100).contains(&n) => n as usize,
                Some(_) => return Err(Error::Invalid),
            };
            if let Some((initial_rev, _)) = states.get(&spec.path) {
                if *initial_rev != spec.expected_revision {
                    return Err(Error::Conflict);
                }
            } else {
                let page = self.read(&spec.path)?;
                if page.revision != spec.expected_revision {
                    return Err(Error::Conflict);
                }
                order.push(spec.path.clone());
                states.insert(spec.path.clone(), (page.revision, page.content));
            }
            let (_, current_content) = states.get_mut(&spec.path).ok_or(Error::Invalid)?;
            let updated = apply_exact_replacement(current_content, &spec.old_text, &spec.new_text, expected_count)?;
            *current_content = updated;
        }
        let mut receipts = Vec::with_capacity(order.len());
        for path in order {
            let (initial_rev, final_content) = states.remove(&path).ok_or(Error::Invalid)?;
            let receipt = self.edit_guarded(&path, Some(&initial_rev), &final_content, &mut gate)?;
            receipts.push(receipt);
        }
        Ok(BatchEditReceipt {
            edits: receipts,
            count: edits.len(),
        })
    }
}

fn apply_exact_replacement(content: &str, old: &str, new: &str, expected_count: usize) -> Result<String> {
    if expected_count == 1 {
        let at = content.find(old).ok_or(Error::Conflict)?;
        let next = at + old.chars().next().ok_or(Error::Invalid)?.len_utf8();
        if content[next..].contains(old) {
            return Err(Error::Conflict);
        }
        let length = content
            .len()
            .checked_sub(old.len())
            .and_then(|v| v.checked_add(new.len()))
            .ok_or(Error::Capacity)?;
        if length > MAX_FILE {
            return Err(Error::Capacity);
        }
        let mut out = String::with_capacity(length);
        out.push_str(&content[..at]);
        out.push_str(new);
        out.push_str(&content[at + old.len()..]);
        return Ok(out);
    }
    let matches: Vec<usize> = content.match_indices(old).map(|(at, _)| at).collect();
    if matches.len() != expected_count {
        return Err(Error::Conflict);
    }
    let removed = old.len().checked_mul(expected_count).ok_or(Error::Capacity)?;
    let added = new.len().checked_mul(expected_count).ok_or(Error::Capacity)?;
    let length = content
        .len()
        .checked_sub(removed)
        .and_then(|v| v.checked_add(added))
        .ok_or(Error::Capacity)?;
    if length > MAX_FILE {
        return Err(Error::Capacity);
    }
    let mut out = String::with_capacity(length);
    let mut cursor = 0usize;
    for at in matches {
        out.push_str(&content[cursor..at]);
        out.push_str(new);
        cursor = at + old.len();
    }
    out.push_str(&content[cursor..]);
    Ok(out)
}
