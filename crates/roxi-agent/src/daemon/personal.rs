//! Explicit personal operational daemon (`roxi-agent daemon-personal DIR`).
//! Connects enrolled profiles via `roxi.device.ops.v1` over mTLS 1.3, polls `ListPending`,
//! and automatically executes authorized Read, Mutation, and OwnerShell jobs strictly within
//! local roots and flags recorded in `<profile_dir>/owner-policy.json`.
use crate::{
    Error, Result,
    connections::{
        credentials::CredentialClient,
        managed_ops::{ManagedOpsSession, PendingJob},
        managed_process::ControlRequest,
        managed_tls::ensure_certificate,
        supervisor::{State, Supervisor},
        tls::profile_tls,
    },
    daemon::HostMonitor,
    filesystem::{Mutation, Workspace},
    jobs::{
        process::ProcessRequest,
        read::{self, WireReceipt},
    },
    journal::{Journal, Receipt, TerminalState},
    process::owner_shell::{self, ShellChunk},
    profiles::{OwnerPolicy, Store},
};
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    signal::unix::{SignalKind, signal},
    sync::{mpsc, watch},
    time::{MissedTickBehavior, interval},
};
use uuid::Uuid;

const POLL_INTERVAL: Duration = Duration::from_millis(500);

pub async fn run_personal(root: &Path) -> Result<()> {
    run_personal_until(root, std::future::pending()).await
}

pub async fn run_personal_until(root: &Path, shutdown: impl std::future::Future<Output = ()>) -> Result<()> {
    tokio::pin!(shutdown);
    let store = Arc::new(Store::open(root)?);
    let monitor = HostMonitor::open(store.root()).await?;
    let control = super::control::Control::bind(&store)?;
    let mut supervisor = Supervisor::default();

    for id in store.profile_ids()? {
        if start_personal_profile(&store, &mut supervisor, id).is_err() {
            eprintln!(
                "{}",
                serde_json::json!({"event":"profile_configuration_rejected","profile_id":id})
            );
        }
    }

    let mut term = signal(SignalKind::terminate()).map_err(|_| Error::Transport)?;
    let mut interrupt = signal(SignalKind::interrupt()).map_err(|_| Error::Transport)?;
    let mut tick = interval(Duration::from_secs(5));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = &mut shutdown => break,
            _ = term.recv() => break,
            _ = interrupt.recv() => break,
            accepted = control.listener.accept() => {
                let (mut stream, _) = accepted?;
                let Ok(request) = super::control::receive(&mut stream).await else { continue };
                let outcome = apply_personal_control(&store, &mut supervisor, request).await;
                let profiles = super::control::snapshot(&store, &supervisor).unwrap_or_default();
                let reply = match outcome {
                    Ok(data) => super::control::Reply { ok: true, profiles, data, error: None },
                    Err(e) => super::control::Reply { ok: false, profiles, data: None, error: Some(e.to_string()) },
                };
                let _ = super::control::respond(&mut stream, &reply).await;
            }
            _ = tick.tick() => {
                let sample_res = async {
                    let sample = crate::resources::sample_own(store.root())?;
                    monitor.record(sample, 2 * 1024 * 1024 * 1024, 256 * 1024 * 1024).await
                }.await;
                if let Ok(seq) = sample_res {
                    let profiles = super::control::snapshot(&store, &supervisor).unwrap_or_default();
                    let online = profiles.iter().filter(|p| p.state == Some(State::Online)).count();
                    println!("{}", serde_json::json!({
                        "event": "monitor_sample",
                        "sequence": seq,
                        "enabled_profiles": profiles.iter().filter(|p| p.enabled).count(),
                        "online_profiles": online,
                        "personal_operations_enabled": true
                    }));
                }
            }
        }
    }

    for id in store.profile_ids()? {
        if supervisor.state(id).is_some() {
            let _ = supervisor.stop(id).await;
        }
    }
    monitor.close().await;
    Ok(())
}

