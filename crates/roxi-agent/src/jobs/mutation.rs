//! Operator-owned isolated mutation pilot. No managed transport or remote
//! grant is inferred from this local API. Keep receipts separate from reads.
use crate::{Error, Result, filesystem::Mutation, journal::JobIdentity};
#[cfg(target_os = "linux")]
use crate::{
    journal::{Journal, Receipt},
    process::mutation_worker::{MutationControl, NativeMutationBackend, StageProgress, rejected},
    profiles::Store,
};
use std::path::Path;
#[cfg(target_os = "linux")]
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

#[cfg(target_os = "linux")]
pub struct LocalMutationOwner {
    store: Arc<Store>,
    backend: Arc<NativeMutationBackend>,
    slots: Arc<tokio::sync::Semaphore>,
}
#[cfg(target_os = "linux")]
impl LocalMutationOwner {
    pub fn new(store: Store, binary: &Path) -> Result<Self> {
        Ok(Self {
            store: Arc::new(store),
            backend: Arc::new(NativeMutationBackend::new(binary)?),
            slots: Arc::new(tokio::sync::Semaphore::new(2)),
        })
    }

    /// One explicitly selected operation. The Store and journal remain held
    /// inside the blocking task even if the caller drops its waiting future.
    /// No automatic replay, including after an unknown outcome.
    pub async fn execute(
        &self,
        profile: Uuid,
        job: JobIdentity,
        root: &Path,
        operation: Mutation,
        control: Arc<MutationControl>,
    ) -> Result<Receipt> {
        let slot = self
            .slots
            .clone()
            .try_acquire_many_owned(2)
            .map_err(|_| Error::Capacity)?;
        self.store.load(profile)?;
        let prepared = self.backend.prepare(root, operation, &self.store)?;
        let digest = prepared.digest(profile, job)?;
        let journal = Journal::open_mutation(&self.store.profile_dir(profile), profile).await?;
        journal.recover_after_process_restart().await?;
        journal.recover_staging().await?;
        journal.accept_new(job, &digest).await?;
        journal.mark_running(job).await?;
        let store = self.store.clone();
        let backend = self.backend.clone();
        let runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let outcome = backend.run_checked(
                prepared,
                &store,
                &control,
                Instant::now() + Duration::from_secs(10),
                || Ok(()),
                |_| runtime.block_on(journal.authorize_mutation(job, &digest)),
                |record, phase| {
                    runtime.block_on(async {
                        match phase {
                            StageProgress::Reserved => journal.record_stage(job, record).await,
                            StageProgress::Linked => Ok(()),
                            StageProgress::Cleared => journal.clear_stage(job, record).await,
                        }
                    })
                },
            );
            runtime.block_on(async {
                let receipt = match outcome {
                    Ok(receipt) => receipt,
                    Err(Error::MutationOutcomeUnknown) => {
                        let _ = journal.mark_unknown(job).await;
                        return Err(Error::MutationOutcomeUnknown);
                    }
                    Err(_) => rejected("Native mutation refused before execution"),
                };
                if journal.complete(job, &receipt).await.is_err() {
                    let _ = journal.mark_unknown(job).await;
                    return Err(Error::MutationOutcomeUnknown);
                }
                Ok(receipt)
            })
        })
        .await
        .map_err(|_| Error::MutationOutcomeUnknown)?
    }

    /// Operator inspection only; unknown/accepted/running jobs have no
    /// terminal receipt. Recover under the exclusive Store lock on startup.
    pub async fn receipt(&self, profile: Uuid, job: JobIdentity) -> Result<Option<Receipt>> {
        let _slot = self
            .slots
            .clone()
            .try_acquire_many_owned(2)
            .map_err(|_| Error::Capacity)?;
        self.store.load(profile)?;
        let journal = Journal::open_mutation(&self.store.profile_dir(profile), profile).await?;
        journal.recover_after_process_restart().await?;
        journal.recover_staging().await?;
        journal.receipt(job).await
    }
}

