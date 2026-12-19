//! Isolated TLS WebSocket heartbeat relay. No job dispatch or production listener.
use crate::domains::{
    connections::{
        actions::{certificate_pins, open_session, session_liveness},
        dto::session::{SessionIdentity, Welcome},
    },
    devices::{
        dto::heartbeat::{
            HEARTBEAT_INTERVAL_SECS, Heartbeat, HeartbeatBody, MAX_FRAME_BYTES, OFFLINE_THRESHOLD_SECS,
            PROTOCOL_VERSION,
        },
        services::session_fence::SessionFence,
    },
};
use futures_util::{SinkExt, StreamExt, stream::FuturesUnordered};
use std::{
    io,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::{
    net::{TcpListener, TcpStream},
    time::{MissedTickBehavior, interval, timeout},
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        self, ProtocolVersion,
        pki_types::{CertificateDer, PrivateKeyDer},
    },
    server::TlsStream,
};
use tokio_tungstenite::{
    WebSocketStream, accept_hdr_async_with_config,
    tungstenite::{
        Message,
        handshake::server::{ErrorResponse, Request, Response},
        http::{HeaderValue, StatusCode},
        protocol::WebSocketConfig,
    },
};
use uuid::Uuid;

pub const SUBPROTOCOL: &str = "roxi.device.v1";
pub const MAX_CONNECTIONS: usize = 32;
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const OPS_IO_TIMEOUT: Duration = Duration::from_secs(15);
type Socket = WebSocketStream<TlsStream<TcpStream>>;
// No wire command can configure faults. The separate loopback test listener
// receives a process-local, single-job fault plan only in the QA feature build.
#[derive(Clone)]
pub enum MutationFault {
    PauseAuthorize(Arc<MutationGate>),
    PauseFailedCompletion(Arc<MutationGate>),
    LoseAuthorizeReply,
    #[cfg(all(feature = "local-mcp-oauth", feature = "qa-mutation-faults"))]
    LoseClaimReply,
    LoseCompletionReply,
    PauseOutput(Arc<MutationGate>),
    PauseStderr(Arc<MutationGate>),
    LoseOutputReply,
    StallCheck,
    StallProcessPoll,
}
#[derive(Default)]
pub struct MutationGate {
    entered: tokio::sync::Notify,
    release: tokio::sync::Notify,
}
#[cfg(feature = "qa-mutation-faults")]
impl MutationGate {
    pub async fn entered(&self) {
        self.entered.notified().await;
    }
    pub fn release(&self) {
        self.release.notify_one();
    }
}
#[derive(Default)]
pub struct MutationFaults(std::sync::Mutex<std::collections::BTreeMap<Uuid, MutationFault>>);
impl MutationFaults {
    #[cfg(feature = "qa-mutation-faults")]
    pub fn arm(&self, job: Uuid, fault: MutationFault) {
        assert!(self.0.lock().unwrap().insert(job, fault).is_none());
    }
    #[cfg(all(feature = "local-mcp-oauth", feature = "qa-mutation-faults"))]
    fn take_process(&self, command: &crate::domains::jobs::dto::managed_process::Command) -> Option<MutationFault> {
        use crate::domains::jobs::dto::managed_process::Command;
        let mut jobs = self.0.lock().ok()?;
        let job = command.job();
        let matched = matches!(
            (jobs.get(&job)?, command),
            (
                MutationFault::PauseAuthorize(_) | MutationFault::LoseAuthorizeReply,
                Command::Authorize { .. }
            ) | (MutationFault::LoseClaimReply, Command::Claim { .. })
                | (MutationFault::LoseCompletionReply, Command::Complete { .. })
                | (MutationFault::StallCheck, Command::Check { .. })
                | (MutationFault::StallProcessPoll, Command::PollControl { .. })
                | (
                    MutationFault::PauseOutput(_) | MutationFault::LoseOutputReply,
                    Command::Output { .. }
                )
                | (MutationFault::PauseStderr(_), Command::Output { stderr: true, .. })
        );
        if matched { jobs.remove(&job) } else { None }
    }

    fn take(&self, command: &crate::domains::jobs::dto::managed_mutation::Command) -> Option<MutationFault> {
        use crate::domains::jobs::dto::managed_mutation::Command;
        let mut jobs = self.0.lock().ok()?;
        let job = command.job();
        let matches = matches!(
            (jobs.get(&job)?, command),
            (
                MutationFault::PauseAuthorize(_) | MutationFault::LoseAuthorizeReply,
                Command::Authorize { .. }
            ) | (MutationFault::LoseCompletionReply, Command::Complete { .. })
                | (MutationFault::StallCheck, Command::Check { .. })
                | (MutationFault::PauseFailedCompletion(_), Command::Complete { .. })
        );
        if matches { jobs.remove(&job) } else { None }
    }
}

