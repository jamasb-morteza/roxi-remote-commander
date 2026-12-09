//! Explicitly approved read-only managed transport pilot. No unsolicited jobs.
//! The local caller owns this driver and must poll it. Network checks are made
//! concurrently across profiles; cancellation never releases a live worker.
use crate::{
    Error, Result,
    connections::managed_read::ManagedReadSession,
    jobs::{
        read::{Offer, ReconciliationReport, wire},
        supervisor::ReadSupervisor,
    },
    journal::{JobIdentity, TerminalState},
    scheduler::{Admission, Scope},
};
use futures_util::{StreamExt, stream::FuturesUnordered};
use std::{collections::BTreeMap, path::Path, time::Instant};
use uuid::Uuid;

struct Pending {
    scope: Scope,
    identity: JobIdentity,
    dispatch: Uuid,
    digest: String,
    checked: Instant,
    rejected: bool,
}
pub struct ManagedReadPilot {
    execution: ReadSupervisor,
    sessions: BTreeMap<Uuid, ManagedReadSession>,
    pending: BTreeMap<Uuid, Pending>,
}
impl ManagedReadPilot {
    pub fn new(execution: ReadSupervisor) -> Self {
        Self {
            execution,
            sessions: BTreeMap::new(),
            pending: BTreeMap::new(),
        }
    }
    pub fn store(&self) -> &crate::profiles::Store {
        self.execution.store()
    }
    pub fn counts(&self) -> (usize, usize) {
        self.execution.counts()
    }
    pub async fn attach(&mut self, mut session: ManagedReadSession) -> Result<ReconciliationReport> {
        let profile = session.profile();
        if self.sessions.contains_key(&profile) || self.pending.contains_key(&profile) {
            return Err(Error::Conflict);
        }
        let report = self.execution.reconcile_managed(&mut session).await?;
        self.sessions.insert(profile, session);
        Ok(report)
    }
    pub async fn offer(&mut self, profile: Uuid, job: Uuid) -> Result<Offer> {
        self.sessions
            .get_mut(&profile)
            .ok_or(Error::Authentication)?
            .offer(job)
            .await
    }
    /// Called by the trusted local consent UI only after displaying the exact offer
    /// and obtaining approval of the independently selected root.
    pub async fn approve(&mut self, profile: Uuid, offer: Offer, root: &Path) -> Result<()> {
        if self.pending.contains_key(&profile) {
            return Err(Error::Capacity);
        }
        let session = self.sessions.get_mut(&profile).ok_or(Error::Authentication)?;
        self.execution.register(profile, session.principal(), &offer, root)?;
        let (lease, started) = session.claim(self.execution.store(), &offer).await?;
        let dispatch = lease.dispatch_id;
        let digest = offer.supervised_digest(dispatch);
        let identity = offer.identity();
        let scope = Scope {
            profile,
            project: offer.project_id,
        };
        // Always verify the freshly issued lease before it enters the scheduler.
        // A rejected or cancelled lease still receives durable local cancellation.
        let current = session.check(identity.id, dispatch).await;
        self.execution
            .submit(profile, session.principal(), offer, lease, started)
            .await?;
        let rejected = !matches!(current, Ok(true));
        if rejected {
            self.execution.cancel(scope, identity.id)?;
        }
        self.pending.insert(
            profile,
            Pending {
                scope,
                identity,
                dispatch,
                digest,
                checked: Instant::now(),
                rejected,
            },
        );
        Ok(())
    }
    pub fn cancel(&self, scope: Scope, job: Uuid) -> Result<()> {
        self.execution.cancel(scope, job)
    }
    pub async fn detach(&mut self, profile: Uuid) {
        self.sessions.remove(&profile);
        self.execution.cancel_profile(profile);
        if let Some(p) = self.pending.get_mut(&profile) {
            p.rejected = true;
        }
    }
    /// A network failure or cancellation affects its own job only. The server
    /// independently rejects receipts after revocation or lease expiry.
    pub async fn tick(&mut self, admission: Admission) -> Result<()> {
        // Check every queued operation immediately before dispatch; poll active
        // leases at most once a second. Idle heartbeat is serviced separately.
        let mut checks = FuturesUnordered::new();
        for (profile, session) in &mut self.sessions {
            let pending = self.pending.get(profile);
            let needs_check = pending.is_some_and(|p| {
                !p.rejected
                    && self.execution.is_active(p.scope, p.identity.id)
                    && p.checked.elapsed().as_millis() >= 1000
            });
            let target = pending.map(|p| (p.identity.id, p.dispatch));
            let profile = *profile;
            checks.push(async move {
                let result = match target {
                    Some((id, dispatch)) if needs_check => session.check(id, dispatch).await,
                    Some(_) => Ok(true),
                    None => session.keepalive().await.map(|_| true),
                };
                (profile, needs_check, result)
            });
        }
        let mut failed = Vec::new();
        while let Some((profile, checked, result)) = checks.next().await {
            if let Some(p) = self.pending.get_mut(&profile) {
                if checked {
                    p.checked = Instant::now();
                }
                if !matches!(result, Ok(true)) {
                    p.rejected = true;
                    let _ = self.execution.cancel(p.scope, p.identity.id);
                }
            }
            if result.is_err() {
                failed.push(profile);
            }
        }
        drop(checks);
        for id in failed {
            self.detach(id).await;
        }
        for p in self.pending.values_mut() {
            if !p.rejected && p.checked.elapsed().as_secs() >= 2 && self.execution.is_active(p.scope, p.identity.id) {
                p.rejected = true;
                let _ = self.execution.cancel(p.scope, p.identity.id);
            }
        }
        self.execution.pump(admission).await?;
        // A receipt becomes visible only after the local operation has ended.
        let mut completed = Vec::new();
        for (profile, p) in &self.pending {
            if self.execution.is_active(p.scope, p.identity.id) {
                continue;
            }
            match self.execution.receipt(p.scope, p.identity, &p.digest).await {
                Ok(Some(r)) => completed.push((*profile, Some(r))),
                _ => completed.push((*profile, None)),
            }
        }
        let mut sends = FuturesUnordered::new();
        for (profile, session) in &mut self.sessions {
            let Some((_, Some(receipt))) = completed.iter().find(|(id, _)| id == profile) else {
                continue;
            };
            let p = self.pending.get(profile).ok_or(Error::Conflict)?;
            sends.push(async move {
                let result = if receipt.state == TerminalState::Cancelled {
                    session.cancel_ack(p.identity.id, p.dispatch).await.map(|_| ())
                } else if p.rejected {
                    // Authorization was lost before delivery. Never transmit output.
                    Err(Error::Authentication)
                } else if !matches!(session.check(p.identity.id, p.dispatch).await, Ok(true)) {
                    Err(Error::Authentication)
                } else {
                    match wire(receipt) {
                        Ok(r) => session.complete(p.identity.id, p.dispatch, &r).await.map(|_| ()),
                        Err(e) => Err(e),
                    }
                };
                (*profile, result)
            });
        }
        let mut acked = Vec::new();
        let mut failed = Vec::new();
        while let Some((profile, result)) = sends.next().await {
            if result.is_ok() {
                acked.push(profile);
            } else {
                failed.push(profile);
            }
        }
        drop(sends);
        for profile in failed {
            self.detach(profile).await;
        }
        for profile in acked {
            let p = self.pending.get(&profile).ok_or(Error::Conflict)?;
            self.execution
                .acknowledge_managed(p.scope, p.identity, &p.digest)
                .await?;
        }
        // Durable unacknowledged receipts stay in the journal for reconciliation,
        // rather than retaining an in-memory task or resubmitting a job.
        for (profile, _) in completed {
            self.pending.remove(&profile);
        }
        Ok(())
    }
    pub fn has_pending(&self) -> bool {
        !self.pending.is_empty()
    }
    pub async fn shutdown(&mut self) -> Result<()> {
        self.execution.shutdown().await
    }
}
