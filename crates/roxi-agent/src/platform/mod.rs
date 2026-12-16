//! Cross-platform OS primitives for Linux (Ubuntu/Omarchy/Arch) and Windows.
//! Keeps all Linux kernel security guarantees intact (`O_NOFOLLOW`, `0600`/`0700`,
//! `renameat2(RENAME_NOREPLACE)`, `flock`, `SIGTERM`/`SIGINT`) while providing
//! native Windows equivalents (`FILE_ATTRIBUTE_REPARSE_POINT`, `MoveFileExW`,
//! `LockFileEx`, Windows Job Objects, and Ctrl+C shutdown) with zero external crates.
use crate::{Error, Result};
use std::{
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::Path,
};
use uuid::Uuid;

#[cfg(target_os = "windows")]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

#[cfg(target_os = "windows")]
mod win32 {
    use std::ffi::c_void;

    pub const LOCKFILE_FAIL_IMMEDIATELY: u32 = 0x0000_0001;
    pub const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x0000_0002;
    pub const MOVEFILE_REPLACE_EXISTING: u32 = 0x0000_0001;
    pub const MOVEFILE_WRITE_THROUGH: u32 = 0x0000_0008;
    pub const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: u32 = 9;
    pub const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    pub const PROCESS_TERMINATE: u32 = 0x0001;
    pub const PROCESS_SET_QUOTA: u32 = 0x0100;

    #[repr(C)]
    pub struct Overlapped {
        pub internal: usize,
        pub internal_high: usize,
        pub offset: u32,
        pub offset_high: u32,
        pub h_event: *mut c_void,
    }

    #[repr(C)]
    pub struct IoCounters {
        pub read_operation_count: u64,
        pub write_operation_count: u64,
        pub other_operation_count: u64,
        pub read_transfer_count: u64,
        pub write_transfer_count: u64,
        pub other_transfer_count: u64,
    }

    #[repr(C)]
    pub struct JobObjectBasicLimitInformation {
        pub per_process_user_time_limit: i64,
        pub per_job_user_time_limit: i64,
        pub limit_flags: u32,
        pub minimum_working_set_size: usize,
        pub maximum_working_set_size: usize,
        pub active_process_limit: u32,
        pub affinity: usize,
        pub priority_class: u32,
        pub scheduling_class: u32,
    }

    #[repr(C)]
    pub struct JobObjectExtendedLimitInformation {
        pub basic_limit_information: JobObjectBasicLimitInformation,
        pub io_info: IoCounters,
        pub process_memory_limit: usize,
        pub job_memory_limit: usize,
        pub peak_process_memory_used: usize,
        pub peak_job_memory_used: usize,
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn LockFileEx(
            h_file: *mut c_void,
            dw_flags: u32,
            dw_reserved: u32,
            n_number_of_bytes_to_lock_low: u32,
            n_number_of_bytes_to_lock_high: u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
        pub fn MoveFileExW(lp_existing_file_name: *const u16, lp_new_file_name: *const u16, dw_flags: u32) -> i32;
        pub fn CreateJobObjectW(lp_job_attributes: *mut c_void, lp_name: *const u16) -> *mut c_void;
        pub fn SetInformationJobObject(
            h_job: *mut c_void,
            job_object_information_class: u32,
            lp_job_object_information: *const c_void,
            cb_job_object_information_length: u32,
        ) -> i32;
        pub fn OpenProcess(dw_desired_access: u32, b_inherit_handle: i32, dw_process_id: u32) -> *mut c_void;
        pub fn AssignProcessToJobObject(h_job: *mut c_void, h_process: *mut c_void) -> i32;
        pub fn TerminateJobObject(h_job: *mut c_void, u_exit_code: u32) -> i32;
        pub fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    pub fn to_wide_null(path: &std::path::Path) -> Vec<u16> {
        use std::os::windows::ffi::OsStrExt;
        path.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
    }
}

/// Create a private directory (`0700` on Linux, normal user directory on Windows).
pub fn create_private_dir(path: &Path) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::DirBuilderExt;
        fs::DirBuilder::new().mode(0o700).create(path)?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        fs::create_dir(path)?;
        Ok(())
    }
}

