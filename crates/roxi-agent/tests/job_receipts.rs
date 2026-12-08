use roxi_agent::{
    Error,
    jobs::read::reconcile_journal,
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
#[tokio::test]
async fn unreconciled_receipts_and_unknown_jobs_survive_reopen() {
    let temp = tempfile::tempdir().unwrap();
    let s = Store::open(&temp.path().join("agent")).unwrap();
    let p = s.create("https://server.example.test", "Fixture").unwrap();
    let j = Journal::open(&s.profile_dir(p.id), p.id).await.unwrap();
    let completed = JobIdentity {
        id: Uuid::new_v4(),
        project_id: Uuid::new_v4(),
        workspace_id: Uuid::new_v4(),
        actor_id: 42,
    };
    let inflight = JobIdentity {
        id: Uuid::new_v4(),
        ..completed
    };
    let digest = "ef".repeat(32);
    let receipt = Receipt {
        state: TerminalState::Succeeded,
        exit_code: Some(0),
        stdout: "ok".into(),
        stderr: String::new(),
        truncated: false,
    };
    j.accept(completed, &digest).await.unwrap();
    j.mark_running(completed).await.unwrap();
    j.complete(completed, &receipt).await.unwrap();
    j.accept(inflight, &"01".repeat(32)).await.unwrap();
    j.mark_running(inflight).await.unwrap();
    assert_eq!(j.recover_after_process_restart().await.unwrap(), 1);
    assert!(j.mark_reconciled(inflight.id).await.is_err());
    j.close().await;

    let j = Journal::open(&s.profile_dir(p.id), p.id).await.unwrap();
    let pending = j.unreconciled_receipts().await.unwrap();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].identity, completed);
    assert_eq!(pending[0].digest, digest);
    assert_eq!(pending[0].receipt, receipt);
    assert_eq!(j.unknown_jobs().await.unwrap(), vec![inflight]);

    j.mark_reconciled(completed.id).await.unwrap();
    j.mark_reconciled(completed.id).await.unwrap();
    assert!(j.unreconciled_receipts().await.unwrap().is_empty());
    assert_eq!(j.unknown_jobs().await.unwrap(), vec![inflight]);
}
#[tokio::test]
async fn reconcile_journal_handles_accepted_rejected_deferred_and_unknown() {
    let temp = tempfile::tempdir().unwrap();
    let s = Store::open(&temp.path().join("agent")).unwrap();
    let p = s.create("https://server.example.test", "Fixture").unwrap();
    let j = Journal::open(&s.profile_dir(p.id), p.id).await.unwrap();
    let mk = || JobIdentity {
        id: Uuid::new_v4(),
        project_id: Uuid::new_v4(),
        workspace_id: Uuid::new_v4(),
        actor_id: 42,
    };
    let ok_job = mk();
    let rejected_job = mk();
    let deferred_job = mk();
    let unknown_job = mk();
    let receipt = Receipt {
        state: TerminalState::Succeeded,
        exit_code: Some(0),
        stdout: "ok".into(),
        stderr: String::new(),
        truncated: false,
    };
    for job in [ok_job, rejected_job, deferred_job] {
        j.accept(job, &"aa".repeat(32)).await.unwrap();
        j.mark_running(job).await.unwrap();
        j.complete(job, &receipt).await.unwrap();
    }
    j.accept(unknown_job, &"bb".repeat(32)).await.unwrap();
    j.mark_running(unknown_job).await.unwrap();
    assert_eq!(j.recover_after_process_restart().await.unwrap(), 1);

    let report = reconcile_journal(&j, |item| async move {
        if item.identity.id == ok_job.id {
            Ok(())
        } else if item.identity.id == rejected_job.id {
            Err(Error::Conflict)
        } else if item.identity.id == deferred_job.id {
            Err(Error::Transport)
        } else {
            panic!("unknown job must never be submitted")
        }
    })
    .await
    .unwrap();
    assert_eq!(report.reconciled, 1);
    assert_eq!(report.permanently_rejected, 1);
    assert_eq!(report.deferred, 1);
    assert_eq!(report.unknown_jobs, vec![unknown_job]);

    let remaining = j.unreconciled_receipts().await.unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].identity, deferred_job);

    let second = reconcile_journal(&j, |_| async { Ok(()) }).await.unwrap();
    assert_eq!(second.reconciled, 1);
    assert_eq!(second.permanently_rejected, 0);
    assert_eq!(second.deferred, 0);
    assert_eq!(second.unknown_jobs, vec![unknown_job]);
    assert!(j.unreconciled_receipts().await.unwrap().is_empty());
}