fn refusal(status: StatusCode) -> ErrorResponse {
    tokio_tungstenite::tungstenite::http::Response::builder()
        .status(status)
        .body(Some("Connection rejected".into()))
        .expect("static response")
}

/// Only an ephemeral loopback Testing listener may serve this transport prototype.
pub async fn serve(listener: TcpListener, tls: TlsAcceptor) -> io::Result<()> {
    serve_inner(listener, tls, false, false, false, false, None).await
}

/// Mutual TLS is mandatory here. Construct the verifier ourselves, so a caller cannot
/// accidentally supply an acceptor with optional or disabled client authentication.
#[allow(deprecated)]
pub async fn serve_mtls(
    listener: TcpListener,
    roots: rustls::RootCertStore,
    server_chain: Vec<CertificateDer<'static>>,
    server_key: PrivateKeyDer<'static>,
) -> io::Result<()> {
    serve_mtls_inner(listener, roots, server_chain, server_key, false, false, false, None).await
}

/// Explicit opt-in production operational gateway (read, mutation, and process lanes).
pub async fn serve_mtls_operational(
    listener: TcpListener,
    roots: rustls::RootCertStore,
    server_chain: Vec<CertificateDer<'static>>,
    server_key: PrivateKeyDer<'static>,
) -> io::Result<()> {
    if !(crate::config::managed_transport::production_enabled()
        && crate::config::alpha_web::production_operations_enabled())
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "production operations disabled",
        ));
    }
    #[cfg(feature = "local-mcp-oauth")]
    let process = crate::mcp::local_oauth::enabled();
    #[cfg(not(feature = "local-mcp-oauth"))]
    let process = false;
    serve_mtls_inner(listener, roots, server_chain, server_key, true, true, process, None).await
}

/// Explicit test-only unified ops listener (`roxi.device.ops.v1`).
pub async fn serve_mtls_ops_pilot(
    listener: TcpListener,
    roots: rustls::RootCertStore,
    server_chain: Vec<CertificateDer<'static>>,
    server_key: PrivateKeyDer<'static>,
) -> io::Result<()> {
    if laravel::config().app.env.as_str() != "testing" || !listener.local_addr()?.ip().is_loopback() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "ops pilot disabled"));
    }
    #[cfg(feature = "local-mcp-oauth")]
    let process = crate::mcp::local_oauth::enabled();
    #[cfg(not(feature = "local-mcp-oauth"))]
    let process = false;
    serve_mtls_inner(listener, roots, server_chain, server_key, true, true, process, None).await
}

/// Explicit test-only listener. Production does not advertise the read lane.
pub async fn serve_mtls_read_pilot(
    listener: TcpListener,
    roots: rustls::RootCertStore,
    server_chain: Vec<CertificateDer<'static>>,
    server_key: PrivateKeyDer<'static>,
) -> io::Result<()> {
    if laravel::config().app.env.as_str() != "testing" {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "read pilot disabled"));
    }
    serve_mtls_inner(listener, roots, server_chain, server_key, true, false, false, None).await
}
/// Explicit isolated mutation acceptance listener; never selected by production CLI.
pub async fn serve_mtls_mutation_pilot(
    listener: TcpListener,
    roots: rustls::RootCertStore,
    server_chain: Vec<CertificateDer<'static>>,
    server_key: PrivateKeyDer<'static>,
) -> io::Result<()> {
    if laravel::config().app.env.as_str() != "testing" {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "mutation pilot disabled",
        ));
    }
    serve_mtls_inner(listener, roots, server_chain, server_key, true, true, false, None).await
}
/// Only an explicitly configured first-party OAuth test listener can select
/// this process lane. Production continues to negotiate heartbeat only.
#[cfg(feature = "local-mcp-oauth")]
pub async fn serve_mtls_process_pilot(
    listener: TcpListener,
    roots: rustls::RootCertStore,
    server_chain: Vec<CertificateDer<'static>>,
    server_key: PrivateKeyDer<'static>,
) -> io::Result<()> {
    if !crate::mcp::local_oauth::enabled() || !listener.local_addr()?.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "process pilot disabled",
        ));
    }
    serve_mtls_inner(listener, roots, server_chain, server_key, true, false, true, None).await
}
/// Combined test-only listener for actual mixed-lane fault acceptance.
#[cfg(all(feature = "local-mcp-oauth", feature = "qa-mutation-faults"))]
pub async fn serve_mtls_process_fault_pilot(
    listener: TcpListener,
    roots: rustls::RootCertStore,
    server_chain: Vec<CertificateDer<'static>>,
    server_key: PrivateKeyDer<'static>,
    faults: Arc<MutationFaults>,
) -> io::Result<()> {
    if !crate::mcp::local_oauth::enabled() || !listener.local_addr()?.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "process fault pilot disabled",
        ));
    }
    serve_mtls_inner(
        listener,
        roots,
        server_chain,
        server_key,
        true,
        true,
        true,
        Some(faults),
    )
    .await
}
// Only the explicitly selected QA listener can switch the job connection.
#[cfg(feature = "qa-restricted-runtime")]
tokio::task_local! { static RESTRICTED_JOBS: (); }