/// Create a private directory if it does not already exist, then verify ownership/type.
pub fn ensure_private_dir(path: &Path) -> Result<()> {
    match create_private_dir(path) {
        Ok(()) => {}
        Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    check_private_dir(path)
}

/// Verify that `path` is a real directory owned privately (no symlinks/reparse points).
pub fn check_private_dir(path: &Path) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
            return Err(Error::Invalid);
        }
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        if !m.is_dir() || (m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return Err(Error::Invalid);
        }
    }
    Ok(())
}

/// Verify that an opened file handle is a regular private file.
pub fn check_private_file(f: &File) -> Result<()> {
    let m = f.metadata()?;
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt;
        if !m.is_file() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 || m.nlink() != 1 {
            return Err(Error::Invalid);
        }
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        if !m.is_file() || (m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
            return Err(Error::Invalid);
        }
    }
    Ok(())
}

/// Open a private file (for lock/journal/database) without following symlinks.
pub fn open_private_file(path: &Path, write: bool, create: bool) -> Result<File> {
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let mut opts = OpenOptions::new();
        opts.read(true)
            .write(write)
            .create(create)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        let f = opts.open(path)?;
        check_private_file(&f)?;
        Ok(f)
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::fs::MetadataExt;
        if let Ok(m) = fs::symlink_metadata(path) {
            if !m.is_file() || (m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0 {
                return Err(Error::Invalid);
            }
        }
        let mut opts = OpenOptions::new();
        opts.read(true).write(write).create(create);
        let f = opts.open(path)?;
        check_private_file(&f)?;
        Ok(f)
    }
}

/// Acquire a non-blocking exclusive advisory/mandatory lock on an open file.
pub fn lock_exclusive_nonblocking(file: &File) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::io::AsRawHandle;
        let mut ov = win32::Overlapped {
            internal: 0,
            internal_high: 0,
            offset: 0,
            offset_high: 0,
            h_event: std::ptr::null_mut(),
        };
        let ok = unsafe {
            win32::LockFileEx(
                file.as_raw_handle(),
                win32::LOCKFILE_EXCLUSIVE_LOCK | win32::LOCKFILE_FAIL_IMMEDIATELY,
                0,
                1,
                0,
                &mut ov,
            )
        };
        if ok == 0 {
            return Err(Error::Conflict);
        }
        Ok(())
    }
}

/// Sync a directory entry table to disk on Linux; no-op on Windows (where opening directories with `File::open` fails).
pub fn sync_dir(path: &Path) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        File::open(path)?.sync_all()?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let _ = path;
        Ok(())
    }
}