fn start_personal_profile(store: &Arc<Store>, supervisor: &mut Supervisor, id: Uuid) -> Result<bool> {
    store.load(id)?;
    if !store.enabled(id)? {
        return Ok(false);
    }
    let Some(config) = store.managed_config(id)? else {
        return Ok(false);
    };
    let local = store.clone();
    supervisor.start_with_status(id, move |status| {
        let local = local.clone();
        let config = config.clone();
        async move {
            let res: Result<()> = async {
                let renewed = ensure_certificate(&local, id).await.map_err(|e| {
                    eprintln!(
                        "{}",
                        serde_json::json!({"event":"personal_cert_error","profile_id":id,"error":e.to_string()})
                    );
                    e
                })?;
                if renewed {
                    println!("{}", serde_json::json!({"event":"certificate_renewed","profile_id":id}));
                }
                let tls = profile_tls(&local, id)?;
                let client = CredentialClient::new(&config.issuer_origin, (*tls).clone())?;
                let access = client.refresh_managed(&local, id).await.map_err(|e| {
                    eprintln!(
                        "{}",
                        serde_json::json!({"event":"personal_refresh_error","profile_id":id,"error":e.to_string()})
                    );
                    e
                })?;
                let mut session = ManagedOpsSession::connect(&local, id, &access, tls)
                    .await
                    .map_err(|e| {
                        eprintln!(
                            "{}",
                            serde_json::json!({"event":"personal_connect_error","profile_id":id,"error":e.to_string()})
                        );
                        e
                    })?;
                status.send_replace(State::Online);
                let renew_at =
                    Instant::now() + Duration::from_secs(u64::from(access.expires_in.saturating_sub(60).max(30)));
                run_ops_loop(&local, id, &mut session, renew_at).await
            }
            .await;
            res
        }
    })?;
    Ok(true)
}

async fn run_ops_loop(
    store: &Arc<Store>,
    profile_id: Uuid,
    session: &mut ManagedOpsSession,
    renew_at: Instant,
) -> Result<()> {
    let mut read_journal = Journal::open(&store.profile_dir(profile_id), profile_id).await?;
    read_journal.recover_after_process_restart().await?;
    let mut mut_journal = Journal::open_mutation(&store.profile_dir(profile_id), profile_id).await?;
    mut_journal.recover_after_process_restart().await?;
    mut_journal.recover_staging().await?;
    let mut proc_journal = Journal::open_process(&store.profile_dir(profile_id), profile_id).await?;
    proc_journal.recover_after_process_restart().await?;

    while Instant::now() < renew_at {
        session.maybe_beat().await?;
        let policy = store.owner_policy(profile_id)?;
        let mut did_work = false;
        if policy.any_enabled() {
            let pending = session.list_pending().await?;
            for job in pending {
                if !job_permitted(&policy, &job) {
                    continue;
                }
                let Some(local_root) = policy.resolve_root(job.project_id, job.workspace_id, job.binding_id) else {
                    continue;
                };
                did_work = true;
                let res = match job.lane.as_str() {
                    "read" => execute_read(store, session, &mut read_journal, job.job_id, &local_root).await,
                    "mutation" => execute_mutation(store, session, &mut mut_journal, job.job_id, &local_root).await,
                    "process" => {
                        execute_process(store, session, &mut proc_journal, job.job_id, &local_root, &policy).await
                    }
                    _ => Ok(()),
                };
                if let Err(Error::Transport) = res {
                    return Err(Error::Transport);
                }
                if let Err(e) = res {
                    eprintln!(
                        "{}",
                        serde_json::json!({"event":"personal_job_skipped","job_id":job.job_id,"lane":job.lane,"error":e.to_string()})
                    );
                }
                break;
            }
        }
        if !did_work {
            let remaining = renew_at.saturating_duration_since(Instant::now());
            tokio::time::sleep(POLL_INTERVAL.min(remaining)).await;
        }
    }
    Ok(())
}