#[cfg(feature = "qa-restricted-runtime")]
pub async fn serve_restricted_qa(
    listener: TcpListener,
    roots: rustls::RootCertStore,
    server_chain: Vec<CertificateDer<'static>>,
    server_key: PrivateKeyDer<'static>,
    faults: Arc<MutationFaults>,
) -> io::Result<()> {
    use laravel::db;
    let refused = || io::Error::new(io::ErrorKind::PermissionDenied, "restricted QA identity required");
    if !crate::mcp::local_oauth::enabled() || !listener.local_addr()?.ip().is_loopback() {
        return Err(refused());
    }
    for (name, role) in [
        ("qa_gateway", "roxi_qa_gateway"),
        ("qa_jobs", "roxi_operational_transport"),
    ] {
        let connection = db::connection(name).map_err(|_| refused())?;
        let valid = db::query!(connection, "SELECT current_user={role} AND current_database()='roxi_remote_commander_operational_qa' AND inet_server_port()=55440 AND NOT EXISTS(SELECT 1 FROM pg_roles WHERE rolname=current_user AND (rolsuper OR rolcreaterole OR rolcreatedb OR rolbypassrls))")
            .scalar::<bool>().await.map_err(|_| refused())?.unwrap_or(false);
        if !valid {
            return Err(refused());
        }
    }
    db::using_connection(
        "qa_gateway",
        RESTRICTED_JOBS.scope(
            (),
            serve_mtls_process_fault_pilot(listener, roots, server_chain, server_key, faults),
        ),
    )
    .await
}

#[cfg(feature = "qa-restricted-runtime")]
tokio::task_local! { static AUTHORITY_CLIENT: crate::domains::jobs::services::authority::Client; }

#[cfg(feature = "qa-restricted-runtime")]
pub async fn serve_restricted_ipc_qa(
    listener: TcpListener,
    roots: rustls::RootCertStore,
    server_chain: Vec<CertificateDer<'static>>,
    server_key: PrivateKeyDer<'static>,
    client: crate::domains::jobs::services::authority::Client,
) -> io::Result<()> {
    use laravel::db;
    let refused = || io::Error::new(io::ErrorKind::PermissionDenied, "restricted IPC identity required");
    if !crate::mcp::local_oauth::enabled() || !listener.local_addr()?.ip().is_loopback() {
        return Err(refused());
    }
    let valid=db::query!("SELECT current_user='roxi_qa_gateway' AND current_database()='roxi_remote_commander_operational_qa' AND inet_server_port()=55440 AND NOT EXISTS(SELECT 1 FROM pg_roles WHERE rolname=current_user AND (rolsuper OR rolcreaterole OR rolcreatedb OR rolbypassrls))").scalar::<bool>().await.map_err(|_|refused())?;
    if valid != Some(true) {
        return Err(refused());
    }
    AUTHORITY_CLIENT
        .scope(
            client,
            serve_mtls_process_fault_pilot(
                listener,
                roots,
                server_chain,
                server_key,
                Arc::new(MutationFaults::default()),
            ),
        )
        .await
}

async fn job_database<F: std::future::Future>(future: F) -> F::Output {
    #[cfg(feature = "qa-restricted-runtime")]
    if RESTRICTED_JOBS.try_with(|_| ()).is_ok() {
        return laravel::db::using_connection("qa_jobs", future).await;
    }
    future.await
}

#[cfg(feature = "qa-mutation-faults")]
pub async fn serve_mtls_mutation_fault_pilot(
    listener: TcpListener,
    roots: rustls::RootCertStore,
    server_chain: Vec<CertificateDer<'static>>,
    server_key: PrivateKeyDer<'static>,
    faults: Arc<MutationFaults>,
) -> io::Result<()> {
    if laravel::config().app.env.as_str() != "testing" || !listener.local_addr()?.ip().is_loopback() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "fault pilot disabled"));
    }
    serve_mtls_inner(
        listener,
        roots,
        server_chain,
        server_key,
        true,
        true,
        false,
        Some(faults),
    )
    .await
}
#[allow(deprecated)]
async fn serve_mtls_inner(
    listener: TcpListener,
    roots: rustls::RootCertStore,
    server_chain: Vec<CertificateDer<'static>>,
    server_key: PrivateKeyDer<'static>,
    read_pilot: bool,
    mutation_pilot: bool,
    process_pilot: bool,
    faults: Option<Arc<MutationFaults>>,
) -> io::Result<()> {
    let invalid = |_| io::Error::new(io::ErrorKind::InvalidInput, "invalid mTLS configuration");
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider.clone())
        .build()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid client CA"))?;
    let mut config = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(invalid)?
        .with_client_cert_verifier(verifier)
        .with_single_cert(server_chain, server_key)
        .map_err(invalid)?;
    config.send_tls13_tickets = 0;
    config.max_early_data_size = 0;
    serve_inner(
        listener,
        TlsAcceptor::from(Arc::new(config)),
        true,
        read_pilot,
        mutation_pilot,
        process_pilot,
        faults,
    )
    .await
}