/// Read up to `max` bytes from a private file without following symlinks.
pub fn read_private(path: &Path, max: usize) -> Result<Vec<u8>> {
    let f = open_private_file(path, false, false)?;
    let mut bytes = Vec::new();
    f.take(max as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > max {
        return Err(Error::Invalid);
    }
    Ok(bytes)
}

/// Atomically create a new private file without replacing an existing file.
pub fn write_new_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or(Error::Invalid)?;
    let temporary = parent.join(format!(".write-{}", Uuid::new_v4()));
    let result = (|| {
        #[cfg(target_os = "linux")]
        {
            use std::{ffi::CString, os::unix::ffi::OsStrExt, os::unix::fs::OpenOptionsExt};
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&temporary)?;
            f.write_all(bytes)?;
            f.sync_all()?;
            drop(f);
            let from = CString::new(temporary.as_os_str().as_bytes()).map_err(|_| Error::Invalid)?;
            let to = CString::new(path.as_os_str().as_bytes()).map_err(|_| Error::Invalid)?;
            if unsafe {
                libc::renameat2(
                    libc::AT_FDCWD,
                    from.as_ptr(),
                    libc::AT_FDCWD,
                    to.as_ptr(),
                    libc::RENAME_NOREPLACE,
                )
            } != 0
            {
                return Err(std::io::Error::last_os_error().into());
            }
            sync_dir(parent)?;
            Ok(())
        }
        #[cfg(target_os = "windows")]
        {
            let mut f = OpenOptions::new().write(true).create_new(true).open(&temporary)?;
            f.write_all(bytes)?;
            f.sync_all()?;
            drop(f);
            let from = win32::to_wide_null(&temporary);
            let to = win32::to_wide_null(path);
            let ok = unsafe { win32::MoveFileExW(from.as_ptr(), to.as_ptr(), win32::MOVEFILE_WRITE_THROUGH) };
            if ok == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            Ok(())
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Atomically write and replace a private file.
pub fn write_replace_private(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path.parent().ok_or(Error::Invalid)?;
    let temporary = parent.join(format!(".replace-{}", Uuid::new_v4()));
    let result = (|| {
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::fs::OpenOptionsExt;
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(libc::O_NOFOLLOW)
                .open(&temporary)?;
            f.write_all(bytes)?;
            f.sync_all()?;
            drop(f);
            fs::rename(&temporary, path)?;
            sync_dir(parent)?;
            Ok(())
        }
        #[cfg(target_os = "windows")]
        {
            let mut f = OpenOptions::new().write(true).create_new(true).open(&temporary)?;
            f.write_all(bytes)?;
            f.sync_all()?;
            drop(f);
            let from = win32::to_wide_null(&temporary);
            let to = win32::to_wide_null(path);
            let ok = unsafe {
                win32::MoveFileExW(
                    from.as_ptr(),
                    to.as_ptr(),
                    win32::MOVEFILE_REPLACE_EXISTING | win32::MOVEFILE_WRITE_THROUGH,
                )
            };
            if ok == 0 {
                return Err(std::io::Error::last_os_error().into());
            }
            Ok(())
        }
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

/// Atomically replace `destination` with `source` (works on both Linux and Windows).
pub fn atomic_rename_replace(source: &Path, destination: &Path) -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        fs::rename(source, destination)?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let from = win32::to_wide_null(source);
        let to = win32::to_wide_null(destination);
        let ok = unsafe {
            win32::MoveFileExW(
                from.as_ptr(),
                to.as_ptr(),
                win32::MOVEFILE_REPLACE_EXISTING | win32::MOVEFILE_WRITE_THROUGH,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        Ok(())
    }
}

/// Wait for an OS termination signal (`SIGTERM` or `SIGINT` on Linux, `Ctrl+C` on Windows).
pub async fn shutdown_signal() -> Result<()> {
    #[cfg(target_os = "linux")]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).map_err(|_| Error::Transport)?;
        let mut interrupt = signal(SignalKind::interrupt()).map_err(|_| Error::Transport)?;
        tokio::select! {
            _ = term.recv() => Ok(()),
            _ = interrupt.recv() => Ok(()),
        }
    }
    #[cfg(target_os = "windows")]
    {
        tokio::signal::ctrl_c().await.map_err(|_| Error::Transport)
    }
}

/// Windows Job Object wrapper ensuring every descendant of a spawned child is killed
/// immediately on timeout, cancellation, or drop (`JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`).
#[cfg(target_os = "windows")]
pub struct ProcessJob {
    handle: *mut std::ffi::c_void,
}

#[cfg(target_os = "windows")]
unsafe impl Send for ProcessJob {}

#[cfg(target_os = "windows")]
impl ProcessJob {
    pub fn attach_pid(pid: u32) -> Option<Self> {
        let job = unsafe { win32::CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
        if job.is_null() {
            return None;
        }
        let mut info: win32::JobObjectExtendedLimitInformation = unsafe { std::mem::zeroed() };
        info.basic_limit_information.limit_flags = win32::JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let ok = unsafe {
            win32::SetInformationJobObject(
                job,
                win32::JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
                (&info as *const win32::JobObjectExtendedLimitInformation).cast(),
                std::mem::size_of::<win32::JobObjectExtendedLimitInformation>() as u32,
            )
        };
        if ok == 0 {
            unsafe {
                win32::CloseHandle(job);
            }
            return None;
        }
        let proc_handle = unsafe { win32::OpenProcess(win32::PROCESS_SET_QUOTA | win32::PROCESS_TERMINATE, 0, pid) };
        if proc_handle.is_null() {
            unsafe {
                win32::CloseHandle(job);
            }
            return None;
        }
        let assigned = unsafe { win32::AssignProcessToJobObject(job, proc_handle) };
        unsafe {
            win32::CloseHandle(proc_handle);
        }
        if assigned == 0 {
            unsafe {
                win32::CloseHandle(job);
            }
            return None;
        }
        Some(Self { handle: job })
    }

    pub fn terminate(&self) {
        if !self.handle.is_null() {
            unsafe {
                let _ = win32::TerminateJobObject(self.handle, 1);
            }
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for ProcessJob {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                let _ = win32::CloseHandle(self.handle);
            }
        }
    }
}