fn job_permitted(policy: &OwnerPolicy, job: &PendingJob) -> bool {
    if policy
        .resolve_root(job.project_id, job.workspace_id, job.binding_id)
        .is_none()
    {
        return false;
    }
    match job.lane.as_str() {
        "read" => policy.auto_approve_read,
        "mutation" => policy.auto_approve_write,
        "process" => policy.auto_approve_process,
        _ => false,
    }
}

async fn execute_read(
    store: &Store,
    session: &mut ManagedOpsSession,
    journal: &mut Journal,
    job_id: Uuid,
    local_root: &Path,
) -> Result<()> {
    let offer = session.read_offer(job_id).await?;
    if offer.state != "pending_approval" {
        return Ok(());
    }
    let lease = session.read_claim(store, &offer).await?;
    let identity = offer.identity();
    let digest = offer.local_digest(lease.dispatch_id);
    journal.accept_new(identity, &digest).await?;
    journal.mark_running(identity).await?;

    if !session.read_check(job_id, lease.dispatch_id).await? {
        let cancel_receipt = Receipt {
            state: TerminalState::Cancelled,
            exit_code: None,
            stdout: String::new(),
            stderr: "Cancelled before execution".into(),
            truncated: false,
        };
        let _ = journal.complete(identity, &cancel_receipt).await;
        let _ = session.read_cancel_ack(job_id, lease.dispatch_id).await;
        let _ = journal.mark_reconciled(job_id).await;
        return Ok(());
    }

    let root = local_root.to_path_buf();
    let op = offer.operation.clone();
    let receipt = tokio::task::spawn_blocking(move || match Workspace::open(&root) {
        Ok(ws) => read::execute_operation(&op, &ws),
        Err(_) => Receipt {
            state: TerminalState::Failed,
            exit_code: Some(1),
            stdout: String::new(),
            stderr: "Read failed or result exceeded the bounded receipt limit".into(),
            truncated: false,
        },
    })
    .await
    .map_err(|_| Error::Invalid)?;

    journal.complete(identity, &receipt).await?;
    let wire = read::wire(&receipt)?;
    session.read_complete(job_id, lease.dispatch_id, &wire).await?;
    journal.mark_reconciled(job_id).await?;
    Ok(())
}

fn split_parent_leaf(path: &str) -> (&str, &str) {
    match path.rsplit_once('/') {
        Some((parent, leaf)) => (parent, leaf),
        None => (".", path),
    }
}

fn apply_workspace_mutation(root: &Path, op: &Mutation) -> Result<String> {
    let ws_root = Workspace::open(root)?;
    let (src_parent, src_leaf) = split_parent_leaf(op.path());
    let src_ws = if src_parent == "." {
        ws_root
    } else {
        Workspace::from_pinned_fd(ws_root.open_directory(src_parent)?.into())?
    };
    let dst_ws = if let Mutation::Move { destination, .. } = op {
        let (dst_parent, _) = split_parent_leaf(destination);
        if dst_parent == src_parent {
            None
        } else {
            let root_again = Workspace::open(root)?;
            if dst_parent == "." {
                Some(root_again)
            } else {
                Some(Workspace::from_pinned_fd(
                    root_again.open_directory(dst_parent)?.into(),
                )?)
            }
        }
    } else {
        None
    };
    let leaf_op = op.clone().with_leaf(src_leaf.to_owned());
    let mut receipt = leaf_op.apply_guarded(&src_ws, dst_ws.as_ref(), |_| Ok(()))?;
    receipt.bind_paths(&leaf_op, op)?;
    serde_json::to_string(&receipt).map_err(|_| Error::Invalid)
}

