//! One authenticated, bounded request per local TLS connection. No automatic retry.
use crate::domains::jobs::{
    actions,
    dto::authority::{self, Command, Outcome, Reply, Request},
};
use futures_util::{StreamExt, stream::FuturesUnordered};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    future::Future,
    io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    time::timeout,
};
use tokio_rustls::{
    TlsAcceptor, TlsConnector,
    rustls::{
        self,
        pki_types::{CertificateDer, PrivateKeyDer, ServerName},
    },
};

const ALPN: &[u8] = b"roxi.job-authority.v1";
const SERVER_NAME: &str = "roxi-job-authority.qa.invalid";
const SERVER_DEADLINE: Duration = Duration::from_secs(4);
const CLIENT_DEADLINE: Duration = Duration::from_secs(5);
pub const MAX_CONNECTIONS: usize = 16;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid authority frame")
}
fn denied() -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, "authority peer identity rejected")
}
fn elapsed() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "authority outcome uncertain")
}

async fn read_frame<T: DeserializeOwned>(stream: &mut (impl AsyncRead + Unpin)) -> io::Result<T> {
    let len = stream.read_u32().await? as usize;
    if len == 0 || len > authority::MAX_BYTES {
        return Err(invalid());
    }
    let mut bytes = vec![0; len];
    stream.read_exact(&mut bytes).await?;
    serde_json::from_slice(&bytes).map_err(|_| invalid())
}

async fn write_frame<T: Serialize>(stream: &mut (impl AsyncWrite + Unpin), message: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec(message).map_err(|_| invalid())?;
    if bytes.is_empty() || bytes.len() > authority::MAX_BYTES {
        return Err(invalid());
    }
    stream.write_u32(bytes.len() as u32).await?;
    stream.write_all(&bytes).await?;
    stream.flush().await
}

pub struct Identity {
    pub trust: CertificateDer<'static>,
    pub certificate: CertificateDer<'static>,
    pub key: PrivateKeyDer<'static>,
    pub peer: CertificateDer<'static>,
}

fn roots(cert: CertificateDer<'static>) -> io::Result<rustls::RootCertStore> {
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert).map_err(|_| denied())?;
    Ok(roots)
}

#[derive(Clone)]
pub struct Client {
    socket: PathBuf,
    connector: TlsConnector,
    peer: CertificateDer<'static>,
}

impl Client {
    pub fn new(socket: &Path, identity: Identity) -> io::Result<Self> {
        let mut tls = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|_| denied())?
            .with_root_certificates(roots(identity.trust)?)
            .with_client_auth_cert(vec![identity.certificate], identity.key)
            .map_err(|_| denied())?;
        tls.alpn_protocols = vec![ALPN.to_vec()];
        Ok(Self {
            socket: socket.into(),
            connector: TlsConnector::from(Arc::new(tls)),
            peer: identity.peer,
        })
    }

    pub async fn call(&self, request: Request) -> io::Result<Outcome> {
        if !request.valid() {
            return Err(invalid());
        }
        let expected = match &request.command {
            Command::Read(_) => 0,
            Command::Mutation(_) => 1,
            Command::Process(_) => 2,
        };
        timeout(CLIENT_DEADLINE, async {
            let socket = UnixStream::connect(&self.socket).await?;
            let mut stream = self
                .connector
                .connect(ServerName::try_from(SERVER_NAME).map_err(|_| denied())?, socket)
                .await?;
            let session = stream.get_ref().1;
            if session.alpn_protocol() != Some(ALPN)
                || session.peer_certificates().and_then(|c| c.first()) != Some(&self.peer)
            {
                return Err(denied());
            }
            write_frame(&mut stream, &request).await?;
            let reply: Reply = read_frame(&mut stream).await?;
            let actual = match &reply.outcome {
                Outcome::Read(_) => 0,
                Outcome::Mutation(_) => 1,
                Outcome::Process(_) => 2,
            };
            if reply.version != authority::VERSION || reply.request_id != request.request_id || actual != expected {
                return Err(invalid());
            }
            Ok(reply.outcome)
        })
        .await
        .map_err(|_| elapsed())?
    }
}

