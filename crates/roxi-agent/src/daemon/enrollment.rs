//! Bounded per-profile enrollment steps; network I/O never blocks the daemon control loop.
use super::control::{self, Request};
use crate::{
    Error, Result,
    profiles::{
        Store,
        enrollment::{self, Step},
    },
};
use std::{collections::HashMap, path::Path, sync::Arc};
use tokio::task::JoinHandle;
use uuid::Uuid;

#[derive(Default)]
pub struct Tasks {
    running: HashMap<Uuid, (bool, JoinHandle<Result<Step>>)>,
}
impl Tasks {
    pub fn busy(&self, id: Uuid) -> bool {
        self.running.get(&id).is_some_and(|(_, task)| !task.is_finished())
    }
    pub async fn step(&mut self, store: &Arc<Store>, id: Uuid, cancel: bool) -> Result<Step> {
        if let Some((_, task)) = self.running.get(&id) {
            if !task.is_finished() {
                return Ok(Step::Running);
            }
            let (previous, task) = self.running.remove(&id).ok_or(Error::Conflict)?;
            let result = task.await.map_err(|_| Error::Transport)?;
            if previous == cancel {
                return result;
            }
        }
        // Finished uncollected tasks are bounded by the store's 32 profiles.
        if self.running.values().filter(|(_, task)| !task.is_finished()).count() >= 4 {
            return Ok(Step::Retryable);
        }
        let local = store.clone();
        self.running.insert(
            id,
            (
                cancel,
                tokio::spawn(async move { enrollment::step(&local, id, cancel).await }),
            ),
        );
        Ok(Step::Running)
    }
    pub async fn stop(&mut self) {
        for (_, (_, task)) in self.running.drain() {
            task.abort();
            let _ = task.await;
        }
    }
}

pub async fn create(root: &Path, origin: &str, label: &str) -> Result<Uuid> {
    match Store::open(root) {
        Ok(s) => Ok(s.create(origin, label)?.id),
        Err(Error::Conflict) => {
            let r = control::request(
                root,
                &Request::EnrollmentCreate {
                    origin: origin.into(),
                    label: label.into(),
                },
            )
            .await?;
            if !r.ok {
                return Err(Error::Conflict);
            }
            let value = r.data.ok_or(Error::Invalid)?;
            serde_json::from_value(value["profile_id"].clone()).map_err(|_| Error::Invalid)
        }
        Err(e) => Err(e),
    }
}

pub async fn local_step(root: &Path, id: Uuid, cancel: bool) -> Result<Step> {
    match Store::open(root) {
        Ok(s) => enrollment::step(&s, id, cancel).await,
        Err(Error::Conflict) => {
            let r = control::request(root, &Request::EnrollmentStep { profile_id: id, cancel }).await?;
            if !r.ok {
                if let Some(e) = r.error {
                    eprintln!("{e}");
                }
                return Err(Error::Conflict);
            }
            serde_json::from_value(r.data.ok_or(Error::Invalid)?).map_err(|_| Error::Invalid)
        }
        Err(e) => Err(e),
    }
}
