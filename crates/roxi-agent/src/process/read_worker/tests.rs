use super::*;
use std::{
    fs,
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
};

fn binary() -> PathBuf {
    PathBuf::from(std::env::var_os("ROXI_NATIVE_QA_BINARY").expect("explicit native QA binary"))
}
fn setup() -> (tempfile::TempDir, Store, PathBuf) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("workspace");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("file.txt"), "original pinned inode").unwrap();
    let store = Store::open(&tmp.path().join("state")).unwrap();
    (tmp, store, root)
}
fn read() -> Operation {
    Operation::ReadFile {
        path: "file.txt".into(),
        offset: None,
        length: None,
    }
}
#[test]
#[ignore = "requires real user systemd + Landlock; see alpha-08b acceptance"]
fn native_fd_handoff_does_not_reopen_replaced_root() {
    let (_tmp, store, root) = setup();
    let native = NativeReadBackend::new(&binary()).unwrap();
    let workspace = Workspace::open(&root).unwrap();
    let old = root.with_extension("old");
    let result = native
        .run_operation(
            read(),
            workspace,
            store.worker_lock_fd(),
            Instant::now() + WALL,
            || false,
            |_| {
                fs::rename(&root, &old)?;
                fs::create_dir(&root)?;
                fs::write(root.join("file.txt"), "replacement must not be read")?;
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(result.receipt.state, TerminalState::Succeeded);
    assert!(result.receipt.stdout.contains("original pinned inode"));
    assert!(!result.receipt.stdout.contains("replacement"));
    let evidence = result.evidence.unwrap();
    assert!(
        evidence.filesystem_denial_verified
            && evidence.network_denial_verified
            && evidence.process_creation_denial_verified
    );
    empty_scope(Path::new(&evidence.limits.cgroup_path)).unwrap();
}
#[test]
#[ignore = "requires real user systemd + Landlock"]
fn native_cancellation_and_two_live_scopes() {
    let (_tmp, store, root) = setup();
    let native = NativeReadBackend::new(&binary()).unwrap();
    let other = root.with_extension("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("file.txt"), "independent sibling").unwrap();
    let a = Workspace::open(&root).unwrap();
    let b = Workspace::open(&other).unwrap();
    let ready = AtomicUsize::new(0);
    let arrive = || -> Result<()> {
        ready.fetch_add(1, Ordering::AcqRel);
        let deadline = Instant::now() + Duration::from_secs(3);
        while ready.load(Ordering::Acquire) < 2 {
            if Instant::now() >= deadline {
                return Err(Error::Transport);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        Ok(())
    };
    let cancelled = AtomicBool::new(false);
    std::thread::scope(|s| {
        let first = s.spawn(|| {
            native
                .run_operation(
                    read(),
                    a,
                    store.worker_lock_fd(),
                    Instant::now() + WALL,
                    || cancelled.load(Ordering::Acquire),
                    |_| {
                        arrive()?;
                        cancelled.store(true, Ordering::Release);
                        Ok(())
                    },
                )
                .unwrap()
        });
        let second = s.spawn(|| {
            native
                .run_operation(
                    read(),
                    b,
                    store.worker_lock_fd(),
                    Instant::now() + WALL,
                    || false,
                    |_| {
                        arrive()?;
                        Ok(())
                    },
                )
                .unwrap()
        });
        let a = first.join().unwrap();
        let b = second.join().unwrap();
        assert_eq!(a.receipt.state, TerminalState::Cancelled);
        assert!(a.receipt.stdout.is_empty());
        assert_eq!(b.receipt.state, TerminalState::Succeeded);
        assert!(b.receipt.stdout.contains("independent sibling"));
    });
}
#[test]
#[ignore = "helper only; invoked by native_parent_crash_fences_store"]
fn native_crash_helper() {
    let base = PathBuf::from(std::env::var_os("ROXI_NATIVE_CRASH_QA").expect("fixture"));
    let store = Store::open(&base.join("state")).unwrap();
    let native = NativeReadBackend::new(&binary()).unwrap();
    let workspace = Workspace::open(&base.join("workspace")).unwrap();
    let _ = native.run_operation(
        read(),
        workspace,
        store.worker_lock_fd(),
        Instant::now() + WALL,
        || false,
        |e| {
            // The real worker is confined and blocked awaiting GO. Persist only
            // test readiness, then let the outer test kill this parent process.
            fs::write(base.join("ready.tmp"), serde_json::to_vec(e).unwrap())?;
            fs::rename(base.join("ready.tmp"), base.join("ready"))?;
            std::thread::sleep(Duration::from_secs(8));
            Err(Error::Conflict)
        },
    );
}
#[test]
#[ignore = "requires real user systemd + Landlock"]
fn native_parent_crash_fences_store() {
    let (tmp, store, _root) = setup();
    let profile = store.create("https://example.test", "crash fixture").unwrap();
    let job = crate::journal::JobIdentity {
        id: Uuid::new_v4(),
        project_id: Uuid::new_v4(),
        workspace_id: Uuid::new_v4(),
        actor_id: 1,
    };
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let journal = crate::journal::Journal::open(&store.profile_dir(profile.id), profile.id)
            .await
            .unwrap();
        journal.accept_new(job, &"ab".repeat(32)).await.unwrap();
        journal.mark_running(job).await.unwrap();
        journal.close().await;
    });
    drop(store);
    let mut parent = Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "process::read_worker::tests::native_crash_helper",
        ])
        .env("ROXI_NATIVE_CRASH_QA", tmp.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(6);
    let evidence: Evidence = loop {
        if let Ok(data) = fs::read(tmp.path().join("ready")) {
            break serde_json::from_slice(&data).unwrap();
        }
        if Instant::now() > deadline || parent.try_wait().unwrap().is_some() {
            let _ = parent.kill();
            let _ = parent.wait();
            panic!("crash fixture did not reach GO fence");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(matches!(Store::open(&tmp.path().join("state")), Err(Error::Conflict)));
    // Verify the real child exists and is blocked before killing its owner.
    assert!(Path::new(&format!("/proc/{}/status", evidence.pid)).exists());
    parent.kill().unwrap();
    parent.wait().unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    let reopened = loop {
        match Store::open(&tmp.path().join("state")) {
            Ok(s) => break s,
            Err(Error::Conflict) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(20)),
            other => panic!("store could not recover: {}", other.err().unwrap()),
        }
    };
    // Parent death must stop the exact worker, not merely let the Store reopen.
    empty_scope(Path::new(&evidence.limits.cgroup_path)).unwrap();
    rt.block_on(async {
        let journal = crate::journal::Journal::open(&reopened.profile_dir(profile.id), profile.id)
            .await
            .unwrap();
        assert_eq!(journal.recover_after_process_restart().await.unwrap(), 1);
        assert_eq!(journal.unknown_jobs().await.unwrap(), vec![job]);
        assert!(journal.unreconciled_receipts().await.unwrap().is_empty());
        assert_eq!(journal.recover_after_process_restart().await.unwrap(), 0);
        journal.close().await;
    });
    drop(reopened);
}
#[test]
fn descriptor_channel_preserves_owner_lock_and_rejects_missing_fds() {
    let (_tmp, store, root) = setup();
    let workspace = Workspace::open(&root).unwrap();
    let (a, b) = UnixStream::pair().unwrap();
    channel::send_fds(&a, [workspace.pinned_fd(), store.worker_lock_fd()]).unwrap();
    let [dir, lock] = channel::recv_fds(&b).unwrap();
    assert_eq!(
        Workspace::from_pinned_fd(dir).unwrap().lease_identity().unwrap(),
        workspace.lease_identity().unwrap()
    );
    let state = store.root().to_path_buf();
    drop(store);
    assert!(matches!(Store::open(&state), Err(Error::Conflict)));
    drop(lock);
    assert!(Store::open(&state).is_ok());
    let (mut a, b) = UnixStream::pair().unwrap();
    a.write_all(&[1]).unwrap();
    assert!(channel::recv_fds::<2>(&b).is_err());
}

#[test]
fn descriptor_channel_requires_exact_cross_parent_shape() {
    let (_tmp, store, root) = setup();
    let workspace = Workspace::open(&root).unwrap();
    let dest = root.join("destination");
    std::fs::create_dir(&dest).unwrap();
    let destination = Workspace::open(&dest).unwrap();
    let (a, b) = UnixStream::pair().unwrap();
    channel::send_fds(
        &a,
        [workspace.pinned_fd(), store.worker_lock_fd(), destination.pinned_fd()],
    )
    .unwrap();
    let [source, _lock, target] = channel::recv_fds::<3>(&b).unwrap();
    assert_eq!(
        Workspace::from_pinned_fd(source).unwrap().lease_identity().unwrap(),
        workspace.lease_identity().unwrap()
    );
    assert_eq!(
        Workspace::from_pinned_fd(target).unwrap().lease_identity().unwrap(),
        destination.lease_identity().unwrap()
    );
    let (a, b) = UnixStream::pair().unwrap();
    channel::send_fds(&a, [workspace.pinned_fd(), store.worker_lock_fd()]).unwrap();
    assert!(channel::recv_fds::<3>(&b).is_err());
    let (a, b) = UnixStream::pair().unwrap();
    channel::send_fds(
        &a,
        [workspace.pinned_fd(), store.worker_lock_fd(), destination.pinned_fd()],
    )
    .unwrap();
    assert!(channel::recv_fds::<2>(&b).is_err());
}
