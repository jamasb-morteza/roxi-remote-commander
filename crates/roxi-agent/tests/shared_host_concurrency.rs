use roxi_agent::{
    Error,
    scheduler::{Admission, Limits, Request, Scheduler, Scope},
};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use tokio::task::JoinSet;
use uuid::Uuid;

#[tokio::test]
async fn shared_host_scheduler_isolates_failures_and_runs_projects_concurrently() {
    let limits = Limits {
        host: 4,
        per_profile: 4,
        per_project: 1,
        per_actor: 1,
        queue_per_project: 16,
        queue_total: 64,
        min_disk_free: 0,
    };
    let mut scheduler = Scheduler::new(limits).unwrap();
    let profile = Uuid::new_v4();
    let projects: [Uuid; 4] = [Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4()];
    let failing_project = projects[3];

    // Two 45ms tasks per healthy project = 270ms serial baseline across the 3 healthy projects.
    for project in projects {
        for _ in 0..2 {
            scheduler
                .enqueue(Request {
                    id: Uuid::new_v4(),
                    scope: Scope { profile, project },
                    actor: Uuid::new_v4(),
                    workspace: Uuid::new_v4(),
                    lane: roxi_agent::scheduler::Lane::Read,
                })
                .unwrap();
        }
    }

    let admission = Admission {
        disk_free: None,
        isolation_verified: true,
        memory_available: Some(1024),
        min_memory_available: 0,
    };

    let started = Instant::now();
    let mut tasks: JoinSet<(Request, std::result::Result<(), Error>)> = JoinSet::new();
    let mut succeeded_by_project: BTreeMap<Uuid, usize> = BTreeMap::new();
    let mut failed_by_project: BTreeMap<Uuid, usize> = BTreeMap::new();

    loop {
        while let Some(req) = scheduler.take(admission) {
            tasks.spawn(async move {
                if req.scope.project == failing_project {
                    (req, Err(Error::Transport))
                } else {
                    tokio::time::sleep(Duration::from_millis(45)).await;
                    (req, Ok(()))
                }
            });
        }
        if let Some(joined) = tasks.join_next().await {
            let (req, outcome) = joined.unwrap();
            scheduler.finish(req.scope, req.id).unwrap();
            match outcome {
                Ok(()) => *succeeded_by_project.entry(req.scope.project).or_default() += 1,
                Err(_) => *failed_by_project.entry(req.scope.project).or_default() += 1,
            }
        } else if scheduler.queued() == 0 {
            break;
        } else {
            panic!("scheduler stalled with queued work");
        }
    }

    let elapsed = started.elapsed();
    // 3 healthy projects running concurrently should finish 2 waves of 45ms well below 220ms.
    assert!(
        elapsed < Duration::from_millis(220),
        "expected parallel speedup over 270ms serial baseline, got {elapsed:?}"
    );

    for healthy in &projects[..3] {
        assert_eq!(succeeded_by_project.get(healthy).copied(), Some(2));
        assert_eq!(failed_by_project.get(healthy).copied(), None);
    }
    assert_eq!(succeeded_by_project.get(&failing_project).copied(), None);
    assert_eq!(failed_by_project.get(&failing_project).copied(), Some(2));
}