async fn serve_inner(
    listener: TcpListener,
    tls: TlsAcceptor,
    require_certificate: bool,
    read_pilot: bool,
    mutation_pilot: bool,
    process_pilot: bool,
    faults: Option<Arc<MutationFaults>>,
) -> io::Result<()> {
    if !(laravel::config().app.env.as_str() == "testing"
        || (require_certificate && crate::config::managed_transport::production_enabled()))
        || !listener.local_addr()?.ip().is_loopback()
    {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "transport not enabled or not loopback",
        ));
    }
    let mut connections = FuturesUnordered::new();
    loop {
        tokio::select! {
         accepted=listener.accept(), if connections.len()<MAX_CONNECTIONS=>{
          let (stream,peer)=accepted?;
          if peer.ip().is_loopback(){connections.push(handle_connection(stream,tls.clone(),require_certificate,read_pilot,mutation_pilot,process_pilot,faults.clone()));}
         },
         _=connections.next(), if !connections.is_empty()=>{},
        }
    }
}
async fn handle_connection(
    stream: TcpStream,
    tls: TlsAcceptor,
    require_certificate: bool,
    read_pilot: bool,
    mutation_pilot: bool,
    process_pilot: bool,
    faults: Option<Arc<MutationFaults>>,
) {
    let Ok(Ok(stream)) = timeout(IO_TIMEOUT, tls.accept(stream)).await else {
        return;
    };
    if stream.get_ref().1.protocol_version() != Some(ProtocolVersion::TLSv1_3) {
        return;
    }
    let certificate = stream.get_ref().1.peer_certificates().and_then(|chain| chain.first());
    let fingerprint = match (require_certificate, certificate) {
        (true, Some(leaf)) => match certificate_pins::fingerprint(leaf.as_ref()) {
            Ok(fp) => Some(fp),
            Err(_) => return,
        },
        (false, None) => None,
        // Never silently downgrade a certificate-bearing connection to bearer-only.
        _ => return,
    };
    let mut token = None;
    let mut negotiated_read = false;
    let mut negotiated_mutation = false;
    let mut negotiated_process = false;
    let mut negotiated_ops = false;
    let ws_max_frame = if read_pilot && mutation_pilot {
        crate::domains::jobs::dto::managed_ops::OPS_MAX_FRAME_BYTES
    } else {
        MAX_FRAME_BYTES
    };
    let config = WebSocketConfig::default()
        .read_buffer_size(4096)
        .write_buffer_size(4096)
        .max_write_buffer_size(ws_max_frame + 8192)
        .max_message_size(Some(ws_max_frame))
        .max_frame_size(Some(ws_max_frame));
    let handshake = accept_hdr_async_with_config(
        stream,
        |req: &Request, mut resp: Response| {
            if req.uri().path_and_query().map(|p| p.as_str()) != Some("/agent/v1/connect")
                || req.headers().contains_key("origin")
            {
                return Err(refusal(StatusCode::FORBIDDEN));
            }
            let protocol = req
                .headers()
                .get("sec-websocket-protocol")
                .and_then(|v| v.to_str().ok());
            negotiated_read = read_pilot && fingerprint.is_some() && protocol == Some("roxi.device.read.v1");
            negotiated_mutation =
                mutation_pilot && fingerprint.is_some() && protocol == Some("roxi.device.mutation.v1");
            negotiated_process = process_pilot && fingerprint.is_some() && protocol == Some("roxi.device.process.v1");
            negotiated_ops = read_pilot
                && mutation_pilot
                && fingerprint.is_some()
                && protocol == Some(crate::domains::jobs::dto::managed_ops::OPS_SUBPROTOCOL);
            if protocol != Some(SUBPROTOCOL)
                && !negotiated_read
                && !negotiated_mutation
                && !negotiated_process
                && !negotiated_ops
            {
                return Err(refusal(StatusCode::BAD_REQUEST));
            }
            let Some(value) = req
                .headers()
                .get("authorization")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.strip_prefix("Bearer "))
            else {
                return Err(refusal(StatusCode::UNAUTHORIZED));
            };
            if value.len() != 64
                || !value.bytes().all(|b| b.is_ascii_hexdigit())
                || req.headers().get_all("authorization").iter().count() != 1
            {
                return Err(refusal(StatusCode::UNAUTHORIZED));
            }
            token = Some(value.to_owned());
            resp.headers_mut().insert(
                "sec-websocket-protocol",
                HeaderValue::from_static(if negotiated_ops {
                    crate::domains::jobs::dto::managed_ops::OPS_SUBPROTOCOL
                } else if negotiated_process {
                    "roxi.device.process.v1"
                } else if negotiated_mutation {
                    "roxi.device.mutation.v1"
                } else if negotiated_read {
                    "roxi.device.read.v1"
                } else {
                    SUBPROTOCOL
                }),
            );
            Ok(resp)
        },
        Some(config),
    );
    let Ok(Ok(mut socket)) = timeout(IO_TIMEOUT, handshake).await else {
        return;
    };
    let Some(token) = token.take() else { return };
    // The upgrade may succeed, but no application message is accepted until DB authentication.
    let auth = async {
        match fingerprint.as_deref() {
            Some(fp) => open_session::execute_mtls(&token, fp).await,
            None => open_session::execute(&token).await,
        }
    };
    let auth_result = timeout(IO_TIMEOUT, auth).await;
    #[cfg(feature = "qa-restricted-runtime")]
    if RESTRICTED_JOBS.try_with(|_| ()).is_ok() {
        if let Ok(Err(ref error)) = auth_result {
            eprintln!("QA gateway auth rejected: {error:#}");
        }
    }
    let Ok(Ok(session)) = auth_result else {
        let _ = timeout(IO_TIMEOUT, socket.close(None)).await;
        return;
    };
    drop(token);
    tracing::info!(target:"roxi::connection",device_id=%session.device_id,session_id=%session.session_id,generation=session.generation,"device_session_opened");
    let reason = run_session(
        &mut socket,
        &session,
        if negotiated_read { fingerprint.as_deref() } else { None },
        if negotiated_mutation {
            fingerprint.as_deref()
        } else {
            None
        },
        if negotiated_process {
            fingerprint.as_deref()
        } else {
            None
        },
        if negotiated_ops { fingerprint.as_deref() } else { None },
        process_pilot,
        faults,
    )
    .await;
    let _ = timeout(IO_TIMEOUT, session_liveness::close(&session, reason)).await;
    let _ = timeout(IO_TIMEOUT, socket.close(None)).await;
    tracing::info!(target:"roxi::connection",device_id=%session.device_id,session_id=%session.session_id,reason,"device_session_closed");
}
async fn run_session(
    socket: &mut Socket,
    s: &SessionIdentity,
    read_peer: Option<&str>,
    mutation_peer: Option<&str>,
    _process_peer: Option<&str>,
    ops_peer: Option<&str>,
    _ops_process: bool,
    faults: Option<Arc<MutationFaults>>,
) -> &'static str {
    let Ok(session_id) = Uuid::parse_str(&s.session_id) else {
        return "protocol_error";
    };
    let Ok(generation) = u64::try_from(s.generation) else {
        return "protocol_error";
    };
    let Ok(mut fence) = SessionFence::new(session_id, generation, Instant::now()) else {
        return "protocol_error";
    };
    let welcome = Welcome {
        version: PROTOCOL_VERSION,
        session_id: s.session_id.clone(),
        generation: s.generation,
        heartbeat_interval_secs: HEARTBEAT_INTERVAL_SECS,
        offline_threshold_secs: OFFLINE_THRESHOLD_SECS,
        remote_execution_enabled: false,
    };
    let Ok(welcome) = serde_json::to_string(&welcome) else {
        return "protocol_error";
    };
    if !matches!(
        timeout(IO_TIMEOUT, socket.send(Message::Text(welcome.into()))).await,
        Ok(Ok(()))
    ) {
        return "transport_error";
    }
    let mut check = interval(Duration::from_secs(2));
    check.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let mut window = Instant::now();
    let mut messages = 0u32;
    let mut read_sequence = 0u64;
    loop {
        tokio::select! {
         biased;
         _=check.tick()=>{
          if !fence.is_online(Instant::now()){return "timeout";}
          if !matches!(timeout(IO_TIMEOUT,session_liveness::is_current(s)).await,Ok(Ok(true))){return "authorization_lost";}
         },
         incoming=socket.next()=>{
          if window.elapsed()>=Duration::from_secs(1){window=Instant::now();messages=0;}
          messages+=1;if messages>10{return "protocol_error";}
          match incoming {
           Some(Ok(Message::Text(text)))=>{
            if !fence.is_online(Instant::now()){return "timeout";}
            if ops_peer.is_none() && text.len()>MAX_FRAME_BYTES {return "protocol_error";}
            if let Some(peer)=ops_peer {
                use crate::domains::jobs::dto::managed_ops::{Command as OpsCommand, OPS_MAX_FRAME_BYTES, Outcome as OpsOutcome, Reply as OpsReply, Request as OpsRequest};
                if let Ok(req)=serde_json::from_str::<OpsRequest>(&text) {
                    if req.session_id!=session_id || req.generation!=generation || req.request_id.is_nil()
                        || read_sequence.checked_add(1)!=Some(req.sequence) || fence.last_sequence()==0 {
                        return "protocol_error";
                    }
                    read_sequence=req.sequence;
                    let ops_result=match req.ops {
                        OpsCommand::ListPending=>{
                            match timeout(OPS_IO_TIMEOUT,job_database(crate::domains::jobs::actions::list_pending_device::execute(s,peer))).await {
                                Ok(Ok(jobs))=>OpsOutcome::Pending(jobs),
                                Ok(Err(_))=>OpsOutcome::Rejected,
                                Err(_)=>return "transport_error",
                            }
                        }
                        OpsCommand::ListBindings=>{
                            match timeout(OPS_IO_TIMEOUT,job_database(crate::domains::jobs::actions::list_device_bindings::execute(s,peer))).await {
                                Ok(Ok(bindings))=>OpsOutcome::Bindings(bindings),
                                Ok(Err(_))=>OpsOutcome::Rejected,
                                Err(_)=>return "transport_error",
                            }
                        }
                        OpsCommand::Read(cmd)=>match timeout(OPS_IO_TIMEOUT,dispatch_read(s,peer,req.request_id,cmd)).await {
                            Ok(Ok(out))=>OpsOutcome::Read(out),
                            Ok(Err(_))|Err(_)=>return "transport_error",
                        },
                        OpsCommand::Mutation(cmd)=>match timeout(OPS_IO_TIMEOUT,dispatch_mutation(s,peer,req.request_id,cmd)).await {
                            Ok(Ok(out))=>OpsOutcome::Mutation(out),
                            Ok(Err(_))|Err(_)=>return "transport_error",
                        },
                        OpsCommand::Process(_cmd)=>{
                            #[cfg(feature="local-mcp-oauth")]
                            if _ops_process {
                                match timeout(OPS_IO_TIMEOUT,dispatch_process(s,peer,req.request_id,_cmd)).await {
                                    Ok(Ok(out))=>OpsOutcome::Process(out),
                                    Ok(Err(_))|Err(_)=>return "transport_error",
                                }
                            } else {
                                OpsOutcome::Rejected
                            }
                            #[cfg(not(feature="local-mcp-oauth"))]
                            {
                                OpsOutcome::Rejected
                            }
                        }
                    };
                    let reply=OpsReply{session_id,generation,sequence:read_sequence,request_id:req.request_id,ops_result};
                    let Ok(reply)=serde_json::to_string(&reply) else{return "protocol_error"};
                    if reply.len()>OPS_MAX_FRAME_BYTES || !matches!(timeout(OPS_IO_TIMEOUT,socket.send(Message::Text(reply.into()))).await,Ok(Ok(()))){return "transport_error";}
                    continue;
                }
                if text.len()>MAX_FRAME_BYTES {return "protocol_error";}
            }
            #[cfg(feature="local-mcp-oauth")]
            if let Some(peer)=_process_peer {
                use crate::domains::jobs::dto::managed_process::{Request,Reply};
                if let Ok(req)=serde_json::from_str::<Request>(&text) {
                    if req.session_id!=session_id || req.generation!=generation || req.request_id.is_nil()
                        || read_sequence.checked_add(1)!=Some(req.sequence) || fence.last_sequence()==0 {
                        return "protocol_error";
                    }
                    read_sequence=req.sequence;
                    #[cfg(feature="qa-mutation-faults")]
                    let fault=faults.as_ref().and_then(|f|f.take_process(&req.command));
                    #[cfg(feature="qa-mutation-faults")]
                    match &fault{
                        Some(MutationFault::PauseAuthorize(gate))=>{
                            gate.entered.notify_one();
                            if timeout(Duration::from_secs(4),gate.release.notified()).await.is_err(){return "transport_error";}
                        },
                        Some(MutationFault::StallCheck|MutationFault::StallProcessPoll)=>{tokio::time::sleep(Duration::from_secs(3)).await;},
                        _=>{}
                    }
                    let result=match timeout(IO_TIMEOUT,dispatch_process(s,peer,req.request_id,req.command)).await{
                        Ok(Ok(outcome))=>outcome,
                        Ok(Err(_))|Err(_)=>return "transport_error",
                    };
                    #[cfg(feature="qa-mutation-faults")]
                    if let (Some(MutationFault::PauseOutput(gate)|MutationFault::PauseStderr(gate)),Outcome::OutputAccepted{..})=(&fault,&result){
                        gate.entered.notify_one();
                        if timeout(Duration::from_secs(4),gate.release.notified()).await.is_err(){return "transport_error";}
                    }
                    #[cfg(feature="qa-mutation-faults")]
                    if matches!((&fault,&result),
                        (Some(MutationFault::LoseClaimReply),Outcome::Lease(_))
                        |(Some(MutationFault::LoseAuthorizeReply),Outcome::Authorized)
                        |(Some(MutationFault::LoseOutputReply),Outcome::OutputAccepted{..})
                        |(Some(MutationFault::LoseCompletionReply),Outcome::Completion(_))){
                        return "transport_error";
                    }
                    let reply=Reply{session_id,generation,sequence:read_sequence,request_id:req.request_id,result};
                    let Ok(reply)=serde_json::to_string(&reply) else{return "protocol_error"};
                    if reply.len()>MAX_FRAME_BYTES || !matches!(timeout(IO_TIMEOUT,socket.send(Message::Text(reply.into()))).await,Ok(Ok(()))){return "transport_error";}
                    continue;
                }
            }
            if let Some(peer)=mutation_peer {
                use crate::domains::jobs::dto::managed_mutation::{Request,Reply,Outcome};
                if let Ok(req)=serde_json::from_str::<Request>(&text) {
                    if req.session_id!=session_id || req.generation!=generation || req.request_id.is_nil()
                        || read_sequence.checked_add(1)!=Some(req.sequence) || fence.last_sequence()==0 {
                        return "protocol_error";
                    }
                    read_sequence=req.sequence;
                    let fault=faults.as_ref().and_then(|f|f.take(&req.command));
                    match &fault{
                        Some(MutationFault::PauseAuthorize(gate)|MutationFault::PauseFailedCompletion(gate))=>{
                            gate.entered.notify_one();
                            if timeout(Duration::from_secs(4),gate.release.notified()).await.is_err(){return "transport_error";}
                        },
                        Some(MutationFault::StallCheck)=>{tokio::time::sleep(Duration::from_secs(3)).await;},
                        _=>{}
                    }
                    let result=match timeout(IO_TIMEOUT,dispatch_mutation(s,peer,req.request_id,req.command)).await {
                        Ok(Ok(outcome))=>outcome,
                        Ok(Err(_))|Err(_)=>return "transport_error",
                    };
                    if matches!((&fault,&result),
                        (Some(MutationFault::LoseAuthorizeReply),Outcome::Authorized)
                        |(Some(MutationFault::LoseCompletionReply|MutationFault::PauseFailedCompletion(_)),Outcome::Completion(_))){
                        return "transport_error";
                    }
                    let reply=Reply{session_id,generation,sequence:read_sequence,request_id:req.request_id,result};
                    let Ok(reply)=serde_json::to_string(&reply) else{return "protocol_error"};
                    if reply.len()>MAX_FRAME_BYTES || !matches!(timeout(IO_TIMEOUT,socket.send(Message::Text(reply.into()))).await,Ok(Ok(()))){return "transport_error";}
                    continue;
                }
            }
            if let Some(peer)=read_peer {
                use crate::domains::jobs::dto::managed_read::{Request,Reply};
                if let Ok(req)=serde_json::from_str::<Request>(&text) {
                    if req.session_id!=session_id || req.generation!=generation || req.request_id.is_nil()
                        || read_sequence.checked_add(1)!=Some(req.sequence) || fence.last_sequence()==0 {
                        return "protocol_error";
                    }
                    read_sequence=req.sequence;
                    let result=match timeout(IO_TIMEOUT,dispatch_read(s,peer,req.request_id,req.command)).await {
                        Ok(Ok(outcome))=>outcome,
                        Ok(Err(_))|Err(_)=>return "transport_error",
                    };
                    let reply=Reply{session_id,generation,sequence:read_sequence,request_id:req.request_id,result};
                    let Ok(reply)=serde_json::to_string(&reply) else{return "protocol_error"};
                    if reply.len()>MAX_FRAME_BYTES || !matches!(timeout(IO_TIMEOUT,socket.send(Message::Text(reply.into()))).await,Ok(Ok(()))){return "transport_error";}
                    continue;
                }
            }
            let Ok(mut frame)=serde_json::from_str::<Heartbeat>(&text) else{return "protocol_error"};
            if fence.accept(frame,generation,Instant::now()).is_err(){return "protocol_error";}
            let Ok(sequence)=i64::try_from(frame.sequence) else{return "protocol_error"};
            if !matches!(timeout(IO_TIMEOUT,session_liveness::heartbeat(s,sequence)).await,Ok(Ok(()))){return "authorization_lost";}
            frame.body=HeartbeatBody::HeartbeatAck;
            let Ok(reply)=serde_json::to_string(&frame) else{return "protocol_error"};
            if !matches!(timeout(IO_TIMEOUT,socket.send(Message::Text(reply.into()))).await,Ok(Ok(()))){return "transport_error";}
           },
           Some(Ok(Message::Ping(_)))=>{if !matches!(timeout(IO_TIMEOUT,socket.flush()).await,Ok(Ok(()))){return "transport_error";}},
           Some(Ok(Message::Pong(_)))=>{},
           Some(Ok(Message::Close(_)))|None=>return "disconnected",
           Some(Ok(_))=>return "protocol_error",
           Some(Err(_))=>return "transport_error",
          }
         }
        }
    }
}

