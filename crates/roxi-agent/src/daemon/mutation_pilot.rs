//! Explicit same-UID mutation pilot; networking never blocks the daemon control loop.
use crate::{
    Error, Result,
    connections::managed_mutation::ManagedMutationSession,
    jobs::{mutation::ManagedOffer, supervisor::ReadSupervisor},
    profiles::Store,
    scheduler::Scope,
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
    Cancel {
        profile_id: Uuid,
        project_id: Uuid,
        job_id: Uuid,
    },
    Reconcile {
        profile_id: Uuid,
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
            | Self::Cancel { profile_id, .. }
            | Self::Reconcile { profile_id, .. }
            | Self::Close { profile_id } => *profile_id,
        }
    }
}
enum Event {
    Opened(Box<ManagedMutationSession>),
    Inspected(Box<ManagedMutationSession>, ManagedOffer),
    Reconciled(Box<ManagedMutationSession>),
    Heartbeat(Box<ManagedMutationSession>),
}
struct Consent {
    id: Uuid,
    session: Box<ManagedMutationSession>,
    offer: ManagedOffer,
    expires: Instant,
}
#[derive(Default)]
struct Profile {
    task: Option<JoinHandle<Result<Event>>>,
    consent: Option<Consent>,
    job: Option<(Scope, Uuid)>,
    state: Option<&'static str>,
    closing: bool,
    session: Option<Box<ManagedMutationSession>>,
    last_beat: Option<Instant>,
}
impl Profile {
    fn status(&self, execution: &ReadSupervisor) -> Value {
        let job = self.job.and_then(|(scope, id)| {
            execution
                .mutation_status(scope, id)
                .map(|state| json!({"id":id,"project_id":scope.project,"state":state}))
        });
        let consent = self
            .consent
            .as_ref()
            .filter(|c| c.expires > Instant::now())
            .map(|c| json!({"id":c.id,"offer":c.offer}));
        json!({"state":self.state.unwrap_or("idle"),"busy":self.task.is_some(),"online":self.session.is_some()||self.consent.is_some()||self.job.is_some_and(|(scope,job)|execution.is_active(scope,job)),"consent":consent,"job":job})
    }
}
#[derive(Default)]
pub struct Pilot {
    profiles: BTreeMap<Uuid, Profile>,
}
impl Pilot {
    pub fn owns(&self, id: Uuid) -> bool {
        self.profiles.contains_key(&id)
    }
    pub(crate) fn release_idle(&mut self, id: Uuid, execution: &ReadSupervisor) -> Result<()> {
        let p = self.profiles.get(&id).ok_or(Error::Invalid)?;
        if p.closing
            || !matches!(p.state, Some("ready" | "reconciled" | "consent_expired"))
            || p.task.is_some()
            || p.consent.is_some()
            || p.session.is_none()
            || execution.mutation_busy(id)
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
        if id.is_nil() || !execution.mutation_enabled() || store.enabled(id)? {
            return Err(Error::Authentication);
        }
        let opening = matches!(
            request,
            Request::Open { .. } | Request::Inspect { .. } | Request::Reconcile { .. }
        );
        if !self.owns(id) {
            if !opening {
                return Err(Error::Invalid);
            }
            if self.profiles.len() >= 8 {
                return Err(Error::Capacity);
            }
            self.profiles.insert(id, Profile::default());
        }
        let p = self.profiles.get_mut(&id).ok_or(Error::Invalid)?;
        if let Some(session) = execution.take_mutation_session(id) {
            if !p.closing {
                p.session = Some(session);
                p.last_beat = Some(Instant::now());
                p.state = Some("ready");
            }
        }

        if p.closing && !matches!(request, Request::Status { .. }) {
            return Err(Error::Conflict);
        }
        match request {
            Request::Open { .. } => {
                if p.session.is_some() || p.task.is_some() || p.consent.is_some() || execution.mutation_busy(id) {
                    return Err(Error::Conflict);
                }
                let local = store.clone();
                p.task = Some(tokio::spawn(async move {
                    Ok(Event::Opened(Box::new(
                        ManagedMutationSession::open_local(&local, id).await?,
                    )))
                }));
                p.state = Some("connecting");
            }
            Request::Inspect { job_id, .. } => {
                if p.task.is_some() || execution.mutation_busy(id) || job_id.is_nil() {
                    return Err(Error::Conflict);
                }
                let previous = p.consent.take().map(|c| c.session).or_else(|| p.session.take());
                p.job = None;
                let local = store.clone();
                p.task = Some(tokio::spawn(async move {
                    let mut session = match previous {
                        Some(s) => s,
                        None => Box::new(ManagedMutationSession::open_local(&local, id).await?),
                    };
                    let offer = session.offer(job_id).await?;
                    if offer.state != "pending_approval" || offer.dispatch_id.is_some() {
                        return Err(Error::Conflict);
                    }
                    Ok(Event::Inspected(session, offer))
                }));
                p.state = Some("inspecting");
            }
            Request::Approve { consent_id, root, .. } => {
                if p.task.is_some()
                    || execution.mutation_busy(id)
                    || root.len() > 4096
                    || root.chars().any(char::is_control)
                {
                    return Err(Error::Conflict);
                }
                let consent = p.consent.take().ok_or(Error::Authentication)?;
                if consent.id != consent_id || consent.expires <= Instant::now() {
                    return Err(Error::Authentication);
                }
                let job = consent.offer.id;
                let scope = Scope {
                    profile: id,
                    project: consent.offer.project_id,
                };
                execution
                    .queue_mutation(*consent.session, consent.offer, Path::new(&root))
                    .await?;
                p.job = Some((scope, job));
                p.state = Some("accepted");
            }
            Request::Status { .. } => {}
            Request::Cancel { project_id, job_id, .. } => {
                let scope = Scope {
                    profile: id,
                    project: project_id,
                };
                if p.job != Some((scope, job_id)) {
                    return Err(Error::Invalid);
                }
                execution.cancel(scope, job_id)?;
            }
            Request::Reconcile { job_id, .. } => {
                if p.task.is_some() || p.consent.is_some() || execution.mutation_busy(id) || job_id.is_nil() {
                    return Err(Error::Conflict);
                }
                let journal = execution.mutation_journal(id).await?;
                let local = store.clone();
                let previous = p.session.take();
                p.task = Some(tokio::spawn(async move {
                    let session = match previous {
                        Some(s) => s,
                        None => Box::new(ManagedMutationSession::open_local(&local, id).await?),
                    };
                    Ok(Event::Reconciled(
                        ReadSupervisor::reconcile_mutation(journal, session, job_id).await?,
                    ))
                }));
                p.state = Some("reconciling");
            }
            Request::Close { .. } => {
                p.consent = None;
                p.session = None;
                if let Some(task) = p.task.take() {
                    task.abort();
                    let _ = task.await;
                }
                execution.cancel_profile(id);
                p.closing = true;
                p.state = Some("closing");
            }
        }
        Ok(p.status(execution))
    }
    pub async fn tick(&mut self, execution: &mut ReadSupervisor) {
        for (id, p) in &mut self.profiles {
            if let Some(session) = execution.take_mutation_session(*id) {
                if !p.closing {
                    p.session = Some(session);
                    p.last_beat = Some(Instant::now());
                    p.state = Some("ready");
                }
            }
            if p.state == Some("accepted") && !execution.mutation_busy(*id) && p.session.is_none() {
                p.state = Some("reconnect_required");
            }
            if p.consent.as_ref().is_some_and(|c| c.expires <= Instant::now()) {
                p.session = p.consent.take().map(|c| c.session);
                p.last_beat = Some(Instant::now() - Duration::from_secs(5));
                p.state = Some("consent_expired");
            }
            if p.task.as_ref().is_some_and(|t| t.is_finished()) {
                let task = p.task.take().expect("finished task");
                match task.await {
                    Ok(Ok(Event::Inspected(session, offer))) => {
                        p.consent = Some(Consent {
                            id: Uuid::new_v4(),
                            session,
                            offer,
                            expires: Instant::now() + Duration::from_secs(30),
                        });
                        p.state = Some("awaiting_consent");
                    }
                    Ok(Ok(Event::Opened(session))) => {
                        p.session = Some(session);
                        p.last_beat = Some(Instant::now());
                        p.state = Some("ready");
                    }
                    Ok(Ok(Event::Heartbeat(session))) => {
                        p.session = Some(session);
                        p.last_beat = Some(Instant::now());
                    }
                    Ok(Ok(Event::Reconciled(session))) => {
                        p.session = Some(session);
                        p.last_beat = Some(Instant::now());
                        p.state = Some("reconciled");
                    }
                    _ => {
                        p.state = Some("reconnect_required");
                        p.consent = None;
                    }
                }
            }
            if !p.closing
                && p.task.is_none()
                && p.consent.is_none()
                && p.last_beat.is_some_and(|t| t.elapsed() >= Duration::from_secs(5))
            {
                if let Some(mut session) = p.session.take() {
                    p.task = Some(tokio::spawn(async move {
                        session.keepalive().await?;
                        Ok(Event::Heartbeat(session))
                    }));
                }
            }
        }
        self.profiles.retain(|id, p| !p.closing || execution.mutation_busy(*id));
    }
    pub async fn stop(&mut self, execution: &ReadSupervisor) {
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
