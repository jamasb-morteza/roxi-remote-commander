//! Operator-owned isolated mutation pilot. No managed transport or remote
//! grant is inferred from this local API. Keep receipts separate from reads.
use crate::{
    Error, Result,
    filesystem::Mutation,
    journal::{JobIdentity, Journal, Receipt},
    process::mutation_worker::{MutationControl, NativeMutationBackend, rejected},
    profiles::Store,
};
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use uuid::Uuid;

pub struct LocalMutationOwner {
    store: Arc<Store>,
    backend: Arc<NativeMutationBackend>,
    slots: Arc<tokio::sync::Semaphore>,
}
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
        let slot = self.slots.clone().try_acquire_owned().map_err(|_| Error::Capacity)?;
        self.store.load(profile)?;
        let prepared = self.backend.prepare(root, operation, &self.store)?;
        let digest = prepared.digest(profile, job)?;
        let journal = Journal::open_mutation(&self.store.profile_dir(profile), profile).await?;
        journal.recover_after_process_restart().await?;
        journal.accept_new(job, &digest).await?;
        journal.mark_running(job).await?;
        let store = self.store.clone();
        let backend = self.backend.clone();
        let runtime = tokio::runtime::Handle::current();
        tokio::task::spawn_blocking(move || {
            let _slot = slot;
            let outcome = backend.run(
                prepared,
                &store,
                &control,
                Instant::now() + Duration::from_secs(10),
                |_| runtime.block_on(journal.authorize_mutation(job, &digest)),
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
        self.store.load(profile)?;
        let journal = Journal::open_mutation(&self.store.profile_dir(profile), profile).await?;
        journal.recover_after_process_restart().await?;
        journal.receipt(job).await
    }
}
