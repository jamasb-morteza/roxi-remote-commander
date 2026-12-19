use crate::{Error, Result, platform};
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};
use std::{fs::File, path::Path};
use uuid::Uuid;
const MAX_JOBS: i64 = 10000;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JobIdentity {
    pub id: Uuid,
    pub project_id: Uuid,
    pub workspace_id: Uuid,
    pub actor_id: u64,
}
impl JobIdentity {
    fn validate(&self) -> Result<i64> {
        if self.id.is_nil() || self.project_id.is_nil() || self.workspace_id.is_nil() || self.actor_id == 0 {
            return Err(Error::Invalid);
        }
        i64::try_from(self.actor_id).map_err(|_| Error::Invalid)
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TerminalState {
    Succeeded,
    Failed,
    Cancelled,
}
impl TerminalState {
    fn as_str(self) -> &'static str {
        match self {
            Self::Succeeded => "succeeded",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub state: TerminalState,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
}
const DEFAULT_MAX_RECEIPT_BYTES: usize = 65_536;

impl Receipt {
    pub(crate) fn validate(&self) -> Result<()> {
        self.validate_with_limit(DEFAULT_MAX_RECEIPT_BYTES)
    }
    pub(crate) fn validate_with_limit(&self, max_bytes: usize) -> Result<()> {
        if self.stdout.len() + self.stderr.len() > max_bytes {
            return Err(Error::Capacity);
        }
        if self.state == TerminalState::Succeeded && self.exit_code != Some(0)
            || self.state == TerminalState::Failed && self.exit_code == Some(0)
            || self.state == TerminalState::Cancelled && self.exit_code.is_some()
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnreconciledReceipt {
    pub identity: JobIdentity,
    pub digest: String,
    pub receipt: Receipt,
}
#[derive(Debug)]
pub(crate) struct SandboxRuntime {
    pub(crate) job: JobIdentity,
    pub(crate) proof: String,
    pub(crate) run: Uuid,
    pub(crate) phase: String,
    pub(crate) container: Option<String>,
}
pub struct Journal {
    pool: SqlitePool,
    profile: Uuid,
    max_receipt_bytes: usize,
    _lock: File,
}
impl Journal {
    pub async fn open(dir: &Path, profile: Uuid) -> Result<Self> {
        Self::open_named(dir, profile, "journal.sqlite", DEFAULT_MAX_RECEIPT_BYTES).await
    }
    pub async fn open_process(dir: &Path, profile: Uuid) -> Result<Self> {
        let journal = Self::open_named(
            dir,
            profile,
            "process-journal.sqlite",
            crate::jobs::process::OWNER_SHELL_MAX_OUTPUT_BYTES as usize,
        )
        .await?;
        let mut tx = journal.pool.begin().await?;
        let version: i64 = sqlx::query_scalar("PRAGMA user_version").fetch_one(&mut *tx).await?;
        if version == 0 {
            sqlx::query("CREATE TABLE IF NOT EXISTS process_output_spool(job_id TEXT PRIMARY KEY REFERENCES jobs(id),stdout TEXT NOT NULL DEFAULT '',stderr TEXT NOT NULL DEFAULT '',CHECK(length(CAST(stdout AS BLOB))+length(CAST(stderr AS BLOB))<=64))").execute(&mut *tx).await?;
            sqlx::query("CREATE TABLE process_output_spool_next(job_id TEXT PRIMARY KEY REFERENCES jobs(id),stdout TEXT NOT NULL DEFAULT '',stderr TEXT NOT NULL DEFAULT '',CHECK(length(CAST(stdout AS BLOB))+length(CAST(stderr AS BLOB))<=128))").execute(&mut *tx).await?;
            sqlx::query("INSERT INTO process_output_spool_next SELECT job_id,stdout,stderr FROM process_output_spool")
                .execute(&mut *tx)
                .await?;
            sqlx::query("DROP TABLE process_output_spool").execute(&mut *tx).await?;
            sqlx::query("ALTER TABLE process_output_spool_next RENAME TO process_output_spool")
                .execute(&mut *tx)
                .await?;
            sqlx::query("PRAGMA user_version=1").execute(&mut *tx).await?;
        }
        if version <= 1 {
            sqlx::query("CREATE TABLE process_output_spool_v2(job_id TEXT PRIMARY KEY REFERENCES jobs(id),stdout TEXT NOT NULL DEFAULT '',stderr TEXT NOT NULL DEFAULT '',CHECK(length(CAST(stdout AS BLOB))+length(CAST(stderr AS BLOB))<=32768))").execute(&mut *tx).await?;
            sqlx::query("INSERT INTO process_output_spool_v2 SELECT job_id,stdout,stderr FROM process_output_spool")
                .execute(&mut *tx)
                .await?;
            sqlx::query("DROP TABLE process_output_spool").execute(&mut *tx).await?;
            sqlx::query("ALTER TABLE process_output_spool_v2 RENAME TO process_output_spool")
                .execute(&mut *tx)
                .await?;
            sqlx::query("PRAGMA user_version=2").execute(&mut *tx).await?;
        }
        if version <= 2 {
            sqlx::query("CREATE TABLE job_receipts_v3 (job_id TEXT PRIMARY KEY REFERENCES jobs(id),body TEXT NOT NULL CHECK(length(body)<=2621440))")
                .execute(&mut *tx)
                .await?;
            sqlx::query("INSERT INTO job_receipts_v3 SELECT job_id,body FROM job_receipts")
                .execute(&mut *tx)
                .await?;
            sqlx::query("DROP TABLE job_receipts").execute(&mut *tx).await?;
            sqlx::query("ALTER TABLE job_receipts_v3 RENAME TO job_receipts")
                .execute(&mut *tx)
                .await?;
            sqlx::query("PRAGMA user_version=3").execute(&mut *tx).await?;
        } else if version != 3 {
            return Err(Error::Invalid);
        }
        sqlx::query("CREATE TABLE IF NOT EXISTS process_sandbox_runtime(job_id TEXT PRIMARY KEY REFERENCES jobs(id),run_id TEXT UNIQUE NOT NULL,phase TEXT NOT NULL CHECK(phase IN ('staging','creating','created')),container_id TEXT,CHECK((phase='created' AND container_id IS NOT NULL AND length(container_id)=64) OR (phase<>'created' AND container_id IS NULL)))").execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(journal)
    }
    pub(crate) async fn record_sandbox_runtime(&self, job: JobIdentity, proof: &str, run: Uuid) -> Result<()> {
        let n=sqlx::query("INSERT INTO process_sandbox_runtime(job_id,run_id,phase) SELECT id,?,'staging' FROM jobs WHERE id=? AND project_id=? AND workspace_id=? AND actor_id=? AND digest=? AND state='running'")
            .bind(run.to_string()).bind(job.id.to_string()).bind(job.project_id.to_string()).bind(job.workspace_id.to_string()).bind(job.validate()?).bind(proof).execute(&self.pool).await?.rows_affected();
        if n != 1 {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    pub(crate) async fn advance_sandbox_runtime(
        &self,
        job: JobIdentity,
        proof: &str,
        run: Uuid,
        container: Option<&str>,
    ) -> Result<()> {
        if container.is_some_and(|id| id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit())) {
            return Err(Error::Invalid);
        }
        let (old, new) = if container.is_some() {
            ("creating", "created")
        } else {
            ("staging", "creating")
        };
        let n=sqlx::query("UPDATE process_sandbox_runtime SET phase=?,container_id=? WHERE job_id=? AND run_id=? AND phase=? AND EXISTS(SELECT 1 FROM jobs WHERE id=job_id AND project_id=? AND workspace_id=? AND actor_id=? AND digest=? AND state='running')")
            .bind(new).bind(container).bind(job.id.to_string()).bind(run.to_string()).bind(old).bind(job.project_id.to_string()).bind(job.workspace_id.to_string()).bind(job.validate()?).bind(proof).execute(&self.pool).await?.rows_affected();
        if n != 1 {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    pub(crate) async fn clear_sandbox_runtime(&self, job: JobIdentity, proof: &str, run: Uuid) -> Result<()> {
        let n=sqlx::query("DELETE FROM process_sandbox_runtime WHERE job_id=? AND run_id=? AND EXISTS(SELECT 1 FROM jobs WHERE id=job_id AND project_id=? AND workspace_id=? AND actor_id=? AND digest=? AND state IN ('running','unknown'))")
            .bind(job.id.to_string()).bind(run.to_string()).bind(job.project_id.to_string()).bind(job.workspace_id.to_string()).bind(job.validate()?).bind(proof).execute(&self.pool).await?.rows_affected();
        if n != 1 {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    pub(crate) async fn sandbox_runtimes(&self) -> Result<Vec<SandboxRuntime>> {
        let rows:Vec<(String,String,String,i64,String,String,String,Option<String>,String)>=sqlx::query_as(
            "SELECT j.id,j.project_id,j.workspace_id,j.actor_id,j.digest,r.run_id,r.phase,r.container_id,j.state FROM process_sandbox_runtime r JOIN jobs j ON j.id=r.job_id ORDER BY r.run_id LIMIT 3"
        ).fetch_all(&self.pool).await?;
        if rows.len() > 2 {
            return Err(Error::Isolation);
        }
        rows.into_iter()
            .map(|(id, project, workspace, actor, proof, run, phase, container, state)| {
                if state != "unknown" {
                    return Err(Error::Conflict);
                }
                let parse = |v: &str| Uuid::parse_str(v).map_err(|_| Error::Invalid);
                let job = JobIdentity {
                    id: parse(&id)?,
                    project_id: parse(&project)?,
                    workspace_id: parse(&workspace)?,
                    actor_id: u64::try_from(actor).map_err(|_| Error::Invalid)?,
                };
                job.validate()?;
                if proof.len() != 64 || !proof.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(Error::Invalid);
                }
                Ok(SandboxRuntime {
                    job,
                    proof,
                    run: parse(&run)?,
                    phase,
                    container,
                })
            })
            .collect()
    }
    /// One bounded, durable prefix per stream; no workspace file or raw host log.
    pub(crate) async fn append_process_output(
        &self,
        job: JobIdentity,
        digest: &str,
        stderr: bool,
        cursor: u32,
        data: &str,
        limit: u32,
    ) -> Result<()> {
        if data.len() > 32 || !data.is_ascii() || limit > 32768 || limit == 0 {
            return Err(Error::Invalid);
        }
        self.append_output(job, digest, stderr, cursor, data, limit.min(128))
            .await
    }
    pub(crate) async fn append_executable_output(
        &self,
        job: JobIdentity,
        digest: &str,
        stderr: bool,
        cursor: u32,
        data: &str,
        limit: u32,
    ) -> Result<()> {
        self.append_output(job, digest, stderr, cursor, data, limit).await
    }
    async fn append_output(
        &self,
        job: JobIdentity,
        digest: &str,
        stderr: bool,
        cursor: u32,
        data: &str,
        limit: u32,
    ) -> Result<()> {
        let actor = job.validate()?;
        if data.is_empty() || data.len() > 4096 || data.contains('\0') || limit > 32768 || limit == 0 {
            return Err(Error::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        let id = job.id.to_string();
        let scoped=sqlx::query_scalar::<_,i64>("SELECT count(*) FROM jobs WHERE id=? AND project_id=? AND workspace_id=? AND actor_id=? AND digest=? AND state='running'")
            .bind(&id).bind(job.project_id.to_string()).bind(job.workspace_id.to_string()).bind(actor).bind(digest).fetch_one(&mut *tx).await?;
        if scoped != 1 {
            return Err(Error::Conflict);
        }
        sqlx::query("INSERT OR IGNORE INTO process_output_spool(job_id) VALUES(?)")
            .bind(&id)
            .execute(&mut *tx)
            .await?;
        let (mut out, mut err): (String, String) =
            sqlx::query_as("SELECT stdout,stderr FROM process_output_spool WHERE job_id=?")
                .bind(&id)
                .fetch_one(&mut *tx)
                .await?;
        let target = if stderr { &mut err } else { &mut out };
        if target.len() != cursor as usize {
            return Err(Error::Conflict);
        }
        target.push_str(data);
        if out.len() + err.len() > limit as usize {
            return Err(Error::Capacity);
        }
        sqlx::query("UPDATE process_output_spool SET stdout=?,stderr=? WHERE job_id=?")
            .bind(out)
            .bind(err)
            .bind(id)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn process_spool(&self, job: JobIdentity, digest: &str) -> Result<Option<(String, String)>> {
        let actor = job.validate()?;
        Ok(sqlx::query_as("SELECT s.stdout,s.stderr FROM process_output_spool s JOIN jobs j ON j.id=s.job_id WHERE j.id=? AND j.project_id=? AND j.workspace_id=? AND j.actor_id=? AND j.digest=?")
            .bind(job.id.to_string()).bind(job.project_id.to_string()).bind(job.workspace_id.to_string()).bind(actor).bind(digest).fetch_optional(&self.pool).await?)
    }
    pub async fn open_mutation(dir: &Path, profile: Uuid) -> Result<Self> {
        let journal = Self::open_named(dir, profile, "mutation-journal.sqlite", DEFAULT_MAX_RECEIPT_BYTES).await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS mutation_commit_grants (job_id TEXT PRIMARY KEY REFERENCES jobs(id),created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')))")
            .execute(&journal.pool).await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS mutation_staging (job_id TEXT PRIMARY KEY REFERENCES jobs(id),body TEXT NOT NULL CHECK(length(body)<=16384))")
            .execute(&journal.pool).await?;
        Ok(journal)
    }
    #[cfg(target_os = "linux")]
    pub(crate) async fn record_stage(
        &self,
        job: JobIdentity,
        record: &crate::filesystem::staging::StageRecord,
    ) -> Result<()> {
        let actor = job.validate()?;
        let body = serde_json::to_string(record).map_err(|_| Error::Invalid)?;
        let n=sqlx::query("INSERT INTO mutation_staging(job_id,body) SELECT j.id,? FROM jobs j JOIN mutation_commit_grants g ON g.job_id=j.id WHERE j.id=? AND j.project_id=? AND j.workspace_id=? AND j.actor_id=? AND j.state='running'")
            .bind(body).bind(job.id.to_string()).bind(job.project_id.to_string()).bind(job.workspace_id.to_string()).bind(actor)
            .execute(&self.pool).await?.rows_affected();
        if n != 1 {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    #[cfg(target_os = "linux")]
    pub(crate) async fn clear_stage(
        &self,
        job: JobIdentity,
        record: &crate::filesystem::staging::StageRecord,
    ) -> Result<()> {
        let body = serde_json::to_string(record).map_err(|_| Error::Invalid)?;
        let n = sqlx::query("DELETE FROM mutation_staging WHERE job_id=? AND body=?")
            .bind(job.id.to_string())
            .bind(body)
            .execute(&self.pool)
            .await?
            .rows_affected();
        if n != 1 {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    /// Called only during exclusive profile journal recovery, never during a live worker.
    pub(crate) async fn recover_staging(&self) -> Result<usize> {
        #[cfg(not(target_os = "linux"))]
        {
            return Ok(0);
        }
        #[cfg(target_os = "linux")]
        {
            let rows: Vec<(String, String)> =
                sqlx::query_as("SELECT job_id,body FROM mutation_staging ORDER BY job_id LIMIT 33")
                    .fetch_all(&self.pool)
                    .await?;
            if rows.len() > 32 {
                return Err(Error::Capacity);
            }
            let count = rows.len();
            for (id, body) in rows {
                let record: crate::filesystem::staging::StageRecord =
                    serde_json::from_str(&body).map_err(|_| Error::Invalid)?;
                tokio::task::spawn_blocking(move || record.cleanup())
                    .await
                    .map_err(|_| Error::Isolation)??;
                let n = sqlx::query("DELETE FROM mutation_staging WHERE job_id=? AND body=?")
                    .bind(id)
                    .bind(body)
                    .execute(&self.pool)
                    .await?
                    .rows_affected();
                if n != 1 {
                    return Err(Error::Conflict);
                }
            }
            Ok(count)
        }
    }
    async fn open_named(dir: &Path, profile: Uuid, filename: &str, max_receipt_bytes: usize) -> Result<Self> {
        platform::check_private_dir(dir)?;
        if dir.file_name().and_then(|v| v.to_str()) != Some(profile.to_string().as_str()) {
            return Err(Error::Invalid);
        }
        let path = dir.join(filename);
        let f = platform::open_private_file(&path, true, true)?;
        platform::lock_exclusive_nonblocking(&f)?;

        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(path)
                    .foreign_keys(true)
                    .pragma("max_page_count", "8192")
                    .pragma("journal_mode", "DELETE")
                    .pragma("synchronous", "FULL")
                    .busy_timeout(std::time::Duration::from_secs(3)),
            )
            .await?;
        sqlx::query("PRAGMA max_page_count=8192").execute(&pool).await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS metadata (id INTEGER PRIMARY KEY CHECK(id=1),profile TEXT NOT NULL)")
            .execute(&pool)
            .await?;
        sqlx::query("INSERT OR IGNORE INTO metadata(id,profile) VALUES(1,?)")
            .bind(profile.to_string())
            .execute(&pool)
            .await?;
        let bound: String = sqlx::query_scalar("SELECT profile FROM metadata WHERE id=1")
            .fetch_one(&pool)
            .await?;
        if bound != profile.to_string() {
            return Err(Error::Invalid);
        }
        sqlx::query("CREATE TABLE IF NOT EXISTS jobs (id TEXT PRIMARY KEY,project_id TEXT NOT NULL,workspace_id TEXT NOT NULL,actor_id INTEGER NOT NULL CHECK(actor_id>0),digest TEXT NOT NULL,state TEXT NOT NULL CHECK(state IN ('accepted','running','unknown','succeeded','failed','cancelled')),reconciled INTEGER NOT NULL DEFAULT 0)").execute(&pool).await?;
        let columns: Vec<String> = sqlx::query_scalar("SELECT name FROM pragma_table_info('jobs')")
            .fetch_all(&pool)
            .await?;
        if !columns.iter().any(|name| name == "reconciled") {
            sqlx::query("ALTER TABLE jobs ADD COLUMN reconciled INTEGER NOT NULL DEFAULT 0")
                .execute(&pool)
                .await?;
        }
        sqlx::query("CREATE INDEX IF NOT EXISTS jobs_actor_scope ON jobs(project_id,actor_id,state)")
            .execute(&pool)
            .await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS metrics (seq INTEGER PRIMARY KEY AUTOINCREMENT,body TEXT NOT NULL CHECK(length(body)<=16384))").execute(&pool).await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS job_receipts (job_id TEXT PRIMARY KEY REFERENCES jobs(id),body TEXT NOT NULL CHECK(length(body)<=400000))").execute(&pool).await?;
        sqlx::query("CREATE TABLE IF NOT EXISTS job_audit (seq INTEGER PRIMARY KEY AUTOINCREMENT,job_id TEXT NOT NULL REFERENCES jobs(id),event TEXT NOT NULL CHECK(event IN ('accepted','running','unknown','succeeded','failed','cancelled')),created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')))").execute(&pool).await?;
        sqlx::query("CREATE INDEX IF NOT EXISTS job_audit_job_seq ON job_audit(job_id,seq)")
            .execute(&pool)
            .await?;
        Ok(Self {
            pool,
            profile,
            max_receipt_bytes,
            _lock: f,
        })
    }
    pub async fn close(self) {
        self.pool.close().await;
    }
    pub fn profile(&self) -> Uuid {
        self.profile
    }
    /// Only the execution owner may call this on startup, never on a socket reconnect.
    pub async fn recover_after_process_restart(&self) -> Result<u64> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO job_audit(job_id,event) SELECT id,'unknown' FROM jobs WHERE state IN ('accepted','running')",
        )
        .execute(&mut *tx)
        .await?;
        let n = sqlx::query("UPDATE jobs SET state='unknown' WHERE state IN ('accepted','running')")
            .execute(&mut *tx)
            .await?
            .rows_affected();
        tx.commit().await?;
        Ok(n)
    }
    pub async fn accept(&self, job: JobIdentity, digest: &str) -> Result<String> {
        self.accept_inner(job, digest, false).await
    }
    /// Unlike the legacy idempotent accept, never authorize execution of an existing ID.
    pub async fn accept_new(&self, job: JobIdentity, digest: &str) -> Result<()> {
        self.accept_inner(job, digest, true).await.map(|_| ())
    }
    async fn accept_inner(&self, job: JobIdentity, digest: &str, fresh: bool) -> Result<String> {
        let actor = job.validate()?;
        if digest.len() != 64 || !digest.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Error::Invalid);
        }
        let digest = digest.to_ascii_lowercase();
        let id = job.id.to_string();
        let project = job.project_id.to_string();
        let workspace = job.workspace_id.to_string();
        let mut tx = self.pool.begin().await?;
        let existing: Option<(String, String, i64, String, String)> =
            sqlx::query_as("SELECT project_id,workspace_id,actor_id,digest,state FROM jobs WHERE id=?")
                .bind(&id)
                .fetch_optional(&mut *tx)
                .await?;
        if let Some((p, w, a, old, state)) = existing {
            if fresh || p != project || w != workspace || a != actor || old != digest {
                return Err(Error::Conflict);
            }
            tx.commit().await?;
            return Ok(state);
        }
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM jobs")
            .fetch_one(&mut *tx)
            .await?;
        if count >= MAX_JOBS {
            return Err(Error::Capacity);
        }
        sqlx::query("INSERT INTO jobs(id,project_id,workspace_id,actor_id,digest,state) VALUES(?,?,?,?,?,'accepted')")
            .bind(id)
            .bind(project)
            .bind(workspace)
            .bind(actor)
            .bind(digest)
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO job_audit(job_id,event) VALUES(?,'accepted')")
            .bind(job.id.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok("accepted".into())
    }
    pub async fn mark_running(&self, job: JobIdentity) -> Result<()> {
        let actor = job.validate()?;
        let mut tx = self.pool.begin().await?;
        let n=sqlx::query("UPDATE jobs SET state='running' WHERE id=? AND project_id=? AND workspace_id=? AND actor_id=? AND state='accepted'").bind(job.id.to_string()).bind(job.project_id.to_string()).bind(job.workspace_id.to_string()).bind(actor).execute(&mut *tx).await?.rows_affected();
        if n != 1 {
            return Err(Error::Conflict);
        }
        sqlx::query("INSERT INTO job_audit(job_id,event) VALUES(?,'running')")
            .bind(job.id.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
    /// One-use durable authorization, committed before releasing the mutation
    /// worker's side-effect gate. A lost response after this is not cancellation.
    pub(crate) async fn authorize_mutation(&self, job: JobIdentity, digest: &str) -> Result<()> {
        let actor = job.validate()?;
        let mut tx = self.pool.begin().await?;
        let n = sqlx::query("INSERT INTO mutation_commit_grants(job_id) SELECT id FROM jobs WHERE id=? AND project_id=? AND workspace_id=? AND actor_id=? AND digest=? AND state='running' ON CONFLICT(job_id) DO NOTHING")
            .bind(job.id.to_string()).bind(job.project_id.to_string()).bind(job.workspace_id.to_string())
            .bind(actor).bind(digest).execute(&mut *tx).await?.rows_affected();
        if n != 1 {
            return Err(Error::Conflict);
        }
        tx.commit().await?;
        Ok(())
    }
    pub async fn mutation_authorized(&self, job: JobIdentity) -> Result<bool> {
        let actor = job.validate()?;
        Ok(sqlx::query_scalar::<_, i64>("SELECT count(*) FROM mutation_commit_grants g JOIN jobs j ON j.id=g.job_id WHERE j.id=? AND j.project_id=? AND j.workspace_id=? AND j.actor_id=?")
            .bind(job.id.to_string()).bind(job.project_id.to_string()).bind(job.workspace_id.to_string())
            .bind(actor).fetch_one(&self.pool).await? == 1)
    }
    /// Only a trusted local execution owner may submit a verified terminal result.
    /// Unknown outcomes cannot be overwritten by this method.
    pub async fn complete(&self, job: JobIdentity, receipt: &Receipt) -> Result<()> {
        let actor = job.validate()?;
        receipt.validate_with_limit(self.max_receipt_bytes)?;
        let mut tx = self.pool.begin().await?;
        let state: Option<String> =
            sqlx::query_scalar("SELECT state FROM jobs WHERE id=? AND project_id=? AND workspace_id=? AND actor_id=?")
                .bind(job.id.to_string())
                .bind(job.project_id.to_string())
                .bind(job.workspace_id.to_string())
                .bind(actor)
                .fetch_optional(&mut *tx)
                .await?;
        let state = state.ok_or(Error::Invalid)?;
        let body = serde_json::to_string(receipt).map_err(|_| Error::Invalid)?;
        if state == receipt.state.as_str() {
            let existing: Option<String> = sqlx::query_scalar("SELECT body FROM job_receipts WHERE job_id=?")
                .bind(job.id.to_string())
                .fetch_optional(&mut *tx)
                .await?;
            if existing.as_deref() != Some(&body) {
                return Err(Error::Conflict);
            }
            tx.commit().await?;
            return Ok(());
        }
        if state != "running" && !(state == "accepted" && receipt.state == TerminalState::Cancelled) {
            return Err(Error::Conflict);
        }
        sqlx::query("INSERT INTO job_receipts(job_id,body) VALUES(?,?)")
            .bind(job.id.to_string())
            .bind(body)
            .execute(&mut *tx)
            .await?;
        sqlx::query("UPDATE jobs SET state=? WHERE id=?")
            .bind(receipt.state.as_str())
            .bind(job.id.to_string())
            .execute(&mut *tx)
            .await?;
        sqlx::query("INSERT INTO job_audit(job_id,event) VALUES(?,?)")
            .bind(job.id.to_string())
            .bind(receipt.state.as_str())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
    /// Fence one ambiguous operation, without disturbing another worker in this journal.
    pub async fn mark_unknown(&self, job: JobIdentity) -> Result<()> {
        let actor = job.validate()?;
        let mut tx = self.pool.begin().await?;
        let n = sqlx::query("UPDATE jobs SET state='unknown' WHERE id=? AND project_id=? AND workspace_id=? AND actor_id=? AND state IN ('accepted','running')")
            .bind(job.id.to_string()).bind(job.project_id.to_string()).bind(job.workspace_id.to_string()).bind(actor)
            .execute(&mut *tx).await?.rows_affected();
        if n == 1 {
            sqlx::query("INSERT INTO job_audit(job_id,event) VALUES(?,'unknown')")
                .bind(job.id.to_string())
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn unknown_bound(&self, job: JobIdentity, digest: &str) -> Result<bool> {
        let actor = job.validate()?;
        Ok(sqlx::query_scalar::<_,i64>("SELECT count(*) FROM jobs WHERE id=? AND project_id=? AND workspace_id=? AND actor_id=? AND digest=? AND state='unknown'")
            .bind(job.id.to_string()).bind(job.project_id.to_string()).bind(job.workspace_id.to_string()).bind(actor).bind(digest).fetch_one(&self.pool).await?==1)
    }
    pub async fn receipt_bound(&self, job: JobIdentity, digest: &str) -> Result<Option<Receipt>> {
        let actor = job.validate()?;
        let body:Option<String>=sqlx::query_scalar("SELECT r.body FROM job_receipts r JOIN jobs j ON j.id=r.job_id WHERE j.id=? AND j.project_id=? AND j.workspace_id=? AND j.actor_id=? AND j.digest=?").bind(job.id.to_string()).bind(job.project_id.to_string()).bind(job.workspace_id.to_string()).bind(actor).bind(digest).fetch_optional(&self.pool).await?;
        body.map(|v| serde_json::from_str(&v).map_err(|_| Error::Invalid))
            .transpose()
    }
    pub async fn receipt(&self, job: JobIdentity) -> Result<Option<Receipt>> {
        let actor = job.validate()?;
        let body:Option<String>=sqlx::query_scalar("SELECT r.body FROM job_receipts r JOIN jobs j ON j.id=r.job_id WHERE j.id=? AND j.project_id=? AND j.workspace_id=? AND j.actor_id=?").bind(job.id.to_string()).bind(job.project_id.to_string()).bind(job.workspace_id.to_string()).bind(actor).fetch_optional(&self.pool).await?;
        body.map(|v| serde_json::from_str(&v).map_err(|_| Error::Invalid))
            .transpose()
    }
    pub async fn audit(&self, job: JobIdentity) -> Result<Vec<(i64, String, String)>> {
        let actor = job.validate()?;
        Ok(sqlx::query_as("SELECT a.seq,a.event,a.created_at FROM job_audit a JOIN jobs j ON j.id=a.job_id WHERE j.id=? AND j.project_id=? AND j.workspace_id=? AND j.actor_id=? ORDER BY a.seq LIMIT 16").bind(job.id.to_string()).bind(job.project_id.to_string()).bind(job.workspace_id.to_string()).bind(actor).fetch_all(&self.pool).await?)
    }
    pub async fn unresolved(&self, project: Uuid, actor: u64, limit: u32) -> Result<Vec<(String, String, String)>> {
        let actor = i64::try_from(actor).map_err(|_| Error::Invalid)?;
        if project.is_nil() || actor <= 0 || !(1..=1000).contains(&limit) {
            return Err(Error::Invalid);
        }
        Ok(sqlx::query_as("SELECT id,digest,state FROM jobs WHERE project_id=? AND actor_id=? AND state IN ('accepted','running','unknown') ORDER BY id LIMIT ?").bind(project.to_string()).bind(actor).bind(limit).fetch_all(&self.pool).await?)
    }
    pub async fn unreconciled_receipts(&self) -> Result<Vec<UnreconciledReceipt>> {
        self.receipt_page(None, 1000).await
    }
    pub async fn unreconciled_page(&self, after: Option<Uuid>, limit: u32) -> Result<Vec<UnreconciledReceipt>> {
        if !(1..=32).contains(&limit) {
            return Err(Error::Invalid);
        }
        self.receipt_page(after, limit).await
    }
    async fn receipt_page(&self, after: Option<Uuid>, limit: u32) -> Result<Vec<UnreconciledReceipt>> {
        let cursor = after.map(|id| id.to_string()).unwrap_or_default();
        let rows: Vec<(String, String, String, i64, String, String)> = sqlx::query_as(
            "SELECT j.id,j.project_id,j.workspace_id,j.actor_id,j.digest,r.body FROM jobs j JOIN job_receipts r ON r.job_id=j.id WHERE j.reconciled=0 AND j.state IN ('succeeded','failed','cancelled') AND j.id>? ORDER BY j.id LIMIT ?",
        ).bind(cursor).bind(limit).fetch_all(&self.pool).await?;
        rows.into_iter()
            .map(|(id, project_id, workspace_id, actor_id, digest, body)| {
                Ok(UnreconciledReceipt {
                    identity: JobIdentity {
                        id: Uuid::parse_str(&id).map_err(|_| Error::Invalid)?,
                        project_id: Uuid::parse_str(&project_id).map_err(|_| Error::Invalid)?,
                        workspace_id: Uuid::parse_str(&workspace_id).map_err(|_| Error::Invalid)?,
                        actor_id: u64::try_from(actor_id).map_err(|_| Error::Invalid)?,
                    },
                    digest,
                    receipt: serde_json::from_str(&body).map_err(|_| Error::Invalid)?,
                })
            })
            .collect()
    }
    pub async fn unknown_jobs(&self) -> Result<Vec<JobIdentity>> {
        let rows: Vec<(String, String, String, i64)> = sqlx::query_as(
            "SELECT id,project_id,workspace_id,actor_id FROM jobs WHERE state='unknown' ORDER BY id LIMIT 1000",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|(id, project_id, workspace_id, actor_id)| {
                Ok(JobIdentity {
                    id: Uuid::parse_str(&id).map_err(|_| Error::Invalid)?,
                    project_id: Uuid::parse_str(&project_id).map_err(|_| Error::Invalid)?,
                    workspace_id: Uuid::parse_str(&workspace_id).map_err(|_| Error::Invalid)?,
                    actor_id: u64::try_from(actor_id).map_err(|_| Error::Invalid)?,
                })
            })
            .collect()
    }
    pub async fn mark_reconciled(&self, job_id: Uuid) -> Result<()> {
        if job_id.is_nil() {
            return Err(Error::Invalid);
        }
        let n = sqlx::query("UPDATE jobs SET reconciled=1 WHERE id=? AND state IN ('succeeded','failed','cancelled')")
            .bind(job_id.to_string())
            .execute(&self.pool)
            .await?
            .rows_affected();
        if n != 1 {
            return Err(Error::Conflict);
        }
        Ok(())
    }
    pub async fn append_metric(&self, sample: &crate::resources::Sample) -> Result<i64> {
        self.append_metrics(std::slice::from_ref(sample)).await
    }
    /// A bounded batch reduces sync/write amplification. Returns the last durable sequence.
    pub async fn append_metrics(&self, samples: &[crate::resources::Sample]) -> Result<i64> {
        if samples.is_empty() || samples.len() > 128 {
            return Err(Error::Capacity);
        }
        let mut tx = self.pool.begin().await?;
        let mut seq = 0;
        for sample in samples {
            let body = serde_json::to_string(sample).map_err(|_| Error::Invalid)?;
            if body.len() > 16384 {
                return Err(Error::Capacity);
            }
            seq = sqlx::query("INSERT INTO metrics(body) VALUES(?)")
                .bind(body)
                .execute(&mut *tx)
                .await?
                .last_insert_rowid();
        }
        sqlx::query("DELETE FROM metrics WHERE seq<=?")
            .bind(seq.saturating_sub(1000))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(seq)
    }
    pub async fn metric_page(&self, after: i64, limit: u32) -> Result<Vec<(i64, String)>> {
        if after < 0 || !(1..=1000).contains(&limit) {
            return Err(Error::Invalid);
        }
        Ok(
            sqlx::query_as("SELECT seq,body FROM metrics WHERE seq>? ORDER BY seq LIMIT ?")
                .bind(after)
                .bind(limit)
                .fetch_all(&self.pool)
                .await?,
        )
    }
}
