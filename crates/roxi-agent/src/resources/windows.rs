//! Read-only Windows host resource accounting matching the Linux `resources` contract.
//! Uses Win32 `GlobalMemoryStatusEx` and `GetDiskFreeSpaceExW` directly (zero external crates).
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    os::windows::ffi::OsStrExt,
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

#[repr(C)]
struct MemoryStatusEx {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
    fn GetDiskFreeSpaceExW(
        lp_directory_name: *const u16,
        lp_free_bytes_available_to_caller: *mut u64,
        lp_total_number_of_bytes: *mut u64,
        lp_total_number_of_free_bytes: *mut u64,
    ) -> i32;
}

#[derive(Clone, Debug, Serialize, Deserialize, Default)]
pub struct Sample {
    pub scope: String,
    pub cgroup_path: String,
    pub timestamp_unix_ms: u64,
    pub cpu_usage_usec: Option<u64>,
    pub memory_current_bytes: Option<u64>,
    pub memory_peak_bytes: Option<u64>,
    pub swap_current_bytes: Option<u64>,
    pub pids_current: Option<u64>,
    pub io_read_bytes: Option<u64>,
    pub io_write_bytes: Option<u64>,
    pub oom_kills: Option<u64>,
    pub disk_available_bytes: Option<u64>,
    pub disk_total_bytes: Option<u64>,
    pub host_memory_available_bytes: Option<u64>,
}

#[derive(Debug, Serialize)]
pub struct Capabilities {
    pub cgroup_v2: bool,
    pub cpu: bool,
    pub memory: bool,
    pub io: bool,
    pub pids: bool,
    pub writable_subtree_control: bool,
    pub storage_quota_verified: bool,
    pub execution_isolation_verified: bool,
}

fn disk(path: &Path) -> Option<(u64, u64)> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut avail = 0u64;
    let mut total = 0u64;
    let mut free = 0u64;
    let ok = unsafe { GetDiskFreeSpaceExW(wide.as_ptr(), &mut avail, &mut total, &mut free) };
    if ok == 0 { None } else { Some((avail, total)) }
}

fn host_memory_available() -> Option<u64> {
    let mut status: MemoryStatusEx = unsafe { std::mem::zeroed() };
    status.dw_length = std::mem::size_of::<MemoryStatusEx>() as u32;
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    if ok == 0 { None } else { Some(status.ull_avail_phys) }
}

pub fn sample_own(storage: &Path) -> Result<Sample> {
    let (available, total) = disk(storage).map(|(a, b)| (Some(a), Some(b))).unwrap_or((None, None));
    Ok(Sample {
        scope: "own_cgroup_not_worker".into(),
        cgroup_path: "windows-job-object".into(),
        timestamp_unix_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Invalid)?
            .as_millis()
            .try_into()
            .map_err(|_| Error::Invalid)?,
        cpu_usage_usec: None,
        memory_current_bytes: None,
        memory_peak_bytes: None,
        swap_current_bytes: None,
        pids_current: None,
        io_read_bytes: None,
        io_write_bytes: None,
        oom_kills: None,
        disk_available_bytes: available,
        disk_total_bytes: total,
        host_memory_available_bytes: host_memory_available(),
    })
}

pub fn capabilities() -> Result<Capabilities> {
    Ok(Capabilities {
        cgroup_v2: false,
        cpu: false,
        memory: true,
        io: false,
        pids: false,
        writable_subtree_control: false,
        storage_quota_verified: false,
        execution_isolation_verified: false,
    })
}

pub fn rate_per_second(previous: Option<u64>, current: Option<u64>, elapsed_ms: u64) -> Option<f64> {
    if elapsed_ms == 0 {
        return None;
    }
    Some(current?.checked_sub(previous?)? as f64 * 1000.0 / elapsed_ms as f64)
}

pub fn roots_overlap(a: &Path, b: &Path) -> Result<bool> {
    let a = fs::canonicalize(a)?;
    let b = fs::canonicalize(b)?;
    if a.parent().is_none() || b.parent().is_none() || !a.is_dir() || !b.is_dir() {
        return Err(Error::Invalid);
    }
    Ok(a.starts_with(&b) || b.starts_with(&a))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Alert {
    LowDisk,
    MemoryPressure,
    OomKill,
    UnknownDisk,
    UnknownMemory,
}

pub fn alerts(sample: &Sample, previous: Option<&Sample>, disk_reserve: u64, memory_reserve: u64) -> Vec<Alert> {
    let mut alerts = Vec::new();
    match sample.disk_available_bytes {
        Some(v) if v < disk_reserve => alerts.push(Alert::LowDisk),
        None => alerts.push(Alert::UnknownDisk),
        _ => {}
    }
    match sample.host_memory_available_bytes {
        Some(v) if v < memory_reserve => alerts.push(Alert::MemoryPressure),
        None => alerts.push(Alert::UnknownMemory),
        _ => {}
    }
    if previous
        .filter(|p| p.cgroup_path == sample.cgroup_path)
        .and_then(|p| p.oom_kills)
        .zip(sample.oom_kills)
        .is_some_and(|(a, b)| b > a)
    {
        alerts.push(Alert::OomKill)
    }
    alerts
}

#[derive(Debug, Serialize, Deserialize)]
pub struct KernelLimits {
    pub cgroup_path: String,
    pub cpu_max: Option<String>,
    pub memory_high: Option<String>,
    pub memory_max: Option<String>,
    pub swap_max: Option<String>,
    pub pids_max: Option<String>,
    pub io_weight: Option<String>,
    pub io_max: Option<String>,
}

pub fn kernel_limits() -> Result<KernelLimits> {
    Ok(KernelLimits {
        cgroup_path: "windows-job-object".into(),
        cpu_max: None,
        memory_high: None,
        memory_max: None,
        swap_max: None,
        pids_max: None,
        io_weight: None,
        io_max: None,
    })
}
