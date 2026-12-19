#![cfg(feature = "local-mcp-oauth")]

use app::{
    domains::{
        connections::{dto::session::Welcome, services::gateway},
        credentials::actions::managed_credentials,
        devices::dto::{
            enrollment::{ApproveEnrollment, ClaimEnrollment},
            heartbeat::{Heartbeat, HeartbeatBody},
        },
        identity::actions::local_mcp,
        jobs::dto::{intent::Operation, managed_ops::OPS_SUBPROTOCOL, managed_process::ProcessOffer},
        organizations::{actions::create_organization, dto::organization::CreateOrganization},
        profiles::{
            actions::{approve_profile, begin_profile, claim_profile},
            dto::profile::BeginProfile,
        },
        projects::{
            actions::{create_project, create_workspace, manage_binding, manage_grant, manage_machine},
            dto::context::MachineContextInput,
        },
    },
    models::User,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use laravel::{db, testing::prelude::*};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde_json::{Value, json};
use std::{path::PathBuf, process::Command, sync::Arc, time::Duration};
use tokio::{net::TcpListener, time::timeout};
use tokio_rustls::{
    TlsConnector,
    rustls::{
        self,
        pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer, ServerName},
    },
};
use tokio_tungstenite::{
    client_async_with_config,
    tungstenite::{Message, client::IntoClientRequest},
};
use uuid::Uuid;

const ORIGIN: &str = concat!("https", "://roxi-ops.example.invalid");
const RESOURCE: &str = concat!("https", "://roxi-ops.example.invalid/api/mcp/projects");
const REDIRECT: &str = concat!("http", "://127.0.0.1:49391/callback");
const PASSWORD: &str = "Strong-ops-gateway-password-42!";
const INSTALL: &str = "22345678-1234-4234-8234-123456789abc";

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[allow(deprecated)]
struct MtlsFixture {
    roots: rustls::RootCertStore,
    server_chain: Vec<CertificateDer<'static>>,
    server_key: PrivateKeyDer<'static>,
    client_tls: Arc<rustls::ClientConfig>,
    client_fingerprint: String,
    _dir: TempDir,
}

#[allow(deprecated)]
fn build_mtls_fixture(device_id: &str) -> MtlsFixture {
    let dir = std::env::temp_dir().join(format!("roxi-ops-mtls-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    let run = |args: &[&str]| {
        let out = Command::new("openssl").args(args).current_dir(&dir).output().unwrap();
        assert!(
            out.status.success(),
            "openssl failed: {:?}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run(&[
        "req",
        "-x509",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-keyout",
        "ca.key",
        "-out",
        "ca.pem",
        "-days",
        "2",
        "-subj",
        "/CN=Roxi Ops Test CA",
        "-addext",
        "basicConstraints=critical,CA:TRUE",
        "-addext",
        "keyUsage=critical,keyCertSign,cRLSign",
    ]);
    run(&[
        "req",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-keyout",
        "server.key",
        "-out",
        "server.csr",
        "-subj",
        "/CN=localhost",
    ]);
    std::fs::write(
        dir.join("server.ext"),
        "basicConstraints=critical,CA:FALSE\nsubjectAltName=DNS:localhost\nextendedKeyUsage=serverAuth\n",
    )
    .unwrap();
    run(&[
        "x509",
        "-req",
        "-in",
        "server.csr",
        "-CA",
        "ca.pem",
        "-CAkey",
        "ca.key",
        "-CAcreateserial",
        "-out",
        "server.pem",
        "-days",
        "2",
        "-extfile",
        "server.ext",
    ]);
    run(&[
        "req",
        "-newkey",
        "rsa:2048",
        "-nodes",
        "-keyout",
        "client.key",
        "-out",
        "client.csr",
        "-subj",
        &format!("/CN=roxi-device-{device_id}"),
    ]);
    std::fs::write(
        dir.join("client.ext"),
        "basicConstraints=critical,CA:FALSE\nextendedKeyUsage=clientAuth\n",
    )
    .unwrap();
    run(&[
        "x509",
        "-req",
        "-in",
        "client.csr",
        "-CA",
        "ca.pem",
        "-CAkey",
        "ca.key",
        "-CAcreateserial",
        "-out",
        "client.pem",
        "-days",
        "2",
        "-extfile",
        "client.ext",
    ]);
    for (pem, der) in [
        ("ca.pem", "ca.der"),
        ("server.pem", "server.der"),
        ("client.pem", "client.der"),
    ] {
        run(&["x509", "-in", pem, "-outform", "DER", "-out", der]);
    }
    for (k, der) in [("server.key", "server.pkcs8"), ("client.key", "client.pkcs8")] {
        run(&["pkcs8", "-topk8", "-nocrypt", "-in", k, "-outform", "DER", "-out", der]);
    }
    let ca_der = std::fs::read(dir.join("ca.der")).unwrap();
    let server_der = std::fs::read(dir.join("server.der")).unwrap();
    let server_key_der = std::fs::read(dir.join("server.pkcs8")).unwrap();
    let client_der = std::fs::read(dir.join("client.der")).unwrap();
    let client_key_der = std::fs::read(dir.join("client.pkcs8")).unwrap();
    let client_fingerprint = hex::encode(ring::digest::digest(&ring::digest::SHA256, &client_der).as_ref());

    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(ca_der.clone())).unwrap();
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let client_cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots.clone())
        .with_client_auth_cert(
            vec![CertificateDer::from(client_der)],
            PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(client_key_der)),
        )
        .unwrap();

    MtlsFixture {
        roots,
        server_chain: vec![CertificateDer::from(server_der)],
        server_key: PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(server_key_der)),
        client_tls: Arc::new(client_cfg),
        client_fingerprint,
        _dir: TempDir(dir),
    }
}

