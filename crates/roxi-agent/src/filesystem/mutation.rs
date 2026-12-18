//! Typed local mutation contract. Not connected to the read worker or network.
use super::{DirectoryReceipt, EditReceipt, Workspace, directory, staging::StageEvent};
use crate::{Error, Result};
use serde::{Deserialize, Serialize};

const MAX_FILE: usize = 1024 * 1024;
const SNIPPET_CONTEXT_LINES: usize = 6;
const MAX_SNIPPET_BYTES: usize = 2048;
const MAX_DIAG_BYTES: usize = 1536;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BatchEditSpec {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_revision: Option<String>,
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
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected_revision: Option<String>,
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

fn valid_rev(r: &str) -> bool {
    r.len() == 64 && r.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn build_edit_snippet(content: &str, edit_start_byte: usize, edit_len: usize) -> String {
    let lines: Vec<&str> = content.lines().collect();
    if lines.is_empty() {
        return String::new();
    }
    let prefix = &content[..edit_start_byte.min(content.len())];
    let start_line_idx = prefix.bytes().filter(|&b| b == b'\n').count();
    let edited_slice = &content[edit_start_byte.min(content.len())..(edit_start_byte + edit_len).min(content.len())];
    let edited_line_span = edited_slice.bytes().filter(|&b| b == b'\n').count();
    let from = start_line_idx.saturating_sub(SNIPPET_CONTEXT_LINES);
    let to = (start_line_idx + edited_line_span + SNIPPET_CONTEXT_LINES + 1).min(lines.len());
    let mut out = String::new();
    for (idx, line) in lines.iter().enumerate().take(to).skip(from) {
        let formatted = format!("{:>4} | {}\n", idx + 1, line);
        if out.len() + formatted.len() > MAX_SNIPPET_BYTES {
            out.push_str("... (truncated)\n");
            break;
        }
        out.push_str(&formatted);
    }
    out
}

fn char_level_diff(actual: &str, expected: &str) -> String {
    let a_chars: Vec<char> = actual.chars().collect();
    let e_chars: Vec<char> = expected.chars().collect();
    let mut prefix = 0usize;
    while prefix < a_chars.len() && prefix < e_chars.len() && a_chars[prefix] == e_chars[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < (a_chars.len() - prefix)
        && suffix < (e_chars.len() - prefix)
        && a_chars[a_chars.len() - 1 - suffix] == e_chars[e_chars.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let pre_start = prefix.saturating_sub(40);
    let pre: String = a_chars[pre_start..prefix].iter().collect();
    let rem: String = a_chars[prefix..a_chars.len() - suffix].iter().collect();
    let add: String = e_chars[prefix..e_chars.len() - suffix].iter().collect();
    let suf_end = (suffix).min(40);
    let suf: String = a_chars[a_chars.len() - suffix..a_chars.len() - suffix + suf_end]
        .iter()
        .collect();
    let diff = format!("{pre}{{-{rem}-}}{{+{add}+}}{suf}");
    truncate_utf8(&diff, 800).to_string()
}

fn diagnose_text_mismatch(path: &str, content: &str, old_text: &str, expected_count: usize) -> String {
    let exact_matches: Vec<usize> = content.match_indices(old_text).map(|(i, _)| i).collect();
    if expected_count == 1 && !exact_matches.is_empty() {
        let first = exact_matches[0];
        let next = first + old_text.chars().next().map(char::len_utf8).unwrap_or(1);
        if content[next..].contains(old_text) {
            let count = exact_matches.len().max(2);
            return format!(
                "multiple occurrences ({count}) of old_text found in {path}, expected 1; include more surrounding context or set expected_replacements={count}"
            );
        }
    }
    if !exact_matches.is_empty() && exact_matches.len() != expected_count {
        return format!(
            "found {} occurrences of old_text in {path}, expected {expected_count}",
            exact_matches.len()
        );
    }

    // No exact match found: locate the closest line window for a character-level diff.
    let file_lines: Vec<&str> = content.lines().collect();
    let old_lines: Vec<&str> = old_text.lines().collect();
    if file_lines.is_empty() || old_lines.is_empty() {
        return format!("old_text not found in {path} (0 matches)");
    }

    let window = old_lines.len().min(file_lines.len());
    let mut best_score = 0usize;
    let mut best_start = 0usize;
    let old_trimmed: Vec<&str> = old_lines.iter().map(|l| l.trim()).collect();

    for start in 0..=file_lines.len().saturating_sub(window) {
        let mut score = 0usize;
        for (offset, target_trim) in old_trimmed.iter().take(window).enumerate() {
            let cand_trim = file_lines[start + offset].trim();
            if target_trim.is_empty() && cand_trim.is_empty() {
                score += 2;
            } else if !target_trim.is_empty() && cand_trim == *target_trim {
                score += 10;
            } else if !target_trim.is_empty() && (cand_trim.contains(target_trim) || target_trim.contains(cand_trim)) {
                score += 6;
            } else if !target_trim.is_empty() && !cand_trim.is_empty() {
                let tc: Vec<char> = target_trim.chars().collect();
                let cc: Vec<char> = cand_trim.chars().collect();
                let mut pre = 0usize;
                while pre < tc.len() && pre < cc.len() && tc[pre] == cc[pre] {
                    pre += 1;
                }
                let mut suf = 0usize;
                while suf < (tc.len() - pre)
                    && suf < (cc.len() - pre)
                    && tc[tc.len() - 1 - suf] == cc[cc.len() - 1 - suf]
                {
                    suf += 1;
                }
                let max_len = tc.len().max(cc.len());
                if (pre + suf) * 2 >= max_len {
                    score += 4 + ((pre + suf) * 4) / max_len;
                }
            }
        }
        if score > best_score {
            best_score = score;
            best_start = start;
        }
    }

    if best_score >= 4 {
        let actual_block = file_lines[best_start..best_start + window].join("\n");
        let diff = char_level_diff(&actual_block, old_text);
        let msg = format!(
            "old_text not found in {path}; closest match near line {} (diff actual vs expected): {diff}",
            best_start + 1
        );
        truncate_utf8(&msg, MAX_DIAG_BYTES).to_string()
    } else {
        format!(
            "old_text not found in {path} (0 matches across {} lines); re-read the file to verify exact text",
            file_lines.len()
        )
    }
}

pub fn diagnose_batch_conflict(workspace: &Workspace, edits: &[BatchEditSpec]) -> Option<String> {
    let mut states: std::collections::HashMap<String, (String, String)> = std::collections::HashMap::new();
    for (idx, spec) in edits.iter().enumerate() {
        let expected_count = spec.expected_replacements.unwrap_or(1) as usize;
        if let Some((initial_rev, _)) = states.get(&spec.path) {
            if let Some(ref exp) = spec.expected_revision
                && *initial_rev != *exp
            {
                return Some(format!(
                    "edit #{}: revision mismatch for {} (expected {}, actual {})",
                    idx + 1,
                    spec.path,
                    exp,
                    initial_rev
                ));
            }
        } else {
            let page = match workspace.read(&spec.path) {
                Ok(p) => p,
                Err(_) => return Some(format!("edit #{}: file not found ({})", idx + 1, spec.path)),
            };
            if let Some(ref exp) = spec.expected_revision
                && page.revision != *exp
            {
                return Some(format!(
                    "edit #{}: revision mismatch for {} (expected {}, actual {})",
                    idx + 1,
                    spec.path,
                    exp,
                    page.revision
                ));
            }
            states.insert(spec.path.clone(), (page.revision, page.content));
        }
        let (_, current_content) = states.get_mut(&spec.path)?;
        match apply_exact_replacement(current_content, &spec.old_text, &spec.new_text, expected_count) {
            Ok((updated, _)) => *current_content = updated,
            Err(Error::Conflict) => {
                let diag = diagnose_text_mismatch(&spec.path, current_content, &spec.old_text, expected_count);
                return Some(truncate_utf8(&format!("edit #{}: {diag}", idx + 1), MAX_DIAG_BYTES).to_string());
            }
            Err(_) => return None,
        }
    }
    None
}

impl Mutation {
    pub fn diagnose_conflict(&self, workspace: &Workspace) -> Option<String> {
        match self {
            Self::EditFile {
                path,
                expected_revision,
                old_text,
                expected_replacements,
                ..
            } => {
                let page = match workspace.read(path) {
                    Ok(p) => p,
                    Err(_) => return Some(format!("file not found ({path})")),
                };
                if let Some(exp) = expected_revision
                    && page.revision != *exp
                {
                    return Some(format!(
                        "revision mismatch for {path} (expected {exp}, actual {})",
                        page.revision
                    ));
                }
                let expected_count = expected_replacements.unwrap_or(1) as usize;
                Some(diagnose_text_mismatch(path, &page.content, old_text, expected_count))
            }
            Self::WriteFile {
                path,
                expected_revision,
                mode,
                ..
            } => {
                let existing = workspace.read(path).ok();
                match (mode.as_deref(), expected_revision.as_deref(), existing) {
                    (Some("append"), Some(exp), Some(page)) if page.revision != exp => Some(format!(
                        "revision mismatch for {path} (expected {exp}, actual {})",
                        page.revision
                    )),
                    (Some("append"), _, None) => Some(format!("file not found for append ({path})")),
                    (_, None, Some(page)) => Some(format!(
                        "file already exists ({path}, current revision {}); pass expected_revision to replace or use edit_file",
                        page.revision
                    )),
                    (_, Some(exp), Some(page)) if page.revision != exp => Some(format!(
                        "revision mismatch for {path} (expected {exp}, actual {})",
                        page.revision
                    )),
                    (_, Some(_), None) => Some(format!("file not found ({path})")),
                    _ => None,
                }
            }
            Self::ApplyBatchEdits { edits } => diagnose_batch_conflict(workspace, edits),
            Self::CreateDirectory { path, .. } => Some(format!("directory or path already exists ({path})")),
            Self::Move { path, destination } => Some(format!(
                "cannot move {path} to {destination} (missing source or destination already exists)"
            )),
        }
    }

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
                    let expected = match expected_revision.as_deref() {
                        Some(rev) => rev.to_owned(),
                        None => workspace.read(path)?.revision,
                    };
                    workspace
                        .append_guarded(path, &expected, content, gate)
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
                    expected_revision.as_deref(),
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
            ) if r.path == *path && r.bytes <= MAX_FILE && valid_rev(&r.revision) => {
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
        self.replace_text_guarded(path, Some(expected), old, new, None, |_| Ok(()))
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
        self.replace_text_guarded(path, Some(expected), old, new, expected_replacements, |_| Ok(()))
    }
    fn replace_text_guarded(
        &self,
        path: &str,
        expected: Option<&str>,
        old: &str,
        new: &str,
        expected_replacements: Option<u32>,
        gate: impl FnMut(StageEvent<'_>) -> Result<()>,
    ) -> Result<EditReceipt> {
        if old.is_empty()
            || old == new
            || old.len() > MAX_FILE
            || new.len() > MAX_FILE
            || expected.is_some_and(|r| !valid_rev(r))
        {
            return Err(Error::Invalid);
        }
        let expected_count = match expected_replacements {
            None => 1usize,
            Some(n) if (1..=100).contains(&n) => n as usize,
            Some(_) => return Err(Error::Invalid),
        };
        let page = self.read(path)?;
        if let Some(exp) = expected
            && page.revision != exp
        {
            return Err(Error::Conflict);
        }
        let cas_rev = expected.unwrap_or(&page.revision);
        let (content, first_edit_at) = apply_exact_replacement(&page.content, old, new, expected_count)?;
        let mut receipt = self.edit_guarded(path, Some(cas_rev), &content, gate)?;
        let snippet = build_edit_snippet(&content, first_edit_at, new.len());
        if !snippet.is_empty() {
            receipt.snippet = Some(snippet);
        }
        Ok(receipt)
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
        let mut states: std::collections::HashMap<String, (String, String, Option<(usize, usize)>)> =
            std::collections::HashMap::new();
        for spec in edits {
            if !directory::valid_path(&spec.path)
                || spec.old_text.is_empty()
                || spec.old_text == spec.new_text
                || spec.old_text.len() > MAX_FILE
                || spec.new_text.len() > MAX_FILE
                || spec.expected_revision.as_deref().is_some_and(|r| !valid_rev(r))
            {
                return Err(Error::Invalid);
            }
            let expected_count = match spec.expected_replacements {
                None => 1usize,
                Some(n) if (1..=100).contains(&n) => n as usize,
                Some(_) => return Err(Error::Invalid),
            };
            if let Some((initial_rev, _, _)) = states.get(&spec.path) {
                if let Some(ref exp) = spec.expected_revision
                    && *initial_rev != *exp
                {
                    return Err(Error::Conflict);
                }
            } else {
                let page = self.read(&spec.path)?;
                if let Some(ref exp) = spec.expected_revision
                    && page.revision != *exp
                {
                    return Err(Error::Conflict);
                }
                order.push(spec.path.clone());
                states.insert(spec.path.clone(), (page.revision, page.content, None));
            }
            let (_, current_content, first_pos) = states.get_mut(&spec.path).ok_or(Error::Invalid)?;
            let (updated, at) =
                apply_exact_replacement(current_content, &spec.old_text, &spec.new_text, expected_count)?;
            if first_pos.is_none() {
                *first_pos = Some((at, spec.new_text.len()));
            }
            *current_content = updated;
        }
        let mut receipts = Vec::with_capacity(order.len());
        for path in order {
            let (initial_rev, final_content, first_pos) = states.remove(&path).ok_or(Error::Invalid)?;
            let mut receipt = self.edit_guarded(&path, Some(&initial_rev), &final_content, &mut gate)?;
            if let Some((at, len)) = first_pos {
                let snippet = build_edit_snippet(&final_content, at, len);
                if !snippet.is_empty() {
                    receipt.snippet = Some(snippet);
                }
            }
            receipts.push(receipt);
        }
        Ok(BatchEditReceipt {
            edits: receipts,
            count: edits.len(),
        })
    }
}

fn apply_exact_replacement(content: &str, old: &str, new: &str, expected_count: usize) -> Result<(String, usize)> {
    if expected_count == 1 {
        let at = content.find(old).ok_or(Error::Conflict)?;
        let next = at + old.chars().next().ok_or(Error::Invalid)?.len_utf8();
        // Reject even overlapping matches, not just match_indices' disjoint ones.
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
        return Ok((out, at));
    }
    let matches: Vec<usize> = content.match_indices(old).map(|(at, _)| at).collect();
    if matches.len() != expected_count {
        return Err(Error::Conflict);
    }
    let first_at = matches[0];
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
    Ok((out, first_at))
}
