//! Local operator pilot only. Never converts an admitted Hub request into
//! executable authority. The fixed recipe has no caller-supplied program.
use crate::{
    Error, Result,
    filesystem::Workspace,
    journal::{JobIdentity, Journal, Receipt},
    process::process_worker::{NativeProcessBackend, ProcessControl},
    profiles::Store,
};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};
use uuid::Uuid;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ProcessRecipe {
    WorkspaceProbeV1,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProcessRequest {
    StartProcess {
        recipe: ProcessRecipe,
        cwd: String,
        runtime_ms: u32,
        output_limit_bytes: u32,
    },
}
impl ProcessRequest {
    pub(crate) fn parameters(&self) -> (&str, u32, u32) {
        match self {
            Self::StartProcess {
                cwd,
                runtime_ms,
                output_limit_bytes,
                ..
            } => (cwd, *runtime_ms, *output_limit_bytes),
        }
    }
    pub fn validate(&self) -> Result<()> {
        let (cwd, runtime, output) = self.parameters();
        if (cwd != "." && !crate::filesystem::valid_directory_path(cwd))
            || !(100..=8000).contains(&runtime)
            || !(1..=32768).contains(&output)
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

pub(crate) struct PreparedProcess {
    pub(crate) request: ProcessRequest,
    root_path: PathBuf,
    root: Workspace,
    pub(crate) cwd: Workspace,
}
impl PreparedProcess {
    pub(crate) fn new(root: &Path, request: ProcessRequest) -> Result<Self> {
        request.validate()?;
        if !root.is_absolute() || root.to_str().is_none() || root.canonicalize()? != root {
            return Err(Error::Invalid);
        }
        let pinned = Workspace::open(root)?;
        let cwd = Workspace::from_pinned_fd(pinned.open_directory(request.parameters().0)?.into())?;
        Ok(Self {
            request,
            root_path: root.into(),
            root: pinned,
            cwd,
        })
    }
    pub(crate) fn revalidate(&self) -> Result<()> {
        if self.root_path.canonicalize()? != self.root_path {
            return Err(Error::Conflict);
        }
        let root = Workspace::open(&self.root_path)?;
        let cwd = Workspace::from_pinned_fd(root.open_directory(self.request.parameters().0)?.into())?;
        for (old, new) in [(&self.root, &root), (&self.cwd, &cwd)] {
            if old.lease_identity()? != new.lease_identity()? || old.lease_mount_id()? != new.lease_mount_id()? {
                return Err(Error::Conflict);
            }
        }
        Ok(())
    }
    fn approval(
        &self,
        profile: Uuid,
        job: JobIdentity,
        executable: &crate::process::process_worker::ExecutableIdentity,
    ) -> Result<Approval> {
        if profile.is_nil()
            || job.id.is_nil()
            || job.project_id.is_nil()
            || job.workspace_id.is_nil()
            || job.actor_id == 0
            || job.actor_id > i64::MAX as u64
        {
            return Err(Error::Invalid);
        }
        let body = serde_json::json!({"contract":"roxi-local-process-v1","profile":profile,
            "job":job.id,"project":job.project_id,"workspace":job.workspace_id,"actor":job.actor_id,
            "root":self.root_path,"root_identity":self.root.lease_identity()?,"root_mount":self.root.lease_mount_id()?,
            "cwd_identity":self.cwd.lease_identity()?,"cwd_mount":self.cwd.lease_mount_id()?,
            "operation":self.request,"executable":executable});
        let digest = hex::encode(ring::digest::digest(
            &ring::digest::SHA256,
            &serde_json::to_vec(&body).map_err(|_| Error::Invalid)?,
        ));
        Ok(Approval { body, digest })
    }
}
#[derive(Debug, Serialize)]
pub struct Approval {
    pub body: serde_json::Value,
    pub digest: String,
}

pub struct LocalProcessOwner {
    store: Arc<Store>,
    backend: Arc<NativeProcessBackend>,
    slot: Arc<tokio::sync::Semaphore>,
}
impl LocalProcessOwner {
    pub fn new(store: Store, binary: &Path) -> Result<Self> {
        Ok(Self {
            store: Arc::new(store),
            backend: Arc::new(NativeProcessBackend::new(binary)?),
            slot: Arc::new(tokio::sync::Semaphore::new(1)),
        })
    }
    pub async fn execute(
        &self,
        profile: Uuid,
        job: JobIdentity,
        root: &Path,
        request: ProcessRequest,
        control: Arc<ProcessControl>,
        approve: impl FnOnce(&Approval) -> Result<()>,
    ) -> Result<Receipt> {
        self.execute_inner(profile, job, root, request, control, approve, |_| Ok(()))
            .await
    }

    pub(crate) async fn execute_inner(
        &self,
        profile: Uuid,
        job: JobIdentity,
        root: &Path,
        request: ProcessRequest,
        control: Arc<ProcessControl>,
        approve: impl FnOnce(&Approval) -> Result<()>,
        ready: impl FnOnce(&crate::process::read_worker::Evidence) -> Result<()> + Send + 'static,
    ) -> Result<Receipt> {
        let slot = self.slot.clone().try_acquire_owned().map_err(|_| Error::Capacity)?;
        self.store.load(profile)?;
        let prepared = PreparedProcess::new(root, request)?;
        let executable = self.backend.identity()?;
        let approval = prepared.approval(profile, job, &executable)?;
        approve(&approval)?;
        prepared.revalidate()?;
        let journal = Journal::open_process(&self.store.profile_dir(profile), profile).await?;
        journal.recover_after_process_restart().await?;
        journal.accept_new(job, &approval.digest).await?;
        journal.mark_running(job).await?;
        let store = self.store.clone();
        let backend = self.backend.clone();
        let runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let outcome = backend.run(prepared, &store, &executable, &control, ready);
            runtime.block_on(async {
                let receipt = match outcome {
                    Ok(r) => r,
                    Err(_) => {
                        let _ = journal.mark_unknown(job).await;
                        return Err(Error::ProcessOutcomeUnknown);
                    }
                };
                if journal.complete(job, &receipt).await.is_err() {
                    let _ = journal.mark_unknown(job).await;
                    return Err(Error::ProcessOutcomeUnknown);
                }
                Ok(receipt)
            })
        })
        .await
        .map_err(|_| Error::ProcessOutcomeUnknown)?
    }
    pub async fn receipt(&self, profile: Uuid, job: JobIdentity) -> Result<Option<Receipt>> {
        let _slot = self.slot.clone().try_acquire_owned().map_err(|_| Error::Capacity)?;
        self.store.load(profile)?;
        let journal = Journal::open_process(&self.store.profile_dir(profile), profile).await?;
        journal.recover_after_process_restart().await?;
        journal.receipt(job).await
    }
    pub async fn unknown(&self, profile: Uuid) -> Result<Vec<JobIdentity>> {
        let _slot = self.slot.clone().try_acquire_owned().map_err(|_| Error::Capacity)?;
        self.store.load(profile)?;
        let journal = Journal::open_process(&self.store.profile_dir(profile), profile).await?;
        journal.recover_after_process_restart().await?;
        journal.unknown_jobs().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn contract_rejects_unreviewed_fields_and_invalid_budgets() {
        let body = serde_json::json!({"kind":"start_process","recipe":"workspace_probe_v1","cwd":".","runtime_ms":100,"output_limit_bytes":1});
        let r: ProcessRequest = serde_json::from_value(body.clone()).unwrap();
        r.validate().unwrap();
        for (key, value) in [
            ("cwd", serde_json::json!("../x")),
            ("cwd", serde_json::json!("/tmp")),
            ("runtime_ms", serde_json::json!(8001)),
            ("output_limit_bytes", serde_json::json!(0)),
        ] {
            let mut b = body.clone();
            b[key] = value;
            assert!(serde_json::from_value::<ProcessRequest>(b).unwrap().validate().is_err());
        }
        for key in ["command", "argv", "env", "pid", "stdin"] {
            let mut b = body.clone();
            b[key] = serde_json::json!("unsupported");
            assert!(serde_json::from_value::<ProcessRequest>(b).is_err());
        }
        let mut b = body;
        b["recipe"] = serde_json::json!("unknown");
        assert!(serde_json::from_value::<ProcessRequest>(b).is_err());
    }
}