fn ops_pilot_app() -> Application {
    app::mcp::local_oauth::configure(app::testing::configure())
        .with_envs([
            ("APP_URL", ORIGIN),
            ("MCP_HTTP", "true"),
            ("MCP_ALLOW_WRITES", "true"),
            ("MCP_TOKEN", ""),
            ("MCP_TOKENS", ""),
            ("MCP_PATH", "/mcp"),
            ("MCP_AUTHORIZATION_SERVERS", ORIGIN),
            ("ROXI_MCP_OAUTH_TEST_ENABLED", "true"),
            ("ROXI_MCP_LOCAL_OAUTH_TEST_ENABLED", "true"),
            ("ROXI_MCP_OAUTH_ISSUER", ORIGIN),
            ("ROXI_MCP_OAUTH_RESOURCE", RESOURCE),
            ("ROXI_WEB_LOCAL_AUTH", "true"),
            ("ROXI_GOOGLE_ONLY", "false"),
            ("GOOGLE_CLIENT_ID", ""),
        ])
        .create()
}

#[test]
fn owner_shell_contract_is_identical_at_hub_and_agent() {
    use roxi_agent::jobs::process::ProcessRequest;
    let input = json!({
        "kind": "start_process",
        "recipe": "owner_shell_v1",
        "cwd": "src/app",
        "runtime_ms": 600000,
        "output_limit_bytes": 1048576,
        "shell_command": "git status -sb && echo سلام"
    });
    let hub: Operation = serde_json::from_value(input.clone()).unwrap();
    let agent: ProcessRequest = serde_json::from_value(input.clone()).unwrap();
    hub.validate().unwrap();
    agent.validate().unwrap();
    assert_eq!(serde_json::to_vec(&hub).unwrap(), serde_json::to_vec(&agent).unwrap());

    for (field, value) in [
        ("shell_command", json!("")),
        ("shell_command", json!("   \t\n ")),
        ("shell_command", json!("echo bad\0cmd")),
        ("shell_command", json!("x".repeat(16385))),
        ("shell_command", Value::Null),
        ("runtime_ms", json!(600001)),
        ("runtime_ms", json!(99)),
        ("output_limit_bytes", json!(1048577)),
        ("cwd", json!("../escape")),
        ("recipe", json!("workspace_probe_v1")),
        (
            "executable",
            json!({"image": format!("sha256:{}", "ab".repeat(32)), "entry": "/bin/sh", "argv": []}),
        ),
    ] {
        let mut bad = input.clone();
        bad[field] = value;
        assert!(
            serde_json::from_value::<Operation>(bad.clone())
                .unwrap()
                .validate()
                .is_err(),
            "hub unexpectedly accepted {field}"
        );
        assert!(
            serde_json::from_value::<ProcessRequest>(bad)
                .unwrap()
                .validate()
                .is_err(),
            "agent unexpectedly accepted {field}"
        );
    }
}

