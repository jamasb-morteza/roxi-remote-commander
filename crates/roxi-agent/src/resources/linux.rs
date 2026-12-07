//! Read-only Linux accounting; absence is unknown, not zero. No cgroup mutation.
use crate::{Error, Result};
use serde::{Deserialize, Serialize};
use std::{
    ffi::CString,
    fs,
    os::unix::ffi::OsStrExt,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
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
fn safe_cgroup(relative: &Path) -> Result<PathBuf> {
    if relative.is_absolute() || relative.components().any(|x| !matches!(x, Component::Normal(_))) {
        return Err(Error::Invalid);
    }
    let root = Path::new("/sys/fs/cgroup");
    let path = fs::canonicalize(root.join(relative))?;
    if !path.starts_with(root) {
        return Err(Error::Invalid);
    }
    Ok(path)
}
pub fn own_cgroup() -> Result<PathBuf> {
    let s = fs::read_to_string("/proc/self/cgroup")?;
    let v = s.lines().find_map(|s| s.strip_prefix("0::/")).ok_or(Error::Isolation)?;
    safe_cgroup(Path::new(v))
}
fn number(path: &Path) -> Option<u64> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}
fn named(path: &Path, key: &str) -> Option<u64> {
    let text = fs::read_to_string(path).ok()?;
    text.lines().find_map(|l| {
        let mut p = l.split_whitespace();
        if p.next()? == key { p.next()?.parse().ok() } else { None }
    })
}
fn io_total(path: &Path, key: &str) -> Option<u64> {
    let text = fs::read_to_string(path).ok()?;
    let mut total = 0u64;
    let mut found = false;
    for word in text.split_whitespace() {
        if let Some(value) = word.strip_prefix(key) {
            total = total.checked_add(value.parse::<u64>().ok()?)?;
            found = true;
        }
    }
    found.then_some(total)
}
fn disk(path: &Path) -> Option<(u64, u64)> {
    let c = CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut value = std::mem::MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(c.as_ptr(), value.as_mut_ptr()) } != 0 {
        return None;
    }
    let v = unsafe { value.assume_init() };
    Some((v.f_bavail.checked_mul(v.f_frsize)?, v.f_blocks.checked_mul(v.f_frsize)?))
}
pub fn sample_own(storage: &Path) -> Result<Sample> {
    let dir = own_cgroup()?;
    let (available, total) = disk(storage).map(|(a, b)| (Some(a), Some(b))).unwrap_or((None, None));
    let host_mem = named(Path::new("/proc/meminfo"), "MemAvailable:").and_then(|k| k.checked_mul(1024));
    Ok(Sample {
        scope: "own_cgroup_not_worker".into(),
        cgroup_path: dir.to_string_lossy().into_owned(),
        timestamp_unix_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| Error::Invalid)?
            .as_millis()
            .try_into()
            .map_err(|_| Error::Invalid)?,
        cpu_usage_usec: named(&dir.join("cpu.stat"), "usage_usec"),
        memory_current_bytes: number(&dir.join("memory.current")),
        memory_peak_bytes: number(&dir.join("memory.peak")),
        swap_current_bytes: number(&dir.join("memory.swap.current")),
        pids_current: number(&dir.join("pids.current")),
        io_read_bytes: io_total(&dir.join("io.stat"), "rbytes="),
        io_write_bytes: io_total(&dir.join("io.stat"), "wbytes="),
        oom_kills: named(&dir.join("memory.events"), "oom_kill"),
        disk_available_bytes: available,
        disk_total_bytes: total,
        host_memory_available_bytes: host_mem,
    })
}
pub fn capabilities() -> Result<Capabilities> {
    let dir = own_cgroup()?;
    let controllers = fs::read_to_string(dir.join("cgroup.controllers")).unwrap_or_default();
    let has = |c| controllers.split_whitespace().any(|v| v == c);
    let target = CString::new(dir.join("cgroup.subtree_control").as_os_str().as_bytes()).map_err(|_| Error::Invalid)?;
    Ok(Capabilities {
        cgroup_v2: true,
        cpu: has("cpu"),
        memory: has("memory"),
        io: has("io"),
        pids: has("pids"),
        writable_subtree_control: unsafe { libc::access(target.as_ptr(), libc::W_OK) } == 0,
        storage_quota_verified: false,
        execution_isolation_verified: false,
    })
}
/// Resource deltas are absent after reset, reboot or missing counters.
pub fn rate_per_second(previous: Option<u64>, current: Option<u64>, elapsed_ms: u64) -> Option<f64> {
    if elapsed_ms == 0 {
        return None;
    }
    Some(current?.checked_sub(previous?)? as f64 * 1000.0 / elapsed_ms as f64)
}
/// Detect overlap of already canonical paths locally. Not a filesystem sandbox or race-safe lease.
pub fn roots_overlap(a: &Path, b: &Path) -> Result<bool> {
    let a = fs::canonicalize(a)?;
    let b = fs::canonicalize(b)?;
    if a == Path::new("/") || b == Path::new("/") || !a.is_dir() || !b.is_dir() {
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
    let dir = own_cgroup()?;
    let read = |name: &str| fs::read_to_string(dir.join(name)).ok().map(|v| v.trim().to_owned());
    Ok(KernelLimits {
        cgroup_path: dir.to_string_lossy().into_owned(),
        cpu_max: read("cpu.max"),
        memory_high: read("memory.high"),
        memory_max: read("memory.max"),
        swap_max: read("memory.swap.max"),
        pids_max: read("pids.max"),
        io_weight: read("io.weight"),
        io_max: read("io.max"),
    })
}
