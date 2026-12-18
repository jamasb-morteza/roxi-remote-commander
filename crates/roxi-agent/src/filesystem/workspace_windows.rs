//! Native Windows workspace confinement and file/directory operations.
//! Enforces strict per-component confinement against symlinks, NTFS junctions
//! (`FILE_ATTRIBUTE_REPARSE_POINT`), drive letters, UNC paths, `..` traversal,
//! and alternate data streams (`:`), with atomic staging + `MoveFileExW` commits.
use crate::{Error, Result, platform};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};
use uuid::Uuid;

const MAX_FILE: usize = 1024 * 1024;
const MAX_SCAN: usize = 8 * MAX_FILE;
const MAX_HITS: usize = 200;
const MAX_LINE: usize = 4096;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

pub const MAX_DIRECTORY_ENTRIES: usize = 96;
pub const MAX_RECURSIVE_DIRECTORY_ENTRIES: usize = 256;
pub const MAX_LIST_DEPTH: u8 = 4;

#[derive(Clone, Copy)]
pub(crate) enum StageEvent<'a> {
    Authorize,
    #[allow(dead_code)]
    Prepared(&'a ()),
    #[allow(dead_code)]
    Linked,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectoryEntry {
    pub name: String,
    pub kind: EntryKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryKind {
    File,
    Directory,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DirectoryListing {
    pub path: String,
    pub entries: Vec<DirectoryEntry>,
    pub truncated: bool,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DirectoryReceipt {
    Created {
        path: String,
    },
    Moved {
        path: String,
        destination: String,
        entry_kind: EntryKind,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditReceipt {
    pub path: String,
    pub bytes: usize,
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct FilePage {
    pub path: String,
    pub bytes: usize,
    pub revision: String,
    pub content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_lines: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_line: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines_returned: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_more: Option<bool>,
}

#[derive(Debug, Serialize)]
pub struct MultiFileEntry {
    pub path: String,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct MultiFileReadResult {
    pub files: Vec<MultiFileEntry>,
    pub truncated: bool,
}

#[derive(Debug, Serialize)]
pub struct FileInfo {
    pub path: String,
    pub kind: EntryKind,
    pub bytes: u64,
    pub mode: String,
    pub modified_at_unix: i64,
    pub changed_at_unix: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_utf8_text: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct GitBrief {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub head_commit: Option<String>,
    pub detached: bool,
}

#[derive(Debug, Serialize)]
pub struct RepoBrief {
    pub path: String,
    pub stack: Vec<String>,
    pub manifests: Vec<String>,
    pub tree: Vec<String>,
    pub tree_truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub git: Option<GitBrief>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub readme_excerpt: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct SearchOptions<'a> {
    pub search_type: Option<&'a str>,
    pub ignore_case: bool,
    pub file_pattern: Option<&'a str>,
    pub max_results: Option<u32>,
    pub offset: Option<u32>,
}

#[derive(Debug, Serialize)]
pub struct SearchHit {
    pub path: String,
    pub line: usize,
    pub text: String,
}

#[derive(Debug, Serialize)]
pub struct SearchResult {
    pub hits: Vec<SearchHit>,
    pub files_scanned: usize,
    pub bytes_scanned: usize,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub has_more: Option<bool>,
}

pub(crate) fn valid_path(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 4096
        && !path.chars().any(char::is_control)
        && !path.contains('\\')
        && !path.contains(':')
        && path
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != ".." && !c.starts_with(".roxi-edit-") && c.len() <= 255)
}

pub(crate) fn valid_move(path: &str, destination: &str) -> bool {
    valid_path(path)
        && valid_path(destination)
        && path != destination
        && !destination
            .strip_prefix(path)
            .is_some_and(|suffix| suffix.starts_with('/'))
}

fn is_reparse_point(meta: &fs::Metadata) -> bool {
    (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0
}

fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(ring::digest::digest(&ring::digest::SHA256, bytes))
}

fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_pi, mut star_ti) = (None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_pi = Some(pi);
            star_ti = ti;
            pi += 1;
        } else if let Some(sp) = star_pi {
            pi = sp + 1;
            star_ti += 1;
            ti = star_ti;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn matches_file_pattern(pattern: &str, rel_path: &str, ignore_case: bool) -> bool {
    let file_name = rel_path.rsplit('/').next().unwrap_or(rel_path);
    pattern.split('|').filter(|s| !s.is_empty()).any(|part| {
        let target = if part.contains('/') { rel_path } else { file_name };
        if ignore_case {
            glob_match(&part.to_lowercase(), &target.to_lowercase())
        } else {
            glob_match(part, target)
        }
    })
}

fn should_skip_search_dir(name: &str) -> bool {
    matches!(name, ".git" | "node_modules" | "target")
}

pub struct Workspace {
    root: PathBuf,
}

impl Workspace {
    pub fn open(root: &Path) -> Result<Self> {
        if !root.is_absolute() {
            return Err(Error::Invalid);
        }
        let canonical = fs::canonicalize(root)?;
        if canonical.parent().is_none() {
            return Err(Error::Invalid);
        }
        let m = fs::symlink_metadata(&canonical)?;
        if !m.is_dir() || is_reparse_point(&m) {
            return Err(Error::Isolation);
        }
        Ok(Self { root: canonical })
    }

    /// Resolve every relative component under `self.root`, rejecting any reparse point (symlink/junction).
    fn resolve_existing(&self, rel: &str, allow_dot: bool) -> Result<PathBuf> {
        if rel == "." {
            if allow_dot {
                return Ok(self.root.clone());
            }
            return Err(Error::Invalid);
        }
        if !valid_path(rel) {
            return Err(Error::Invalid);
        }
        let mut cur = self.root.clone();
        for seg in rel.split('/') {
            cur.push(seg);
            let m = fs::symlink_metadata(&cur)?;
            if is_reparse_point(&m) {
                return Err(Error::Isolation);
            }
        }
        let canonical = fs::canonicalize(&cur)?;
        if !canonical.starts_with(&self.root) {
            return Err(Error::Isolation);
        }
        Ok(canonical)
    }

    fn resolve_parent_and_leaf(&self, rel: &str) -> Result<(PathBuf, String)> {
        if !valid_path(rel) {
            return Err(Error::Invalid);
        }
        match rel.rsplit_once('/') {
            Some((parent, leaf)) => {
                let p = self.resolve_existing(parent, false)?;
                let m = fs::symlink_metadata(&p)?;
                if !m.is_dir() || is_reparse_point(&m) {
                    return Err(Error::Invalid);
                }
                Ok((p, leaf.to_owned()))
            }
            None => Ok((self.root.clone(), rel.to_owned())),
        }
    }

    pub(crate) fn open_directory(&self, path: &str) -> Result<PathBuf> {
        let p = self.resolve_existing(path, true)?;
        let m = fs::symlink_metadata(&p)?;
        if !m.is_dir() || is_reparse_point(&m) {
            return Err(Error::Invalid);
        }
        Ok(p)
    }

    pub(crate) fn open_subdirectory(&self, path: &str) -> Result<Self> {
        let p = self.open_directory(path)?;
        Ok(Self { root: p })
    }

    pub fn read(&self, path: &str) -> Result<FilePage> {
        let full = self.resolve_existing(path, false)?;
        let m = fs::symlink_metadata(&full)?;
        if !m.is_file() || is_reparse_point(&m) {
            return Err(Error::Invalid);
        }
        if m.len() as usize > MAX_FILE {
            return Err(Error::Capacity);
        }
        let mut f = File::open(&full)?;
        let mut buf = Vec::new();
        Read::by_ref(&mut f).take(MAX_FILE as u64 + 1).read_to_end(&mut buf)?;
        if buf.len() > MAX_FILE {
            return Err(Error::Capacity);
        }
        let revision = sha256_hex(&buf);
        let content = String::from_utf8(buf).map_err(|_| Error::Invalid)?;
        Ok(FilePage {
            path: path.into(),
            bytes: content.len(),
            revision,
            content,
            total_lines: None,
            start_line: None,
            lines_returned: None,
            has_more: None,
        })
    }

    pub fn read_range(&self, path: &str, offset: Option<i64>, length: Option<u32>) -> Result<FilePage> {
        if offset.is_none() && length.is_none() {
            return self.read(path);
        }
        let page = self.read(path)?;
        let lines: Vec<&str> = page.content.lines().collect();
        let total_lines = lines.len();
        let (start, end) = match offset {
            Some(neg) if neg < 0 => {
                let tail = neg.unsigned_abs() as usize;
                (total_lines.saturating_sub(tail), total_lines)
            }
            _ => {
                let s = (offset.unwrap_or(0).max(0) as usize).min(total_lines);
                let len = length.map(|v| v as usize).unwrap_or(total_lines.saturating_sub(s));
                (s, s.saturating_add(len).min(total_lines))
            }
        };
        let slice = &lines[start..end];
        let content = slice.join("\n");
        Ok(FilePage {
            path: page.path,
            bytes: content.len(),
            revision: page.revision,
            content,
            total_lines: Some(total_lines),
            start_line: Some(start),
            lines_returned: Some(slice.len()),
            has_more: Some(end < total_lines),
        })
    }

    pub fn read_multiple(&self, paths: &[String]) -> Result<MultiFileReadResult> {
        if paths.is_empty() || paths.len() > 16 {
            return Err(Error::Invalid);
        }
        const MAX_TOTAL_BYTES: usize = 512 * 1024;
        let mut files = Vec::with_capacity(paths.len());
        let mut total_bytes = 0usize;
        let mut truncated = false;
        for p in paths {
            match self.read(p) {
                Ok(page) => {
                    if total_bytes + page.bytes > MAX_TOTAL_BYTES {
                        truncated = true;
                        files.push(MultiFileEntry {
                            path: p.clone(),
                            ok: false,
                            bytes: None,
                            revision: None,
                            content: None,
                            error: Some("batch size budget exceeded".into()),
                        });
                    } else {
                        total_bytes += page.bytes;
                        files.push(MultiFileEntry {
                            path: p.clone(),
                            ok: true,
                            bytes: Some(page.bytes),
                            revision: Some(page.revision),
                            content: Some(page.content),
                            error: None,
                        });
                    }
                }
                Err(err) => files.push(MultiFileEntry {
                    path: p.clone(),
                    ok: false,
                    bytes: None,
                    revision: None,
                    content: None,
                    error: Some(err.to_string()),
                }),
            }
        }
        Ok(MultiFileReadResult { files, truncated })
    }

    pub fn file_info(&self, path: &str) -> Result<FileInfo> {
        let full = self.resolve_existing(path, true)?;
        let m = fs::symlink_metadata(&full)?;
        let modified_at_unix = m
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let changed_at_unix = m
            .created()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(modified_at_unix);
        let mode = if m.permissions().readonly() {
            "0444".to_owned()
        } else if m.is_dir() {
            "0755".to_owned()
        } else {
            "0644".to_owned()
        };
        if m.is_dir() {
            return Ok(FileInfo {
                path: path.into(),
                kind: EntryKind::Directory,
                bytes: m.len(),
                mode,
                modified_at_unix,
                changed_at_unix,
                is_utf8_text: None,
                line_count: None,
                revision: None,
            });
        }
        if !m.is_file() {
            return Err(Error::Invalid);
        }
        let mut is_utf8_text = None;
        let mut line_count = None;
        let mut revision = None;
        if m.len() as usize <= MAX_FILE {
            if let Ok(bytes) = fs::read(&full) {
                revision = Some(sha256_hex(&bytes));
                match std::str::from_utf8(&bytes) {
                    Ok(text) => {
                        is_utf8_text = Some(true);
                        line_count = Some(text.lines().count());
                    }
                    Err(_) => {
                        is_utf8_text = Some(false);
                    }
                }
            }
        }
        Ok(FileInfo {
            path: path.into(),
            kind: EntryKind::File,
            bytes: m.len(),
            mode,
            modified_at_unix,
            changed_at_unix,
            is_utf8_text,
            line_count,
            revision,
        })
    }

    pub fn list_directory(&self, path: &str) -> Result<DirectoryListing> {
        let dir = self.open_directory(path)?;
        let mut entries = Vec::new();
        let mut truncated = false;
        for (i, item) in fs::read_dir(&dir)?.enumerate() {
            if i >= 1024 || entries.len() >= MAX_DIRECTORY_ENTRIES {
                truncated = true;
                break;
            }
            let item = item?;
            let Ok(name) = item.file_name().into_string() else {
                truncated = true;
                continue;
            };
            if !valid_path(&name) {
                truncated = true;
                continue;
            }
            let Ok(m) = fs::symlink_metadata(item.path()) else {
                truncated = true;
                continue;
            };
            if is_reparse_point(&m) {
                truncated = true;
                continue;
            }
            let kind = if m.is_dir() {
                EntryKind::Directory
            } else if m.is_file() {
                EntryKind::File
            } else {
                truncated = true;
                continue;
            };
            entries.push(DirectoryEntry { name, kind });
        }
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(DirectoryListing {
            path: path.into(),
            entries,
            truncated,
        })
    }

    pub fn list_directory_with_depth(&self, path: &str, depth: u8) -> Result<DirectoryListing> {
        if !(1..=MAX_LIST_DEPTH).contains(&depth) {
            return Err(Error::Invalid);
        }
        if depth == 1 {
            return self.list_directory(path);
        }
        let dir = self.open_directory(path)?;
        let mut entries = Vec::new();
        let mut scanned = 0usize;
        let mut truncated = false;
        self.collect_dir_recursive(&dir, "", 1, depth, &mut entries, &mut scanned, &mut truncated)?;
        entries.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(DirectoryListing {
            path: path.into(),
            entries,
            truncated,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_dir_recursive(
        &self,
        dir: &Path,
        prefix: &str,
        current_depth: u8,
        max_depth: u8,
        entries: &mut Vec<DirectoryEntry>,
        scanned: &mut usize,
        truncated: &mut bool,
    ) -> Result<()> {
        let mut names = Vec::new();
        for item in fs::read_dir(dir)? {
            let item = item?;
            if let Ok(name) = item.file_name().into_string() {
                if valid_path(&name) && !name.contains('/') {
                    names.push(name);
                }
            }
        }
        names.sort();
        for name in names {
            if *scanned >= 4096 || entries.len() >= MAX_RECURSIVE_DIRECTORY_ENTRIES {
                *truncated = true;
                return Ok(());
            }
            *scanned += 1;
            let full = dir.join(&name);
            let Ok(m) = fs::symlink_metadata(&full) else {
                *truncated = true;
                continue;
            };
            if is_reparse_point(&m) {
                *truncated = true;
                continue;
            }
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if m.is_dir() {
                entries.push(DirectoryEntry {
                    name: rel.clone(),
                    kind: EntryKind::Directory,
                });
                if current_depth < max_depth {
                    self.collect_dir_recursive(&full, &rel, current_depth + 1, max_depth, entries, scanned, truncated)?;
                }
            } else if m.is_file() {
                entries.push(DirectoryEntry {
                    name: rel,
                    kind: EntryKind::File,
                });
            }
        }
        Ok(())
    }

    pub fn repo_brief(&self, path: &str, max_depth: u8) -> Result<RepoBrief> {
        const MAX_TREE_ENTRIES: usize = 120;
        const MAX_README_BYTES: usize = 1024;
        if !(1..=3).contains(&max_depth) || (path != "." && !valid_path(path)) {
            return Err(Error::Invalid);
        }
        let scoped = self.open_subdirectory(path)?;
        let top = scoped.list_directory(".")?;
        let mut manifests = Vec::new();
        let mut stack = Vec::new();
        let mut push_stack = |label: &str| {
            if !stack.iter().any(|s: &String| s == label) {
                stack.push(label.to_owned());
            }
        };
        for entry in &top.entries {
            match entry.name.as_str() {
                "Cargo.toml" => {
                    manifests.push("Cargo.toml".into());
                    push_stack("rust");
                }
                "package.json" => {
                    manifests.push("package.json".into());
                    push_stack("node");
                }
                "tsconfig.json" => {
                    manifests.push("tsconfig.json".into());
                    push_stack("typescript");
                }
                "pyproject.toml" | "requirements.txt" | "setup.py" => {
                    manifests.push(entry.name.clone());
                    push_stack("python");
                }
                "go.mod" => {
                    manifests.push("go.mod".into());
                    push_stack("go");
                }
                "composer.json" => {
                    manifests.push("composer.json".into());
                    push_stack("php");
                }
                "Dockerfile" | "docker-compose.yml" | "docker-compose.yaml" | "compose.yml" => {
                    manifests.push(entry.name.clone());
                    push_stack("docker");
                }
                "Makefile" | "justfile" | "CMakeLists.txt" => {
                    manifests.push(entry.name.clone());
                }
                _ => {}
            }
        }

        let mut tree = Vec::new();
        let mut tree_truncated = false;
        let mut visited = 0usize;
        scoped.collect_brief_tree(
            &scoped.root,
            "",
            1,
            max_depth,
            MAX_TREE_ENTRIES,
            &mut visited,
            &mut tree,
            &mut tree_truncated,
        )?;

        let git = scoped.read(".git/HEAD").ok().map(|head| {
            let trimmed = head.content.trim();
            if let Some(ref_path) = trimmed.strip_prefix("ref: ") {
                let branch = ref_path.strip_prefix("refs/heads/").unwrap_or(ref_path).to_owned();
                let commit_path = format!(".git/{ref_path}");
                let head_commit = scoped
                    .read(&commit_path)
                    .ok()
                    .map(|c| c.content.trim().chars().take(12).collect::<String>())
                    .filter(|s| !s.is_empty());
                GitBrief {
                    branch: Some(branch),
                    head_commit,
                    detached: false,
                }
            } else {
                GitBrief {
                    branch: None,
                    head_commit: Some(trimmed.chars().take(12).collect()),
                    detached: true,
                }
            }
        });

        let mut readme_excerpt = None;
        for candidate in ["README.md", "readme.md", "README.txt", "README"] {
            if let Ok(page) = scoped.read_range(candidate, Some(0), Some(15)) {
                let mut end = page.content.len().min(MAX_README_BYTES);
                while end > 0 && !page.content.is_char_boundary(end) {
                    end -= 1;
                }
                let excerpt = page.content[..end].trim().to_owned();
                if !excerpt.is_empty() {
                    readme_excerpt = Some(excerpt);
                }
                break;
            }
        }

        Ok(RepoBrief {
            path: path.into(),
            stack,
            manifests,
            tree,
            tree_truncated,
            git,
            readme_excerpt,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_brief_tree(
        &self,
        dir: &Path,
        prefix: &str,
        current_depth: u8,
        max_depth: u8,
        max_entries: usize,
        visited: &mut usize,
        out: &mut Vec<String>,
        truncated: &mut bool,
    ) -> Result<()> {
        let mut names = Vec::new();
        for item in fs::read_dir(dir)? {
            let item = item?;
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            if !valid_path(&name)
                || name.contains('/')
                || matches!(
                    name.as_str(),
                    ".git" | "node_modules" | "target" | "dist" | "build" | ".venv" | "__pycache__" | "vendor"
                )
            {
                continue;
            }
            names.push(name);
        }
        names.sort();
        for name in names {
            if *visited >= max_entries {
                *truncated = true;
                return Ok(());
            }
            let full = dir.join(&name);
            let Ok(m) = fs::symlink_metadata(&full) else {
                continue;
            };
            if is_reparse_point(&m) {
                continue;
            }
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if m.is_dir() {
                *visited += 1;
                out.push(format!("{relative}/"));
                if current_depth < max_depth {
                    self.collect_brief_tree(
                        &full,
                        &relative,
                        current_depth + 1,
                        max_depth,
                        max_entries,
                        visited,
                        out,
                        truncated,
                    )?;
                }
            } else if m.is_file() {
                *visited += 1;
                out.push(relative);
            }
        }
        Ok(())
    }

    pub fn code_outline(&self, path: &str) -> Result<super::CodeOutline> {
        let page = self.read(path)?;
        Ok(super::code_outline::build_outline(path, &page.content, &page.revision))
    }

    pub fn read_symbol(&self, path: &str, symbol: &str, include_doc: bool) -> Result<super::SymbolRead> {
        let page = self.read(path)?;
        super::code_outline::extract_symbol(path, &page.content, &page.revision, symbol, include_doc)
    }

    pub fn search(&self, paths: &[String], query: &str) -> Result<SearchResult> {
        self.search_with_options(paths, query, &SearchOptions::default())
    }

    pub fn search_with_options(&self, paths: &[String], query: &str, opts: &SearchOptions<'_>) -> Result<SearchResult> {
        if paths.is_empty() || paths.len() > 32 || query.is_empty() || query.len() > 256 {
            return Err(Error::Invalid);
        }
        let mode_files = match opts.search_type {
            None | Some("content") => false,
            Some("files") => true,
            Some(_) => return Err(Error::Invalid),
        };
        let max_results = opts.max_results.unwrap_or(MAX_HITS as u32).clamp(1, MAX_HITS as u32) as usize;
        let offset = opts.offset.unwrap_or(0) as usize;
        let q_lower = if opts.ignore_case {
            query.to_lowercase()
        } else {
            query.to_owned()
        };
        let is_glob_query = mode_files && (query.contains('*') || query.contains('?'));

        let mut hits = Vec::new();
        let mut skipped = 0usize;
        let mut files_scanned = 0usize;
        let mut bytes_scanned = 0usize;
        let mut truncated = false;
        let mut has_more = false;
        let mut seen = std::collections::HashSet::new();

        for p in paths {
            let full = self.resolve_existing(p, true)?;
            let m = fs::symlink_metadata(&full)?;
            if m.is_dir() {
                let prefix = if p == "." { "" } else { p.as_str() };
                self.walk_search(
                    &full,
                    prefix,
                    0,
                    mode_files,
                    query,
                    &q_lower,
                    is_glob_query,
                    opts,
                    max_results,
                    offset,
                    &mut skipped,
                    &mut hits,
                    &mut files_scanned,
                    &mut bytes_scanned,
                    &mut truncated,
                    &mut has_more,
                    &mut seen,
                )?;
            } else if m.is_file() {
                self.search_single_file(
                    &full,
                    p,
                    mode_files,
                    query,
                    &q_lower,
                    is_glob_query,
                    opts,
                    max_results,
                    offset,
                    &mut skipped,
                    &mut hits,
                    &mut files_scanned,
                    &mut bytes_scanned,
                    &mut truncated,
                    &mut has_more,
                    &mut seen,
                );
            }
            if has_more || truncated {
                break;
            }
        }

        Ok(SearchResult {
            hits,
            files_scanned,
            bytes_scanned,
            truncated,
            has_more: Some(has_more),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn walk_search(
        &self,
        dir: &Path,
        prefix: &str,
        depth: usize,
        mode_files: bool,
        query: &str,
        q_lower: &str,
        is_glob_query: bool,
        opts: &SearchOptions<'_>,
        max_results: usize,
        offset: usize,
        skipped: &mut usize,
        hits: &mut Vec<SearchHit>,
        files_scanned: &mut usize,
        bytes_scanned: &mut usize,
        truncated: &mut bool,
        has_more: &mut bool,
        seen: &mut std::collections::HashSet<String>,
    ) -> Result<()> {
        if depth > 12 || *has_more || *truncated {
            return Ok(());
        }
        let mut names = Vec::new();
        for item in fs::read_dir(dir)? {
            let item = item?;
            if let Ok(name) = item.file_name().into_string() {
                if valid_path(&name) && !name.contains('/') && !should_skip_search_dir(&name) {
                    names.push(name);
                }
            }
        }
        names.sort();
        for name in names {
            if *has_more || *truncated {
                return Ok(());
            }
            let full = dir.join(&name);
            let Ok(m) = fs::symlink_metadata(&full) else {
                continue;
            };
            if is_reparse_point(&m) {
                continue;
            }
            let rel = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if m.is_dir() {
                self.walk_search(
                    &full,
                    &rel,
                    depth + 1,
                    mode_files,
                    query,
                    q_lower,
                    is_glob_query,
                    opts,
                    max_results,
                    offset,
                    skipped,
                    hits,
                    files_scanned,
                    bytes_scanned,
                    truncated,
                    has_more,
                    seen,
                )?;
            } else if m.is_file() {
                self.search_single_file(
                    &full,
                    &rel,
                    mode_files,
                    query,
                    q_lower,
                    is_glob_query,
                    opts,
                    max_results,
                    offset,
                    skipped,
                    hits,
                    files_scanned,
                    bytes_scanned,
                    truncated,
                    has_more,
                    seen,
                );
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn search_single_file(
        &self,
        full: &Path,
        rel: &str,
        mode_files: bool,
        query: &str,
        q_lower: &str,
        is_glob_query: bool,
        opts: &SearchOptions<'_>,
        max_results: usize,
        offset: usize,
        skipped: &mut usize,
        hits: &mut Vec<SearchHit>,
        files_scanned: &mut usize,
        bytes_scanned: &mut usize,
        truncated: &mut bool,
        has_more: &mut bool,
        seen: &mut std::collections::HashSet<String>,
    ) {
        if !seen.insert(rel.to_owned()) {
            return;
        }
        if let Some(pat) = opts.file_pattern {
            if !matches_file_pattern(pat, rel, opts.ignore_case) {
                return;
            }
        }
        if mode_files {
            *files_scanned += 1;
            let file_name = rel.rsplit('/').next().unwrap_or(rel);
            let matched = if is_glob_query {
                let target = if query.contains('/') { rel } else { file_name };
                if opts.ignore_case {
                    glob_match(q_lower, &target.to_lowercase())
                } else {
                    glob_match(query, target)
                }
            } else if opts.ignore_case {
                rel.to_lowercase().contains(q_lower)
            } else {
                rel.contains(query)
            };
            if matched {
                if *skipped < offset {
                    *skipped += 1;
                } else if hits.len() < max_results {
                    hits.push(SearchHit {
                        path: rel.to_owned(),
                        line: 0,
                        text: rel.to_owned(),
                    });
                } else {
                    *has_more = true;
                }
            }
            return;
        }
        let Ok(m) = fs::symlink_metadata(full) else {
            return;
        };
        if m.len() as usize > MAX_FILE {
            return;
        }
        if *bytes_scanned + m.len() as usize > MAX_SCAN {
            *truncated = true;
            return;
        }
        let Ok(bytes) = fs::read(full) else {
            return;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            return;
        };
        *files_scanned += 1;
        *bytes_scanned += bytes.len();
        for (idx, line) in text.lines().enumerate() {
            let matched = if opts.ignore_case {
                line.to_lowercase().contains(q_lower)
            } else {
                line.contains(query)
            };
            if !matched {
                continue;
            }
            if *skipped < offset {
                *skipped += 1;
                continue;
            }
            if hits.len() >= max_results {
                *has_more = true;
                return;
            }
            let mut end = line.len().min(MAX_LINE);
            while end > 0 && !line.is_char_boundary(end) {
                end -= 1;
            }
            hits.push(SearchHit {
                path: rel.to_owned(),
                line: idx + 1,
                text: line[..end].to_owned(),
            });
        }
    }

    pub fn edit_local(&self, path: &str, expected: Option<&str>, content: &str) -> Result<EditReceipt> {
        self.edit_guarded(path, expected, content, |_| Ok(()))
    }

    pub(crate) fn edit_guarded(
        &self,
        path: &str,
        expected: Option<&str>,
        content: &str,
        mut gate: impl FnMut(StageEvent<'_>) -> Result<()>,
    ) -> Result<EditReceipt> {
        if content.len() > MAX_FILE {
            return Err(Error::Capacity);
        }
        let (parent, leaf) = self.resolve_parent_and_leaf(path)?;
        let target = parent.join(&leaf);
        match (expected, fs::symlink_metadata(&target)) {
            (None, Ok(_)) => return Err(Error::Conflict),
            (None, Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {}
            (None, Err(e)) => return Err(e.into()),
            (Some(exp), Ok(m)) => {
                if !m.is_file() || is_reparse_point(&m) {
                    return Err(Error::Isolation);
                }
                let existing = fs::read(&target)?;
                if sha256_hex(&existing) != exp {
                    return Err(Error::Conflict);
                }
            }
            (Some(_), Err(_)) => return Err(Error::Conflict),
        }
        gate(StageEvent::Authorize)?;
        let stage = parent.join(format!(".roxi-edit-{}", Uuid::new_v4()));
        let write_res = (|| -> Result<()> {
            let mut f = OpenOptions::new().write(true).create_new(true).open(&stage)?;
            f.write_all(content.as_bytes())?;
            f.sync_all()?;
            drop(f);
            platform::atomic_rename_replace(&stage, &target)?;
            Ok(())
        })();
        if write_res.is_err() {
            let _ = fs::remove_file(&stage);
            return Err(write_res.unwrap_err());
        }
        Ok(EditReceipt {
            path: path.into(),
            bytes: content.len(),
            revision: sha256_hex(content.as_bytes()),
            snippet: None,
        })
    }

    pub(crate) fn append_guarded(
        &self,
        path: &str,
        expected: &str,
        suffix: &str,
        gate: impl FnMut(StageEvent<'_>) -> Result<()>,
    ) -> Result<EditReceipt> {
        if suffix.is_empty() || suffix.len() > MAX_FILE {
            return Err(Error::Invalid);
        }
        let page = self.read(path)?;
        if page.revision != expected {
            return Err(Error::Conflict);
        }
        let total = page.content.len().checked_add(suffix.len()).ok_or(Error::Capacity)?;
        if total > MAX_FILE {
            return Err(Error::Capacity);
        }
        let mut combined = String::with_capacity(total);
        combined.push_str(&page.content);
        combined.push_str(suffix);
        self.edit_guarded(path, Some(expected), &combined, gate)
    }

    pub(crate) fn create_directory_guarded(
        &self,
        path: &str,
        mut gate: impl FnMut() -> Result<()>,
    ) -> Result<DirectoryReceipt> {
        let (parent, leaf) = self.resolve_parent_and_leaf(path)?;
        let target = parent.join(&leaf);
        if fs::symlink_metadata(&target).is_ok() {
            return Err(Error::Conflict);
        }
        gate()?;
        fs::create_dir(&target)?;
        Ok(DirectoryReceipt::Created { path: path.into() })
    }

    pub(crate) fn create_directory_recursive_guarded(
        &self,
        path: &str,
        mut gate: impl FnMut() -> Result<()>,
    ) -> Result<DirectoryReceipt> {
        if !valid_path(path) {
            return Err(Error::Invalid);
        }
        gate()?;
        let mut cur = self.root.clone();
        for seg in path.split('/') {
            cur.push(seg);
            match fs::symlink_metadata(&cur) {
                Ok(m) if m.is_dir() && !is_reparse_point(&m) => {}
                Ok(_) => return Err(Error::Conflict),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => fs::create_dir(&cur)?,
                Err(e) => return Err(e.into()),
            }
        }
        Ok(DirectoryReceipt::Created { path: path.into() })
    }

    pub(crate) fn move_guarded(
        &self,
        destination_parent: Option<&Workspace>,
        path: &str,
        destination: &str,
        mut gate: impl FnMut() -> Result<()>,
    ) -> Result<DirectoryReceipt> {
        let src = self.resolve_existing(path, false)?;
        let m = fs::symlink_metadata(&src)?;
        if is_reparse_point(&m) {
            return Err(Error::Isolation);
        }
        let entry_kind = if m.is_dir() {
            EntryKind::Directory
        } else if m.is_file() {
            EntryKind::File
        } else {
            return Err(Error::Invalid);
        };
        let dst_ws = destination_parent.unwrap_or(self);
        let (dst_parent, dst_leaf) = dst_ws.resolve_parent_and_leaf(destination)?;
        let dst = dst_parent.join(&dst_leaf);
        if fs::symlink_metadata(&dst).is_ok() {
            return Err(Error::Conflict);
        }
        gate()?;
        fs::rename(&src, &dst)?;
        Ok(DirectoryReceipt::Moved {
            path: path.into(),
            destination: destination.into(),
            entry_kind,
        })
    }
}
