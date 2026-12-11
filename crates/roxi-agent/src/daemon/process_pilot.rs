//! Same-UID opt-in control of the fixed process recipe; network work stays off the control loop.
use crate::{
    Error, Result,
    connections::managed_process::ManagedProcessSession,
    jobs::{
        process::{Approval, ManagedOffer},
        supervisor::ReadSupervisor,
    },
    profiles::Store,
    scheduler::Scope,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::task::JoinHandle;
use uuid::Uuid;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    Inspect {
        profile_id: Uuid,
        job_id: Uuid,
        root: String,
    },
    Approve {
        profile_id: Uuid,
        consent_id: Uuid,
        digest: String,
    },
    Status {
        profile_id: Uuid,
    },
    Close {
        profile_id: Uuid,
    },
}

impl Request {
    pub fn profile(&self) -> Uuid {
        match self {
            Self::Inspect { profile_id, .. }
            | Self::Approve { profile_id, .. }
            | Self::Status { profile_id }
            | Self::Close { profile_id } => *profile_id,
        }
    }
}

struct Consent {
    id: Uuid,
    expires: Instant,
    approval: Approval,
    session: ManagedProcessSession,
    offer: ManagedOffer,
    root: PathBuf,
}

enum Entry {
    Inspecting(JoinHandle<Result<(ManagedProcessSession, ManagedOffer, PathBuf)>>),
    Closing(JoinHandle<Result<(ManagedProcessSession, ManagedOffer, PathBuf)>>),
    Awaiting(Box<Consent>),
    Active(Scope, Uuid),
    Rejected,
}

#[derive(Default)]
pub(super) struct Pilot(BTreeMap<Uuid, Entry>);

impl Pilot {
    pub(super) fn owns(&self, profile: Uuid) -> bool {
        self.0.get(&profile).is_some_and(|s| !matches!(s, Entry::Rejected))
    }

    fn status(&self, profile: Uuid) -> Value {
        match self.0.get(&profile) {
            Some(Entry::Inspecting(_)) => json!({"state":"inspecting"}),
            Some(Entry::Closing(_)) => json!({"state":"closing"}),
            Some(Entry::Awaiting(c)) if c.expires > Instant::now() => {
                json!({"state":"awaiting_consent","consent":{"id":c.id,"approval":c.approval}})
            }
            Some(Entry::Active(scope, job)) => json!({"state":"active","job_id":job,"project_id":scope.project}),
            Some(Entry::Rejected) => json!({"state":"rejected"}),
            _ => json!({"state":"idle"}),
        }
    }

    pub(super) fn control(
        &mut self,
        store: &Arc<Store>,
        execution: &mut ReadSupervisor,
        request: Request,
    ) -> Result<Value> {
        let profile = request.profile();
        if store.enabled(profile)? {
            return Err(Error::Authentication);
        }
        match request {
            Request::Inspect { job_id, root, .. } => {
                let root = PathBuf::from(root);
                if job_id.is_nil() || !root.is_absolute() || root.as_os_str().len() > 4096 {
                    return Err(Error::Invalid);
                }
                if self.owns(profile) {
                    return Err(Error::Conflict);
                }
                if self.0.len() >= 64 && !self.0.contains_key(&profile) {
                    return Err(Error::Capacity);
                }
                let store = store.clone();
                let task = tokio::spawn(async move {
                    tokio::time::timeout(Duration::from_secs(8), async move {
                        let mut session = ManagedProcessSession::open_local(&store, profile).await?;
                        let offer = session.offer(job_id).await?;
                        Ok((session, offer, root))
                    })
                    .await
                    .map_err(|_| Error::Transport)?
                });
                self.0.insert(profile, Entry::Inspecting(task));
            }
            Request::Approve { consent_id, digest, .. } => {
                let Some(Entry::Awaiting(c)) = self.0.get(&profile) else {
                    return Err(Error::Conflict);
                };
                if c.id != consent_id || c.approval.digest != digest || c.expires <= Instant::now() {
                    return Err(Error::Authentication);
                }
                let Some(Entry::Awaiting(c)) = self.0.remove(&profile) else {
                    return Err(Error::Conflict);
                };
                let scope = Scope {
                    profile,
                    project: c.offer.project_id,
                };
                let job = c.offer.id;
                execution.enqueue_process(c.session, c.offer, &c.root, |current| {
                    if current.digest != digest {
                        return Err(Error::Authentication);
                    }
                    Ok(())
                })?;
                self.0.insert(profile, Entry::Active(scope, job));
            }
            Request::Status { .. } => {}
            Request::Close { .. } => match self.0.remove(&profile) {
                Some(Entry::Inspecting(task)) | Some(Entry::Closing(task)) => {
                    task.abort();
                    self.0.insert(profile, Entry::Closing(task));
                }
                Some(Entry::Active(scope, job)) if execution.is_active(scope, job) => {
                    execution.cancel(scope, job)?;
                    self.0.insert(profile, Entry::Active(scope, job));
                }
                _ => {}
            },
        }
        Ok(self.status(profile))
    }

    pub(super) async fn tick(&mut self, execution: &ReadSupervisor) {
        let changed: Vec<_> = self
            .0
            .iter()
            .filter_map(|(profile, entry)| match entry {
                Entry::Inspecting(task) | Entry::Closing(task) if task.is_finished() => Some(*profile),
                Entry::Awaiting(c) if c.expires <= Instant::now() => Some(*profile),
                Entry::Active(scope, job) if !execution.is_active(*scope, *job) => Some(*profile),
                _ => None,
            })
            .collect();
        for profile in changed {
            if let Some(Entry::Inspecting(task)) = self.0.remove(&profile) {
                let entry = match task.await {
                    Ok(Ok((session, offer, root))) => match execution.preview_process(&session, &offer, &root) {
                        Ok(approval) => Entry::Awaiting(Box::new(Consent {
                            id: Uuid::new_v4(),
                            expires: Instant::now() + Duration::from_secs(30),
                            approval,
                            session,
                            offer,
                            root,
                        })),
                        Err(_) => Entry::Rejected,
                    },
                    _ => Entry::Rejected,
                };
                self.0.insert(profile, entry);
            }
        }
    }

    pub(super) fn stop(&mut self, execution: &ReadSupervisor) {
        for (_, entry) in std::mem::take(&mut self.0) {
            match entry {
                Entry::Inspecting(task) | Entry::Closing(task) => task.abort(),
                Entry::Active(scope, job) => {
                    let _ = execution.cancel(scope, job);
                }
                _ => {}
            }
        }
    }
}