pub struct Server {
    acceptor: TlsAcceptor,
    peer: CertificateDer<'static>,
}
impl Server {
    pub fn new(identity: Identity) -> io::Result<Self> {
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
            Arc::new(roots(identity.trust)?),
            provider.clone(),
        )
        .build()
        .map_err(|_| denied())?;
        let mut tls = rustls::ServerConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .map_err(|_| denied())?
            .with_client_cert_verifier(verifier)
            .with_single_cert(vec![identity.certificate], identity.key)
            .map_err(|_| denied())?;
        tls.alpn_protocols = vec![ALPN.to_vec()];
        Ok(Self {
            acceptor: TlsAcceptor::from(Arc::new(tls)),
            peer: identity.peer,
        })
    }

    pub async fn serve(&self, listener: UnixListener) -> io::Result<()> {
        if !crate::mcp::local_oauth::enabled() {
            return Err(denied());
        }
        let valid=laravel::db::query!("SELECT current_user='roxi_operational_transport' AND current_database()='roxi_remote_commander_operational_qa' AND inet_server_port()=55440 AND NOT EXISTS(SELECT 1 FROM pg_roles WHERE rolname=current_user AND (rolsuper OR rolcreaterole OR rolcreatedb OR rolbypassrls))").scalar::<bool>().await.map_err(|_|denied())?;
        if valid != Some(true) {
            return Err(denied());
        }
        self.serve_with(listener, execute).await
    }

    async fn serve_with<F, Fut>(&self, listener: UnixListener, handler: F) -> io::Result<()>
    where
        F: Fn(Request) -> Fut,
        Fut: Future<Output = io::Result<Outcome>>,
    {
        let mut connections = FuturesUnordered::new();
        loop {
            tokio::select! {
                accepted = listener.accept(), if connections.len() < MAX_CONNECTIONS => {
                    let (socket, _) = accepted?;
                    connections.push(self.handle(socket, &handler));
                }
                _ = connections.next(), if !connections.is_empty() => {}
            }
        }
    }

    async fn handle<F, Fut>(&self, socket: UnixStream, handler: &F)
    where
        F: Fn(Request) -> Fut,
        Fut: Future<Output = io::Result<Outcome>>,
    {
        let _ = timeout(SERVER_DEADLINE, async {
            let mut stream = self.acceptor.accept(socket).await?;
            let session = stream.get_ref().1;
            if session.alpn_protocol() != Some(ALPN)
                || session.peer_certificates().and_then(|c| c.first()) != Some(&self.peer)
            {
                return Err(denied());
            }
            let request: Request = read_frame(&mut stream).await?;
            if !request.valid() {
                return Err(invalid());
            }
            let request_id = request.request_id;
            let outcome = handler(request).await?;
            write_frame(
                &mut stream,
                &Reply {
                    version: authority::VERSION,
                    request_id,
                    outcome,
                },
            )
            .await?;
            stream.shutdown().await
        })
        .await;
    }
}

// Only the explicitly selected disposable Authority container can arm
// this one-shot, job-bound fault. No wire request can choose a fault.
#[cfg(feature = "qa-restricted-runtime")]
pub(crate) fn qa_pause_at_crash_boundary(phase: &str, job: &str) {
    if std::env::var("ROXI_QA_IPC_FAULTS").as_deref() != Ok("1")
        || std::env::var("ROXI_QA_SERVICE_ROLE").as_deref() != Ok("roxi_operational_transport")
    {
        return;
    }
    let dir = Path::new("/links/authority");
    let arm = dir.join("fault-arm");
    let expected = format!("{phase}:{job}");
    if std::fs::read_to_string(&arm).ok().as_deref() != Some(expected.as_str()) {
        return;
    }
    if std::fs::remove_file(&arm).is_err() {
        return;
    }
    let marker = dir.join("fault-hit.tmp");
    std::fs::write(&marker, &expected).expect("record disposable authority fault");
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&marker, std::fs::Permissions::from_mode(0o644))
        .expect("make QA evidence readable to fixture owner");
    std::fs::rename(marker, dir.join("fault-hit")).expect("publish QA fault boundary");
    // Deliberately hold this exact transaction/reply boundary until the
    // external fixture SIGKILLs the container. A bounded blocking wait
    // prevents the async handler deadline from unwinding this transaction.
    std::thread::sleep(Duration::from_secs(12));
    panic!("QA boundary was not killed by the fixture");
}

