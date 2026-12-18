//! Local, operator-selected read-only workspace. Never derive roots from remote input.
use super::staging::{StageEvent, StageInode};
use crate::{Error, Result};
use serde::Serialize;
use std::{
    ffi::CString,
    fs::{File, OpenOptions},
    io::Read,
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
        },
    },
    path::{Component, Path},
};
const MAX_FILE: usize = 1024 * 1024;
const MAX_SCAN: usize = 8 * MAX_FILE;
const MAX_HITS: usize = 200;
const MAX_LINE: usize = 4096;
// Linux openat2 ABI, using kernel-enforced resolution relative to a pinned directory FD.
#[repr(C)]
struct OpenHow {
    flags: u64,
    mode: u64,
    resolve: u64,
}
const NO_XDEV: u64 = 0x01;
const NO_MAGICLINKS: u64 = 0x02;
const NO_SYMLINKS: u64 = 0x04;
const BENEATH: u64 = 0x08;
pub struct Workspace {
    root: File,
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
    pub kind: super::EntryKind,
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
impl Workspace {
    /// Trust boundary: called only by a local operator or a future verified local binding registry.
    pub fn open(root: &Path) -> Result<Self> {
        if !root.is_absolute() {
            return Err(Error::Invalid);
        }
        let root = std::fs::canonicalize(root)?;
        if root == Path::new("/") {
            return Err(Error::Invalid);
        }
        // Resolve every canonical component using the kernel, not just the final component.
        let base = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
            .open("/")?;
        let path = CString::new(
            root.strip_prefix("/")
                .map_err(|_| Error::Invalid)?
                .as_os_str()
                .as_bytes(),
        )
        .map_err(|_| Error::Invalid)?;
        let how = OpenHow {
            flags: (libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW) as u64,
            mode: 0,
            resolve: NO_SYMLINKS | NO_MAGICLINKS | BENEATH,
        };
        let fd = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                base.as_raw_fd(),
                path.as_ptr(),
                &how,
                std::mem::size_of::<OpenHow>(),
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(Self {
            root: unsafe { File::from_raw_fd(fd as i32) },
        })
    }
    pub(crate) fn lease_identity(&self) -> Result<(u64, u64)> {
        let m = self.root.metadata()?;
        Ok((m.dev(), m.ino()))
    }
    pub(crate) fn lease_mount_id(&self) -> Result<u64> {
        let info = std::fs::read_to_string(format!("/proc/self/fdinfo/{}", self.root.as_raw_fd()))?;
        info.lines()
            .find_map(|line| line.strip_prefix("mnt_id:").and_then(|v| v.trim().parse().ok()))
            .ok_or(Error::Isolation)
    }
    pub(super) fn directory_file(&self) -> &File {
        &self.root
    }
    pub(crate) fn pinned_fd(&self) -> std::os::fd::RawFd {
        self.root.as_raw_fd()
    }
    pub(crate) fn from_pinned_fd(fd: std::os::fd::OwnedFd) -> Result<Self> {
        let root = File::from(fd);
        if !root.metadata()?.is_dir() {
            return Err(Error::Isolation);
        }
        Ok(Self { root })
    }
    pub(crate) fn clone_pinned(&self) -> Result<Self> {
        Ok(Self {
            root: self.root.try_clone()?,
        })
    }
    pub(crate) fn open_directory(&self, path: &str) -> Result<File> {
        self.open_relative(self.pinned_fd(), path, libc::O_RDONLY | libc::O_DIRECTORY)
    }
    pub(crate) fn open_subdirectory(&self, path: &str) -> Result<Self> {
        Self::from_pinned_fd(self.open_directory(path)?.into())
    }
    pub(crate) fn open_relative_directory(&self, dir: &File, name: &str) -> Result<File> {
        if !super::directory::valid_path(name) || name.contains('/') {
            return Err(Error::Invalid);
        }
        self.open_relative(dir.as_raw_fd(), name, libc::O_RDONLY | libc::O_DIRECTORY)
    }
    pub(crate) fn open_directory_entry(&self, dir: &File, name: &str) -> Result<File> {
        if !super::directory::valid_path(name) || name.contains('/') {
            return Err(Error::Invalid);
        }
        self.open_relative(dir.as_raw_fd(), name, libc::O_PATH)
    }
    fn open_relative(&self, dir: i32, path: &str, flags: i32) -> Result<File> {
        let name = CString::new(path).map_err(|_| Error::Invalid)?;
        let how = OpenHow {
            flags: (flags | libc::O_CLOEXEC | libc::O_NOFOLLOW) as u64,
            mode: 0,
            resolve: NO_XDEV | NO_MAGICLINKS | NO_SYMLINKS | BENEATH,
        };
        let fd = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                dir,
                name.as_ptr(),
                &how,
                std::mem::size_of::<OpenHow>(),
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let f = unsafe { File::from_raw_fd(fd as i32) };
        if f.metadata()?.file_type().is_symlink() {
            return Err(Error::Invalid);
        }
        Ok(f)
    }
    fn open_file(&self, path: &str) -> Result<File> {
        if path.is_empty()
            || path.len() > 4096
            || path.chars().any(char::is_control)
            || Path::new(path).components().any(|c| !matches!(c, Component::Normal(_)))
        {
            return Err(Error::Invalid);
        }
        let name = CString::new(Path::new(path).as_os_str().as_bytes()).map_err(|_| Error::Invalid)?;
        let how = OpenHow {
            flags: (libc::O_PATH | libc::O_CLOEXEC | libc::O_NOFOLLOW) as u64,
            mode: 0,
            resolve: NO_XDEV | NO_MAGICLINKS | NO_SYMLINKS | BENEATH,
        };
        let fd = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                self.root.as_raw_fd(),
                name.as_ptr(),
                &how,
                std::mem::size_of::<OpenHow>(),
            )
        };
        if fd < 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::ENOSYS) {
                return Err(Error::Isolation);
            }
            return Err(e.into());
        }
        let f = unsafe { File::from_raw_fd(fd as i32) };
        let m = f.metadata()?;
        if !m.is_file() || m.nlink() != 1 || m.dev() != self.root.metadata()?.dev() {
            return Err(Error::Invalid);
        }
        // Open the already inspected inode, not a path that can be swapped after validation.
        let readable = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_NONBLOCK)
            .open(format!("/proc/self/fd/{}", f.as_raw_fd()))?;
        let reopened = readable.metadata()?;
        if !reopened.is_file() || reopened.ino() != m.ino() || reopened.dev() != m.dev() || reopened.nlink() != 1 {
            return Err(Error::Conflict);
        }
        Ok(readable)
    }
    pub fn read(&self, path: &str) -> Result<FilePage> {
        let f = self.open_file(path)?;
        let before = f.metadata()?;
        if before.len() > MAX_FILE as u64 {
            return Err(Error::Capacity);
        }
        let mut data = Vec::new();
        (&f).take(MAX_FILE as u64 + 1).read_to_end(&mut data)?;
        let after = f.metadata()?;
        if data.len() > MAX_FILE {
            return Err(Error::Capacity);
        }
        if before.len() != after.len()
            || before.mtime() != after.mtime()
            || before.mtime_nsec() != after.mtime_nsec()
            || before.ctime() != after.ctime()
            || before.ctime_nsec() != after.ctime_nsec()
            || after.nlink() != 1
        {
            return Err(Error::Conflict);
        }
        let revision = hex::encode(ring::digest::digest(&ring::digest::SHA256, &data));
        let bytes = data.len();
        let content = String::from_utf8(data).map_err(|_| Error::Invalid)?;
        Ok(FilePage {
            path: path.into(),
            bytes,
            revision,
            content,
            total_lines: None,
            start_line: None,
            lines_returned: None,
            has_more: None,
        })
    }
    /// Bounded file read supporting optional 0-based line offset, positive line
    /// count, or negative tail offset (reads last |offset| lines). Preserves the
    /// full-file SHA-256 revision so follow-up edits remain revision-guarded.
    pub fn read_range(&self, path: &str, offset: Option<i64>, length: Option<u32>) -> Result<FilePage> {
        if offset.is_none() && length.is_none() {
            return self.read(path);
        }
        if offset.is_some_and(|v| !(-100_000..=1_000_000).contains(&v))
            || length.is_some_and(|v| !(1..=10_000).contains(&v))
        {
            return Err(Error::Invalid);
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
                let start = (offset.unwrap_or(0).max(0) as usize).min(total_lines);
                let end = match length {
                    Some(len) => start.saturating_add(len as usize).min(total_lines),
                    None => total_lines,
                };
                (start, end)
            }
        };
        let slice = &lines[start..end];
        let content = slice.join("\n");
        Ok(FilePage {
            path: page.path,
            bytes: page.bytes,
            revision: page.revision,
            content,
            total_lines: Some(total_lines),
            start_line: Some(start),
            lines_returned: Some(slice.len()),
            has_more: Some(end < total_lines),
        })
    }
    /// Bounded batch read of up to 16 workspace-relative files. Individual file
    /// errors are reported per entry instead of aborting the batch.
    pub fn read_multiple(&self, paths: &[String]) -> Result<MultiFileReadResult> {
        const MAX_MULTI_FILES: usize = 16;
        const MAX_MULTI_CONTENT_BYTES: usize = 48 * 1024;
        if paths.is_empty() || paths.len() > MAX_MULTI_FILES {
            return Err(Error::Invalid);
        }
        let mut files = Vec::with_capacity(paths.len());
        let mut used_bytes = 0usize;
        let mut truncated = false;
        for path in paths {
            if used_bytes >= MAX_MULTI_CONTENT_BYTES {
                truncated = true;
                break;
            }
            match self.read(path) {
                Ok(page) => {
                    if page.content.len() > MAX_MULTI_CONTENT_BYTES {
                        truncated = true;
                        files.push(MultiFileEntry {
                            path: path.clone(),
                            ok: false,
                            bytes: Some(page.bytes),
                            revision: Some(page.revision),
                            content: None,
                            error: Some("exceeds_batch_limit".into()),
                        });
                        continue;
                    }
                    if used_bytes + page.content.len() > MAX_MULTI_CONTENT_BYTES && !files.is_empty() {
                        truncated = true;
                        break;
                    }
                    used_bytes += page.content.len();
                    files.push(MultiFileEntry {
                        path: page.path,
                        ok: true,
                        bytes: Some(page.bytes),
                        revision: Some(page.revision),
                        content: Some(page.content),
                        error: None,
                    });
                }
                Err(err) => {
                    let reason = match err {
                        Error::Io(ref io_err) if io_err.kind() == std::io::ErrorKind::NotFound => "not_found",
                        Error::Capacity => "too_large",
                        Error::Conflict => "conflict",
                        Error::Invalid => "invalid_file",
                        _ => "read_failed",
                    };
                    files.push(MultiFileEntry {
                        path: path.clone(),
                        ok: false,
                        bytes: None,
                        revision: None,
                        content: None,
                        error: Some(reason.into()),
                    });
                }
            }
        }
        Ok(MultiFileReadResult { files, truncated })
    }
    /// Bounded metadata inspection for a workspace-relative file or directory.
    /// Regular files within MAX_FILE also report SHA-256 revision and UTF-8 line count.
    pub fn file_info(&self, path: &str) -> Result<FileInfo> {
        let root_dev = self.root.metadata()?.dev();
        if path == "." {
            let m = self.root.metadata()?;
            return Ok(FileInfo {
                path: ".".into(),
                kind: super::EntryKind::Directory,
                bytes: m.len(),
                mode: format!("{:04o}", m.mode() & 0o7777),
                modified_at_unix: m.mtime(),
                changed_at_unix: m.ctime(),
                is_utf8_text: None,
                line_count: None,
                revision: None,
            });
        }
        if !super::directory::valid_path(path) {
            return Err(Error::Invalid);
        }
        let name = CString::new(Path::new(path).as_os_str().as_bytes()).map_err(|_| Error::Invalid)?;
        let how = OpenHow {
            flags: (libc::O_PATH | libc::O_CLOEXEC | libc::O_NOFOLLOW) as u64,
            mode: 0,
            resolve: NO_XDEV | NO_MAGICLINKS | NO_SYMLINKS | BENEATH,
        };
        let fd = unsafe {
            libc::syscall(
                libc::SYS_openat2,
                self.root.as_raw_fd(),
                name.as_ptr(),
                &how,
                std::mem::size_of::<OpenHow>(),
            )
        };
        if fd < 0 {
            let e = std::io::Error::last_os_error();
            if e.raw_os_error() == Some(libc::ENOSYS) {
                return Err(Error::Isolation);
            }
            return Err(e.into());
        }
        let f = unsafe { File::from_raw_fd(fd as i32) };
        let m = f.metadata()?;
        if m.dev() != root_dev || m.file_type().is_symlink() {
            return Err(Error::Invalid);
        }
        if m.is_dir() {
            return Ok(FileInfo {
                path: path.into(),
                kind: super::EntryKind::Directory,
                bytes: m.len(),
                mode: format!("{:04o}", m.mode() & 0o7777),
                modified_at_unix: m.mtime(),
                changed_at_unix: m.ctime(),
                is_utf8_text: None,
                line_count: None,
                revision: None,
            });
        }
        if !m.is_file() || m.nlink() != 1 {
            return Err(Error::Invalid);
        }
        let mut is_utf8_text = None;
        let mut line_count = None;
        let mut revision = None;
        if m.len() <= MAX_FILE as u64 {
            let readable = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_CLOEXEC | libc::O_NONBLOCK)
                .open(format!("/proc/self/fd/{}", f.as_raw_fd()))?;
            let reopened = readable.metadata()?;
            if !reopened.is_file() || reopened.ino() != m.ino() || reopened.dev() != m.dev() || reopened.nlink() != 1 {
                return Err(Error::Conflict);
            }
            let mut data = Vec::new();
            (&readable).take(MAX_FILE as u64 + 1).read_to_end(&mut data)?;
            let after = readable.metadata()?;
            if data.len() <= MAX_FILE
                && reopened.len() == after.len()
                && reopened.mtime() == after.mtime()
                && reopened.mtime_nsec() == after.mtime_nsec()
                && reopened.ctime() == after.ctime()
                && reopened.ctime_nsec() == after.ctime_nsec()
                && after.nlink() == 1
            {
                revision = Some(hex::encode(ring::digest::digest(&ring::digest::SHA256, &data)));
                match std::str::from_utf8(&data) {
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
            kind: super::EntryKind::File,
            bytes: m.len(),
            mode: format!("{:04o}", m.mode() & 0o7777),
            modified_at_unix: m.mtime(),
            changed_at_unix: m.ctime(),
            is_utf8_text,
            line_count,
            revision,
        })
    }

    /// Single-call workspace overview: detected tech stack, manifests, compact
    /// directory tree (depth 1..=3, skipping build/vendor dirs), README excerpt,
    /// and `.git/HEAD` branch/commit metadata without running a shell.
    pub fn repo_brief(&self, path: &str, max_depth: u8) -> Result<RepoBrief> {
        const MAX_TREE_ENTRIES: usize = 120;
        const MAX_README_BYTES: usize = 1024;
        if !(1..=3).contains(&max_depth) || (path != "." && !super::directory::valid_path(path)) {
            return Err(Error::Invalid);
        }
        let dir = self.open_directory(path)?;
        let scoped = Workspace::from_pinned_fd(dir.try_clone()?.into())?;

        // Detect stack & manifests from top-level entries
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

        // Compact tree skipping noisy directories
        let mut tree = Vec::new();
        let mut tree_truncated = false;
        let mut visited = 0usize;
        scoped.collect_brief_tree(
            &dir,
            "",
            1,
            max_depth,
            MAX_TREE_ENTRIES,
            &mut visited,
            &mut tree,
            &mut tree_truncated,
        )?;

        // Git HEAD inspection (read-only, no subprocess)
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

        // README excerpt (first 15 lines, capped at MAX_README_BYTES)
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

    /// Structural code outline for a workspace-relative source file without reading the full body into LLM context.
    pub fn code_outline(&self, path: &str) -> Result<super::CodeOutline> {
        let page = self.read(path)?;
        Ok(super::code_outline::build_outline(path, &page.content, &page.revision))
    }

    /// Targeted symbol read returning the exact line range, body, optional leading doc comments, and file revision.
    pub fn read_symbol(&self, path: &str, symbol: &str, include_doc: bool) -> Result<super::SymbolRead> {
        let page = self.read(path)?;
        super::code_outline::extract_symbol(path, &page.content, &page.revision, symbol, include_doc)
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_brief_tree(
        &self,
        dir: &File,
        prefix: &str,
        current_depth: u8,
        max_depth: u8,
        max_entries: usize,
        visited: &mut usize,
        out: &mut Vec<String>,
        truncated: &mut bool,
    ) -> Result<()> {
        let mut names = Vec::new();
        for item in std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
            let item = item?;
            let Ok(name) = item.file_name().into_string() else {
                continue;
            };
            if !super::directory::valid_path(&name)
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
            let entry = match self.open_directory_entry(dir, &name) {
                Ok(f) => f,
                Err(_) => continue,
            };
            let m = entry.metadata()?;
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if m.is_dir() {
                *visited += 1;
                out.push(format!("{relative}/"));
                if current_depth < max_depth {
                    if let Ok(sub) = self.open_relative_directory(dir, &name) {
                        self.collect_brief_tree(
                            &sub,
                            &relative,
                            current_depth + 1,
                            max_depth,
                            max_entries,
                            visited,
                            out,
                            truncated,
                        )?;
                    }
                }
            } else if m.is_file() && m.nlink() == 1 {
                *visited += 1;
                out.push(relative);
            }
        }
        Ok(())
    }
    /// Bounded literal search over explicitly listed files; no recursive walk or external commands.
    pub fn search(&self, paths: &[String], query: &str) -> Result<SearchResult> {
        self.search_with_options(paths, query, &SearchOptions::default())
    }

    /// Bounded file or content search over files and directories (including '.').
    /// Supports `search_type` ("content" | "files"), `ignore_case`, `file_pattern`
    /// globs separated by '|', `max_results` (1..=200), and `offset` pagination.
    pub fn search_with_options(&self, paths: &[String], query: &str, opts: &SearchOptions<'_>) -> Result<SearchResult> {
        const MAX_SEARCH_DEPTH: usize = 12;
        const MAX_SEARCH_ENTRIES: usize = 2000;
        if paths.is_empty()
            || paths.len() > 100
            || query.is_empty()
            || query.len() > 256
            || query.chars().any(char::is_control)
            || opts.search_type.is_some_and(|t| !matches!(t, "content" | "files"))
            || opts
                .file_pattern
                .is_some_and(|p| p.is_empty() || p.len() > 256 || p.chars().any(char::is_control))
            || opts.max_results.is_some_and(|n| !(1..=MAX_HITS as u32).contains(&n))
            || opts.offset.is_some_and(|n| n > 10_000)
        {
            return Err(Error::Invalid);
        }
        let mode = opts.search_type.unwrap_or("content");
        let limit = opts.max_results.map(|n| n as usize).unwrap_or(MAX_HITS);
        let skip_target = opts.offset.unwrap_or(0) as usize;
        let query_lower = if opts.ignore_case {
            Some(query.to_lowercase())
        } else {
            None
        };
        let query_is_glob = mode == "files" && (query.contains('*') || query.contains('?'));
        let has_opts = opts.search_type.is_some()
            || opts.ignore_case
            || opts.file_pattern.is_some()
            || opts.max_results.is_some()
            || opts.offset.is_some();

        let mut result = SearchResult {
            hits: vec![],
            files_scanned: 0,
            bytes_scanned: 0,
            truncated: false,
            has_more: if has_opts { Some(false) } else { None },
        };
        let mut skipped = 0usize;
        let mut entries_visited = 0usize;
        let mut done = false;

        let mut record_hit = |result: &mut SearchResult, path: String, line: usize, text: String| -> bool {
            if skipped < skip_target {
                skipped += 1;
                return false;
            }
            if result.hits.len() >= limit {
                result.truncated = true;
                if has_opts {
                    result.has_more = Some(true);
                }
                return true;
            }
            result.hits.push(SearchHit { path, line, text });
            false
        };

        let match_name = |rel_path: &str| -> bool {
            let file_name = rel_path.rsplit('/').next().unwrap_or(rel_path);
            if let Some(pat) = opts.file_pattern {
                if !matches_file_pattern(pat, rel_path, opts.ignore_case) {
                    return false;
                }
            }
            if query_is_glob {
                let target = if query.contains('/') { rel_path } else { file_name };
                if let Some(ref q) = query_lower {
                    glob_match(q, &target.to_lowercase())
                } else {
                    glob_match(query, target)
                }
            } else if let Some(ref q) = query_lower {
                rel_path.to_lowercase().contains(q)
            } else {
                rel_path.contains(query)
            }
        };

        // Collect (relative_path, is_dir, from_walk)
        let mut candidates: Vec<(String, bool, bool)> = Vec::new();
        for path in paths {
            if path == "." {
                let dir = self.open_directory(".")?;
                self.collect_search_entries(
                    &dir,
                    "",
                    0,
                    MAX_SEARCH_DEPTH,
                    MAX_SEARCH_ENTRIES,
                    &mut entries_visited,
                    &mut candidates,
                    &mut result.truncated,
                )?;
            } else if let Ok(dir) = self.open_directory(path) {
                if mode == "files" {
                    candidates.push((path.clone(), true, false));
                }
                self.collect_search_entries(
                    &dir,
                    path,
                    0,
                    MAX_SEARCH_DEPTH,
                    MAX_SEARCH_ENTRIES,
                    &mut entries_visited,
                    &mut candidates,
                    &mut result.truncated,
                )?;
            } else {
                candidates.push((path.clone(), false, false));
            }
        }

        for (rel_path, is_dir, from_walk) in candidates {
            if done {
                break;
            }
            if mode == "files" {
                if !from_walk && !is_dir {
                    // Verify explicit file target safely exists inside workspace
                    let _ = self.open_file(&rel_path)?;
                }
                result.files_scanned += 1;
                if match_name(&rel_path) {
                    let kind = if is_dir { "directory" } else { "file" };
                    if record_hit(&mut result, rel_path, 0, kind.into()) {
                        done = true;
                    }
                }
                continue;
            }
            if is_dir {
                continue;
            }
            if let Some(pat) = opts.file_pattern {
                if !matches_file_pattern(pat, &rel_path, opts.ignore_case) {
                    continue;
                }
            }
            if result.bytes_scanned > MAX_SCAN - MAX_FILE {
                result.truncated = true;
                if has_opts {
                    result.has_more = Some(true);
                }
                break;
            }
            let page = match self.read(&rel_path) {
                Ok(p) => p,
                Err(_) if from_walk => continue,
                Err(e) => return Err(e),
            };
            result.files_scanned += 1;
            result.bytes_scanned += page.bytes;
            for (line, text) in page.content.lines().enumerate() {
                let matched = if let Some(ref q) = query_lower {
                    text.to_lowercase().contains(q)
                } else {
                    text.contains(query)
                };
                if matched {
                    let mut end = text.len().min(MAX_LINE);
                    while !text.is_char_boundary(end) {
                        end -= 1
                    }
                    if end < text.len() {
                        result.truncated = true;
                    }
                    if record_hit(&mut result, rel_path.clone(), line + 1, text[..end].into()) {
                        done = true;
                        break;
                    }
                }
            }
        }
        Ok(result)
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_search_entries(
        &self,
        dir: &File,
        prefix: &str,
        depth: usize,
        max_depth: usize,
        max_entries: usize,
        visited: &mut usize,
        out: &mut Vec<(String, bool, bool)>,
        truncated: &mut bool,
    ) -> Result<()> {
        if depth > max_depth {
            *truncated = true;
            return Ok(());
        }
        let mut names = Vec::new();
        for item in std::fs::read_dir(format!("/proc/self/fd/{}", dir.as_raw_fd()))? {
            let item = item?;
            let Ok(name) = item.file_name().into_string() else {
                *truncated = true;
                continue;
            };
            if !super::directory::valid_path(&name) || name.contains('/') || should_skip_search_dir(&name) {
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
            let entry = match self.open_directory_entry(dir, &name) {
                Ok(f) => f,
                Err(_) => {
                    *truncated = true;
                    continue;
                }
            };
            let m = entry.metadata()?;
            let relative = if prefix.is_empty() {
                name.clone()
            } else {
                format!("{prefix}/{name}")
            };
            if relative.len() > 4096 {
                *truncated = true;
                continue;
            }
            if m.is_dir() {
                *visited += 1;
                out.push((relative.clone(), true, true));
                if depth < max_depth {
                    if let Ok(sub) = self.open_relative_directory(dir, &name) {
                        self.collect_search_entries(
                            &sub,
                            &relative,
                            depth + 1,
                            max_depth,
                            max_entries,
                            visited,
                            out,
                            truncated,
                        )?;
                    } else {
                        *truncated = true;
                    }
                }
            } else if m.is_file() && m.nlink() == 1 {
                *visited += 1;
                out.push((relative, false, true));
            } else {
                *truncated = true;
            }
        }
        Ok(())
    }
}

/// Only for operator-controlled directories with cooperative writers. This is not a remote
/// write authorization mechanism or protection from hostile same-UID filesystem mutation.
#[derive(Debug, Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditReceipt {
    pub path: String,
    pub bytes: usize,
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
}
struct Staged<'a> {
    parent: &'a File,
    inode: StageInode,
    armed: bool,
}
impl Drop for Staged<'_> {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.inode.cleanup(self.parent);
        }
    }
}
impl Workspace {
    pub(crate) fn parent_for_edit(&self, path: &str) -> Result<(File, String)> {
        if path.is_empty()
            || path.len() > 4096
            || path.chars().any(char::is_control)
            || path.split('/').any(|p| p.is_empty() || p == "." || p == "..")
        {
            return Err(Error::Invalid);
        }
        let (parent, name) = path.rsplit_once('/').unwrap_or(("", path));
        let dir = if parent.is_empty() {
            OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_DIRECTORY | libc::O_CLOEXEC)
                .open(format!("/proc/self/fd/{}", self.root.as_raw_fd()))?
        } else {
            let p = CString::new(parent).map_err(|_| Error::Invalid)?;
            let how = OpenHow {
                flags: (libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW) as u64,
                mode: 0,
                resolve: NO_XDEV | NO_MAGICLINKS | NO_SYMLINKS | BENEATH,
            };
            let fd = unsafe {
                libc::syscall(
                    libc::SYS_openat2,
                    self.root.as_raw_fd(),
                    p.as_ptr(),
                    &how,
                    std::mem::size_of::<OpenHow>(),
                )
            };
            if fd < 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            unsafe { File::from_raw_fd(fd as i32) }
        };
        let m = dir.metadata()?;
        if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o022 != 0 || m.dev() != self.root.metadata()?.dev() {
            return Err(Error::Isolation);
        }
        // All Roxi local writers targeting this directory share the same inode advisory lock.
        if unsafe { libc::flock(dir.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(Error::Conflict);
        }
        Ok((dir, name.into()))
    }
    /// None is create-only. Some(revision) is replace-only, with an explicit expected SHA256.
    /// The supplied content must be UTF-8. Existing nonstandard metadata is rejected rather
    /// than silently lost. This is cooperative CAS; a non-cooperating writer can still race.
    pub fn edit_local(&self, path: &str, expected: Option<&str>, content: &str) -> Result<EditReceipt> {
        self.edit_guarded(path, expected, content, |_| Ok(()))
    }