#[cfg(feature = "local-mcp-oauth")]
async fn dispatch_process(
    s: &SessionIdentity,
    peer: &str,
    _request_id: Uuid,
    command: crate::domains::jobs::dto::managed_process::Command,
) -> io::Result<crate::domains::jobs::dto::managed_process::Outcome> {
    use crate::domains::jobs::dto::managed_process::Outcome;
    #[cfg(feature = "qa-restricted-runtime")]
    if let Ok(client) = AUTHORITY_CLIENT.try_with(Clone::clone) {
        use crate::domains::jobs::dto::authority as wire;
        let scope = wire::Scope::from_session(s, peer)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid authority scope"))?;
        return match client
            .call(wire::Request {
                version: wire::VERSION,
                request_id: _request_id,
                scope,
                command: wire::Command::Process(command),
            })
            .await?
        {
            wire::Outcome::Process(outcome) => Ok(outcome),
            _ => Err(io::Error::new(io::ErrorKind::InvalidData, "wrong authority lane")),
        };
    }
    match job_database(crate::domains::jobs::actions::managed_process::execute(
        s, peer, command,
    ))
    .await
    {
        Ok(outcome) => Ok(outcome),
        Err(error) => {
            #[cfg(feature = "qa-restricted-runtime")]
            if RESTRICTED_JOBS.try_with(|_| ()).is_ok() {
                eprintln!("Restricted QA job rejected: {error:#}");
            }
            let _ = error;
            Ok(Outcome::Rejected)
        }
    }
}

