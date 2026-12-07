use roxi_agent::{
    journal::{JobIdentity, Journal, Receipt, TerminalState},
    profiles::Store,
};
use uuid::Uuid;
#[tokio::test]
async fn terminal_receipt_is_durable_scoped_and_idempotent() {
    let temp = tempfile::tempdir().unwrap();
    let s = Store::open(&temp.path().join("agent")).unwrap();
    let p = s.create("https://server.example.test", "Fixture").unwrap();
    let job = JobIdentity {
        id: Uuid::new_v4(),
        project_id: Uuid::new_v4(),
        workspace_id: Uuid::new_v4(),
        actor_id: 42,
    };
    let other = JobIdentity { actor_id: 43, ..job };
    let digest = "ab".repeat(32);
    let j = Journal::open(&s.profile_dir(p.id), p.id).await.unwrap();
    let receipt = Receipt {
        state: TerminalState::Succeeded,
        exit_code: Some(0),
        stdout: "fixture result".into(),
        stderr: String::new(),
        truncated: false,
    };
    j.accept(job, &digest).await.unwrap();
    assert!(j.complete(job, &receipt).await.is_err());
    j.mark_running(job).await.unwrap();
    assert!(j.complete(other, &receipt).await.is_err());
    j.complete(job, &receipt).await.unwrap();
    j.complete(job, &receipt).await.unwrap();
    assert!(
        j.complete(
            job,
            &Receipt {
                stdout: "changed".into(),
                ..receipt.clone()
            }
        )
        .await
        .is_err()
    );
    assert_eq!(
        j.audit(job)
            .await
            .unwrap()
            .iter()
            .map(|(_, e, _)| e.as_str())
            .collect::<Vec<_>>(),
        ["accepted", "running", "succeeded"]
    );
    assert!(j.audit(other).await.unwrap().is_empty());
    assert!(j.receipt(other).await.unwrap().is_none());
    j.close().await;
    let j = Journal::open(&s.profile_dir(p.id), p.id).await.unwrap();
    assert_eq!(j.receipt(job).await.unwrap(), Some(receipt));
    assert_eq!(j.accept(job, &digest).await.unwrap(), "succeeded");
    assert_eq!(j.recover_after_process_restart().await.unwrap(), 0);
}
#[tokio::test]
async fn unknown_results_and_oversized_output_fail_closed() {
    let temp = tempfile::tempdir().unwrap();
    let s = Store::open(&temp.path().join("agent")).unwrap();
    let p = s.create("https://server.example.test", "Fixture").unwrap();
    let j = Journal::open(&s.profile_dir(p.id), p.id).await.unwrap();
    let job = JobIdentity {
        id: Uuid::new_v4(),
        project_id: Uuid::new_v4(),
        workspace_id: Uuid::new_v4(),
        actor_id: 42,
    };
    j.accept(job, &"cd".repeat(32)).await.unwrap();
    j.mark_running(job).await.unwrap();
    let bad = Receipt {
        state: TerminalState::Succeeded,
        exit_code: Some(1),
        stdout: String::new(),
        stderr: String::new(),
        truncated: false,
    };
    assert!(j.complete(job, &bad).await.is_err());
    let large = Receipt {
        exit_code: Some(0),
        stdout: "x".repeat(65537),
        ..bad
    };
    assert!(j.complete(job, &large).await.is_err());
    assert_eq!(j.recover_after_process_restart().await.unwrap(), 1);
    assert!(
        j.complete(
            job,
            &Receipt {
                stdout: String::new(),
                ..large
            }
        )
        .await
        .is_err()
    );
    assert!(j.receipt(job).await.unwrap().is_none());
    assert_eq!(j.audit(job).await.unwrap().last().unwrap().1, "unknown");
}
