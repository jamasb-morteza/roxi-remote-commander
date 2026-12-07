//! Admission and fair slot allocation only. No shell dispatch is implemented.
use crate::{Error, Result};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use uuid::Uuid;
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Scope {
    pub profile: Uuid,
    pub project: Uuid,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub id: Uuid,
    pub scope: Scope,
    pub actor: Uuid,
    pub workspace: Uuid,
    pub write_heavy: bool,
}
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub host: usize,
    pub per_profile: usize,
    pub per_project: usize,
    pub per_actor: usize,
    pub queue_per_project: usize,
    pub queue_total: usize,
    pub min_disk_free: u64,
}
#[derive(Clone, Copy, Debug)]
pub struct Admission {
    pub disk_free: Option<u64>,
    pub isolation_verified: bool,
    pub memory_available: Option<u64>,
    pub min_memory_available: u64,
}
pub struct Scheduler {
    limits: Limits,
    queues: BTreeMap<Scope, VecDeque<Request>>,
    order: VecDeque<Scope>,
    running: BTreeMap<Uuid, Request>,
    known: BTreeSet<Uuid>,
}
impl Scheduler {
    pub fn new(limits: Limits) -> Result<Self> {
        if limits.host == 0
            || limits.host > 128
            || limits.per_profile == 0
            || limits.per_project == 0
            || limits.per_actor == 0
            || limits.queue_per_project == 0
            || limits.queue_total == 0
            || limits.queue_total > 10000
            || limits.per_profile > limits.host
            || limits.per_project > limits.host
            || limits.per_actor > limits.host
            || limits.queue_per_project > limits.queue_total
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            limits,
            queues: BTreeMap::new(),
            order: VecDeque::new(),
            running: BTreeMap::new(),
            known: BTreeSet::new(),
        })
    }
    pub fn enqueue(&mut self, req: Request) -> Result<()> {
        if [req.id, req.scope.profile, req.scope.project, req.actor, req.workspace]
            .iter()
            .any(Uuid::is_nil)
        {
            return Err(Error::Invalid);
        }
        if self.known.contains(&req.id) {
            return Err(Error::Conflict);
        }
        if self.known.len() - self.running.len() >= self.limits.queue_total {
            return Err(Error::Capacity);
        }
        let q = self.queues.entry(req.scope).or_default();
        if q.len() >= self.limits.queue_per_project {
            return Err(Error::Capacity);
        }
        if q.is_empty() {
            self.order.push_back(req.scope);
        }
        q.push_back(req);
        self.known.insert(req.id);
        Ok(())
    }
    pub fn take(&mut self, admission: Admission) -> Option<Request> {
        if !admission.isolation_verified
            || admission
                .memory_available
                .is_none_or(|m| m < admission.min_memory_available)
            || self.running.len() >= self.limits.host
        {
            return None;
        }
        for _ in 0..self.order.len() {
            let scope = self.order.pop_front()?;
            let profile_count = self
                .running
                .values()
                .filter(|j| j.scope.profile == scope.profile)
                .count();
            let project_count = self
                .running
                .values()
                .filter(|j| j.scope.project == scope.project)
                .count();
            let q = self.queues.get_mut(&scope)?;
            // Stable round-robin among scopes; eligible work within a scope may bypass blocked actor.
            let index = if profile_count < self.limits.per_profile && project_count < self.limits.per_project {
                q.iter().position(|req| {
                    (!req.write_heavy || admission.disk_free.is_some_and(|d| d >= self.limits.min_disk_free))
                        && self.running.values().filter(|j| j.actor == req.actor).count() < self.limits.per_actor
                        && !self.running.values().any(|j| j.workspace == req.workspace)
                })
            } else {
                None
            };
            let selected = index.and_then(|i| q.remove(i));
            if q.is_empty() {
                self.queues.remove(&scope);
            } else {
                self.order.push_back(scope);
            }
            if let Some(req) = selected {
                self.running.insert(req.id, req);
                return Some(req);
            }
        }
        None
    }
    pub fn finish(&mut self, scope: Scope, id: Uuid) -> Result<()> {
        if self.running.get(&id).is_none_or(|r| r.scope != scope) {
            return Err(Error::Invalid);
        }
        self.running.remove(&id);
        self.known.remove(&id);
        Ok(())
    }
    pub fn cancel_queued(&mut self, scope: Scope, id: Uuid) -> Result<()> {
        let q = self.queues.get_mut(&scope).ok_or(Error::Invalid)?;
        let index = q.iter().position(|r| r.id == id).ok_or(Error::Invalid)?;
        q.remove(index);
        self.known.remove(&id);
        if q.is_empty() {
            self.queues.remove(&scope);
            self.order.retain(|s| *s != scope);
        }
        Ok(())
    }
    pub fn running(&self) -> usize {
        self.running.len()
    }
    pub fn queued(&self) -> usize {
        self.known.len() - self.running.len()
    }
}