/// Dedicated wire offer; a read offer cannot be decoded into this type.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedOffer {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub project_id: Uuid,
    pub workspace_id: Uuid,
    pub binding_id: Uuid,
    pub device_id: Uuid,
    pub actor_id: u64,
    pub requested_root: String,
    pub operation_digest: String,
    pub operation: Mutation,
    pub state: String,
    pub dispatch_id: Option<Uuid>,
}
fn digest(bytes: &[u8]) -> String {
    hex::encode(ring::digest::digest(&ring::digest::SHA256, bytes))
}
impl ManagedOffer {
    pub fn validate(&self, binding: &crate::profiles::ServerBinding) -> Result<()> {
        if [
            self.id,
            self.organization_id,
            self.project_id,
            self.workspace_id,
            self.binding_id,
            self.device_id,
        ]
        .iter()
        .any(Uuid::is_nil)
            || self.device_id != binding.device_id
            || self.actor_id == 0
            || self.actor_id > i64::MAX as u64
            || self.requested_root.len() > 4096
            || !Path::new(&self.requested_root).is_absolute()
            || self.requested_root.chars().any(char::is_control)
        {
            return Err(Error::Authentication);
        }
        let body = serde_json::to_vec(&self.operation).map_err(|_| Error::Invalid)?;
        if body.len() > 65536 || digest(&body) != self.operation_digest {
            return Err(Error::Authentication);
        }
        Ok(())
    }
    pub fn proof_message(&self) -> String {
        format!(
            "roxi-mutation-intent-v1\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
            self.id,
            self.organization_id,
            self.project_id,
            self.workspace_id,
            self.binding_id,
            self.device_id,
            self.actor_id,
            self.operation_digest,
            digest(self.requested_root.as_bytes())
        )
    }
    pub fn identity(&self) -> JobIdentity {
        JobIdentity {
            id: self.id,
            project_id: self.project_id,
            workspace_id: self.workspace_id,
            actor_id: self.actor_id,
        }
    }
    pub(crate) fn lease_digest(&self, dispatch: Uuid) -> String {
        digest(format!("roxi-managed-mutation-v1\n{}\n{dispatch}", self.proof_message()).as_bytes())
    }
}
#[cfg(target_os = "linux")]
impl LocalMutationOwner {
    /// Explicit operator-owned pilot. The whole Store is exclusive against
    /// the read daemon. A single managed mutation runs per owner at a time.
    /// No remote-selected root and no automatic execution on receiving offers.
    pub async fn execute_managed(
        &self,
        session: crate::connections::managed_mutation::ManagedMutationSession,
        offer: ManagedOffer,
        root: &Path,
        control: Arc<MutationControl>,
    ) -> Result<Receipt> {
        Box::pin(self.execute_managed_with_approval(session, offer, root, control, |_| Ok(()))).await
    }
    /// Approval callback runs after the exact local workspace is pinned, and
    /// before the signed claim or any mutation side effect.
    pub async fn execute_managed_with_approval(
        &self,
        session: crate::connections::managed_mutation::ManagedMutationSession,
        offer: ManagedOffer,
        root: &Path,
        control: Arc<MutationControl>,
        approve: impl FnOnce(&ManagedOffer) -> Result<()>,
    ) -> Result<Receipt> {
        let slot = self
            .slots
            .clone()
            .try_acquire_many_owned(2)
            .map_err(|_| Error::Capacity)?;
        let profile = session.profile();
        let binding = self.store.binding(profile)?.ok_or(Error::Authentication)?;
        offer.validate(&binding)?;
        if offer.organization_id != session.principal().organization_id
            || offer.state != "pending_approval"
            || offer.dispatch_id.is_some()
            || root.to_str() != Some(offer.requested_root.as_str())
        {
            return Err(Error::Authentication);
        }
        let prepared = self.backend.prepare(root, offer.operation.clone(), &self.store)?;
        approve(&offer)?;
        let journal = Journal::open_mutation(&self.store.profile_dir(profile), profile).await?;
        journal.recover_after_process_restart().await?;
        journal.recover_staging().await?;
        Box::pin(execute_prepared(
            self.store.clone(),
            self.backend.clone(),
            Arc::new(journal),
            Box::new(session),
            offer,
            prepared,
            control,
            slot,
        ))
        .await
        .map(|(_, receipt)| receipt)
    }

