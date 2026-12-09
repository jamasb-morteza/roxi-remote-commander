use roxi_agent::{
    Error,
    process::{self, Termination},
};
use std::{
    path::Path,
    time::{Duration, Instant},
};
#[tokio::test]
#[ignore = "requires the explicitly built rootless fixture; run fixtures/sandbox/run_enforcement.sh"]
async fn rootless_runtime_enforces_limits_and_isolates_lifecycle() {
    let image = std::env::var("ROXI_QA_SANDBOX_IMAGE").unwrap();
    let temp = tempfile::tempdir().unwrap();
    let a = temp.path().join("a");
    let b = temp.path().join("b");
    std::fs::create_dir(&a).unwrap();
    std::fs::create_dir(&b).unwrap();
    std::fs::write(a.join("fixture.txt"), "alpha").unwrap();
    std::fs::write(b.join("fixture.txt"), "beta").unwrap();
    std::fs::write(temp.path().join("private.txt"), "not mounted").unwrap();
    let capabilities = process::sandbox_capabilities().await.unwrap();
    assert!(capabilities.rootless && capabilities.cpu && capabilities.memory && capabilities.pids);
    assert!(capabilities.admit_full_isolation().is_err());
    let run = |root: &Path, mode: &str, seconds| {
        process::start_local(root, &image, "/probe", &[mode.to_owned()], seconds).unwrap()
    };
    let probe = run(&a, "enforce", 10).wait().await.unwrap();
    println!("enforcement: {}", serde_json::to_string(&probe).unwrap());
    assert_eq!(probe.exit_code, Some(0));
    assert!(probe.stdout.contains("PASS cpu_throttled="));
    assert!(probe.cleanup_verified);
    let flood = run(&a, "flood", 8).wait().await.unwrap();
    assert_eq!(flood.termination, Termination::OutputLimit);
    assert!(flood.truncated && flood.cleanup_verified);
    let oom = run(&a, "memory", 8).wait().await.unwrap();
    println!("memory: {}", serde_json::to_string(&oom).unwrap());
    assert_eq!(oom.exit_code, Some(0));
    assert!(oom.stdout.contains("PASS memory_oom_kills="));
    assert!(oom.cleanup_verified);
    let deadline = run(&a, "deadline", 1).wait().await.unwrap();
    assert_ne!(deadline.exit_code, Some(0));
    assert!(deadline.cleanup_verified);
    assert!(deadline.elapsed_ms < 12000);
    let started = Instant::now();
    let first = run(&a, "hold", 12);
    let second = run(&b, "hold", 12);
    // Slot markers are written before container creation. Allow both to start,
    // then prove the third admission is refused without touching sibling jobs.
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if process::sandbox_slots().unwrap().iter().all(|s| s.occupied_or_fenced) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let mut active = 0;
            for slot in process::sandbox_slots().unwrap() {
                if let Some(id) = slot.run_id {
                    let out = tokio::process::Command::new("/usr/bin/podman")
                        .args([
                            "--remote=false",
                            "container",
                            "inspect",
                            "--format",
                            "{{.State.Running}}",
                            &format!("roxi-local-pilot-{id}"),
                        ])
                        .output()
                        .await
                        .unwrap();
                    if out.status.success() && out.stdout == b"true\n" {
                        active += 1;
                    }
                }
            }
            if active == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap();
    assert!(matches!(run(&a, "hold", 12).wait().await, Err(Error::Capacity)));
    first.cancel();
    let cancelled = first.wait().await.unwrap();
    assert_eq!(cancelled.termination, Termination::Cancelled);
    assert!(cancelled.cleanup_verified);
    let sibling = second.wait().await.unwrap();
    assert_eq!(sibling.exit_code, Some(0));
    assert!(sibling.stdout.contains("PASS sibling finished"));
    assert!(sibling.cleanup_verified);
    println!(
        "concurrent cancellation and sibling completion: {} ms",
        started.elapsed().as_millis()
    );
    assert!(process::sandbox_slots().unwrap().iter().all(|s| !s.occupied_or_fenced));
    assert!(!a.join("denied.txt").exists() && !b.join("denied.txt").exists());
}
