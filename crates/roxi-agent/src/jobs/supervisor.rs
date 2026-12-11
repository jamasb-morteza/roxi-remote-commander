//! Local read-only execution owner. No unsolicited network dispatch or shell execution.
use crate::{
    Error, Result,
    connections::credentials::{Access, CredentialClient, Principal},
    jobs::read::{Lease, Offer, PreparedRead, ReconciliationReport, wire},
    journal::{JobIdentity, Journal, Receipt, TerminalState, UnreconciledReceipt},
    profiles::Store,
    scheduler::{Admission, Limits, QueueLimits, Request, Scheduler, Scope},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};
use tokio::task::JoinHandle;
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Grant {
    organization: Uuid,
    binding: Uuid,
    device: Uuid,
}
#[derive(Default)]
struct RunSignal {
    state: AtomicU8,
    authority: Mutex<Option<Instant>>,
}
const MANAGED_AUTHORITY_TTL: Duration = Duration::from_secs(2);
impl RunSignal {
    fn cancel(&self) -> Result<()> {
        match self.state.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) | Err(1) => Ok(()),
            Err(_) => Err(Error::Conflict),
        }
    }
    fn refresh(&self, at: Instant) -> Result<()> {
        if at > Instant::now() || at.elapsed() >= MANAGED_AUTHORITY_TTL || self.state.load(Ordering::Acquire) != 0 {
            return Err(Error::Conflict);
        }
        let mut authority = self.authority.lock().map_err(|_| Error::Conflict)?;
        if authority.is_some_and(|old| old.elapsed() >= MANAGED_AUTHORITY_TTL) {
            let _ = self.cancel();
            return Err(Error::Conflict);
        }
        if authority.is_some_and(|old| at < old) {
            return Err(Error::Conflict);
        }
        *authority = Some(at);
        Ok(())
    }
    fn cancelled(&self) -> bool {
        if !self
            .authority
            .lock()
            .is_ok_and(|a| a.is_none_or(|at| at.elapsed() < MANAGED_AUTHORITY_TTL))
        {
            let _ = self.cancel();
        }
        self.state.load(Ordering::Acquire) == 1
    }
    fn finalize(&self) -> bool {
        if self.cancelled() {
            return false;
        }
        self.state
            .compare_exchange(0, 2, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    }
}
struct Queued {
    offer: Offer,
    request: Request,
    deadline: Instant,
    cancel: Arc<RunSignal>,
    journal: Arc<Journal>,
}
struct Running {
    request: Request,
    identity: JobIdentity,
    cancel: Arc<RunSignal>,
    journal: Arc<Journal>,
    task: JoinHandle<Result<()>>,
}

