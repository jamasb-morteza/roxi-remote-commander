//! Isolated staging executable. Never installed as a production service.
#[cfg(feature = "qa-restricted-runtime")]
mod stage {
    use hyper_util::rt::TokioIo;
    use laravel::axum::{
        body::Body,
        extract::ConnectInfo,
        http::{Request, Response, StatusCode, Uri},
    };
    use laravel::{Application, db, foundation::ApplicationBuilder};
    use std::{convert::Infallible, time::Duration};
    use std::{path::Path, sync::Arc};
    use tokio_rustls::{
        TlsAcceptor,
        rustls::{
            self,
            pki_types::{CertificateDer, PrivatePkcs8KeyDer},
        },
    };
    use tower::ServiceExt;

    const ORIGIN: &str = "https://127.0.0.1:55445";
    const RESOURCE: &str = "https://127.0.0.1:55445/api/mcp/projects";
    const REDIRECT: &str = "http://127.0.0.1:49191/callback";
    const PASSWORD: &str = "Stage-only-fixture-password-42!";
    mod fixture_project {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/mcp_oauth_project.rs"
        ));
    }

    // A service receives its own disposable credentials through a private
    // file, not through command-line arguments. Scheduler children inherit
    // only the file path. The file is outside the public asset tree.
    fn integrated() -> bool {
        std::env::var("ROXI_QA_INTEGRATED").as_deref() == Ok("1")
    }
    fn database_port() -> u16 {
        if integrated() { 55440 } else { 55444 }
    }
    fn service_credentials() -> (String, String) {
        use std::os::unix::fs::PermissionsExt;
        let path = std::path::PathBuf::from(
            std::env::var("ROXI_QA_SERVICE_CREDENTIAL_FILE").expect("private staging credential file"),
        );
        assert!(path.is_absolute());
        let meta = std::fs::symlink_metadata(&path).expect("staging credential metadata");
        assert!(meta.is_file() && meta.permissions().mode() & 0o077 == 0 && meta.len() <= 4096);
        let contents = std::fs::read_to_string(path).expect("read staging credentials");
        let mut lines = contents.lines();
        let url = lines
            .next()
            .and_then(|line| line.strip_prefix("DATABASE_URL="))
            .expect("staging database credential")
            .to_owned();
        let key = lines
            .next()
            .and_then(|line| line.strip_prefix("APP_KEY="))
            .expect("staging application key")
            .to_owned();
        assert!(lines.next().is_none() && !key.is_empty());
        (url, key)
    }

    fn builder(role: &str, root: &Path) -> ApplicationBuilder {
        assert_eq!(std::env::var("ROXI_QA_RESTRICTED_RUNTIME").as_deref(), Ok("1"));
        assert!(root.is_absolute() && root.starts_with("/tmp") && root.join("stage-marker").is_file());
        let (url, key) = service_credentials();
        assert!(
            url.strip_prefix(&format!("postgres://{role}:"))
                .and_then(|s| s.split_once('@'))
                .is_some_and(|(p, t)| p.len() >= 32
                    && p.bytes().all(|b| b.is_ascii_alphanumeric())
                    && t == format!("127.0.0.1:{}/roxi_remote_commander_operational_qa", database_port()))
        );
        // Use private base directory with only the built assets linked; no
        // checkout .env or production environment file is loaded.
        let builder = app::configure()
            .for_testing(root)
            .with_envs([
                ("APP_ENV", "testing"),
                ("APP_DEBUG", "false"),
                ("APP_URL", ORIGIN),
                ("ROXI_QA_RESTRICTED_RUNTIME", "1"),
                ("ROXI_QA_SERVICE_ROLE", role),
                ("ROXI_QA_INTEGRATED", if integrated() { "1" } else { "0" }),
                ("DB_CONNECTION", "postgres"),
                ("DB_WRITE_URL", ""),
                ("DB_READ_HOSTS", ""),
                ("LARAVEL_CLOUD", "false"),
                ("ROXI_WEB_LOCAL_AUTH", "true"),
                ("ROXI_GOOGLE_ONLY", "false"),
                ("ROXI_WEB_INVITE_ONLY", "true"),
                ("ROXI_WEB_ENROLLMENT_ENABLED", "false"),
                (
                    "ROXI_MANAGED_TRANSPORT_ENABLED",
                    if integrated() && role == "roxi_qa_issuer" {
                        "1"
                    } else {
                        "0"
                    },
                ),
                (
                    "SESSION_DRIVER",
                    if role == "roxi_qa_web" { "database" } else { "memory" },
                ),
                ("CACHE_STORE", if role == "roxi_qa_web" { "database" } else { "memory" }),
                ("SESSION_SECURE_COOKIE", "true"),
                ("QUEUE_CONNECTION", "database"),
                (
                    "MCP_HTTP",
                    if role == "roxi_qa_worker" || role == "roxi_qa_scheduler" {
                        "false"
                    } else {
                        "true"
                    },
                ),
                ("MCP_ALLOW_WRITES", "true"),
                ("MCP_TOKEN", ""),
                ("MCP_TOKENS", ""),
                ("MCP_PATH", "/mcp"),
                ("MCP_AUTHORIZATION_SERVERS", ORIGIN),
                ("ROXI_MCP_OAUTH_TEST_ENABLED", "true"),
                ("ROXI_MCP_LOCAL_OAUTH_TEST_ENABLED", "true"),
                ("ROXI_MCP_OAUTH_ISSUER", ORIGIN),
                ("ROXI_MCP_OAUTH_RESOURCE", RESOURCE),
                ("LOG_CHANNEL", "stderr"),
            ])
            .with_env("DATABASE_URL", url)
            .with_env("APP_KEY", key);
        if role == "roxi_qa_worker" || role == "roxi_qa_scheduler" {
            builder
        } else {
            app::mcp::local_oauth::configure(builder)
        }
    }
    async fn identity(app: &Application, role: &str) -> laravel::Result<()> {
        app.scope(async || {
            let actual=db::query!("SELECT current_user::text || '|' || current_database() || '|' || inet_server_port()").scalar::<String>().await?;
            assert_eq!(actual.as_deref(),Some(format!("{role}|roxi_remote_commander_operational_qa|{}",database_port()).as_str()));
            if role!="roxi_test" {
                assert_eq!(db::query!("SELECT NOT rolsuper AND NOT rolcreaterole AND NOT rolcreatedb AND NOT rolbypassrls FROM pg_roles WHERE rolname=current_user").scalar::<bool>().await?,Some(true));
                assert_eq!(db::query!("SELECT has_schema_privilege(current_user,'public','CREATE')").scalar::<bool>().await?,Some(false));
            }
            Ok(())
        }).await
    }
    async fn seed(app: &Application, root: &Path) -> laravel::Result<()> {
        use app::{
            domains::{
                identity::actions::local_mcp,
                organizations::{actions::create_organization, dto::organization::CreateOrganization},
                projects::actions::create_project,
            },
            models::User,
        };
        app.scope(async || {
            let user = laravel::model::create!(User {name:"Stage actor",email:"stage-actor@example.invalid",password:PASSWORD,email_verified_at:laravel::now(),google_invited:false}).await?;
            let outsider = laravel::model::create!(User {name:"Stage outsider",email:"stage-outsider@example.invalid",password:PASSWORD,email_verified_at:laravel::now(),google_invited:false}).await?;
            let org=create_organization::execute(user.id,CreateOrganization{name:"Stage account".into()}).await?;
            let project=create_project::execute(user.id,&org,"Stage project").await?;
            let workspace=fixture_project::workspace(&user,&org,&project).await?;
            let other_org=create_organization::execute(outsider.id,CreateOrganization{name:"Other account".into()}).await?;
            let other_project=create_project::execute(outsider.id,&other_org,"Other project").await?;
            local_mcp::admit(user.id,&org,true).await?;
            local_mcp::admit(outsider.id,&other_org,false).await?;
            let client=local_mcp::register_public_client("Stage MCP client",&[REDIRECT.into()]).await?;
            std::fs::write(root.join("fixture.json"),serde_json::to_vec(&serde_json::json!({"email":user.email,"password":PASSWORD,"organization":org,"project":project,"workspace":workspace,"other_organization":other_org,"other_project":other_project,"client":client})).unwrap()).unwrap();
            Ok(())
        }).await
    }
    async fn serve(app: Application, role: String, root: &Path) -> laravel::Result<()> {
        identity(&app, &role).await?;
        app.scope(async || {
            app::mcp::tools::read_pilot::register_oauth();
        })
        .await;
        let ingress = std::env::var("ROXI_QA_INGRESS").as_deref() == Ok("1");
        assert!(!ingress || integrated() && std::env::var("ROXI_QA_CONTAINER").as_deref() == Ok("1"));
        let port = if role == "roxi_qa_web" {
            if ingress { 55449 } else { 55445 }
        } else {
            55446
        };
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
        let tls_root = if std::env::var("ROXI_QA_CONTAINER").as_deref() == Ok("1") {
            Path::new("/private")
        } else {
            root
        };
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let tls = rustls::ServerConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap();
        let tls = if ingress {
            let mut roots = rustls::RootCertStore::empty();
            roots
                .add(CertificateDer::from(
                    std::fs::read(tls_root.join("ingress-ca.der")).unwrap(),
                ))
                .unwrap();
            let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(Arc::new(roots), provider)
                .build()
                .unwrap();
            tls.with_client_cert_verifier(verifier)
        } else {
            tls.with_no_client_auth()
        };
        let tls = tls
            .with_single_cert(
                vec![CertificateDer::from(std::fs::read(tls_root.join("cert.der")).unwrap())],
                PrivatePkcs8KeyDer::from(std::fs::read(tls_root.join("key.der")).unwrap()).into(),
            )
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(tls));
        let router = app.into_router();
        let resource_role = role == "roxi_qa_mcp";
        let mut tasks = tokio::task::JoinSet::new();
        // PID 1 does not receive default-action SIGTERM in a PID namespace.
        // Register explicit shutdown, stop accepting, and bound the drain.
        let mut shutdown =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("QA shutdown signal");
        println!("QA SERVICE READY {role} pid={} port={port}", std::process::id());
        loop {
            while tasks.try_join_next().is_some() {}
            let (socket, peer) = tokio::select! {
                _ = shutdown.recv() => break,
                accepted = listener.accept() => accepted.unwrap(),
            };
            if tasks.len() >= 32 {
                drop(socket);
                continue;
            }
            let acceptor = acceptor.clone();
            let router = router.clone();
            tasks.spawn(async move {
                let Ok(Ok(stream)) = tokio::time::timeout(Duration::from_secs(5), acceptor.accept(socket)).await else {
                    return;
                };
                let svc = hyper::service::service_fn(move |request: Request<hyper::body::Incoming>| {
                    let router = router.clone();
                    async move {
                        let (mut parts, body) = request.into_parts();
                        let reject = || {
                            Ok::<_, Infallible>(
                                Response::builder()
                                    .status(StatusCode::NOT_FOUND)
                                    .body(Body::empty())
                                    .unwrap(),
                            )
                        };
                        if parts.headers.get("host").and_then(|h| h.to_str().ok()) != Some("127.0.0.1:55445") {
                            return reject();
                        }
                        let path = parts.uri.path();
                        let mcp = path == "/api/mcp/projects"
                            || path == "/.well-known/oauth-protected-resource"
                            || path == "/.well-known/oauth-protected-resource/api/mcp/projects";
                        // One logical origin, explicit private backend route split.
                        if (resource_role && !mcp) || (!resource_role && (mcp || path.starts_with("/api/mcp"))) {
                            return reject();
                        }
                        for h in [
                            "forwarded",
                            "x-forwarded-host",
                            "x-forwarded-proto",
                            "x-forwarded-port",
                            "x-forwarded-for",
                        ] {
                            parts.headers.remove(h);
                        }
                        let path = parts.uri.path_and_query().map(|p| p.as_str()).unwrap_or("/");
                        parts.uri = Uri::try_from(format!("{ORIGIN}{path}")).unwrap();
                        parts.extensions.insert(ConnectInfo(peer));
                        Ok(router
                            .oneshot(Request::from_parts(parts, Body::new(body)))
                            .await
                            .unwrap())
                    }
                });
                let _ = tokio::time::timeout(
                    Duration::from_secs(20),
                    hyper::server::conn::http1::Builder::new().serve_connection(TokioIo::new(stream), svc),
                )
                .await;
            });
        }
        drop(listener);
        if tokio::time::timeout(Duration::from_secs(5), async {
            while tasks.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            tasks.abort_all();
            while tasks.join_next().await.is_some() {}
        }
        println!("QA SERVICE STOPPED {role}");
        Ok(())
    }
    fn ipc_enabled() -> bool {
        std::env::var("ROXI_QA_JOB_IPC").as_deref() == Ok("1")
    }
    fn ipc_identity() -> app::domains::jobs::services::authority::Identity {
        use app::domains::jobs::services::authority::Identity;
        let root = Path::new("/private");
        Identity {
            trust: CertificateDer::from(std::fs::read(root.join("ipc-ca.der")).unwrap()),
            certificate: CertificateDer::from(std::fs::read(root.join("ipc-cert.der")).unwrap()),
            key: PrivatePkcs8KeyDer::from(std::fs::read(root.join("ipc-key.der")).unwrap()).into(),
            peer: CertificateDer::from(std::fs::read(root.join("ipc-peer.der")).unwrap()),
        }
    }
    async fn serve_job_authority(app: Application, role: String) -> laravel::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        assert!(integrated() && ipc_enabled() && std::env::var("ROXI_QA_CONTAINER").as_deref() == Ok("1"));
        identity(&app, &role).await?;
        app.scope(async || {
            let path = Path::new("/links/authority/authority.sock");
            let listener = tokio::net::UnixListener::bind(path).unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o666)).unwrap();
            let server = app::domains::jobs::services::authority::Server::new(ipc_identity()).unwrap();
            let mut shutdown = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).unwrap();
            println!("QA SERVICE READY {role} pid={}", std::process::id());
            tokio::select! {
                result=server.serve(listener)=>result.map_err(|_|laravel::abort(500)),
                _=shutdown.recv()=>{println!("QA SERVICE STOPPED {role}");Ok(())}
            }
        })
        .await
    }

    async fn serve_transport(app: Application, role: String, root: &Path) -> laravel::Result<()> {
        use app::domains::connections::services::{gateway, issuer::NativeIssuer, issuer_http};
        use laravel::config::database::ConnectionConfig;
        identity(&app, &role).await?;
        assert!(integrated());
        let container = std::env::var("ROXI_QA_CONTAINER").as_deref() == Ok("1");
        let secrets = if container { Path::new("/private") } else { root };
        let online = if container {
            Path::new("/online/issuer").to_path_buf()
        } else {
            root.join("online")
        };
        let chain = vec![CertificateDer::from(std::fs::read(secrets.join("cert.der")).unwrap())];
        let key = PrivatePkcs8KeyDer::from(std::fs::read(secrets.join("key.der")).unwrap()).into();
        let ca = std::fs::read(secrets.join("root.der")).unwrap();
        let mut roots = rustls::RootCertStore::empty();
        roots.add(CertificateDer::from(ca.clone())).unwrap();
        if role == "roxi_qa_gateway" && !ipc_enabled() {
            let manager = app.resolve::<db::DatabaseManager>().await;
            let (url, _) = service_credentials();
            let jobs = std::fs::read_to_string(secrets.join("jobs.credentials")).unwrap();
            let jobs = jobs.trim_end();
            assert!(
                jobs.strip_prefix("postgres://roxi_operational_transport:")
                    .and_then(|v| v.split_once('@'))
                    .is_some_and(|(p, t)| p.len() >= 32
                        && p.bytes().all(|b| b.is_ascii_alphanumeric())
                        && t == "127.0.0.1:55440/roxi_remote_commander_operational_qa")
            );
            manager.add_connection("qa_gateway", ConnectionConfig::new(url).max_connections(4));
            manager.add_connection("qa_jobs", ConnectionConfig::new(jobs).max_connections(4));
        }
        app.scope(async || {
            let port = if role == "roxi_qa_issuer" { 55447 } else { 55448 };
            let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.unwrap();
            let mut shutdown = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .expect("QA transport shutdown");
            let issuer = if role == "roxi_qa_issuer" {
                Some(Arc::new(
                    NativeIssuer::from_private_directory(&online)?.with_test_validity(3600)?,
                ))
            } else {
                None
            };
            println!("QA SERVICE READY {role} pid={} port={port}", std::process::id());
            let transport = async {
                if let Some(issuer) = issuer {
                    issuer_http::serve(listener, issuer, chain, key).await
                } else if ipc_enabled() {
                    let client = app::domains::jobs::services::authority::Client::new(
                        Path::new("/links/authority/authority.sock"),
                        ipc_identity(),
                    )
                    .unwrap();
                    gateway::serve_restricted_ipc_qa(listener, roots, chain, key, client).await
                } else {
                    gateway::serve_restricted_qa(
                        listener,
                        roots,
                        chain,
                        key,
                        Arc::new(gateway::MutationFaults::default()),
                    )
                    .await
                }
            };
            let result = tokio::select! {
                result=transport=>result,
                _=shutdown.recv()=>{println!("QA SERVICE STOPPED {role}");Ok(())}
            };
            result.map_err(|_| laravel::abort(500))
        })
        .await
    }

    pub fn main() -> std::process::ExitCode {
        let role = std::env::var("ROXI_QA_SERVICE_ROLE").expect("explicit service role");
        let root = std::path::PathBuf::from(std::env::var("ROXI_QA_SERVICE_ROOT").expect("private staging directory"));
        let args: Vec<_> = std::env::args().skip(1).collect();
        // The native scheduler launches its own commands with this exact
        // global flag before the command name. No arbitrary option skipping.
        let command = if role == "roxi_qa_scheduler" && args.first().is_some_and(|s| s == "--no-interaction") {
            args.get(1)
        } else {
            args.first()
        }
        .map(String::as_str)
        .unwrap_or("");
        let allowed = match role.as_str() {
            "roxi_test" => matches!(command, "migrate" | "seed"),
            "roxi_qa_web" => matches!(command, "serve-private" | "roxi:queue-probe"),
            "roxi_qa_mcp" => command == "serve-private",
            "roxi_qa_issuer" | "roxi_qa_gateway" => integrated() && command == "serve-transport",
            "roxi_operational_transport" => integrated() && ipc_enabled() && command == "serve-job-authority",
            "roxi_qa_worker" => command == "queue:work",
            "roxi_qa_scheduler" => matches!(
                command,
                "schedule:run"
                    | "schedule:work"
                    | "roxi:expire-read-leases"
                    | "roxi:prune-sessions"
                    | "roxi:prune-credentials"
                    | "roxi:prune-observations"
                    | "roxi:prune-google-logins"
            ),
            _ => false,
        };
        assert!(allowed, "command not permitted for QA role");
        let b = builder(&role, &root);
        if matches!(
            command,
            "seed" | "serve-private" | "serve-transport" | "serve-job-authority"
        ) {
            let app = b.create();
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(async {
                    if command == "seed" {
                        identity(&app, &role).await?;
                        seed(&app, &root).await
                    } else if command == "serve-job-authority" {
                        serve_job_authority(app, role).await
                    } else if command == "serve-transport" {
                        serve_transport(app, role, &root).await
                    } else {
                        serve(app, role, &root).await
                    }
                })
                .expect("QA service");
            std::process::ExitCode::SUCCESS
        } else {
            // Validate actual connection before the native framework CLI starts.
            let check = builder(&role, &root).create();
            tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .unwrap()
                .block_on(identity(&check, &role))
                .expect("QA service identity");
            drop(check);
            println!("QA CLI READY {role} pid={}", std::process::id());
            b.run()
        }
    }
}
#[cfg(feature = "qa-restricted-runtime")]
fn main() -> std::process::ExitCode {
    stage::main()
}
#[cfg(not(feature = "qa-restricted-runtime"))]
fn main() {
    panic!("Explicit qa-restricted-runtime feature required");
}
