//! Explicit development-only fixed-recipe process admission; no unsolicited dispatch.
use super::*;
use crate::{
    connections::managed_process::ManagedProcessSession,
    jobs::process::{Approval, LocalProcessOwner, ManagedOffer},
    process::process_worker::{NativeProcessBackend, ProcessControl},
    scheduler::Lane,
};
use std::path::PathBuf;

const CONSENT_TTL: Duration = Duration::from_secs(30);

struct Pending {
    request: Request,
    session: ManagedProcessSession,
    offer: ManagedOffer,
    root: PathBuf,
    digest: String,
    cancel: Arc<ProcessControl>,
    expires: Instant,
}
struct Running {
    request: Request,
    cancel: Arc<ProcessControl>,
    task: JoinHandle<Result<Receipt>>,
}

#[derive(Default)]
pub(super) struct Processes {
    backend: Option<Arc<NativeProcessBackend>>,
    queued: BTreeMap<Uuid, Pending>,
    running: BTreeMap<Uuid, Running>,
}

impl Processes {
    fn requests(&self) -> impl Iterator<Item = (Request, &ProcessControl)> {
        self.queued
            .values()
            .map(|q| (q.request, q.cancel.as_ref()))
            .chain(self.running.values().map(|r| (r.request, r.cancel.as_ref())))
    }
    pub(super) fn fenced(&self) -> bool {
        self.backend.as_ref().is_some_and(|b| b.is_fenced())
    }
    pub(super) fn busy(&self, profile: Uuid) -> bool {
        self.requests().any(|(r, _)| r.scope.profile == profile)
    }
    pub(super) fn active(&self, scope: Scope, id: Uuid) -> bool {
        self.requests().any(|(r, _)| r.scope == scope && r.id == id)
    }
    pub(super) fn has_workspace(&self, scope: Scope, workspace: Uuid) -> bool {
        self.requests()
            .any(|(r, _)| r.scope == scope && r.workspace == workspace)
    }
    pub(super) fn cancel_matching(&self, filter: impl Fn(Request) -> bool) {
        for (request, control) in self.requests() {
            if filter(request) {
                control.cancel();
            }
        }
    }
    pub(super) async fn reap(&mut self, scheduler: &mut Scheduler) -> Result<()> {
        let now = Instant::now();
        let cancelled: Vec<_> = self
            .queued
            .values()
            .filter(|q| q.expires <= now || q.cancel.cancelled())
            .map(|q| q.request)
            .collect();
        for r in cancelled {
            scheduler.cancel_queued(r.scope, r.id)?;
            self.queued.remove(&r.id);
        }
        let done: Vec<_> = self
            .running
            .values()
            .filter(|r| r.task.is_finished())
            .map(|r| r.request.id)
            .collect();
        for id in done {
            let r = self.running.remove(&id).ok_or(Error::Conflict)?;
            match r.task.await {
                Ok(Ok(_)) => {}
                Ok(Err(_)) => {
                    eprintln!(
                        "{}",
                        serde_json::json!({"event":"managed_process_unconfirmed","job_id":id,"profile_id":r.request.scope.profile})
                    );
                }
                Err(_) => {
                    if let Some(b) = &self.backend {
                        b.fence();
                    }
                }
            }
            scheduler.finish(r.request.scope, id)?;
        }
        Ok(())
    }
    pub(super) fn start(&mut self, req: Request, scheduler: &Scheduler, store: Arc<Store>) -> Result<()> {
        let q = self.queued.remove(&req.id).ok_or(Error::Conflict)?;
        let backend = self.backend.clone().ok_or(Error::Isolation)?;
        let pinned = scheduler.approved_workspace(req.scope, req.workspace, &q.root);
        let cancel = q.cancel.clone();
        let task = tokio::spawn(async move {
            let _pinned = pinned?;
            let owner = LocalProcessOwner::with_backend(store, backend);
            let approval_control = q.cancel.clone();
            owner
                .execute_managed(q.session, q.offer, &q.root, q.cancel, |approval| {
                    if approval_control.cancelled() || q.expires <= Instant::now() || approval.digest != q.digest {
                        return Err(Error::Authentication);
                    }
                    Ok(())
                })
                .await
        });
        self.running.insert(
            req.id,
            Running {
                request: req,
                cancel,
                task,
            },
        );
        Ok(())
    }
}