    /// Replay only a durable matching receipt on a new authenticated session.
    /// Never calls the execution backend. Unknown jobs stay unknown.
    pub async fn reconcile_managed(
        &self,
        mut session: crate::connections::managed_mutation::ManagedMutationSession,
        job: Uuid,
    ) -> Result<()> {
        let slot = self
            .slots
            .clone()
            .try_acquire_many_owned(2)
            .map_err(|_| Error::Capacity)?;
        let profile = session.profile();
        let journal = Journal::open_mutation(&self.store.profile_dir(profile), profile).await?;
        journal.recover_after_process_restart().await?;
        journal.recover_staging().await?;
        reconcile(&journal, &mut session, job).await?;
        drop(slot);
        Ok(())
    }
    pub fn store(&self) -> &Store {
        &self.store
    }
}
/// The ownership guard travels into the blocking task, including when a
/// waiting future is dropped. A scheduler releases its slot only after join.
#[cfg(target_os = "linux")]
pub(crate) async fn execute_prepared(
    store: Arc<Store>,
    backend: Arc<NativeMutationBackend>,
    journal: Arc<Journal>,
    mut session: Box<crate::connections::managed_mutation::ManagedMutationSession>,
    offer: ManagedOffer,
    prepared: crate::process::mutation_worker::PreparedMutation,
    control: Arc<MutationControl>,
    ownership: impl Send + 'static,
) -> Result<(
    Box<crate::connections::managed_mutation::ManagedMutationSession>,
    Receipt,
)> {
    let identity = offer.identity();
    let (lease, started) = session.claim(&store, &offer).await?;
    let dispatch = lease.dispatch_id;
    let digest = offer.lease_digest(dispatch);
    journal.accept_new(identity, &digest).await?;
    journal.mark_running(identity).await?;
    // Claim and GO are distinct. A revoked or cancelled claim never starts a worker.
    match session.check(identity.id, dispatch).await {
        Ok(true) => {}
        Ok(false) => {
            let _ = control.cancel();
        }
        Err(e) => {
            journal.mark_unknown(identity).await?;
            return Err(e);
        }
    }
    let runtime = tokio::runtime::Handle::current();
    let panic_fence = backend.clone();
    tokio::task::spawn_blocking(move || {
        let _ownership = ownership;
        let session_cell = std::cell::RefCell::new(session);
        let authority_lost = std::cell::Cell::new(false);
        let commit_attempted = std::cell::Cell::new(false);
        let commit_confirmed = std::cell::Cell::new(false);
        let mut checked = Instant::now();
        let outcome = backend.run_checked(
            prepared,
            &store,
            &control,
            started + Duration::from_secs(10),
            || {
                if checked.elapsed() < Duration::from_millis(500) {
                    return Ok(());
                }
                let begin = Instant::now();
                let result = runtime.block_on(async {
                    let mut session = session_cell.borrow_mut();
                    session.check(identity.id, dispatch).await
                });
                match result {
                    Ok(true) => {
                        checked = begin;
                        Ok(())
                    }
                    Ok(false) => {
                        control.cancel()?;
                        Err(Error::Conflict)
                    }
                    _ => {
                        authority_lost.set(true);
                        Err(Error::Transport)
                    }
                }
            },
            |_| {
                runtime.block_on(async {
                    journal.authorize_mutation(identity, &digest).await?;
                    commit_attempted.set(true);
                    let mut session = session_cell.borrow_mut();
                    // A missing authorization reply is not proof that the Hub
                    // did not commit the authorization transaction.
                    session.authorize(identity.id, dispatch).await?;
                    commit_confirmed.set(true);
                    Ok(())
                })
            },
            |record, phase| {
                runtime.block_on(async {
                    match phase {
                        StageProgress::Reserved => journal.record_stage(identity, record).await,
                        StageProgress::Linked => Ok(()),
                        StageProgress::Cleared => journal.clear_stage(identity, record).await,
                    }
                })
            },
        );
        let mut session = session_cell.into_inner();
        runtime.block_on(async {
            let mut receipt = match outcome {
                Ok(r) => r,
                Err(Error::MutationOutcomeUnknown) => {
                    let _ = journal.mark_unknown(identity).await;
                    let _ = session.unknown(identity.id, dispatch).await;
                    return Err(Error::MutationOutcomeUnknown);
                }
                Err(_) => rejected("Native mutation refused before execution"),
            };
            if authority_lost.get() || (commit_attempted.get() && !commit_confirmed.get()) {
                match session.check(identity.id, dispatch).await {
                    Ok(false) => receipt = crate::process::mutation_worker::cancelled(),
                    Ok(true) => receipt = rejected("Mutation stopped before commit"),
                    _ => {
                        journal.mark_unknown(identity).await?;
                        return Err(Error::MutationOutcomeUnknown);
                    }
                }
            }
            // A Hub cancellation racing with CommitReady is acknowledged
            // only after the backend has stopped; Check rejects after commit.
            if receipt.state == crate::journal::TerminalState::Failed
                && matches!(session.check(identity.id, dispatch).await, Ok(false))
            {
                receipt = crate::process::mutation_worker::cancelled();
            }
            if journal.complete(identity, &receipt).await.is_err() {
                let _ = journal.mark_unknown(identity).await;
                let _ = session.unknown(identity.id, dispatch).await;
                return Err(Error::MutationOutcomeUnknown);
            }
            let state = deliver(&mut session, identity.id, dispatch, &receipt)
                .await
                .map_err(|_| Error::MutationOutcomeUnknown)?;
            journal.mark_reconciled(identity.id).await?;
            // Preserve the immutable local failure receipt for replay. Report
            // the authoritative Hub cancellation to the scheduler/status UI.
            let reported = if state == crate::journal::TerminalState::Cancelled {
                crate::process::mutation_worker::cancelled()
            } else {
                receipt
            };
            Ok((session, reported))
        })
    })
    .await
    .map_err(|_| {
        panic_fence.fence();
        Error::MutationOutcomeUnknown
    })?
}