async fn execute_mutation(
    store: &Store,
    session: &mut ManagedOpsSession,
    journal: &mut Journal,
    job_id: Uuid,
    local_root: &Path,
) -> Result<()> {
    let offer = session.mutation_offer(job_id).await?;
    if offer.state != "pending_approval" {
        return Ok(());
    }
    let lease = session.mutation_claim(store, &offer).await?;
    let identity = offer.identity();
    let digest = offer.lease_digest(lease.dispatch_id);
    journal.accept_new(identity, &digest).await?;
    journal.mark_running(identity).await?;

    if session.mutation_authorize(job_id, lease.dispatch_id).await.is_err() {
        let _ = journal.mark_unknown(identity).await;
        let _ = session.mutation_unknown(job_id, lease.dispatch_id).await;
        return Ok(());
    }

    let root = local_root.to_path_buf();
    let op = offer.operation.clone();
    let outcome = tokio::task::spawn_blocking(move || apply_workspace_mutation(&root, &op))
        .await
        .map_err(|_| Error::MutationOutcomeUnknown)?;

    let receipt = match outcome {
        Ok(stdout) if stdout.len() <= 65_536 => Receipt {
            state: TerminalState::Succeeded,
            exit_code: Some(0),
            stdout,
            stderr: String::new(),
            truncated: false,
        },
        _ => Receipt {
            state: TerminalState::Failed,
            exit_code: Some(1),
            stdout: String::new(),
            stderr: "Mutation failed".into(),
            truncated: false,
        },
    };
    journal.complete(identity, &receipt).await?;
    let wire = read::wire(&receipt)?;
    session.mutation_complete(job_id, lease.dispatch_id, &wire).await?;
    journal.mark_reconciled(job_id).await?;
    Ok(())
}

