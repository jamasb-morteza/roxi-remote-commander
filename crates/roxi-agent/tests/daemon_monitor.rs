use roxi_agent::{
    daemon::{HostMonitor, history},
    profiles::Store,
    resources::{Alert, Sample},
};
#[tokio::test]
async fn host_history_is_separate_and_alerts_are_deduplicated() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("state");
    let s = Store::open(&root).unwrap();
    let p = s.create("https://server.example.test", "Unpaired").unwrap();
    assert!(!s.enabled(p.id).unwrap());
    assert!(s.set_enabled(p.id, true).is_err());
    let mon = HostMonitor::open(&root).await.unwrap();
    assert!(HostMonitor::open(&root).await.is_err());
    let base = Sample {
        scope: "own_cgroup_not_worker".into(),
        cgroup_path: "fixture".into(),
        disk_available_bytes: Some(50),
        host_memory_available_bytes: Some(1000),
        ..Sample::default()
    };
    mon.record(base.clone(), 100, 100).await.unwrap();
    mon.record(base.clone(), 100, 100).await.unwrap();
    let mut healthy = base.clone();
    healthy.disk_available_bytes = Some(1000);
    mon.record(healthy, 100, 100).await.unwrap();
    assert!(
        mon.record(
            Sample {
                scope: "fake_worker".into(),
                ..base
            },
            100,
            100
        )
        .await
        .is_err()
    );
    let rows = history(&root, 0, 10).await.unwrap();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0].1.raised, [Alert::LowDisk]);
    assert!(rows[1].1.raised.is_empty());
    assert_eq!(rows[2].1.recovered, [Alert::LowDisk]);
    mon.close().await;
    let mon = HostMonitor::open(&root).await.unwrap();
    assert_eq!(
        mon.record(
            Sample {
                scope: "own_cgroup_not_worker".into(),
                disk_available_bytes: Some(1000),
                host_memory_available_bytes: Some(1000),
                ..Sample::default()
            },
            100,
            100
        )
        .await
        .unwrap(),
        4
    );
}
#[tokio::test]
async fn foreground_daemon_samples_and_stops_cleanly() {
    use tokio::{
        process::Command,
        time::{Duration, timeout},
    };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("state");
    let s = Store::open(&root).unwrap();
    drop(s);
    let mut child = Command::new(env!("CARGO_BIN_EXE_roxi-agent"))
        .arg("daemon")
        .arg(&root)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    use tokio::io::{AsyncBufReadExt, BufReader};
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    let line = timeout(Duration::from_secs(8), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let sample: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert_eq!(sample["event"], "monitor_sample");
    assert_eq!(sample["remote_execution_enabled"], false);
    assert_eq!(sample["online_profiles"], 0);
    let rows = history(&root, 0, 10).await.unwrap();
    assert_eq!(rows.len(), 1);
    assert!(rows[0].1.sample.disk_available_bytes.is_some());
    let pid = child.id().unwrap();
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGTERM) }, 0);
    assert!(
        timeout(Duration::from_secs(8), child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
    assert!(Store::open(&root).is_ok());
}

#[tokio::test]
async fn local_control_denies_unpaired_connect_and_reports_status() {
    use roxi_agent::daemon::control::{self, Request};
    use tokio::{
        io::{AsyncBufReadExt, BufReader},
        process::Command,
        time::{Duration, timeout},
    };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("state");
    let s = Store::open(&root).unwrap();
    let p = s.create("https://server.example.test", "Unpaired").unwrap();
    drop(s);
    let mut child = Command::new(env!("CARGO_BIN_EXE_roxi-agent"))
        .arg("daemon")
        .arg(&root)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    timeout(Duration::from_secs(8), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let r = control::request(&root, &Request::Status).await.unwrap();
    assert!(r.ok);
    assert_eq!(r.profiles.len(), 1);
    assert!(!r.profiles[0].enabled);
    let r = control::request(
        &root,
        &Request::ProcessPilot {
            request: roxi_agent::daemon::process_pilot::Request::Status { profile_id: p.id },
        },
    )
    .await
    .unwrap();
    assert!(!r.ok && r.data.is_none(), "normal daemon cannot expose process pilot");
    let r = control::request(&root, &Request::Connect { profile_id: p.id })
        .await
        .unwrap();
    assert!(!r.ok);
    assert!(!r.profiles[0].enabled);
    let r = control::request(&root, &Request::Disconnect { profile_id: p.id })
        .await
        .unwrap();
    assert!(r.ok);
    let r = control::request(&root, &Request::Retry { profile_id: p.id })
        .await
        .unwrap();
    assert!(!r.ok);
    let pid = child.id().unwrap();
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGTERM) }, 0);
    assert!(
        timeout(Duration::from_secs(8), child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
    assert!(!root.join("control.sock").exists());
    assert!(Store::open(&root).is_ok());
}

#[tokio::test]
async fn enrollment_network_step_does_not_block_daemon_control() {
    use roxi_agent::daemon::{
        control::{self, Request},
        enrollment,
    };
    use roxi_agent::profiles::enrollment::Step;
    use tokio::{
        io::{AsyncBufReadExt, BufReader},
        net::TcpListener,
        process::Command,
        time::{Duration, timeout},
    };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("state");
    let s = Store::open(&root).unwrap();
    let other = s.create("https://server.example.test", "Existing profile").unwrap();
    drop(s);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("https://localhost:{}", listener.local_addr().unwrap().port());
    let mut child = Command::new(env!("CARGO_BIN_EXE_roxi-agent"))
        .arg("daemon")
        .arg(&root)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    timeout(Duration::from_secs(8), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let id = enrollment::create(&root, &origin, "Pending profile").await.unwrap();
    assert!(matches!(
        enrollment::local_step(&root, id, false).await.unwrap(),
        Step::Running
    ));
    let (_stalled, _) = timeout(Duration::from_secs(4), listener.accept())
        .await
        .unwrap()
        .unwrap();
    let status = timeout(Duration::from_secs(2), control::request(&root, &Request::Status))
        .await
        .unwrap()
        .unwrap();
    assert!(status.ok && status.profiles.len() == 2);
    assert!(status.profiles.iter().any(|p| p.id == other.id && !p.enabled));
    assert!(matches!(
        enrollment::local_step(&root, id, false).await.unwrap(),
        Step::Running
    ));
    let pid = child.id().unwrap();
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGTERM) }, 0);
    assert!(
        timeout(Duration::from_secs(5), child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
    let s = Store::open(&root).unwrap();
    assert!(s.load(id).is_ok() && s.load(other.id).is_ok());
}

#[tokio::test]
async fn read_pilot_requires_explicit_mode_and_loopback_managed_profile() {
    use roxi_agent::daemon::{
        control::{self, Request},
        read_pilot,
    };
    use tokio::{
        io::{AsyncBufReadExt, BufReader},
        process::Command,
        time::{Duration, timeout},
    };
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().join("state");
    let s = Store::open(&root).unwrap();
    let p = s.create("https://server.example.test", "Unpaired").unwrap();
    drop(s);
    for mode in ["daemon", "daemon-read-pilot"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_roxi-agent"))
            .arg(mode)
            .arg(&root)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        timeout(Duration::from_secs(8), lines.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let reply = control::request(
            &root,
            &Request::ReadPilot {
                request: read_pilot::Request::Open { profile_id: p.id },
            },
        )
        .await
        .unwrap();
        assert!(!reply.ok);
        let mutation = control::request(
            &root,
            &Request::MutationPilot {
                request: roxi_agent::daemon::mutation_pilot::Request::Open { profile_id: p.id },
            },
        )
        .await
        .unwrap();
        assert!(!mutation.ok);
        assert!(
            !control::request(
                &root,
                &Request::SwitchPilot {
                    profile_id: p.id,
                    lane: roxi_agent::daemon::control::PilotLane::Mutation
                }
            )
            .await
            .unwrap()
            .ok
        );

        assert!(control::request(&root, &Request::Status).await.unwrap().ok);
        assert_eq!(unsafe { libc::kill(child.id().unwrap() as i32, libc::SIGTERM) }, 0);
        assert!(
            timeout(Duration::from_secs(8), child.wait())
                .await
                .unwrap()
                .unwrap()
                .success()
        );
    }
}