/// Reconciliation uses only an exact durable receipt or unknown marker. No
/// execution and no new claim, even when the previous authorization reply was lost.
#[cfg(target_os = "linux")]
pub(crate) async fn reconcile(
    journal: &Journal,
    session: &mut crate::connections::managed_mutation::ManagedMutationSession,
    job: Uuid,
) -> Result<()> {
    if journal.profile() != session.profile() {
        return Err(Error::Authentication);
    }
    let offer = session.offer(job).await?;
    let dispatch = offer.dispatch_id.ok_or(Error::Conflict)?;
    let identity = offer.identity();
    let digest = offer.lease_digest(dispatch);
    if let Some(receipt) = journal.receipt_bound(identity, &digest).await? {
        deliver(session, job, dispatch, &receipt).await?;
        journal.mark_reconciled(job).await?;
    } else if journal.unknown_bound(identity, &digest).await? && matches!(offer.state.as_str(), "claimed" | "unknown") {
        session.unknown(job, dispatch).await?;
    } else {
        return Err(Error::Conflict);
    }
    Ok(())
}

#[cfg(target_os = "linux")]
pub(crate) async fn deliver(
    session: &mut crate::connections::managed_mutation::ManagedMutationSession,
    job: Uuid,
    dispatch: Uuid,
    receipt: &Receipt,
) -> Result<crate::journal::TerminalState> {
    use crate::journal::TerminalState;
    if receipt.state == TerminalState::Cancelled {
        session.cancel_ack(job, dispatch).await?;
        Ok(TerminalState::Cancelled)
    } else {
        let mut wire = crate::jobs::read::wire(receipt)?;
        if receipt.state == TerminalState::Failed {
            wire.stderr = "Mutation failed".into();
        }
        let ack = session.complete(job, dispatch, &wire).await?;
        Ok(if ack.state == "cancelled" {
            TerminalState::Cancelled
        } else {
            receipt.state
        })
    }
}