async fn execute_process(
    store: &Store,
    session: &mut ManagedOpsSession,
    journal: &mut Journal,
    job_id: Uuid,
    local_root: &Path,
    policy: &OwnerPolicy,
) -> Result<()> {
    let offer = session.process_offer(job_id).await?;
    if offer.state != "pending_approval" {
        return Ok(());
    }
    let ProcessRequest::StartProcess {
        cwd,
        runtime_ms,
        output_limit_bytes,
        ..
    } = &offer.operation;
    let Some(shell_cmd) = offer.operation.shell_command() else {
        return Ok(());
    };
    if !policy.allow_owner_shell {
        return Ok(());
    }

    let lease = session.process_claim(store, &offer).await?;
    let identity = offer.identity();
    let digest = offer.lease_digest(lease.dispatch_id);
    journal.accept_new(identity, &digest).await?;
    journal.mark_running(identity).await?;

    if session.process_authorize(job_id, lease.dispatch_id).await.is_err() {
        let _ = journal.mark_unknown(identity).await;
        let _ = session.process_unknown(job_id, lease.dispatch_id).await;
        return Ok(());
    }

    let (cancel_tx, cancel_rx) = watch::channel(false);
    let (chunk_tx, mut chunk_rx) = mpsc::channel::<ShellChunk>(32);

    let root = local_root.to_path_buf();
    let cwd_owned = cwd.clone();
    let cmd_owned = shell_cmd.to_owned();
    let rt = *runtime_ms;
    let out_lim = *output_limit_bytes;
    let mut runner = tokio::spawn(async move {
        owner_shell::run(&root, &cwd_owned, &cmd_owned, rt, out_lim, cancel_rx, Some(chunk_tx)).await
    });

    let mut out_cursor = 0u32;
    let mut err_cursor = 0u32;
    let mut poll_tick = interval(Duration::from_millis(400));
    poll_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);

    let outcome = loop {
        tokio::select! {
            res = &mut runner => {
                break res.map_err(|_| Error::ProcessOutcomeUnknown)?;
            }
            Some(chunk) = chunk_rx.recv() => {
                if !chunk.data.is_empty() {
                    let cur = if chunk.stderr { err_cursor } else { out_cursor };
                    match session.process_output(job_id, lease.dispatch_id, chunk.stderr, cur, &chunk.data).await {
                        Ok(next) => {
                            if chunk.stderr { err_cursor = next; } else { out_cursor = next; }
                        }
                        Err(_) => {
                            cancel_tx.send_replace(true);
                        }
                    }
                }
            }
            _ = poll_tick.tick() => {
                if let Ok(ControlRequest::Stop) = session.process_poll_control(job_id, lease.dispatch_id).await {
                    cancel_tx.send_replace(true);
                }
            }
        }
    };

    while let Ok(chunk) = chunk_rx.try_recv() {
        if !chunk.data.is_empty() {
            let cur = if chunk.stderr { err_cursor } else { out_cursor };
            if let Ok(next) = session
                .process_output(job_id, lease.dispatch_id, chunk.stderr, cur, &chunk.data)
                .await
            {
                if chunk.stderr {
                    err_cursor = next;
                } else {
                    out_cursor = next;
                }
            }
        }
    }

    let Ok(outcome) = outcome else {
        let _ = journal.mark_unknown(identity).await;
        let _ = session.process_unknown(job_id, lease.dispatch_id).await;
        return Ok(());
    };

    if (out_cursor as usize) < outcome.stdout.len() {
        let mut slice = &outcome.stdout[out_cursor as usize..];
        while !slice.is_empty() {
            let mut end = slice.len().min(crate::jobs::process::EXECUTABLE_CHUNK_BYTES);
            while end > 0 && !slice.is_char_boundary(end) {
                end -= 1;
            }
            let part = &slice[..end];
            if let Ok(next) = session
                .process_output(job_id, lease.dispatch_id, false, out_cursor, part)
                .await
            {
                out_cursor = next;
            }
            slice = &slice[end..];
        }
    }
    if (err_cursor as usize) < outcome.stderr.len() {
        let mut slice = &outcome.stderr[err_cursor as usize..];
        while !slice.is_empty() {
            let mut end = slice.len().min(crate::jobs::process::EXECUTABLE_CHUNK_BYTES);
            while end > 0 && !slice.is_char_boundary(end) {
                end -= 1;
            }
            let part = &slice[..end];
            if let Ok(next) = session
                .process_output(job_id, lease.dispatch_id, true, err_cursor, part)
                .await
            {
                err_cursor = next;
            }
            slice = &slice[end..];
        }
    }

    let receipt = Receipt {
        state: outcome.state,
        exit_code: Some(outcome.exit_code),
        stdout: outcome.stdout,
        stderr: outcome.stderr,
        truncated: outcome.truncated,
    };
    journal.complete(identity, &receipt).await?;
    let wire = WireReceipt {
        state: match receipt.state {
            TerminalState::Succeeded => "succeeded".into(),
            _ => "failed".into(),
        },
        exit_code: outcome.exit_code,
        stdout: receipt.stdout,
        stderr: receipt.stderr,
        truncated: receipt.truncated,
    };
    session.process_complete(job_id, lease.dispatch_id, &wire).await?;
    journal.mark_reconciled(job_id).await?;
    Ok(())
}

async fn apply_personal_control(
    store: &Arc<Store>,
    sup: &mut Supervisor,
    request: super::control::Request,
) -> Result<Option<serde_json::Value>> {
    use super::control::Request;
    match request {
        Request::Status => Ok(None),
        Request::Connect { profile_id: id } => {
            if sup.state(id).is_some() {
                return Err(Error::Conflict);
            }
            store.set_enabled(id, true)?;
            if let Err(e) = start_personal_profile(store, sup, id) {
                let _ = store.set_enabled(id, false);
                return Err(e);
            }
            Ok(None)
        }
        Request::Disconnect { profile_id: id } => {
            store.set_enabled(id, false)?;
            if sup.state(id).is_some() {
                sup.stop(id).await?;
            }
            Ok(None)
        }
        Request::Retry { profile_id: id } => {
            if !store.enabled(id)? {
                return Err(Error::Invalid);
            }
            if sup.state(id).is_some() {
                sup.stop(id).await?;
            }
            start_personal_profile(store, sup, id)?;
            Ok(None)
        }
        _ => Err(Error::Authentication),
    }
}
