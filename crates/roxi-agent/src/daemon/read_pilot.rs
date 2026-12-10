//! Local owner-controlled, loopback-only read pilot. One network task per profile.
//! The daemon retains sole ownership of admission, consent and durable execution.
use crate::{
    Error, Result,
    connections::{
        credentials::{CredentialClient, Principal},
        managed_read::ManagedReadSession,
        tls::profile_tls,
    },
    jobs::{
        read::{Lease, Offer},
        supervisor::ReadSupervisor,
    },
    journal::{JobIdentity, UnreconciledReceipt},
    profiles::Store,
    scheduler::{Admission, Scope},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::task::JoinHandle;
use uuid::Uuid;

const MAX_PROFILES: usize = 8;
const CONSENT_TTL: Duration = Duration::from_secs(30);
const AUTHORITY_TTL: Duration = Duration::from_secs(2);
const CHECK_PERIOD: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Open {
        profile_id: Uuid,
    },
    Inspect {
        profile_id: Uuid,
        job_id: Uuid,
    },
    Approve {
        profile_id: Uuid,
        consent_id: Uuid,
        root: String,
    },
    Status {
        profile_id: Uuid,
    },
    Reconcile {
        profile_id: Uuid,
    },
    Cancel {
        profile_id: Uuid,
        project_id: Uuid,
        job_id: Uuid,
    },
    Close {
        profile_id: Uuid,
    },
}
impl Request {
    pub fn profile(&self) -> Uuid {
        match self {
            Self::Open { profile_id }
            | Self::Inspect { profile_id, .. }
            | Self::Approve { profile_id, .. }
            | Self::Status { profile_id }
            | Self::Reconcile { profile_id }
            | Self::Cancel { profile_id, .. }
            | Self::Close { profile_id } => *profile_id,
        }
    }
}
struct Consent {
    id: Uuid,
    offer: Offer,
    created: Instant,
}
struct Work {
    identity: JobIdentity,
    scope: Scope,
    dispatch: Uuid,
    digest: String,
    checked: Instant,
    denied: bool,
}
enum Event {
    Opened,
    Inspected(Offer),
    Claimed {
        offer: Offer,
        lease: Lease,
        started: Instant,
        checked: Instant,
        current: bool,
    },
    Checked {
        at: Instant,
        current: bool,
    },
    Replayed {
        item: UnreconciledReceipt,
        acked: bool,
    },
    Idle,
}
type Task = JoinHandle<Result<(ManagedReadSession, Event)>>;
struct Profile {
    session: Option<ManagedReadSession>,
    task: Option<Task>,
    consent: Option<Consent>,
    work: Option<Work>,
    cursor: Option<Uuid>,
    reconcile: bool,
    budget: u8,
    deferred: u32,
    state: &'static str,
    idle_since: Instant,
}
impl Profile {
    fn launch<F, Fut>(&mut self, f: F) -> Result<()>
    where
        F: FnOnce(ManagedReadSession) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Result<(ManagedReadSession, Event)>> + Send + 'static,
    {
        if self.task.is_some() {
            return Err(Error::Conflict);
        }
        let session = self.session.take().ok_or(Error::Authentication)?;
        self.task = Some(tokio::spawn(f(session)));
        Ok(())
    }
    fn status(&self) -> Value {
        let consent = self.consent.as_ref().filter(|c| c.created.elapsed() < CONSENT_TTL);
        json!({"state":self.state,"busy":self.task.is_some(),"deferred_receipts":self.deferred,"job_id":self.work.as_ref().map(|w|w.identity.id),
            "consent":consent.map(|c|json!({"id":c.id,"offer":c.offer}))})
    }
    fn fail(&mut self) {
        self.session = None;
        self.consent = None;
        self.state = "reconnect_required";
        if let Some(w) = self.work.as_mut() {
            w.denied = true;
        }
    }
}
#[derive(Default)]
pub struct Pilot {
    profiles: BTreeMap<Uuid, Profile>,
}
fn loopback(origin: &str) -> bool {
    url::Url::parse(origin).is_ok_and(|u| {
        u.scheme() == "https"
            && matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
            && u.port().is_some()
            && u.username().is_empty()
            && u.password().is_none()
            && u.path() == "/"
            && u.query().is_none()
            && u.fragment().is_none()
    })
}
impl Pilot {
    pub fn owns(&self, id: Uuid) -> bool {
        self.profiles.contains_key(&id)
    }
    /// Only a fully drained local owner can relinquish its session to another lane.
    pub(crate) fn release_idle(&mut self, id: Uuid) -> Result<()> {
        let p = self.profiles.get(&id).ok_or(Error::Invalid)?;
        if p.state != "ready"
            || p.task.is_some()
            || p.consent.is_some()
            || p.work.is_some()
            || p.reconcile
            || p.deferred != 0
            || p.session.is_none()
        {
            return Err(Error::Conflict);
        }
        self.profiles.remove(&id);
        Ok(())
    }
    pub async fn control(
        &mut self,
        store: &Arc<Store>,
        execution: &mut ReadSupervisor,
        request: Request,
    ) -> Result<Value> {
        let id = request.profile();
        if id.is_nil() {
            return Err(Error::Invalid);
        }
        if matches!(request, Request::Open { .. }) {
            if self.owns(id) || store.enabled(id)? {
                return Err(Error::Conflict);
            }
            if self.profiles.len() >= MAX_PROFILES {
                return Err(Error::Capacity);
            }
            let cfg = store.managed_config(id)?.ok_or(Error::Authentication)?;
            let gateway = cfg.gateway_origin.clone().unwrap_or(store.load(id)?.origin);
            if !loopback(&gateway) || !loopback(&cfg.issuer_origin) {
                return Err(Error::Authentication);
            }
            // Pilot does not rotate certificates or modify enrollment state.
            let local = store.clone();
            let task = tokio::spawn(async move {
                let tls = profile_tls(&local, id)?;
                let client = CredentialClient::new(&cfg.issuer_origin, (*tls).clone())?;
                let access = client.refresh_managed(&local, id).await?;
                let session = ManagedReadSession::connect(&local, id, &access, tls).await?;
                Ok((session, Event::Opened))
            });
            self.profiles.insert(
                id,
                Profile {
                    session: None,
                    task: Some(task),
                    consent: None,
                    work: None,
                    cursor: None,
                    reconcile: true,
                    budget: 32,
                    deferred: 0,
                    state: "connecting",
                    idle_since: Instant::now(),
                },
            );
            return Ok(json!({"state":"connecting"}));
        }
        let p = self.profiles.get_mut(&id).ok_or(Error::Invalid)?;
        match request {
            Request::Status { .. } => Ok(p.status()),
            Request::Reconcile { .. } => {
                if p.session.is_none()
                    || p.task.is_some()
                    || p.work.is_some()
                    || p.consent.is_some()
                    || !p.reconcile
                    || p.budget != 0
                {
                    return Err(Error::Conflict);
                }
                p.budget = 32;
                p.state = "reconciling";
                Ok(p.status())
            }
            Request::Inspect { job_id, .. } => {
                if p.work.is_some() || p.reconcile || job_id.is_nil() {
                    return Err(Error::Conflict);
                }
                p.consent = None;
                p.launch(move |mut session| async move {
                    let offer = session.offer(job_id).await?;
                    if offer.state != "pending_approval" || offer.dispatch_id.is_some() {
                        return Err(Error::Conflict);
                    }
                    Ok((session, Event::Inspected(offer)))
                })?;
                p.state = "inspecting";
                Ok(p.status())
            }
            Request::Approve { consent_id, root, .. } => {
                if p.task.is_some()
                    || p.work.is_some()
                    || p.reconcile
                    || root.len() > 4096
                    || root.chars().any(char::is_control)
                {
                    return Err(Error::Conflict);
                }
                let c = p.consent.take().ok_or(Error::Authentication)?;
                if c.id != consent_id || c.created.elapsed() >= CONSENT_TTL {
                    return Err(Error::Authentication);
                }
                let principal = p.session.as_ref().ok_or(Error::Authentication)?.principal();
                execution.register(id, principal, &c.offer, Path::new(&root))?;
                let local = store.clone();
                p.launch(move |mut session| async move {
                    let (lease, started) = session.claim(&local, &c.offer).await?;
                    let checked = Instant::now();
                    let current = matches!(session.check(c.offer.id, lease.dispatch_id).await, Ok(true));
                    Ok((
                        session,
                        Event::Claimed {
                            offer: c.offer,
                            lease,
                            started,
                            checked,
                            current,
                        },
                    ))
                })?;
                p.state = "claiming";
                Ok(p.status())
            }
            Request::Cancel { project_id, job_id, .. } => {
                execution.cancel(
                    Scope {
                        profile: id,
                        project: project_id,
                    },
                    job_id,
                )?;
                Ok(p.status())
            }
            Request::Close { .. } => {
                p.consent = None;
                if let Some(task) = p.task.take() {
                    task.abort();
                    let _ = task.await;
                }
                p.fail();
                execution.cancel_profile(id);
                p.state = "closing";
                Ok(p.status())
            }
            Request::Open { .. } => Err(Error::Conflict),
        }
    }

