use std::process::{Command, Stdio};

#[test]
fn local_process_cli_requires_interactive_approval_before_opening_store() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("not-created");
    let id = uuid::Uuid::new_v4().to_string();
    let result = Command::new(env!("CARGO_BIN_EXE_roxi-agent"))
        .arg("run-process-local")
        .arg(&state)
        .args([&id, &id, &id, &id, "1"])
        .arg(tmp.path())
        .args([".", "1000", "4096"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(!state.exists());
    assert!(String::from_utf8_lossy(&result.stderr).contains("authentication rejected"));
}

#[test]
fn managed_process_cli_requires_interactive_approval_before_opening_store() {
    let tmp = tempfile::tempdir().unwrap();
    let state = tmp.path().join("not-created");
    let id = uuid::Uuid::new_v4().to_string();
    let result = Command::new(env!("CARGO_BIN_EXE_roxi-agent"))
        .arg("run-managed-process")
        .arg(&state)
        .args([&id, &id])
        .arg(tmp.path())
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(!state.exists());
    assert!(String::from_utf8_lossy(&result.stderr).contains("authentication rejected"));
}

#[test]
fn process_pilot_approval_requires_interactive_terminal() {
    let tmp = tempfile::tempdir().unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let result = Command::new(env!("CARGO_BIN_EXE_roxi-agent"))
        .arg("process-pilot-approve")
        .arg(tmp.path())
        .args([&id, &id])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("authentication rejected"));
}

#[test]
fn developer_execution_requires_interactive_approval_before_runtime_admission() {
    let tmp = tempfile::tempdir().unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_roxi-agent"))
        .arg("run-developer-local")
        .arg(tmp.path())
        .args([&format!("sha256:{}", "ab".repeat(32)), "10", "/usr/bin/git", "status"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("authentication rejected"));
}