#[laravel::test(app = ops_pilot_app)]
async fn ops_subprotocol_multiplexes_heartbeat_list_pending_and_owner_shell_lifecycle(
    app: Application,
) -> laravel::Result<()> {
    let user = laravel::model::create!(User::factory() { password: PASSWORD }).await?;
    let org = create_organization::execute(
        user.id,
        CreateOrganization {
            name: "Ops gateway test org".into(),
        },
    )
    .await?;
    let project = create_project::execute(user.id, &org, "Ops project").await?;
    let workspace = create_workspace::execute(user.id, &org, &project, "Main").await?;

    // Enroll a real device with Ed25519 identity.
    let key_pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    let device_key = Ed25519KeyPair::from_pkcs8(key_pkcs8.as_ref()).unwrap();
    let offer = begin_profile::execute(BeginProfile {
        installation_id: INSTALL.into(),
        display_name: "Ops test device".into(),
        public_key: hex::encode(device_key.public_key().as_ref()),
    })
    .await?;
    approve_profile::execute(
        user.id,
        ApproveEnrollment {
            organization_id: org.clone(),
            code: offer.code,
            fingerprint: offer.fingerprint,
        },
    )
    .await?;
    let claim_msg = claim_profile::proof_message(&offer.enrollment_id, INSTALL, &offer.claim_secret);
    let claimed = claim_profile::execute(ClaimEnrollment {
        enrollment_id: offer.enrollment_id,
        claim_secret: offer.claim_secret,
        signature: hex::encode(device_key.sign(claim_msg.as_bytes()).as_ref()),
    })
    .await?;
    let device_id = claimed.device_id;

    let binding = manage_binding::create(user.id, &org, &project, &workspace, &device_id, "/tmp/roxi-ops-ws").await?;
    manage_grant::set(user.id, &org, &project, &binding, &user.id.to_string(), "execute").await?;
    manage_machine::set(
        user.id,
        &org,
        &project,
        MachineContextInput {
            device_id: device_id.clone(),
            alias: "devbox".into(),
            machine_role: "development".into(),
            environment: "development".into(),
            description: None,
        },
    )
    .await?;

    // Pin an mTLS client certificate and mint a certificate-bound session token.
    let mtls = build_mtls_fixture(&device_id);
    let fp = mtls.client_fingerprint.clone();
    let not_after = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
        + 86_400;
    db::query!(
        "INSERT INTO device_certificate_pins(fingerprint,organization_id,device_id,not_after)
         VALUES({fp},CAST({org} AS uuid),CAST({device_id} AS uuid),{not_after})"
    )
    .insert()
    .await?;
    let challenge = managed_credentials::challenge(&device_id, &fp).await?;
    let chal_proof = managed_credentials::proof_message(&challenge.challenge_id, &device_id, &challenge.nonce, &fp);
    let cred = managed_credentials::exchange(
        &challenge.challenge_id,
        &hex::encode(device_key.sign(chal_proof.as_bytes()).as_ref()),
        &fp,
    )
    .await?;

    // Admit owner for full local OAuth MCP and obtain an access token.
    local_mcp::admit_full(user.id, &org).await?;
    let client_id = local_mcp::register_public_client("Ops test MCP", &[REDIRECT.into()]).await?;
    app::mcp::tools::read_pilot::register_oauth();

    let verifier = "o".repeat(64);
    let code_challenge =
        URL_SAFE_NO_PAD.encode(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()).as_ref());
    let mut auth_url = reqwest::Url::parse(&format!("{ORIGIN}/oauth/authorize")).unwrap();
    auth_url.query_pairs_mut().extend_pairs([
        ("client_id", client_id.as_str()),
        ("redirect_uri", REDIRECT),
        ("response_type", "code"),
        ("state", "ops-state"),
        ("resource", RESOURCE),
        (
            "scope",
            "projects.read jobs.read jobs.submit jobs.cancel files.write process.request",
        ),
        ("code_challenge_method", "S256"),
        ("code_challenge", code_challenge.as_str()),
    ]);
    let login = app
        .post("/login")
        .form([("email", user.email.as_str()), ("password", PASSWORD)])
        .await;
    login.assert_authenticated_as(&user);
    let consent = app
        .get(auth_url.as_str())
        .with_cookies_from(&login)
        .header("accept", "application/json")
        .await;
    consent.assert_ok();
    let approval = app
        .post("/oauth/authorize")
        .with_cookies_from(&login)
        .with_cookies_from(&consent)
        .json(json!({
            "authorization": consent.json()["authorization"],
            "scopes": ["projects.read", "jobs.read", "jobs.submit", "jobs.cancel", "files.write", "process.request"]
        }))
        .await;
    approval.assert_ok();
    let cb = reqwest::Url::parse(approval.json()["redirect_to"].as_str().unwrap()).unwrap();
    let code = cb
        .query_pairs()
        .find_map(|(k, v)| (k == "code").then(|| v.into_owned()))
        .unwrap();
    let token_resp = app
        .post("/oauth/token")
        .form([
            ("client_id", client_id.as_str()),
            ("grant_type", "authorization_code"),
            ("redirect_uri", REDIRECT),
            ("resource", RESOURCE),
            ("code", code.as_str()),
            ("code_verifier", verifier.as_str()),
        ])
        .await;
    token_resp.assert_ok();
    let mcp_token = token_resp.json()["access_token"].as_str().unwrap().to_owned();

    // Start the mTLS ops gateway listener on loopback.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let roots = mtls.roots;
    let chain = mtls.server_chain;
    let skey = mtls.server_key;
    let server = laravel::task::spawn(async move {
        let _ = gateway::serve_mtls_ops_pilot(listener, roots, chain, skey).await;
    });

    // Connect a single mTLS WebSocket session negotiating `roxi.device.ops.v1`.
    let tcp = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let tls_stream = TlsConnector::from(mtls.client_tls)
        .connect(ServerName::try_from("localhost".to_owned()).unwrap(), tcp)
        .await
        .unwrap();
    let ws_url = format!("wss://localhost:{port}/agent/v1/connect");
    let mut req = ws_url.into_client_request().unwrap();
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {}", cred.access_token).parse().unwrap(),
    );
    req.headers_mut()
        .insert("sec-websocket-protocol", OPS_SUBPROTOCOL.parse().unwrap());
    let (mut ws, resp) = client_async_with_config(req, tls_stream, None).await.unwrap();
    assert_eq!(
        resp.headers()
            .get("sec-websocket-protocol")
            .and_then(|v| v.to_str().ok()),
        Some(OPS_SUBPROTOCOL)
    );

    let welcome_txt = timeout(Duration::from_secs(5), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap()
        .into_text()
        .unwrap();
    let welcome: Welcome = serde_json::from_str(&welcome_txt).unwrap();
    let session_id = Uuid::parse_str(&welcome.session_id).unwrap();
    let generation = welcome.generation as u64;

    // 1. Send Heartbeat #1 (mandatory before ops commands).
    let hb1 = Heartbeat {
        version: 1,
        session_id,
        generation,
        sequence: 1,
        message_id: Uuid::new_v4(),
        body: HeartbeatBody::Heartbeat,
    };
    ws.send(Message::Text(serde_json::to_string(&hb1).unwrap().into()))
        .await
        .unwrap();
    let ack1: Heartbeat = serde_json::from_str(
        &timeout(Duration::from_secs(5), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(ack1.body, HeartbeatBody::HeartbeatAck);

    // 2. Submit a read_file intent and an owner_shell_v1 start_process intent via MCP.
    let mcp_call = async |name: &str, arguments: Value| {
        let r = app
            .post("/api/mcp/projects")
            .header("authorization", format!("Bearer {mcp_token}"))
            .header("accept", "application/json, text/event-stream")
            .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}}))
            .await;
        r.assert_ok();
        r.json()
    };

    let read_res = mcp_call(
        "read_file",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "devbox",
            "workspace": "Main",
            "request_id": Uuid::new_v4().to_string(),
            "path": "README.md"
        }),
    )
    .await;
    let read_job_id = read_res["result"]["structuredContent"]["intent"]["id"]
        .as_str()
        .expect("read job id")
        .to_owned();

    let shell_res = mcp_call(
        "start_process",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "devbox",
            "workspace": "Main",
            "request_id": Uuid::new_v4().to_string(),
            "recipe": "owner_shell_v1",
            "cwd": ".",
            "runtime_ms": 15000,
            "output_limit_bytes": 4096,
            "shell_command": "printf 'hello\\n' && printf 'warn\\n' >&2"
        }),
    )
    .await;
    let shell_job_id = shell_res["result"]["structuredContent"]["intent"]["id"]
        .as_str()
        .expect(&format!("shell job id in {shell_res}"))
        .to_owned();

    async fn send_ops<S>(
        ws: &mut tokio_tungstenite::WebSocketStream<S>,
        session_id: Uuid,
        generation: u64,
        seq: &mut u64,
        ops: Value,
    ) -> Value
    where
        S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    {
        *seq += 1;
        let req_id = Uuid::new_v4();
        let frame = json!({
            "session_id": session_id,
            "generation": generation,
            "sequence": *seq,
            "request_id": req_id,
            "ops": ops,
        });
        ws.send(Message::Text(frame.to_string().into())).await.unwrap();
        let reply_txt = timeout(Duration::from_secs(5), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap();
        tokio::time::sleep(Duration::from_millis(120)).await;
        let reply: Value = serde_json::from_str(&reply_txt).unwrap();
        assert_eq!(reply["sequence"], *seq);
        assert_eq!(reply["request_id"], req_id.to_string());
        reply["ops_result"].clone()
    }
    let mut seq = 0u64;

    // 3. Discover both pending jobs via `ListPending`.
    let pending = send_ops(
        &mut ws,
        session_id,
        generation,
        &mut seq,
        json!({"lane": "list_pending"}),
    )
    .await;
    assert_eq!(pending["lane"], "pending");
    let items = pending["result"].as_array().unwrap();
    assert_eq!(items.len(), 2, "expected 2 pending jobs, got {items:?}");
    assert!(items.iter().any(|j| j["job_id"] == read_job_id && j["lane"] == "read"));
    assert!(
        items
            .iter()
            .any(|j| j["job_id"] == shell_job_id && j["lane"] == "process")
    );

    // 4. Drive the full owner_shell_v1 lifecycle over the same `roxi.device.ops.v1` session.
    let offer_reply = send_ops(
        &mut ws,
        session_id,
        generation,
        &mut seq,
        json!({"lane": "process", "command": {"kind": "offer", "job_id": shell_job_id}}),
    )
    .await;
    assert_eq!(offer_reply["lane"], "process");
    assert_eq!(offer_reply["result"]["kind"], "offer");
    let proc_offer: ProcessOffer = serde_json::from_value(offer_reply["result"]["data"].clone()).unwrap();
    assert!(proc_offer.owner_shell());

    let sig = hex::encode(device_key.sign(proc_offer.proof_message().as_bytes()).as_ref());
    let claim_reply = send_ops(
        &mut ws,
        session_id,
        generation,
        &mut seq,
        json!({
            "lane": "process",
            "command": {"kind": "claim", "job_id": shell_job_id, "signature": sig}
        }),
    )
    .await;
    assert_eq!(claim_reply["result"]["kind"], "lease");
    let dispatch_id = claim_reply["result"]["data"]["dispatch_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let auth_reply = send_ops(
        &mut ws,
        session_id,
        generation,
        &mut seq,
        json!({
            "lane": "process",
            "command": {"kind": "authorize", "job_id": shell_job_id, "dispatch_id": dispatch_id}
        }),
    )
    .await;
    assert_eq!(auth_reply["result"]["kind"], "authorized");

    let out_reply = send_ops(&mut ws, session_id, generation, &mut seq, json!({
        "lane": "process",
        "command": {"kind": "output", "job_id": shell_job_id, "dispatch_id": dispatch_id, "stderr": false, "cursor": 0, "data": "hello\n"}
    }))
    .await;
    assert_eq!(out_reply["result"]["kind"], "output_accepted");

    let err_reply = send_ops(&mut ws, session_id, generation, &mut seq, json!({
        "lane": "process",
        "command": {"kind": "output", "job_id": shell_job_id, "dispatch_id": dispatch_id, "stderr": true, "cursor": 0, "data": "warn\n"}
    }))
    .await;
    assert_eq!(err_reply["result"]["kind"], "output_accepted");

    let comp_reply = send_ops(
        &mut ws,
        session_id,
        generation,
        &mut seq,
        json!({
            "lane": "process",
            "command": {
                "kind": "complete",
                "job_id": shell_job_id,
                "dispatch_id": dispatch_id,
                "receipt": {
                    "state": "succeeded",
                    "exit_code": 0,
                    "stdout": "hello\n",
                    "stderr": "warn\n",
                    "truncated": false
                }
            }
        }),
    )
    .await;
    assert_eq!(comp_reply["result"]["kind"], "completion");
    assert_eq!(comp_reply["result"]["data"]["state"], "succeeded");

    // 5. Confirm Heartbeat #2 still works on the same multiplexed socket and ListPending now has 1 job.
    let hb2 = Heartbeat {
        version: 1,
        session_id,
        generation,
        sequence: 2,
        message_id: Uuid::new_v4(),
        body: HeartbeatBody::Heartbeat,
    };
    ws.send(Message::Text(serde_json::to_string(&hb2).unwrap().into()))
        .await
        .unwrap();
    let ack2: Heartbeat = serde_json::from_str(
        &timeout(Duration::from_secs(5), ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(ack2.body, HeartbeatBody::HeartbeatAck);

    let pending_after = send_ops(
        &mut ws,
        session_id,
        generation,
        &mut seq,
        json!({"lane": "list_pending"}),
    )
    .await;
    let remaining = pending_after["result"].as_array().unwrap();
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0]["job_id"], read_job_id);

    // 5b. Verify `list_bindings` returns the active workspace binding for zero-UUID `roxi allow`.
    let bindings_reply = send_ops(
        &mut ws,
        session_id,
        generation,
        &mut seq,
        json!({"lane": "list_bindings"}),
    )
    .await;
    assert_eq!(bindings_reply["lane"], "bindings");
    let bindings = bindings_reply["result"].as_array().unwrap();
    assert_eq!(bindings.len(), 1);
    assert_eq!(bindings[0]["project_id"], project);
    assert_eq!(bindings[0]["workspace_id"], workspace);
    assert_eq!(bindings[0]["binding_id"], binding);
    assert_eq!(bindings[0]["requested_root"], "/tmp/roxi-ops-ws");

    // 6. Verify MCP `read_process_output` returns exact stdout and stderr from the completed owner_shell_v1 job.
    let stdout_page = mcp_call(
        "read_process_output",
        json!({"organization_id": org, "project_id": project, "job_id": shell_job_id, "stream": "stdout"}),
    )
    .await;
    assert_eq!(stdout_page["result"]["structuredContent"]["data"], "hello\n");
    assert_eq!(stdout_page["result"]["structuredContent"]["source"], "receipt");
    assert_eq!(stdout_page["result"]["structuredContent"]["eof"], true);

    let stderr_page = mcp_call(
        "read_process_output",
        json!({"organization_id": org, "project_id": project, "job_id": shell_job_id, "stream": "stderr"}),
    )
    .await;
    assert_eq!(stderr_page["result"]["structuredContent"]["data"], "warn\n");
    assert_eq!(stderr_page["result"]["structuredContent"]["source"], "receipt");
    assert_eq!(stderr_page["result"]["structuredContent"]["eof"], true);

    // 7. Verify `run_command` ergonomics, raised owner_shell_v1 limits (10 min / 1 MiB / 32 KiB chunks),
    //    dynamic lease (>120s), and 16 KiB output pagination past 64 KiB.
    let big_cmd_res = mcp_call(
        "run_command",
        json!({
            "project": project,
            "cmd": "head -c 98304 /dev/zero | tr '\\0' 'z'",
            "timeout_ms": 300_000,
            "output_limit_bytes": 1_048_576,
            "wait_ms": 0
        }),
    )
    .await;
    let big_job_id = big_cmd_res["result"]["structuredContent"]["intent"]["id"]
        .as_str()
        .expect("run_command intent id")
        .to_owned();

    let big_offer_reply = send_ops(
        &mut ws,
        session_id,
        generation,
        &mut seq,
        json!({"lane": "process", "command": {"kind": "offer", "job_id": big_job_id}}),
    )
    .await;
    assert_eq!(big_offer_reply["result"]["kind"], "offer");
    let big_offer: ProcessOffer = serde_json::from_value(big_offer_reply["result"]["data"].clone()).unwrap();
    assert!(big_offer.owner_shell());

    let big_sig = hex::encode(device_key.sign(big_offer.proof_message().as_bytes()).as_ref());
    let big_claim = send_ops(
        &mut ws,
        session_id,
        generation,
        &mut seq,
        json!({
            "lane": "process",
            "command": {"kind": "claim", "job_id": big_job_id, "signature": big_sig}
        }),
    )
    .await;
    assert_eq!(big_claim["result"]["kind"], "lease");
    assert_eq!(
        big_claim["result"]["data"]["expires_in"], 390,
        "expected dynamic lease 300s + 90s = 390s"
    );
    let big_dispatch = big_claim["result"]["data"]["dispatch_id"].as_str().unwrap().to_owned();

    let big_auth = send_ops(
        &mut ws,
        session_id,
        generation,
        &mut seq,
        json!({
            "lane": "process",
            "command": {"kind": "authorize", "job_id": big_job_id, "dispatch_id": big_dispatch}
        }),
    )
    .await;
    assert_eq!(big_auth["result"]["kind"], "authorized");

    // Stream three 32 KiB chunks (98,304 bytes total > 64 KiB).
    let chunk_32k = "z".repeat(32_768);
    for idx in 0u32..3 {
        let out = send_ops(
            &mut ws,
            session_id,
            generation,
            &mut seq,
            json!({
                "lane": "process",
                "command": {
                    "kind": "output",
                    "job_id": big_job_id,
                    "dispatch_id": big_dispatch,
                    "stderr": false,
                    "cursor": idx * 32_768,
                    "data": chunk_32k
                }
            }),
        )
        .await;
        assert_eq!(out["result"]["kind"], "output_accepted");
    }

    let big_stdout = "z".repeat(98_304);
    let big_comp = send_ops(
        &mut ws,
        session_id,
        generation,
        &mut seq,
        json!({
            "lane": "process",
            "command": {
                "kind": "complete",
                "job_id": big_job_id,
                "dispatch_id": big_dispatch,
                "receipt": {
                    "state": "succeeded",
                    "exit_code": 0,
                    "stdout": big_stdout,
                    "stderr": "",
                    "truncated": false
                }
            }
        }),
    )
    .await;
    assert_eq!(big_comp["result"]["kind"], "completion");
    assert_eq!(big_comp["result"]["data"]["state"], "succeeded");

    let tail_page = mcp_call(
        "read_process_output",
        json!({
            "organization_id": org,
            "project_id": project,
            "job_id": big_job_id,
            "stream": "stdout",
            "cursor": 81_920,
            "max_bytes": 16_384
        }),
    )
    .await;
    assert_eq!(
        tail_page["result"]["structuredContent"]["data"].as_str().unwrap().len(),
        16_384
    );
    assert_eq!(tail_page["result"]["structuredContent"]["eof"], true);

    let _ = ws.close(None).await;
    server.abort();
    Ok(())
}
