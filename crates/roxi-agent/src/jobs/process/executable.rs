//! Managed developer sandbox owner. The signed claim and local approval are
//! established by the shared process owner, never by the container runtime.
use super::{EXECUTABLE_CHUNK_BYTES, deliver_process};
use crate::{
    Error, Result,
    connections::managed_process::{ControlRequest, ManagedProcessSession},
    journal::{JobIdentity, Journal, Receipt, TerminalState},
    process::{DeveloperOutput, ManagedSandbox, Termination, process_worker::ProcessControl},
};
use std::{sync::Arc, time::Duration};
use tokio::sync::watch;
use uuid::Uuid;

pub(super) async fn execute(
    sandbox: ManagedSandbox,
    mut session: ManagedProcessSession,
    journal: Arc<Journal>,
    job: JobIdentity,
    dispatch: Uuid,
    proof: String,
    limit: u32,
    control: Arc<ProcessControl>,
) -> Result<Receipt> {
    if control.cancelled() {
        let receipt = Receipt {
            state: TerminalState::Cancelled,
            exit_code: None,
            stdout: String::new(),
            stderr: String::new(),
            truncated: false,
        };
        journal.complete(job, &receipt).await?;
        deliver_process(&mut session, job.id, dispatch, &receipt, true).await?;
        journal.mark_reconciled(job.id).await?;
        return Ok(receipt);
    }
    if session.authorize(job.id, dispatch).await.is_err() {
        journal.mark_unknown(job).await?;
        let _ = session.unknown(job.id, dispatch).await;
        return Err(Error::ProcessOutcomeUnknown);
    }
    // GO received. No further caller-provided path is resolved for mounting.
    let workload = sandbox.start(DeveloperOutput {
        journal: journal.clone(),
        job,
        proof: proof.clone(),
        limit,
    });
    let cancel = workload.cancellation();
    let (done, finished) = watch::channel(false);
    let spool = journal.clone();
    let publisher = tokio::spawn(async move {
        let result = publish(&mut session, &spool, job, dispatch, &proof, control, &cancel, finished).await;
        // Loss of current control authority stops a still-running sandbox.
        if result.is_err() {
            cancel.send_replace(true);
        }
        (session, result)
    });
    let outcome = workload.wait().await;
    let receipt = match outcome {
        Ok(result) if result.cleanup_verified => {
            let state = match result.termination {
                Termination::Cancelled => TerminalState::Cancelled,
                Termination::Exited if result.exit_code == Some(0) => TerminalState::Succeeded,
                _ => TerminalState::Failed,
            };
            let exit_code = if state == TerminalState::Cancelled {
                None
            } else {
                result
                    .exit_code
                    .filter(|code| (0..=255).contains(code))
                    .filter(|code| state == TerminalState::Succeeded || *code != 0)
            };
            Some(Receipt {
                state,
                exit_code,
                stdout: result.stdout,
                stderr: result.stderr,
                truncated: result.truncated,
            })
        }
        _ => None,
    };
    let saved = match &receipt {
        Some(receipt) => journal.complete(job, receipt).await,
        None => journal.mark_unknown(job).await,
    };
    if saved.is_err() {
        let _ = journal.mark_unknown(job).await;
    }
    done.send_replace(true);
    let (mut session, published) = publisher.await.map_err(|_| Error::ProcessOutcomeUnknown)?;
    if saved.is_err() || receipt.is_none() {
        let _ = session.unknown(job.id, dispatch).await;
        return Err(Error::ProcessOutcomeUnknown);
    }
    // A verified terminal receipt survives an output/receipt ACK loss.
    published.map_err(|_| Error::ProcessOutcomeUnknown)?;
    let receipt = receipt.ok_or(Error::ProcessOutcomeUnknown)?;
    // Publisher rate is below the gateway ceiling; allow the terminal frame
    // to stay below it as well.
    tokio::time::sleep(Duration::from_millis(200)).await;
    deliver_process(&mut session, job.id, dispatch, &receipt, true)
        .await
        .map_err(|_| Error::ProcessOutcomeUnknown)?;
    journal.mark_reconciled(job.id).await?;
    Ok(receipt)
}

async fn publish(
    session: &mut ManagedProcessSession,
    journal: &Journal,
    job: JobIdentity,
    dispatch: Uuid,
    proof: &str,
    control: Arc<ProcessControl>,
    cancel: &watch::Sender<bool>,
    finished: watch::Receiver<bool>,
) -> Result<()> {
    let mut cursors = [0usize; 2];
    let mut next_stream = 0;
    let mut poll = true;
    loop {
        // One frame per 200ms; alternate control and output while running.
        // Initial claim/check/GO burst has already consumed gateway budget.
        tokio::time::sleep(Duration::from_millis(200)).await;
        if control.cancelled() {
            cancel.send_replace(true);
        }
        let done = *finished.borrow();
        if !done && poll {
            match session.poll_control(job.id, dispatch).await? {
                ControlRequest::Current => {}
                ControlRequest::Stop => {
                    cancel.send_replace(true);
                }
                ControlRequest::Continue => return Err(Error::Authentication),
            }
            poll = false;
            continue;
        }
        poll = true;
        let (stdout, stderr) = journal.process_spool(job, proof).await?.unwrap_or_default();
        let data = [stdout, stderr];
        if cursors
            .iter()
            .zip(&data)
            .any(|(cursor, data)| *cursor > data.len() || !data.is_char_boundary(*cursor))
        {
            return Err(Error::Conflict);
        }
        if let Some(index) = [next_stream, 1 - next_stream]
            .into_iter()
            .find(|i| cursors[*i] < data[*i].len())
        {
            let cursor = cursors[index];
            let end = data[index].floor_char_boundary((cursor + EXECUTABLE_CHUNK_BYTES).min(data[index].len()));
            session
                .append_stream(job.id, dispatch, index == 1, cursor as u32, &data[index][cursor..end])
                .await?;
            cursors[index] = end;
            next_stream = 1 - index;
        } else if done {
            return Ok(());
        }
    }
}
