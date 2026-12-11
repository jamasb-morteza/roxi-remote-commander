use roxi_agent::{
    Error,
    scheduler::{Admission, Lane, Limits, QueueLimits, Request, Scheduler, Scope},
};
use std::{fs, os::unix::fs::symlink, path::Path};
use uuid::Uuid;

fn scheduler(host: usize, profile_queue: usize, actor_queue: usize) -> Scheduler {
    Scheduler::new_scoped(
        Limits {
            host,
            per_profile: host,
            per_project: host,
            per_actor: host,
            queue_per_project: 8,
            queue_total: 32,
            min_disk_free: 100,
        },
        QueueLimits {
            per_profile: profile_queue,
            per_actor: actor_queue,
        },
    )
    .unwrap()
}
fn admission() -> Admission {
    Admission {
        disk_free: Some(1024),
        isolation_verified: true,
        memory_available: Some(1024),
        min_memory_available: 100,
    }
}
fn scope(profile: Uuid) -> Scope {
    Scope {
        profile,
        project: Uuid::new_v4(),
    }
}
fn req(scope: Scope, workspace: Uuid, actor: Uuid) -> Request {
    Request {
        id: Uuid::new_v4(),
        scope,
        workspace,
        actor,
        lane: Lane::Read,
    }
}
fn root(s: &mut Scheduler, scope: Scope, path: &Path) -> Uuid {
    let id = Uuid::new_v4();
    s.register_workspace(scope, id, path).unwrap();
    id
}
fn dir(base: &Path, name: &str) -> std::path::PathBuf {
    let path = base.join(name);
    fs::create_dir(&path).unwrap();
    path
}

#[test]
fn profile_first_fairness_even_with_many_projects() {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = scheduler(1, 16, 8);
    let a = Uuid::new_v4();
    let b = Uuid::new_v4();
    let c = Uuid::new_v4();
    for i in 0..6 {
        let sc = scope(a);
        let id = root(&mut s, sc, &dir(tmp.path(), &format!("a{i}")));
        s.enqueue(req(sc, id, Uuid::new_v4())).unwrap();
    }
    for profile in [b, c] {
        let sc = scope(profile);
        let id = root(&mut s, sc, &dir(tmp.path(), &profile.to_string()));
        for _ in 0..2 {
            s.enqueue(req(sc, id, Uuid::new_v4())).unwrap();
        }
    }
    for expected in [a, b, c, a, b, c] {
        let got = s.take(admission()).unwrap();
        assert_eq!(got.scope.profile, expected);
        s.finish(got.scope, got.id).unwrap();
    }
}

#[test]
fn queue_caps_aggregate_across_projects_and_profiles() {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = scheduler(2, 4, 2);
    let a = scope(Uuid::new_v4());
    let b = scope(a.profile);
    let other = scope(Uuid::new_v4());
    let actor = Uuid::new_v4();
    let ra = root(&mut s, a, tmp.path());
    let rb = root(&mut s, b, tmp.path());
    let rc = root(&mut s, other, tmp.path());
    s.enqueue(req(a, ra, actor)).unwrap();
    s.enqueue(req(b, rb, actor)).unwrap();
    assert!(matches!(s.enqueue(req(b, rb, actor)), Err(Error::Capacity)));
    s.enqueue(req(a, ra, Uuid::new_v4())).unwrap();
    s.enqueue(req(b, rb, Uuid::new_v4())).unwrap();
    assert!(matches!(s.enqueue(req(b, rb, Uuid::new_v4())), Err(Error::Capacity)));
    // The same numeric/UUID actor identifier in a different authenticated profile
    // does not inherit the first profile's queue usage.
    s.enqueue(req(other, rc, actor)).unwrap();
    assert_eq!(s.queued(), 5);
}

#[test]
fn root_alias_nested_and_same_path_are_serialized_across_profiles() {
    let tmp = tempfile::tempdir().unwrap();
    let parent = dir(tmp.path(), "parent");
    let child = dir(&parent, "child");
    let independent = dir(tmp.path(), "independent");
    let alias = tmp.path().join("alias");
    symlink(&parent, &alias).unwrap();
    let mut s = scheduler(4, 8, 4);
    let a = scope(Uuid::new_v4());
    let b = scope(Uuid::new_v4());
    let c = scope(Uuid::new_v4());
    let d = scope(Uuid::new_v4());
    let ra = root(&mut s, a, &parent);
    let rb = root(&mut s, b, &child);
    let rc = root(&mut s, c, &alias);
    let rd = root(&mut s, d, &independent);
    let jobs = [
        req(a, ra, Uuid::new_v4()),
        req(b, rb, Uuid::new_v4()),
        req(c, rc, Uuid::new_v4()),
        req(d, rd, Uuid::new_v4()),
    ];
    for j in jobs {
        s.enqueue(j).unwrap();
    }
    assert_eq!(s.take(admission()), Some(jobs[0]));
    assert_eq!(s.take(admission()), Some(jobs[3]));
    assert_eq!(s.take(admission()), None);
    assert!(s.finish(b, jobs[0].id).is_err());
    assert!(s.unregister_workspace(a, ra).is_err());
    s.finish(a, jobs[0].id).unwrap();
    assert_eq!(s.take(admission()), Some(jobs[1]));
    assert_eq!(s.take(admission()), None);
    s.finish(b, jobs[1].id).unwrap();
    assert_eq!(s.take(admission()), Some(jobs[2]));
}