pub struct ReadSupervisor {
    // The exclusive store lock is retained even by an outstanding blocking worker
    // if the supervisor future is dropped. A replacement owner cannot recover early.
    store: Arc<Store>,
    native: Option<crate::process::read_worker::NativeReadBackend>,
    scheduler: Scheduler,
    mutations: mutation::Mutations,
    processes: process::Processes,
    grants: BTreeMap<(Scope, Uuid), Grant>,
    journals: BTreeMap<Uuid, Arc<Journal>>,
    queued: BTreeMap<Uuid, Queued>,
    running: BTreeMap<Uuid, Running>,
    fenced: BTreeSet<Uuid>,
    revoked_workspaces: BTreeSet<(Scope, Uuid)>,
    #[cfg(test)]
    gate: Option<(Uuid, std::sync::mpsc::Receiver<()>)>,
}
fn cancelled() -> Receipt {
    Receipt {
        state: TerminalState::Cancelled,
        exit_code: None,
        stdout: String::new(),
        stderr: "Local execution cancelled or lease expired".into(),
        truncated: false,
    }
}
impl ReadSupervisor {
    pub fn new(store: Store, limits: Limits, queues: QueueLimits) -> Result<Self> {
        Self::with_store(Arc::new(store), limits, queues)
    }
    fn with_store(store: Arc<Store>, limits: Limits, queues: QueueLimits) -> Result<Self> {
        Ok(Self {
            store,
            native: None,
            scheduler: Scheduler::new_scoped(limits, queues)?,
            mutations: mutation::Mutations::default(),
            processes: process::Processes::default(),
            grants: BTreeMap::new(),
            journals: BTreeMap::new(),
            queued: BTreeMap::new(),
            running: BTreeMap::new(),
            fenced: BTreeSet::new(),
            revoked_workspaces: BTreeSet::new(),
            #[cfg(test)]
            gate: None,
        })
    }
    pub fn local_read(store: Store) -> Result<Self> {
        Self::daemon_owner(Arc::new(store))
    }
    pub(crate) fn daemon_owner(store: Arc<Store>) -> Result<Self> {
        Self::with_store(
            store,
            Limits {
                host: 2,
                per_profile: 1,
                per_project: 1,
                per_actor: 1,
                queue_per_project: 4,
                queue_total: 16,
                min_disk_free: 256 * 1024 * 1024,
            },
            QueueLimits {
                per_profile: 4,
                per_actor: 2,
            },
        )
    }
    /// Explicit isolated development backend. No fallback to in-process reads.
    pub fn isolated_local(store: Store, binary: &Path) -> Result<Self> {
        let mut owner = Self::local_read(store)?;
        owner.enable_native(binary)?;
        Ok(owner)
    }
    pub(crate) fn enable_native(&mut self, binary: &Path) -> Result<()> {
        if self.counts() != (0, 0) {
            return Err(Error::Conflict);
        }
        self.native = Some(crate::process::read_worker::NativeReadBackend::new(binary)?);
        Ok(())
    }
    /// Startup only. Never recover an active profile on reconnect.
    pub(crate) async fn recover_existing(&mut self) -> Result<Vec<Uuid>> {
        let mut failed = Vec::new();
        for profile in self.store.profile_ids()? {
            if self.journals.contains_key(&profile) {
                continue;
            }
            match std::fs::symlink_metadata(self.store.profile_dir(profile).join("journal.sqlite")) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                _ => {}
            }
            if self.recover_profile(profile).await.is_err() {
                self.revoke(profile);
                failed.push(profile);
            }
        }
        Ok(failed)
    }
    /// Read-only openat2 confinement, not OS isolation for arbitrary commands.
    pub fn local_admission(&self) -> Result<Admission> {
        if self.mutations.fenced() || self.processes.fenced() || self.native.as_ref().is_some_and(|n| n.is_fenced()) {
            return Err(Error::Isolation);
        }
        let sample = crate::resources::sample_own(self.store.root())?;
        Ok(Admission {
            disk_free: sample.disk_available_bytes,
            isolation_verified: sample.disk_available_bytes.is_some_and(|v| {
                v >= if self.native.is_some() {
                    2 * 1024 * 1024 * 1024
                } else {
                    256 * 1024 * 1024
                }
            }),
            memory_available: sample.host_memory_available_bytes,
            min_memory_available: if self.native.is_some() {
                768 * 1024 * 1024
            } else {
                256 * 1024 * 1024
            },
        })
    }
    pub fn store(&self) -> &Store {
        &self.store
    }
    fn check(&self, profile: Uuid, principal: &Principal, offer: &Offer) -> Result<()> {
        if self.mutations.busy(profile) || self.processes.busy(profile) {
            return Err(Error::Conflict);
        }

        if self.native.as_ref().is_some_and(|n| n.is_fenced()) {
            return Err(Error::Isolation);
        }
        let binding = self.store.binding(profile)?.ok_or(Error::Authentication)?;
        offer.validate(&binding)?;
        if principal.organization_id != offer.organization_id
            || principal.profile_id != binding.profile_id
            || principal.device_id != binding.device_id
            || principal.user_id <= 0
            || principal.generation <= 0
            || offer.state != "pending_approval"
            || offer.dispatch_id.is_some()
            || self.fenced.contains(&profile)
            || self
                .store
                .managed_config(profile)?
                .is_some_and(|c| c.organization_id != offer.organization_id)
        {
            return Err(Error::Authentication);
        }
        Ok(())
    }
    /// Trusted LOCAL operator supplies the independently selected root. The grant
    /// is scoped to the authenticated device/org/project/workspace/binding.
    /// No grant is restored automatically after a process restart.
    pub fn register(&mut self, profile: Uuid, principal: &Principal, offer: &Offer, root: &Path) -> Result<()> {
        self.check(profile, principal, offer)?;
        self.register_root(
            profile,
            offer.project_id,
            offer.workspace_id,
            offer.organization_id,
            offer.binding_id,
            offer.device_id,
            &offer.requested_root,
            root,
        )
    }
    fn register_root(
        &mut self,
        profile: Uuid,
        project: Uuid,
        workspace: Uuid,
        organization: Uuid,
        binding: Uuid,
        device: Uuid,
        requested_root: &str,
        root: &Path,
    ) -> Result<()> {
        let canonical = root.canonicalize()?;
        let state = self.store.root().canonicalize()?;
        if !root.is_absolute()
            || canonical != Path::new(requested_root)
            || canonical.starts_with(&state)
            || state.starts_with(&canonical)
        {
            return Err(Error::Authentication);
        }
        let scope = Scope {
            profile,
            project: project,
        };
        let key = (scope, workspace);
        let grant = Grant {
            organization: organization,
            binding: binding,
            device: device,
        };
        if self.revoked_workspaces.contains(&key) {
            return Err(Error::Authentication);
        }
        if let Some(existing) = self.grants.get(&key) {
            if existing != &grant {
                return Err(Error::Conflict);
            }
            self.scheduler.approved_workspace(scope, workspace, &canonical)?;
            return Ok(());
        }
        self.scheduler.register_workspace(scope, workspace, &canonical)?;
        self.grants.insert(key, grant);
        Ok(())
    }
    pub(crate) async fn recover_profile(&mut self, profile: Uuid) -> Result<Arc<Journal>> {
        if self.fenced.contains(&profile) {
            return Err(Error::Authentication);
        }
        if let Some(j) = self.journals.get(&profile) {
            return Ok(j.clone());
        }
        self.store.binding(profile)?.ok_or(Error::Authentication)?;
        let journal = Arc::new(Journal::open(&self.store.profile_dir(profile), profile).await?);
        journal.recover_after_process_restart().await?;
        self.journals.insert(profile, journal.clone());
        Ok(journal)
    }
    /// Called only after explicit local consent and a successful authenticated claim.
    /// claim_started is captured BEFORE requesting the lease, not after the response.
    pub async fn submit(
        &mut self,
        profile: Uuid,
        principal: &Principal,
        offer: Offer,
        lease: Lease,
        claim_started: Instant,
    ) -> Result<()> {
        self.check(profile, principal, &offer)?;
        let scope = Scope {
            profile,
            project: offer.project_id,
        };
        let grant = Grant {
            organization: offer.organization_id,
            binding: offer.binding_id,
            device: offer.device_id,
        };
        if self.grants.get(&(scope, offer.workspace_id)) != Some(&grant) {
            return Err(Error::Authentication);
        }
        self.scheduler
            .approved_workspace(scope, offer.workspace_id, Path::new(&offer.requested_root))?;
        let now = Instant::now();
        if lease.dispatch_id.is_nil() || lease.expires_in != 120 || claim_started > now {
            return Err(Error::Authentication);
        }
        let deadline = claim_started + Duration::from_secs(u64::from(lease.expires_in));
        if deadline <= now {
            return Err(Error::Conflict);
        }
        let request = Request {
            id: offer.id,
            scope,
            workspace: offer.workspace_id,
            // Actor quota is profile-local. Numeric IDs map injectively into UUID space.
            actor: Uuid::from_u128(u128::from(offer.actor_id)),
            lane: crate::scheduler::Lane::Read,
        };
        let journal = self.recover_profile(profile).await?;
        // Never reuse an accepted ID even if the exact signed lease is replayed.
        journal
            .accept_new(offer.identity(), &offer.supervised_digest(lease.dispatch_id))
            .await?;
        if let Err(e) = self.scheduler.enqueue(request) {
            journal.complete(offer.identity(), &cancelled()).await?;
            return Err(e);
        }
        self.queued.insert(
            request.id,
            Queued {
                offer,
                request,
                deadline,
                cancel: Arc::new(RunSignal::default()),
                journal,
            },
        );
        Ok(())
    }
    pub(crate) async fn submit_managed(
        &mut self,
        profile: Uuid,
        principal: &Principal,
        offer: Offer,
        lease: Lease,
        started: Instant,
        checked: Instant,
        current: bool,
    ) -> Result<()> {
        let id = offer.id;
        let scope = Scope {
            profile,
            project: offer.project_id,
        };
        self.submit(profile, principal, offer, lease, started).await?;
        if !current || self.refresh_authority(scope, id, checked).is_err() {
            self.cancel(scope, id)?;
        }
        Ok(())
    }
    pub(crate) fn refresh_authority(&self, scope: Scope, id: Uuid, checked: Instant) -> Result<()> {
        if let Some(q) = self.queued.get(&id).filter(|q| q.request.scope == scope) {
            q.cancel.refresh(checked)
        } else if let Some(r) = self.running.get(&id).filter(|r| r.request.scope == scope) {
            r.cancel.refresh(checked)
        } else {
            Err(Error::Invalid)
        }
    }
    pub fn cancel(&self, scope: Scope, id: Uuid) -> Result<()> {
        if self.processes.active(scope, id) {
            self.processes.cancel_matching(|r| r.scope == scope && r.id == id);
            return Ok(());
        }
        if self.mutations.active(scope, id) {
            return self.mutations.cancel(scope, id);
        }
        if let Some(q) = self.queued.get(&id).filter(|q| q.request.scope == scope) {
            q.cancel.cancel()
        } else if let Some(r) = self.running.get(&id).filter(|r| r.request.scope == scope) {
            r.cancel.cancel()
        } else {
            Err(Error::Invalid)
        }
    }
    /// Revoke the local workspace grant immediately, retaining its pinned root
    /// until all matching workers have stopped. Sibling grants remain usable.
    pub fn revoke_workspace(&mut self, scope: Scope, workspace: Uuid) -> Result<()> {
        let key = (scope, workspace);
        if self.grants.remove(&key).is_none() && !self.revoked_workspaces.contains(&key) {
            return Err(Error::Invalid);
        }
        self.revoked_workspaces.insert(key);
        self.processes
            .cancel_matching(|r| r.scope == scope && r.workspace == workspace);
        self.mutations
            .cancel_matching(|r| r.scope == scope && r.workspace == workspace);
        for q in self
            .queued
            .values()
            .filter(|q| q.request.scope == scope && q.request.workspace == workspace)
        {
            let _ = q.cancel.cancel();
        }
        for r in self
            .running
            .values()
            .filter(|r| r.request.scope == scope && r.request.workspace == workspace)
        {
            let _ = r.cancel.cancel();
        }
        Ok(())
    }
    /// Revocation fences only the named profile, not sibling accounts.
    pub fn revoke(&mut self, profile: Uuid) {
        self.fenced.insert(profile);
        self.cancel_profile(profile);
    }
    pub(crate) fn cancel_profile(&self, profile: Uuid) {
        self.processes.cancel_matching(|r| r.scope.profile == profile);
        self.mutations.cancel_matching(|r| r.scope.profile == profile);
        for q in self.queued.values().filter(|q| q.request.scope.profile == profile) {
            let _ = q.cancel.cancel();
        }
        for r in self.running.values().filter(|r| r.request.scope.profile == profile) {
            let _ = r.cancel.cancel();
        }
    }
    pub(crate) fn is_active(&self, scope: Scope, id: Uuid) -> bool {
        self.mutations.active(scope, id)
            || self.processes.active(scope, id)
            || self.queued.get(&id).is_some_and(|q| q.request.scope == scope)
            || self.running.get(&id).is_some_and(|r| r.request.scope == scope)
    }
    pub fn counts(&self) -> (usize, usize) {
        (self.scheduler.queued(), self.scheduler.running())
    }
    /// Poll from a single execution owner. Never abort a blocking task or release
    /// its slot while it can still access a workspace.
    pub async fn pump(&mut self, mut admission: Admission) -> Result<()> {
        self.mutations.reap(&mut self.scheduler).await?;
        self.processes.reap(&mut self.scheduler).await?;
        if self.mutations.fenced() || self.processes.fenced() {
            admission.isolation_verified = false;
        }
        let done: Vec<_> = self
            .running
            .iter()
            .filter(|(_, r)| r.task.is_finished())
            .map(|(id, _)| *id)
            .collect();
        for id in done {
            let r = self.running.remove(&id).ok_or(Error::Conflict)?;
            let result = r.task.await;
            self.scheduler.finish(r.request.scope, id)?;
            if !matches!(result, Ok(Ok(()))) {
                self.revoke(r.request.scope.profile);
                let _ = r.journal.mark_unknown(r.identity).await;
                eprintln!(
                    "{}",
                    serde_json::json!({"event":"read_execution_fenced","profile_id":r.request.scope.profile,"job_id":id})
                );
            }
        }
        let cancelled_ids: Vec<_> = self
            .queued
            .iter()
            .filter(|(_, q)| q.cancel.cancelled() || q.deadline <= Instant::now())
            .map(|(id, _)| *id)
            .collect();
        for id in cancelled_ids {
            let q = self.queued.get(&id).ok_or(Error::Conflict)?;
            let scope = q.request.scope;
            let result = q.journal.complete(q.offer.identity(), &cancelled()).await;
            self.scheduler.cancel_queued(scope, id)?;
            self.queued.remove(&id);
            if result.is_err() {
                self.revoke(scope.profile);
                eprintln!(
                    "{}",
                    serde_json::json!({"event":"read_cancellation_journal_failed","profile_id":scope.profile,"job_id":id})
                );
            }
        }
        let released: Vec<_> = self
            .revoked_workspaces
            .iter()
            .copied()
            .filter(|(scope, workspace)| {
                !self.mutations.has_workspace(*scope, *workspace)
                    && !self.processes.has_workspace(*scope, *workspace)
                    && !self
                        .queued
                        .values()
                        .any(|q| q.request.scope == *scope && q.request.workspace == *workspace)
                    && !self
                        .running
                        .values()
                        .any(|r| r.request.scope == *scope && r.request.workspace == *workspace)
            })
            .collect();
        for (scope, workspace) in released {
            self.scheduler.unregister_workspace(scope, workspace)?;
            self.revoked_workspaces.remove(&(scope, workspace));
        }
        while let Some(req) = self.scheduler.take(admission) {
            match req.lane {
                crate::scheduler::Lane::Read => {}
                crate::scheduler::Lane::Mutation => {
                    self.mutations.start(req, &self.scheduler, self.store.clone())?;
                    continue;
                }
                crate::scheduler::Lane::Process => {
                    self.processes.start(req, &self.scheduler, self.store.clone())?;
                    continue;
                }
            }
            let q = self.queued.remove(&req.id).ok_or(Error::Conflict)?;
            let identity = q.offer.identity();
            let workspace =
                self.scheduler
                    .approved_workspace(req.scope, req.workspace, Path::new(&q.offer.requested_root));
            let prepared = if self.fenced.contains(&req.scope.profile) {
                Err(Error::Authentication)
            } else {
                workspace.map(|w| PreparedRead::from_registered(req.scope.profile, q.offer, w))
            };
            let journal = q.journal.clone();
            let cancel = q.cancel.clone();
            let owner = self.store.clone();
            let native = self.native.clone();
            #[cfg(test)]
            let gate = if self.gate.as_ref().is_some_and(|(id, _)| *id == req.id) {
                self.gate.take().map(|(_, gate)| gate)
            } else {
                None
            };
            let task = tokio::spawn(async move {
                if cancel.cancelled() || q.deadline <= Instant::now() || prepared.is_err() {
                    return journal.complete(identity, &cancelled()).await;
                }
                journal.mark_running(identity).await?;
                let flag = cancel.clone();
                let worker_journal = journal.clone();
                let worker_owner = owner.clone();
                let mut receipt = tokio::task::spawn_blocking(move || -> Result<Receipt> {
                    let (_owner, _journal) = (worker_owner, worker_journal);
                    #[cfg(test)]
                    if let Some(gate) = gate {
                        if gate.recv_timeout(Duration::from_secs(5)).is_err() {
                            return Ok(cancelled());
                        }
                    }
                    if flag.cancelled() || q.deadline <= Instant::now() {
                        return Ok(cancelled());
                    }
                    let prepared=prepared.expect("validated workspace");
                    if let Some(native)=native {
                        let result=native.run(prepared,&_owner,q.deadline,||flag.cancelled())?;
                        if let Some(evidence)=result.evidence {
                            eprintln!("{}",serde_json::json!({"event":"native_read_worker_verified","profile_id":req.scope.profile,"project_id":req.scope.project,"job_id":req.id,"evidence":evidence}));
                        }
                        Ok(result.receipt)
                    }else{Ok(prepared.run_local())}
                })
                .await
                .map_err(|_| Error::Transport)??;
                if q.deadline <= Instant::now() {
                    let _ = cancel.cancel();
                }
                if !cancel.finalize() {
                    receipt = cancelled();
                }
                journal.complete(identity, &receipt).await
            });
            self.running.insert(
                req.id,
                Running {
                    request: req,
                    identity,
                    cancel: q.cancel,
                    journal: q.journal,
                    task,
                },
            );
        }
        Ok(())
    }
    pub async fn receipt(&mut self, scope: Scope, identity: JobIdentity, digest: &str) -> Result<Option<Receipt>> {
        if scope.project != identity.project_id || self.fenced.contains(&scope.profile) {
            return Err(Error::Authentication);
        }
        self.recover_profile(scope.profile)
            .await?
            .receipt_bound(identity, digest)
            .await
    }
    /// Call only after a validated server completion ACK for this exact lease.
    pub(crate) async fn acknowledge_managed(
        &mut self,
        scope: Scope,
        identity: JobIdentity,
        digest: &str,
    ) -> Result<()> {
        if scope.project != identity.project_id || self.is_active(scope, identity.id) {
            return Err(Error::Conflict);
        }
        let journal = self.recover_profile(scope.profile).await?;
        journal.receipt_bound(identity, digest).await?.ok_or(Error::Conflict)?;
        journal.mark_reconciled(identity.id).await
    }
    pub async fn acknowledge(&mut self, scope: Scope, identity: JobIdentity, digest: &str) -> Result<()> {
        if scope.project != identity.project_id || self.fenced.contains(&scope.profile) {
            return Err(Error::Authentication);
        }
        let j = self.recover_profile(scope.profile).await?;
        let r = j.receipt_bound(identity, digest).await?.ok_or(Error::Conflict)?;
        wire(&r)?;
        j.mark_reconciled(identity.id).await
    }
    /// Reconcile terminal receipts only; cancellation is local until the wire
    /// protocol supports it. A denied or lost network response is never an ACK.
    pub async fn reconcile<F, Fut>(&mut self, profile: Uuid, mut submit: F) -> Result<ReconciliationReport>
    where
        F: FnMut(UnreconciledReceipt) -> Fut,
        Fut: std::future::Future<Output = Result<()>>,
    {
        let j = self.recover_profile(profile).await?;
        let mut report = ReconciliationReport {
            reconciled: 0,
            permanently_rejected: 0,
            deferred: 0,
            unknown_jobs: j.unknown_jobs().await?,
        };
        let mut cursor = None;
        loop {
            let page = j.unreconciled_page(cursor, 32).await?;
            if page.is_empty() {
                break;
            }
            for item in page {
                let id = item.identity.id;
                cursor = Some(id);
                if wire(&item.receipt).is_ok() && submit(item).await.is_ok() {
                    j.mark_reconciled(id).await?;
                    report.reconciled += 1;
                } else {
                    report.deferred += 1;
                }
            }
        }
        Ok(report)
    }
    /// Re-fetch the authenticated offer and match the exact durable lease digest
    /// before sending any bytes. No new claim and no workspace operation.
    pub async fn reconcile_http(
        &mut self,
        profile: Uuid,
        client: &CredentialClient,
        access: &Access,
    ) -> Result<ReconciliationReport> {
        let store = self.store.clone();
        let binding = store.binding(profile)?.ok_or(Error::Authentication)?;
        if binding.profile_id != access.principal.profile_id || binding.device_id != access.principal.device_id {
            return Err(Error::Authentication);
        }
        self.reconcile(profile, |item| {
            let store = store.clone();
            async move {
                let offer = client.read_offer(&store, profile, access, item.identity.id).await?;
                let dispatch = offer.dispatch_id.ok_or(Error::Conflict)?;
                if !matches!(offer.state.as_str(), "claimed" | "succeeded" | "failed")
                    || offer.identity() != item.identity
                    || (offer.supervised_digest(dispatch) != item.digest && offer.local_digest(dispatch) != item.digest)
                {
                    return Err(Error::Authentication);
                }
                let receipt = wire(&item.receipt)?;
                client
                    .complete_read(&store, profile, access, item.identity.id, dispatch, &receipt)
                    .await?;
                Ok(())
            }
        })
        .await
    }
    /// Receipt-only reconnect path over the mTLS read lane.
    pub async fn reconcile_managed(
        &mut self,
        session: &mut crate::connections::managed_read::ManagedReadSession,
    ) -> Result<ReconciliationReport> {
        let profile = session.profile();
        let j = self.recover_profile(profile).await?;
        let mut report = ReconciliationReport {
            reconciled: 0,
            permanently_rejected: 0,
            deferred: 0,
            unknown_jobs: j.unknown_jobs().await?,
        };
        let mut cursor = None;
        loop {
            let page = j.unreconciled_page(cursor, 32).await?;
            if page.is_empty() {
                break;
            }
            for item in page {
                let id = item.identity.id;
                cursor = Some(id);
                let result = session.replay_receipt(&item).await;
                if result.is_ok() {
                    j.mark_reconciled(id).await?;
                    report.reconciled += 1;
                } else {
                    report.deferred += 1;
                }
            }
        }
        Ok(report)
    }
    /// Graceful shutdown drains actual workers; timeout is not proof of termination.
    pub async fn shutdown(&mut self) -> Result<()> {
        for p in self.journals.keys().copied().collect::<Vec<_>>() {
            self.revoke(p);
        }
        self.mutations.cancel_matching(|_| true);
        self.processes.cancel_matching(|_| true);
        while self.counts() != (0, 0) {
            self.pump(Admission {
                disk_free: None,
                isolation_verified: false,
                memory_available: None,
                min_memory_available: 0,
            })
            .await?;
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        Ok(())
    }
}
impl Drop for ReadSupervisor {
    fn drop(&mut self) {
        self.mutations.cancel_matching(|_| true);
        self.processes.cancel_matching(|_| true);
        for q in self.queued.values() {
            let _ = q.cancel.cancel();
        }
        for r in self.running.values() {
            let _ = r.cancel.cancel();
        }
    }
}

mod mutation;
mod process;

#[cfg(test)]
mod tests;
