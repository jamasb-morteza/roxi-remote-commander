use super::*;
use crate::{
    jobs::process::{LocalProcessOwner, ProcessRecipe, ProcessRequest},
    journal::{JobIdentity, Journal},
};
use std::{fs, sync::Arc};

fn binary() -> PathBuf {
    PathBuf::from(std::env::var_os("ROXI_NATIVE_QA_BINARY").expect("explicit trusted QA binary"))
}
fn setup() -> (tempfile::TempDir, Store, PathBuf, Uuid) {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path().join("workspace");
    fs::create_dir(&root).unwrap();
    fs::create_dir(root.join("src")).unwrap();
    fs::write(root.join("src/secret"), "never returned").unwrap();
    let store = Store::open(&tmp.path().join("state")).unwrap();
    let profile = store.create("https://example.test", "Probe QA").unwrap().id;
    (tmp, store, root, profile)
}
fn request(runtime_ms: u32, output_limit_bytes: u32) -> ProcessRequest {
    ProcessRequest::StartProcess {
        recipe: ProcessRecipe::WorkspaceProbeV1,
        cwd: "src".into(),
        runtime_ms,
        output_limit_bytes,
        executable: None,
        shell_command: None,
        verify: None,
        git_ops: None,
        patch_verify: None,
        service_inspect: None,
    }
}
fn identity() -> JobIdentity {
    JobIdentity {
        id: Uuid::new_v4(),
        project_id: Uuid::new_v4(),
        workspace_id: Uuid::new_v4(),
        actor_id: 1,
    }
}
fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .unwrap()
}

