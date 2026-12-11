use roxi_agent::{
    Error,
    connections::supervisor::{State, Supervisor},
    journal::{JobIdentity, Journal},
    profiles::Store,
    resources::{self, Alert, Sample},
    scheduler::{Admission, Limits, Request, Scheduler, Scope},
};
use std::{
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use uuid::Uuid;
#[test]
fn profile_keys_are_independent_and_store_locked() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("agent");
    let s = Store::open(&root).unwrap();
    let install = s.installation_id().unwrap();
    assert!(Store::open(&root).is_err());
    let a = s.create("https://server.example.test", "Company").unwrap();
    let b = s.create("https://server.example.test", "Personal").unwrap();
    assert_ne!(a.public_key, b.public_key);
    assert_ne!(a.id, b.id);
    assert_eq!(s.list().unwrap().len(), 2);
    let message = b"fixture";
    let signature = hex::decode(s.sign(a.id, message).unwrap()).unwrap();
    let verify = |public: &str| {
        ring::signature::UnparsedPublicKey::new(&ring::signature::ED25519, hex::decode(public).unwrap())
            .verify(message, &signature)
    };
    assert!(verify(&a.public_key).is_ok());
    assert!(verify(&b.public_key).is_err());
    let key = s.profile_dir(a.id).join("identity.pkcs8");
    assert_eq!(std::fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600);
    assert!(s.create("http://server.example.test", "insecure").is_err());
    assert!(s.create("https://user:pass@server.example.test", "userinfo").is_err());
    drop(s);
    let s = Store::open(&root).unwrap();
    assert_eq!(s.installation_id().unwrap(), install);
    std::fs::set_permissions(&key, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(s.sign(a.id, message).is_err());
}
#[test]
fn symlinked_secret_is_rejected() {
    let tmp = tempfile::tempdir().unwrap();
    let s = Store::open(&tmp.path().join("agent")).unwrap();
    let a = s.create("https://server.example.test", "A").unwrap();
    let b = s.create("https://server.example.test", "B").unwrap();
    let path = s.profile_dir(a.id).join("identity.pkcs8");
    std::fs::remove_file(&path).unwrap();
    symlink(s.profile_dir(b.id).join("identity.pkcs8"), path).unwrap();
    assert!(s.sign(a.id, b"fixture").is_err());
}
#[tokio::test]
async fn journal_is_profile_bound_and_unknown_is_not_replayed() {
    let tmp = tempfile::tempdir().unwrap();
    let s = Store::open(&tmp.path().join("agent")).unwrap();
    let a = s.create("https://server.example.test", "A").unwrap();
    let b = s.create("https://server.example.test", "B").unwrap();
    let j = Journal::open(&s.profile_dir(a.id), a.id).await.unwrap();
    let k = Journal::open(&s.profile_dir(b.id), b.id).await.unwrap();
    let id = JobIdentity {
        id: Uuid::new_v4(),
        project_id: Uuid::new_v4(),
        workspace_id: Uuid::new_v4(),
        actor_id: 1,
    };
    let digest = "ab".repeat(32);
    assert!(Journal::open(&s.profile_dir(a.id), a.id).await.is_err());
    assert_eq!(j.accept(id, &digest).await.unwrap(), "accepted");
    j.mark_running(id).await.unwrap();
    assert_eq!(j.accept(id, &digest).await.unwrap(), "running");
    assert!(j.accept(id, &"cd".repeat(32)).await.is_err());
    assert!(k.unresolved(id.project_id, id.actor_id, 10).await.unwrap().is_empty());
    assert!(j.unresolved(id.project_id, 2, 10).await.unwrap().is_empty());
    assert!(j.unresolved(Uuid::new_v4(), id.actor_id, 10).await.unwrap().is_empty());
    assert!(j.accept(JobIdentity { actor_id: 2, ..id }, &digest).await.is_err());
    assert!(
        j.accept(
            JobIdentity {
                project_id: Uuid::new_v4(),
                ..id
            },
            &digest
        )
        .await
        .is_err()
    );
    j.close().await;
    let j = Journal::open(&s.profile_dir(a.id), a.id).await.unwrap();
    assert_eq!(j.recover_after_process_restart().await.unwrap(), 1);
    assert_eq!(j.accept(id, &digest).await.unwrap(), "unknown");
    assert!(j.mark_running(id).await.is_err());
}
#[tokio::test]
async fn telemetry_spool_has_monotonic_sequences_and_bounded_retention() {
    let tmp = tempfile::tempdir().unwrap();
    let s = Store::open(&tmp.path().join("agent")).unwrap();
    let a = s.create("https://server.example.test", "A").unwrap();
    let j = Journal::open(&s.profile_dir(a.id), a.id).await.unwrap();
    let sample = Sample {
        scope: "fixture".into(),
        ..Sample::default()
    };
    for chunk in vec![sample.clone(); 1002].chunks(128) {
        j.append_metrics(chunk).await.unwrap();
    }
    let rows = j.metric_page(0, 1000).await.unwrap();
    assert_eq!(rows.len(), 1000);
    assert_eq!(rows.first().unwrap().0, 3);
    assert_eq!(rows.last().unwrap().0, 1002);
    assert!(j.metric_page(0, 1001).await.is_err());
    j.close().await;
    let j = Journal::open(&s.profile_dir(a.id), a.id).await.unwrap();
    assert_eq!(j.append_metric(&sample).await.unwrap(), 1003);
}
fn limits() -> Limits {
    Limits {
        host: 4,
        per_profile: 2,
        per_project: 2,
        per_actor: 2,
        queue_per_project: 8,
        queue_total: 32,
        min_disk_free: 100,
    }
}
fn admission() -> Admission {
    Admission {
        disk_free: Some(1000),
        isolation_verified: true,
        memory_available: Some(1000),
        min_memory_available: 100,
    }
}
fn request(scope: Scope, actor: Uuid, workspace: Uuid, write_heavy: bool) -> Request {
    Request {
        id: Uuid::new_v4(),
        scope,
        actor,
        workspace,
        lane: if write_heavy {
            roxi_agent::scheduler::Lane::Mutation
        } else {
            roxi_agent::scheduler::Lane::Read
        },
    }
}
#[test]
fn four_projects_get_fair_progress_without_global_serialization() {
    let mut s = Scheduler::new(limits()).unwrap();
    let scopes = (0..4)
        .map(|_| Scope {
            profile: Uuid::new_v4(),
            project: Uuid::new_v4(),
        })
        .collect::<Vec<_>>();
    for scope in &scopes {
        let actor = Uuid::new_v4();
        for _ in 0..2 {
            s.enqueue(request(*scope, actor, Uuid::new_v4(), false)).unwrap();
        }
    }
    let first = (0..4).map(|_| s.take(admission()).unwrap()).collect::<Vec<_>>();
    assert_eq!(first.iter().map(|r| r.scope).collect::<Vec<_>>(), scopes);
    assert_eq!(s.running(), 4);
    assert_eq!(s.queued(), 4);
    assert!(s.take(admission()).is_none());
    assert!(s.finish(scopes[1], first[0].id).is_err());
    s.finish(scopes[0], first[0].id).unwrap();
    assert_eq!(s.take(admission()).unwrap().scope, scopes[0]);
}
#[test]
fn workspace_lock_and_resource_admission_are_fail_closed() {
    let mut s = Scheduler::new(limits()).unwrap();
    let a = Scope {
        profile: Uuid::new_v4(),
        project: Uuid::new_v4(),
    };
    let b = Scope {
        profile: Uuid::new_v4(),
        project: Uuid::new_v4(),
    };
    let root = Uuid::new_v4();
    let first = request(a, Uuid::new_v4(), root, false);
    let blocked = request(b, Uuid::new_v4(), root, false);
    let other = request(b, Uuid::new_v4(), Uuid::new_v4(), false);
    for req in [first, blocked, other] {
        s.enqueue(req).unwrap();
    }
    assert!(
        s.take(Admission {
            isolation_verified: false,
            ..admission()
        })
        .is_none()
    );
    assert!(
        s.take(Admission {
            memory_available: None,
            ..admission()
        })
        .is_none()
    );
    assert_eq!(s.take(admission()).unwrap(), first);
    assert_eq!(s.take(admission()).unwrap(), other);
    assert!(s.take(admission()).is_none());
    s.finish(a, first.id).unwrap();
    assert_eq!(s.take(admission()).unwrap(), blocked);
    let heavy = request(a, Uuid::new_v4(), Uuid::new_v4(), true);
    s.enqueue(heavy).unwrap();
    assert!(
        s.take(Admission {
            disk_free: None,
            ..admission()
        })
        .is_none()
    );
    assert!(
        s.take(Admission {
            disk_free: Some(99),
            ..admission()
        })
        .is_none()
    );
    assert_eq!(s.take(admission()).unwrap(), heavy);
}
#[tokio::test]
async fn supervisor_retries_independently_and_stops_on_auth_rejection() {
    let mut sup = Supervisor::default();
    let a = Uuid::new_v4();
    let b = Uuid::new_v4();
    let attempts = Arc::new(AtomicUsize::new(0));
    let count = attempts.clone();
    sup.start(a, move || {
        let c = count.clone();
        async move {
            c.fetch_add(1, Ordering::SeqCst);
            Err(Error::Transport)
        }
    })
    .unwrap();
    sup.start(b, || async { Err(Error::Authentication) }).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(sup.state(b), Some(State::AuthenticationRejected));
    assert_eq!(sup.state(a), Some(State::Backoff));
    tokio::time::sleep(Duration::from_millis(1100)).await;
    assert!(attempts.load(Ordering::SeqCst) >= 2);
    sup.stop(b).await.unwrap();
    assert!(sup.state(a).is_some());
    sup.stop(a).await.unwrap();
    assert!(sup.state(a).is_none());
}
#[test]
fn measured_resources_are_read_only_and_unknown_is_distinct() {
    let sample = resources::sample_own(Path::new("/")).unwrap();
    assert!(sample.disk_available_bytes.is_some());
    assert!(sample.disk_total_bytes.unwrap() >= sample.disk_available_bytes.unwrap());
    assert_eq!(sample.scope, "own_cgroup_not_worker");
    assert!(!resources::capabilities().unwrap().execution_isolation_verified);
    assert_eq!(resources::rate_per_second(Some(100), Some(200), 500), Some(200.0));
    assert_eq!(resources::rate_per_second(Some(200), Some(100), 500), None);
    assert!(resources::alerts(&Sample::default(), None, 100, 100).contains(&Alert::UnknownDisk));
    let old = Sample {
        cgroup_path: "same".into(),
        oom_kills: Some(1),
        ..Sample::default()
    };
    let current = Sample {
        cgroup_path: "same".into(),
        oom_kills: Some(2),
        disk_available_bytes: Some(1),
        host_memory_available_bytes: Some(1),
        ..Sample::default()
    };
    assert_eq!(
        resources::alerts(&current, Some(&old), 100, 100),
        vec![Alert::LowDisk, Alert::MemoryPressure, Alert::OomKill]
    );
    let tmp = tempfile::tempdir().unwrap();
    let child = tmp.path().join("a");
    std::fs::create_dir(&child).unwrap();
    assert!(resources::roots_overlap(tmp.path(), &child).unwrap());
    let alias = tmp.path().join("alias");
    symlink(&child, &alias).unwrap();
    assert!(resources::roots_overlap(&alias, &child).unwrap());
}

#[tokio::test]
async fn trusted_diagnostic_pool_runs_four_projects_concurrently() {
    use roxi_agent::scheduler::diagnostics::{self, Probe};
    let scopes = (0..4)
        .map(|_| Scope {
            profile: Uuid::new_v4(),
            project: Uuid::new_v4(),
        })
        .collect::<Vec<_>>();
    let mut probes = Vec::new();
    for scope in &scopes {
        let actor = Uuid::new_v4();
        for _ in 0..2 {
            probes.push(Probe {
                request: request(*scope, actor, Uuid::new_v4(), false),
                delay_ms: 100,
            });
        }
    }
    let result = diagnostics::run(limits(), probes).await.unwrap();
    assert_eq!(result.len(), 8);
    let first = result.iter().take(4).collect::<Vec<_>>();
    let latest_start = first.iter().map(|r| r.started_ms).max().unwrap();
    let earliest_end = first.iter().map(|r| r.finished_ms).min().unwrap();
    assert!(latest_start < earliest_end, "four diagnostic tasks did not overlap");
    let projects = first
        .iter()
        .map(|r| r.project_id)
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(projects.len(), 4);
}