    /// Revision-guarded atomic append to an existing UTF-8 file.
    pub fn append_local(&self, path: &str, expected: &str, content: &str) -> Result<EditReceipt> {
        self.append_guarded(path, expected, content, |_| Ok(()))
    }

    pub(crate) fn append_guarded(
        &self,
        path: &str,
        expected: &str,
        content: &str,
        gate: impl FnMut(StageEvent<'_>) -> Result<()>,
    ) -> Result<EditReceipt> {
        if expected.len() != 64 || !expected.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')) {
            return Err(Error::Invalid);
        }
        let page = self.read(path)?;
        if page.revision != expected {
            return Err(Error::Conflict);
        }
        let total = page.bytes.checked_add(content.len()).ok_or(Error::Capacity)?;
        if total > MAX_FILE {
            return Err(Error::Capacity);
        }
        let mut combined = String::with_capacity(total);
        combined.push_str(&page.content);
        combined.push_str(content);
        self.edit_guarded(path, Some(expected), &combined, gate)
    }

    pub(crate) fn edit_guarded(
        &self,
        path: &str,
        expected: Option<&str>,
        content: &str,
        mut gate: impl FnMut(StageEvent<'_>) -> Result<()>,
    ) -> Result<EditReceipt> {
        use std::io::Write;
        if content.len() > MAX_FILE {
            return Err(Error::Capacity);
        }
        if expected.is_some_and(|s| s.len() != 64 || !s.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f')))
        {
            return Err(Error::Invalid);
        }
        let (parent, name) = self.parent_for_edit(path)?;
        let dest = CString::new(name.as_str()).map_err(|_| Error::Invalid)?;
        let dir = Workspace {
            root: parent.try_clone()?,
        };
        let mut prior = None;
        let mut mode = 0o600;
        if let Some(revision) = expected {
            let f = dir.open_file(&name)?;
            let m = f.metadata()?;
            if m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o7022 != 0 {
                return Err(Error::Isolation);
            }
            if unsafe { libc::flistxattr(f.as_raw_fd(), std::ptr::null_mut(), 0) } != 0 {
                return Err(Error::Isolation);
            }
            let p = dir.read(&name)?;
            if p.revision != revision {
                return Err(Error::Conflict);
            }
            mode = m.mode() & 0o777;
            prior = Some((m.ino(), m.dev(), m.uid(), m.gid(), m.mode()));
        }
        gate(StageEvent::Authorize)?;
        let fd = unsafe {
            libc::openat(
                parent.as_raw_fd(),
                c".".as_ptr(),
                libc::O_TMPFILE | libc::O_RDWR | libc::O_CLOEXEC,
                0o600,
            )
        };
        if fd < 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut f = unsafe { File::from_raw_fd(fd) };
        f.write_all(content.as_bytes())?;
        if let Some((_, _, _, gid, _)) = prior {
            if f.metadata()?.gid() != gid {
                return Err(Error::Isolation);
            }
        }
        if unsafe { libc::fchmod(f.as_raw_fd(), mode) } != 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        f.sync_all()?;
        let inode = StageInode::new(&f)?;
        gate(StageEvent::Prepared(&inode))?;
        let proc = CString::new(format!("/proc/self/fd/{}", f.as_raw_fd())).map_err(|_| Error::Invalid)?;
        if unsafe {
            libc::linkat(
                libc::AT_FDCWD,
                proc.as_ptr(),
                parent.as_raw_fd(),
                inode.filename().as_ptr(),
                libc::AT_SYMLINK_FOLLOW,
            )
        } != 0
        {
            return Err(std::io::Error::last_os_error().into());
        }
        let mut staged = Staged {
            parent: &parent,
            inode,
            armed: true,
        };
        if !staged.inode.present(&parent)? {
            return Err(Error::Conflict);
        }
        gate(StageEvent::Linked)?;
        if !staged.inode.present(&parent)? {
            return Err(Error::Conflict);
        }
        if let Some((ino, dev, uid, gid, old_mode)) = prior {
            let old = dir.open_file(&name)?;
            let m = old.metadata()?;
            if (m.ino(), m.dev(), m.uid(), m.gid(), m.mode()) != (ino, dev, uid, gid, old_mode)
                || dir.read(&name)?.revision.as_str() != expected.unwrap()
            {
                return Err(Error::Conflict);
            }
        }
        let flags = if prior.is_some() { 0 } else { libc::RENAME_NOREPLACE };
        let result = unsafe {
            libc::syscall(
                libc::SYS_renameat2,
                parent.as_raw_fd(),
                staged.inode.filename().as_ptr(),
                parent.as_raw_fd(),
                dest.as_ptr(),
                flags,
            )
        };
        if result != 0 {
            let error = std::io::Error::last_os_error();
            return Err(if error.kind() == std::io::ErrorKind::AlreadyExists {
                Error::Conflict
            } else {
                error.into()
            });
        }
        staged.armed = false;
        // The rename is visible; a failed directory sync is not an ordinary failure.
        parent.sync_all().map_err(|_| Error::MutationOutcomeUnknown)?;
        Ok(EditReceipt {
            path: path.into(),
            bytes: content.len(),
            revision: hex::encode(ring::digest::digest(&ring::digest::SHA256, content.as_bytes())),
            snippet: None,
        })
    }
}

impl Workspace {
    /// Resolve each parent component using openat2, never following symlinks
    /// or crossing mounts. A writable subtree must not have a shared-writable
    /// ancestor. The returned descriptor is the only worker filesystem grant.
    pub(crate) fn mutation_parent(&self, path: &str) -> Result<(Self, String)> {
        if path.is_empty()
            || path.len() > 4096
            || path.chars().any(char::is_control)
            || path
                .split('/')
                .any(|p| p.is_empty() || p == "." || p == ".." || p.starts_with(".roxi-edit-"))
        {
            return Err(Error::Invalid);
        }
        let (parent, leaf) = path.rsplit_once('/').unwrap_or(("", path));
        let check = |dir: &File| -> Result<()> {
            let m = dir.metadata()?;
            if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o022 != 0 {
                return Err(Error::Isolation);
            }
            Ok(())
        };
        let mut current = self.clone_pinned()?;
        check(&current.root)?;
        if !parent.is_empty() {
            for part in parent.split('/') {
                let name = CString::new(part).map_err(|_| Error::Invalid)?;
                let how = OpenHow {
                    flags: (libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC | libc::O_NOFOLLOW) as u64,
                    mode: 0,
                    resolve: NO_XDEV | NO_MAGICLINKS | NO_SYMLINKS | BENEATH,
                };
                let fd = unsafe {
                    libc::syscall(
                        libc::SYS_openat2,
                        current.pinned_fd(),
                        name.as_ptr(),
                        &how,
                        std::mem::size_of::<OpenHow>(),
                    )
                };
                if fd < 0 {
                    return Err(std::io::Error::last_os_error().into());
                }
                current = Self {
                    root: unsafe { File::from_raw_fd(fd as i32) },
                };
                check(&current.root)?;
            }
        }
        // Do not infer local rename/fsync semantics on network or FUSE mounts.
        let mut stat: libc::statfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstatfs(current.pinned_fd(), &mut stat) } != 0
            || !matches!(stat.f_type as u64, 0xef53 | 0x58465342 | 0x9123683e)
        {
            return Err(Error::Isolation);
        }
        Ok((current, leaf.into()))
    }
}
