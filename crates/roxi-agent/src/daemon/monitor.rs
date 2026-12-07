use crate::{
    Error, Result,
    resources::{self, Alert, Sample},
};
use serde::{Deserialize, Serialize};
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use std::{
    fs::{File, OpenOptions},
    os::{
        fd::AsRawFd,
        unix::fs::{MetadataExt, OpenOptionsExt},
    },
    path::Path,
};
#[derive(Debug, Serialize, Deserialize)]
pub struct Observation {
    pub sample: Sample,
    pub active_alerts: Vec<Alert>,
    pub raised: Vec<Alert>,
    pub recovered: Vec<Alert>,
}
pub struct HostMonitor {
    pool: SqlitePool,
    _lock: File,
}
fn checked_file(path: &Path, create: bool) -> Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .write(create)
        .create(create)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let m = f.metadata()?;
    if !m.is_file() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 || m.nlink() != 1 {
        return Err(Error::Invalid);
    }
    Ok(f)
}
fn check_root(root: &Path) -> Result<()> {
    let m = std::fs::symlink_metadata(root)?;
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o077 != 0 {
        return Err(Error::Invalid);
    }
    Ok(())
}
impl HostMonitor {
    pub async fn open(root: &Path) -> Result<Self> {
        check_root(root)?;
        let path = root.join("host-monitor.sqlite");
        let lock = checked_file(&path, true)?;
        if unsafe { libc::flock(lock.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            return Err(Error::Conflict);
        }
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(path)
                    .pragma("max_page_count", "4096")
                    .pragma("journal_mode", "DELETE")
                    .pragma("synchronous", "FULL")
                    .busy_timeout(std::time::Duration::from_secs(3)),
            )
            .await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS observations(seq INTEGER PRIMARY KEY AUTOINCREMENT,body TEXT NOT NULL CHECK(length(body)<=16384))").execute(&pool).await?;
        Ok(Self { pool, _lock: lock })
    }
    pub async fn record(&self, sample: Sample, disk_reserve: u64, memory_reserve: u64) -> Result<i64> {
        if sample.scope != "own_cgroup_not_worker" {
            return Err(Error::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        let previous: Option<String> = sqlx::query_scalar("SELECT body FROM observations ORDER BY seq DESC LIMIT 1")
            .fetch_optional(&mut *tx)
            .await?;
        let prev: Option<Observation> = previous
            .map(|v| serde_json::from_str(&v).map_err(|_| Error::Invalid))
            .transpose()?;
        let alerts = resources::alerts(&sample, prev.as_ref().map(|p| &p.sample), disk_reserve, memory_reserve);
        let old = prev.as_ref().map(|p| p.active_alerts.as_slice()).unwrap_or_default();
        let raised = alerts
            .iter()
            .filter(|a| !old.contains(a) || **a == Alert::OomKill)
            .copied()
            .collect();
        let recovered = old
            .iter()
            .filter(|a| !alerts.contains(a) && **a != Alert::OomKill)
            .copied()
            .collect();
        let o = Observation {
            sample,
            active_alerts: alerts,
            raised,
            recovered,
        };
        let body = serde_json::to_string(&o).map_err(|_| Error::Invalid)?;
        if body.len() > 16384 {
            return Err(Error::Capacity);
        }
        let seq = sqlx::query("INSERT INTO observations(body) VALUES(?)")
            .bind(body)
            .execute(&mut *tx)
            .await?
            .last_insert_rowid();
        sqlx::query("DELETE FROM observations WHERE seq<=?")
            .bind(seq.saturating_sub(1000))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(seq)
    }
    pub async fn close(self) {
        self.pool.close().await;
    }
}
/// Read-only snapshot available while the monitor writer is running.
pub async fn history(root: &Path, after: i64, limit: u32) -> Result<Vec<(i64, Observation)>> {
    check_root(root)?;
    if after < 0 || !(1..=1000).contains(&limit) {
        return Err(Error::Invalid);
    }
    let path = root.join("host-monitor.sqlite");
    let _f = checked_file(&path, false)?;
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(
            SqliteConnectOptions::new()
                .filename(path)
                .read_only(true)
                .busy_timeout(std::time::Duration::from_secs(3)),
        )
        .await?;
    let rows: Vec<(i64, String)> = sqlx::query_as("SELECT seq,body FROM observations WHERE seq>? ORDER BY seq LIMIT ?")
        .bind(after)
        .bind(limit)
        .fetch_all(&pool)
        .await?;
    pool.close().await;
    rows.into_iter()
        .map(|(seq, body)| Ok((seq, serde_json::from_str(&body).map_err(|_| Error::Invalid)?)))
        .collect()
}
