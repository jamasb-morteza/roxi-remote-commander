//! Explicit personal operational daemon (`roxi-agent daemon-personal DIR`).
//! Connects enrolled profiles via `roxi.device.ops.v1` over mTLS 1.3, polls `ListPending`,
//! and automatically executes authorized Read, Mutation, and OwnerShell jobs strictly within
//! local roots and flags recorded in `<profile_dir>/owner-policy.json`.
use crate::{
    Error, Result,
    connections::{
        credentials::CredentialClient,
        managed_ops::{DeviceBinding, ManagedOpsSession, PendingJob},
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
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::{
    sync::{mpsc, oneshot, watch},
    time::{MissedTickBehavior, interval},
};
use uuid::Uuid;

const POLL_INTERVAL: Duration = Duration::from_millis(500);

type BindingQuery = oneshot::Sender<Result<Vec<DeviceBinding>>>;
type BindingFetchers = Arc<Mutex<HashMap<Uuid, mpsc::Sender<BindingQuery>>>>;

struct FetcherGuard {
    fetchers: BindingFetchers,
    profile_id: Uuid,
}
impl Drop for FetcherGuard {
    fn drop(&mut self) {
        if let Ok(mut map) = self.fetchers.lock() {
            map.remove(&self.profile_id);
        }
    }
}

pub async fn run_personal(root: &Path) -> Result<()> {
    run_personal_until(root, std::future::pending()).await
}

pub async fn run_personal_until(root: &Path, shutdown: impl std::future::Future<Output = ()>) -> Result<()> {
    tokio::pin!(shutdown);
    let store = Arc::new(Store::open(root)?);
    let monitor = HostMonitor::open(store.root()).await?;
    let mut control = super::control::Control::bind(&store)?;
    let mut supervisor = Supervisor::default();
    let mut enrollments = super::enrollment::Tasks::default();
    let fetchers: BindingFetchers = Arc::new(Mutex::new(HashMap::new()));

    for id in store.profile_ids()? {
        if start_personal_profile(&store, &mut supervisor, &fetchers, id).is_err() {
            eprintln!(
                "{}",
                serde_json::json!({"event":"profile_configuration_rejected","profile_id":id})
            );
        }
    }

    let os_shutdown = crate::platform::shutdown_signal();
    tokio::pin!(os_shutdown);
    let mut tick = interval(Duration::from_secs(5));
    tick.set_missed_tick_behavior(MissedTickBehavior::Skip);

    loop {
        tokio::select! {
            _ = &mut shutdown => break,
            _ = &mut os_shutdown => break,
            accepted = control.accept() => {
                let mut stream = accepted?;
                let Ok(request) = super::control::receive(&mut stream).await else { continue };
                let outcome = apply_personal_control(&store, &mut supervisor, &mut enrollments, &fetchers, request).await;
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

    enrollments.stop().await;
    for id in store.profile_ids()? {
        if supervisor.state(id).is_some() {
            let _ = supervisor.stop(id).await;
        }
    }
    monitor.close().await;
    Ok(())
}

fn start_personal_profile(
    store: &Arc<Store>,
    supervisor: &mut Supervisor,
    fetchers: &BindingFetchers,
    id: Uuid,
) -> Result<bool> {
    store.load(id)?;
    if !store.enabled(id)? {
        return Ok(false);
    }
    let Some(config) = store.managed_config(id)? else {
        return Ok(false);
    };
    let local = store.clone();
    let fetchers = fetchers.clone();
    supervisor.start_with_status(id, move |status| {
        let local = local.clone();
        let config = config.clone();
        let fetchers = fetchers.clone();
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
                let mut session = ManagedOpsSession::connect(&local, id, &access, tls.clone())
                    .await
                    .map_err(|e| {
                        eprintln!(
                            "{}",
                            serde_json::json!({"event":"personal_connect_error","profile_id":id,"error":e.to_string()})
                        );
                        e
                    })?;
                let (binding_tx, mut binding_rx) = mpsc::channel::<BindingQuery>(4);
                if let Ok(mut map) = fetchers.lock() {
                    map.insert(id, binding_tx);
                }
                let _guard = FetcherGuard {
                    fetchers: fetchers.clone(),
                    profile_id: id,
                };
                status.send_replace(State::Online);
                let mut renew_at =
                    Instant::now() + Duration::from_secs(u64::from(access.expires_in.saturating_sub(60).max(30)));
                run_ops_loop(&local, id, &client, &tls, &mut session, &mut binding_rx, &mut renew_at).await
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
    client: &CredentialClient,
    tls: &Arc<tokio_rustls::rustls::ClientConfig>,
    session: &mut ManagedOpsSession,
    binding_rx: &mut mpsc::Receiver<BindingQuery>,
    renew_at: &mut Instant,
) -> Result<()> {
    let mut read_journal = Journal::open(&store.profile_dir(profile_id), profile_id).await?;
    read_journal.recover_after_process_restart().await?;
    let mut mut_journal = Journal::open_mutation(&store.profile_dir(profile_id), profile_id).await?;
    mut_journal.recover_after_process_restart().await?;
    mut_journal.recover_staging().await?;
    let mut proc_journal = Journal::open_process(&store.profile_dir(profile_id), profile_id).await?;
    proc_journal.recover_after_process_restart().await?;

    while Instant::now() < *renew_at {
        while let Ok(reply_tx) = binding_rx.try_recv() {
            let res = session.list_bindings().await;
            let is_transport = matches!(res, Err(Error::Transport));
            let _ = reply_tx.send(res);
            if is_transport {
                return Err(Error::Transport);
            }
        }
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
                        execute_process(
                            store,
                            profile_id,
                            client,
                            tls,
                            session,
                            renew_at,
                            &mut proc_journal,
                            job.job_id,
                            &local_root,
                            &policy,
                        )
                        .await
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
            tokio::select! {
                _ = tokio::time::sleep(POLL_INTERVAL.min(remaining)) => {}
                Some(reply_tx) = binding_rx.recv() => {
                    let res = session.list_bindings().await;
                    let is_transport = matches!(res, Err(Error::Transport));
                    let _ = reply_tx.send(res);
                    if is_transport {
                        return Err(Error::Transport);
                    }
                }
            }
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
    if matches!(
        op,
        Mutation::CreateDirectory {
            recursive: Some(true),
            ..
        } | Mutation::ApplyBatchEdits { .. }
    ) {
        let receipt = op.apply_guarded(&ws_root, None, |_| Ok(()))?;
        return serde_json::to_string(&receipt).map_err(|_| Error::Invalid);
    }
    let (src_parent, src_leaf) = split_parent_leaf(op.path());
    let src_ws = if src_parent == "." {
        ws_root
    } else {
        ws_root.open_subdirectory(src_parent)?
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
                Some(root_again.open_subdirectory(dst_parent)?)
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
    let diag_root = root.clone();
    let diag_op = op.clone();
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
        Err(Error::Conflict) => {
            let detail = tokio::task::spawn_blocking(move || {
                Workspace::open(&diag_root)
                    .ok()
                    .and_then(|ws| diag_op.diagnose_conflict(&ws))
            })
            .await
            .ok()
            .flatten();
            let stderr = match detail {
                Some(msg) if !msg.is_empty() => format!("Mutation failed: {msg}"),
                _ => "Mutation failed".into(),
            };
            Receipt {
                state: TerminalState::Failed,
                exit_code: Some(1),
                stdout: String::new(),
                stderr,
                truncated: false,
            }
        }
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

async fn maybe_renew_process_session(
    store: &Arc<Store>,
    profile_id: Uuid,
    client: &CredentialClient,
    tls: &Arc<tokio_rustls::rustls::ClientConfig>,
    session: &mut ManagedOpsSession,
    renew_at: &mut Instant,
    reconnected: &mut bool,
) -> Result<()> {
    if Instant::now() < *renew_at {
        return Ok(());
    }
    let access = client.refresh_managed(store, profile_id).await?;
    let next_session = ManagedOpsSession::connect(store, profile_id, &access, tls.clone()).await?;
    *session = next_session;
    *renew_at = Instant::now() + Duration::from_secs(u64::from(access.expires_in.saturating_sub(60).max(30)));
    *reconnected = true;
    Ok(())
}

async fn send_process_chunk(
    session: &mut ManagedOpsSession,
    reconnected: bool,
    job_id: Uuid,
    dispatch_id: Uuid,
    stderr: bool,
    cursor: u32,
    data: &str,
) -> Result<u32> {
    if reconnected {
        session
            .process_recover_output(job_id, dispatch_id, stderr, cursor, data)
            .await
    } else {
        session.process_output(job_id, dispatch_id, stderr, cursor, data).await
    }
}

#[allow(clippy::too_many_arguments)]
async fn execute_process(
    store: &Arc<Store>,
    profile_id: Uuid,
    client: &CredentialClient,
    tls: &Arc<tokio_rustls::rustls::ClientConfig>,
    session: &mut ManagedOpsSession,
    renew_at: &mut Instant,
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
    let shell_cmd = offer.operation.shell_command().map(ToOwned::to_owned);
    let is_owner_shell = shell_cmd.is_some();
    let verify_spec = offer.operation.verify().cloned();
    let git_ops_spec = offer.operation.git_ops().cloned();
    let patch_verify_spec = offer.operation.patch_verify().cloned();
    let service_inspect_spec = offer.operation.service_inspect().cloned();
    if is_owner_shell {
        if !policy.allow_owner_shell {
            return Ok(());
        }
    } else if let Some(ref g) = git_ops_spec {
        if g.action == "checkpoint_restore" && !policy.auto_approve_write {
            return Ok(());
        }
    } else if patch_verify_spec.is_some() {
        if !policy.auto_approve_write {
            return Ok(());
        }
    } else if verify_spec.is_none() && service_inspect_spec.is_none() {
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
    let rt = *runtime_ms;
    let out_lim = *output_limit_bytes;
    let mut runner = tokio::spawn(async move {
        if let Some(cmd_owned) = shell_cmd {
            owner_shell::run(&root, &cwd_owned, &cmd_owned, rt, out_lim, cancel_rx, Some(chunk_tx)).await
        } else if let Some(spec) = verify_spec {
            crate::process::verify::run(&root, &cwd_owned, &spec, rt, out_lim, cancel_rx, Some(chunk_tx)).await
        } else if let Some(spec) = git_ops_spec {
            crate::process::git_ops::run(&root, &cwd_owned, &spec, rt, out_lim, cancel_rx, Some(chunk_tx)).await
        } else if let Some(spec) = patch_verify_spec {
            crate::process::patch_verify::run(&root, &cwd_owned, &spec, rt, out_lim, cancel_rx, Some(chunk_tx)).await
        } else if let Some(spec) = service_inspect_spec {
            crate::process::service_inspect::run(&spec, rt, out_lim, cancel_rx, Some(chunk_tx)).await
        } else {
            Err(Error::Invalid)
        }
    });

    let mut out_cursor = 0u32;
    let mut err_cursor = 0u32;
    let mut reconnected = false;
    let mut poll_tick = interval(Duration::from_millis(400));
    poll_tick.set_missed_tick_behavior(MissedTickBehavior::Skip);

    let outcome = loop {
        tokio::select! {
            res = &mut runner => {
                break res.map_err(|_| Error::ProcessOutcomeUnknown)?;
            }
            Some(chunk) = chunk_rx.recv() => {
                if !chunk.data.is_empty() {
                    if maybe_renew_process_session(store, profile_id, client, tls, session, renew_at, &mut reconnected).await.is_err()
                        || session.maybe_beat().await.is_err()
                    {
                        cancel_tx.send_replace(true);
                        continue;
                    }
                    let cur = if chunk.stderr { err_cursor } else { out_cursor };
                    match send_process_chunk(session, reconnected, job_id, lease.dispatch_id, chunk.stderr, cur, &chunk.data).await {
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
                if maybe_renew_process_session(store, profile_id, client, tls, session, renew_at, &mut reconnected).await.is_err()
                    || session.maybe_beat().await.is_err()
                {
                    cancel_tx.send_replace(true);
                    continue;
                }
                if let Ok(ControlRequest::Stop) = session.process_poll_control(job_id, lease.dispatch_id).await {
                    cancel_tx.send_replace(true);
                }
            }
        }
    };

    while let Ok(chunk) = chunk_rx.try_recv() {
        if !chunk.data.is_empty() {
            let _ =
                maybe_renew_process_session(store, profile_id, client, tls, session, renew_at, &mut reconnected).await;
            let _ = session.maybe_beat().await;
            let cur = if chunk.stderr { err_cursor } else { out_cursor };
            if let Ok(next) = send_process_chunk(
                session,
                reconnected,
                job_id,
                lease.dispatch_id,
                chunk.stderr,
                cur,
                &chunk.data,
            )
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

    let flush_chunk_bytes = if is_owner_shell {
        crate::jobs::process::OWNER_SHELL_CHUNK_BYTES
    } else {
        crate::jobs::process::EXECUTABLE_CHUNK_BYTES
    };
    if (out_cursor as usize) < outcome.stdout.len() {
        let mut slice = &outcome.stdout[out_cursor as usize..];
        while !slice.is_empty() {
            let _ =
                maybe_renew_process_session(store, profile_id, client, tls, session, renew_at, &mut reconnected).await;
            let _ = session.maybe_beat().await;
            let mut end = slice.len().min(flush_chunk_bytes);
            while end > 0 && !slice.is_char_boundary(end) {
                end -= 1;
            }
            let part = &slice[..end];
            if let Ok(next) =
                send_process_chunk(session, reconnected, job_id, lease.dispatch_id, false, out_cursor, part).await
            {
                out_cursor = next;
            }
            slice = &slice[end..];
        }
    }
    if (err_cursor as usize) < outcome.stderr.len() {
        let mut slice = &outcome.stderr[err_cursor as usize..];
        while !slice.is_empty() {
            let _ =
                maybe_renew_process_session(store, profile_id, client, tls, session, renew_at, &mut reconnected).await;
            let _ = session.maybe_beat().await;
            let mut end = slice.len().min(flush_chunk_bytes);
            while end > 0 && !slice.is_char_boundary(end) {
                end -= 1;
            }
            let part = &slice[..end];
            if let Ok(next) =
                send_process_chunk(session, reconnected, job_id, lease.dispatch_id, true, err_cursor, part).await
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
    enrollments: &mut super::enrollment::Tasks,
    fetchers: &BindingFetchers,
    request: super::control::Request,
) -> Result<Option<serde_json::Value>> {
    use super::control::Request;
    match request {
        Request::Status => Ok(None),
        Request::ProfileDetails => {
            let details: Vec<super::control::ProfileDetail> = store
                .profile_ids()?
                .into_iter()
                .filter_map(|id| {
                    let p = store.load(id).ok()?;
                    let enabled = store.enabled(id).ok()?;
                    let cert_not_after = store.tls_expiry(id).ok().flatten().map(|e| e.not_after);
                    let policy = store.owner_policy(id).unwrap_or_default();
                    let device_id = store.binding(id).ok().flatten().map(|b| b.device_id);
                    let organization_id = store.managed_config(id).ok().flatten().map(|c| c.organization_id);
                    Some(super::control::ProfileDetail {
                        id,
                        label: p.label,
                        origin: p.origin,
                        enabled,
                        state: sup.state(id),
                        cert_not_after,
                        policy,
                        device_id,
                        organization_id,
                    })
                })
                .collect();
            Ok(Some(serde_json::to_value(details).map_err(|_| Error::Invalid)?))
        }
        Request::EnrollmentCreate { origin, label } => {
            let p = store.create(&origin, &label)?;
            Ok(Some(serde_json::json!({"profile_id": p.id})))
        }
        Request::EnrollmentStep { profile_id, cancel } => {
            if sup.state(profile_id).is_some() || store.enabled(profile_id)? {
                return Err(Error::Conflict);
            }
            let step = enrollments.step(store, profile_id, cancel).await?;
            Ok(Some(serde_json::to_value(step).map_err(|_| Error::Invalid)?))
        }
        Request::Connect { profile_id: id } => {
            if sup.state(id).is_some() || enrollments.busy(id) {
                return Err(Error::Conflict);
            }
            store.set_enabled(id, true)?;
            if let Err(e) = start_personal_profile(store, sup, fetchers, id) {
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
            start_personal_profile(store, sup, fetchers, id)?;
            Ok(None)
        }
        Request::Certificate { request } => {
            if enrollments.busy(request.profile_id()) {
                return Err(Error::Conflict);
            }
            let data = request.execute(store)?;
            if let Some(id) = request.activation_target() {
                if sup.state(id).is_some() {
                    sup.stop(id).await?;
                }
                if store.enabled(id)? {
                    start_personal_profile(store, sup, fetchers, id)?;
                }
            }
            Ok(Some(serde_json::json!({"certificate": data})))
        }
        Request::OwnerPolicyShow { profile_id } => {
            let policy = store.owner_policy(profile_id)?;
            Ok(Some(serde_json::to_value(policy).map_err(|_| Error::Invalid)?))
        }
        Request::OwnerPolicySetFlags {
            profile_id,
            read,
            write,
            process,
            shell,
        } => {
            let policy = store.set_owner_policy_flags(profile_id, read, write, process, shell)?;
            Ok(Some(serde_json::to_value(policy).map_err(|_| Error::Invalid)?))
        }
        Request::OwnerPolicySetRoot {
            profile_id,
            project_id,
            workspace_id,
            binding_id,
            local_root,
            organization_name,
            project_name,
            workspace_name,
        } => {
            let policy = store.set_owner_workspace_root_with_meta(
                profile_id,
                project_id,
                workspace_id,
                binding_id,
                Path::new(&local_root),
                organization_name,
                project_name,
                workspace_name,
            )?;
            Ok(Some(serde_json::to_value(policy).map_err(|_| Error::Invalid)?))
        }
        Request::OwnerPolicyRemoveRoot { profile_id, binding_id } => {
            let policy = store.remove_owner_workspace_root(profile_id, binding_id)?;
            Ok(Some(serde_json::to_value(policy).map_err(|_| Error::Invalid)?))
        }
        Request::ListServerBindings { profile_id } => {
            let tx = {
                let map = fetchers.lock().map_err(|_| Error::Transport)?;
                map.get(&profile_id).cloned()
            }
            .ok_or(Error::Transport)?;
            let (reply_tx, reply_rx) = oneshot::channel();
            tx.send(reply_tx).await.map_err(|_| Error::Transport)?;
            let bindings = tokio::time::timeout(Duration::from_secs(6), reply_rx)
                .await
                .map_err(|_| Error::Transport)?
                .map_err(|_| Error::Transport)??;
            Ok(Some(serde_json::to_value(bindings).map_err(|_| Error::Invalid)?))
        }
        _ => Err(Error::Authentication),
    }
}
