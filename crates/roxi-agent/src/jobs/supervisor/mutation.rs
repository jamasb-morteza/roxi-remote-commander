//! Typed mutation jobs share the existing fair scheduler and pinned workspace leases.
use super::*;
use crate::{
    connections::managed_mutation::ManagedMutationSession,
    jobs::mutation::{ManagedOffer, execute_prepared, reconcile},
    process::mutation_worker::{MutationControl, NativeMutationBackend, PreparedMutation},
};
use serde::Serialize;

struct Pending {
    request: Request,
    offer: ManagedOffer,
    session: Box<ManagedMutationSession>,
    prepared: PreparedMutation,
    control: Arc<MutationControl>,
    journal: Arc<Journal>,
    expires: Instant,
}
struct Active {
    request: Request,
    control: Arc<MutationControl>,
    task: JoinHandle<Result<(Box<ManagedMutationSession>, Receipt)>>,
}
#[derive(Clone, Copy, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MutationStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Unknown,
}
#[derive(Default)]
pub(super) struct Mutations {
    backend: Option<Arc<NativeMutationBackend>>,
    queued: BTreeMap<Uuid, Pending>,
    running: BTreeMap<Uuid, Active>,
    journals: BTreeMap<Uuid, Arc<Journal>>,
    // One last result per local profile; actual durable results live in the journals.
    results: BTreeMap<Uuid, (Request, MutationStatus)>,
    idle: BTreeMap<Uuid, Box<ManagedMutationSession>>,
}
impl Mutations {
    pub(super) fn fenced(&self) -> bool {
        self.backend.as_ref().is_some_and(|b| b.is_fenced())
    }
    pub(super) fn active(&self, scope: Scope, id: Uuid) -> bool {
        self.queued.get(&id).is_some_and(|q| q.request.scope == scope)
            || self.running.get(&id).is_some_and(|r| r.request.scope == scope)
    }
    pub(super) fn busy(&self, profile: Uuid) -> bool {
        self.queued.values().any(|q| q.request.scope.profile == profile)
            || self.running.values().any(|r| r.request.scope.profile == profile)
    }
    pub(super) fn has_workspace(&self, scope: Scope, workspace: Uuid) -> bool {
        self.queued
            .values()
            .map(|q| q.request)
            .chain(self.running.values().map(|r| r.request))
            .any(|r| r.scope == scope && r.workspace == workspace)
    }
    pub(super) fn cancel_matching(&self, filter: impl Fn(Request) -> bool) {
        for (request, control) in self
            .queued
            .values()
            .map(|q| (q.request, &q.control))
            .chain(self.running.values().map(|r| (r.request, &r.control)))
        {
            if filter(request) {
                let _ = control.cancel();
            }
        }
    }
    pub(super) fn cancel(&self, scope: Scope, id: Uuid) -> Result<()> {
        if let Some(q) = self.queued.get(&id).filter(|q| q.request.scope == scope) {
            q.control.cancel()
        } else if let Some(r) = self.running.get(&id).filter(|r| r.request.scope == scope) {
            r.control.cancel()
        } else {
            Err(Error::Invalid)
        }
    }
    async fn journal(&mut self, store: &Store, profile: Uuid) -> Result<Arc<Journal>> {
        if let Some(j) = self.journals.get(&profile) {
            return Ok(j.clone());
        }
        let journal = Arc::new(Journal::open_mutation(&store.profile_dir(profile), profile).await?);
        journal.recover_after_process_restart().await?;
        journal.recover_staging().await?;
        self.journals.insert(profile, journal.clone());
        Ok(journal)
    }
    pub(super) async fn reap(&mut self, scheduler: &mut Scheduler) -> Result<()> {
        let cancelled: Vec<_> = self
            .queued
            .iter()
            .filter(|(_, q)| q.expires <= Instant::now() || q.control.is_cancelled())
            .map(|(id, _)| *id)
            .collect();
        for id in cancelled {
            let q = self.queued.remove(&id).ok_or(Error::Conflict)?;
            scheduler.cancel_queued(q.request.scope, id)?;
            self.idle.insert(q.request.scope.profile, q.session);
            self.results
                .insert(q.request.scope.profile, (q.request, MutationStatus::Cancelled));
        }
        let done: Vec<_> = self
            .running
            .iter()
            .filter(|(_, r)| r.task.is_finished())
            .map(|(id, _)| *id)
            .collect();
        for id in done {
            let r = self.running.remove(&id).ok_or(Error::Conflict)?;
            let state = match r.task.await {
                Ok(Ok((session, receipt))) => {
                    self.idle.insert(r.request.scope.profile, session);
                    match receipt.state {
                        TerminalState::Succeeded => MutationStatus::Succeeded,
                        TerminalState::Failed => MutationStatus::Failed,
                        TerminalState::Cancelled => MutationStatus::Cancelled,
                    }
                }
                Ok(Err(_)) => MutationStatus::Unknown,
                Err(_) => {
                    if let Some(b) = &self.backend {
                        b.fence();
                    }
                    MutationStatus::Unknown
                }
            };
            scheduler.finish(r.request.scope, id)?;
            self.results.insert(r.request.scope.profile, (r.request, state));
        }
        Ok(())
    }
    pub(super) fn start(&mut self, req: Request, scheduler: &Scheduler, store: Arc<Store>) -> Result<()> {
        let q = self.queued.remove(&req.id).ok_or(Error::Conflict)?;
        let backend = self.backend.clone().ok_or(Error::Isolation)?;
        let verified = scheduler
            .approved_workspace(req.scope, req.workspace, Path::new(&q.offer.requested_root))
            .and_then(|w| q.prepared.matches_workspace(&w))
            .and_then(|_| q.prepared.revalidate());
        let control = q.control.clone();
        let task = tokio::spawn(async move {
            if verified.is_err() || q.control.is_cancelled() || q.expires <= Instant::now() {
                return Ok((q.session, crate::process::mutation_worker::cancelled()));
            }
            execute_prepared(store, backend, q.journal, q.session, q.offer, q.prepared, q.control, ()).await
        });
        self.running.insert(
            req.id,
            Active {
                request: req,
                control,
                task,
            },
        );
        Ok(())
    }
}
impl ReadSupervisor {
    pub fn enable_mutations(&mut self, binary: &Path) -> Result<()> {
        if self.counts() != (0, 0) || self.native.is_none() || self.mutations.backend.is_some() {
            return Err(Error::Conflict);
        }
        self.mutations.backend = Some(Arc::new(NativeMutationBackend::new(binary)?));
        Ok(())
    }
    /// Reopen existing mutation journals once, under the exclusive Store
    /// lock, before any new managed execution is admitted.
    pub(crate) async fn recover_existing_mutations(&mut self) -> Result<Vec<Uuid>> {
        let mut failed = Vec::new();
        if !self.mutation_enabled() {
            return Ok(failed);
        }
        for profile in self.store.profile_ids()? {
            match std::fs::symlink_metadata(self.store.profile_dir(profile).join("mutation-journal.sqlite")) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                _ => {}
            }
            if self.mutations.journal(&self.store, profile).await.is_err() {
                self.revoke(profile);
                failed.push(profile);
            }
        }
        Ok(failed)
    }
    pub fn mutation_enabled(&self) -> bool {
        self.mutations.backend.is_some()
    }
    pub fn mutation_busy(&self, profile: Uuid) -> bool {
        self.mutations.busy(profile)
    }
    pub fn mutation_status(&self, scope: Scope, id: Uuid) -> Option<MutationStatus> {
        if self.mutations.queued.get(&id).is_some_and(|q| q.request.scope == scope) {
            return Some(MutationStatus::Queued);
        }
        if self
            .mutations
            .running
            .get(&id)
            .is_some_and(|r| r.request.scope == scope)
        {
            return Some(MutationStatus::Running);
        }
        self.mutations
            .results
            .get(&scope.profile)
            .filter(|(r, _)| r.scope == scope && r.id == id)
            .map(|(_, s)| *s)
    }
    /// Explicit local consent. Claims happen only after fair admission, so a
    /// queued cancellation never falsely reports a remotely completed job.
    pub async fn queue_mutation(
        &mut self,
        session: ManagedMutationSession,
        offer: ManagedOffer,
        root: &Path,
    ) -> Result<()> {
        let profile = session.profile();
        let binding = self.store.binding(profile)?.ok_or(Error::Authentication)?;
        offer.validate(&binding)?;
        if self.fenced.contains(&profile)
            || self.mutations.busy(profile)
            || self.processes.busy(profile)
            || self.queued.values().any(|q| q.request.scope.profile == profile)
            || self.running.values().any(|r| r.request.scope.profile == profile)
            || self.store.enabled(profile)?
            || session.principal().organization_id != offer.organization_id
            || offer.state != "pending_approval"
            || offer.dispatch_id.is_some()
            || root.to_str() != Some(offer.requested_root.as_str())
        {
            return Err(Error::Authentication);
        }
        let backend = self.mutations.backend.as_ref().ok_or(Error::Isolation)?;
        let prepared = backend.prepare(root, offer.operation.clone(), &self.store)?;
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
        prepared.matches_workspace(&self.scheduler.approved_workspace(
            Scope {
                profile,
                project: offer.project_id,
            },
            offer.workspace_id,
            root,
        )?)?;
        prepared.revalidate()?;
        let journal = self.mutations.journal(&self.store, profile).await?;
        let req = Request {
            id: offer.id,
            scope: Scope {
                profile,
                project: offer.project_id,
            },
            workspace: offer.workspace_id,
            actor: Uuid::from_u128(u128::from(offer.actor_id)),
            lane: crate::scheduler::Lane::Mutation,
        };
        self.scheduler.enqueue(req)?;
        self.mutations.results.remove(&profile);
        self.mutations.idle.remove(&profile);
        self.mutations.queued.insert(
            req.id,
            Pending {
                request: req,
                offer,
                session: Box::new(session),
                prepared,
                control: Arc::new(MutationControl::default()),
                journal,
                expires: Instant::now() + Duration::from_secs(30),
            },
        );
        Ok(())
    }
    pub(crate) fn take_mutation_session(&mut self, profile: Uuid) -> Option<Box<ManagedMutationSession>> {
        self.mutations.idle.remove(&profile)
    }
    pub(crate) async fn mutation_journal(&mut self, profile: Uuid) -> Result<Arc<Journal>> {
        if !self.mutation_enabled() || self.mutations.busy(profile) {
            return Err(Error::Conflict);
        }
        self.mutations.journal(&self.store, profile).await
    }
    pub(crate) async fn reconcile_mutation(
        journal: Arc<Journal>,
        mut session: Box<ManagedMutationSession>,
        job: Uuid,
    ) -> Result<Box<ManagedMutationSession>> {
        reconcile(&journal, &mut session, job).await?;
        Ok(session)
    }
}