#[test]
fn binding_is_scope_specific_and_stale_root_is_not_dispatched() {
    let tmp = tempfile::tempdir().unwrap();
    let path = dir(tmp.path(), "approved");
    let mut s = scheduler(2, 8, 4);
    let a = scope(Uuid::new_v4());
    let b = scope(Uuid::new_v4());
    let ra = root(&mut s, a, &path);
    assert!(matches!(
        s.enqueue(req(b, ra, Uuid::new_v4())),
        Err(Error::Authentication)
    ));
    let job = req(a, ra, Uuid::new_v4());
    s.enqueue(job).unwrap();
    fs::rename(&path, tmp.path().join("old")).unwrap();
    fs::create_dir(&path).unwrap();
    assert_eq!(s.take(admission()), None);
    assert!(matches!(
        s.enqueue(req(a, ra, Uuid::new_v4())),
        Err(Error::Authentication)
    ));
    assert!(s.unregister_workspace(a, ra).is_err());
    s.cancel_queued(a, job.id).unwrap();
    s.unregister_workspace(a, ra).unwrap();
    s.register_workspace(a, ra, &path).unwrap();
    let new = req(a, ra, Uuid::new_v4());
    s.enqueue(new).unwrap();
    assert_eq!(s.take(admission()), Some(new));
}

#[test]
fn changed_active_root_fails_closed_until_owner_releases_slot() {
    let tmp = tempfile::tempdir().unwrap();
    let path = dir(tmp.path(), "active");
    let other = dir(tmp.path(), "other");
    let mut s = scheduler(2, 8, 4);
    let a = scope(Uuid::new_v4());
    let b = scope(Uuid::new_v4());
    let ra = root(&mut s, a, &path);
    let rb = root(&mut s, b, &other);
    let j = req(a, ra, Uuid::new_v4());
    let k = req(b, rb, Uuid::new_v4());
    s.enqueue(j).unwrap();
    s.enqueue(k).unwrap();
    assert_eq!(s.take(admission()), Some(j));
    fs::rename(&path, tmp.path().join("renamed")).unwrap();
    assert_eq!(s.take(admission()), None);
    s.finish(a, j.id).unwrap();
    assert_eq!(s.take(admission()), Some(k));
}

#[test]
fn scoped_root_requires_real_local_approval() {
    let mut s = scheduler(1, 8, 4);
    let a = scope(Uuid::new_v4());
    assert!(s.register_workspace(a, Uuid::new_v4(), Path::new("/")).is_err());
    assert!(s.register_workspace(a, Uuid::new_v4(), Path::new("relative")).is_err());
    assert!(s.register_workspace(a, Uuid::nil(), Path::new("/tmp")).is_err());
    assert!(matches!(
        s.enqueue(req(a, Uuid::new_v4(), Uuid::new_v4())),
        Err(Error::Authentication)
    ));
}

#[test]
fn project_queue_limit_is_not_multiplied_by_multiple_profiles() {
    let tmp = tempfile::tempdir().unwrap();
    let mut s = scheduler(2, 16, 8);
    let a = scope(Uuid::new_v4());
    let b = Scope {
        profile: Uuid::new_v4(),
        project: a.project,
    };
    let c = scope(b.profile);
    let ra = root(&mut s, a, tmp.path());
    let rb = root(&mut s, b, tmp.path());
    let rc = root(&mut s, c, tmp.path());
    for (sc, id) in [(a, ra), (b, rb)] {
        for _ in 0..4 {
            s.enqueue(req(sc, id, Uuid::new_v4())).unwrap();
        }
    }
    assert!(matches!(s.enqueue(req(b, rb, Uuid::new_v4())), Err(Error::Capacity)));
    s.enqueue(req(c, rc, Uuid::new_v4())).unwrap();
    assert_eq!(s.queued(), 9);
}

#[test]
fn process_lane_shares_exclusive_workspace_leases_with_read_and_mutation() {
    let tmp = tempfile::tempdir().unwrap();
    let parent = dir(tmp.path(), "parent");
    let child = dir(&parent, "child");
    let sibling = dir(tmp.path(), "sibling");
    let mut s = scheduler(2, 8, 4);
    let p = scope(Uuid::new_v4());
    let a = scope(Uuid::new_v4());
    let b = scope(Uuid::new_v4());
    let process = Request {
        lane: Lane::Process,
        ..req(p, root(&mut s, p, &parent), Uuid::new_v4())
    };
    let mutation = Request {
        lane: Lane::Mutation,
        ..req(a, root(&mut s, a, &child), Uuid::new_v4())
    };
    let read = req(b, root(&mut s, b, &sibling), Uuid::new_v4());
    for r in [process, mutation, read] {
        s.enqueue(r).unwrap();
    }
    let low_disk = Admission {
        disk_free: None,
        ..admission()
    };
    assert_eq!(s.take(low_disk), Some(read));
    assert_eq!(s.take(low_disk), None);
    assert_eq!(s.take(admission()), Some(process));
    s.finish(read.scope, read.id).unwrap();
    assert_eq!(s.take(admission()), None);
    assert!(s.unregister_workspace(process.scope, process.workspace).is_err());
    s.finish(process.scope, process.id).unwrap();
    assert_eq!(s.take(admission()), Some(mutation));
}

#[test]
fn process_lane_requires_a_locally_registered_workspace() {
    let a = scope(Uuid::new_v4());
    let process = Request {
        lane: Lane::Process,
        ..req(a, Uuid::new_v4(), Uuid::new_v4())
    };
    assert!(matches!(
        scheduler(1, 4, 2).enqueue(process),
        Err(Error::Authentication)
    ));
    let mut unscoped = Scheduler::new(Limits {
        host: 1,
        per_profile: 1,
        per_project: 1,
        per_actor: 1,
        queue_per_project: 1,
        queue_total: 1,
        min_disk_free: 100,
    })
    .unwrap();
    assert!(matches!(unscoped.enqueue(process), Err(Error::Isolation)));
}
