use super::*;
use crate::{jobs::read::Operation, profiles::ServerBinding};
use std::{fs, path::PathBuf};
struct Fixture {
    profile: Uuid,
    principal: Principal,
    root: PathBuf,
    offer: Offer,
}
fn fixture(store: &Store, base: &Path, label: &str) -> Fixture {
    let local = store.create("https://server.example.test", label).unwrap();
    let b = ServerBinding {
        profile_id: Uuid::new_v4(),
        device_id: Uuid::new_v4(),
        installation_id: Uuid::new_v4(),
    };
    store.record_binding(local.id, &b).unwrap();
    let principal = Principal {
        organization_id: Uuid::new_v4(),
        profile_id: b.profile_id,
        device_id: b.device_id,
        user_id: 1,
        generation: 1,
    };
    let root = base.join(label);
    fs::create_dir(&root).unwrap();
    fs::write(root.join("source.txt"), format!("real {label} content")).unwrap();
    let operation = Operation::ReadFile {
        path: "source.txt".into(),
        offset: None,
        length: None,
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
        device_id: b.device_id,
        actor_id: 1,
        requested_root: root.to_str().unwrap().into(),
        operation_digest,
        operation,
        state: "pending_approval".into(),
        dispatch_id: None,
    };
    Fixture {
        profile: local.id,
        principal,
        root,
        offer,
    }
}
fn scope(f: &Fixture) -> Scope {
    Scope {
        profile: f.profile,
        project: f.offer.project_id,
    }
}
fn lease() -> Lease {
    Lease {
        dispatch_id: Uuid::new_v4(),
        expires_in: 120,
    }
}
fn admission() -> Admission {
    Admission {
        disk_free: Some(1_000_000_000),
        isolation_verified: true,
        memory_available: Some(1_000_000_000),
        min_memory_available: 1,
    }
}
async fn drain(s: &mut ReadSupervisor) {
    tokio::time::timeout(Duration::from_secs(8), async {
        while s.counts() != (0, 0) {
            s.pump(admission()).await.unwrap();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
}
fn setup() -> (tempfile::TempDir, Store, Fixture, Fixture) {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("agent")).unwrap();
    let a = fixture(&store, tmp.path(), "alpha");
    let b = fixture(&store, tmp.path(), "beta");
    (tmp, store, a, b)
}
fn register(s: &mut ReadSupervisor, f: &Fixture) {
    s.register(f.profile, &f.principal, &f.offer, &f.root).unwrap();
}
async fn submit(s: &mut ReadSupervisor, f: &Fixture, l: &Lease) {
    s.submit(f.profile, &f.principal, f.offer.clone(), l.clone(), Instant::now())
        .await
        .unwrap();
}
#[tokio::test]
async fn simultaneous_scoped_reads_and_durable_receipts() {
    let (_tmp, store, a, b) = setup();
    let mut s = ReadSupervisor::local_read(store).unwrap();
    register(&mut s, &a);
    register(&mut s, &b);
    let la = lease();
    let lb = lease();
    submit(&mut s, &a, &la).await;
    submit(&mut s, &b, &lb).await;
    s.pump(admission()).await.unwrap();
    assert_eq!(s.counts(), (0, 2));
    drain(&mut s).await;
    let da = a.offer.supervised_digest(la.dispatch_id);
    let ra = s.receipt(scope(&a), a.offer.identity(), &da).await.unwrap().unwrap();
    let rb = s
        .receipt(
            scope(&b),
            b.offer.identity(),
            &b.offer.supervised_digest(lb.dispatch_id),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ra.state, TerminalState::Succeeded);
    assert!(ra.stdout.contains("real alpha content"));
    assert!(rb.stdout.contains("real beta content"));
    assert!(!rb.stdout.contains("real alpha"));
    assert!(s.receipt(scope(&b), a.offer.identity(), &da).await.is_err());
    assert!(
        s.receipt(scope(&a), a.offer.identity(), &"ab".repeat(32))
            .await
            .unwrap()
            .is_none()
    );
    assert!(matches!(
        s.submit(a.profile, &a.principal, a.offer.clone(), la, Instant::now())
            .await,
        Err(Error::Conflict)
    ));
    s.acknowledge(scope(&a), a.offer.identity(), &da).await.unwrap();
    assert!(
        s.recover_profile(a.profile)
            .await
            .unwrap()
            .unreconciled_receipts()
            .await
            .unwrap()
            .is_empty()
    );
}
#[tokio::test]
async fn rejects_wrong_principal_binding_root_digest_and_expired_lease() {
    let (_tmp, store, a, b) = setup();
    let mut s = ReadSupervisor::local_read(store).unwrap();
    assert!(s.register(a.profile, &b.principal, &a.offer, &a.root).is_err());
    assert!(s.register(a.profile, &a.principal, &a.offer, &b.root).is_err());
    assert!(
        s.submit(a.profile, &a.principal, a.offer.clone(), lease(), Instant::now())
            .await
            .is_err()
    );
    register(&mut s, &a);
    let mut altered = a.offer.clone();
    altered.binding_id = Uuid::new_v4();
    assert!(
        s.submit(a.profile, &a.principal, altered, lease(), Instant::now())
            .await
            .is_err()
    );
    let mut altered = a.offer.clone();
    altered.operation = Operation::ReadFile {
        path: "other.txt".into(),
        offset: None,
        length: None,
    };
    assert!(
        s.submit(a.profile, &a.principal, altered, lease(), Instant::now())
            .await
            .is_err()
    );
    assert!(
        s.submit(
            a.profile,
            &a.principal,
            a.offer.clone(),
            lease(),
            Instant::now() - Duration::from_secs(121)
        )
        .await
        .is_err()
    );
    assert_eq!(s.counts(), (0, 0));
}
#[tokio::test]
async fn cancellation_keeps_slot_until_worker_terminates_and_other_profile_progresses() {
    let (_tmp, store, a, b) = setup();
    let mut s = ReadSupervisor::local_read(store).unwrap();
    register(&mut s, &a);
    register(&mut s, &b);
    let la = lease();
    let lb = lease();
    let (tx, rx) = std::sync::mpsc::channel();
    s.gate = Some((a.offer.id, rx));
    submit(&mut s, &a, &la).await;
    submit(&mut s, &b, &lb).await;
    s.pump(admission()).await.unwrap();
    assert!(s.cancel(scope(&b), a.offer.id).is_err());
    // Wait for the independent read while A's worker is still gated.
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            s.pump(admission()).await.unwrap();
            if s.counts() == (0, 1) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    s.cancel(scope(&a), a.offer.id).unwrap();
    s.pump(admission()).await.unwrap();
    assert_eq!(s.counts(), (0, 1));
    assert!(
        s.receipt(
            scope(&a),
            a.offer.identity(),
            &a.offer.supervised_digest(la.dispatch_id)
        )
        .await
        .unwrap()
        .is_none()
    );
    tx.send(()).unwrap();
    drain(&mut s).await;
    let r = s
        .receipt(
            scope(&a),
            a.offer.identity(),
            &a.offer.supervised_digest(la.dispatch_id),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(r.state, TerminalState::Cancelled);
    assert!(r.stdout.is_empty());
    assert_eq!(
        s.receipt(
            scope(&b),
            b.offer.identity(),
            &b.offer.supervised_digest(lb.dispatch_id)
        )
        .await
        .unwrap()
        .unwrap()
        .state,
        TerminalState::Succeeded
    );
}
#[tokio::test]
async fn revoked_queued_work_is_cancelled_without_affecting_sibling() {
    let (_tmp, store, a, b) = setup();
    let mut s = ReadSupervisor::local_read(store).unwrap();
    register(&mut s, &a);
    register(&mut s, &b);
    let la = lease();
    let lb = lease();
    submit(&mut s, &a, &la).await;
    submit(&mut s, &b, &lb).await;
    s.revoke(a.profile);
    assert!(
        s.submit(a.profile, &a.principal, a.offer.clone(), lease(), Instant::now())
            .await
            .is_err()
    );
    drain(&mut s).await;
    let journal = s.journals.get(&a.profile).unwrap();
    assert_eq!(
        journal.receipt(a.offer.identity()).await.unwrap().unwrap().state,
        TerminalState::Cancelled
    );
    assert_eq!(
        journal
            .audit(a.offer.identity())
            .await
            .unwrap()
            .iter()
            .map(|(_, e, _)| e.as_str())
            .collect::<Vec<_>>(),
        ["accepted", "cancelled"]
    );
    assert_eq!(
        s.receipt(
            scope(&b),
            b.offer.identity(),
            &b.offer.supervised_digest(lb.dispatch_id)
        )
        .await
        .unwrap()
        .unwrap()
        .state,
        TerminalState::Succeeded
    );
}
#[tokio::test]
async fn queued_restart_is_unknown_and_terminal_reconciliation_never_reruns() {
    let (tmp, store, a, b) = setup();
    let mut s = ReadSupervisor::local_read(store).unwrap();
    register(&mut s, &a);
    register(&mut s, &b);
    let la = lease();
    let lb = lease();
    submit(&mut s, &a, &la).await;
    drain(&mut s).await;
    submit(&mut s, &b, &lb).await;
    drop(s);
    let mut s = ReadSupervisor::local_read(Store::open(&tmp.path().join("agent")).unwrap()).unwrap();
    register(&mut s, &b);
    assert!(matches!(
        s.submit(b.profile, &b.principal, b.offer.clone(), lb, Instant::now())
            .await,
        Err(Error::Conflict)
    ));
    let report = s
        .reconcile(b.profile, |_| async {
            panic!("unknown operation must never be resubmitted")
        })
        .await
        .unwrap();
    assert_eq!(report.unknown_jobs, vec![b.offer.identity()]);
    let report = s
        .reconcile(a.profile, |_| async { Err(Error::Transport) })
        .await
        .unwrap();
    assert_eq!(report.deferred, 1);
    let report = s
        .reconcile(a.profile, |item| async move {
            assert!(item.receipt.stdout.contains("real alpha content"));
            Ok(())
        })
        .await
        .unwrap();
    assert_eq!(report.reconciled, 1);
    assert_eq!(s.counts(), (0, 0));
}
#[tokio::test]
async fn replaced_workspace_and_expired_queue_fail_closed() {
    let (_tmp, store, a, _b) = setup();
    let mut s = ReadSupervisor::local_read(store).unwrap();
    register(&mut s, &a);
    let la = lease();
    submit(&mut s, &a, &la).await;
    fs::rename(&a.root, a.root.with_extension("old")).unwrap();
    fs::create_dir(&a.root).unwrap();
    fs::write(a.root.join("source.txt"), "replacement must not be read").unwrap();
    s.pump(admission()).await.unwrap();
    assert_eq!(s.counts(), (1, 0));
    s.queued.get_mut(&a.offer.id).unwrap().deadline = Instant::now();
    drain(&mut s).await;
    let r = s
        .receipt(
            scope(&a),
            a.offer.identity(),
            &a.offer.supervised_digest(la.dispatch_id),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(r.state, TerminalState::Cancelled);
    assert!(r.stdout.is_empty());
}

#[tokio::test]
async fn workspace_revocation_retains_active_slot_and_rejects_new_grants_until_drained() {
    let (_tmp, store, a, b) = setup();
    let mut s = ReadSupervisor::local_read(store).unwrap();
    register(&mut s, &a);
    register(&mut s, &b);
    // Exact registration is idempotent; another binding is not.
    register(&mut s, &a);
    let la = lease();
    let lb = lease();
    let (tx, rx) = std::sync::mpsc::channel();
    s.gate = Some((a.offer.id, rx));
    submit(&mut s, &a, &la).await;
    submit(&mut s, &b, &lb).await;
    s.pump(admission()).await.unwrap();
    s.revoke_workspace(scope(&a), a.offer.workspace_id).unwrap();
    assert!(s.register(a.profile, &a.principal, &a.offer, &a.root).is_err());
    assert!(
        s.submit(a.profile, &a.principal, a.offer.clone(), lease(), Instant::now())
            .await
            .is_err()
    );
    s.pump(admission()).await.unwrap();
    assert!(s.counts().1 >= 1);
    tx.send(()).unwrap();
    drain(&mut s).await;
    assert_eq!(
        s.receipt(
            scope(&a),
            a.offer.identity(),
            &a.offer.supervised_digest(la.dispatch_id)
        )
        .await
        .unwrap()
        .unwrap()
        .state,
        TerminalState::Cancelled
    );
    assert_eq!(
        s.receipt(
            scope(&b),
            b.offer.identity(),
            &b.offer.supervised_digest(lb.dispatch_id)
        )
        .await
        .unwrap()
        .unwrap()
        .state,
        TerminalState::Succeeded
    );
    assert!(
        s.submit(a.profile, &a.principal, a.offer.clone(), lease(), Instant::now())
            .await
            .is_err()
    );
    // A new explicit local approval, not a reconnect, can register a drained root.
    register(&mut s, &a);
}

#[tokio::test]
async fn supervisor_executes_bounded_search_and_excludes_own_private_state() {
    let (_tmp, store, mut a, _b) = setup();
    let mut s = ReadSupervisor::local_read(store).unwrap();
    let mut sensitive = a.offer.clone();
    sensitive.requested_root = s.store().root().to_str().unwrap().into();
    let state = s.store().root().to_path_buf();
    assert!(s.register(a.profile, &a.principal, &sensitive, &state).is_err());
    a.offer.operation = Operation::SearchFiles {
        paths: vec!["source.txt".into()],
        query: "alpha".into(),
        search_type: None,
        ignore_case: None,
        file_pattern: None,
        max_results: None,
        offset: None,
    };
    a.offer.operation_digest = hex::encode(ring::digest::digest(
        &ring::digest::SHA256,
        &serde_json::to_vec(&a.offer.operation).unwrap(),
    ));
    register(&mut s, &a);
    let la = lease();
    submit(&mut s, &a, &la).await;
    drain(&mut s).await;
    let r = s
        .receipt(
            scope(&a),
            a.offer.identity(),
            &a.offer.supervised_digest(la.dispatch_id),
        )
        .await
        .unwrap()
        .unwrap();
    let body: serde_json::Value = serde_json::from_str(&r.stdout).unwrap();
    assert_eq!(body["files_scanned"], 1);
    assert_eq!(body["hits"][0]["text"], "real alpha content");
}

#[test]
fn cancellation_and_result_finalization_have_one_winner() {
    let signal = RunSignal::default();
    signal.cancel().unwrap();
    assert!(!signal.finalize());
    let signal = RunSignal::default();
    assert!(signal.finalize());
    assert!(signal.cancel().is_err());
}

#[tokio::test]
async fn dropping_owner_cannot_unlock_store_while_blocking_worker_is_alive() {
    let (tmp, store, a, _b) = setup();
    let mut s = ReadSupervisor::local_read(store).unwrap();
    register(&mut s, &a);
    let la = lease();
    let (tx, rx) = std::sync::mpsc::channel();
    s.gate = Some((a.offer.id, rx));
    submit(&mut s, &a, &la).await;
    s.pump(admission()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let j = s.journals.get(&a.profile).unwrap();
            if j.audit(a.offer.identity())
                .await
                .unwrap()
                .last()
                .is_some_and(|(_, e, _)| e == "running")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    drop(s);
    assert!(matches!(Store::open(&tmp.path().join("agent")), Err(Error::Conflict)));
    tx.send(()).unwrap();
    let store = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match Store::open(&tmp.path().join("agent")) {
                Ok(s) => break s,
                Err(Error::Conflict) => tokio::time::sleep(Duration::from_millis(10)).await,
                Err(e) => panic!("unexpected store error: {e}"),
            }
        }
    })
    .await
    .unwrap();
    let mut s = ReadSupervisor::local_read(store).unwrap();
    let r = s
        .receipt(
            scope(&a),
            a.offer.identity(),
            &a.offer.supervised_digest(la.dispatch_id),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(r.state, TerminalState::Cancelled);
    assert!(r.stdout.is_empty());
}

#[test]
fn managed_authority_cannot_be_reactivated_after_expiry_or_cancellation() {
    let signal = RunSignal::default();
    signal.refresh(Instant::now() - Duration::from_millis(1950)).unwrap();
    std::thread::sleep(Duration::from_millis(70));
    assert!(signal.refresh(Instant::now()).is_err());
    assert!(signal.cancelled());
    assert!(!signal.finalize());
    let signal = RunSignal::default();
    let at = Instant::now();
    signal.refresh(at).unwrap();
    assert!(signal.refresh(at - Duration::from_millis(1)).is_err());
    assert!(!signal.cancelled());
    signal.cancel().unwrap();
    assert!(signal.refresh(Instant::now()).is_err());
}

#[tokio::test]
async fn stale_managed_authority_prevents_worker_start_and_does_not_cancel_sibling() {
    let (_tmp, store, a, b) = setup();
    let mut s = ReadSupervisor::local_read(store).unwrap();
    register(&mut s, &a);
    register(&mut s, &b);
    let la = lease();
    let lb = lease();
    let old = Instant::now() - Duration::from_secs(3);
    s.submit_managed(a.profile, &a.principal, a.offer.clone(), la.clone(), old, old, true)
        .await
        .unwrap();
    submit(&mut s, &b, &lb).await;

    drain(&mut s).await;
    let ra = s
        .receipt(
            scope(&a),
            a.offer.identity(),
            &a.offer.supervised_digest(la.dispatch_id),
        )
        .await
        .unwrap()
        .unwrap();
    let rb = s
        .receipt(
            scope(&b),
            b.offer.identity(),
            &b.offer.supervised_digest(lb.dispatch_id),
        )
        .await
        .unwrap()
        .unwrap();
    assert_eq!(ra.state, TerminalState::Cancelled);
    assert!(ra.stdout.is_empty());
    assert_eq!(rb.state, TerminalState::Succeeded);
    assert_eq!(
        s.journals
            .get(&a.profile)
            .unwrap()
            .audit(a.offer.identity())
            .await
            .unwrap()
            .iter()
            .map(|(_, e, _)| e.as_str())
            .collect::<Vec<_>>(),
        ["accepted", "cancelled"]
    );
}