#[test]
#[ignore = "requires real delegated systemd and Landlock"]
fn local_owner_consent_pinned_cwd_bounded_receipt_and_replay() {
    let (_tmp, store, root, profile) = setup();
    let owner = LocalProcessOwner::new(store, &binary()).unwrap();
    runtime().block_on(async {
        let job = identity();
        let control = || Arc::new(ProcessControl::default());
        let approved = owner
            .execute(profile, job, &root, request(1000, 32768), control(), |a| {
                assert_eq!(a.body["job"], job.id.to_string());
                assert_eq!(a.body["profile"], profile.to_string());
                assert_eq!(a.body["operation"]["cwd"], "src");
                assert_eq!(a.digest.len(), 64);
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(approved, probe_receipt(32768));
        assert_eq!(owner.receipt(profile, job).await.unwrap(), Some(approved.clone()));
        let mut wrong = job;
        wrong.actor_id = 2;
        assert_eq!(owner.receipt(profile, wrong).await.unwrap(), None);
        assert!(
            owner
                .execute(profile, job, &root, request(1000, 1), control(), |_| Ok(()))
                .await
                .is_err()
        );
        let r = owner
            .execute(profile, identity(), &root, request(1000, 3), control(), |_| Ok(()))
            .await
            .unwrap();
        assert_eq!(r, probe_receipt(3));
        assert!(r.truncated);
        let denied = identity();
        assert!(
            owner
                .execute(profile, denied, &root, request(1000, 100), control(), |_| Err(
                    Error::Authentication
                ))
                .await
                .is_err()
        );
        assert_eq!(owner.receipt(profile, denied).await.unwrap(), None);
        let cancelled = control();
        cancelled.cancel();
        let r = owner
            .execute(profile, identity(), &root, request(1000, 2), cancelled, |_| Ok(()))
            .await
            .unwrap();
        assert_eq!(r.state, TerminalState::Cancelled);
        assert_eq!(r.stderr.len(), 2);
        // Local approval can never silently bind a replacement working directory.
        let replaced = identity();
        assert!(
            owner
                .execute(profile, replaced, &root, request(1000, 100), control(), |_| {
                    fs::rename(root.join("src"), root.join("old"))?;
                    fs::create_dir(root.join("src"))?;
                    Ok(())
                })
                .await
                .is_err()
        );
        std::os::unix::fs::symlink(root.join("old"), root.join("link")).unwrap();
        let bad = ProcessRequest::StartProcess {
            recipe: ProcessRecipe::WorkspaceProbeV1,
            cwd: "link".into(),
            runtime_ms: 1000,
            output_limit_bytes: 100,
            executable: None,
            shell_command: None,
            verify: None,
            git_ops: None,
            patch_verify: None,
            service_inspect: None,
        };
        assert!(
            owner
                .execute(profile, identity(), &root, bad, control(), |_| panic!(
                    "invalid cwd reached approval"
                ))
                .await
                .is_err()
        );
        assert_eq!(fs::read_to_string(root.join("old/secret")).unwrap(), "never returned");
    });
}

#[test]
#[ignore = "requires real delegated systemd and Landlock"]
fn actual_probe_deadline_cancel_and_verified_scope_cleanup() {
    let (_tmp, store, root, _profile) = setup();
    let backend = NativeProcessBackend::new(&binary()).unwrap();
    let identity = backend.identity().unwrap();
    let mut scope = None;
    // Freeze only our freshly created verified test worker before GO.
    let r = backend
        .run(
            PreparedProcess::new(&root, request(100, 100)).unwrap(),
            &store,
            &identity,
            &ProcessControl::default(),
            |e| {
                assert!(
                    e.filesystem_denial_verified && e.network_denial_verified && e.process_creation_denial_verified
                );
                scope = Some(PathBuf::from(&e.limits.cgroup_path));
                assert_eq!(unsafe { libc::kill(e.pid as i32, libc::SIGSTOP) }, 0);
                Ok(())
            },
        )
        .unwrap();
    assert_eq!(r.state, TerminalState::Failed);
    assert_eq!(r.stderr, "Deadline exceeded");
    read_worker::empty_scope(&scope.unwrap()).unwrap();
    let control = ProcessControl::default();
    let mut scope = None;
    std::thread::scope(|s| {
        let r = backend
            .run(
                PreparedProcess::new(&root, request(3000, 100)).unwrap(),
                &store,
                &identity,
                &control,
                |e| {
                    scope = Some(PathBuf::from(&e.limits.cgroup_path));
                    assert_eq!(unsafe { libc::kill(e.pid as i32, libc::SIGSTOP) }, 0);
                    s.spawn(|| {
                        std::thread::sleep(Duration::from_millis(100));
                        control.cancel();
                    });
                    Ok(())
                },
            )
            .unwrap();
        assert_eq!(r.state, TerminalState::Cancelled);
    });
    read_worker::empty_scope(&scope.unwrap()).unwrap();
    assert_eq!(
        backend
            .run(
                PreparedProcess::new(&root, request(1000, 100)).unwrap(),
                &store,
                &identity,
                &ProcessControl::default(),
                |_| Ok(())
            )
            .unwrap(),
        probe_receipt(100)
    );
}

#[test]
#[ignore = "helper only; invoked by process_owner_crash_recovers_unknown"]
fn process_crash_helper() {
    let base = PathBuf::from(std::env::var_os("ROXI_PROCESS_CRASH_QA").expect("fixture"));
    let store = Store::open(&base.join("state")).unwrap();
    let ids: Vec<String> = serde_json::from_slice(&fs::read(base.join("identity.json")).unwrap()).unwrap();
    let profile = Uuid::parse_str(&ids[0]).unwrap();
    let job = JobIdentity {
        id: Uuid::parse_str(&ids[1]).unwrap(),
        project_id: Uuid::parse_str(&ids[2]).unwrap(),
        workspace_id: Uuid::parse_str(&ids[3]).unwrap(),
        actor_id: 1,
    };
    if std::env::var_os("ROXI_PROCESS_DUAL_SPOOL_CRASH_QA").is_some() {
        let rt = runtime();
        let digest = "ab".repeat(32);
        let journal = rt.block_on(async {
            let j = Journal::open_process(&store.profile_dir(profile), profile)
                .await
                .unwrap();
            j.accept_new(job, &digest).await.unwrap();
            j.mark_running(job).await.unwrap();
            j
        });
        let backend = NativeProcessBackend::new(&binary()).unwrap();
        let verified = std::cell::RefCell::new(None::<Vec<u8>>);
        let request = ProcessRequest::StartProcess {
            recipe: ProcessRecipe::WorkspaceProbeDualV1,
            cwd: "src".into(),
            runtime_ms: 3000,
            output_limit_bytes: 100,
            executable: None,
            shell_command: None,
            verify: None,
            git_ops: None,
            patch_verify: None,
            service_inspect: None,
        };
        let _ = backend.run_streaming(
            PreparedProcess::new(&base.join("workspace"), request).unwrap(),
            &store,
            &backend.identity().unwrap(),
            &ProcessControl::default(),
            |e| {
                *verified.borrow_mut() = Some(serde_json::to_vec(e).unwrap());
                Ok(())
            },
            |stderr, cursor, data| {
                rt.block_on(journal.append_process_output(job, &digest, stderr, cursor, data, 100))?;
                if stderr {
                    fs::write(base.join("ready.tmp"), verified.borrow().as_ref().unwrap())?;
                    fs::rename(base.join("ready.tmp"), base.join("ready"))?;
                    std::thread::sleep(Duration::from_secs(8));
                    return Err(Error::Conflict);
                }
                Ok(())
            },
        );
        return;
    }
    let owner = LocalProcessOwner::new(store, &binary()).unwrap();
    let root = base.join("workspace");
    let _ = runtime().block_on(owner.execute_inner(
        profile,
        job,
        &root,
        request(1000, 100),
        Arc::new(ProcessControl::default()),
        |_| Ok(()),
        move |e| {
            fs::write(base.join("ready.tmp"), serde_json::to_vec(e).unwrap())?;
            fs::rename(base.join("ready.tmp"), base.join("ready"))?;
            std::thread::sleep(Duration::from_secs(8));
            Err(Error::Conflict)
        },
    ));
}

#[test]
#[ignore = "requires real delegated systemd and Landlock"]
fn process_owner_crash_recovers_unknown() {
    crash_case(false);
}

#[test]
#[ignore = "requires real delegated systemd and Landlock"]
fn dual_spool_owner_crash_before_receipt_recovers_unknown_prefix() {
    crash_case(true);
}

fn crash_case(dual: bool) {
    let (tmp, store, _root, profile) = setup();
    let job = identity();
    let rt = runtime();
    fs::write(
        tmp.path().join("identity.json"),
        serde_json::to_vec(&[
            profile.to_string(),
            job.id.to_string(),
            job.project_id.to_string(),
            job.workspace_id.to_string(),
        ])
        .unwrap(),
    )
    .unwrap();
    drop(store);
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.env_remove("ROXI_PROCESS_DUAL_SPOOL_CRASH_QA");
    if dual {
        command.env("ROXI_PROCESS_DUAL_SPOOL_CRASH_QA", "1");
    }
    let mut parent = command
        .args([
            "--ignored",
            "--exact",
            "process::process_worker::tests::process_crash_helper",
        ])
        .env("ROXI_PROCESS_CRASH_QA", tmp.path())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let end = Instant::now() + Duration::from_secs(6);
    let evidence: Evidence = loop {
        if let Ok(data) = fs::read(tmp.path().join("ready")) {
            break serde_json::from_slice(&data).unwrap();
        }
        if Instant::now() >= end || parent.try_wait().unwrap().is_some() {
            let _ = parent.kill();
            let _ = parent.wait();
            panic!("process crash fixture did not reach ready");
        }
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(matches!(Store::open(&tmp.path().join("state")), Err(Error::Conflict)));
    parent.kill().unwrap();
    parent.wait().unwrap();
    let end = Instant::now() + Duration::from_secs(5);
    let store = loop {
        match Store::open(&tmp.path().join("state")) {
            Ok(s) => break s,
            Err(Error::Conflict) if Instant::now() < end => std::thread::sleep(Duration::from_millis(20)),
            _ => panic!("store did not recover"),
        }
    };
    read_worker::empty_scope(Path::new(&evidence.limits.cgroup_path)).unwrap();
    rt.block_on(async {
        let j = Journal::open_process(&store.profile_dir(profile), profile)
            .await
            .unwrap();
        assert_eq!(j.recover_after_process_restart().await.unwrap(), 1);
        assert_eq!(j.unknown_jobs().await.unwrap(), vec![job]);
        assert_eq!(j.receipt(job).await.unwrap(), None);
        if dual {
            assert_eq!(
                j.process_spool(job, &"ab".repeat(32)).await.unwrap(),
                Some(("workspace_probe_v1: ready\n".into(), "workspace_probe_".into()))
            );
        }
        assert!(j.accept_new(job, &"af".repeat(32)).await.is_err());
        assert_eq!(j.recover_after_process_restart().await.unwrap(), 0);
    });
}

#[test]
#[ignore = "requires real delegated systemd and Landlock"]
fn lost_worker_at_release_is_unknown_and_never_replayed() {
    let (_tmp, store, root, profile) = setup();
    let owner = LocalProcessOwner::new(store, &binary()).unwrap();
    let job = identity();
    runtime().block_on(async {
        let r = owner
            .execute_inner(
                profile,
                job,
                &root,
                request(1000, 100),
                Arc::new(ProcessControl::default()),
                |_| Ok(()),
                |e| {
                    assert_eq!(unsafe { libc::kill(e.pid as i32, libc::SIGKILL) }, 0);
                    Ok(())
                },
            )
            .await;
        assert!(matches!(r, Err(Error::ProcessOutcomeUnknown)), "{r:?}");
        assert_eq!(owner.unknown(profile).await.unwrap(), vec![job]);
        assert_eq!(owner.receipt(profile, job).await.unwrap(), None);
        assert!(
            owner
                .execute(
                    profile,
                    job,
                    &root,
                    request(1000, 100),
                    Arc::new(ProcessControl::default()),
                    |_| Ok(())
                )
                .await
                .is_err()
        );
    });
}

#[test]
fn dual_spool_reopen_preserves_scoped_unknown_prefix_and_enforces_budget() {
    let (_tmp, store, _root, profile) = setup();
    let job = identity();
    let digest = "ab".repeat(32);
    runtime().block_on(async {
        let j = Journal::open_process(&store.profile_dir(profile), profile)
            .await
            .unwrap();
        j.accept_new(job, &digest).await.unwrap();
        assert!(j.append_process_output(job, &digest, false, 0, "abc", 5).await.is_err());
        j.mark_running(job).await.unwrap();
        j.append_process_output(job, &digest, false, 0, "abc", 5).await.unwrap();
        assert!(j.append_process_output(job, &digest, false, 2, "d", 5).await.is_err());
        assert!(j.append_process_output(job, &digest, true, 0, "xyz", 5).await.is_err());
        assert!(
            j.append_process_output(job, &"cd".repeat(32), true, 0, "xy", 5)
                .await
                .is_err()
        );
        j.append_process_output(job, &digest, true, 0, "xy", 5).await.unwrap();
        assert_eq!(
            j.process_spool(job, &digest).await.unwrap(),
            Some(("abc".into(), "xy".into()))
        );
        let mut wrong = job;
        wrong.actor_id = 2;
        assert!(j.process_spool(wrong, &digest).await.unwrap().is_none());
        j.close().await;
        let j = Journal::open_process(&store.profile_dir(profile), profile)
            .await
            .unwrap();
        assert_eq!(j.recover_after_process_restart().await.unwrap(), 1);
        assert!(j.unknown_bound(job, &digest).await.unwrap());
        assert_eq!(j.receipt(job).await.unwrap(), None);
        assert_eq!(
            j.process_spool(job, &digest).await.unwrap(),
            Some(("abc".into(), "xy".into()))
        );
        assert!(j.append_process_output(job, &digest, true, 2, "z", 64).await.is_err());
        assert!(j.accept_new(job, &digest).await.is_err());
    });
}

#[test]
fn process_spool_v0_upgrade_preserves_existing_rows_and_expands_bound() {
    let (_tmp, store, _root, profile) = setup();
    let job = identity();
    let proof = "ab".repeat(32);
    runtime().block_on(async {
        let dir=store.profile_dir(profile);
        let journal=Journal::open_process(&dir,profile).await.unwrap();
        journal.accept_new(job,&proof).await.unwrap();
        journal.mark_running(job).await.unwrap();
        journal.append_process_output(job,&proof,false,0,"workspace_probe_",64).await.unwrap();
        journal.close().await;
        let pool=sqlx::SqlitePool::connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(dir.join("process-journal.sqlite"))).await.unwrap();
        let mut tx=pool.begin().await.unwrap();
        sqlx::query("CREATE TABLE old_spool(job_id TEXT PRIMARY KEY REFERENCES jobs(id),stdout TEXT NOT NULL DEFAULT '',stderr TEXT NOT NULL DEFAULT '',CHECK(length(CAST(stdout AS BLOB))+length(CAST(stderr AS BLOB))<=64))").execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO old_spool SELECT job_id,stdout,stderr FROM process_output_spool").execute(&mut *tx).await.unwrap();
        sqlx::query("DROP TABLE process_output_spool").execute(&mut *tx).await.unwrap();
        sqlx::query("ALTER TABLE old_spool RENAME TO process_output_spool").execute(&mut *tx).await.unwrap();
        sqlx::query("PRAGMA user_version=0").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();pool.close().await;
        let journal=Journal::open_process(&dir,profile).await.unwrap();
        assert_eq!(journal.process_spool(job,&proof).await.unwrap(),Some(("workspace_probe_".into(),String::new())));
        assert_eq!(journal.recover_after_process_restart().await.unwrap(),1);
        let manifest=identity();
        journal.accept_new(manifest,&proof).await.unwrap();journal.mark_running(manifest).await.unwrap();
        let report=MANIFEST_FILES.iter().map(|name|manifest_record(name,"valid")).collect::<String>();
        for (i,chunk) in report.as_bytes().chunks(MANIFEST_RECORD_BYTES).enumerate(){
            journal.append_process_output(manifest,&proof,false,(i*MANIFEST_RECORD_BYTES) as u32,std::str::from_utf8(chunk).unwrap(),128).await.unwrap();
        }
        assert_eq!(journal.process_spool(manifest,&proof).await.unwrap(),Some((report,String::new())));
        assert!(journal.append_process_output(manifest,&proof,false,128,"x",129).await.is_err());
        journal.close().await;
        let journal=Journal::open_process(&dir,profile).await.unwrap();
        assert_eq!(journal.process_spool(job,&proof).await.unwrap(),Some(("workspace_probe_".into(),String::new())));
        assert_eq!(journal.process_spool(manifest,&proof).await.unwrap().unwrap().0.len(),128);
    });
}

#[test]
fn executable_spool_v2_upgrade_preserves_utf8_and_enforces_combined_budget() {
    let (_tmp, store, _root, profile) = setup();
    let legacy = identity();
    let job = identity();
    let proof = "bc".repeat(32);
    runtime().block_on(async {
        let dir = store.profile_dir(profile);
        let journal = Journal::open_process(&dir, profile).await.unwrap();
        journal.accept_new(legacy, &proof).await.unwrap();
        journal.mark_running(legacy).await.unwrap();
        journal.append_process_output(legacy, &proof, false, 0, "legacy", 128).await.unwrap();
        journal.close().await;
        let pool=sqlx::SqlitePool::connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(dir.join("process-journal.sqlite"))).await.unwrap();
        let mut tx=pool.begin().await.unwrap();
        sqlx::query("CREATE TABLE old_spool(job_id TEXT PRIMARY KEY REFERENCES jobs(id),stdout TEXT NOT NULL DEFAULT '',stderr TEXT NOT NULL DEFAULT '',CHECK(length(CAST(stdout AS BLOB))+length(CAST(stderr AS BLOB))<=128))").execute(&mut *tx).await.unwrap();
        sqlx::query("INSERT INTO old_spool SELECT job_id,stdout,stderr FROM process_output_spool").execute(&mut *tx).await.unwrap();
        sqlx::query("DROP TABLE process_output_spool").execute(&mut *tx).await.unwrap();
        sqlx::query("ALTER TABLE old_spool RENAME TO process_output_spool").execute(&mut *tx).await.unwrap();
        sqlx::query("PRAGMA user_version=1").execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap(); pool.close().await;
        let journal = Journal::open_process(&dir, profile).await.unwrap();
        assert_eq!(journal.process_spool(legacy, &proof).await.unwrap().unwrap().0,"legacy");
        journal.accept_new(job, &proof).await.unwrap();
        journal.mark_running(job).await.unwrap();
        let chunk = "é".repeat(2048);
        for i in 0..7 {
            journal.append_executable_output(job, &proof, false, i*4096, &chunk, 32768).await.unwrap();
        }
        journal.append_executable_output(job,&proof,true,0,&chunk,32768).await.unwrap();
        assert!(journal.append_executable_output(job,&proof,true,4096,"x",32768).await.is_err());
        assert!(journal.append_executable_output(job,&"de".repeat(32),true,4096,"x",32768).await.is_err());
        journal.close().await;
        let journal = Journal::open_process(&dir, profile).await.unwrap();
        assert_eq!(journal.recover_after_process_restart().await.unwrap(),2);
        let (out,err)=journal.process_spool(job,&proof).await.unwrap().unwrap();
        assert_eq!(out.len()+err.len(),32768);
        assert_eq!(out,chunk.repeat(7)); assert_eq!(err,chunk);
        assert!(journal.append_executable_output(job,&proof,true,4096,"x",32768).await.is_err());
    });
}
