use roxi_agent::{
    Error,
    process::{self, Termination},
};
use std::{path::Path, time::Duration};

#[tokio::test]
#[ignore = "requires local offline Git/Make image; run fixtures/sandbox/run_developer.sh"]
async fn approved_executable_argv_runs_real_developer_workloads() {
    let image = std::env::var("ROXI_QA_DEVELOPER_IMAGE").unwrap();
    let root = std::env::var("ROXI_QA_DEVELOPER_ROOT").unwrap();
    let root = Path::new(&root);
    let args = ["log", "-1", "--format=%s"].map(str::to_owned);
    assert!(matches!(
        process::start_developer_local(root, &image, "/usr/bin/git", &args, 10, |_| Err(Error::Authentication)),
        Err(Error::Authentication)
    ));
    let run = |entry: &str, args: &[&str]| {
        let args = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        process::start_developer_local(root, &image, entry, &args, 10, |approval| {
            assert_eq!(approval.body["image"], image);
            assert_eq!(approval.body["executable"], entry);
            assert_eq!(approval.body["argv"], serde_json::json!(args));
            assert_eq!(approval.digest.len(), 64);
            Ok(())
        })
        .unwrap()
    };
    let git = run("/usr/bin/git", &["log", "-1", "--format=%s"]).wait().await.unwrap();
    println!("git: {}", serde_json::to_string(&git).unwrap());
    assert_eq!(git.exit_code, Some(0));
    assert_eq!(git.stdout.trim(), "real developer fixture");
    assert!(git.cleanup_verified);
    let build = run("/usr/bin/make", &["build", "test"]).wait().await.unwrap();
    println!("build: {}", serde_json::to_string(&build).unwrap());
    assert_eq!(build.exit_code, Some(0));
    assert!(
        build.stdout.contains("BUILD_OK") && build.stdout.contains("TEST_OK") && build.stdout.contains("COMPILED_OK")
    );
    assert!(build.stderr.contains("TEST_STDERR"));
    assert!(build.cleanup_verified);
    let failed = run("/usr/bin/make", &["fail"]).wait().await.unwrap();
    assert_eq!(failed.exit_code, Some(2));
    assert!(failed.cleanup_verified);
    let literal = "literal ; $(not-a-command) & spaces";
    let receipt = run("/bin/busybox", &["printf", "%s", literal]).wait().await.unwrap();
    assert_eq!(receipt.stdout, literal);
    assert_eq!(receipt.exit_code, Some(0));
    let hold = run("/usr/bin/make", &["hold"]);
    tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let mut active = false;
            for slot in process::sandbox_slots().unwrap() {
                if let Some(id) = slot.run_id {
                    let output = tokio::process::Command::new("/usr/bin/podman")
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
                    active |= output.status.success() && output.stdout == b"true\n";
                }
            }
            if active {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    hold.cancel();
    let stopped = hold.wait().await.unwrap();
    assert_eq!(stopped.termination, Termination::Cancelled);
    assert!(stopped.cleanup_verified);
    assert!(!root.join("artifact").exists());
    assert!(
        process::sandbox_slots()
            .unwrap()
            .iter()
            .all(|slot| !slot.occupied_or_fenced)
    );
}
