//! Admission and fair slot allocation only. No shell dispatch is implemented.
use super::workspaces::Workspaces;
use crate::{Error, Result};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use uuid::Uuid;
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Scope {
    pub profile: Uuid,
    pub project: Uuid,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lane {
    Read,
    Mutation,
    Process,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Request {
    pub id: Uuid,
    pub scope: Scope,
    pub actor: Uuid,
    pub workspace: Uuid,
    pub lane: Lane,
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
#[derive(Clone, Copy, Debug)]
pub struct QueueLimits {
    pub per_profile: usize,
    pub per_actor: usize,
}
pub struct Scheduler {
    limits: Limits,
    queues: BTreeMap<Scope, VecDeque<Request>>,
    order: VecDeque<Scope>,
    profiles: VecDeque<Uuid>,
    queue_limits: QueueLimits,
    workspaces: Option<Workspaces>,
    running: BTreeMap<Uuid, Request>,
    known: BTreeSet<Uuid>,
}
impl Scheduler {
    /// Legacy diagnostic-only scheduler; IDs alone do not establish workspace isolation.
    pub fn new(limits: Limits) -> Result<Self> {
        Self::build(
            limits,
            QueueLimits {
                per_profile: limits.queue_total,
                per_actor: limits.queue_per_project,
            },
            None,
        )
    }
    /// Explicit local bindings are required for all scoped requests.
    pub fn new_scoped(limits: Limits, queue_limits: QueueLimits) -> Result<Self> {
        Self::build(limits, queue_limits, Some(Workspaces::default()))
    }
    fn build(limits: Limits, queue_limits: QueueLimits, workspaces: Option<Workspaces>) -> Result<Self> {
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
            || queue_limits.per_profile == 0
            || queue_limits.per_actor == 0
            || queue_limits.per_profile > limits.queue_total
            || queue_limits.per_actor > queue_limits.per_profile
        {
            return Err(Error::Invalid);
        }
        Ok(Self {
            limits,
            queues: BTreeMap::new(),
            order: VecDeque::new(),
            profiles: VecDeque::new(),
            queue_limits,
            workspaces,
            running: BTreeMap::new(),
            known: BTreeSet::new(),
        })
    }
    pub fn register_workspace(&mut self, scope: Scope, id: Uuid, root: &Path) -> Result<()> {
        self.workspaces
            .as_mut()
            .ok_or(Error::Isolation)?
            .register(scope, id, root)
    }
    pub(crate) fn approved_workspace(
        &self,
        scope: Scope,
        id: Uuid,
        path: &Path,
    ) -> Result<crate::filesystem::Workspace> {
        self.workspaces
            .as_ref()
            .ok_or(Error::Isolation)?
            .approved(scope, id, path)
    }
    pub fn unregister_workspace(&mut self, scope: Scope, id: Uuid) -> Result<()> {
        if self
            .running
            .values()
            .chain(self.queues.values().flatten())
            .any(|r| r.scope == scope && r.workspace == id)
        {
            return Err(Error::Conflict);
        }
        self.workspaces.as_mut().ok_or(Error::Isolation)?.remove(scope, id)
    }
    pub fn enqueue(&mut self, req: Request) -> Result<()> {
        if [req.id, req.scope.profile, req.scope.project, req.actor, req.workspace]
            .iter()
            .any(Uuid::is_nil)
        {
            return Err(Error::Invalid);
        }
        if req.lane == Lane::Process && self.workspaces.is_none() {
            return Err(Error::Isolation);
        }
        if self.known.contains(&req.id) {
            return Err(Error::Conflict);
        }
        if self.known.len() - self.running.len() >= self.limits.queue_total {
            return Err(Error::Capacity);
        }
        if self
            .workspaces
            .as_ref()
            .is_some_and(|w| !w.current(req.scope, req.workspace))
        {
            return Err(Error::Authentication);
        }
        let queued = || self.queues.values().flatten();
        if queued().filter(|r| r.scope.profile == req.scope.profile).count() >= self.queue_limits.per_profile
            || queued().filter(|r| r.scope.project == req.scope.project).count() >= self.limits.queue_per_project
            || queued()
                .filter(|r| r.scope.profile == req.scope.profile && r.actor == req.actor)
                .count()
                >= self.queue_limits.per_actor
        {
            return Err(Error::Capacity);
        }
        if !self.profiles.contains(&req.scope.profile) {
            self.profiles.push_back(req.scope.profile);
        }
        let q = self.queues.entry(req.scope).or_default();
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
        // A changed active root invalidates the overlap proof. Until the owner
        // releases it, do not admit new scoped work on an uncertain topology.
        if self
            .workspaces
            .as_ref()
            .is_some_and(|w| self.running.values().any(|r| !w.current(r.scope, r.workspace)))
        {
            return None;
        }
        // Bound filesystem revalidation to distinct workspaces per scheduling turn,
        // even when a blocked scope contains many queued operations.
        let mut current_roots = BTreeMap::new();
        // Round-robin across profiles first, then projects within a profile.
        // Opening extra projects cannot multiply a profile's scheduling turns.
        for _ in 0..self.profiles.len() {
            let profile = self.profiles.pop_front()?;
            self.profiles.push_back(profile);
            if self.running.values().filter(|r| r.scope.profile == profile).count() >= self.limits.per_profile {
                continue;
            }
            let mut selected = None;
            for scope in self.order.iter().copied().filter(|s| s.profile == profile) {
                if self
                    .running
                    .values()
                    .filter(|r| r.scope.project == scope.project)
                    .count()
                    >= self.limits.per_project
                {
                    continue;
                }
                let q = self.queues.get(&scope)?;
                if let Some(index) = q.iter().position(|req| {
                    (req.lane == Lane::Read || admission.disk_free.is_some_and(|d| d >= self.limits.min_disk_free))
                        && self
                            .running
                            .values()
                            .filter(|j| j.scope.profile == profile && j.actor == req.actor)
                            .count()
                            < self.limits.per_actor
                        && self.workspaces.as_ref().is_none_or(|w| {
                            *current_roots
                                .entry((req.scope, req.workspace))
                                .or_insert_with(|| w.current(req.scope, req.workspace))
                        })
                        && !self.running.values().any(|j| {
                            if let Some(w) = &self.workspaces {
                                w.conflicts(*j, *req)
                            } else {
                                j.workspace == req.workspace
                            }
                        })
                }) {
                    selected = Some((scope, index));
                    break;
                }
            }
            if let Some((scope, index)) = selected {
                let q = self.queues.get_mut(&scope)?;
                let req = q.remove(index)?;
                self.order.retain(|s| *s != scope);
                if q.is_empty() {
                    self.queues.remove(&scope);
                } else {
                    self.order.push_back(scope);
                }
                if !self.order.iter().any(|s| s.profile == profile) {
                    self.profiles.retain(|p| *p != profile);
                }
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
            if !self.order.iter().any(|s| s.profile == scope.profile) {
                self.profiles.retain(|p| *p != scope.profile);
            }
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