impl ReadSupervisor {
    /// Explicit opt-in; production daemon does not call this method.
    pub fn enable_process_pilot(&mut self, binary: &Path) -> Result<()> {
        if self.native.is_none() || self.counts() != (0, 0) || self.processes.backend.is_some() {
            return Err(Error::Conflict);
        }
        self.processes.backend = Some(Arc::new(NativeProcessBackend::new(binary)?));
        Ok(())
    }

    /// Startup only, while this daemon holds the exclusive Store lock and
    /// before any control request can admit work. Never restore consent.
    pub(crate) async fn recover_existing_processes(&mut self) -> Result<Vec<Uuid>> {
        if self.counts() != (0, 0) {
            return Err(Error::Conflict);
        }
        let mut failed = Vec::new();
        if self.processes.backend.is_none() {
            return Ok(failed);
        }
        for profile in self.store.profile_ids()? {
            let dir = self.store.profile_dir(profile);
            match std::fs::symlink_metadata(dir.join("process-journal.sqlite")) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                _ => {}
            }
            let recovery = async {
                let journal = Journal::open_process(&dir, profile).await?;
                journal.recover_after_process_restart().await?;
                crate::process::recover_managed_sandboxes(&journal).await?;
                journal.close().await;
                Ok::<(), Error>(())
            }
            .await;
            if recovery.is_err() {
                self.revoke(profile);
                failed.push(profile);
            }
        }
        Ok(failed)
    }

    /// The caller reserves exclusive per-profile daemon ownership until
    /// this reconciliation task has joined. No worker or scheduler slot.
    pub(crate) fn process_reconciler(&self, profile: Uuid) -> Result<LocalProcessOwner> {
        if self.fenced.contains(&profile)
            || self.store.enabled(profile)?
            || self.processes.busy(profile)
            || self.mutations.busy(profile)
            || self.queued.values().any(|q| q.request.scope.profile == profile)
            || self.running.values().any(|r| r.request.scope.profile == profile)
        {
            return Err(Error::Conflict);
        }
        // Do not create a new journal simply to inspect a remote job.
        std::fs::symlink_metadata(self.store.profile_dir(profile).join("process-journal.sqlite"))?;
        let backend = self.processes.backend.clone().ok_or(Error::Isolation)?;
        Ok(LocalProcessOwner::with_backend(self.store.clone(), backend))
    }

    pub(crate) fn preview_process(
        &self,
        session: &ManagedProcessSession,
        offer: &ManagedOffer,
        root: &Path,
    ) -> Result<Approval> {
        let backend = self.processes.backend.clone().ok_or(Error::Isolation)?;
        LocalProcessOwner::with_backend(self.store.clone(), backend).preview_managed(session, offer, root)
    }

    pub fn enqueue_process(
        &mut self,
        session: ManagedProcessSession,
        offer: ManagedOffer,
        root: &Path,
        approve: impl FnOnce(&Approval) -> Result<()>,
    ) -> Result<()> {
        let profile = session.profile();
        let backend = self.processes.backend.clone().ok_or(Error::Isolation)?;
        if self.processes.fenced() || self.fenced.contains(&profile) {
            return Err(Error::Isolation);
        }
        if self.processes.busy(profile)
            || self.mutations.busy(profile)
            || self.queued.values().any(|q| q.request.scope.profile == profile)
            || self.running.values().any(|r| r.request.scope.profile == profile)
        {
            return Err(Error::Conflict);
        }
        let owner = LocalProcessOwner::with_backend(self.store.clone(), backend);
        let preview = owner.preview_managed(&session, &offer, root)?;
        approve(&preview)?;
        self.register_root(
            profile,
            offer.project_id,
            offer.workspace_id,
            offer.organization_id,
            offer.binding_id,
            offer.device_id,
            &offer.requested_root,
            root,
        )?;
        let request = Request {
            id: offer.id,
            scope: Scope {
                profile,
                project: offer.project_id,
            },
            workspace: offer.workspace_id,
            actor: Uuid::from_u128(u128::from(offer.actor_id)),
            lane: Lane::Process,
        };
        self.scheduler.enqueue(request)?;
        self.processes.queued.insert(
            request.id,
            Pending {
                request,
                offer,
                session,
                root: root.into(),
                digest: preview.digest,
                cancel: Arc::new(ProcessControl::default()),
                expires: Instant::now() + CONSENT_TTL,
            },
        );
        Ok(())
    }
}