async fn execute(request: Request) -> io::Result<Outcome> {
    // All authority checks and durable transitions remain inside the existing
    // domain transaction. A lost/error reply is not a definitive rejection.
    let session = request.scope.session();
    let peer = &request.scope.certificate_fingerprint;
    macro_rules! run {
        ($action:ident, $lane:ident, $command:expr, $rejected:path) => {
            match actions::$action::execute(&session, peer, $command).await {
                Ok(outcome) => Ok(Outcome::$lane(outcome)),
                Err(error) if error.status().is_client_error() => Ok(Outcome::$lane($rejected)),
                Err(_) => Err(io::Error::other("authority action failed")),
            }
        };
    }
    use crate::domains::jobs::dto::{managed_mutation, managed_process, managed_read};
    match request.command {
        Command::Read(c) => {
            #[cfg(feature = "qa-restricted-runtime")]
            let job = c.job().to_string();
            let result = run!(managed_read, Read, c, managed_read::Outcome::Rejected);
            #[cfg(feature = "qa-restricted-runtime")]
            match &result {
                Ok(Outcome::Read(managed_read::Outcome::Lease(_))) => {
                    qa_pause_at_crash_boundary("read_claim_committed", &job)
                }
                Ok(Outcome::Read(managed_read::Outcome::Completion(c))) if c.state == "succeeded" && !c.duplicate => {
                    qa_pause_at_crash_boundary("read_completion_committed", &job)
                }
                _ => {}
            }
            result
        }
        Command::Mutation(c) => {
            #[cfg(feature = "qa-restricted-runtime")]
            let job = c.job().to_string();
            let result = run!(managed_mutation, Mutation, c, managed_mutation::Outcome::Rejected);
            #[cfg(feature = "qa-restricted-runtime")]
            match &result {
                Ok(Outcome::Mutation(managed_mutation::Outcome::Lease(_))) => {
                    qa_pause_at_crash_boundary("mutation_claim_committed", &job)
                }
                Ok(Outcome::Mutation(managed_mutation::Outcome::Authorized)) => {
                    qa_pause_at_crash_boundary("mutation_authorize_committed", &job)
                }
                Ok(Outcome::Mutation(managed_mutation::Outcome::Completion(c)))
                    if c.state == "succeeded" && !c.duplicate =>
                {
                    qa_pause_at_crash_boundary("mutation_completion_committed", &job)
                }
                _ => {}
            }
            result
        }
        Command::Process(c) => {
            #[cfg(feature = "qa-restricted-runtime")]
            let job = c.job().to_string();
            #[cfg(feature = "qa-restricted-runtime")]
            let output_phase = match &c {
                managed_process::Command::Output { stderr, .. } => Some(if *stderr {
                    "stderr_committed"
                } else {
                    "stdout_committed"
                }),
                managed_process::Command::RecoverOutput { stderr: true, .. } => Some("recover_stderr_committed"),
                managed_process::Command::RecoverOutput {
                    stderr: false,
                    cursor: 0,
                    ..
                } => Some("recover_stdout_committed"),
                _ => None,
            };
            let result = run!(managed_process, Process, c, managed_process::Outcome::Rejected);
            #[cfg(feature = "qa-restricted-runtime")]
            match &result {
                Ok(Outcome::Process(managed_process::Outcome::OutputAccepted { .. })) => {
                    if let Some(phase) = output_phase {
                        qa_pause_at_crash_boundary(phase, &job);
                    }
                }
                Ok(Outcome::Process(managed_process::Outcome::Authorized)) => {
                    qa_pause_at_crash_boundary("go_committed", &job)
                }
                Ok(Outcome::Process(managed_process::Outcome::Completion(c)))
                    if c.state == "succeeded" && !c.duplicate =>
                {
                    qa_pause_at_crash_boundary("completion_committed", &job);
                }
                _ => {}
            }
            result
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domains::jobs::dto::{authority::Scope, managed_read};
    use rcgen::{BasicConstraints, CertificateParams, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair, KeyUsagePurpose};
    use rustls::pki_types::PrivatePkcs8KeyDer;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use uuid::Uuid;

    struct Fixture {
        dir: PathBuf,
        ca: CertificateDer<'static>,
        server_cert: CertificateDer<'static>,
        server_key: KeyPair,
        client_cert: CertificateDer<'static>,
        client_key: KeyPair,
        other_cert: CertificateDer<'static>,
        other_key: KeyPair,
    }
    impl Fixture {
        fn new() -> Self {
            use std::os::unix::fs::DirBuilderExt;
            let dir = std::env::temp_dir().join(format!("roxi-ipc-{}", Uuid::new_v4()));
            std::fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
            let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
            params.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
            params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
            let ca_key = KeyPair::generate().unwrap();
            let ca = params.self_signed(&ca_key).unwrap().der().clone();
            let issuer = Issuer::from_params(&params, &ca_key);
            let leaf = |name: &str, usage| {
                let mut params = CertificateParams::new(vec![name.into()]).unwrap();
                params.extended_key_usages = vec![usage];
                params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
                let key = KeyPair::generate().unwrap();
                let cert = params.signed_by(&key, &issuer).unwrap().der().clone();
                (cert, key)
            };
            let (server_cert, server_key) = leaf(SERVER_NAME, ExtendedKeyUsagePurpose::ServerAuth);
            let (client_cert, client_key) = leaf("gateway.qa.invalid", ExtendedKeyUsagePurpose::ClientAuth);
            let (other_cert, other_key) = leaf("other.qa.invalid", ExtendedKeyUsagePurpose::ClientAuth);
            Self {
                dir,
                ca,
                server_cert,
                server_key,
                client_cert,
                client_key,
                other_cert,
                other_key,
            }
        }
        fn path(&self) -> PathBuf {
            self.dir.join("authority.sock")
        }
        fn identity(&self, cert: &CertificateDer<'static>, key: &KeyPair, peer: &CertificateDer<'static>) -> Identity {
            Identity {
                trust: self.ca.clone(),
                certificate: cert.clone(),
                key: PrivatePkcs8KeyDer::from(key.serialize_der()).into(),
                peer: peer.clone(),
            }
        }
        fn server(&self) -> Server {
            Server::new(self.identity(&self.server_cert, &self.server_key, &self.client_cert)).unwrap()
        }
        fn client(&self) -> Client {
            Client::new(
                &self.path(),
                self.identity(&self.client_cert, &self.client_key, &self.server_cert),
            )
            .unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn request() -> Request {
        Request {
            version: authority::VERSION,
            request_id: Uuid::new_v4(),
            scope: Scope {
                session_id: Uuid::new_v4(),
                organization_id: Uuid::new_v4(),
                device_id: Uuid::new_v4(),
                profile_id: Uuid::new_v4(),
                generation: 1,
                certificate_fingerprint: "a".repeat(64),
            },
            command: Command::Read(managed_read::Command::Offer { job_id: Uuid::new_v4() }),
        }
    }

    async fn raw(client: &Client) -> tokio_rustls::client::TlsStream<UnixStream> {
        client
            .connector
            .connect(
                ServerName::try_from(SERVER_NAME).unwrap(),
                UnixStream::connect(&client.socket).await.unwrap(),
            )
            .await
            .unwrap()
    }
    async fn assert_closed(mut stream: tokio_rustls::client::TlsStream<UnixStream>) {
        let response = timeout(Duration::from_secs(2), read_frame::<Reply>(&mut stream))
            .await
            .expect("invalid frame must close promptly");
        assert!(response.is_err());
    }

    #[tokio::test]
    async fn authenticated_contract_rejects_bad_peer_version_frame_and_keeps_sibling_available() {
        let f = Fixture::new();
        let server = f.server();
        let listener = UnixListener::bind(f.path()).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let service = tokio::spawn(async move {
            server
                .serve_with(listener, move |_| {
                    count.fetch_add(1, Ordering::SeqCst);
                    async { Ok(Outcome::Read(managed_read::Outcome::Current)) }
                })
                .await
                .unwrap()
        });
        let client = f.client();
        // A stalled handshake must not serialize independent accepted requests.
        let _stalled = UnixStream::connect(f.path()).await.unwrap();
        assert!(matches!(
            client.call(request()).await.unwrap(),
            Outcome::Read(managed_read::Outcome::Current)
        ));
        let wrong = Client::new(&f.path(), f.identity(&f.other_cert, &f.other_key, &f.server_cert)).unwrap();
        assert!(wrong.call(request()).await.is_err());
        let wrong_pin = Client::new(&f.path(), f.identity(&f.client_cert, &f.client_key, &f.other_cert)).unwrap();
        assert!(wrong_pin.call(request()).await.is_err());
        let mut no_version = request();
        no_version.version += 1;
        let mut stream = raw(&client).await;
        write_frame(&mut stream, &no_version).await.unwrap();
        assert_closed(stream).await;
        let mut stream = raw(&client).await;
        stream.write_u32((authority::MAX_BYTES + 1) as u32).await.unwrap();
        assert_closed(stream).await;
        let mut malformed = serde_json::to_value(request()).unwrap();
        malformed["scope"]["generation"] = serde_json::json!(0);
        let mut stream = raw(&client).await;
        write_frame(&mut stream, &malformed).await.unwrap();
        assert_closed(stream).await;
        let mut malformed = serde_json::to_value(request()).unwrap();
        malformed["unexpected"] = serde_json::json!(true);
        let mut stream = raw(&client).await;
        write_frame(&mut stream, &malformed).await.unwrap();
        assert_closed(stream).await;
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert!(matches!(
            client.call(request()).await.unwrap(),
            Outcome::Read(managed_read::Outcome::Current)
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        service.abort();
        let _ = service.await;
    }

    #[tokio::test]
    async fn mixed_release_and_uncorrelated_replies_fail_closed_without_retry() {
        use crate::domains::jobs::dto::managed_mutation;
        let f = Fixture::new();
        let server = f.server();
        let listener = UnixListener::bind(f.path()).unwrap();
        let client = f.client();
        let service = tokio::spawn(async move {
            for mode in 0..5 {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = server.acceptor.accept(socket).await.unwrap();
                let req: Request = read_frame(&mut stream).await.unwrap();
                assert!(req.valid());
                let mut reply = Reply {
                    version: authority::VERSION,
                    request_id: req.request_id,
                    outcome: Outcome::Read(managed_read::Outcome::Current),
                };
                match mode {
                    0 => reply.version += 1,
                    1 => reply.request_id = Uuid::new_v4(),
                    2 => reply.outcome = Outcome::Mutation(managed_mutation::Outcome::Rejected),
                    3 => {
                        stream.write_u32(128).await.unwrap();
                        stream.write_all(b"{").await.unwrap();
                        stream.shutdown().await.unwrap();
                        continue;
                    }
                    _ => {}
                }
                write_frame(&mut stream, &reply).await.unwrap();
                stream.shutdown().await.unwrap();
            }
        });
        // Each bad response consumes exactly one connection. If the client
        // retries automatically it will consume the next response instead.
        for mode in 0..4 {
            let error = client.call(request()).await.unwrap_err();
            if mode < 3 {
                assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            }
        }
        assert!(matches!(
            client.call(request()).await.unwrap(),
            Outcome::Read(managed_read::Outcome::Current)
        ));
        service.await.unwrap();
    }

    #[tokio::test]
    async fn truncated_request_never_enters_handler_and_sibling_remains_available() {
        let f = Fixture::new();
        let server = f.server();
        let listener = UnixListener::bind(f.path()).unwrap();
        let client = f.client();
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let service = tokio::spawn(async move {
            server
                .serve_with(listener, move |_| {
                    count.fetch_add(1, Ordering::SeqCst);
                    async { Ok(Outcome::Read(managed_read::Outcome::Current)) }
                })
                .await
                .unwrap()
        });
        let mut partial = raw(&client).await;
        partial.write_u32(128).await.unwrap();
        partial.write_all(b"{").await.unwrap();
        partial.shutdown().await.unwrap();
        assert_closed(partial).await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        assert!(matches!(
            client.call(request()).await.unwrap(),
            Outcome::Read(managed_read::Outcome::Current)
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        service.abort();
        let _ = service.await;
    }

    #[tokio::test]
    async fn saturated_authority_admits_next_peer_when_slot_frees() {
        let f = Fixture::new();
        let server = f.server();
        let listener = UnixListener::bind(f.path()).unwrap();
        let entered = Arc::new(AtomicUsize::new(0));
        let active = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        let release = Arc::new(tokio::sync::Semaphore::new(0));
        let next = request();
        let next_job = next.command.job();
        let (entered_handler, active_handler, peak_handler, release_handler) =
            (entered.clone(), active.clone(), peak.clone(), release.clone());
        let service = tokio::spawn(async move {
            server
                .serve_with(listener, move |request| {
                    let (entered, active, peak, release) = (
                        entered_handler.clone(),
                        active_handler.clone(),
                        peak_handler.clone(),
                        release_handler.clone(),
                    );
                    async move {
                        struct Active(Arc<AtomicUsize>);
                        impl Drop for Active {
                            fn drop(&mut self) {
                                self.0.fetch_sub(1, Ordering::SeqCst);
                            }
                        }
                        let n = active.fetch_add(1, Ordering::SeqCst) + 1;
                        let _guard = Active(active);
                        peak.fetch_max(n, Ordering::SeqCst);
                        entered.fetch_add(1, Ordering::SeqCst);
                        if request.command.job() != next_job {
                            release.acquire().await.unwrap().forget();
                        }
                        Ok(Outcome::Read(managed_read::Outcome::Current))
                    }
                })
                .await
                .unwrap()
        });
        let client = f.client();
        let mut calls = tokio::task::JoinSet::new();
        for _ in 0..MAX_CONNECTIONS {
            let client = client.clone();
            calls.spawn(async move { client.call(request()).await });
        }
        timeout(Duration::from_secs(2), async {
            while entered.load(Ordering::SeqCst) != MAX_CONNECTIONS {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("all slots admitted");
        let sibling = tokio::spawn(async move { client.call(next).await });
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(entered.load(Ordering::SeqCst), MAX_CONNECTIONS);
        assert!(!sibling.is_finished());
        release.add_permits(1);
        assert!(matches!(
            timeout(Duration::from_secs(1), sibling)
                .await
                .unwrap()
                .unwrap()
                .unwrap(),
            Outcome::Read(managed_read::Outcome::Current)
        ));
        assert_eq!(entered.load(Ordering::SeqCst), MAX_CONNECTIONS + 1);
        assert_eq!(peak.load(Ordering::SeqCst), MAX_CONNECTIONS);
        release.add_permits(MAX_CONNECTIONS - 1);
        while let Some(call) = calls.join_next().await {
            assert!(matches!(
                call.unwrap().unwrap(),
                Outcome::Read(managed_read::Outcome::Current)
            ));
        }
        assert_eq!(active.load(Ordering::SeqCst), 0);
        service.abort();
        let _ = service.await;
    }

    #[tokio::test]
    async fn handler_deadline_releases_slot_without_retry() {
        let f = Fixture::new();
        let server = f.server();
        let listener = UnixListener::bind(f.path()).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let drops = Arc::new(AtomicUsize::new(0));
        let blocked = request();
        let job = blocked.command.job();
        let (count, finished) = (calls.clone(), drops.clone());
        let service = tokio::spawn(async move {
            server
                .serve_with(listener, move |request| {
                    let (count, finished) = (count.clone(), finished.clone());
                    async move {
                        count.fetch_add(1, Ordering::SeqCst);
                        if request.command.job() == job {
                            struct Dropped(Arc<AtomicUsize>);
                            impl Drop for Dropped {
                                fn drop(&mut self) {
                                    self.0.fetch_add(1, Ordering::SeqCst);
                                }
                            }
                            let _guard = Dropped(finished);
                            std::future::pending::<()>().await;
                        }
                        Ok(Outcome::Read(managed_read::Outcome::Current))
                    }
                })
                .await
                .unwrap()
        });
        let client = f.client();
        let start = tokio::time::Instant::now();
        assert!(client.call(blocked).await.is_err());
        assert!(start.elapsed() >= SERVER_DEADLINE - Duration::from_millis(100));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        assert!(matches!(
            client.call(request()).await.unwrap(),
            Outcome::Read(managed_read::Outcome::Current)
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        service.abort();
        let _ = service.await;
    }

    #[tokio::test]
    async fn uncertain_reply_does_not_retry_handler() {
        let f = Fixture::new();
        let server = f.server();
        let listener = UnixListener::bind(f.path()).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        let service = tokio::spawn(async move {
            server
                .serve_with(listener, move |_| {
                    count.fetch_add(1, Ordering::SeqCst);
                    async { Err(io::Error::other("simulated lost reply")) }
                })
                .await
                .unwrap()
        });
        assert!(f.client().call(request()).await.is_err());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        service.abort();
        let _ = service.await;
    }
}