async fn dispatch_mutation(
    s: &SessionIdentity,
    peer: &str,
    _request_id: Uuid,
    command: crate::domains::jobs::dto::managed_mutation::Command,
) -> io::Result<crate::domains::jobs::dto::managed_mutation::Outcome> {
    use crate::domains::jobs::dto::managed_mutation::Outcome;
    #[cfg(feature = "qa-restricted-runtime")]
    if let Ok(client) = AUTHORITY_CLIENT.try_with(Clone::clone) {
        use crate::domains::jobs::dto::authority as wire;
        let scope = wire::Scope::from_session(s, peer)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid authority scope"))?;
        return match client
            .call(wire::Request {
                version: wire::VERSION,
                request_id: _request_id,
                scope,
                command: wire::Command::Mutation(command),
            })
            .await?
        {
            wire::Outcome::Mutation(outcome) => Ok(outcome),
            _ => Err(io::Error::new(io::ErrorKind::InvalidData, "wrong authority lane")),
        };
    }
    match job_database(crate::domains::jobs::actions::managed_mutation::execute(
        s, peer, command,
    ))
    .await
    {
        Ok(outcome) => Ok(outcome),
        Err(error) => {
            #[cfg(feature = "qa-restricted-runtime")]
            if RESTRICTED_JOBS.try_with(|_| ()).is_ok() {
                eprintln!("Restricted QA job rejected: {error:#}");
            }
            let _ = error;
            Ok(Outcome::Rejected)
        }
    }
}