    pub async fn tick(&mut self, execution: &mut ReadSupervisor) -> Result<()> {
        for (id, p) in &mut self.profiles {
            if p.consent.as_ref().is_some_and(|c| c.created.elapsed() >= CONSENT_TTL) {
                p.consent = None;
                p.state = "ready";
            }
            if p.task.as_ref().is_some_and(|t| t.is_finished()) {
                let task = p.task.take().ok_or(Error::Conflict)?;
                match task.await {
                    Ok(Ok((session, event))) => {
                        p.session = Some(session);
                        p.idle_since = Instant::now();
                        let result = Self::event(*id, p, execution, event).await;
                        if result.is_err() {
                            p.fail();
                            execution.cancel_profile(*id);
                        }
                    }
                    _ => {
                        p.fail();
                        execution.cancel_profile(*id);
                    }
                }
            }
            if let Some(w) = p.work.as_mut() {
                if !w.denied && w.checked.elapsed() >= AUTHORITY_TTL && execution.is_active(w.scope, w.identity.id) {
                    w.denied = true;
                    let _ = execution.cancel(w.scope, w.identity.id);
                }
            }
        }
        let admission = if execution.counts().0 > 0 {
            execution.local_admission().ok()
        } else {
            None
        }
        .unwrap_or(Admission {
            disk_free: None,
            isolation_verified: false,
            memory_available: None,
            min_memory_available: 0,
        });
        execution.pump(admission).await?;
        for (id, p) in &mut self.profiles {
            if p.task.is_some() {
                continue;
            }
            if let Some(w) = p.work.as_ref() {
                if execution.is_active(w.scope, w.identity.id) {
                    if !w.denied && w.checked.elapsed() >= CHECK_PERIOD && p.session.is_some() {
                        let job = w.identity.id;
                        let dispatch = w.dispatch;
                        p.launch(move |mut session| async move {
                            let at = Instant::now();
                            let current = session.check(job, dispatch).await?;
                            Ok((session, Event::Checked { at, current }))
                        })?;
                    }
                    continue;
                }
                let w = p.work.take().ok_or(Error::Conflict)?;
                if p.session.is_some() {
                    if let Ok(Some(receipt)) = execution.receipt(w.scope, w.identity, &w.digest).await {
                        let item = UnreconciledReceipt {
                            identity: w.identity,
                            digest: w.digest,
                            receipt,
                        };
                        // Revalidate at the server before releasing any result.
                        // If local authority was lost, a successful result stays deferred.
                        if !w.denied || item.receipt.state == crate::journal::TerminalState::Cancelled {
                            Self::deliver(p, item, w.dispatch)?;
                            p.state = "delivering";
                            continue;
                        }
                    }
                    p.fail();
                }
            }
            if p.session.is_none() {
                continue;
            }
            if p.reconcile {
                if p.budget == 0 {
                    p.state = "reconciliation_pending";
                    if p.idle_since.elapsed() >= Duration::from_secs(5) {
                        p.launch(|mut session| async move {
                            session.keepalive().await?;
                            Ok((session, Event::Idle))
                        })?;
                    }
                    continue;
                }
                // At most one item per profile every 350ms (offer + receipt).
                if p.idle_since.elapsed() < Duration::from_millis(350) {
                    continue;
                }
                let page = async {
                    let journal = execution.recover_profile(*id).await?;
                    journal.unreconciled_page(p.cursor, 1).await
                }
                .await;
                match page {
                    Ok(page) => {
                        if let Some(item) = page.into_iter().next() {
                            p.cursor = Some(item.identity.id);
                            p.budget -= 1;
                            Self::replay(p, item)?;
                            p.state = "reconciling";
                        } else {
                            p.reconcile = false;
                            p.state = "ready";
                        }
                    }
                    Err(_) => {
                        p.fail();
                        execution.cancel_profile(*id);
                    }
                }
            } else if p.idle_since.elapsed() >= Duration::from_secs(5) {
                p.launch(|mut session| async move {
                    session.keepalive().await?;
                    Ok((session, Event::Idle))
                })?;
            }
        }
        self.profiles
            .retain(|_, p| !(p.state == "closing" && p.work.is_none() && p.task.is_none()));
        Ok(())
    }
    fn deliver(p: &mut Profile, item: UnreconciledReceipt, dispatch: Uuid) -> Result<()> {
        p.launch(move |mut session| async move {
            let acked = if item.receipt.state == crate::journal::TerminalState::Cancelled {
                session.cancel_ack(item.identity.id, dispatch).await.is_ok()
            } else if matches!(session.check(item.identity.id, dispatch).await, Ok(true)) {
                match crate::jobs::read::wire(&item.receipt) {
                    Ok(receipt) => session.complete(item.identity.id, dispatch, &receipt).await.is_ok(),
                    Err(_) => false,
                }
            } else {
                false
            };
            Ok((session, Event::Replayed { item, acked }))
        })
    }
    fn replay(p: &mut Profile, item: UnreconciledReceipt) -> Result<()> {
        p.launch(move |mut session| async move {
            let acked = session.replay_receipt(&item).await.is_ok();
            Ok((session, Event::Replayed { item, acked }))
        })
    }
    async fn event(id: Uuid, p: &mut Profile, execution: &mut ReadSupervisor, event: Event) -> Result<()> {
        match event {
            Event::Opened => p.state = "reconciling",
            Event::Inspected(offer) => {
                p.consent = Some(Consent {
                    id: Uuid::new_v4(),
                    offer,
                    created: Instant::now(),
                });
                p.state = "awaiting_consent";
            }
            Event::Claimed {
                offer,
                lease,
                started,
                checked,
                current,
            } => {
                let session = p.session.as_ref().ok_or(Error::Authentication)?;
                let principal: &Principal = session.principal();
                let scope = Scope {
                    profile: id,
                    project: offer.project_id,
                };
                let identity = offer.identity();
                let dispatch = lease.dispatch_id;
                let digest = offer.supervised_digest(dispatch);
                let denied = !current || checked.elapsed() >= AUTHORITY_TTL;
                execution
                    .submit_managed(id, principal, offer, lease, started, checked, !denied)
                    .await?;
                p.work = Some(Work {
                    scope,
                    identity,
                    dispatch,
                    digest,
                    checked,
                    denied,
                });
                p.state = "accepted";
            }
            Event::Checked { at, current } => {
                let w = p.work.as_mut().ok_or(Error::Conflict)?;
                if !current || at.elapsed() >= AUTHORITY_TTL {
                    w.denied = true;
                    let _ = execution.cancel(w.scope, w.identity.id);
                } else if execution.refresh_authority(w.scope, w.identity.id, at).is_ok() {
                    w.checked = at;
                }
            }
            Event::Replayed { item, acked } => {
                if acked {
                    execution
                        .acknowledge_managed(
                            Scope {
                                profile: id,
                                project: item.identity.project_id,
                            },
                            item.identity,
                            &item.digest,
                        )
                        .await?;
                }
                if !acked {
                    p.deferred = p.deferred.saturating_add(1);
                }
                // No automatic retry within a scan. Reopen the profile explicitly.
                if !p.session.as_ref().is_some_and(ManagedReadSession::is_usable) || (!acked && !p.reconcile) {
                    p.fail();
                } else {
                    p.state = if p.reconcile { "reconciling" } else { "ready" };
                }
            }
            Event::Idle => {}
        }
        Ok(())
    }
    pub async fn stop(&mut self, execution: &mut ReadSupervisor) {
        for (id, p) in &mut self.profiles {
            if let Some(task) = p.task.take() {
                task.abort();
                let _ = task.await;
            }
            execution.cancel_profile(*id);
        }
        self.profiles.clear();
    }
}
impl Drop for Pilot {
    fn drop(&mut self) {
        for p in self.profiles.values_mut() {
            if let Some(t) = p.task.take() {
                t.abort();
            }
        }
    }
}
