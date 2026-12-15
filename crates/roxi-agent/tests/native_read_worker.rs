use roxi_agent::{
    connections::credentials::Principal,
    jobs::{
        read::{Lease, Offer, Operation},
        supervisor::ReadSupervisor,
    },
    journal::TerminalState,
    profiles::{ServerBinding, Store},
    scheduler::{Admission, Scope},
};
use std::{
    os::unix::fs::PermissionsExt,
    path::Path,
    time::{Duration, Instant},
};
use uuid::Uuid;
fn fixture(store: &Store, root: &Path, tag: &str, operation: Operation) -> (Uuid, Principal, Offer) {
    let local = store.create("https://example.test", tag).unwrap();
    let binding = ServerBinding {
        profile_id: Uuid::new_v4(),
        device_id: Uuid::new_v4(),
        installation_id: Uuid::new_v4(),
    };
    // Synthetic local profile fixture; do not expose a production binding bypass.
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let mut file = std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(store.profile_dir(local.id).join("server-binding.json"))
        .unwrap();
    file.write_all(&serde_json::to_vec(&binding).unwrap()).unwrap();
    let principal = Principal {
        organization_id: Uuid::new_v4(),
        profile_id: binding.profile_id,
        device_id: binding.device_id,
        user_id: 1,
        generation: 1,
    };
    let operation_digest = hex::encode(ring::digest::digest(
        &ring::digest::SHA256,
        &serde_json::to_vec(&operation).unwrap(),
    ));
    let offer = Offer {
        id: Uuid::new_v4(),
        organization_id: principal.organization_id,
        project_id: Uuid::new_v4(),
        workspace_id: Uuid::new_v4(),
        binding_id: Uuid::new_v4(),
        device_id: binding.device_id,
        actor_id: 1,
        requested_root: root.to_str().unwrap().into(),
        operation_digest,
        operation,
        state: "pending_approval".into(),
        dispatch_id: None,
    };
    (local.id, principal, offer)
}
#[tokio::test]
#[ignore = "requires Linux Landlock ABI >=4, cgroup v2 and delegated user systemd"]
async fn scoped_native_reads_and_searches_use_verified_worker() {
    let tmp = tempfile::tempdir_in("/tmp").unwrap();
    std::fs::set_permissions(tmp.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let root_a = tmp.path().join("a");
    let root_b = tmp.path().join("b");
    std::fs::create_dir(&root_a).unwrap();
    std::fs::create_dir(&root_b).unwrap();
    std::fs::write(root_a.join("file.txt"), "alpha native").unwrap();
    std::fs::write(root_b.join("file.txt"), "beta native").unwrap();
    let binary = tmp.path().join("agent");
    std::fs::copy(env!("CARGO_BIN_EXE_roxi-agent"), &binary).unwrap();
    std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
    let store = Store::open(&tmp.path().join("state")).unwrap();
    let (a, pa, oa) = fixture(
        &store,
        &root_a,
        "A",
        Operation::ReadFile {
            path: "file.txt".into(),
            offset: None,
            length: None,
        },
    );
    let (b, pb, ob) = fixture(
        &store,
        &root_b,
        "B",
        Operation::SearchFiles {
            paths: vec!["file.txt".into()],
            query: "beta".into(),
            search_type: None,
            ignore_case: None,
            file_pattern: None,
            max_results: None,
            offset: None,
        },
    );
    let mut s = ReadSupervisor::isolated_local(store, &binary).unwrap();
    s.register(a, &pa, &oa, &root_a).unwrap();
    s.register(b, &pb, &ob, &root_b).unwrap();
    let la = Lease {
        dispatch_id: Uuid::new_v4(),
        expires_in: 120,
    };
    let lb = Lease {
        dispatch_id: Uuid::new_v4(),
        expires_in: 120,
    };
    s.submit(a, &pa, oa.clone(), la.clone(), Instant::now()).await.unwrap();
    s.submit(b, &pb, ob.clone(), lb.clone(), Instant::now()).await.unwrap();
    let admission = Admission {
        disk_free: Some(2_000_000_000),
        isolation_verified: true,
        memory_available: Some(2_000_000_000),
        min_memory_available: 1,
    };
    s.pump(admission).await.unwrap();
    assert_eq!(s.counts(), (0, 2));
    tokio::time::timeout(Duration::from_secs(20), async {
        while s.counts() != (0, 0) {
            s.pump(admission).await.unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    for (profile, offer, lease, expected) in [(a, oa.clone(), la, "alpha native"), (b, ob, lb, "beta native")] {
        let r = s
            .receipt(
                Scope {
                    profile,
                    project: offer.project_id,
                },
                offer.identity(),
                &offer.supervised_digest(lease.dispatch_id),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(r.state, TerminalState::Succeeded, "{:?}", r);
        assert!(r.stdout.contains(expected));
    }
    let mut list = oa.clone();
    list.id = Uuid::new_v4();
    list.operation = Operation::ListDirectory {
        path: ".".into(),
        depth: None,
    };
    list.operation_digest = hex::encode(ring::digest::digest(
        &ring::digest::SHA256,
        &serde_json::to_vec(&list.operation).unwrap(),
    ));
    let lease = Lease {
        dispatch_id: Uuid::new_v4(),
        expires_in: 120,
    };
    s.submit(a, &pa, list.clone(), lease.clone(), Instant::now())
        .await
        .unwrap();
    s.pump(admission).await.unwrap();
    tokio::time::timeout(Duration::from_secs(20), async {
        while s.counts() != (0, 0) {
            s.pump(admission).await.unwrap();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let r = s
        .receipt(
            Scope {
                profile: a,
                project: list.project_id,
            },
            list.identity(),
            &list.supervised_digest(lease.dispatch_id),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(r.state, TerminalState::Succeeded, "{r:?}");
    let listing: serde_json::Value = serde_json::from_str(&r.stdout).unwrap();
    assert_eq!(listing["entries"][0]["name"], "file.txt");
    assert!(!r.stdout.contains("alpha native"));
}