async fn dispatch_read(
    s: &SessionIdentity,
    peer: &str,
    _request_id: Uuid,
    command: crate::domains::jobs::dto::managed_read::Command,
) -> io::Result<crate::domains::jobs::dto::managed_read::Outcome> {
    use crate::domains::jobs::dto::managed_read::Outcome;
    #[cfg(feature = "qa-restricted-runtime")]
    if let Ok(client) = AUTHORITY_CLIENT.try_with(Clone::clone) {
        use crate::domains::jobs::dto::authority as wire;
        let scope = wire::Scope::from_session(s, peer)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "invalid authority scope"))?;
        return match client
            .call(wire::Request {
                version: wire::VERSION,
                request_id: _request_id,
                scope,
                command: wire::Command::Read(command),
            })
            .await?
        {
            wire::Outcome::Read(outcome) => Ok(outcome),
            _ => Err(io::Error::new(io::ErrorKind::InvalidData, "wrong authority lane")),
        };
    }
    match job_database(crate::domains::jobs::actions::managed_read::execute(s, peer, command)).await {
        Ok(outcome) => Ok(outcome),
        Err(error) => {
            #[cfg(feature = "qa-restricted-runtime")]
            if RESTRICTED_JOBS.try_with(|_| ()).is_ok() {
                eprintln!("Restricted QA job rejected: {error:#}");
            }
            let _ = error;
            Ok(Outcome::Rejected)
        }
    }
}
