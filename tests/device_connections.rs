#[cfg(feature = "qa-restricted-runtime")]
#[path = "fixtures/integrated_runtime.rs"]
mod integrated_runtime;
use app::{
    domains::{
        connections::{
            actions::{open_session, session_liveness},
            dto::session::Welcome,
            services::gateway,
        },
        credentials::actions::{create_challenge, exchange_credential},
        devices::{
            dto::{
                enrollment::{ApproveEnrollment, ClaimEnrollment},
                heartbeat::{Heartbeat, HeartbeatBody},
            },
            services::enrollment_crypto as crypto,
        },
        organizations::{actions::create_organization, dto::organization::CreateOrganization},
        profiles::{
            actions::{approve_profile, begin_profile, claim_profile, revoke_profile},
            dto::profile::BeginProfile,
        },
    },
    models::User,
};
use futures_util::{SinkExt, StreamExt};
use laravel::{db, testing::prelude::*};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use std::{path::PathBuf, process::Command, sync::Arc, time::Duration};
use tokio::{
    net::{TcpListener, TcpStream},
    time::timeout,
};
use tokio_rustls::{
    TlsAcceptor, TlsConnector,
    rustls::{
        self,
        pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName},
    },
};
use tokio_tungstenite::{
    WebSocketStream, client_async,
    tungstenite::{Message, client::IntoClientRequest},
};
use uuid::Uuid;
const INSTALL: &str = "12345678-1234-4234-8234-123456789abc";
fn key() -> Ed25519KeyPair {
    let der = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    Ed25519KeyPair::from_pkcs8(der.as_ref()).unwrap()
}
async fn enrolled(user: &User, org: &str) -> laravel::Result<(String, String, Ed25519KeyPair)> {
    let k = key();
    let g = begin_profile::execute(BeginProfile {
        installation_id: INSTALL.into(),
        display_name: "Connection fixture".into(),
        public_key: hex::encode(k.public_key().as_ref()),
    })
    .await?;
    approve_profile::execute(
        user.id,
        ApproveEnrollment {
            organization_id: org.into(),
            code: g.code,
            fingerprint: g.fingerprint,
        },
    )
    .await?;
    let proof = claim_profile::proof_message(&g.enrollment_id, INSTALL, &g.claim_secret);
    let p = claim_profile::execute(ClaimEnrollment {
        enrollment_id: g.enrollment_id,
        claim_secret: g.claim_secret,
        signature: hex::encode(k.sign(proof.as_bytes()).as_ref()),
    })
    .await?;
    Ok((p.device_id, p.profile_id, k))
}
async fn token(device: &str, k: &Ed25519KeyPair) -> laravel::Result<String> {
    let c = create_challenge::execute(device).await?;
    let proof = exchange_credential::proof_message(&c.challenge_id, device, &c.nonce);
    Ok(
        exchange_credential::execute(&c.challenge_id, &hex::encode(k.sign(proof.as_bytes()).as_ref()))
            .await?
            .access_token,
    )
}
struct FixtureDir(PathBuf);
impl Drop for FixtureDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
// Classical TLS 1.3 fixture only; production crypto provider selection remains a deployment gate.
#[allow(deprecated)]
fn tls_fixture() -> (TlsAcceptor, Arc<rustls::ClientConfig>) {
    use std::os::unix::fs::DirBuilderExt;
    let dir = FixtureDir(std::env::temp_dir().join(format!("roxi-wss-{}", crypto::random_hex::<12>().unwrap())));
    std::fs::DirBuilder::new().mode(0o700).create(&dir.0).unwrap();
    let run = |args: &[&str]| {
        let result = Command::new("openssl").args(args).current_dir(&dir.0).output().unwrap();
        assert!(result.status.success(), "fixture certificate creation failed");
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
        "1",
        "-subj",
        "/CN=Roxi fixture CA",
        "-addext",
        "basicConstraints=critical,CA:TRUE",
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
        dir.0.join("ext.cnf"),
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
        "1",
        "-extfile",
        "ext.cnf",
    ]);
    run(&["x509", "-in", "ca.pem", "-outform", "DER", "-out", "ca.der"]);
    run(&["x509", "-in", "server.pem", "-outform", "DER", "-out", "server.der"]);
    run(&[
        "pkcs8",
        "-topk8",
        "-nocrypt",
        "-in",
        "server.key",
        "-outform",
        "DER",
        "-out",
        "server.der.key",
    ]);
    let cert = CertificateDer::from(std::fs::read(dir.0.join("server.der")).unwrap());
    let private = PrivatePkcs8KeyDer::from(std::fs::read(dir.0.join("server.der.key")).unwrap());
    let ca = CertificateDer::from(std::fs::read(dir.0.join("ca.der")).unwrap());
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let server = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![cert], private.into())
        .unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca).unwrap();
    let client = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    (TlsAcceptor::from(Arc::new(server)), Arc::new(client))
}
type Client = WebSocketStream<tokio_rustls::client::TlsStream<TcpStream>>;
async fn connect(addr: std::net::SocketAddr, config: Arc<rustls::ClientConfig>, token: &str) -> Client {
    let tcp = TcpStream::connect(addr).await.unwrap();
    let tls = TlsConnector::from(config)
        .connect(ServerName::try_from("localhost").unwrap(), tcp)
        .await
        .unwrap();
    let mut req = format!("wss://localhost:{}/agent/v1/connect", addr.port())
        .into_client_request()
        .unwrap();
    req.headers_mut()
        .insert("authorization", format!("Bearer {token}").parse().unwrap());
    req.headers_mut()
        .insert("sec-websocket-protocol", gateway::SUBPROTOCOL.parse().unwrap());
    let (ws, response) = client_async(req, tls).await.unwrap();
    assert_eq!(response.headers()["sec-websocket-protocol"], gateway::SUBPROTOCOL);
    ws
}
async fn welcome(ws: &mut Client) -> Welcome {
    let msg = timeout(Duration::from_secs(8), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let w: Welcome = serde_json::from_str(msg.to_text().unwrap()).unwrap();
    assert!(!w.remote_execution_enabled);
    w
}
fn frame(w: &Welcome, seq: u64) -> Heartbeat {
    Heartbeat {
        version: 1,
        session_id: Uuid::parse_str(&w.session_id).unwrap(),
        generation: w.generation as u64,
        sequence: seq,
        message_id: Uuid::from_u128(seq as u128),
        body: HeartbeatBody::Heartbeat,
    }
}
async fn beat(ws: &mut Client, w: &Welcome, seq: u64) {
    let f = frame(w, seq);
    ws.send(Message::Text(serde_json::to_string(&f).unwrap().into()))
        .await
        .unwrap();
    let msg = timeout(Duration::from_secs(8), ws.next())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let ack: Heartbeat = serde_json::from_str(msg.to_text().unwrap()).unwrap();
    assert_eq!(ack.body, HeartbeatBody::HeartbeatAck);
    assert_eq!(ack.sequence, seq);
    assert_eq!(ack.session_id, f.session_id);
}
async fn closed(ws: &mut Client) {
    let next = timeout(Duration::from_secs(8), ws.next())
        .await
        .expect("connection did not close");
    assert!(matches!(next, None | Some(Ok(Message::Close(_))) | Some(Err(_))));
}
#[laravel::test]
async fn real_tls_sockets_reconnect_and_fence_independently(_app: Application) -> laravel::Result<()> {
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let org = create_organization::execute(
        a.id,
        CreateOrganization {
            name: "Connection fixture".into(),
        },
    )
    .await?;
    let bid = b.id;
    db::query!(
        "INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({org} AS uuid),{bid},'member')"
    )
    .insert()
    .await?;
    let (da, pa, ka) = enrolled(&a, &org).await?;
    let (device_b, _pb, kb) = enrolled(&b, &org).await?;
    let ta = token(&da, &ka).await?;
    let tb = token(&device_b, &kb).await?;
    let (acceptor, config) = tls_fixture();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let relay = laravel::task::spawn(gateway::serve(listener, acceptor));
    let (mut wa, mut wb) = tokio::join!(connect(addr, config.clone(), &ta), connect(addr, config.clone(), &tb));
    let (sa, sb) = tokio::join!(welcome(&mut wa), welcome(&mut wb));
    tokio::join!(beat(&mut wa, &sa, 1), beat(&mut wb, &sb, 1));
    let mut newer = connect(addr, config.clone(), &ta).await;
    let sn = welcome(&mut newer).await;
    assert!(sn.generation > sa.generation);
    assert_ne!(sn.session_id, sa.session_id);
    closed(&mut wa).await;
    beat(&mut newer, &sn, 1).await;
    beat(&mut wb, &sb, 2).await;
    // A revoked profile loses its socket while another keeps receiving ACKs.
    revoke_profile::execute(a.id, &org, &pa).await?;
    closed(&mut newer).await;
    beat(&mut wb, &sb, 3).await;
    // Replay closes only the offending connection.
    wb.send(Message::Text(serde_json::to_string(&frame(&sb, 3)).unwrap().into()))
        .await
        .unwrap();
    closed(&mut wb).await;
    let old = &sa.session_id;
    assert_eq!(
        db::query!("SELECT close_reason FROM device_sessions WHERE id=CAST({old} AS uuid)")
            .scalar::<String>()
            .await?
            .as_deref(),
        Some("replaced")
    );
    relay.abort();
    Ok(())
}
#[laravel::test]
async fn durable_session_validity_is_checked_after_rotation_and_idle(_app: Application) -> laravel::Result<()> {
    let a = User::factory().create().await?;
    let org = create_organization::execute(
        a.id,
        CreateOrganization {
            name: "Durable fixture".into(),
        },
    )
    .await?;
    let (d, _p, k) = enrolled(&a, &org).await?;
    let t = token(&d, &k).await?;
    let s = open_session::execute(&t).await?;
    assert!(session_liveness::is_current(&s).await?);
    session_liveness::heartbeat(&s, 1).await?;
    assert!(session_liveness::heartbeat(&s, 1).await.is_err());
    assert!(session_liveness::heartbeat(&s, 3).await.is_err());
    let id = &s.session_id;
    db::query!(
        "UPDATE device_sessions SET last_seen_at=clock_timestamp()-interval '61 seconds' WHERE id=CAST({id} AS uuid)"
    )
    .update()
    .await?;
    assert!(!session_liveness::is_current(&s).await?);
    assert!(session_liveness::heartbeat(&s, 2).await.is_err());
    let newer = token(&d, &k).await?;
    assert!(open_session::execute(&t).await.is_err());
    let n = open_session::execute(&newer).await?;
    assert!(!session_liveness::is_current(&s).await?);
    session_liveness::close(&s, "disconnected").await?;
    assert!(session_liveness::is_current(&n).await?);
    Ok(())
}

#[laravel::test]
async fn invalid_tls_identity_and_bearer_do_not_create_sessions(_app: Application) -> laravel::Result<()> {
    let (acceptor, config) = tls_fixture();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let relay = laravel::task::spawn(gateway::serve(listener, acceptor));
    let tcp = TcpStream::connect(addr).await.unwrap();
    let wrong = timeout(
        Duration::from_secs(8),
        TlsConnector::from(config.clone()).connect(ServerName::try_from("wrong.invalid").unwrap(), tcp),
    )
    .await
    .unwrap();
    assert!(wrong.is_err());
    let mut invalid = connect(addr, config.clone(), &"ab".repeat(32)).await;
    closed(&mut invalid).await;
    let tcp = TcpStream::connect(addr).await.unwrap();
    let tls = TlsConnector::from(config)
        .connect(ServerName::try_from("localhost").unwrap(), tcp)
        .await
        .unwrap();
    let mut req = format!("wss://localhost:{}/agent/v1/connect", addr.port())
        .into_client_request()
        .unwrap();
    req.headers_mut()
        .insert("sec-websocket-protocol", gateway::SUBPROTOCOL.parse().unwrap());
    let rejected = client_async(req, tls).await;
    assert!(
        matches!(rejected,Err(tokio_tungstenite::tungstenite::Error::Http(response)) if response.status().as_u16()==401)
    );
    assert_eq!(
        db::query!("SELECT count(*) FROM device_sessions")
            .scalar::<i64>()
            .await?,
        Some(0)
    );
    relay.abort();
    Ok(())
}

#[laravel::test]
async fn native_agent_client_joins_real_gateway_and_revokes_independently(_app: Application) -> laravel::Result<()> {
    use roxi_agent::connections::{client::heartbeat_session_with_status, supervisor::State};
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let org = create_organization::execute(
        a.id,
        CreateOrganization {
            name: "Native joined fixture".into(),
        },
    )
    .await?;
    let bid = b.id;
    db::query!(
        "INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({org} AS uuid),{bid},'member')"
    )
    .insert()
    .await?;
    let (da, pa, ka) = enrolled(&a, &org).await?;
    let (device_b, _pb, kb) = enrolled(&b, &org).await?;
    let ta = token(&da, &ka).await?;
    let tb = token(&device_b, &kb).await?;
    let (acceptor, config) = tls_fixture();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("https://localhost:{}", listener.local_addr().unwrap().port());
    let relay = laravel::task::spawn(gateway::serve(listener, acceptor));
    let (a_status, mut a_rx) = tokio::sync::watch::channel(State::Connecting);
    let (b_status, mut b_rx) = tokio::sync::watch::channel(State::Connecting);
    let origin_a = origin.clone();
    let config_a = config.clone();
    let a_task =
        tokio::spawn(async move { heartbeat_session_with_status(&origin_a, &ta, config_a, Some(a_status)).await });
    let b_task = tokio::spawn(async move { heartbeat_session_with_status(&origin, &tb, config, Some(b_status)).await });
    timeout(Duration::from_secs(8), a_rx.wait_for(|s| *s == State::Online))
        .await
        .unwrap()
        .unwrap();
    timeout(Duration::from_secs(8), b_rx.wait_for(|s| *s == State::Online))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        db::query!("SELECT count(*) FROM device_sessions WHERE closed_at IS NULL AND last_sequence=1")
            .scalar::<i64>()
            .await?,
        Some(2)
    );
    revoke_profile::execute(a.id, &org, &pa).await?;
    assert!(timeout(Duration::from_secs(8), a_task).await.unwrap().unwrap().is_err());
    assert!(!b_task.is_finished());
    assert_eq!(
        db::query!(
            "SELECT count(*) FROM device_sessions WHERE device_id=CAST({device_b} AS uuid) AND closed_at IS NULL"
        )
        .scalar::<i64>()
        .await?,
        Some(1)
    );
    b_task.abort();
    relay.abort();
    Ok(())
}

#[laravel::test]
async fn read_job_uses_real_agent_journal_and_device_consent(app: Application) -> laravel::Result<()> {
    use app::domains::{
        jobs::{
            actions::{create_intent, list_intents, read_lease, show_receipt},
            dto::intent::{CreateIntent, Operation},
        },
        projects::actions::{create_project, create_workspace, manage_binding, manage_grant, manage_member},
    };
    use roxi_agent::{
        jobs::read::{Lease, Offer, PreparedRead},
        journal::Journal,
        profiles::{ServerBinding, Store},
    };
    use serde_json::json;
    use std::os::unix::fs::DirBuilderExt;
    let tmp = FixtureDir(std::env::temp_dir().join(format!("roxi-read-job-{}", crypto::random_hex::<12>()?)));
    std::fs::DirBuilder::new().mode(0o700).create(&tmp.0).unwrap();
    let root = tmp.0.join("workspace");
    std::fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    std::fs::write(root.join("fixture.txt"), "actual fixture content\n").unwrap();
    let store = Store::open(&tmp.0.join("agent")).unwrap();
    let local = store.create("https://server.example.test", "Read fixture").unwrap();
    let owner = User::factory().create().await?;
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let org = create_organization::execute(
        owner.id,
        CreateOrganization {
            name: "Read fixture".into(),
        },
    )
    .await?;
    let aid = a.id;
    let bid = b.id;
    db::query!("INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({org} AS uuid),{aid},'member'),(CAST({org} AS uuid),{bid},'member')").insert().await?;
    let install = store.installation_id().unwrap().to_string();
    let grant = begin_profile::execute(BeginProfile {
        installation_id: install.clone(),
        display_name: "Read fixture".into(),
        public_key: local.public_key.clone(),
    })
    .await?;
    approve_profile::execute(
        a.id,
        ApproveEnrollment {
            organization_id: org.clone(),
            code: grant.code,
            fingerprint: grant.fingerprint,
        },
    )
    .await?;
    let proof = claim_profile::proof_message(&grant.enrollment_id, &install, &grant.claim_secret);
    let p = claim_profile::execute(ClaimEnrollment {
        enrollment_id: grant.enrollment_id,
        claim_secret: grant.claim_secret,
        signature: store.sign(local.id, proof.as_bytes()).unwrap(),
    })
    .await?;
    let binding: ServerBinding = serde_json::from_value(serde_json::to_value(&p).unwrap()).unwrap();
    let c = create_challenge::execute(&p.device_id).await?;
    let proof = exchange_credential::proof_message(&c.challenge_id, &p.device_id, &c.nonce);
    let t = exchange_credential::execute(&c.challenge_id, &store.sign(local.id, proof.as_bytes()).unwrap())
        .await?
        .access_token;
    let (other_device, _, other_key) = enrolled(&b, &org).await?;
    let other_token = token(&other_device, &other_key).await?;
    let project = create_project::execute(owner.id, &org, "Read project").await?;
    let workspace = create_workspace::execute(owner.id, &org, &project, "Fixture").await?;
    manage_member::set(owner.id, &org, &project, &a.id.to_string(), "developer").await?;
    manage_member::set(owner.id, &org, &project, &b.id.to_string(), "developer").await?;
    let local_root = root.to_str().unwrap();
    let bind = manage_binding::create(owner.id, &org, &project, &workspace, &p.device_id, local_root).await?;
    manage_grant::set(owner.id, &org, &project, &bind, &a.id.to_string(), "read").await?;
    let input = CreateIntent {
        binding_id: bind.clone(),
        request_id: Uuid::new_v4().to_string(),
        operation: Operation::ReadFile {
            path: "fixture.txt".into(),
            offset: None,
            length: None,
        },
    };
    let j = create_intent::execute(a.id, &org, &project, input.clone()).await?;
    let path = format!("/api/agent/v1/jobs/{}", j.id);
    app.get(&path).await.assert_status(401);
    app.get(&path)
        .header("authorization", format!("Bearer {other_token}"))
        .await
        .assert_status(404);
    let r = app.get(&path).header("authorization", format!("Bearer {t}")).await;
    r.assert_ok();
    let offer: Offer = serde_json::from_value(r.json()).unwrap();
    assert!(PreparedRead::prepare(local.id, &binding, &tmp.0, offer.clone()).is_err());
    let mut tampered = offer.clone();
    tampered.operation = roxi_agent::jobs::read::Operation::ReadFile {
        path: "other.txt".into(),
        offset: None,
        length: None,
    };
    assert!(PreparedRead::prepare(local.id, &binding, &root, tampered).is_err());
    let prepared = PreparedRead::prepare(local.id, &binding, &root, offer.clone()).unwrap();
    let bad = hex::encode(other_key.sign(offer.proof_message().as_bytes()).as_ref());
    app.post(format!("{path}/claim"))
        .header("authorization", format!("Bearer {t}"))
        .json(json!({"signature":bad}))
        .await
        .assert_status(403);
    let signature = store
        .sign(local.id, prepared.offer().proof_message().as_bytes())
        .unwrap();
    let r = app
        .post(format!("{path}/claim"))
        .header("authorization", format!("Bearer {t}"))
        .json(json!({"signature":signature}))
        .await;
    r.assert_ok();
    let lease: Lease = serde_json::from_value(r.json()).unwrap();
    app.post(format!("{path}/claim"))
        .header("authorization", format!("Bearer {t}"))
        .json(json!({"signature":signature}))
        .await
        .assert_status(409);
    let journal = Journal::open(&store.profile_dir(local.id), local.id).await.unwrap();
    let receipt = prepared.execute(&journal, &lease).await.unwrap();
    assert_eq!(receipt.state, "succeeded");
    let body: serde_json::Value = serde_json::from_str(&receipt.stdout).unwrap();
    assert_eq!(body["content"], "actual fixture content\n");
    assert!(
        journal
            .receipt_bound(offer.identity(), &offer.local_digest(lease.dispatch_id))
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        journal
            .receipt_bound(offer.identity(), &offer.local_digest(Uuid::new_v4()))
            .await
            .unwrap()
            .is_none()
    );
    let payload = json!({"dispatch_id":lease.dispatch_id,"receipt":receipt});
    app.post(format!("{path}/complete"))
        .header("authorization", format!("Bearer {other_token}"))
        .json(&payload)
        .await
        .assert_status(404);
    let r = app
        .post(format!("{path}/complete"))
        .header("authorization", format!("Bearer {t}"))
        .json(&payload)
        .await;
    r.assert_ok();
    assert_eq!(r.json()["duplicate"], false);
    let r = app
        .post(format!("{path}/complete"))
        .header("authorization", format!("Bearer {t}"))
        .json(&payload)
        .await;
    r.assert_ok();
    assert_eq!(r.json()["duplicate"], true);
    let mut changed = payload.clone();
    changed["receipt"]["stdout"] = "different".into();
    app.post(format!("{path}/complete"))
        .header("authorization", format!("Bearer {t}"))
        .json(changed)
        .await
        .assert_status(409);
    assert!(show_receipt::execute(b.id, &org, &project, &j.id).await.is_err());
    assert!(
        show_receipt::execute(a.id, &org, &project, &j.id)
            .await?
            .stdout
            .contains("actual fixture content")
    );
    let result_path = format!("/organizations/{org}/projects/{project}/jobs/{}/result", j.id);
    app.get(&result_path)
        .acting_as(&a)
        .await
        .assert_ok()
        .assert_header_contains("cache-control", "no-store");
    app.get(&result_path).acting_as(&b).await.assert_status(404);
    // Expired claimed requests become Unknown; never get a new dispatch ID.
    let second = create_intent::execute(
        a.id,
        &org,
        &project,
        CreateIntent {
            request_id: Uuid::new_v4().to_string(),
            ..input.clone()
        },
    )
    .await?;
    let offer = read_lease::offer(&t, &second.id).await?;
    let signature = store.sign(local.id, offer.proof_message().as_bytes()).unwrap();
    read_lease::claim(&t, &second.id, &signature).await?;
    let sid = &second.id;
    db::query!("UPDATE remote_job_intents SET lease_expires_at=clock_timestamp()-interval '1 second' WHERE id=CAST({sid} AS uuid)").update().await?;
    assert_eq!(read_lease::expire().await?, 1);
    assert!(read_lease::claim(&t, &second.id, &signature).await.is_err());
    assert!(
        list_intents::execute(a.id, &org, &project)
            .await?
            .iter()
            .any(|row| row.id == second.id && row.state == "unknown")
    );
    // Revoking the grant after an offer prevents approval and receipt access.
    let third = create_intent::execute(
        a.id,
        &org,
        &project,
        CreateIntent {
            request_id: Uuid::new_v4().to_string(),
            ..input
        },
    )
    .await?;
    let offer = read_lease::offer(&t, &third.id).await?;
    let signature = store.sign(local.id, offer.proof_message().as_bytes()).unwrap();
    manage_grant::remove(owner.id, &org, &project, &bind, &a.id.to_string()).await?;
    assert!(read_lease::claim(&t, &third.id, &signature).await.is_err());
    assert!(show_receipt::execute(a.id, &org, &project, &j.id).await.is_err());
    journal.close().await;
    Ok(())
}

#[laravel::test]
async fn reconnect_renews_server_credential_and_reconciles_journal(app: Application) -> laravel::Result<()> {
    use app::domains::{
        jobs::{
            actions::{create_intent, read_lease, show_receipt},
            dto::{
                intent::{CreateIntent, Operation},
                read_lease::{CompleteRead, ReadReceipt},
            },
        },
        projects::actions::{create_project, create_workspace, manage_binding, manage_grant, manage_member},
    };
    use roxi_agent::{
        Error as AgentError,
        connections::{
            client::heartbeat_session_with_status,
            supervisor::{State, Supervisor, Zeroizing},
        },
        jobs::read::{Lease, Offer, PreparedRead, reconcile_journal, wire},
        journal::{JobIdentity, Journal},
        profiles::{ServerBinding, Store},
    };
    use std::{
        os::unix::fs::DirBuilderExt,
        sync::{Arc, Mutex},
    };

    let tmp = FixtureDir(std::env::temp_dir().join(format!("roxi-reconcile-{}", crypto::random_hex::<12>()?)));
    std::fs::DirBuilder::new().mode(0o700).create(&tmp.0).unwrap();
    let root = tmp.0.join("workspace");
    std::fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    std::fs::write(root.join("reconcile.txt"), "reconciled after reconnect\n").unwrap();

    let store = Arc::new(Store::open(&tmp.0.join("agent")).unwrap());
    let local_a = store.create("https://server.example.test", "Profile A").unwrap();

    let owner = User::factory().create().await?;
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let org = create_organization::execute(
        owner.id,
        CreateOrganization {
            name: "Reconnect reconcile fixture".into(),
        },
    )
    .await?;
    let aid = a.id;
    let bid = b.id;
    db::query!("INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({org} AS uuid),{aid},'member'),(CAST({org} AS uuid),{bid},'member')").insert().await?;

    let install = store.installation_id().unwrap().to_string();
    let grant_a = begin_profile::execute(BeginProfile {
        installation_id: install.clone(),
        display_name: "Profile A".into(),
        public_key: local_a.public_key.clone(),
    })
    .await?;
    approve_profile::execute(
        a.id,
        ApproveEnrollment {
            organization_id: org.clone(),
            code: grant_a.code,
            fingerprint: grant_a.fingerprint,
        },
    )
    .await?;
    let proof_a = claim_profile::proof_message(&grant_a.enrollment_id, &install, &grant_a.claim_secret);
    let p_a = claim_profile::execute(ClaimEnrollment {
        enrollment_id: grant_a.enrollment_id,
        claim_secret: grant_a.claim_secret,
        signature: store.sign(local_a.id, proof_a.as_bytes()).unwrap(),
    })
    .await?;
    let binding_a: ServerBinding = serde_json::from_value(serde_json::to_value(&p_a).unwrap()).unwrap();

    let (device_b, pb, kb) = enrolled(&b, &org).await?;
    let kb = Arc::new(kb);
    let pb_local = Uuid::parse_str(&pb).unwrap();

    let (acceptor, config) = tls_fixture();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("https://localhost:{}", listener.local_addr().unwrap().port());
    let relay = laravel::task::spawn(gateway::serve(listener, acceptor));

    let latest_token_a: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
    let mut supervisor = Supervisor::default();

    let app_a = app.clone();
    let store_a = store.clone();
    let device_a_id = p_a.device_id.clone();
    let local_a_id = local_a.id;
    let token_slot_a = latest_token_a.clone();
    let origin_a = origin.clone();
    let config_a = config.clone();
    supervisor
        .start_with_renewal(
            local_a_id,
            move || {
                let app_a = app_a.clone();
                let store_a = store_a.clone();
                let device_a_id = device_a_id.clone();
                let token_slot_a = token_slot_a.clone();
                async move {
                    app_a
                        .scope(async move || {
                            let c = create_challenge::execute(&device_a_id)
                                .await
                                .map_err(|_| AgentError::Authentication)?;
                            let proof = exchange_credential::proof_message(&c.challenge_id, &device_a_id, &c.nonce);
                            let sig = store_a.sign(local_a_id, proof.as_bytes())?;
                            let cred = exchange_credential::execute(&c.challenge_id, &sig)
                                .await
                                .map_err(|_| AgentError::Authentication)?;
                            *token_slot_a.lock().unwrap() = Some(cred.access_token.clone());
                            Ok(Zeroizing::new(cred.access_token))
                        })
                        .await
                }
            },
            move |tok, status| {
                let origin_a = origin_a.clone();
                let config_a = config_a.clone();
                async move { heartbeat_session_with_status(&origin_a, tok.as_str(), config_a, Some(status)).await }
            },
        )
        .unwrap();

    let app_b = app.clone();
    let device_b_id = device_b.clone();
    let kb_b = kb.clone();
    let origin_b = origin.clone();
    let config_b = config.clone();
    supervisor
        .start_with_renewal(
            pb_local,
            move || {
                let app_b = app_b.clone();
                let device_b_id = device_b_id.clone();
                let kb_b = kb_b.clone();
                async move {
                    app_b
                        .scope(async move || {
                            let tok = token(&device_b_id, &kb_b)
                                .await
                                .map_err(|_| AgentError::Authentication)?;
                            Ok(Zeroizing::new(tok))
                        })
                        .await
                }
            },
            move |tok, status| {
                let origin_b = origin_b.clone();
                let config_b = config_b.clone();
                async move { heartbeat_session_with_status(&origin_b, tok.as_str(), config_b, Some(status)).await }
            },
        )
        .unwrap();

    let mut rx_a = supervisor.watch(local_a_id).unwrap();
    let mut rx_b = supervisor.watch(pb_local).unwrap();
    timeout(Duration::from_secs(8), rx_a.wait_for(|s| *s == State::Online))
        .await
        .unwrap()
        .unwrap();
    timeout(Duration::from_secs(8), rx_b.wait_for(|s| *s == State::Online))
        .await
        .unwrap()
        .unwrap();

    let first_token_a = latest_token_a.lock().unwrap().clone().unwrap();
    let da_uuid = &p_a.device_id;
    let first_gen = db::query!(
        "SELECT max(generation) FROM device_sessions WHERE device_id=CAST({da_uuid} AS uuid) AND closed_at IS NULL"
    )
    .scalar::<i64>()
    .await?
    .unwrap();
    assert!(first_gen >= 1);

    // Prepare project, workspace, binding, grant, and execute a read-intent locally without uploading.
    let project = create_project::execute(owner.id, &org, "Reconcile project").await?;
    let workspace = create_workspace::execute(owner.id, &org, &project, "Fixture").await?;
    manage_member::set(owner.id, &org, &project, &a.id.to_string(), "developer").await?;
    let local_root = root.to_str().unwrap();
    let bind = manage_binding::create(owner.id, &org, &project, &workspace, &p_a.device_id, local_root).await?;
    manage_grant::set(owner.id, &org, &project, &bind, &a.id.to_string(), "read").await?;

    let j = create_intent::execute(
        a.id,
        &org,
        &project,
        CreateIntent {
            binding_id: bind,
            request_id: Uuid::new_v4().to_string(),
            operation: Operation::ReadFile {
                path: "reconcile.txt".into(),
                offset: None,
                length: None,
            },
        },
    )
    .await?;

    let server_offer = read_lease::offer(&first_token_a, &j.id).await?;
    let offer: Offer = serde_json::from_value(serde_json::to_value(&server_offer).unwrap()).unwrap();
    let prepared = PreparedRead::prepare(local_a_id, &binding_a, &root, offer.clone()).unwrap();
    let sig = store.sign(local_a_id, offer.proof_message().as_bytes()).unwrap();
    let server_lease = read_lease::claim(&first_token_a, &j.id, &sig).await?;
    let lease: Lease = serde_json::from_value(serde_json::to_value(&server_lease).unwrap()).unwrap();

    let journal = Journal::open(&store.profile_dir(local_a_id), local_a_id).await.unwrap();
    let _local_receipt = prepared.execute(&journal, &lease).await.unwrap();

    // Simulate an in-flight job interrupted by restart -> permanently Unknown in local journal.
    let unknown_job = JobIdentity {
        id: Uuid::new_v4(),
        project_id: Uuid::parse_str(&project).unwrap(),
        workspace_id: Uuid::parse_str(&workspace).unwrap(),
        actor_id: a.id as u64,
    };
    journal.accept(unknown_job, &"11".repeat(32)).await.unwrap();
    journal.mark_running(unknown_job).await.unwrap();
    assert_eq!(journal.recover_after_process_restart().await.unwrap(), 1);

    // Disconnect Profile A and reconnect with credential renewal via Supervisor.
    supervisor.stop(local_a_id).await.unwrap();
    let app_a2 = app.clone();
    let store_a = store.clone();
    let device_a_id = p_a.device_id.clone();
    let token_slot_a = latest_token_a.clone();
    let origin_a = origin.clone();
    let config_a = config.clone();
    supervisor
        .start_with_renewal(
            local_a_id,
            move || {
                let app_a2 = app_a2.clone();
                let store_a = store_a.clone();
                let device_a_id = device_a_id.clone();
                let token_slot_a = token_slot_a.clone();
                async move {
                    app_a2
                        .scope(async move || {
                            let c = create_challenge::execute(&device_a_id)
                                .await
                                .map_err(|_| AgentError::Authentication)?;
                            let proof = exchange_credential::proof_message(&c.challenge_id, &device_a_id, &c.nonce);
                            let sig = store_a.sign(local_a_id, proof.as_bytes())?;
                            let cred = exchange_credential::execute(&c.challenge_id, &sig)
                                .await
                                .map_err(|_| AgentError::Authentication)?;
                            *token_slot_a.lock().unwrap() = Some(cred.access_token.clone());
                            Ok(Zeroizing::new(cred.access_token))
                        })
                        .await
                }
            },
            move |tok, status| {
                let origin_a = origin_a.clone();
                let config_a = config_a.clone();
                async move { heartbeat_session_with_status(&origin_a, tok.as_str(), config_a, Some(status)).await }
            },
        )
        .unwrap();

    let mut rx_a = supervisor.watch(local_a_id).unwrap();
    timeout(Duration::from_secs(8), rx_a.wait_for(|s| *s == State::Online))
        .await
        .unwrap()
        .unwrap();

    let renewed_token_a = latest_token_a.lock().unwrap().clone().unwrap();
    assert_ne!(renewed_token_a, first_token_a);
    assert_eq!(
        db::query!(
            "SELECT max(generation) FROM device_sessions WHERE device_id=CAST({da_uuid} AS uuid) AND closed_at IS NULL"
        )
        .scalar::<i64>()
        .await?,
        Some(first_gen + 2)
    );
    // Old bearer token must be rejected after rotation.
    assert!(matches!(
        heartbeat_session_with_status(&origin, &first_token_a, config.clone(), None).await,
        Err(AgentError::Authentication)
    ));

    // Reconcile durable SQLite journal using renewed credential; unknown job must never re-execute.
    let dispatch_id = lease.dispatch_id.to_string();
    let report = reconcile_journal(&journal, |item| {
        let tok = renewed_token_a.clone();
        let dispatch_id = dispatch_id.clone();
        async move {
            let wire_receipt = wire(&item.receipt)?;
            let complete_req = CompleteRead {
                dispatch_id,
                receipt: ReadReceipt {
                    state: wire_receipt.state,
                    exit_code: wire_receipt.exit_code,
                    stdout: wire_receipt.stdout,
                    stderr: wire_receipt.stderr,
                    truncated: wire_receipt.truncated,
                },
            };
            read_lease::complete(&tok, &item.identity.id.to_string(), complete_req)
                .await
                .map(|_| ())
                .map_err(|_| AgentError::Conflict)
        }
    })
    .await
    .unwrap();
    assert_eq!(report.reconciled, 1);
    assert_eq!(report.permanently_rejected, 0);
    assert_eq!(report.deferred, 0);
    assert_eq!(report.unknown_jobs, vec![unknown_job]);

    // Second pass uploads 0 receipts; unknown job has no receipt.
    let second_pass = reconcile_journal(&journal, |_| async { panic!("no receipt should remain unreconciled") })
        .await
        .unwrap();
    assert_eq!(second_pass.reconciled, 0);
    assert_eq!(second_pass.unknown_jobs, vec![unknown_job]);
    assert!(journal.receipt(unknown_job).await.unwrap().is_none());
    assert!(
        show_receipt::execute(a.id, &org, &project, &j.id)
            .await?
            .stdout
            .contains("reconciled after reconnect")
    );

    // Revoke Profile B: its renewal/reconnect is fenced without affecting Profile A.
    revoke_profile::execute(b.id, &org, &pb).await?;
    timeout(
        Duration::from_secs(8),
        rx_b.wait_for(|s| *s == State::AuthenticationRejected),
    )
    .await
    .unwrap()
    .unwrap();
    assert!(create_challenge::execute(&device_b).await.is_err());
    assert_eq!(supervisor.state(local_a_id), Some(State::Online));
    assert_eq!(
        db::query!(
            "SELECT count(*) FROM device_sessions WHERE device_id=CAST({da_uuid} AS uuid) AND closed_at IS NULL"
        )
        .scalar::<i64>()
        .await?,
        Some(1)
    );

    journal.close().await;
    let _ = supervisor.stop(local_a_id).await;
    relay.abort();
    Ok(())
}

#[tokio::test]
#[allow(deprecated)]
async fn mtls_tls13_requires_valid_client_certificate() {
    use std::os::unix::fs::DirBuilderExt;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let dir = FixtureDir(std::env::temp_dir().join(format!("roxi-mtls-{}", crypto::random_hex::<12>().unwrap())));
    std::fs::DirBuilder::new().mode(0o700).create(&dir.0).unwrap();
    let run = |args: &[&str]| {
        let result = Command::new("openssl").args(args).current_dir(&dir.0).output().unwrap();
        assert!(result.status.success(), "mTLS fixture creation failed");
    };

    run(&["ecparam", "-name", "prime256v1", "-genkey", "-noout", "-out", "ca.key"]);
    run(&[
        "req",
        "-x509",
        "-new",
        "-key",
        "ca.key",
        "-sha256",
        "-days",
        "1",
        "-subj",
        "/CN=Roxi mTLS Fixture CA",
        "-addext",
        "basicConstraints=critical,CA:TRUE",
        "-addext",
        "keyUsage=critical,keyCertSign,cRLSign",
        "-out",
        "ca.pem",
    ]);
    run(&[
        "ecparam",
        "-name",
        "prime256v1",
        "-genkey",
        "-noout",
        "-out",
        "server.key",
    ]);
    run(&[
        "req",
        "-new",
        "-key",
        "server.key",
        "-subj",
        "/CN=localhost",
        "-out",
        "server.csr",
    ]);
    std::fs::write(
        dir.0.join("server.cnf"),
        "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:localhost,IP:127.0.0.1\n",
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
        "-days",
        "1",
        "-extfile",
        "server.cnf",
        "-out",
        "server.pem",
    ]);
    run(&[
        "ecparam",
        "-name",
        "prime256v1",
        "-genkey",
        "-noout",
        "-out",
        "agent.key",
    ]);
    run(&[
        "req",
        "-new",
        "-key",
        "agent.key",
        "-subj",
        "/CN=roxi-agent",
        "-out",
        "agent.csr",
    ]);
    std::fs::write(
        dir.0.join("agent.cnf"),
        "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=clientAuth\n",
    )
    .unwrap();
    run(&[
        "x509",
        "-req",
        "-in",
        "agent.csr",
        "-CA",
        "ca.pem",
        "-CAkey",
        "ca.key",
        "-CAcreateserial",
        "-days",
        "1",
        "-extfile",
        "agent.cnf",
        "-out",
        "agent.pem",
    ]);
    for name in ["ca", "server", "agent"] {
        run(&[
            "x509",
            "-in",
            &format!("{name}.pem"),
            "-outform",
            "DER",
            "-out",
            &format!("{name}.der"),
        ]);
    }
    for name in ["server", "agent"] {
        run(&[
            "pkcs8",
            "-topk8",
            "-nocrypt",
            "-in",
            &format!("{name}.key"),
            "-outform",
            "DER",
            "-out",
            &format!("{name}.der.key"),
        ]);
    }

    let ca_der = CertificateDer::from(std::fs::read(dir.0.join("ca.der")).unwrap());
    let server_cert = CertificateDer::from(std::fs::read(dir.0.join("server.der")).unwrap());
    let server_key = PrivatePkcs8KeyDer::from(std::fs::read(dir.0.join("server.der.key")).unwrap());
    let agent_cert = CertificateDer::from(std::fs::read(dir.0.join("agent.der")).unwrap());
    let agent_key = PrivatePkcs8KeyDer::from(std::fs::read(dir.0.join("agent.der.key")).unwrap());

    let mut roots = rustls::RootCertStore::empty();
    roots.add(ca_der).unwrap();
    let roots = Arc::new(roots);
    let provider = Arc::new(rustls::crypto::ring::default_provider());

    let client_verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(roots.clone(), provider.clone())
        .build()
        .unwrap();
    let server_cfg = rustls::ServerConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_client_cert_verifier(client_verifier)
        .with_single_cert(vec![server_cert], server_key.into())
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(server_cfg));

    let client_with_cert = rustls::ClientConfig::builder_with_provider(provider.clone())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots.clone())
        .with_client_auth_cert(vec![agent_cert], agent_key.into())
        .unwrap();
    let client_no_cert = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();

    let server_task = tokio::spawn(async move {
        // 1. Valid mTLS client succeeds
        let (tcp1, _) = listener.accept().await.unwrap();
        let mut tls1 = acceptor.accept(tcp1).await.unwrap();
        tls1.write_all(b"ok").await.unwrap();
        tls1.flush().await.unwrap();

        // 2. Unauthenticated TLS client (no client cert) is rejected
        let (tcp2, _) = listener.accept().await.unwrap();
        assert!(acceptor.accept(tcp2).await.is_err());
    });

    // Connect with valid mTLS client certificate
    let tcp1 = TcpStream::connect(addr).await.unwrap();
    let mut tls1 = TlsConnector::from(Arc::new(client_with_cert))
        .connect(ServerName::try_from("localhost").unwrap(), tcp1)
        .await
        .unwrap();
    assert_eq!(
        tls1.get_ref().1.protocol_version(),
        Some(rustls::ProtocolVersion::TLSv1_3)
    );
    let mut buf = [0u8; 2];
    tls1.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"ok");

    // Connect without client certificate: TLS 1.3 handshake/read must fail
    let tcp2 = TcpStream::connect(addr).await.unwrap();
    if let Ok(mut tls2) = TlsConnector::from(Arc::new(client_no_cert))
        .connect(ServerName::try_from("localhost").unwrap(), tcp2)
        .await
    {
        let mut b = [0u8; 1];
        assert!(tls2.read(&mut b).await.is_err());
    }

    server_task.await.unwrap();
}

#[laravel::test]
async fn mtls_gateway_binds_peer_certificate_to_device_and_revokes_independently(
    _app: Application,
) -> laravel::Result<()> {
    use app::domains::connections::actions::certificate_pins as pins;
    use std::os::unix::fs::DirBuilderExt;
    let dir = FixtureDir(std::env::temp_dir().join(format!("roxi-pinned-mtls-{}", crypto::random_hex::<12>()?)));
    std::fs::DirBuilder::new().mode(0o700).create(&dir.0).unwrap();
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("deploy/scripts/issue-mtls.sh");
    let result = Command::new("bash").arg(script).arg(&dir.0).output().unwrap();
    assert!(result.status.success(), "fixture PKI issuance failed");
    let run = |args: &[&str]| {
        let r = Command::new("openssl").args(args).current_dir(&dir.0).output().unwrap();
        assert!(r.status.success(), "fixture certificate creation failed");
    };
    std::fs::write(
        dir.0.join("client.cnf"),
        "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=clientAuth\n",
    )
    .unwrap();
    for name in ["second", "unpinned"] {
        run(&[
            "ecparam",
            "-name",
            "prime256v1",
            "-genkey",
            "-noout",
            "-out",
            &format!("{name}.key"),
        ]);
        run(&[
            "req",
            "-new",
            "-key",
            &format!("{name}.key"),
            "-subj",
            "/CN=Roxi fixture",
            "-out",
            &format!("{name}.csr"),
        ]);
        run(&[
            "x509",
            "-req",
            "-in",
            &format!("{name}.csr"),
            "-CA",
            "ca.pem",
            "-CAkey",
            "ca.key",
            "-CAcreateserial",
            "-days",
            "1",
            "-extfile",
            "client.cnf",
            "-out",
            &format!("{name}.pem"),
        ]);
    }
    for name in ["ca", "server", "agent", "second", "unpinned"] {
        run(&[
            "x509",
            "-in",
            &format!("{name}.pem"),
            "-outform",
            "DER",
            "-out",
            &format!("{name}.der"),
        ]);
        if name != "ca" {
            run(&[
                "pkcs8",
                "-topk8",
                "-nocrypt",
                "-in",
                &format!("{name}.key"),
                "-outform",
                "DER",
                "-out",
                &format!("{name}.der.key"),
            ]);
        }
    }
    let cert = |name: &str| CertificateDer::from(std::fs::read(dir.0.join(format!("{name}.der"))).unwrap());
    let private = |name: &str| PrivatePkcs8KeyDer::from(std::fs::read(dir.0.join(format!("{name}.der.key"))).unwrap());
    let mut roots = rustls::RootCertStore::empty();
    roots.add(cert("ca")).unwrap();
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let client = |name: &str| {
        Arc::new(
            rustls::ClientConfig::builder_with_provider(provider.clone())
                .with_protocol_versions(&[&rustls::version::TLS13])
                .unwrap()
                .with_root_certificates(roots.clone())
                .with_client_auth_cert(vec![cert(name)], private(name).into())
                .unwrap(),
        )
    };
    let no_cert = Arc::new(
        rustls::ClientConfig::builder_with_provider(provider.clone())
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_root_certificates(roots.clone())
            .with_no_client_auth(),
    );
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let org = create_organization::execute(
        a.id,
        CreateOrganization {
            name: "mTLS bound fixture".into(),
        },
    )
    .await?;
    let bid = b.id;
    db::query!(
        "INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({org} AS uuid),{bid},'member')"
    )
    .insert()
    .await?;
    let (da, _, ka) = enrolled(&a, &org).await?;
    let (device_b, _, kb) = enrolled(&b, &org).await?;
    let ta = token(&da, &ka).await?;
    let tb = token(&device_b, &kb).await?;
    let old = open_session::execute(&ta).await?;
    let cert_a = cert("agent");
    let cert_b = cert("second");
    let fp_a = pins::fingerprint(cert_a.as_ref())?;
    let fp_b = pins::fingerprint(cert_b.as_ref())?;
    let signature_a = hex::encode(ka.sign(pins::proof_message(&org, &da, &fp_a).as_bytes()).as_ref());
    let signature_b = hex::encode(kb.sign(pins::proof_message(&org, &device_b, &fp_b).as_bytes()).as_ref());
    assert!(
        pins::bind(b.id, &org, &da, cert_a.as_ref(), &signature_a)
            .await
            .is_err()
    );
    assert!(
        pins::bind(a.id, &org, &da, cert_a.as_ref(), &signature_b)
            .await
            .is_err()
    );
    pins::bind(a.id, &org, &da, cert_a.as_ref(), &signature_a).await?;
    assert!(!session_liveness::is_current(&old).await?);
    assert!(open_session::execute(&ta).await.is_err());
    let duplicate = hex::encode(kb.sign(pins::proof_message(&org, &device_b, &fp_a).as_bytes()).as_ref());
    assert!(
        pins::bind(b.id, &org, &device_b, cert_a.as_ref(), &duplicate)
            .await
            .is_err()
    );
    pins::bind(b.id, &org, &device_b, cert_b.as_ref(), &signature_b).await?;
    let config_a = client("agent");
    let config_b = client("second");
    let unknown = client("unpinned");
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server_chain = vec![cert("server")];
    let server_key = private("server").into();
    let relay = laravel::task::spawn(gateway::serve_mtls(listener, roots.clone(), server_chain, server_key));
    let tcp = TcpStream::connect(addr).await.unwrap();
    if let Ok(mut tls) = TlsConnector::from(no_cert)
        .connect(ServerName::try_from("localhost").unwrap(), tcp)
        .await
    {
        use tokio::io::AsyncReadExt;
        let mut buf = [0; 1];
        assert!(
            timeout(Duration::from_secs(8), tls.read(&mut buf))
                .await
                .unwrap()
                .is_err()
        );
    }
    let mut ws_a = connect(addr, config_a.clone(), &ta).await;
    let wa = welcome(&mut ws_a).await;
    beat(&mut ws_a, &wa, 1).await;
    let mut ws_b = connect(addr, config_b.clone(), &tb).await;
    let wb = welcome(&mut ws_b).await;
    beat(&mut ws_b, &wb, 1).await;
    let mut wrong = connect(addr, config_a.clone(), &tb).await;
    closed(&mut wrong).await;
    let mut unpinned = connect(addr, unknown, &ta).await;
    closed(&mut unpinned).await;
    // Authentication failure must not replace the legitimate sessions.
    beat(&mut ws_a, &wa, 2).await;
    beat(&mut ws_b, &wb, 2).await;
    let sid = &wa.session_id;
    assert_eq!(
        db::query!("SELECT certificate_fingerprint FROM device_sessions WHERE id=CAST({sid} AS uuid)")
            .scalar::<String>()
            .await?,
        Some(fp_a.clone())
    );
    assert!(pins::revoke(b.id, &org, &da, &fp_a).await.is_err());
    pins::revoke(a.id, &org, &da, &fp_a).await?;
    closed(&mut ws_a).await;
    beat(&mut ws_b, &wb, 3).await;
    let mut revoked = connect(addr, config_a, &ta).await;
    closed(&mut revoked).await;
    assert!(open_session::execute(&ta).await.is_err());
    assert!(
        pins::bind(a.id, &org, &da, cert_a.as_ref(), &signature_a)
            .await
            .is_err()
    );
    assert_eq!(
        db::query!("SELECT count(*) FROM device_sessions WHERE closed_at IS NULL")
            .scalar::<i64>()
            .await?,
        Some(1)
    );
    relay.abort();
    Ok(())
}

#[laravel::test]
async fn native_profile_csr_mtls_rotation_joins_real_gateway(_app: Application) -> laravel::Result<()> {
    use app::domains::connections::actions::certificate_pins as pins;
    use roxi_agent::{
        connections::{client::heartbeat_session_with_status, supervisor::State, tls::profile_tls},
        profiles::{CsrRequest, Store},
    };
    use std::{fs, os::unix::fs::DirBuilderExt};
    let dir = FixtureDir(std::env::temp_dir().join(format!("roxi-native-rotation-{}", crypto::random_hex::<12>()?)));
    fs::DirBuilder::new().mode(0o700).create(&dir.0).unwrap();
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("deploy/scripts/issue-mtls.sh");
    assert!(
        Command::new("bash")
            .arg(script)
            .arg(&dir.0)
            .output()
            .unwrap()
            .status
            .success()
    );
    let run = |args: &[&str]| {
        assert!(
            Command::new("openssl")
                .args(args)
                .current_dir(&dir.0)
                .output()
                .unwrap()
                .status
                .success()
        );
    };
    run(&["x509", "-in", "ca.pem", "-outform", "DER", "-out", "ca.der"]);
    run(&["x509", "-in", "server.pem", "-outform", "DER", "-out", "server.der"]);
    run(&[
        "pkcs8",
        "-topk8",
        "-nocrypt",
        "-in",
        "server.key",
        "-outform",
        "DER",
        "-out",
        "server.der.key",
    ]);
    let ca = fs::read(dir.0.join("ca.der")).unwrap();
    let mut roots = rustls::RootCertStore::empty();
    roots.add(CertificateDer::from(ca.clone())).unwrap();
    let issuer = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("deploy/scripts/issue-profile-certificate.sh");
    let issue = |csr: &CsrRequest, name: &str| {
        let file = dir.0.join(format!("{name}.csr"));
        let body = hex::decode(&csr.csr_hex).unwrap();
        fs::write(&file, &body).unwrap();
        let fingerprint = pins::fingerprint(&body).unwrap();
        let command = |approved: &str| {
            Command::new("bash")
                .arg(&issuer)
                .arg(dir.0.join("ca.pem"))
                .arg(dir.0.join("ca.key"))
                .arg(&file)
                .arg(approved)
                .output()
                .unwrap()
        };
        let rejected = command(&"0".repeat(64));
        assert!(!rejected.status.success());
        assert!(rejected.stdout.is_empty());
        let signed = command(&fingerprint);
        assert!(signed.status.success(), "offline issuer failed");
        signed.stdout
    };
    let store = Store::open(&dir.0.join("agent-state")).unwrap();
    let local_a = store.create("https://localhost", "Native A").unwrap();
    let local_b = store.create("https://localhost", "Native B").unwrap();
    for p in [&local_a, &local_b] {
        store.set_trust_anchor(p.id, &ca).unwrap();
    }
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let org = create_organization::execute(
        a.id,
        CreateOrganization {
            name: "CSR rotation fixture".into(),
        },
    )
    .await?;
    let bid = b.id;
    db::query!(
        "INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({org} AS uuid),{bid},'member')"
    )
    .insert()
    .await?;
    let install = store.installation_id().unwrap().to_string();
    let mut devices = Vec::new();
    let mut tokens = Vec::new();
    for (user, p) in [(&a, &local_a), (&b, &local_b)] {
        let g = begin_profile::execute(BeginProfile {
            installation_id: install.clone(),
            display_name: p.label.clone(),
            public_key: p.public_key.clone(),
        })
        .await?;
        approve_profile::execute(
            user.id,
            ApproveEnrollment {
                organization_id: org.clone(),
                code: g.code,
                fingerprint: g.fingerprint,
            },
        )
        .await?;
        let proof = claim_profile::proof_message(&g.enrollment_id, &install, &g.claim_secret);
        let remote = claim_profile::execute(ClaimEnrollment {
            enrollment_id: g.enrollment_id,
            claim_secret: g.claim_secret,
            signature: store.sign(p.id, proof.as_bytes()).unwrap(),
        })
        .await?;
        {
            use std::{io::Write, os::unix::fs::OpenOptionsExt};
            let mut file = fs::OpenOptions::new()
                .create_new(true)
                .write(true)
                .mode(0o600)
                .open(store.profile_dir(p.id).join("server-binding.json"))
                .unwrap();
            file.write_all(&serde_json::to_vec(&remote).unwrap()).unwrap();
            file.sync_all().unwrap();
        }
        let c = create_challenge::execute(&remote.device_id).await?;
        let proof = exchange_credential::proof_message(&c.challenge_id, &remote.device_id, &c.nonce);
        tokens.push(
            exchange_credential::execute(&c.challenge_id, &store.sign(p.id, proof.as_bytes()).unwrap())
                .await?
                .access_token,
        );
        devices.push(remote.device_id);
    }
    let da = &devices[0];
    let dbid = &devices[1];
    let ta = &tokens[0];
    let tb = &tokens[1];
    let ca_req = store.create_tls_csr(local_a.id).unwrap();
    let cb_req = store.create_tls_csr(local_b.id).unwrap();
    let leaf_a = issue(&ca_req, "a");
    let leaf_b = issue(&cb_req, "b");
    let status_a = store
        .import_tls_certificate(local_a.id, ca_req.generation, &leaf_a)
        .unwrap();
    let status_b = store
        .import_tls_certificate(local_b.id, cb_req.generation, &leaf_b)
        .unwrap();
    let fp_a = &status_a.fingerprint;
    let fp_b = &status_b.fingerprint;
    let org_uuid = Uuid::parse_str(&org).unwrap();
    let pa = store.tls_pin_proof(local_a.id, ca_req.generation, org_uuid).unwrap();
    let pb = store.tls_pin_proof(local_b.id, cb_req.generation, org_uuid).unwrap();
    assert_eq!(pa.device_id.to_string(), *da);
    assert_eq!(&pa.fingerprint, fp_a);
    pins::bind(a.id, &org, da, &leaf_a, &pa.signature).await?;
    pins::bind(b.id, &org, dbid, &leaf_b, &pb.signature).await?;
    store
        .activate_tls_certificate(local_a.id, ca_req.generation, fp_a)
        .unwrap();
    store
        .activate_tls_certificate(local_b.id, cb_req.generation, fp_b)
        .unwrap();
    let config_a = profile_tls(&store, local_a.id).unwrap();
    let config_b = profile_tls(&store, local_b.id).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let origin = format!("https://localhost:{}", addr.port());
    let chain = vec![CertificateDer::from(fs::read(dir.0.join("server.der")).unwrap())];
    let key = PrivatePkcs8KeyDer::from(fs::read(dir.0.join("server.der.key")).unwrap()).into();
    let relay = laravel::task::spawn(gateway::serve_mtls(listener, roots, chain, key));
    let (a_status, mut a_rx) = tokio::sync::watch::channel(State::Connecting);
    let oa = origin.clone();
    let tsa = ta.clone();
    let old_config = config_a.clone();
    let a_task =
        tokio::spawn(async move { heartbeat_session_with_status(&oa, &tsa, old_config, Some(a_status)).await });
    timeout(Duration::from_secs(8), a_rx.wait_for(|s| *s == State::Online))
        .await
        .unwrap()
        .unwrap();
    let mut ws_b = connect(addr, config_b, tb).await;
    let wb = welcome(&mut ws_b).await;
    beat(&mut ws_b, &wb, 1).await;
    let next = store.create_tls_csr(local_a.id).unwrap();
    let leaf_next = issue(&next, "next");
    let status_next = store
        .import_tls_certificate(local_a.id, next.generation, &leaf_next)
        .unwrap();
    let fp_next = &status_next.fingerprint;
    assert!(
        store
            .tls_rotation_proof(local_a.id, next.generation, org_uuid, &"0".repeat(64))
            .is_err()
    );
    let proof = store
        .tls_rotation_proof(local_a.id, next.generation, org_uuid, fp_a)
        .unwrap()
        .signature;
    assert!(pins::rotate(b.id, &org, da, fp_a, &leaf_next, &proof).await.is_err());
    let bad = store
        .sign(local_b.id, pins::rotation_message(&org, da, fp_a, fp_next).as_bytes())
        .unwrap();
    assert!(pins::rotate(a.id, &org, da, fp_a, &leaf_next, &bad).await.is_err());
    let duplicate = store
        .sign(local_a.id, pins::rotation_message(&org, da, fp_a, fp_b).as_bytes())
        .unwrap();
    assert!(pins::rotate(a.id, &org, da, fp_a, &leaf_b, &duplicate).await.is_err());
    assert_eq!(
        db::query!("SELECT count(*) FROM device_certificate_pins WHERE fingerprint={fp_a} AND revoked_at IS NULL")
            .scalar::<i64>()
            .await?,
        Some(1)
    );
    assert!(!a_task.is_finished());
    assert_eq!(pins::rotate(a.id, &org, da, fp_a, &leaf_next, &proof).await?, *fp_next);
    assert!(timeout(Duration::from_secs(8), a_task).await.unwrap().unwrap().is_err());
    beat(&mut ws_b, &wb, 2).await;
    let mut old = connect(addr, config_a, ta).await;
    closed(&mut old).await;
    assert!(pins::rotate(a.id, &org, da, fp_a, &leaf_next, &proof).await.is_err());
    store
        .activate_tls_certificate(local_a.id, next.generation, fp_next)
        .unwrap();
    let (state, mut rx) = tokio::sync::watch::channel(State::Connecting);
    let tls = profile_tls(&store, local_a.id).unwrap();
    let token = ta.clone();
    let next_task = tokio::spawn(async move { heartbeat_session_with_status(&origin, &token, tls, Some(state)).await });
    timeout(Duration::from_secs(8), rx.wait_for(|s| *s == State::Online))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        db::query!(
            "SELECT count(*) FROM device_sessions WHERE certificate_fingerprint={fp_next} AND closed_at IS NULL"
        )
        .scalar::<i64>()
        .await?,
        Some(1)
    );
    beat(&mut ws_b, &wb, 3).await;
    next_task.abort();
    relay.abort();
    Ok(())
}

#[cfg(feature = "mcp-for-laravel-rust")]
fn isolated_mcp_read_app() -> Application {
    let builder = if cfg!(feature = "qa-restricted-runtime")
        && std::env::var("ROXI_QA_RESTRICTED_RUNTIME").as_deref() == Ok("1")
    {
        app::configure()
            .for_testing(env!("CARGO_MANIFEST_DIR"))
            .with_env(
                "DATABASE_URL",
                std::env::var("ROXI_QA_OWNER_URL").expect("isolated owner URL"),
            )
            .with_env("ROXI_QA_RESTRICTED_RUNTIME", "1")
    } else {
        app::testing::configure()
    };
    let builder = builder.with_envs([
        ("MCP_HTTP", "true"),
        ("MCP_ALLOW_WRITES", "true"),
        ("MCP_TOKEN", ""),
        ("MCP_TOKENS", ""),
        ("MCP_AUTHORIZATION_SERVERS", ""),
        ("MCP_ALLOW", ""),
        ("MCP_ORIGINS", ""),
        ("MCP_PATH", "/mcp"),
        ("MCP_LARGEST_ANSWER", "262144"),
    ]);
    #[cfg(feature = "local-mcp-oauth")]
    if local_oauth_qa() {
        let origin =
            if cfg!(feature = "qa-restricted-runtime") && std::env::var("ROXI_QA_INTEGRATED").as_deref() == Ok("1") {
                "https://127.0.0.1:55445"
            } else {
                "https://roxi.example.invalid"
            };
        let resource = format!("{origin}/api/mcp/projects");
        return app::mcp::local_oauth::configure(builder)
            .with_envs([
                ("ROXI_MCP_OAUTH_TEST_ENABLED", "true"),
                ("ROXI_MCP_LOCAL_OAUTH_TEST_ENABLED", "true"),
                ("ROXI_WEB_LOCAL_AUTH", "true"),
                ("ROXI_GOOGLE_ONLY", "false"),
                ("GOOGLE_CLIENT_ID", ""),
                ("APP_URL", origin),
                ("MCP_AUTHORIZATION_SERVERS", origin),
                ("ROXI_MCP_OAUTH_ISSUER", origin),
                ("ROXI_MCP_OAUTH_RESOURCE", resource.as_str()),
            ])
            .create();
    }
    builder.create()
}

#[cfg(feature = "mcp-for-laravel-rust")]
fn local_oauth_qa() -> bool {
    cfg!(feature = "local-mcp-oauth")
        && (std::env::var_os("ROXI_QA_LOCAL_OAUTH_MUTATION").is_some()
            || std::env::var_os("ROXI_QA_PROCESS_ONLY").is_some())
}

#[cfg_attr(feature="mcp-for-laravel-rust",laravel::test(app=isolated_mcp_read_app))]
#[cfg_attr(not(feature = "mcp-for-laravel-rust"), laravel::test)]
async fn managed_issuer_real_https_auto_renewal_and_bound_credentials(app: Application) -> laravel::Result<()> {
    use app::domains::{
        connections::{
            actions::{certificate_pins, issue_certificate},
            dto::issuance::IssueRequest,
            services::{issuer::NativeIssuer, issuer_http},
        },
        credentials::actions::managed_credentials,
    };
    use roxi_agent::{
        connections::{credentials::CredentialClient, managed_tls::ensure_certificate, tls::profile_tls},
        profiles::Store,
    };
    use std::{
        fs,
        io::Write,
        os::unix::fs::{DirBuilderExt, OpenOptionsExt},
    };
    let dir = FixtureDir(std::env::temp_dir().join(format!("roxi-managed-issuer-{}", crypto::random_hex::<12>()?)));
    fs::DirBuilder::new().mode(0o700).create(&dir.0).unwrap();
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("deploy/scripts/issue-mtls.sh");
    assert!(
        Command::new("bash")
            .arg(script)
            .arg(&dir.0)
            .output()
            .unwrap()
            .status
            .success()
    );
    let run = |args: &[&str]| {
        assert!(
            Command::new("openssl")
                .args(args)
                .current_dir(&dir.0)
                .output()
                .unwrap()
                .status
                .success()
        )
    };
    for name in ["ca", "server"] {
        run(&[
            "x509",
            "-in",
            &format!("{name}.pem"),
            "-outform",
            "DER",
            "-out",
            &format!("{name}.der"),
        ]);
        run(&[
            "pkcs8",
            "-topk8",
            "-nocrypt",
            "-in",
            &format!("{name}.key"),
            "-outform",
            "DER",
            "-out",
            &format!("{name}.der.key"),
        ]);
    }
    let ca = fs::read(dir.0.join("ca.der")).unwrap();
    let server_key = || PrivatePkcs8KeyDer::from(fs::read(dir.0.join("server.der.key")).unwrap()).into();
    let server_chain = || vec![CertificateDer::from(fs::read(dir.0.join("server.der")).unwrap())];
    run(&[
        "ecparam",
        "-name",
        "prime256v1",
        "-genkey",
        "-noout",
        "-out",
        "issuer.key",
    ]);
    run(&[
        "req",
        "-new",
        "-key",
        "issuer.key",
        "-subj",
        "/CN=Roxi online issuer fixture",
        "-out",
        "issuer.csr",
    ]);
    fs::write(
        dir.0.join("issuer.cnf"),
        "basicConstraints=critical,CA:TRUE,pathlen:0\nkeyUsage=critical,keyCertSign,cRLSign\n",
    )
    .unwrap();
    run(&[
        "x509",
        "-req",
        "-in",
        "issuer.csr",
        "-CA",
        "ca.pem",
        "-CAkey",
        "ca.key",
        "-CAcreateserial",
        "-days",
        "30",
        "-extfile",
        "issuer.cnf",
        "-out",
        "issuer.pem",
    ]);
    let online = dir.0.join("online");
    fs::DirBuilder::new().mode(0o700).create(&online).unwrap();
    fs::write(online.join("root.der"), &ca).unwrap();
    run(&[
        "x509",
        "-in",
        "issuer.pem",
        "-outform",
        "DER",
        "-out",
        "online/issuer.der",
    ]);
    run(&[
        "pkcs8",
        "-topk8",
        "-nocrypt",
        "-in",
        "issuer.key",
        "-outform",
        "DER",
        "-out",
        "online/issuer.pkcs8",
    ]);
    use std::os::unix::fs::PermissionsExt;
    for name in ["root.der", "issuer.der"] {
        fs::set_permissions(online.join(name), fs::Permissions::from_mode(0o644)).unwrap();
    }
    fs::set_permissions(online.join("issuer.pkcs8"), fs::Permissions::from_mode(0o644)).unwrap();
    assert!(NativeIssuer::from_private_directory(&online).is_err());
    fs::set_permissions(online.join("issuer.pkcs8"), fs::Permissions::from_mode(0o600)).unwrap();
    // Online service loads no root key. Dispose of fixture root private key before serving.
    fs::remove_file(dir.0.join("ca.key")).unwrap();
    fs::remove_file(dir.0.join("ca.der.key")).unwrap();
    let signer = Arc::new(NativeIssuer::from_private_directory(&online)?.with_test_validity(3600)?);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut issuer_origin = format!("https://localhost:{}", listener.local_addr().unwrap().port());
    let wss = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = wss.local_addr().unwrap();
    let mut gateway_origin = format!("https://localhost:{}", addr.port());
    #[cfg(feature = "qa-restricted-runtime")]
    let restricted = std::env::var("ROXI_QA_RESTRICTED_RUNTIME").as_deref() == Ok("1");
    #[cfg(not(feature = "qa-restricted-runtime"))]
    let restricted = false;
    #[cfg(feature = "qa-restricted-runtime")]
    if restricted {
        restricted_runtime_connections(&app).await?;
    }
    #[cfg(feature = "qa-restricted-runtime")]
    let integrated = integrated_runtime::enabled();
    #[cfg(not(feature = "qa-restricted-runtime"))]
    let integrated = false;
    #[cfg(feature = "qa-restricted-runtime")]
    let services = if integrated {
        assert!(restricted);
        issuer_origin = "https://localhost:55447".into();
        gateway_origin = "https://localhost:55448".into();
        Some(integrated_runtime::Services::start(&dir.0).await)
    } else {
        None
    };
    let issuer_future = issuer_http::serve(listener, signer.clone(), server_chain(), server_key());
    let http = laravel::task::spawn(async move {
        if integrated {
            std::future::pending::<std::io::Result<()>>().await
        } else if restricted {
            laravel::db::using_connection("qa_issuer", issuer_future).await
        } else {
            issuer_future.await
        }
    });
    let mutation_qa = std::env::var_os("ROXI_QA_MANAGED_MUTATION").is_some();
    #[cfg(feature = "mcp-for-laravel-rust")]
    let faults = Arc::new(gateway::MutationFaults::default());
    let relay = {
        #[cfg(feature = "qa-mutation-faults")]
        let fault_listener = mutation_qa && std::env::var_os("ROXI_QA_LOCAL_OAUTH_MUTATION").is_some();
        #[cfg(not(feature = "qa-mutation-faults"))]
        let fault_listener = false;
        if integrated {
            laravel::task::spawn(std::future::pending::<std::io::Result<()>>())
        } else if restricted {
            #[cfg(feature = "qa-restricted-runtime")]
            {
                laravel::task::spawn(gateway::serve_restricted_qa(
                    wss,
                    signer.roots(),
                    server_chain(),
                    server_key(),
                    faults.clone(),
                ))
            }
            #[cfg(not(feature = "qa-restricted-runtime"))]
            {
                unreachable!()
            }
        } else if std::env::var_os("ROXI_QA_PROCESS_RECOVERY").is_some() {
            #[cfg(all(feature = "local-mcp-oauth", feature = "qa-mutation-faults"))]
            {
                laravel::task::spawn(gateway::serve_mtls_process_fault_pilot(
                    wss,
                    signer.roots(),
                    server_chain(),
                    server_key(),
                    faults.clone(),
                ))
            }
            #[cfg(not(all(feature = "local-mcp-oauth", feature = "qa-mutation-faults")))]
            {
                panic!("process recovery QA requires both features")
            }
        } else if std::env::var_os("ROXI_QA_PROCESS_ONLY").is_some() {
            #[cfg(feature = "local-mcp-oauth")]
            {
                laravel::task::spawn(gateway::serve_mtls_process_pilot(
                    wss,
                    signer.roots(),
                    server_chain(),
                    server_key(),
                ))
            }
            #[cfg(not(feature = "local-mcp-oauth"))]
            {
                panic!("process QA requires local OAuth")
            }
        } else if fault_listener {
            #[cfg(feature = "qa-mutation-faults")]
            {
                laravel::task::spawn(gateway::serve_mtls_mutation_fault_pilot(
                    wss,
                    signer.roots(),
                    server_chain(),
                    server_key(),
                    faults.clone(),
                ))
            }
            #[cfg(not(feature = "qa-mutation-faults"))]
            {
                unreachable!()
            }
        } else if mutation_qa {
            laravel::task::spawn(gateway::serve_mtls_mutation_pilot(
                wss,
                signer.roots(),
                server_chain(),
                server_key(),
            ))
        } else {
            laravel::task::spawn(gateway::serve_mtls_read_pilot(
                wss,
                signer.roots(),
                server_chain(),
                server_key(),
            ))
        }
    };
    let store = Store::open(&dir.0.join("state")).unwrap();
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let org = create_organization::execute(
        a.id,
        CreateOrganization {
            name: "Managed issuance fixture".into(),
        },
    )
    .await?;
    let bid = b.id;
    db::query!(
        "INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({org} AS uuid),{bid},'member')"
    )
    .insert()
    .await?;
    let org_uuid = Uuid::parse_str(&org).unwrap();
    let install = store.installation_id().unwrap().to_string();
    let mut ids = Vec::new();
    let mut remote_ids = Vec::new();
    for (user, label) in [(&a, "A"), (&b, "B")] {
        let automated = user.id == a.id;
        let p = store
            .create(
                if automated {
                    "https://web.example.test"
                } else {
                    &gateway_origin
                },
                label,
            )
            .unwrap();
        store.set_trust_anchor(p.id, &ca).unwrap();
        let begin = BeginProfile {
            installation_id: install.clone(),
            display_name: label.into(),
            public_key: p.public_key.clone(),
        };
        let csr = if automated {
            Some(store.create_tls_csr(p.id).unwrap())
        } else {
            None
        };
        let g = if let Some(csr) = &csr {
            use app::domains::profiles::dto::profile::CertificateCommitment;
            let digest = roxi_agent::connections::bootstrap::csr_digest(csr).unwrap();
            let message = format!("roxi-enrollment-csr-v1\n{install}\n{}\n{digest}", csr.generation);
            begin_profile::execute_managed(
                begin,
                CertificateCommitment {
                    request_id: csr.generation.to_string(),
                    csr_digest: digest,
                    signature: store.sign(p.id, message.as_bytes()).unwrap(),
                },
            )
            .await?
        } else {
            begin_profile::execute(begin).await?
        };
        let approval = || ApproveEnrollment {
            organization_id: org.clone(),
            code: g.code.clone(),
            fingerprint: g.fingerprint.clone(),
        };
        if let Some(csr) = &csr {
            let digest = roxi_agent::connections::bootstrap::csr_digest(csr).unwrap();
            assert!(approve_profile::execute(user.id, approval()).await.is_err());
            assert!(
                approve_profile::execute_managed(user.id, approval(), &"00".repeat(32))
                    .await
                    .is_err()
            );
            app.post("/connect/managed")
                .acting_as(user)
                .form([
                    ("organization_id", org.as_str()),
                    ("code", g.code.as_str()),
                    ("fingerprint", g.fingerprint.as_str()),
                    ("csr_digest", digest.as_str()),
                ])
                .await
                .assert_redirect_to("/dashboard");
        } else {
            approve_profile::execute(user.id, approval()).await?;
        }
        let proof = claim_profile::proof_message(&g.enrollment_id, &install, &g.claim_secret);
        let claim = || ClaimEnrollment {
            enrollment_id: g.enrollment_id.clone(),
            claim_secret: g.claim_secret.clone(),
            signature: store.sign(p.id, proof.as_bytes()).unwrap(),
        };
        let remote = if automated {
            assert!(claim_profile::execute(claim()).await.is_err());
            let result = claim_profile::execute_managed(claim()).await?;
            assert_eq!(result.organization_id, org);
            assert_eq!(claim_profile::execute_managed(claim()).await?.binding, result.binding);
            result.binding
        } else {
            claim_profile::execute(claim()).await?
        };
        let mut f = fs::OpenOptions::new()
            .create_new(true)
            .write(true)
            .mode(0o600)
            .open(store.profile_dir(p.id).join("server-binding.json"))
            .unwrap();
        f.write_all(&serde_json::to_vec(&remote).unwrap()).unwrap();
        f.sync_all().unwrap();
        let req = if let Some(csr) = &csr {
            store
                .configure_bootstrap_tls(p.id, org_uuid, &issuer_origin, &gateway_origin)
                .unwrap();
            assert_eq!(
                store.managed_config(p.id).unwrap().unwrap().gateway_origin.as_deref(),
                Some(gateway_origin.as_str())
            );
            let req = store.prepare_initial_managed(p.id, csr.generation).unwrap();
            let expected_digest = roxi_agent::connections::bootstrap::csr_digest(csr).unwrap();
            let request_id = req.request_id.to_string();
            assert_eq!(
                db::query!(
                    "SELECT csr_digest FROM device_certificate_approvals WHERE request_id=CAST({request_id} AS uuid)"
                )
                .scalar::<String>()
                .await?,
                Some(expected_digest)
            );
            req
        } else {
            store.configure_managed_tls(p.id, org_uuid, &issuer_origin).unwrap();
            store.prepare_managed(p.id).unwrap()
        };
        assert_eq!(store.prepare_managed(p.id).unwrap().request_id, req.request_id);
        let input: IssueRequest = serde_json::from_value(serde_json::to_value(&req).unwrap()).unwrap();
        let other = if user.id == a.id { b.id } else { a.id };
        assert!(issue_certificate::approve(other, &input).await.is_err());
        if !automated {
            assert!(ensure_certificate(&store, p.id).await.is_err());
            let approval_path = format!("/organizations/{org}/certificates/approve");
            let body = serde_json::to_string(&input).unwrap();
            #[cfg(feature = "qa-restricted-runtime")]
            if integrated {
                let action =
                    |status| serde_json::json!({"action":"approve","organization":org,"request":input,"status":status});
                integrated_runtime::certificate_management(&a.email, action(403)).await;
                integrated_runtime::certificate_management(&user.email, action(302)).await;
                integrated_runtime::certificate_management(&user.email, action(409)).await;
            } else {
                app.post(&approval_path)
                    .acting_as(user)
                    .form([("request_json", body.as_str())])
                    .await
                    .assert_redirect_to(format!("/organizations/{org}/monitoring"));
            }
            #[cfg(not(feature = "qa-restricted-runtime"))]
            app.post(&approval_path)
                .acting_as(user)
                .form([("request_json", body.as_str())])
                .await
                .assert_redirect_to(format!("/organizations/{org}/monitoring"));
        }

        // Simulate lost response: first issue without local activation, then retry same request.
        let tls = profile_tls(&store, p.id).unwrap();
        let client = CredentialClient::new(&issuer_origin, (*tls).clone()).unwrap();
        let first = client.issue_managed(&store, p.id, &req).await.unwrap();
        assert_eq!(first.chain_hex.len(), 1);
        assert!(store.tls_expiry(p.id).unwrap().is_none());
        assert!(ensure_certificate(&store, p.id).await.unwrap());
        assert_eq!(store.tls_status(p.id).unwrap().unwrap().fingerprint, first.fingerprint);
        assert!(store.pending_managed(p.id).unwrap().is_none());
        assert!(store.tls_expiry(p.id).unwrap().unwrap().renewal_due);
        assert!(create_challenge::execute(&remote.device_id).await.is_err());
        ids.push(p.id);
        remote_ids.push(remote.device_id);
    }
    let aid = ids[0];
    let bid = ids[1];
    let da = &remote_ids[0];
    let device_b = &remote_ids[1];
    let tls_a = profile_tls(&store, aid).unwrap();
    let tls_b = profile_tls(&store, bid).unwrap();
    let client_a = CredentialClient::new(&issuer_origin, (*tls_a).clone()).unwrap();
    let client_b = CredentialClient::new(&issuer_origin, (*tls_b).clone()).unwrap();
    let access_a = client_a.refresh_managed(&store, aid).await.unwrap();
    let access_b = client_b.refresh_managed(&store, bid).await.unwrap();
    assert!(client_b.refresh_managed(&store, aid).await.is_err());
    // Real mTLS read pilot, with actual PostgreSQL intents and scoped local file reads.
    use app::domains::{
        jobs::{
            actions::{cancel_intent, create_intent, show_receipt},
            dto::intent::{CreateIntent, Operation},
        },
        projects::actions::{create_project, create_workspace, manage_binding, manage_grant, manage_member},
    };
    use roxi_agent::{
        connections::managed_read::ManagedReadSession,
        jobs::{managed_pilot::ManagedReadPilot, supervisor::ReadSupervisor},
        scheduler::Scope,
    };
    let root_a = dir.0.join("workspace-a");
    let root_b = dir.0.join("workspace-b");
    fs::create_dir(&root_a).unwrap();
    fs::create_dir(&root_b).unwrap();
    fs::write(root_a.join("read.txt"), "alpha scoped result").unwrap();
    fs::write(root_b.join("read.txt"), "beta scoped result").unwrap();
    let pa = create_project::execute(a.id, &org, "Read A").await?;
    let pb = create_project::execute(a.id, &org, "Read B").await?;
    manage_member::set(a.id, &org, &pb, &b.id.to_string(), "developer").await?;
    let work_a = create_workspace::execute(a.id, &org, &pa, "A").await?;
    let work_b = create_workspace::execute(a.id, &org, &pb, "B").await?;
    let bind_a = manage_binding::create(a.id, &org, &pa, &work_a, da, root_a.to_str().unwrap()).await?;
    let bind_b = manage_binding::create(a.id, &org, &pb, &work_b, device_b, root_b.to_str().unwrap()).await?;
    manage_grant::set(a.id, &org, &pa, &bind_a, &a.id.to_string(), "read").await?;
    manage_grant::set(a.id, &org, &pb, &bind_b, &b.id.to_string(), "read").await?;
    let read_input = |binding: &str| CreateIntent {
        binding_id: binding.into(),
        request_id: Uuid::new_v4().to_string(),
        operation: Operation::ReadFile {
            path: "read.txt".into(),
            offset: None,
            length: None,
        },
    };
    let ja = create_intent::execute(a.id, &org, &pa, read_input(&bind_a)).await?;
    let jb = create_intent::execute(b.id, &org, &pb, read_input(&bind_b)).await?;
    let jid_a = Uuid::parse_str(&ja.id).unwrap();
    let jid_b = Uuid::parse_str(&jb.id).unwrap();
    let sa = ManagedReadSession::connect(&store, aid, &access_a, tls_a.clone())
        .await
        .unwrap();
    let sb = ManagedReadSession::connect(&store, bid, &access_b, tls_b.clone())
        .await
        .unwrap();
    let execution = match std::env::var_os("ROXI_NATIVE_QA_BINARY") {
        Some(binary) => ReadSupervisor::isolated_local(store, std::path::Path::new(&binary)).unwrap(),
        None => ReadSupervisor::local_read(store).unwrap(),
    };
    let admission = execution.local_admission().unwrap();
    let mut pilot = ManagedReadPilot::new(execution);
    assert_eq!(pilot.attach(sa).await.unwrap().reconciled, 0);
    assert_eq!(pilot.attach(sb).await.unwrap().reconciled, 0);
    #[cfg(feature = "mcp-for-laravel-rust")]
    {
        Box::pin(setup_mcp_machine_context(&a, &org, &pa, &pb, da, device_b)).await?;
        #[cfg(feature = "local-mcp-oauth")]
        if std::env::var_os("ROXI_QA_PROCESS_ONLY").is_some() {
            #[cfg(feature = "qa-mutation-faults")]
            if std::env::var_os("ROXI_QA_PROCESS_RECOVERY").is_some() {
                // Keep the large fault fixture on a separate application task.
                let (state, binary, actor, org, project, workspace, binding, root, faults) = (
                    dir.0.join("state"),
                    std::path::PathBuf::from(std::env::var_os("ROXI_NATIVE_QA_BINARY").expect("explicit QA binary")),
                    a.clone(),
                    org.clone(),
                    pa.clone(),
                    work_a.clone(),
                    bind_a.clone(),
                    root_a.clone(),
                    faults.clone(),
                );
                let app = app.clone();
                if std::env::var("ROXI_QA_PROCESS_RECOVERY").is_ok_and(|v| v.starts_with("mixed_")) {
                    let (other, other_project, other_workspace, other_binding, other_root) =
                        (b.id, pb.clone(), work_b.clone(), bind_b.clone(), root_b.clone());
                    #[cfg(feature = "qa-restricted-runtime")]
                    if matches!(
                        std::env::var("ROXI_QA_PROCESS_RECOVERY").as_deref(),
                        Ok("mixed_ipc"
                            | "mixed_ipc_prepared"
                            | "mixed_ipc_ack"
                            | "mixed_ipc_drain"
                            | "mixed_ipc_output"
                            | "mixed_ipc_executable"
                            | "mixed_ipc_files")
                    ) {
                        Box::pin(ipc_mixed_fixture(
                            &app,
                            pilot,
                            admission,
                            aid,
                            bid,
                            &actor,
                            other,
                            &org,
                            &project,
                            &workspace,
                            &binding,
                            &other_project,
                            &other_workspace,
                            &other_binding,
                            &root,
                            &other_root,
                            &state,
                            &binary,
                        ))
                        .await?;
                        http.abort();
                        relay.abort();
                        let services = services.expect("independent combined services");
                        integrated_runtime::cli("roxi_qa_web", &["roxi:queue-probe"]).await;
                        integrated_runtime::cli(
                            "roxi_qa_worker",
                            &[
                                "queue:work",
                                "database",
                                "--queue",
                                "diagnostics",
                                "--sleep",
                                "1",
                                "--concurrency",
                                "1",
                                "--stop-when-empty",
                            ],
                        )
                        .await;
                        db::query!("INSERT INTO device_auth_challenges(device_id,nonce,expires_at) SELECT id,repeat('e',64),clock_timestamp()-interval '2 days' FROM devices LIMIT 1").insert().await?;
                        integrated_runtime::cli("roxi_qa_scheduler", &["roxi:prune-credentials"]).await;
                        services.stop().await;
                        return Ok(());
                    }
                    laravel::task::spawn(async move {
                        Box::pin(process_mixed_fixture(
                            &app,
                            pilot,
                            aid,
                            bid,
                            &actor,
                            other,
                            &org,
                            &project,
                            &workspace,
                            &binding,
                            &root,
                            &other_project,
                            &other_workspace,
                            &other_binding,
                            &other_root,
                            &state,
                            &binary,
                            faults,
                        ))
                        .await
                    })
                    .await
                    .unwrap()?;
                    http.abort();
                    relay.abort();
                    return Ok(());
                }
                laravel::task::spawn(async move {
                    Box::pin(process_recovery_fixture(
                        &app, pilot, aid, &actor, &org, &project, &workspace, &binding, &root, &state, &binary, faults,
                    ))
                    .await
                })
                .await
                .unwrap()?;
                http.abort();
                relay.abort();
                #[cfg(feature = "qa-restricted-runtime")]
                if let Some(services) = services {
                    integrated_runtime::cli("roxi_qa_web", &["roxi:queue-probe"]).await;
                    integrated_runtime::cli(
                        "roxi_qa_worker",
                        &[
                            "queue:work",
                            "database",
                            "--queue",
                            "diagnostics",
                            "--sleep",
                            "1",
                            "--concurrency",
                            "1",
                            "--stop-when-empty",
                        ],
                    )
                    .await;
                    db::query!("INSERT INTO device_auth_challenges(device_id,nonce,expires_at) SELECT id,repeat('e',64),clock_timestamp()-interval '2 days' FROM devices LIMIT 1").insert().await?;
                    integrated_runtime::cli("roxi_qa_scheduler", &["roxi:prune-credentials"]).await;
                    services.stop().await;
                }
                return Ok(());
            }
            Box::pin(process_oauth_fixture(
                &app,
                pilot,
                aid,
                bid,
                &a,
                &org,
                &pa,
                &work_a,
                &bind_a,
                &root_a,
                &root_b,
                &dir.0.join("state"),
                &access_a,
                &access_b,
                tls_a.clone(),
                tls_b.clone(),
            ))
            .await?;
            http.abort();
            relay.abort();
            return Ok(());
        }
        #[cfg(feature = "local-mcp-oauth")]
        if std::env::var_os("ROXI_QA_DIRECTORY_ONLY").is_some() {
            assert!(
                mutation_qa && local_oauth_qa(),
                "directory QA requires native and local OAuth pilot"
            );
            Box::pin(directory_oauth_fixture(
                &app,
                pilot,
                aid,
                bid,
                &a,
                &org,
                &pa,
                &work_a,
                &bind_a,
                &root_a,
                &root_b,
                &dir.0.join("state"),
                &access_a,
                tls_a.clone(),
                admission,
            ))
            .await?;
            http.abort();
            relay.abort();
            return Ok(());
        }

        if !local_oauth_qa() {
            Box::pin(authenticated_mcp_runner_fixture(
                &app, &mut pilot, aid, bid, &a, &b, &org, &pa, &pb, &work_a, &work_b, da, device_b, &root_a, &root_b,
                admission,
            ))
            .await?;
        }
    }

    assert!(pilot.offer(aid, jid_b).await.is_err());
    assert!(pilot.offer(bid, jid_a).await.is_err());
    let oa = pilot.offer(aid, jid_a).await.unwrap();
    let ob = pilot.offer(bid, jid_b).await.unwrap();
    assert!(pilot.approve(aid, oa.clone(), &root_b).await.is_err());
    pilot.approve(aid, oa, &root_a).await.unwrap();
    pilot.approve(bid, ob, &root_b).await.unwrap();
    pilot.tick(admission).await.unwrap();
    assert_eq!(pilot.counts(), (0, 2));
    timeout(Duration::from_secs(12), async {
        while pilot.has_pending() {
            pilot.tick(admission).await.unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    let ra = show_receipt::execute(a.id, &org, &pa, &ja.id).await?;
    let rb = show_receipt::execute(b.id, &org, &pb, &jb.id).await?;
    assert!(ra.stdout.contains("alpha scoped result"));
    assert!(rb.stdout.contains("beta scoped result"));
    assert!(!ra.stdout.contains("beta scoped result"));
    assert!(show_receipt::execute(b.id, &org, &pa, &ja.id).await.is_err());

    // Cancellation is nonterminal until the exact agent acknowledges a local terminal receipt.
    let ca_job = create_intent::execute(a.id, &org, &pa, read_input(&bind_a)).await?;
    let cb_job = create_intent::execute(b.id, &org, &pb, read_input(&bind_b)).await?;
    let ca_id = Uuid::parse_str(&ca_job.id).unwrap();
    let cb_id = Uuid::parse_str(&cb_job.id).unwrap();
    let ca_offer = pilot.offer(aid, ca_id).await.unwrap();
    let cb_offer = pilot.offer(bid, cb_id).await.unwrap();
    pilot.approve(aid, ca_offer.clone(), &root_a).await.unwrap();
    pilot.approve(bid, cb_offer, &root_b).await.unwrap();
    assert!(
        pilot
            .cancel(
                Scope {
                    profile: bid,
                    project: ca_offer.project_id
                },
                ca_id
            )
            .is_err()
    );
    assert!(cancel_intent::execute(b.id, &org, &pa, &ca_job.id).await.is_err());
    cancel_intent::execute(a.id, &org, &pa, &ca_job.id).await?;
    assert_eq!(
        db::query!("SELECT state FROM remote_job_intents WHERE id=CAST({ca_job.id} AS uuid)")
            .scalar::<String>()
            .await?,
        Some("claimed".into())
    );
    tokio::time::sleep(Duration::from_millis(1100)).await;
    timeout(Duration::from_secs(12), async {
        while pilot.has_pending() {
            pilot.tick(admission).await.unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        db::query!("SELECT state FROM remote_job_intents WHERE id=CAST({ca_job.id} AS uuid)")
            .scalar::<String>()
            .await?,
        Some("cancelled".into())
    );
    assert!(show_receipt::execute(a.id, &org, &pa, &ca_job.id).await.is_err());
    assert!(
        show_receipt::execute(b.id, &org, &pb, &cb_job.id)
            .await?
            .stdout
            .contains("beta scoped result")
    );
    assert_eq!(db::query!("SELECT count(*) FROM remote_job_intent_events WHERE intent_id=CAST({ca_job.id} AS uuid) AND event IN ('cancel_requested','cancelled')").scalar::<i64>().await?,Some(2));
    pilot.shutdown().await.unwrap();
    drop(pilot);
    let store = Store::open(&dir.0.join("state")).unwrap();

    let store = Box::pin(managed_daemon_read_fixture(
        store,
        &dir.0.join("state"),
        aid,
        bid,
        &access_a,
        tls_a.clone(),
        &a,
        &b,
        &org,
        &pa,
        &pb,
        &root_a,
        &root_b,
        &bind_a,
        &bind_b,
    ))
    .await?;
    #[cfg(feature = "mcp-for-laravel-rust")]
    let store = if mutation_qa {
        let access_a = client_a.refresh_managed(&store, aid).await.unwrap();
        let access_b = client_b.refresh_managed(&store, bid).await.unwrap();
        let store = Box::pin(authenticated_mutation_fixture(
            &app,
            store,
            &dir.0.join("state"),
            aid,
            bid,
            &access_a,
            &access_b,
            tls_a.clone(),
            tls_b.clone(),
            &a,
            &org,
            &pa,
            &work_a,
            &bind_a,
            da,
            &root_a,
            &root_b,
        ))
        .await?;
        // A separate application-context task owns the mixed-lane fixture.
        // Its large future is not nested inside the OAuth/owner fixture.
        let (state, binary, actor, org, project, workspace, root, other_root, ta, tb, faults) = (
            dir.0.join("state"),
            std::path::PathBuf::from(std::env::var_os("ROXI_NATIVE_QA_BINARY").unwrap()),
            a.id,
            org.clone(),
            pa.clone(),
            work_a.clone(),
            root_a.clone(),
            root_b.clone(),
            tls_a.clone(),
            tls_b.clone(),
            faults.clone(),
        );
        laravel::task::spawn(async move {
            Box::pin(mixed_mutation_fixture(
                store,
                &state,
                &binary,
                aid,
                bid,
                &access_a,
                &access_b,
                ta,
                tb,
                actor,
                &org,
                &project,
                &workspace,
                &root,
                &other_root,
                faults,
            ))
            .await
        })
        .await
        .unwrap()?
    } else {
        store
    };
    #[cfg(feature = "local-mcp-oauth")]
    if local_oauth_qa() {
        assert!(mutation_qa, "OAuth mutation QA requires actual native mutation opt-in");
        http.abort();
        relay.abort();
        println!("Local OAuth PKCE token to actual managed native Write/Edit and receipt acceptance passed");
        return Ok(());
    }
    // The daemon refreshed the credentials; use a fresh pair for existing heartbeat/renewal tests.
    let access_a = client_a.refresh_managed(&store, aid).await.unwrap();
    let access_b = client_b.refresh_managed(&store, bid).await.unwrap();

    let mut ws_a = connect(addr, tls_a.clone(), access_a.token.as_str()).await;
    let wa = welcome(&mut ws_a).await;
    beat(&mut ws_a, &wa, 1).await;
    let mut ws_b = connect(addr, tls_b.clone(), access_b.token.as_str()).await;
    let wb = welcome(&mut ws_b).await;
    beat(&mut ws_b, &wb, 1).await;
    let mut wrong = connect(addr, tls_a.clone(), access_b.token.as_str()).await;
    closed(&mut wrong).await;
    beat(&mut ws_a, &wa, 2).await;
    beat(&mut ws_b, &wb, 2).await;
    // Auto renewal due: real mTLS + signed fresh CSR; no human approval for this renewal.
    let old = store.tls_status(aid).unwrap().unwrap().fingerprint;
    let old_b = store.tls_status(bid).unwrap().unwrap().fingerprint;
    assert!(ensure_certificate(&store, aid).await.unwrap());
    let new = store.tls_status(aid).unwrap().unwrap().fingerprint;
    assert_ne!(old, new);
    assert_eq!(store.tls_status(bid).unwrap().unwrap().fingerprint, old_b);
    closed(&mut ws_a).await;
    beat(&mut ws_b, &wb, 3).await;
    assert!(client_a.refresh_managed(&store, aid).await.is_err());
    let tls_new = profile_tls(&store, aid).unwrap();
    let fresh = CredentialClient::new(&issuer_origin, (*tls_new).clone())
        .unwrap()
        .refresh_managed(&store, aid)
        .await
        .unwrap();
    let mut ws_new = connect(addr, tls_new.clone(), fresh.token.as_str()).await;
    let w = welcome(&mut ws_new).await;
    beat(&mut ws_new, &w, 1).await;
    assert_eq!(
        db::query!("SELECT count(*) FROM device_certificate_issuances WHERE device_id=CAST({da} AS uuid)")
            .scalar::<i64>()
            .await?,
        Some(2)
    );
    assert_eq!(
        db::query!("SELECT count(*) FROM device_certificate_issuances WHERE device_id=CAST({device_b} AS uuid)")
            .scalar::<i64>()
            .await?,
        Some(1)
    );
    assert_eq!(
        db::query!("SELECT issuance_reason FROM device_certificate_issuances WHERE fingerprint={new}")
            .scalar::<String>()
            .await?,
        Some("renewal".into())
    );
    // Expiration fence even before socket closes. Recovery requires exact owner approval.
    db::query!("UPDATE device_certificate_pins SET not_after=extract(epoch from clock_timestamp())::bigint-1 WHERE fingerprint={new}").update().await?;
    closed(&mut ws_new).await;
    beat(&mut ws_b, &wb, 4).await;
    let rows = app::domains::monitoring::actions::overview::execute(a.id, &org).await?;
    assert!(
        rows.iter()
            .any(|r| r.device_id == *da && r.certificate_state == "expired" && !r.online)
    );
    assert!(
        rows.iter()
            .any(|r| r.device_id == *device_b && r.certificate_state == "renewal_due" && r.online)
    );
    let request = store.prepare_managed(aid).unwrap();
    let input: IssueRequest = serde_json::from_value(serde_json::to_value(&request).unwrap()).unwrap();
    assert!(ensure_certificate(&store, aid).await.is_err());
    issue_certificate::approve(a.id, &input).await?;
    assert!(ensure_certificate(&store, aid).await.unwrap());
    assert_eq!(
        db::query!("SELECT count(*) FROM device_certificate_issuances WHERE device_id=CAST({da} AS uuid)")
            .scalar::<i64>()
            .await?,
        Some(3)
    );
    // The mTLS profile has a bounded failed-proof budget. Invalid signatures are
    // persisted (rather than rolled back) and the fifth attempt consumes the challenge.
    let recovered_tls = profile_tls(&store, aid).unwrap();
    let recovered_client = CredentialClient::new(&issuer_origin, (*recovered_tls).clone()).unwrap();
    let recovered_access = recovered_client.refresh_managed(&store, aid).await.unwrap();
    let mut recovered_socket = connect(addr, recovered_tls.clone(), recovered_access.token.as_str()).await;
    let recovered_welcome = welcome(&mut recovered_socket).await;
    beat(&mut recovered_socket, &recovered_welcome, 1).await;
    let active_fp = store.tls_status(aid).unwrap().unwrap().fingerprint;
    let bad_challenge = managed_credentials::challenge(da, &active_fp).await?;
    let invalid_signature = "00".repeat(64);
    for _ in 0..5 {
        assert!(
            managed_credentials::exchange(&bad_challenge.challenge_id, &invalid_signature, &active_fp)
                .await
                .is_err()
        );
    }
    assert_eq!(
        db::query!("SELECT attempts FROM device_auth_challenges WHERE id=CAST({bad_challenge.challenge_id} AS uuid)")
            .scalar::<i16>()
            .await?,
        Some(5)
    );
    assert_eq!(db::query!("SELECT consumed_at IS NOT NULL FROM device_auth_challenges WHERE id=CAST({bad_challenge.challenge_id} AS uuid)").scalar::<bool>().await?,Some(true));

    // Revocation consumes every outstanding approval/challenge and credential and
    // leaves a durable actor-attributed audit record in the same transaction.
    let pending = store.prepare_managed(aid).unwrap();
    let pending_input: IssueRequest = serde_json::from_value(serde_json::to_value(&pending).unwrap()).unwrap();
    issue_certificate::approve(a.id, &pending_input).await?;
    let outstanding = managed_credentials::challenge(da, &active_fp).await?;
    certificate_pins::revoke(a.id, &org, da, &active_fp).await?;
    assert_eq!(db::query!("SELECT consumed_at IS NOT NULL FROM device_certificate_approvals WHERE request_id=CAST({pending.request_id} AS uuid)").scalar::<bool>().await?,Some(true));
    assert_eq!(db::query!("SELECT consumed_at IS NOT NULL FROM device_auth_challenges WHERE id=CAST({outstanding.challenge_id} AS uuid)").scalar::<bool>().await?,Some(true));
    assert_eq!(db::query!("SELECT revoked_at IS NOT NULL FROM device_credentials WHERE device_id=CAST({da} AS uuid) ORDER BY created_at DESC LIMIT 1").scalar::<bool>().await?,Some(true));
    assert_eq!(
        db::query!(
            "SELECT count(*) FROM device_certificate_revocations WHERE fingerprint={active_fp} AND revoked_by={a.id}"
        )
        .scalar::<i64>()
        .await?,
        Some(1)
    );
    closed(&mut recovered_socket).await;

    let path = "/api/agent/v1/auth/identity";
    app.get(path)
        .header("authorization", format!("Bearer {}", access_b.token.as_str()))
        .await
        .assert_status(401);
    // Actual wall-clock expiration, not a SQL-only timestamp adjustment.
    let short = Arc::new(NativeIssuer::from_private_directory(&online)?.with_test_validity(5)?);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let short_origin = format!("https://localhost:{}", listener.local_addr().unwrap().port());
    let short_http = laravel::task::spawn(issuer_http::serve(listener, short, server_chain(), server_key()));
    let c = User::factory().create().await?;
    let cid = c.id;
    db::query!(
        "INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({org} AS uuid),{cid},'member')"
    )
    .insert()
    .await?;
    let p = store.create(&gateway_origin, "Expiry fixture").unwrap();
    store.set_trust_anchor(p.id, &ca).unwrap();
    let g = begin_profile::execute(BeginProfile {
        installation_id: install.clone(),
        display_name: p.label.clone(),
        public_key: p.public_key.clone(),
    })
    .await?;
    approve_profile::execute(
        c.id,
        ApproveEnrollment {
            organization_id: org.clone(),
            code: g.code,
            fingerprint: g.fingerprint,
        },
    )
    .await?;
    let proof = claim_profile::proof_message(&g.enrollment_id, &install, &g.claim_secret);
    let remote = claim_profile::execute(ClaimEnrollment {
        enrollment_id: g.enrollment_id,
        claim_secret: g.claim_secret,
        signature: store.sign(p.id, proof.as_bytes()).unwrap(),
    })
    .await?;
    let mut f = fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .mode(0o600)
        .open(store.profile_dir(p.id).join("server-binding.json"))
        .unwrap();
    f.write_all(&serde_json::to_vec(&remote).unwrap()).unwrap();
    f.sync_all().unwrap();
    store.configure_managed_tls(p.id, org_uuid, &short_origin).unwrap();
    let pending = store.prepare_managed(p.id).unwrap();
    let req: IssueRequest = serde_json::from_value(serde_json::to_value(&pending).unwrap()).unwrap();
    issue_certificate::approve(c.id, &req).await?;
    assert!(ensure_certificate(&store, p.id).await.unwrap());
    let before = store.tls_expiry(p.id).unwrap().unwrap();
    assert!(!before.expired);
    tokio::time::sleep(Duration::from_secs(6)).await;
    assert!(store.tls_expiry(p.id).unwrap().unwrap().expired);
    assert!(profile_tls(&store, p.id).is_err());
    assert!(ensure_certificate(&store, p.id).await.is_err());
    let pending = store.prepare_managed_recovery(p.id, Some(before.fingerprint)).unwrap();
    let req: IssueRequest = serde_json::from_value(serde_json::to_value(&pending).unwrap()).unwrap();
    assert!(ensure_certificate(&store, p.id).await.is_err());
    issue_certificate::approve(c.id, &req).await?;
    assert!(ensure_certificate(&store, p.id).await.unwrap());
    assert!(!store.tls_expiry(p.id).unwrap().unwrap().expired);
    let tls = profile_tls(&store, p.id).unwrap();
    let token = CredentialClient::new(&short_origin, (*tls).clone())
        .unwrap()
        .refresh_managed(&store, p.id)
        .await
        .unwrap();
    let mut recovered = connect(addr, tls, token.token.as_str()).await;
    let welcome = welcome(&mut recovered).await;
    beat(&mut recovered, &welcome, 1).await;
    beat(&mut ws_b, &wb, 5).await;
    // Ten successful challenge exchanges per device/minute are allowed; the
    // eleventh is rate-limited even though prior challenges were consumed.
    let recent=db::query!("SELECT count(*) FROM device_auth_challenges WHERE device_id=CAST({device_b} AS uuid) AND created_at>clock_timestamp()-interval '1 minute'").scalar::<i64>().await?.unwrap_or(0);
    assert!((1..=10).contains(&recent));
    for _ in recent..10 {
        client_b.refresh_managed(&store, bid).await?;
    }
    assert!(matches!(
        client_b.refresh_managed(&store, bid).await,
        Err(roxi_agent::Error::Capacity)
    ));
    short_http.abort();
    http.abort();
    relay.abort();
    Ok(())
}

async fn managed_daemon_read_fixture(
    store: roxi_agent::profiles::Store,
    state_root: &std::path::Path,
    aid: Uuid,
    bid: Uuid,
    access_a: &roxi_agent::connections::credentials::Access,
    tls_a: Arc<rustls::ClientConfig>,
    a: &User,
    b: &User,
    org: &str,
    pa: &str,
    pb: &str,
    root_a: &std::path::Path,
    root_b: &std::path::Path,
    bind_a: &str,
    bind_b: &str,
) -> laravel::Result<roxi_agent::profiles::Store> {
    use app::domains::jobs::{
        actions::{create_intent, show_receipt},
        dto::intent::{CreateIntent, Operation},
    };
    use roxi_agent::{
        connections::managed_read::ManagedReadSession,
        jobs::supervisor::ReadSupervisor,
        profiles::Store,
        scheduler::{Admission, Scope},
    };
    use std::fs;
    let read_input = |binding: &str| CreateIntent {
        binding_id: binding.into(),
        request_id: Uuid::new_v4().to_string(),
        operation: Operation::ReadFile {
            path: "read.txt".into(),
            offset: None,
            length: None,
        },
    };
    let admission = Admission {
        disk_free: Some(1_000_000_000),
        isolation_verified: true,
        memory_available: Some(1_000_000_000),
        min_memory_available: 1,
    };
    // A real local daemon control socket, using the same daemon loop as the CLI.
    use roxi_agent::daemon::{
        control::{self, Request as LocalRequest},
        read_pilot::Request as PilotRequest,
    };
    let replay_job = create_intent::execute(a.id, &org, &pa, read_input(&bind_a)).await?;
    let replay_id = Uuid::parse_str(&replay_job.id).unwrap();
    let mut old_session = ManagedReadSession::connect(&store, aid, &access_a, tls_a.clone())
        .await
        .unwrap();
    let replay_offer = old_session.offer(replay_id).await.unwrap();
    let mut execution = ReadSupervisor::local_read(store).unwrap();
    execution
        .register(aid, old_session.principal(), &replay_offer, &root_a)
        .unwrap();
    let (lease, started) = old_session.claim(execution.store(), &replay_offer).await.unwrap();
    assert!(old_session.check(replay_id, lease.dispatch_id).await.unwrap());
    let dispatch = lease.dispatch_id;
    let identity = replay_offer.identity();
    let digest = replay_offer.supervised_digest(dispatch);
    let scope = Scope {
        profile: aid,
        project: replay_offer.project_id,
    };
    execution
        .submit(aid, old_session.principal(), replay_offer, lease, started)
        .await
        .unwrap();
    timeout(Duration::from_secs(8), async {
        loop {
            execution.pump(admission).await.unwrap();
            if execution.counts() == (0, 0) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    let receipt = execution.receipt(scope, identity, &digest).await.unwrap().unwrap();
    let wire = roxi_agent::jobs::read::wire(&receipt).unwrap();
    assert!(
        !old_session
            .complete(replay_id, dispatch, &wire)
            .await
            .unwrap()
            .duplicate
    );
    // Server committed; deliberately omit the durable local acknowledgement.
    // Reopening must replay the receipt, not read the file again.
    drop(old_session);
    drop(execution);
    let store = Store::open(state_root).unwrap();
    let mut original = ManagedReadSession::connect(&store, aid, access_a, tls_a.clone())
        .await
        .unwrap();
    let stale = create_intent::execute(a.id, org, pa, read_input(bind_a)).await?;
    let stale_id = Uuid::parse_str(&stale.id).unwrap();
    let offer = original.offer(stale_id).await.unwrap();
    let (lease, _) = original.claim(&store, &offer).await.unwrap();
    assert!(original.check(stale_id, lease.dispatch_id).await.unwrap());
    let mut replacement = ManagedReadSession::connect(&store, aid, access_a, tls_a.clone())
        .await
        .unwrap();
    assert!(replacement.check(stale_id, lease.dispatch_id).await.is_err());
    assert!(original.check(stale_id, lease.dispatch_id).await.is_err());
    assert!(replacement.claim(&store, &offer).await.is_err());
    let revoked = create_intent::execute(a.id, org, pa, read_input(bind_a)).await?;
    let revoked_id = Uuid::parse_str(&revoked.id).unwrap();
    let offer = replacement.offer(revoked_id).await.unwrap();
    let (revoked_lease, _) = replacement.claim(&store, &offer).await.unwrap();
    assert!(replacement.check(revoked_id, revoked_lease.dispatch_id).await.unwrap());
    app::domains::projects::actions::manage_grant::remove(a.id, org, pa, bind_a, &a.id.to_string()).await?;
    assert!(replacement.check(revoked_id, revoked_lease.dispatch_id).await.is_err());
    app::domains::projects::actions::manage_grant::set(a.id, org, pa, bind_a, &a.id.to_string(), "read").await?;
    // Advance only these isolated fixture leases into expiry; never redispatch.
    let stale_job = &stale.id;
    let revoked_job = &revoked.id;
    db::query!("UPDATE remote_job_intents SET lease_expires_at=clock_timestamp()-interval '1 second' WHERE id IN (CAST({stale_job} AS uuid),CAST({revoked_job} AS uuid))").update().await?;
    assert_eq!(app::domains::jobs::actions::read_lease::expire().await?, 2);
    assert!(replacement.offer(stale_id).await.is_err());
    assert!(replacement.offer(revoked_id).await.is_err());
    drop(replacement);
    drop(original);
    drop(store);

    fs::write(root_a.join("read.txt"), "changed after receipt").unwrap();
    let root = state_root.to_path_buf();
    let daemon_root = root.clone();
    let (stop, rx) = tokio::sync::oneshot::channel::<()>();
    // Opt-in test run uses the same real isolated backend as the CLI; the
    // normal suite remains runnable without user systemd/Landlock.
    let native_binary = std::env::var_os("ROXI_NATIVE_QA_BINARY").map(std::path::PathBuf::from);
    let daemon = laravel::task::spawn(async move {
        let shutdown = async {
            let _ = rx.await;
        };
        match native_binary {
            Some(binary) => roxi_agent::daemon::run_isolated_read_pilot(&daemon_root, &binary, shutdown).await,
            None => roxi_agent::daemon::run_read_pilot_until(&daemon_root, shutdown).await,
        }
    });
    timeout(Duration::from_secs(8), async {
        while !root.join("control.sock").exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    async fn local(root: &std::path::Path, request: PilotRequest) -> control::Reply {
        control::request(root, &LocalRequest::ReadPilot { request })
            .await
            .unwrap()
    }
    async fn wait_state(root: &std::path::Path, profile_id: Uuid, state: &str) -> serde_json::Value {
        timeout(Duration::from_secs(12), async {
            loop {
                let r = local(root, PilotRequest::Status { profile_id }).await;
                if let Some(d) = r.data {
                    if d["state"] == state && d["busy"] == false {
                        return d;
                    }
                    assert_ne!(d["state"], "reconnect_required");
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        })
        .await
        .unwrap()
    }
    assert!(local(&root, PilotRequest::Open { profile_id: aid }).await.ok);
    assert!(local(&root, PilotRequest::Open { profile_id: bid }).await.ok);
    wait_state(&root, aid, "ready").await;
    wait_state(&root, bid, "ready").await;
    assert_eq!(
        show_receipt::execute(a.id, &org, &pa, &replay_job.id).await?.stdout,
        wire.stdout
    );
    assert_eq!(db::query!("SELECT count(*) FROM remote_job_intent_events WHERE intent_id=CAST({replay_job.id} AS uuid) AND event='succeeded'").scalar::<i64>().await?,Some(1));
    let new_a = create_intent::execute(a.id, &org, &pa, read_input(&bind_a)).await?;
    let new_b = create_intent::execute(b.id, &org, &pb, read_input(&bind_b)).await?;
    let new_a_id = Uuid::parse_str(&new_a.id).unwrap();
    let new_b_id = Uuid::parse_str(&new_b.id).unwrap();
    for (profile_id, job_id) in [(aid, new_a_id), (bid, new_b_id)] {
        assert!(local(&root, PilotRequest::Inspect { profile_id, job_id }).await.ok);
    }
    let aa = wait_state(&root, aid, "awaiting_consent").await;
    let bb = wait_state(&root, bid, "awaiting_consent").await;
    let consent_a = Uuid::parse_str(aa["consent"]["id"].as_str().unwrap()).unwrap();
    let consent_b = Uuid::parse_str(bb["consent"]["id"].as_str().unwrap()).unwrap();
    // A local nonce cannot be used without the explicit profile, exact root, and offer.
    assert!(
        !local(
            &root,
            PilotRequest::Approve {
                profile_id: aid,
                consent_id: consent_b,
                root: root_a.to_str().unwrap().into()
            }
        )
        .await
        .ok
    );
    assert!(
        local(
            &root,
            PilotRequest::Inspect {
                profile_id: aid,
                job_id: new_a_id
            }
        )
        .await
        .ok
    );
    let aa = wait_state(&root, aid, "awaiting_consent").await;
    let consent_a2 = Uuid::parse_str(aa["consent"]["id"].as_str().unwrap()).unwrap();
    assert_ne!(consent_a, consent_a2);
    assert!(
        local(
            &root,
            PilotRequest::Approve {
                profile_id: aid,
                consent_id: consent_a2,
                root: root_a.to_str().unwrap().into()
            }
        )
        .await
        .ok
    );
    assert!(
        local(
            &root,
            PilotRequest::Approve {
                profile_id: bid,
                consent_id: consent_b,
                root: root_b.to_str().unwrap().into()
            }
        )
        .await
        .ok
    );
    wait_state(&root, aid, "ready").await;
    wait_state(&root, bid, "ready").await;
    assert!(
        show_receipt::execute(a.id, &org, &pa, &new_a.id)
            .await?
            .stdout
            .contains("changed after receipt")
    );
    assert!(
        show_receipt::execute(b.id, &org, &pb, &new_b.id)
            .await?
            .stdout
            .contains("beta scoped result")
    );
    assert!(
        !local(
            &root,
            PilotRequest::Approve {
                profile_id: aid,
                consent_id: consent_a2,
                root: root_a.to_str().unwrap().into()
            }
        )
        .await
        .ok
    );
    stop.send(()).unwrap();
    timeout(Duration::from_secs(8), daemon).await.unwrap().unwrap().unwrap();
    let store = Store::open(&root).unwrap();
    let journal = roxi_agent::journal::Journal::open(&store.profile_dir(aid), aid)
        .await
        .unwrap();
    assert!(journal.unreconciled_receipts().await.unwrap().is_empty());
    assert_eq!(
        journal
            .audit(identity)
            .await
            .unwrap()
            .iter()
            .filter(|(_, e, _)| e == "running")
            .count(),
        1
    );
    journal.close().await;
    Ok(store)
}

#[cfg(feature = "mcp-for-laravel-rust")]
async fn setup_mcp_machine_context(
    a: &User,
    org: &str,
    pa: &str,
    pb: &str,
    da: &str,
    db_device: &str,
) -> laravel::Result<()> {
    use app::domains::projects::{actions::manage_machine, dto::context::MachineContextInput};
    manage_machine::set(
        a.id,
        org,
        pa,
        MachineContextInput {
            device_id: da.into(),
            alias: "app".into(),
            machine_role: "application".into(),
            environment: "testing".into(),
            description: Some("Read fixture".into()),
        },
    )
    .await?;
    manage_machine::set(
        a.id,
        org,
        pb,
        MachineContextInput {
            device_id: db_device.into(),
            alias: "db".into(),
            machine_role: "database".into(),
            environment: "testing".into(),
            description: None,
        },
    )
    .await?;
    Ok(())
}
#[cfg(feature = "mcp-for-laravel-rust")]
async fn authenticated_mcp_runner_fixture(
    app: &Application,
    pilot: &mut roxi_agent::jobs::managed_pilot::ManagedReadPilot,
    aid: Uuid,
    bid: Uuid,
    a: &User,
    b: &User,
    org: &str,
    pa: &str,
    pb: &str,
    wa: &str,
    wb: &str,
    da: &str,
    db_device: &str,
    root_a: &std::path::Path,
    root_b: &std::path::Path,
    admission: roxi_agent::scheduler::Admission,
) -> laravel::Result<()> {
    use app::domains::{identity::actions::mcp_pilot, quota::actions::request_quota};
    use laravel::testing::MakesHttpRequests;
    use serde_json::{Value, json};

    app::mcp::tools::read_pilot::register();
    let token_a = mcp_pilot::issue(a.id, org, true, 600).await?;
    let token_b = mcp_pilot::issue(b.id, org, true, 600).await?;
    let readonly = mcp_pilot::issue(a.id, org, false, 600).await?;
    let wrong_org = app::domains::organizations::actions::create_organization::execute(
        a.id,
        app::domains::organizations::dto::organization::CreateOrganization {
            name: "MCP other organization".into(),
        },
    )
    .await?;
    let other_token = mcp_pilot::issue(a.id, &wrong_org, true, 600).await?;
    let endpoint = "/api/mcp/projects";
    let call = async |token: &str, name: &str, args: Value| -> Value {
        let result = app
            .post(endpoint)
            .header("authorization", format!("Bearer {token}"))
            .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}}))
            .await;
        result.assert_ok();
        result.json()
    };
    let ok = |body: Value| -> Value {
        assert!(
            body.get("error").is_none() && body["result"]["isError"] != true,
            "MCP error: {body}"
        );
        body["result"]["structuredContent"].clone()
    };
    let denied = |body: Value| {
        assert!(
            body.get("error").is_some() || body["result"]["isError"] == true,
            "unexpected authorization: {body}"
        );
    };
    let list = json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}});
    app.post(endpoint).json(&list).await.assert_status(404);
    app.post(endpoint)
        .header("authorization", "Bearer invalid")
        .json(&list)
        .await
        .assert_status(404);
    let list_response = app
        .post(endpoint)
        .header("authorization", format!("Bearer {readonly}"))
        .json(&list)
        .await;
    list_response.assert_ok();
    let tools = list_response.json()["result"]["tools"].clone();
    assert!(tools.as_array().unwrap().iter().any(|t| t["name"] == "get_job_result"));
    assert!(
        !tools
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "read_file" || t["name"] == "start_search" || t["name"] == "cancel_job")
    );
    let projects = ok(call(&token_a, "list_projects", json!({})).await);
    assert!(projects["projects"].as_array().unwrap().iter().any(|p| p["id"] == pa));
    let context = ok(call(
        &token_a,
        "get_project_context",
        json!({"organization_id":org,"project":"Read A"}),
    )
    .await);
    assert_eq!(context["machines"][0]["alias"], "app");
    assert_eq!(context["machines"][0]["online"], true);
    denied(
        call(
            &token_b,
            "get_project_context",
            json!({"organization_id":org,"project":pa}),
        )
        .await,
    );
    denied(
        call(
            &other_token,
            "get_project_context",
            json!({"organization_id":org,"project":pa}),
        )
        .await,
    );
    let req_a = Uuid::new_v4().to_string();
    let req_b = Uuid::new_v4().to_string();
    let read = json!({"organization_id":org,"project":"Read A","machine":"app","workspace":wa,"request_id":req_a,"path":"read.txt"});
    let search = json!({"organization_id":org,"project":pb,"machine":"role:database","workspace":wb,"request_id":req_b,"paths":["read.txt"],"query":"beta scoped"});
    let before_a = request_quota::own_usage(a.id, org).await?.used;
    let before_b = request_quota::own_usage(b.id, org).await?.used;
    request_quota::configure(org, a.id, Some(before_a + 1), "day").await?;
    denied(call(&readonly, "read_file", read.clone()).await);
    denied(call(&token_b, "read_file", read.clone()).await);
    let mut traversal = read.clone();
    traversal["path"] = json!("../private");
    denied(call(&token_a, "read_file", traversal).await);
    let ra = ok(call(&token_a, "read_file", read.clone()).await);
    let rb = ok(call(&token_b, "start_search", search).await);
    let ja = ra["intent"]["id"].as_str().unwrap();
    let jb = rb["intent"]["id"].as_str().unwrap();
    assert_eq!(ra["intent"]["state"], "pending_approval");
    assert_eq!(rb["target"]["device_id"], db_device);
    assert_eq!(ra["target"]["device_id"], da);
    assert_eq!(ok(call(&token_a, "read_file", read.clone()).await)["intent"]["id"], ja);
    let mut over = read.clone();
    over["request_id"] = json!(Uuid::new_v4().to_string());
    let quota = call(&token_a, "read_file", over).await;
    assert!(quota.to_string().contains("request_quota_exhausted"));
    let args_a = json!({"organization_id":org,"project_id":pa,"job_id":ja});
    let args_b = json!({"organization_id":org,"project_id":pb,"job_id":jb});
    let pending = ok(call(&token_a, "get_job_result", args_a.clone()).await);
    assert_eq!(pending["status"]["state"], "pending_approval");
    assert!(pending["receipt"].is_null());
    denied(call(&token_b, "get_job_result", args_a.clone()).await);
    denied(call(&other_token, "get_job_status", args_a.clone()).await);
    denied(call(&token_b, "cancel_job", args_a.clone()).await);
    let ja_id = Uuid::parse_str(ja).unwrap();
    let jb_id = Uuid::parse_str(jb).unwrap();
    assert!(pilot.offer(bid, ja_id).await.is_err());
    let oa = pilot.offer(aid, ja_id).await.unwrap();
    let ob = pilot.offer(bid, jb_id).await.unwrap();
    pilot.approve(aid, oa, root_a).await.unwrap();
    pilot.approve(bid, ob, root_b).await.unwrap();
    timeout(Duration::from_secs(12), async {
        while pilot.has_pending() {
            pilot.tick(admission).await.unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    let result_a = ok(call(&token_a, "get_job_result", args_a.clone()).await);
    let result_b = ok(call(&token_b, "get_job_result", args_b.clone()).await);
    assert_eq!(result_a["status"]["state"], "succeeded");
    assert_eq!(result_b["status"]["state"], "succeeded");
    assert!(
        result_a["receipt"]["stdout"]
            .as_str()
            .unwrap()
            .contains("alpha scoped result")
    );
    assert!(
        result_b["receipt"]["stdout"]
            .as_str()
            .unwrap()
            .contains("beta scoped result")
    );
    assert!(
        !result_b["receipt"]["stdout"]
            .as_str()
            .unwrap()
            .contains("alpha scoped result")
    );
    assert_eq!(
        ok(call(&readonly, "get_job_result", args_a.clone()).await)["receipt"],
        result_a["receipt"]
    );
    let binding = rb["target"]["workspace"]["binding_id"].as_str().unwrap();
    app::domains::projects::actions::manage_grant::remove(a.id, org, pb, binding, &b.id.to_string()).await?;
    denied(call(&token_b, "get_job_result", args_b.clone()).await);
    denied(call(&token_b, "get_job_status", args_b).await);
    app::domains::projects::actions::manage_grant::set(a.id, org, pb, binding, &b.id.to_string(), "read").await?;
    assert_eq!(request_quota::own_usage(a.id, org).await?.used, before_a + 1);
    assert_eq!(request_quota::own_usage(b.id, org).await?.used, before_b + 1);
    request_quota::configure(org, a.id, None, "day").await?;
    // Cancel pending, then request cancellation of a claimed job via the MCP path.
    let mut cancel_input = read.clone();
    cancel_input["request_id"] = json!(Uuid::new_v4().to_string());
    let cancelled = ok(call(&token_a, "read_file", cancel_input.clone()).await);
    let cancel_args = json!({"organization_id":org,"project_id":pa,"job_id":cancelled["intent"]["id"]});
    assert_eq!(
        ok(call(&token_a, "cancel_job", cancel_args.clone()).await)["state"],
        "cancelled"
    );
    assert_eq!(
        ok(call(&token_a, "cancel_job", cancel_args).await)["state"],
        "cancelled"
    );
    cancel_input["request_id"] = json!(Uuid::new_v4().to_string());
    let claimed = ok(call(&token_a, "read_file", cancel_input).await);
    let jid = Uuid::parse_str(claimed["intent"]["id"].as_str().unwrap()).unwrap();
    let offer = pilot.offer(aid, jid).await.unwrap();
    pilot.approve(aid, offer, root_a).await.unwrap();
    let args = json!({"organization_id":org,"project_id":pa,"job_id":jid});
    let cancelling = ok(call(&token_a, "cancel_job", args.clone()).await);
    assert_eq!(cancelling["state"], "claimed");
    assert_eq!(cancelling["cancellation_requested"], true);
    tokio::time::sleep(Duration::from_millis(1100)).await;
    timeout(Duration::from_secs(12), async {
        while pilot.has_pending() {
            pilot.tick(admission).await.unwrap();
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(ok(call(&token_a, "get_job_status", args).await)["state"], "cancelled");
    let actor_b = b.id;
    db::query!("INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({wrong_org} AS uuid),{actor_b},'member')").insert().await?;
    let removed_token = mcp_pilot::issue(b.id, &wrong_org, true, 600).await?;
    assert!(mcp_pilot::authenticate(&removed_token).await?.is_some());
    db::query!(
        "DELETE FROM organization_memberships WHERE organization_id=CAST({wrong_org} AS uuid) AND user_id={actor_b}"
    )
    .delete()
    .await?;
    assert!(mcp_pilot::authenticate(&removed_token).await?.is_none());
    db::query!("INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({wrong_org} AS uuid),{actor_b},'member')").insert().await?;
    assert!(mcp_pilot::authenticate(&removed_token).await?.is_none());
    let principal = mcp_pilot::authenticate(&token_a).await?.unwrap();
    mcp_pilot::revoke(a.id, org, &principal.id).await?;
    app.post(endpoint)
        .header("authorization", format!("Bearer {token_a}"))
        .json(&list)
        .await
        .assert_status(404);
    let expiry = mcp_pilot::issue(a.id, org, true, 1).await?;
    tokio::time::sleep(Duration::from_millis(1100)).await;
    app.post(endpoint)
        .header("authorization", format!("Bearer {expiry}"))
        .json(&list)
        .await
        .assert_status(404);
    println!(
        "Authenticated MCP pilot: actual HTTP router, credential lookup, project read/search, managed mTLS Runner receipt, quota, cancellation, revocation and expiry passed"
    );
    Ok(())
}

#[cfg(feature = "mcp-for-laravel-rust")]
async fn authenticated_mutation_fixture(
    app: &Application,
    store: roxi_agent::profiles::Store,
    state: &std::path::Path,
    aid: Uuid,
    bid: Uuid,
    access_a: &roxi_agent::connections::credentials::Access,
    access_b: &roxi_agent::connections::credentials::Access,
    tls_a: Arc<rustls::ClientConfig>,
    tls_b: Arc<rustls::ClientConfig>,
    a: &User,
    org: &str,
    project: &str,
    workspace: &str,
    binding: &str,
    device: &str,
    root: &std::path::Path,
    other_root: &std::path::Path,
) -> laravel::Result<roxi_agent::profiles::Store> {
    use app::domains::{
        identity::actions::mcp_pilot,
        jobs::actions::{cancel_intent, get_project_job},
        projects::{
            actions::{manage_grant, manage_machine},
            dto::context::MachineContextInput,
        },
        quota::actions::request_quota,
    };
    use laravel::testing::MakesHttpRequests;
    use roxi_agent::{
        connections::managed_mutation::ManagedMutationSession, filesystem::Workspace,
        jobs::mutation::LocalMutationOwner, journal::TerminalState, process::mutation_worker::MutationControl,
    };
    use serde_json::{Value, json};
    use std::{fs, os::unix::fs::PermissionsExt};
    let binary =
        std::path::PathBuf::from(std::env::var_os("ROXI_NATIVE_QA_BINARY").expect("explicit native QA binary"));
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    manage_grant::set(a.id, org, project, binding, &a.id.to_string(), "write").await?;
    #[cfg(feature = "local-mcp-oauth")]
    let oauth = if local_oauth_qa() {
        Some(Box::pin(issue_local_mutation_token(app, a, org)).await?)
    } else {
        None
    };
    #[cfg(not(feature = "local-mcp-oauth"))]
    let oauth: Option<String> = None;
    let (token, endpoint) = if let Some(token) = oauth {
        app::mcp::tools::read_pilot::register_oauth();
        (token, "/api/mcp/projects")
    } else {
        app::mcp::tools::mutation_pilot::register();
        (
            mcp_pilot::issue_mutation(a.id, org, 600).await?,
            "/api/mcp/filesystem-mutations",
        )
    };
    let owner = LocalMutationOwner::new(store, &binary).unwrap();
    let connect = async || {
        Box::pin(ManagedMutationSession::connect(
            owner.store(),
            aid,
            access_a,
            tls_a.clone(),
        ))
        .await
        .unwrap()
    };
    let mut session = connect().await;
    let call = async |name: &str, args: Value| -> Value {
        let r = qa_http(
            app.post(endpoint)
                .header("authorization", format!("Bearer {token}"))
                .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}})),
        )
        .await;
        r.assert_ok();
        let body = r.json();
        assert!(
            body.get("error").is_none() && body["result"]["isError"] != true,
            "MCP mutation request rejected"
        );
        body["result"]["structuredContent"].clone()
    };
    let args = json!({"organization_id":org,"project":project,"machine":"app","workspace":workspace,
        "request_id":Uuid::new_v4().to_string(),"path":"created.txt","content":"سلام Roxi"});
    let before = request_quota::own_usage(a.id, org).await?.used;
    let created = Box::pin(call("write_file", args.clone())).await;
    let job = Uuid::parse_str(created["intent"]["id"].as_str().unwrap()).unwrap();
    let jid = job.to_string();
    assert_eq!(created["intent"]["state"], "pending_approval");
    assert_eq!(call("write_file", args.clone()).await["intent"]["id"], jid);
    assert!(!root.join("created.txt").exists());
    let mut foreign = Box::pin(ManagedMutationSession::connect(
        owner.store(),
        bid,
        access_b,
        tls_b.clone(),
    ))
    .await
    .unwrap();
    assert!(foreign.offer(job).await.is_err());
    drop(foreign);
    let offer = session.offer(job).await.unwrap();
    assert!(
        Box::pin(owner.execute_managed(session, offer.clone(), other_root, Arc::new(MutationControl::default())))
            .await
            .is_err()
    );
    session = connect().await;
    let offer = session.offer(job).await.unwrap();
    assert!(
        Box::pin(owner.execute_managed_with_approval(
            session,
            offer,
            root,
            Arc::new(MutationControl::default()),
            |_| Err(roxi_agent::Error::Authentication)
        ))
        .await
        .is_err()
    );
    assert_eq!(
        get_project_job::status(a.id, org, project, &jid).await?.state,
        "pending_approval"
    );
    assert!(!root.join("created.txt").exists());
    session = connect().await;
    let offer = session.offer(job).await.unwrap();
    let result = Box::pin(owner.execute_managed(session, offer, root, Arc::new(MutationControl::default())))
        .await
        .unwrap();
    assert_eq!(result.state, TerminalState::Succeeded, "{result:?}");
    assert_eq!(fs::read_to_string(root.join("created.txt")).unwrap(), "سلام Roxi");
    let events = db::query!(
        "SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({jid} AS uuid)"
    )
    .scalar::<String>()
    .await?
    .unwrap();
    assert_eq!(events, "created,claimed,mutation_commit_authorized,succeeded");

    let status_args = json!({"organization_id":org,"project_id":project,"job_id":jid});
    let result = call("get_job_result", status_args.clone()).await;
    assert_eq!(result["status"]["state"], "succeeded");
    assert!(!result.to_string().contains("سلام Roxi"));
    let meta: Value = serde_json::from_str(result["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert_eq!(meta["path"], "created.txt");
    assert_eq!(meta["bytes"], "سلام Roxi".len());
    assert_eq!(request_quota::own_usage(a.id, org).await?.used, before + 1);
    // Duplicate receipt on a new authenticated session does not execute.
    Box::pin(owner.reconcile_managed(connect().await, job)).await.unwrap();
    assert_eq!(fs::read_to_string(root.join("created.txt")).unwrap(), "سلام Roxi");
    let revision = Workspace::open(root).unwrap().read("created.txt").unwrap().revision;
    assert_eq!(meta["revision"], revision);
    let mut session = connect().await;
    let edit = call(
        "edit_file",
        json!({"organization_id":org,"project":project,"machine":"app","workspace":workspace,
        "request_id":Uuid::new_v4().to_string(),"path":"created.txt","expected_revision":revision,
        "old_text":"Roxi","new_text":"Commander"}),
    )
    .await;
    let edit_job = Uuid::parse_str(edit["intent"]["id"].as_str().unwrap()).unwrap();
    let offer = session.offer(edit_job).await.unwrap();
    assert_eq!(
        Box::pin(owner.execute_managed(session, offer, root, Arc::new(MutationControl::default())))
            .await
            .unwrap()
            .state,
        TerminalState::Succeeded
    );
    assert_eq!(fs::read_to_string(root.join("created.txt")).unwrap(), "سلام Commander");
    let mut session = connect().await;
    let mut next = args.clone();
    next["request_id"] = json!(Uuid::new_v4().to_string());
    next["path"] = json!("cancel.txt");
    let cancelled = call("write_file", next.clone()).await;
    let cancel_id = Uuid::parse_str(cancelled["intent"]["id"].as_str().unwrap()).unwrap();
    let offer = session.offer(cancel_id).await.unwrap();
    let control = Arc::new(MutationControl::default());
    control.cancel().unwrap();
    assert_eq!(
        Box::pin(owner.execute_managed(session, offer, root, control))
            .await
            .unwrap()
            .state,
        TerminalState::Cancelled
    );
    assert!(!root.join("cancel.txt").exists());
    assert_eq!(
        get_project_job::status(a.id, org, project, &cancel_id.to_string())
            .await?
            .state,
        "cancelled"
    );
    // A real claim, then server cancellation must win before authorization.
    let mut session = connect().await;
    next["request_id"] = json!(Uuid::new_v4().to_string());
    let pending = call("write_file", next.clone()).await;
    let id = Uuid::parse_str(pending["intent"]["id"].as_str().unwrap()).unwrap();
    let offer = session.offer(id).await.unwrap();
    let (lease, _) = session.claim(owner.store(), &offer).await.unwrap();
    cancel_intent::execute(a.id, org, project, &id.to_string()).await?;
    assert!(!session.check(id, lease.dispatch_id).await.unwrap());
    assert!(session.authorize(id, lease.dispatch_id).await.is_err());
    session.cancel_ack(id, lease.dispatch_id).await.unwrap();
    assert!(!root.join("cancel.txt").exists());
    drop(session);
    // A changed target environment and grant must be revalidated after claim.
    let mut session = connect().await;
    next["request_id"] = json!(Uuid::new_v4().to_string());
    let pending = call("write_file", next.clone()).await;
    let id = Uuid::parse_str(pending["intent"]["id"].as_str().unwrap()).unwrap();
    let offer = session.offer(id).await.unwrap();
    let (lease, _) = session.claim(owner.store(), &offer).await.unwrap();
    let set_environment = async |environment: &str| {
        manage_machine::set(
            a.id,
            org,
            project,
            MachineContextInput {
                device_id: device.into(),
                alias: "app".into(),
                machine_role: "application".into(),
                environment: environment.into(),
                description: None,
            },
        )
        .await
    };
    set_environment("production").await?;
    assert!(session.authorize(id, lease.dispatch_id).await.is_err());
    set_environment("testing").await?;
    manage_grant::set(a.id, org, project, binding, &a.id.to_string(), "read").await?;
    assert!(session.authorize(id, lease.dispatch_id).await.is_err());
    manage_grant::set(a.id, org, project, binding, &a.id.to_string(), "write").await?;
    // One-use commit authorization and cancel fence. This direct protocol
    // scenario intentionally performs no write and reports unknown.
    session.authorize(id, lease.dispatch_id).await.unwrap();
    assert!(session.authorize(id, lease.dispatch_id).await.is_err());
    assert!(
        cancel_intent::execute(a.id, org, project, &id.to_string())
            .await
            .is_err()
    );
    assert!(session.cancel_ack(id, lease.dispatch_id).await.is_err());
    // cancel_ack rejection fences the client; reconnect only to report unknown.
    drop(session);
    let mut session = connect().await;
    session.unknown(id, lease.dispatch_id).await.unwrap();
    assert_eq!(
        get_project_job::status(a.id, org, project, &id.to_string())
            .await?
            .state,
        "unknown"
    );
    assert!(!root.join("cancel.txt").exists());
    assert_eq!(request_quota::own_usage(a.id, org).await?.used, before + 5);
    drop(session);
    drop(owner);
    println!(
        "Managed mutation QA: actual MCP write/edit, signed consent, mTLS commit, native worker, receipt replay, pre-commit cancel and authority revalidation passed"
    );
    Ok(roxi_agent::profiles::Store::open(state).unwrap())
}

#[cfg(feature = "mcp-for-laravel-rust")]
async fn mixed_mutation_fixture(
    store: roxi_agent::profiles::Store,
    state: &std::path::Path,
    binary: &std::path::Path,
    aid: Uuid,
    bid: Uuid,
    access_a: &roxi_agent::connections::credentials::Access,
    access_b: &roxi_agent::connections::credentials::Access,
    tls_a: Arc<rustls::ClientConfig>,
    tls_b: Arc<rustls::ClientConfig>,
    actor: u64,
    org: &str,
    project: &str,
    workspace: &str,
    root: &std::path::Path,
    other_root: &std::path::Path,
    _faults: Arc<gateway::MutationFaults>,
) -> laravel::Result<roxi_agent::profiles::Store> {
    use app::domains::{
        jobs::{
            actions::{create_intent, create_project_intent, get_project_job},
            dto::intent::{CreateIntent, Operation},
        },
        projects::{
            actions::{create_workspace, manage_binding, manage_grant},
            dto::context::TargetSelector,
        },
    };
    use roxi_agent::{
        connections::{managed_mutation::ManagedMutationSession, managed_read::ManagedReadSession},
        daemon::{control, mutation_pilot::Request as M, read_pilot::Request as R},
        jobs::supervisor::ReadSupervisor,
        scheduler::Scope,
    };
    use std::{fs, path::Path};
    let actor_b = access_b.principal.user_id as u64;
    let device_b = access_b.principal.device_id.to_string();
    let other_root_text = other_root.to_str().unwrap();
    let other_project=db::query!("SELECT project_id::text FROM workspace_device_bindings WHERE device_id=CAST({device_b} AS uuid) AND requested_root={other_root_text}").scalar::<String>().await?.unwrap();
    let other_binding=db::query!("SELECT id::text FROM workspace_device_bindings WHERE device_id=CAST({device_b} AS uuid) AND project_id=CAST({other_project} AS uuid) AND requested_root={other_root_text}").scalar::<String>().await?.unwrap();
    let nested = create_workspace::execute(actor, org, &other_project, "Shared root").await?;
    let overlapping =
        manage_binding::create(actor, org, &other_project, &nested, &device_b, root.to_str().unwrap()).await?;
    manage_grant::set(actor, org, &other_project, &overlapping, &actor_b.to_string(), "read").await?;
    let write = async |name: &str| {
        create_project_intent::execute(
            actor,
            org,
            project,
            TargetSelector {
                machine: "app".into(),
                workspace: Some(workspace.into()),
            },
            Uuid::new_v4().to_string(),
            Operation::WriteFile {
                path: name.into(),
                expected_revision: None,
                content: "mixed worker".into(),
                mode: None,
            },
        )
        .await
    };
    let read = async |binding: &str| {
        create_intent::execute(
            actor_b,
            org,
            &other_project,
            CreateIntent {
                binding_id: binding.into(),
                request_id: Uuid::new_v4().to_string(),
                operation: Operation::ReadFile {
                    path: "read.txt".into(),
                    offset: None,
                    length: None,
                },
            },
        )
        .await
    };
    let mut execution = ReadSupervisor::isolated_local(store, binary).unwrap();
    execution.enable_mutations(binary).unwrap();
    for (read_binding, read_root, parallel, name) in [
        (&other_binding, other_root, true, "mixed-parallel.txt"),
        (&overlapping, root, false, "mixed-overlap.txt"),
    ] {
        let mut rs = ManagedReadSession::connect(execution.store(), bid, access_b, tls_b.clone())
            .await
            .unwrap();
        let r = read(read_binding).await?;
        let rid = Uuid::parse_str(&r.id).unwrap();
        let offer = rs.offer(rid).await.unwrap();
        execution.register(bid, rs.principal(), &offer, read_root).unwrap();
        let (lease, started) = rs.claim(execution.store(), &offer).await.unwrap();
        let identity = offer.identity();
        let digest = offer.supervised_digest(lease.dispatch_id);
        let scope = Scope {
            profile: bid,
            project: offer.project_id,
        };
        execution
            .submit(bid, rs.principal(), offer, lease.clone(), started)
            .await
            .unwrap();
        let mut ms = ManagedMutationSession::connect(execution.store(), aid, access_a, tls_a.clone())
            .await
            .unwrap();
        let w = write(name).await?;
        let wid = Uuid::parse_str(&w.intent.id).unwrap();
        let offer = ms.offer(wid).await.unwrap();
        let ws = Scope {
            profile: aid,
            project: offer.project_id,
        };
        execution.queue_mutation(ms, offer, root).await.unwrap();
        assert_eq!(execution.counts(), (2, 0));
        assert!(execution.cancel(scope, wid).is_err());
        let admission = execution.local_admission().unwrap();
        execution.pump(admission).await.unwrap();
        assert_eq!(execution.counts(), if parallel { (0, 2) } else { (1, 1) });
        if !parallel {
            assert!(!root.join(name).exists());
            assert_eq!(
                get_project_job::status(actor, org, project, &w.intent.id).await?.state,
                "pending_approval"
            );
        }
        timeout(Duration::from_secs(20), async {
            while execution.counts() != (0, 0) {
                execution.pump(admission).await.unwrap();
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap();
        let receipt = execution.receipt(scope, identity, &digest).await.unwrap().unwrap();
        rs.complete(rid, lease.dispatch_id, &roxi_agent::jobs::read::wire(&receipt).unwrap())
            .await
            .unwrap();
        assert_eq!(fs::read_to_string(root.join(name)).unwrap(), "mixed worker");
        assert_eq!(
            get_project_job::status(actor, org, project, &w.intent.id).await?.state,
            "succeeded"
        );
        assert_eq!(
            serde_json::to_value(execution.mutation_status(ws, wid)).unwrap(),
            "succeeded"
        );
    }
    // Local cancel while still queued: no claim, no write, no false Hub receipt.
    let mut ms = ManagedMutationSession::connect(execution.store(), aid, access_a, tls_a.clone())
        .await
        .unwrap();
    let w = write("mixed-cancel.txt").await?;
    let wid = Uuid::parse_str(&w.intent.id).unwrap();
    let offer = ms.offer(wid).await.unwrap();
    let scope = Scope {
        profile: aid,
        project: offer.project_id,
    };
    execution.queue_mutation(ms, offer, root).await.unwrap();
    execution.cancel(scope, wid).unwrap();
    execution.pump(execution.local_admission().unwrap()).await.unwrap();
    assert_eq!(execution.counts(), (0, 0));
    assert_eq!(
        get_project_job::status(actor, org, project, &w.intent.id).await?.state,
        "pending_approval"
    );
    assert!(!root.join("mixed-cancel.txt").exists());
    execution.shutdown().await.unwrap();
    drop(execution);
    // Real same-UID daemon, with the write lane explicitly selected.
    let daemon_root = state.to_path_buf();
    let native = binary.to_path_buf();
    let (stop, rx) = tokio::sync::oneshot::channel::<()>();
    let daemon = laravel::task::spawn(async move {
        roxi_agent::daemon::run_isolated_mutation_pilot(&daemon_root, &native, async {
            let _ = rx.await;
        })
        .await
    });
    timeout(Duration::from_secs(8), async {
        while !state.join("control.sock").exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    async fn local(state: &Path, request: M) -> control::Reply {
        control::request(state, &control::Request::MutationPilot { request })
            .await
            .unwrap()
    }
    async fn wait(state: &Path, profile_id: Uuid, predicate: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
        timeout(Duration::from_secs(20), async {
            loop {
                let r = local(state, M::Status { profile_id }).await;
                if let Some(data) = r.data {
                    if predicate(&data) {
                        return data;
                    }
                    assert_ne!(data["state"], "reconnect_required");
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap()
    }

    assert!(local(state, M::Open { profile_id: aid }).await.ok);
    wait(state, aid, |s| s["state"] == "ready" && s["online"] == true).await;
    let job = write("daemon-write.txt").await?;
    let id = Uuid::parse_str(&job.intent.id).unwrap();
    assert!(
        local(
            state,
            M::Inspect {
                profile_id: aid,
                job_id: id
            }
        )
        .await
        .ok
    );
    let status = wait(state, aid, |s| s["state"] == "awaiting_consent").await;
    let consent = Uuid::parse_str(status["consent"]["id"].as_str().unwrap()).unwrap();
    assert!(
        !control::request(
            state,
            &control::Request::ReadPilot {
                request: R::Open { profile_id: aid }
            }
        )
        .await
        .unwrap()
        .ok
    );
    assert!(
        !control::request(
            state,
            &control::Request::SwitchPilot {
                profile_id: aid,
                lane: control::PilotLane::Read
            }
        )
        .await
        .unwrap()
        .ok
    );
    assert!(!root.join("daemon-write.txt").exists());
    assert!(
        local(
            state,
            M::Approve {
                profile_id: aid,
                consent_id: consent,
                root: root.to_str().unwrap().into()
            }
        )
        .await
        .ok
    );
    assert!(
        !local(
            state,
            M::Approve {
                profile_id: aid,
                consent_id: consent,
                root: root.to_str().unwrap().into()
            }
        )
        .await
        .ok
    );
    wait(state, aid, |s| {
        s["job"]["state"] == "succeeded" && s["state"] == "ready" && s["online"] == true
    })
    .await;
    assert_eq!(
        fs::read_to_string(root.join("daemon-write.txt")).unwrap(),
        "mixed worker"
    );
    assert_eq!(
        get_project_job::status(actor, org, project, &job.intent.id)
            .await?
            .state,
        "succeeded"
    );
    assert!(
        local(
            state,
            M::Reconcile {
                profile_id: aid,
                job_id: id
            }
        )
        .await
        .ok
    );
    wait(state, aid, |s| s["state"] == "reconciled").await;
    let next = write("daemon-second.txt").await?;
    let second = Uuid::parse_str(&next.intent.id).unwrap();
    assert!(
        local(
            state,
            M::Inspect {
                profile_id: aid,
                job_id: second
            }
        )
        .await
        .ok
    );
    let status = wait(state, aid, |s| s["state"] == "awaiting_consent").await;
    let consent = Uuid::parse_str(status["consent"]["id"].as_str().unwrap()).unwrap();
    assert!(
        local(
            state,
            M::Approve {
                profile_id: aid,
                consent_id: consent,
                root: root.to_str().unwrap().into()
            }
        )
        .await
        .ok
    );
    wait(state, aid, |s| {
        s["job"]["state"] == "succeeded" && s["state"] == "ready"
    })
    .await;
    assert_eq!(
        fs::read_to_string(root.join("daemon-second.txt")).unwrap(),
        "mixed worker"
    );
    if local_oauth_qa() {
        // Explicit, drained same-profile lane change. No second concurrent session.
        let switch = async |lane| {
            control::request(state, &control::Request::SwitchPilot { profile_id: aid, lane })
                .await
                .unwrap()
        };
        let device_a = access_a.principal.device_id.to_string();
        let old_generation = db::query!("SELECT connection_generation FROM devices WHERE id=CAST({device_a} AS uuid)")
            .scalar::<i64>()
            .await?;
        assert!(switch(control::PilotLane::Read).await.ok);
        assert!(!local(state, M::Status { profile_id: aid }).await.ok);
        async fn read_ready(state: &Path, profile_id: Uuid, desired: &str) -> serde_json::Value {
            timeout(Duration::from_secs(20), async {
                loop {
                    let r = control::request(
                        state,
                        &control::Request::ReadPilot {
                            request: R::Status { profile_id },
                        },
                    )
                    .await
                    .unwrap();
                    if let Some(data) = r.data {
                        if data["state"] == desired && data["busy"] == false {
                            return data;
                        }
                        assert_ne!(data["state"], "reconnect_required");
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .unwrap()
        }
        read_ready(state, aid, "ready").await;
        let device_a = access_a.principal.device_id.to_string();
        let new_generation = db::query!("SELECT connection_generation FROM devices WHERE id=CAST({device_a} AS uuid)")
            .scalar::<i64>()
            .await?;
        assert!(new_generation > old_generation);
        let bind=db::query!("SELECT id::text FROM workspace_device_bindings WHERE device_id=CAST({device_a} AS uuid) AND project_id=CAST({project} AS uuid) AND workspace_id=CAST({workspace} AS uuid)").scalar::<String>().await?.unwrap();
        let readback = create_intent::execute(
            actor,
            org,
            project,
            CreateIntent {
                binding_id: bind,
                request_id: Uuid::new_v4().to_string(),
                operation: Operation::ReadFile {
                    path: "daemon-second.txt".into(),
                    offset: None,
                    length: None,
                },
            },
        )
        .await?;
        let read_id = Uuid::parse_str(&readback.id).unwrap();
        assert!(
            control::request(
                state,
                &control::Request::ReadPilot {
                    request: R::Inspect {
                        profile_id: aid,
                        job_id: read_id
                    }
                }
            )
            .await
            .unwrap()
            .ok
        );
        let c = read_ready(state, aid, "awaiting_consent").await;
        assert!(!switch(control::PilotLane::Mutation).await.ok);
        let read_consent = Uuid::parse_str(c["consent"]["id"].as_str().unwrap()).unwrap();
        assert!(
            control::request(
                state,
                &control::Request::ReadPilot {
                    request: R::Approve {
                        profile_id: aid,
                        consent_id: read_consent,
                        root: root.to_str().unwrap().into()
                    }
                }
            )
            .await
            .unwrap()
            .ok
        );
        read_ready(state, aid, "ready").await;
        assert!(
            app::domains::jobs::actions::show_receipt::execute(actor, org, project, &readback.id)
                .await?
                .stdout
                .contains("mixed worker")
        );
        assert!(switch(control::PilotLane::Mutation).await.ok);
        wait(state, aid, |s| s["state"] == "ready" && s["online"] == true).await;
        assert!(
            !control::request(
                state,
                &control::Request::ReadPilot {
                    request: R::Approve {
                        profile_id: aid,
                        consent_id: read_consent,
                        root: root.to_str().unwrap().into()
                    }
                }
            )
            .await
            .unwrap()
            .ok
        );
        let after = write("daemon-after-switch.txt").await?;
        let after_id = Uuid::parse_str(&after.intent.id).unwrap();
        assert!(
            local(
                state,
                M::Inspect {
                    profile_id: aid,
                    job_id: after_id
                }
            )
            .await
            .ok
        );
        let c = wait(state, aid, |s| s["state"] == "awaiting_consent").await;
        let fresh = Uuid::parse_str(c["consent"]["id"].as_str().unwrap()).unwrap();
        assert!(
            local(
                state,
                M::Approve {
                    profile_id: aid,
                    consent_id: fresh,
                    root: root.to_str().unwrap().into()
                }
            )
            .await
            .ok
        );
        wait(state, aid, |s| {
            s["state"] == "ready" && s["job"]["state"] == "succeeded"
        })
        .await;
        assert_eq!(
            fs::read_to_string(root.join("daemon-after-switch.txt")).unwrap(),
            "mixed worker"
        );
    }
    #[cfg(feature = "qa-mutation-faults")]
    if local_oauth_qa() {
        Box::pin(mutation_fault_fixture(
            state, aid, actor, org, project, workspace, root, &_faults,
        ))
        .await?;
    }
    assert!(local(state, M::Close { profile_id: aid }).await.ok);
    stop.send(()).unwrap();
    timeout(Duration::from_secs(15), daemon)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    println!(
        "Shared managed mutation QA: distinct roots overlap in time, same root serialized, scoped cancellation, local daemon one-use consent and receipt replay passed"
    );
    Ok(roxi_agent::profiles::Store::open(state).unwrap())
}

// A request runs as its own application-context task, like a server
// request. Avoid nesting the router's debug stack in a large integration
// fixture's poll stack; no custom thread stack size or test runtime.
#[cfg(feature = "mcp-for-laravel-rust")]
async fn qa_http(request: laravel::testing::TestRequest) -> laravel::testing::TestResponse {
    laravel::task::spawn(std::future::IntoFuture::into_future(request))
        .await
        .unwrap()
}

#[cfg(feature = "local-mcp-oauth")]
async fn issue_local_mutation_token(app: &Application, user: &User, org: &str) -> laravel::Result<String> {
    Ok(issue_local_operation_token(app, user, org, false).await?.0)
}

#[cfg(feature = "local-mcp-oauth")]
async fn issue_local_operation_token(
    app: &Application,
    user: &User,
    org: &str,
    process: bool,
) -> laravel::Result<(String, String)> {
    issue_local_operation_token_inner(app, user, org, process, true).await
}

#[cfg(feature = "local-mcp-oauth")]
async fn issue_local_operation_token_inner(
    app: &Application,
    user: &User,
    org: &str,
    process: bool,
    admit: bool,
) -> laravel::Result<(String, String)> {
    use app::domains::identity::actions::local_mcp;
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use laravel::testing::MakesHttpRequests;
    use serde_json::json;
    if admit {
        if process {
            local_mcp::admit_process(user.id, org).await?;
        } else {
            local_mcp::admit_mutation(user.id, org).await?;
        }
    }
    let redirect = "http://127.0.0.1:49191/callback";
    let client = local_mcp::register_public_client("Native operation acceptance", &[redirect.into()]).await?;
    #[cfg(feature = "qa-restricted-runtime")]
    if integrated_runtime::enabled() {
        assert!(process && admit);
        return Ok((
            integrated_runtime::authorize_fixture(&user.email, &client).await,
            client,
        ));
    }
    let origin = laravel::config().app.url.clone();
    let resource = format!("{origin}/api/mcp/projects");
    let verifier = crypto::random_hex::<32>()?;
    let challenge = URL_SAFE_NO_PAD.encode(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()).as_ref());
    let mut url = reqwest::Url::parse(&format!("{origin}/oauth/authorize")).unwrap();
    let scopes = [
        "projects.read",
        "jobs.read",
        "jobs.submit",
        "jobs.cancel",
        if process { "process.request" } else { "files.write" },
    ];
    let state = crypto::random_hex::<16>()?;
    url.query_pairs_mut().extend_pairs([
        ("client_id", client.as_str()),
        ("redirect_uri", redirect),
        ("response_type", "code"),
        ("state", state.as_str()),
        ("resource", resource.as_str()),
        ("scope", &scopes.join(" ")),
        ("code_challenge_method", "S256"),
        ("code_challenge", challenge.as_str()),
    ]);
    let consent = qa_http(
        app.get(url.as_str())
            .acting_as(user)
            .header("accept", "application/json"),
    )
    .await;
    consent.assert_ok();
    let approval = qa_http(
        app.post("/oauth/authorize")
            .acting_as(user)
            .with_cookies_from(&consent)
            .json(json!({"authorization":consent.json()["authorization"],"scopes":scopes})),
    )
    .await;
    approval.assert_ok();
    let callback = reqwest::Url::parse(approval.json()["redirect_to"].as_str().unwrap()).unwrap();
    assert_eq!(callback.query_pairs().find(|(k, _)| k == "state").unwrap().1, state);
    let code = callback
        .query_pairs()
        .find(|(k, _)| k == "code")
        .unwrap()
        .1
        .into_owned();
    let token = qa_http(app.post("/oauth/token").form([
        ("client_id", client.as_str()),
        ("grant_type", "authorization_code"),
        ("redirect_uri", redirect),
        ("resource", resource.as_str()),
        ("code", code.as_str()),
        ("code_verifier", verifier.as_str()),
    ]))
    .await;
    token.assert_ok();
    Ok((token.json()["access_token"].as_str().unwrap().to_owned(), client))
}

#[cfg(feature = "qa-mutation-faults")]
async fn mutation_fault_fixture(
    state: &std::path::Path,
    profile: Uuid,
    actor: u64,
    org: &str,
    project: &str,
    workspace: &str,
    root: &std::path::Path,
    faults: &gateway::MutationFaults,
) -> laravel::Result<()> {
    use app::domains::{
        jobs::{
            actions::{cancel_intent, create_project_intent, get_project_job},
            dto::intent::Operation,
        },
        projects::dto::context::TargetSelector,
    };
    use gateway::{MutationFault, MutationGate};
    use roxi_agent::daemon::{control, mutation_pilot::Request as M};
    use std::{fs, path::Path};
    async fn local(state: &Path, request: M) -> control::Reply {
        control::request(state, &control::Request::MutationPilot { request })
            .await
            .unwrap()
    }
    async fn wait(state: &Path, profile: Uuid, predicate: impl Fn(&serde_json::Value) -> bool) -> serde_json::Value {
        let mut last = serde_json::Value::Null;
        let result=timeout(Duration::from_secs(20), async {
            loop {
                let r = local(state, M::Status { profile_id: profile }).await;
                if let Some(data) = r.data {
                    last=serde_json::json!({"state":data["state"],"job":data["job"]["state"],"online":data["online"],"busy":data["busy"]});
                    if predicate(&data) {
                        return data;
                    }
                }
                tokio::time::sleep(Duration::from_millis(40)).await;
            }
        })
        .await;
        result.unwrap_or_else(|_| panic!("fault test state timeout: {last}"))
    }
    let submit = async |name: &str, fault: MutationFault| -> laravel::Result<Uuid> {
        eprintln!("fault QA: {name}");
        let job = create_project_intent::execute(
            actor,
            org,
            project,
            TargetSelector {
                machine: "app".into(),
                workspace: Some(workspace.into()),
            },
            Uuid::new_v4().to_string(),
            Operation::WriteFile {
                path: name.into(),
                expected_revision: if matches!(&fault, MutationFault::PauseFailedCompletion(_)) {
                    Some("0".repeat(64))
                } else {
                    None
                },
                content: "fault fixture content".into(),
            },
        )
        .await?;
        let id = Uuid::parse_str(&job.intent.id).unwrap();
        faults.arm(id, fault);
        assert!(
            local(
                state,
                M::Inspect {
                    profile_id: profile,
                    job_id: id
                }
            )
            .await
            .ok
        );
        let c = wait(state, profile, |s| s["state"] == "awaiting_consent").await;
        let consent_id = Uuid::parse_str(c["consent"]["id"].as_str().unwrap()).unwrap();
        assert!(
            local(
                state,
                M::Approve {
                    profile_id: profile,
                    consent_id,
                    root: root.to_str().unwrap().into()
                }
            )
            .await
            .ok
        );
        Ok(id)
    };
    let reconcile = async |job_id| {
        eprintln!("fault QA: reconcile {job_id}");
        assert!(
            local(
                state,
                M::Reconcile {
                    profile_id: profile,
                    job_id
                }
            )
            .await
            .ok
        );
        wait(state, profile, |s| s["state"] == "reconciled" && s["online"] == true).await;
    };
    let gate = Arc::new(MutationGate::default());
    let cancel = submit("fault-cancel.txt", MutationFault::PauseAuthorize(gate.clone())).await?;
    timeout(Duration::from_secs(8), gate.entered()).await.unwrap();
    let cancel_id = cancel.to_string();
    cancel_intent::execute(actor, org, project, &cancel_id).await?;
    gate.release();
    wait(state, profile, |s| {
        s["state"] == "ready" && s["job"]["state"] == "cancelled"
    })
    .await;
    assert!(!root.join("fault-cancel.txt").exists());
    assert_eq!(
        get_project_job::status(actor, org, project, &cancel_id).await?.state,
        "cancelled"
    );
    assert_eq!(db::query!("SELECT count(*) FROM remote_job_intent_events WHERE intent_id=CAST({cancel_id} AS uuid) AND event='mutation_commit_authorized'").scalar::<i64>().await?,Some(0));

    // The full fault suite already approaches the production credential
    // exchange rate limit. Run this additional disconnect case in a fresh
    // isolated fixture, not by weakening the rate limiter.
    if std::env::var_os("ROXI_QA_LATE_CANCEL_ONLY").is_some() {
        // A deliberately stale revision fails before the commit gate. Pause
        // its durable failed receipt, accept cancellation, then drop the ACK.
        let late_path = root.join("fault-late-cancel.txt");
        fs::write(&late_path, "existing target").unwrap();
        let gate = Arc::new(MutationGate::default());
        let late = submit(
            "fault-late-cancel.txt",
            MutationFault::PauseFailedCompletion(gate.clone()),
        )
        .await?;
        timeout(Duration::from_secs(8), gate.entered()).await.unwrap();
        let late_id = late.to_string();
        cancel_intent::execute(actor, org, project, &late_id).await?;
        gate.release();
        wait(state, profile, |s| {
            s["state"] == "reconnect_required" && s["job"]["state"] == "unknown"
        })
        .await;
        assert_eq!(
            get_project_job::status(actor, org, project, &late_id).await?.state,
            "cancelled"
        );
        assert_eq!(fs::read_to_string(&late_path).unwrap(), "existing target");
        reconcile(late).await;
        reconcile(late).await;
        let events=db::query!("SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({late_id} AS uuid)").scalar::<String>().await?.unwrap();
        assert_eq!(events, "created,claimed,cancel_requested,cancelled");
        assert_eq!(db::query!("SELECT mutation_cancelled_failure_digest IS NOT NULL AND receipt IS NULL AND mutation_commit_at IS NULL FROM remote_job_intents WHERE id=CAST({late_id} AS uuid)").scalar::<bool>().await?,Some(true));
        assert_eq!(fs::read_to_string(&late_path).unwrap(), "existing target");

        println!("Late cancellation / durable failed receipt / lost ACK / exact replay passed");
        return Ok(());
    }

    let complete = submit("fault-receipt.txt", MutationFault::LoseCompletionReply).await?;
    wait(state, profile, |s| {
        s["state"] == "reconnect_required" && s["job"]["state"] == "unknown"
    })
    .await;
    let complete_id = complete.to_string();
    assert_eq!(
        get_project_job::status(actor, org, project, &complete_id).await?.state,
        "succeeded"
    );
    assert_eq!(
        fs::read_to_string(root.join("fault-receipt.txt")).unwrap(),
        "fault fixture content"
    );
    fs::write(root.join("fault-receipt.txt"), "independent local change").unwrap();
    reconcile(complete).await;
    assert_eq!(
        fs::read_to_string(root.join("fault-receipt.txt")).unwrap(),
        "independent local change"
    );
    assert_eq!(db::query!("SELECT count(*) FROM remote_job_intent_events WHERE intent_id=CAST({complete_id} AS uuid) AND event='succeeded'").scalar::<i64>().await?,Some(1));

    let authorize = submit("fault-authorize.txt", MutationFault::LoseAuthorizeReply).await?;
    wait(state, profile, |s| {
        s["state"] == "reconnect_required" && s["job"]["state"] == "unknown"
    })
    .await;
    let authorize_id = authorize.to_string();
    assert!(!root.join("fault-authorize.txt").exists());
    assert_eq!(
        db::query!(
            "SELECT mutation_commit_at IS NOT NULL FROM remote_job_intents WHERE id=CAST({authorize_id} AS uuid)"
        )
        .scalar::<bool>()
        .await?,
        Some(true)
    );
    reconcile(authorize).await;
    assert_eq!(
        get_project_job::status(actor, org, project, &authorize_id).await?.state,
        "unknown"
    );
    assert!(!root.join("fault-authorize.txt").exists());

    let stalled = submit("fault-stalled.txt", MutationFault::StallCheck).await?;
    wait(state, profile, |s| {
        s["state"] == "reconnect_required" && s["job"]["state"] == "unknown"
    })
    .await;
    let stalled_id = stalled.to_string();
    assert!(!root.join("fault-stalled.txt").exists());
    reconcile(stalled).await;
    assert_eq!(
        get_project_job::status(actor, org, project, &stalled_id).await?.state,
        "unknown"
    );
    assert_eq!(db::query!("SELECT count(*) FROM remote_job_intent_events WHERE intent_id=CAST({stalled_id} AS uuid) AND event='mutation_commit_authorized'").scalar::<i64>().await?,Some(0));

    // Revoke the workspace grant after the native worker reaches CommitReady.
    let gate = Arc::new(MutationGate::default());
    let revoked = submit("fault-revoked.txt", MutationFault::PauseAuthorize(gate.clone())).await?;
    timeout(Duration::from_secs(8), gate.entered()).await.unwrap();
    let revoked_id = revoked.to_string();
    let binding = db::query!("SELECT binding_id::text FROM remote_job_intents WHERE id=CAST({revoked_id} AS uuid)")
        .scalar::<String>()
        .await?
        .unwrap();
    app::domains::projects::actions::manage_grant::set(actor, org, project, &binding, &actor.to_string(), "read")
        .await?;
    gate.release();
    wait(state, profile, |s| {
        s["state"] == "reconnect_required" && s["job"]["state"] == "unknown"
    })
    .await;
    assert!(!root.join("fault-revoked.txt").exists());
    assert_eq!(db::query!("SELECT count(*) FROM remote_job_intent_events WHERE intent_id=CAST({revoked_id} AS uuid) AND event='mutation_commit_authorized'").scalar::<i64>().await?,Some(0));
    // Reconciliation is still subject to the current grant. Restore it only in this isolated fixture.
    app::domains::projects::actions::manage_grant::set(actor, org, project, &binding, &actor.to_string(), "write")
        .await?;
    reconcile(revoked).await;
    assert_eq!(
        get_project_job::status(actor, org, project, &revoked_id).await?.state,
        "unknown"
    );
    println!(
        "Managed mutation fault acceptance: actual in-flight Hub cancel and grant revocation; lost completion/authorization replies; stalled check; durable authenticated replay/unknown without execution passed"
    );
    Ok(())
}

#[cfg(feature = "local-mcp-oauth")]
async fn directory_oauth_fixture(
    app: &Application,
    mut pilot: roxi_agent::jobs::managed_pilot::ManagedReadPilot,
    aid: Uuid,
    bid: Uuid,
    a: &User,
    org: &str,
    project: &str,
    workspace: &str,
    binding: &str,
    root: &std::path::Path,
    other_root: &std::path::Path,
    state: &std::path::Path,
    access: &roxi_agent::connections::credentials::Access,
    tls: Arc<rustls::ClientConfig>,
    admission: roxi_agent::scheduler::Admission,
) -> laravel::Result<()> {
    use app::domains::{
        jobs::actions::{cancel_intent, get_project_job},
        projects::actions::manage_grant,
        quota::actions::request_quota,
    };
    use laravel::testing::MakesHttpRequests;
    use roxi_agent::{
        connections::managed_mutation::ManagedMutationSession, jobs::mutation::LocalMutationOwner,
        journal::TerminalState, process::mutation_worker::MutationControl, profiles::Store,
    };
    use serde_json::{Value, json};
    use std::{fs, os::unix::fs::PermissionsExt};
    let binary =
        std::path::PathBuf::from(std::env::var_os("ROXI_NATIVE_QA_BINARY").expect("explicit native QA binary"));
    fs::set_permissions(root, fs::Permissions::from_mode(0o700)).unwrap();
    manage_grant::set(a.id, org, project, binding, &a.id.to_string(), "write").await?;
    let token = Box::pin(issue_local_mutation_token(app, a, org)).await?;
    app::mcp::tools::read_pilot::register_oauth();
    let call = async |name: &str, args: Value| -> Value {
        let r = qa_http(
            app.post("/api/mcp/projects")
                .header("authorization", format!("Bearer {token}"))
                .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}})),
        )
        .await;
        r.assert_ok();
        r.json()
    };
    let submit = async |name: &str, args: Value| -> Uuid {
        let r = call(name, args).await;
        assert!(
            r.get("error").is_none() && r["result"]["isError"] != true,
            "directory MCP submission failed for {name}: {r}"
        );
        let job = &r["result"]["structuredContent"]["intent"];
        assert_eq!(job["state"], "pending_approval");
        Uuid::parse_str(job["id"].as_str().unwrap()).unwrap()
    };
    let args = |path: &str| json!({"organization_id":org,"project":project,"machine":"app","workspace":workspace,"request_id":Uuid::new_v4().to_string(),"path":path});
    let result = async |id: Uuid| -> Value {
        let r = call(
            "get_job_result",
            json!({"organization_id":org,"project_id":project,"job_id":id.to_string()}),
        )
        .await;
        assert!(r.get("error").is_none() && r["result"]["isError"] != true);
        r["result"]["structuredContent"].clone()
    };
    let before = request_quota::own_usage(a.id, org).await?.used;
    fs::create_dir(root.join("nested")).unwrap();
    fs::set_permissions(root.join("nested"), fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(root.join("nested/private.txt"), "not returned by list").unwrap();
    fs::write(root.join(".roxi-edit-hidden"), "hidden").unwrap();
    std::os::unix::fs::symlink(other_root, root.join("escape")).unwrap();
    let input = args(".");
    let list = submit("list_directory", input.clone()).await;
    assert_eq!(submit("list_directory", input).await, list);
    let response = call("list_directory", args("../")).await;
    assert!(response.get("error").is_some() || response["result"]["isError"] == true);
    assert!(pilot.offer(bid, list).await.is_err());
    let offer = pilot.offer(aid, list).await.unwrap();
    assert!(pilot.approve(aid, offer.clone(), other_root).await.is_err());
    pilot.approve(aid, offer, root).await.unwrap();
    timeout(Duration::from_secs(12), async {
        while pilot.has_pending() {
            pilot.tick(admission).await.unwrap();
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .unwrap();
    let listed = result(list).await;
    assert_eq!(listed["status"]["state"], "succeeded");
    let listing: Value = serde_json::from_str(listed["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert_eq!(
        listing,
        json!({"path":".","entries":[{"name":"nested","kind":"directory"},{"name":"read.txt","kind":"file"}],"truncated":true})
    );
    let create_args = args("nested/new");
    let created = submit("create_directory", create_args.clone()).await;
    assert_eq!(submit("create_directory", create_args).await, created);
    assert!(!root.join("nested/new").exists());
    // Mutation intent cannot be executed on the active read session.
    assert!(pilot.offer(aid, created).await.is_err());
    // Also enforce the fence in PostgreSQL, independently of protocol parsing.
    let created_id = created.to_string();
    assert!(db::transaction(async |tx|{
        db::query!(tx,"UPDATE remote_job_intents SET state='claimed',dispatch_id=gen_random_uuid(),claimed_at=clock_timestamp(),lease_expires_at=clock_timestamp()+interval '120 seconds' WHERE id=CAST({created_id} AS uuid)").update().await
    }).await.is_err());
    pilot.shutdown().await.unwrap();
    drop(pilot);
    let owner = LocalMutationOwner::new(Store::open(state).unwrap(), &binary).unwrap();
    let connect = async || {
        Box::pin(ManagedMutationSession::connect(owner.store(), aid, access, tls.clone()))
            .await
            .unwrap()
    };
    let mut session = connect().await;
    let offer = session.offer(created).await.unwrap();
    let receipt = Box::pin(owner.execute_managed(session, offer, root, Arc::new(MutationControl::default())))
        .await
        .unwrap();
    assert_eq!(receipt.state, TerminalState::Succeeded, "{receipt:?}");
    assert!(root.join("nested/new").is_dir());
    let r = result(created).await;
    assert_eq!(r["status"]["state"], "succeeded");
    assert_eq!(
        serde_json::from_str::<Value>(r["receipt"]["stdout"].as_str().unwrap()).unwrap(),
        json!({"kind":"created","path":"nested/new"})
    );
    fs::write(root.join("nested/new/child.txt"), "tree payload").unwrap();
    fs::set_permissions(root.join("nested/new/child.txt"), fs::Permissions::from_mode(0o600)).unwrap();
    fs::create_dir(root.join("destination")).unwrap();
    fs::set_permissions(root.join("destination"), fs::Permissions::from_mode(0o700)).unwrap();
    let mut move_args = args("nested/new");
    move_args["destination"] = json!("destination/new");
    let mut session = connect().await;
    let moved = submit("move", move_args.clone()).await;
    assert_eq!(submit("move", move_args).await, moved);
    let offer = session.offer(moved).await.unwrap();
    let receipt = Box::pin(owner.execute_managed(session, offer, root, Arc::new(MutationControl::default())))
        .await
        .unwrap();
    assert_eq!(receipt.state, TerminalState::Succeeded, "{receipt:?}");
    assert!(!root.join("nested/new").exists() && root.join("destination/new").is_dir());
    let r = result(moved).await;
    assert_eq!(r["status"]["state"], "succeeded");
    assert_eq!(
        serde_json::from_str::<Value>(r["receipt"]["stdout"].as_str().unwrap()).unwrap(),
        json!({"kind":"moved","path":"nested/new","destination":"destination/new","entry_kind":"directory"})
    );
    assert_eq!(
        fs::read_to_string(root.join("destination/new/child.txt")).unwrap(),
        "tree payload"
    );
    Box::pin(owner.reconcile_managed(connect().await, moved)).await.unwrap();
    let mut file_args = args("destination/new/child.txt");
    file_args["destination"] = json!("nested/child.txt");
    let mut session = connect().await;
    let file = submit("move", file_args).await;
    let offer = session.offer(file).await.unwrap();
    let r = Box::pin(owner.execute_managed(session, offer, root, Arc::new(MutationControl::default())))
        .await
        .unwrap();
    assert_eq!(r.state, TerminalState::Succeeded, "{r:?}");
    assert!(!root.join("destination/new/child.txt").exists());
    assert_eq!(
        fs::read_to_string(root.join("nested/child.txt")).unwrap(),
        "tree payload"
    );
    let r = result(file).await;
    assert_eq!(r["status"]["state"], "succeeded");
    assert_eq!(
        serde_json::from_str::<Value>(r["receipt"]["stdout"].as_str().unwrap()).unwrap(),
        json!({"kind":"moved","path":"destination/new/child.txt","destination":"nested/child.txt","entry_kind":"file"})
    );
    let _session = connect().await;
    let cancelled = submit("create_directory", args("nested/cancelled")).await;
    cancel_intent::execute(a.id, org, project, &cancelled.to_string()).await?;
    assert_eq!(
        get_project_job::status(a.id, org, project, &cancelled.to_string())
            .await?
            .state,
        "cancelled"
    );
    assert!(!root.join("nested/cancelled").exists());
    let mut invalid = args("destination/new");
    invalid["destination"] = json!("destination/new/child");
    let denied = call("move", invalid).await;
    assert!(denied.get("error").is_some() || denied["result"]["isError"] == true);
    assert_eq!(request_quota::own_usage(a.id, org).await?.used, before + 5);
    for id in [created, moved, file] {
        let id = id.to_string();
        let events = db::query!(
            "SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({id} AS uuid)"
        )
        .scalar::<String>()
        .await?
        .unwrap();
        assert_eq!(events, "created,claimed,mutation_commit_authorized,succeeded");
    }
    assert_eq!(
        fs::read_to_string(other_root.join("read.txt")).unwrap(),
        "beta scoped result"
    );
    println!(
        "Directory acceptance: local OAuth PKCE, MCP list/create/cross-parent tree/file move, real confined workers over mTLS, lane fence, quota replay and audit passed"
    );
    Ok(())
}

#[cfg(feature = "local-mcp-oauth")]
async fn process_oauth_fixture(
    app: &Application,
    mut pilot: roxi_agent::jobs::managed_pilot::ManagedReadPilot,
    aid: Uuid,
    bid: Uuid,
    a: &User,
    org: &str,
    project: &str,
    workspace: &str,
    binding: &str,
    root: &std::path::Path,
    other_root: &std::path::Path,
    state: &std::path::Path,
    access_a: &roxi_agent::connections::credentials::Access,
    access_b: &roxi_agent::connections::credentials::Access,
    tls_a: Arc<rustls::ClientConfig>,
    tls_b: Arc<rustls::ClientConfig>,
) -> laravel::Result<()> {
    use app::domains::{
        jobs::actions::{cancel_intent, get_project_job},
        projects::actions::manage_grant,
        quota::actions::request_quota,
    };
    use laravel::testing::MakesHttpRequests;
    use roxi_agent::{
        Error, connections::managed_process::ManagedProcessSession, jobs::process::LocalProcessOwner,
        journal::TerminalState, process::process_worker::ProcessControl, profiles::Store,
    };
    use serde_json::{Value, json};
    let binary =
        std::path::PathBuf::from(std::env::var_os("ROXI_NATIVE_QA_BINARY").expect("explicit native QA binary"));
    manage_grant::set(a.id, org, project, binding, &a.id.to_string(), "execute").await?;
    let (token, client) = Box::pin(issue_local_operation_token(app, a, org, true)).await?;
    app::mcp::tools::read_pilot::register_oauth();
    let call = async |name: &str, args: Value| -> Value {
        let r = qa_http(
            app.post("/api/mcp/projects")
                .header("authorization", format!("Bearer {token}"))
                .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}})),
        )
        .await;
        r.assert_ok();
        r.json()
    };
    let args = |output: u32| {
        json!({"organization_id":org,"project":project,"machine":"app","workspace":workspace,"request_id":Uuid::new_v4().to_string(),
        "recipe":"workspace_probe_v1","cwd":".","runtime_ms":1000,"output_limit_bytes":output})
    };
    let submit = async |input: Value| -> Uuid {
        let r = call("start_process", input).await;
        assert!(
            r.get("error").is_none() && r["result"]["isError"] != true,
            "process submission failed: {r}"
        );
        let job = &r["result"]["structuredContent"]["intent"];
        assert_eq!(job["state"], "pending_approval");
        Uuid::parse_str(job["id"].as_str().unwrap()).unwrap()
    };
    let result = async |id: Uuid| -> Value {
        let r = call(
            "get_job_result",
            json!({"organization_id":org,"project_id":project,"job_id":id.to_string()}),
        )
        .await;
        assert!(r.get("error").is_none() && r["result"]["isError"] != true, "{r}");
        r["result"]["structuredContent"].clone()
    };
    let before = request_quota::own_usage(a.id, org).await?.used;
    let input = args(4096);
    let scheduled = submit(input.clone()).await;
    assert_eq!(submit(input).await, scheduled);
    assert!(pilot.offer(aid, scheduled).await.is_err());
    let first_id = scheduled.to_string();
    assert!(db::transaction(async |tx|{
        db::query!(tx,"UPDATE remote_job_intents SET state='claimed',dispatch_id=gen_random_uuid(),claimed_at=clock_timestamp(),lease_expires_at=clock_timestamp()+interval '120 seconds' WHERE id=CAST({first_id} AS uuid)").update().await
    }).await.is_err());
    pilot.shutdown().await.unwrap();
    drop(pilot);
    {
        use roxi_agent::{jobs::supervisor::ReadSupervisor, scheduler::Scope};
        let mut execution = ReadSupervisor::isolated_local(Store::open(state).unwrap(), &binary).unwrap();
        execution.enable_process_pilot(&binary).unwrap();
        let mut session = ManagedProcessSession::connect(execution.store(), aid, access_a, tls_a.clone())
            .await
            .unwrap();
        let offer = session.offer(scheduled).await.unwrap();
        let scope = Scope {
            profile: aid,
            project: offer.project_id,
        };
        execution.enqueue_process(session, offer, root, |_| Ok(())).unwrap();
        assert_eq!(execution.counts(), (1, 0));
        assert_eq!(result(scheduled).await["status"]["state"], "pending_approval");
        let mut paused = execution.local_admission().unwrap();
        paused.isolation_verified = false;
        execution.pump(paused).await.unwrap();
        assert_eq!(execution.counts(), (1, 0));
        execution.cancel(scope, scheduled).unwrap();
        execution.pump(paused).await.unwrap();
        assert_eq!(execution.counts(), (0, 0));
        assert_eq!(result(scheduled).await["status"]["state"], "pending_approval");
        execution.shutdown().await.unwrap();
    }
    {
        use roxi_agent::daemon::{control, process_pilot::Request as Process};
        use std::time::Duration;
        let daemon_root = state.to_path_buf();
        let executable = binary.clone();
        let (stop, rx) = tokio::sync::oneshot::channel::<()>();
        let daemon = laravel::task::spawn(async move {
            roxi_agent::daemon::run_isolated_process_pilot(&daemon_root, &executable, async {
                let _ = rx.await;
            })
            .await
        });
        tokio::time::timeout(Duration::from_secs(8), async {
            while !state.join("control.sock").exists() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let local = async |request: Process| {
            control::request(state, &control::Request::ProcessPilot { request })
                .await
                .unwrap()
        };
        assert!(
            local(Process::Inspect {
                profile_id: aid,
                job_id: scheduled,
                root: root.to_str().unwrap().into()
            })
            .await
            .ok
        );
        let consent = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let status = local(Process::Status { profile_id: aid }).await.data.unwrap();
                if let Some(consent) = status["consent"].as_object() {
                    break consent.clone();
                }
                assert_ne!(status["state"], "rejected");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert_eq!(consent["approval"]["body"]["job"], scheduled.to_string());
        assert_eq!(result(scheduled).await["status"]["state"], "pending_approval");
        assert!(
            !control::request(state, &control::Request::Connect { profile_id: aid })
                .await
                .unwrap()
                .ok
        );
        let consent_id = Uuid::parse_str(consent["id"].as_str().unwrap()).unwrap();
        let approve = Process::Approve {
            profile_id: aid,
            consent_id,
            digest: consent["approval"]["digest"].as_str().unwrap().into(),
        };
        assert!(
            !local(Process::Approve {
                profile_id: aid,
                consent_id,
                digest: "0".repeat(64)
            })
            .await
            .ok
        );
        assert!(local(approve.clone()).await.ok);
        assert!(!local(approve).await.ok);
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                if result(scheduled).await["status"]["state"] == "succeeded" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap();
        stop.send(()).unwrap();
        daemon.await.unwrap().unwrap();
    }
    let owner = LocalProcessOwner::new(Store::open(state).unwrap(), &binary).unwrap();
    // Daemon inspection refreshed the credential, so the pre-daemon access is no longer current.
    let config = owner.store().managed_config(aid).unwrap().unwrap();
    let access_a = roxi_agent::connections::credentials::CredentialClient::new(&config.issuer_origin, (*tls_a).clone())
        .unwrap()
        .refresh_managed(owner.store(), aid)
        .await
        .unwrap();
    let connect = async || {
        Box::pin(ManagedProcessSession::connect(
            owner.store(),
            aid,
            &access_a,
            tls_a.clone(),
        ))
        .await
        .unwrap()
    };
    let initial = connect().await;
    let first = submit(args(4096)).await;
    drop(initial);
    let mut other = Box::pin(ManagedProcessSession::connect(
        owner.store(),
        bid,
        access_b,
        tls_b.clone(),
    ))
    .await
    .unwrap();
    assert!(other.offer(first).await.is_err());
    drop(other);
    let mut session = connect().await;
    let offer = session.offer(first).await.unwrap();
    assert!(
        Box::pin(owner.execute_managed(
            session,
            offer,
            other_root,
            Arc::new(ProcessControl::default()),
            |_| panic!("wrong root reached approval")
        ))
        .await
        .is_err()
    );
    let mut session = connect().await;
    let offer = session.offer(first).await.unwrap();
    assert!(
        Box::pin(
            owner.execute_managed(session, offer, root, Arc::new(ProcessControl::default()), |_| Err(
                Error::Authentication
            ))
        )
        .await
        .is_err()
    );
    assert_eq!(result(first).await["status"]["state"], "pending_approval");
    // Local profile ownership can change while the operator approval is outstanding.
    let mut session = connect().await;
    let offer = session.offer(first).await.unwrap();
    let stale_consent =
        Box::pin(
            owner.execute_managed(session, offer, root, Arc::new(ProcessControl::default()), |_| {
                owner.store().set_enabled(aid, true)
            }),
        )
        .await;
    owner.store().set_enabled(aid, false).unwrap();
    assert!(matches!(stale_consent, Err(Error::Authentication)));
    assert_eq!(result(first).await["status"]["state"], "pending_approval");
    let mut session = connect().await;
    let offer = session.offer(first).await.unwrap();
    let receipt = Box::pin(owner.execute_managed(
        session,
        offer.clone(),
        root,
        Arc::new(ProcessControl::default()),
        |approval| {
            assert_eq!(approval.body["contract"], "roxi-managed-process-v1");
            assert_eq!(approval.body["device"], offer.device_id.to_string());
            assert_eq!(approval.body["operation_digest"], offer.operation_digest);
            Ok(())
        },
    ))
    .await
    .unwrap();
    assert_eq!(receipt.state, TerminalState::Succeeded, "{receipt:?}");
    let r = result(first).await;
    assert_eq!(r["status"]["state"], "succeeded");
    assert_eq!(r["receipt"]["stdout"], "workspace_probe_v1: ready\n");
    assert_eq!(r["receipt"]["truncated"], false);
    let output_args = |cursor: u32| json!({"organization_id":org,"project_id":project,"job_id":first,"stream":"stdout","cursor":cursor,"max_bytes":8});
    let mut offset = 0;
    let mut bytes = String::new();
    loop {
        let reply = call("read_process_output", output_args(offset)).await;
        let page = &reply["result"]["structuredContent"];
        assert_eq!(page["state"], "succeeded", "{reply}");
        assert_eq!(page["available"], true);
        let chunk = page["data"].as_str().unwrap();
        assert!(chunk.len() <= 8);
        bytes.push_str(chunk);
        if page["eof"] == true {
            assert!(page["next_cursor"].is_null());
            break;
        }
        let next = page["next_cursor"].as_u64().unwrap() as u32;
        assert!(next > offset);
        offset = next;
    }
    assert_eq!(bytes, "workspace_probe_v1: ready\n");
    let invalid = call("read_process_output", output_args(1000)).await;
    assert!(invalid["result"]["isError"] == true || !invalid["error"].is_null());
    let mut session = connect().await;
    let finished = session.offer(first).await.unwrap();
    assert!(session.claim(owner.store(), &finished).await.is_err());
    let dispatch = finished.dispatch_id.unwrap();
    let forged = roxi_agent::jobs::read::WireReceipt {
        state: "succeeded".into(),
        exit_code: 0,
        stdout: "not the recipe output".into(),
        stderr: String::new(),
        truncated: false,
    };
    assert!(session.complete(first, dispatch, &forged).await.is_err());
    Box::pin(owner.reconcile_managed(connect().await, first)).await.unwrap();
    let mut session = connect().await;
    let short = submit(args(3)).await;
    let offer = session.offer(short).await.unwrap();
    let receipt =
        Box::pin(owner.execute_managed(session, offer, root, Arc::new(ProcessControl::default()), |_| Ok(())))
            .await
            .unwrap();
    assert_eq!(receipt.stdout, "wor");
    assert!(receipt.truncated);
    let r = result(short).await;
    assert_eq!(r["receipt"]["stdout"], "wor");
    assert_eq!(r["receipt"]["truncated"], true);
    let mut session = connect().await;
    let cancelled = submit(args(100)).await;
    let offer = session.offer(cancelled).await.unwrap();
    let control = Arc::new(ProcessControl::default());
    control.cancel();
    let receipt = Box::pin(owner.execute_managed(session, offer, root, control, |_| Ok(())))
        .await
        .unwrap();
    assert_eq!(receipt.state, TerminalState::Cancelled);
    assert_eq!(result(cancelled).await["status"]["state"], "cancelled");
    Box::pin(owner.reconcile_managed(connect().await, cancelled))
        .await
        .unwrap();
    let mut session = connect().await;
    let remote_cancel = submit(args(100)).await;
    let offer = session.offer(remote_cancel).await.unwrap();
    let (lease, _) = session.claim(owner.store(), &offer).await.unwrap();
    cancel_intent::execute(a.id, org, project, &remote_cancel.to_string()).await?;
    assert!(!session.check(remote_cancel, lease.dispatch_id).await.unwrap());
    assert!(session.authorize(remote_cancel, lease.dispatch_id).await.is_err());
    session.cancel_ack(remote_cancel, lease.dispatch_id).await.unwrap();
    let mut session = connect().await;
    let released = submit(args(100)).await;
    let offer = session.offer(released).await.unwrap();
    let (lease, _) = session.claim(owner.store(), &offer).await.unwrap();
    let valid = roxi_agent::jobs::read::WireReceipt {
        state: "succeeded".into(),
        exit_code: 0,
        stdout: "workspace_probe_v1: ready\n".into(),
        stderr: String::new(),
        truncated: false,
    };
    assert!(session.complete(released, lease.dispatch_id, &valid).await.is_err());
    session.authorize(released, lease.dispatch_id).await.unwrap();
    assert!(session.authorize(released, lease.dispatch_id).await.is_err());
    assert!(
        cancel_intent::execute(a.id, org, project, &released.to_string())
            .await
            .is_err()
    );
    session.unknown(released, lease.dispatch_id).await.unwrap();
    assert!(session.complete(released, lease.dispatch_id, &valid).await.is_err());
    let mut session = connect().await;
    let race = submit(args(100)).await;
    let offer = session.offer(race).await.unwrap();
    let (lease, _) = session.claim(owner.store(), &offer).await.unwrap();
    cancel_intent::execute(a.id, org, project, &race.to_string()).await?;
    let failed = roxi_agent::jobs::read::WireReceipt {
        state: "failed".into(),
        exit_code: 1,
        stdout: String::new(),
        stderr: "Probe refused".into(),
        truncated: false,
    };
    let ack = session.complete(race, lease.dispatch_id, &failed).await.unwrap();
    assert_eq!(ack.state, "cancelled");
    assert!(!ack.duplicate);
    assert!(
        session
            .complete(race, lease.dispatch_id, &failed)
            .await
            .unwrap()
            .duplicate
    );
    let mut conflicting = failed.clone();
    conflicting.stderr = "Deadline exceeded".into();
    assert!(session.complete(race, lease.dispatch_id, &conflicting).await.is_err());
    let race_id = race.to_string();
    assert!(
        db::transaction(async |tx| db::query!(
            tx,
            "UPDATE remote_job_intents SET cancel_requested_at=NULL WHERE id=CAST({race_id} AS uuid)"
        )
        .update()
        .await)
        .await
        .is_err()
    );

    let mut session = connect().await;
    let stale = submit(args(100)).await;
    let offer = session.offer(stale).await.unwrap();
    let (lease, _) = session.claim(owner.store(), &offer).await.unwrap();
    let mut fresh = connect().await;
    assert!(session.authorize(stale, lease.dispatch_id).await.is_err());
    assert!(fresh.authorize(stale, lease.dispatch_id).await.is_err());
    fresh.unknown(stale, lease.dispatch_id).await.unwrap();
    assert_eq!(result(stale).await["status"]["state"], "unknown");
    let mut session = connect().await;
    let revoked = submit(args(100)).await;
    let offer = session.offer(revoked).await.unwrap();
    let (lease, _) = session.claim(owner.store(), &offer).await.unwrap();
    manage_grant::set(a.id, org, project, binding, &a.id.to_string(), "read").await?;
    assert!(
        app::domains::jobs::actions::show_receipt::execute(a.id, org, project, &first.to_string())
            .await
            .is_err()
    );
    assert!(session.authorize(revoked, lease.dispatch_id).await.is_err());
    manage_grant::set(a.id, org, project, binding, &a.id.to_string(), "execute").await?;
    qa_http(
        app.post("/oauth/revoke")
            .form([("client_id", client.as_str()), ("token", token.as_str())]),
    )
    .await
    .assert_ok();
    assert!(session.authorize(revoked, lease.dispatch_id).await.is_err());
    session.unknown(revoked, lease.dispatch_id).await.unwrap();
    assert_eq!(
        get_project_job::status(a.id, org, project, &revoked.to_string())
            .await?
            .state,
        "unknown"
    );
    assert_eq!(request_quota::own_usage(a.id, org).await?.used, before + 9);
    for id in [first, short, scheduled] {
        let id = id.to_string();
        let events = db::query!(
            "SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({id} AS uuid)"
        )
        .scalar::<String>()
        .await?
        .unwrap();
        assert_eq!(events, "created,claimed,process_authorized,succeeded");
    }
    assert_eq!(
        std::fs::read_to_string(root.join("read.txt")).unwrap(),
        "alpha scoped result"
    );
    assert_eq!(
        std::fs::read_to_string(other_root.join("read.txt")).unwrap(),
        "beta scoped result"
    );
    println!(
        "Process acceptance: real OAuth PKCE, MCP, mTLS, native fixed recipe, local consent, scoped receipts, cancel, current grant, unknown and quota passed"
    );
    Ok(())
}

#[cfg(all(feature = "local-mcp-oauth", feature = "qa-mutation-faults"))]
async fn process_recovery_fixture(
    app: &Application,
    mut pilot: roxi_agent::jobs::managed_pilot::ManagedReadPilot,
    profile: Uuid,
    actor: &User,
    org: &str,
    project: &str,
    workspace: &str,
    binding: &str,
    root: &std::path::Path,
    state: &std::path::Path,
    binary: &std::path::Path,
    faults: Arc<gateway::MutationFaults>,
) -> laravel::Result<()> {
    use app::domains::{
        jobs::actions::get_project_job, projects::actions::manage_grant, quota::actions::request_quota,
    };
    use laravel::testing::MakesHttpRequests;
    use roxi_agent::{
        daemon::{control, process_pilot::Request as Process},
        journal::{Journal, TerminalState},
        profiles::Store,
    };
    use serde_json::json;
    use std::time::Duration;
    let mode = std::env::var("ROXI_QA_PROCESS_RECOVERY").unwrap();
    if mode.starts_with("executable_") {
        return Box::pin(executable_process_fixture(
            app, pilot, profile, actor, org, project, workspace, binding, root, state, binary, faults, &mode,
        ))
        .await;
    }
    let crash_gate = Arc::new(gateway::MutationGate::default());
    let hold = mode.starts_with("hold_");
    let dual = mode.starts_with("dual_");
    let manifest = mode.starts_with("manifest_");
    let hold = hold || mode == "kill_hold";
    let manifest_expected = if manifest {
        use roxi_agent::jobs::process::{MANIFEST_FILES, manifest_record};
        // Actual disposable fixture contents; a symlink is refused, not followed.
        std::fs::write(root.join("composer.json"), r#"{"require":{"php":"^8.2"}}"#).unwrap();
        std::fs::write(root.join("composer.lock"), "not JSON").unwrap();
        std::os::unix::fs::symlink("composer.json", root.join("package-lock.json")).unwrap();
        MANIFEST_FILES
            .iter()
            .zip(["valid", "invalid", "missing", "refused"])
            .map(|(name, state)| manifest_record(name, state))
            .collect::<String>()
    } else {
        String::new()
    };

    let fault = match mode.as_str() {
        "hold_continue" | "hold_stop" | "hold_deadline" | "hold_revoke" | "hold_supersede" | "hold_poll_loss"
        | "hold_policy" | "kill_hold" => gateway::MutationFault::PauseOutput(crash_gate.clone()),
        "crash" | "cancel" => gateway::MutationFault::PauseAuthorize(crash_gate.clone()),
        "completion" => gateway::MutationFault::LoseCompletionReply,
        "claim_loss" => gateway::MutationFault::LoseClaimReply,
        "output" | "manifest_live" | "manifest_stop_race" => gateway::MutationFault::PauseOutput(crash_gate.clone()),
        "dual_live" | "dual_truncated" | "dual_crash" => gateway::MutationFault::PauseStderr(crash_gate.clone()),
        "dual_loss" | "dual_revoke" | "dual_unknown" => gateway::MutationFault::LoseOutputReply,
        "dual_backpressure" => gateway::MutationFault::PauseOutput(crash_gate.clone()),
        "output_loss" | "output_policy" | "manifest_loss" | "manifest_policy" => {
            gateway::MutationFault::LoseOutputReply
        }
        "authorize" => gateway::MutationFault::LoseAuthorizeReply,
        "stall" => gateway::MutationFault::StallCheck,
        _ => panic!("unsupported recovery fixture"),
    };
    manage_grant::set(actor.id, org, project, binding, &actor.id.to_string(), "execute").await?;
    let (token, client) = Box::pin(issue_local_operation_token(app, actor, org, true)).await?;
    app::mcp::tools::read_pilot::register_oauth();
    let before = request_quota::own_usage(actor.id, org).await?.used;
    let input = json!({"organization_id":org,"project":project,"machine":"app","workspace":workspace,"request_id":Uuid::new_v4().to_string(),
        "recipe":if manifest{"workspace_manifest_check_v1"}else if dual{"workspace_probe_dual_v1"}else if hold{"workspace_probe_hold_v1"}else{"workspace_probe_v1"},"cwd":".","runtime_ms":if mode=="hold_deadline"{1200}else if hold{6500}else{1000},"output_limit_bytes":if mode=="dual_truncated"{31}else{4096}});
    let response=qa_http(app.post("/api/mcp/projects").header("authorization",format!("Bearer {token}"))
        .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"start_process","arguments":input}}))).await;
    response.assert_ok();
    let result = response.json();
    assert_eq!(
        result["result"]["structuredContent"]["intent"]["state"], "pending_approval",
        "{result}"
    );
    let id = Uuid::parse_str(result["result"]["structuredContent"]["intent"]["id"].as_str().unwrap()).unwrap();
    let page = async |cursor: u32, stream: &str| {
        let response=qa_http(app.post("/api/mcp/projects").header("authorization",format!("Bearer {token}"))
            .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"read_process_output","arguments":{
                "organization_id":org,"project_id":project,"job_id":id.to_string(),"stream":stream,"cursor":cursor,"max_bytes":4096
            }}}))).await;
        response.assert_ok();
        let body = response.json();
        assert_ne!(body["result"]["isError"], true, "{body}");
        body["result"]["structuredContent"].clone()
    };
    let interact = async |bearer: &str, action: &str| {
        let response=qa_http(app.post("/api/mcp/projects").header("authorization",format!("Bearer {bearer}"))
            .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"interact_process","arguments":{
                "organization_id":org,"project_id":project,"job_id":id.to_string(),"interaction":action
            }}}))).await;
        response.assert_ok();
        response.json()
    };
    let kill =
        async |bearer: &str| {
            let response=qa_http(app.post("/api/mcp/projects").header("authorization",format!("Bearer {bearer}"))
            .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"kill_process","arguments":{
                "organization_id":org,"project_id":project,"job_id":id.to_string()
            }}}))).await;
            response.assert_ok();
            response.json()
        };
    let denied = |body: &serde_json::Value| body.get("error").is_some() || body["result"]["isError"] == true;
    let alternate = if matches!(mode.as_str(), "hold_continue" | "kill_hold") {
        Some(
            Box::pin(issue_local_operation_token_inner(app, actor, org, true, false))
                .await?
                .0,
        )
    } else {
        None
    };
    if manifest || mode == "kill_hold" {
        assert!(denied(&kill(&token).await));
    }
    if hold {
        assert!(denied(&interact(&token, "continue").await));
        assert!(denied(&interact(&token, "stop").await));
    }
    if mode == "manifest_policy" {
        use roxi_agent::connections::managed_process::{ControlRequest, ManagedProcessSession};
        use roxi_agent::jobs::read::WireReceipt;
        pilot.shutdown().await.unwrap();
        drop(pilot);
        let store = Store::open(state).unwrap();
        let mut session = ManagedProcessSession::open_local(&store, profile).await.unwrap();
        let offer = session.offer(id).await.unwrap();
        let (lease, _) = session.claim(&store, &offer).await.unwrap();
        let dispatch = lease.dispatch_id;
        let first = &manifest_expected[..32];
        assert!(session.append_stream(id, dispatch, false, 0, first).await.is_err());
        session.authorize(id, dispatch).await.unwrap();
        assert!(session.append_stream(id, dispatch, true, 0, first).await.is_err());
        assert!(
            session
                .append_stream(id, dispatch, false, 0, "arbitrary text")
                .await
                .is_err()
        );
        assert!(
            session
                .append_stream(id, dispatch, false, 32, &manifest_expected[32..64])
                .await
                .is_err()
        );
        // Keep the existing ten-frame/second transport limit.
        tokio::time::sleep(Duration::from_millis(1100)).await;
        session.append_stream(id, dispatch, false, 0, first).await.unwrap();
        session.append_stream(id, dispatch, false, 0, first).await.unwrap();
        assert!(
            session
                .append_stream(
                    id,
                    dispatch,
                    false,
                    0,
                    &roxi_agent::jobs::process::manifest_record("composer.json", "missing")
                )
                .await
                .is_err()
        );
        let invalid = WireReceipt {
            state: "succeeded".into(),
            exit_code: 0,
            stdout: format!("{}{}", &manifest_expected[..32], "x".repeat(96)),
            stderr: String::new(),
            truncated: false,
        };
        assert!(session.complete(id, dispatch, &invalid).await.is_err());
        assert!(denied(&interact(&token, "continue").await));
        assert!(!denied(&kill(&token).await));
        assert_eq!(session.poll_control(id, dispatch).await.unwrap(), ControlRequest::Stop);
        let id_text = id.to_string();
        let invalid = "z".repeat(32);
        assert!(db::transaction(async |tx|db::query!(tx,"UPDATE remote_job_intents SET process_observed_stdout=process_observed_stdout||{invalid} WHERE id=CAST({id_text} AS uuid)").update().await).await.is_err());
        let mut fresh = ManagedProcessSession::open_local(&store, profile).await.unwrap();
        assert!(
            fresh
                .append_stream(id, dispatch, false, 32, &manifest_expected[32..64])
                .await
                .is_err()
        );
        fresh.unknown(id, dispatch).await.unwrap();
        assert!(denied(&kill(&token).await));
        assert!(
            get_project_job::result(actor.id, org, project, &id.to_string())
                .await?
                .receipt
                .is_none()
        );
        assert_eq!(page(0, "stdout").await["data"], first);
        assert_eq!(page(0, "stdout").await["state"], "unknown");
        assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 1);
        println!(
            "Manifest policy: pre-GO, wrong stream/order, arbitrary output, changed prefix, forged receipt, stale session and terminal stop denied"
        );
        return Ok(());
    }
    if mode == "dual_unknown" {
        use roxi_agent::{connections::managed_process::ManagedProcessSession, jobs::process::LocalProcessOwner};
        pilot.shutdown().await.unwrap();
        drop(pilot);
        let store = Store::open(state).unwrap();
        let mut session = ManagedProcessSession::open_local(&store, profile).await.unwrap();
        let offer = session.offer(id).await.unwrap();
        let (lease, _) = session.claim(&store, &offer).await.unwrap();
        let dispatch = lease.dispatch_id;
        assert!(
            session
                .append_stream(id, dispatch, false, 0, "workspace_probe_")
                .await
                .is_err()
        );
        session.authorize(id, dispatch).await.unwrap();
        assert!(
            session
                .append_stream(id, dispatch, true, 0, "workspace_probe_")
                .await
                .is_err()
        );
        assert!(
            session
                .append_stream(id, dispatch, false, 0, "arbitrary")
                .await
                .is_err()
        );
        session
            .append_stream(id, dispatch, false, 0, "workspace_probe_")
            .await
            .unwrap();
        assert!(
            session
                .append_stream(id, dispatch, true, 16, "v1: diagnostic\n")
                .await
                .is_err()
        );
        // Model the durable local pre-receipt crash snapshot, independently
        // exercised with a real Worker in the Runner native crash test.
        let identity = offer.identity();
        let proof = app::domains::devices::services::enrollment_crypto::digest_hex(&format!(
            "roxi-managed-process-v1\n{}\n{dispatch}",
            offer.proof_message()
        ));
        let dir = store.profile_dir(profile);
        let journal = Journal::open_process(&dir, profile).await.unwrap();
        journal.accept_new(identity, &proof).await.unwrap();
        journal.mark_running(identity).await.unwrap();
        journal.close().await;
        let pool = sqlx::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new().filename(dir.join("process-journal.sqlite")),
        )
        .await
        .unwrap();
        sqlx::query("INSERT INTO process_output_spool(job_id,stdout,stderr) VALUES(?,?,?)")
            .bind(id.to_string())
            .bind("workspace_probe_v1: ready\n")
            .bind("workspace_probe_")
            .execute(&pool)
            .await
            .unwrap();
        pool.close().await;
        drop(session);
        let owner = LocalProcessOwner::new(store, binary).unwrap();
        let mut fresh = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
        assert!(
            fresh
                .append_stream(id, dispatch, false, 16, "v1: ready\n")
                .await
                .is_err()
        );
        owner.reconcile_managed(fresh, id).await.unwrap();
        let fresh = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
        owner.reconcile_managed(fresh, id).await.unwrap();
        let out = page(0, "stdout").await;
        let err = page(0, "stderr").await;
        assert_eq!(out["data"], "workspace_probe_v1: ready\n");
        assert_eq!(err["data"], "workspace_probe_");
        assert_eq!(err["state"], "unknown");
        assert_eq!(err["source"], "observed");
        assert_eq!(err["eof"], true);
        assert!(
            get_project_job::result(actor.id, org, project, &id.to_string())
                .await?
                .receipt
                .is_none()
        );
        let id_str = id.to_string();
        let events=db::query!("SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({id_str} AS uuid)").scalar::<String>().await?.unwrap();
        assert_eq!(events, "created,claimed,process_authorized,unknown");
        assert!(
            db::transaction(async |tx| db::query!(
                tx,
                "UPDATE remote_job_intents SET process_observed_stderr='' WHERE id=CAST({id_str} AS uuid)"
            )
            .update()
            .await)
            .await
            .is_err()
        );
        assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 1);
        println!(
            "Dual unknown reconciliation: scoped pre-receipt local crash snapshot, real mTLS, current-session fence and no fabricated result"
        );
        return Ok(());
    }
    if mode == "hold_policy" {
        use roxi_agent::connections::managed_process::{ControlRequest, ManagedProcessSession};
        pilot.shutdown().await.unwrap();
        drop(pilot);
        let store = Store::open(state).unwrap();
        let mut session = ManagedProcessSession::open_local(&store, profile).await.unwrap();
        let offer = session.offer(id).await.unwrap();
        let (lease, _) = session.claim(&store, &offer).await.unwrap();
        let dispatch = lease.dispatch_id;
        assert!(session.poll_control(id, dispatch).await.is_err());
        session.authorize(id, dispatch).await.unwrap();
        assert_eq!(
            session.poll_control(id, dispatch).await.unwrap(),
            ControlRequest::Current
        );
        assert!(session.poll_control(id, Uuid::new_v4()).await.is_err());
        assert!(denied(&interact(&token, "continue").await));
        let valid = roxi_agent::jobs::read::WireReceipt {
            state: "succeeded".into(),
            exit_code: 0,
            stdout: "workspace_probe_v1: ready\n".into(),
            stderr: String::new(),
            truncated: false,
        };
        assert!(session.complete(id, dispatch, &valid).await.is_err());
        session
            .append_output(id, dispatch, 0, "workspace_probe_")
            .await
            .unwrap();
        // Preserve the production gateway ten-frames/second budget.
        tokio::time::sleep(Duration::from_millis(1100)).await;
        manage_grant::set(actor.id, org, project, binding, &actor.id.to_string(), "read").await?;
        assert!(denied(&interact(&token, "stop").await));
        assert!(session.poll_control(id, dispatch).await.is_err());
        manage_grant::set(actor.id, org, project, binding, &actor.id.to_string(), "execute").await?;
        assert!(!denied(&interact(&token, "stop").await));
        assert_eq!(session.poll_control(id, dispatch).await.unwrap(), ControlRequest::Stop);
        assert!(session.complete(id, dispatch, &valid).await.is_err());
        let mut fresh = ManagedProcessSession::open_local(&store, profile).await.unwrap();
        assert!(fresh.poll_control(id, dispatch).await.is_err());
        fresh.unknown(id, dispatch).await.unwrap();
        assert!(denied(&interact(&token, "stop").await));
        let id_str = id.to_string();
        assert!(db::transaction(async |tx|db::query!(tx,"UPDATE remote_job_intents SET process_control_request='continue',process_continue_requested=true WHERE id=CAST({id_str} AS uuid)").update().await).await.is_err());
        assert!(
            get_project_job::result(actor.id, org, project, &id.to_string())
                .await?
                .receipt
                .is_none()
        );
        assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 1);
        println!(
            "Hold control policy: wrong dispatch, pre-GO, no output, success without continue, revoked workspace, stale generation and terminal mutation denied"
        );
        return Ok(());
    }
    if mode == "output_policy" {
        use roxi_agent::connections::managed_process::ManagedProcessSession;
        pilot.shutdown().await.unwrap();
        drop(pilot);
        let store = Store::open(state).unwrap();
        let mut session = ManagedProcessSession::open_local(&store, profile).await.unwrap();
        let offer = session.offer(id).await.unwrap();
        let (lease, _) = session.claim(&store, &offer).await.unwrap();
        let dispatch = lease.dispatch_id;
        assert!(
            session
                .append_output(id, dispatch, 0, "workspace_probe_")
                .await
                .is_err()
        );
        session.authorize(id, dispatch).await.unwrap();
        assert!(
            session
                .append_output(id, Uuid::new_v4(), 0, "workspace_probe_")
                .await
                .is_err()
        );
        assert!(session.append_output(id, dispatch, 16, "v1: ready\n").await.is_err());
        assert!(session.append_output(id, dispatch, 0, "unexpected").await.is_err());
        tokio::time::sleep(Duration::from_millis(1100)).await;
        session
            .append_output(id, dispatch, 0, "workspace_probe_")
            .await
            .unwrap();
        session
            .append_output(id, dispatch, 0, "workspace_probe_")
            .await
            .unwrap();
        assert!(session.append_output(id, dispatch, 15, "_v1").await.is_err());
        let first = page(0, "stdout").await;
        assert_eq!(first["data"], "workspace_probe_");
        assert_eq!(first["next_cursor"], 16);
        manage_grant::set(actor.id, org, project, binding, &actor.id.to_string(), "read").await?;
        assert!(
            app::domains::jobs::actions::read_process_output::execute(
                actor.id,
                org,
                project,
                &id.to_string(),
                app::domains::jobs::actions::read_process_output::Stream::Stdout,
                0,
                4096
            )
            .await
            .is_err()
        );
        assert!(session.append_output(id, dispatch, 16, "v1: ready\n").await.is_err());
        manage_grant::set(actor.id, org, project, binding, &actor.id.to_string(), "execute").await?;
        let mut fresh = ManagedProcessSession::open_local(&store, profile).await.unwrap();
        assert!(fresh.append_output(id, dispatch, 16, "v1: ready\n").await.is_err());
        fresh.unknown(id, dispatch).await.unwrap();
        assert!(fresh.append_output(id, dispatch, 16, "v1: ready\n").await.is_err());
        let final_page = page(0, "stdout").await;
        assert_eq!(final_page["state"], "unknown");
        assert_eq!(final_page["source"], "observed");
        assert_eq!(final_page["data"], "workspace_probe_");
        assert_eq!(final_page["eof"], true);
        assert!(
            get_project_job::result(actor.id, org, project, &id.to_string())
                .await?
                .receipt
                .is_none()
        );
        assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 1);
        println!(
            "Process output policy: no pre-GO, gap, wrong dispatch, forged text, partial replay, revoked grant, stale generation or post-terminal append; unknown prefix preserved"
        );
        return Ok(());
    }
    faults.arm(id, fault);
    pilot.shutdown().await.unwrap();
    drop(pilot);
    let start = || {
        let dir = state.to_owned();
        let executable = binary.to_owned();
        let (stop, rx) = tokio::sync::oneshot::channel::<()>();
        let task = laravel::task::spawn(async move {
            roxi_agent::daemon::run_isolated_process_pilot(&dir, &executable, async {
                let _ = rx.await;
            })
            .await
        });
        (stop, task)
    };
    let local = async |request: Process| {
        control::request(state, &control::Request::ProcessPilot { request })
            .await
            .unwrap()
    };
    let ready = async || {
        tokio::time::timeout(Duration::from_secs(8), async {
            while control::request(
                state,
                &control::Request::ProcessPilot {
                    request: Process::Status { profile_id: profile },
                },
            )
            .await
            .is_err()
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap()
    };
    let until = async |expected: &str| {
        tokio::time::timeout(Duration::from_secs(15), async {
            loop {
                let status = local(Process::Status { profile_id: profile }).await.data.unwrap();
                if status["state"] == expected {
                    return status;
                }
                assert_ne!(status["state"], "rejected", "{status}");
                assert_ne!(status["state"], "reconcile_rejected", "{status}");
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("daemon did not reach {expected} for {mode}"))
    };
    // Spawn only this disposable QA executable in crash mode. A guard
    // reaps that exact child even if the test fails.
    struct CrashChild(std::process::Child);
    impl Drop for CrashChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut child = if matches!(mode.as_str(), "crash" | "dual_crash") {
        Some(CrashChild(
            std::process::Command::new(binary)
                .arg("daemon-process-pilot-isolated")
                .arg(state)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap(),
        ))
    } else {
        None
    };
    let normal = if child.is_none() { Some(start()) } else { None };
    ready().await;
    assert!(
        local(Process::Inspect {
            profile_id: profile,
            job_id: id,
            root: root.to_str().unwrap().into()
        })
        .await
        .ok
    );
    let status = until("awaiting_consent").await;
    let consent = &status["consent"];
    assert_eq!(consent["approval"]["body"]["job"], id.to_string());
    assert!(
        local(Process::Approve {
            profile_id: profile,
            consent_id: Uuid::parse_str(consent["id"].as_str().unwrap()).unwrap(),
            digest: consent["approval"]["digest"].as_str().unwrap().into()
        })
        .await
        .ok
    );
    if let Some(child) = child.as_mut() {
        tokio::time::timeout(Duration::from_secs(8), crash_gate.entered())
            .await
            .unwrap();
        if mode == "dual_crash" {
            // Read-only QA snapshot; wait for the real native owner's receipt
            // while its publisher is blocked on the stderr ACK.
            let db_path = state
                .join("profiles")
                .join(profile.to_string())
                .join("process-journal.sqlite");
            let pool = sqlx::SqlitePool::connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(db_path)
                    .read_only(true),
            )
            .await
            .unwrap();
            tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM job_receipts WHERE job_id=?")
                        .bind(id.to_string())
                        .fetch_one(&pool)
                        .await
                        .unwrap();
                    if n == 1 {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            pool.close().await;
        }
        // The real native worker has proved confinement and the durable
        // running row exists. Kill only the spawned QA owner before GO.
        assert!(Store::open(state).is_err());
        child.0.kill().unwrap();
        child.0.wait().unwrap();
        crash_gate.release();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if let Ok(store) = Store::open(state) {
                    drop(store);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
    } else {
        if mode == "cancel" {
            tokio::time::timeout(Duration::from_secs(8), crash_gate.entered())
                .await
                .unwrap();
            app::domains::jobs::actions::cancel_intent::execute(actor.id, org, project, &id.to_string()).await?;
            crash_gate.release();
        }
        if mode == "dual_backpressure" {
            tokio::time::timeout(Duration::from_secs(8), crash_gate.entered())
                .await
                .unwrap();
            let out = page(0, "stdout").await;
            assert_eq!(out["data"], "workspace_probe_");
            assert_eq!(page(0, "stderr").await["available"], false);
            // The real worker must finish capture and durable receipt while
            // the first network ACK is paused and the one-slot wakeup fills.
            let db_path = state
                .join("profiles")
                .join(profile.to_string())
                .join("process-journal.sqlite");
            let pool = sqlx::SqlitePool::connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(db_path)
                    .read_only(true),
            )
            .await
            .unwrap();
            tokio::time::timeout(Duration::from_secs(1), async {
                loop {
                    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM job_receipts WHERE job_id=?")
                        .bind(id.to_string())
                        .fetch_one(&pool)
                        .await
                        .unwrap();
                    if n == 1 {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            })
            .await
            .unwrap();
            let (out, err): (String, String) =
                sqlx::query_as("SELECT stdout,stderr FROM process_output_spool WHERE job_id=?")
                    .bind(id.to_string())
                    .fetch_one(&pool)
                    .await
                    .unwrap();
            assert_eq!(out, "workspace_probe_v1: ready\n");
            assert_eq!(err, "workspace_probe_v1: diagnostic\n");
            pool.close().await;
            crash_gate.release();
        }
        if matches!(mode.as_str(), "dual_live" | "dual_truncated") {
            tokio::time::timeout(Duration::from_secs(8), crash_gate.entered())
                .await
                .unwrap();
            let stdout = page(0, "stdout").await;
            let stderr = page(0, "stderr").await;
            assert_eq!(stdout["data"], "workspace_probe_v1: ready\n");
            assert_eq!(stdout["next_cursor"], 26);
            assert_eq!(
                stderr["data"],
                if mode == "dual_truncated" {
                    "works"
                } else {
                    "workspace_probe_"
                }
            );
            assert_eq!(stderr["source"], "observed");
            assert_eq!(stderr["state"], "claimed");
            let offset = if mode == "dual_truncated" { 5 } else { 16 };
            assert_eq!(stderr["next_cursor"], offset);
            let tail = page(offset, "stderr").await;
            assert_eq!(tail["data"], "");
            assert_eq!(tail["next_cursor"], offset);
            assert_eq!(tail["eof"], false);
            crash_gate.release();
        }
        if matches!(mode.as_str(), "manifest_live" | "manifest_stop_race") {
            tokio::time::timeout(Duration::from_secs(8), crash_gate.entered())
                .await
                .unwrap();
            let first = page(0, "stdout").await;
            assert_eq!(first["data"], &manifest_expected[..32]);
            assert_eq!(first["next_cursor"], 32);
            assert_eq!(first["source"], "observed");
            assert_eq!(first["state"], "claimed");
            assert_eq!(first["eof"], false);
            assert_eq!(page(32, "stdout").await["data"], "");
            assert!(denied(&interact(&token, "continue").await));
            if mode == "manifest_stop_race" {
                // Guarantee that the actual worker has completed locally
                // while the first observed output ACK is still paused.
                let path = state
                    .join("profiles")
                    .join(profile.to_string())
                    .join("process-journal.sqlite");
                let pool = sqlx::SqlitePool::connect_with(
                    sqlx::sqlite::SqliteConnectOptions::new().filename(path).read_only(true),
                )
                .await
                .unwrap();
                tokio::time::timeout(Duration::from_secs(1), async {
                    loop {
                        let n: i64 = sqlx::query_scalar("SELECT count(*) FROM job_receipts WHERE job_id=?")
                            .bind(id.to_string())
                            .fetch_one(&pool)
                            .await
                            .unwrap();
                        if n == 1 {
                            break;
                        }
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                })
                .await
                .unwrap();
                pool.close().await;
                let reply = kill(&token).await;
                assert!(!denied(&reply), "{reply}");
                assert_eq!(reply["result"]["structuredContent"]["state"], "claimed");
                assert_eq!(reply["result"]["structuredContent"]["process_control_request"], "stop");
            }
            crash_gate.release();
        }
        if mode == "output" {
            tokio::time::timeout(Duration::from_secs(8), crash_gate.entered())
                .await
                .unwrap();
            let first = page(0, "stdout").await;
            assert_eq!(first["state"], "claimed");
            assert_eq!(first["source"], "observed");
            assert_eq!(first["data"], "workspace_probe_");
            assert_eq!(first["next_cursor"], 16);
            assert_eq!(first["eof"], false);
            let tail = page(16, "stdout").await;
            assert_eq!(tail["data"], "");
            assert_eq!(tail["next_cursor"], 16);
            assert_eq!(tail["eof"], false);
            let stderr = page(0, "stderr").await;
            assert_eq!(stderr["available"], false);
            assert_eq!(stderr["eof"], false);
            crash_gate.release();
        }
        if hold {
            tokio::time::timeout(Duration::from_secs(8), crash_gate.entered())
                .await
                .unwrap();
            let first = page(0, "stdout").await;
            assert_eq!(first["state"], "claimed");
            assert_eq!(first["source"], "observed");
            assert_eq!(first["data"], "workspace_probe_");
            assert_eq!(first["eof"], false);
            if mode == "hold_continue" {
                assert!(denied(&interact(alternate.as_ref().unwrap(), "continue").await));
                assert!(denied(&interact(&token, "arbitrary input").await));
                let reply = interact(&token, "continue").await;
                assert!(!denied(&reply), "{reply}");
                assert_eq!(reply["result"]["structuredContent"]["state"], "claimed");
                assert_eq!(
                    reply["result"]["structuredContent"]["process_control_request"],
                    "continue"
                );
                assert!(!denied(&interact(&token, "continue").await));
            } else if mode == "kill_hold" {
                assert!(denied(&kill(alternate.as_ref().unwrap()).await));
                let reply = kill(&token).await;
                assert!(!denied(&reply), "{reply}");
                assert_eq!(reply["result"]["structuredContent"]["state"], "claimed");
                assert_eq!(reply["result"]["structuredContent"]["process_control_request"], "stop");
                assert!(!denied(&kill(&token).await));
                assert!(denied(&interact(&token, "continue").await));
            } else if matches!(mode.as_str(), "hold_stop" | "hold_supersede") {
                if mode == "hold_supersede" {
                    assert!(!denied(&interact(&token, "continue").await));
                }

                let reply = interact(&token, "stop").await;
                assert!(!denied(&reply), "{reply}");
                assert_eq!(reply["result"]["structuredContent"]["state"], "claimed");
                assert_eq!(reply["result"]["structuredContent"]["process_control_request"], "stop");
                assert!(!denied(&interact(&token, "stop").await));
                assert!(denied(&interact(&token, "continue").await));
            } else if mode == "hold_poll_loss" {
                assert!(!denied(&interact(&token, "stop").await));
                faults.arm(id, gateway::MutationFault::StallProcessPoll);
            } else if mode == "hold_revoke" {
                qa_http(
                    app.post("/oauth/revoke")
                        .form([("client_id", client.as_str()), ("token", token.as_str())]),
                )
                .await
                .assert_ok();
            }
            crash_gate.release();
        }
        until("idle").await;
        let (stop, daemon) = normal.unwrap();
        stop.send(()).unwrap();
        daemon.await.unwrap().unwrap();
    }

    let identity = roxi_agent::journal::JobIdentity {
        id,
        project_id: Uuid::parse_str(project).unwrap(),
        workspace_id: Uuid::parse_str(workspace).unwrap(),
        actor_id: actor.id,
    };
    if mode == "claim_loss" {
        use app::domains::jobs::actions::read_lease;

        // The signed claim committed, but the daemon never received a lease.
        let id_text = id.to_string();
        let lease = db::query!(
            "SELECT state,process_authorized_at IS NULL AND receipt IS NULL AND
          dispatch_id IS NOT NULL AND lease_expires_at = claimed_at + interval '120 seconds'
          FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)"
        )
        .select_one_as::<(String, bool)>()
        .await?
        .unwrap();
        assert_eq!(lease, ("claimed".to_owned(), true));
        {
            let store = Store::open(state).unwrap();
            let journal = Journal::open_process(&store.profile_dir(profile), profile)
                .await
                .unwrap();
            assert!(journal.audit(identity).await.unwrap().is_empty());
            assert!(journal.receipt(identity).await.unwrap().is_none());
            assert!(journal.unknown_jobs().await.unwrap().is_empty());
            journal.close().await;
        }
        let (stop, daemon) = start();
        ready().await;
        let reject_replay = async || {
            assert!(
                local(Process::Reconcile {
                    profile_id: profile,
                    job_id: id
                })
                .await
                .ok
            );
            until("reconcile_rejected").await;
        };
        reject_replay().await;

        // Read the real deadline. Do not fast-forward or mutate the lease row.
        tokio::time::timeout(Duration::from_secs(125), async {
            loop {
                let expired = db::query!(
                    "SELECT lease_expires_at <= clock_timestamp()
                    FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)"
                )
                .scalar::<bool>()
                .await?
                .unwrap();
                if expired {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            Ok::<_, laravel::Error>(())
        })
        .await
        .expect("unacknowledged claim did not expire")?;
        assert_eq!(read_lease::expire().await?, 1);
        assert_eq!(read_lease::expire().await?, 0);
        reject_replay().await;
        stop.send(()).unwrap();
        daemon.await.unwrap().unwrap();

        let terminal = get_project_job::result(actor.id, org, project, &id_text).await?;
        assert!(terminal.receipt.is_none());
        assert_eq!(
            get_project_job::status(actor.id, org, project, &id_text).await?.state,
            "unknown"
        );
        let out = page(0, "stdout").await;
        assert_eq!(out["eof"], true);
        assert_eq!(out["available"], false);
        let audit = db::query!(
            "SELECT string_agg(event,',' ORDER BY seq)
            FROM remote_job_intent_events WHERE intent_id=CAST({id_text} AS uuid)"
        )
        .scalar::<String>()
        .await?
        .unwrap();
        assert_eq!(audit, "created,claimed,unknown");
        assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 1);
        println!(
            "Actual managed Claim reply loss: real 120-second expiry, no GO or local proof, restart replay rejected"
        );
        return Ok(());
    }
    {
        let store = Store::open(state).unwrap();
        let journal = Journal::open_process(&store.profile_dir(profile), profile)
            .await
            .unwrap();
        if manifest {
            let receipt = journal.receipt(identity).await.unwrap().unwrap();
            assert_eq!(receipt.state, TerminalState::Succeeded, "{receipt:?}");
            assert_eq!(receipt.stdout, manifest_expected);
            assert_eq!(receipt.stderr, "");
            assert!(!receipt.truncated);
            let pending = journal.unreconciled_receipts().await.unwrap();
            if mode == "manifest_loss" {
                assert_eq!(pending.len(), 1);
                assert_eq!(
                    journal.process_spool(identity, &pending[0].digest).await.unwrap(),
                    Some((manifest_expected.clone(), String::new()))
                );
                assert_eq!(page(0, "stdout").await["data"], &manifest_expected[..32]);
            } else {
                assert!(pending.is_empty());
            }
        } else if dual {
            let receipt = journal.receipt(identity).await.unwrap().unwrap();
            assert_eq!(receipt.state, TerminalState::Succeeded, "{receipt:?}");
            assert_eq!(receipt.stdout, "workspace_probe_v1: ready\n");
            let expected_err = if mode == "dual_truncated" {
                "works"
            } else {
                "workspace_probe_v1: diagnostic\n"
            };
            assert_eq!(receipt.stderr, expected_err);
            assert_eq!(receipt.truncated, mode == "dual_truncated");
            if matches!(mode.as_str(), "dual_loss" | "dual_crash" | "dual_revoke") {
                let pending = journal.unreconciled_receipts().await.unwrap();
                assert_eq!(pending.len(), 1);
                assert_eq!(
                    journal.process_spool(identity, &pending[0].digest).await.unwrap(),
                    Some((receipt.stdout.clone(), receipt.stderr.clone()))
                );
                assert!(
                    journal
                        .process_spool(identity, &"ff".repeat(32))
                        .await
                        .unwrap()
                        .is_none()
                );
                assert_eq!(
                    get_project_job::status(actor.id, org, project, &id.to_string())
                        .await?
                        .state,
                    "claimed"
                );
                if mode == "dual_loss" {
                    assert_eq!(page(0, "stderr").await["available"], false);
                }
            } else {
                assert!(journal.unreconciled_receipts().await.unwrap().is_empty());
                assert_eq!(
                    get_project_job::status(actor.id, org, project, &id.to_string())
                        .await?
                        .state,
                    "succeeded"
                );
            }
        } else if hold {
            let receipt = journal.receipt(identity).await.unwrap().unwrap();
            let (expected, hub) = match mode.as_str() {
                "hold_continue" => (TerminalState::Succeeded, "succeeded"),
                "hold_deadline" => (TerminalState::Failed, "failed"),
                _ => (TerminalState::Cancelled, "cancelled"),
            };
            assert_eq!(receipt.state, expected, "{receipt:?}");
            if mode == "hold_deadline" {
                assert_eq!(receipt.stderr, "Deadline exceeded");
            }
            assert_eq!(
                get_project_job::status(actor.id, org, project, &id.to_string())
                    .await?
                    .state,
                if mode == "hold_poll_loss" { "claimed" } else { hub }
            );
            if mode == "hold_poll_loss" {
                assert_eq!(journal.unreconciled_receipts().await.unwrap().len(), 1);
                assert_eq!(page(0, "stdout").await["eof"], false);
            } else {
                assert!(journal.unreconciled_receipts().await.unwrap().is_empty());
            }
        } else if mode == "output" {
            assert_eq!(
                journal.receipt(identity).await.unwrap().unwrap().state,
                TerminalState::Succeeded
            );
            assert!(journal.unreconciled_receipts().await.unwrap().is_empty());
        } else if matches!(mode.as_str(), "completion" | "output_loss") {
            let receipts = journal.unreconciled_receipts().await.unwrap();
            assert_eq!(receipts.len(), 1);
            assert_eq!(receipts[0].identity, identity);
            assert_eq!(receipts[0].receipt.state, TerminalState::Succeeded);
            assert_eq!(
                get_project_job::status(actor.id, org, project, &id.to_string())
                    .await?
                    .state,
                if mode == "output_loss" { "claimed" } else { "succeeded" }
            );
            if mode == "output_loss" {
                let first = page(0, "stdout").await;
                assert_eq!(first["source"], "observed");
                assert_eq!(first["data"], "workspace_probe_");
                assert_eq!(first["next_cursor"], 16);
                assert_eq!(first["eof"], false);
            }
        } else if mode == "cancel" {
            assert_eq!(
                journal.receipt(identity).await.unwrap().unwrap().state,
                TerminalState::Cancelled
            );
            assert!(journal.unknown_jobs().await.unwrap().is_empty());
            assert_eq!(
                get_project_job::status(actor.id, org, project, &id.to_string())
                    .await?
                    .state,
                "cancelled"
            );
        } else {
            if mode == "crash" {
                assert!(journal.unknown_jobs().await.unwrap().is_empty());
                assert_eq!(journal.audit(identity).await.unwrap().last().unwrap().1, "running");
            } else {
                assert_eq!(journal.unknown_jobs().await.unwrap(), vec![identity]);
            }
            assert!(journal.receipt(identity).await.unwrap().is_none());
            assert_eq!(
                get_project_job::status(actor.id, org, project, &id.to_string())
                    .await?
                    .state,
                "claimed"
            );
        }
        journal.close().await;
    }
    if mode == "crash" {
        // Verify startup recovery on its own, before any reconcile call.
        let (stop, daemon) = start();
        ready().await;
        stop.send(()).unwrap();
        daemon.await.unwrap().unwrap();
        let store = Store::open(state).unwrap();
        let journal = Journal::open_process(&store.profile_dir(profile), profile)
            .await
            .unwrap();
        assert_eq!(journal.unknown_jobs().await.unwrap(), vec![identity]);
        assert!(journal.receipt(identity).await.unwrap().is_none());
        journal.close().await;
    }
    if mode == "dual_revoke" {
        qa_http(
            app.post("/oauth/revoke")
                .form([("client_id", client.as_str()), ("token", token.as_str())]),
        )
        .await
        .assert_ok();
    }
    let (stop, daemon) = start();
    ready().await;
    for _ in 0..2 {
        assert!(
            local(Process::Reconcile {
                profile_id: profile,
                job_id: id
            })
            .await
            .ok
        );
        let r = until("reconciled").await;
        assert_eq!(r["job_id"], id.to_string());
    }
    stop.send(()).unwrap();
    daemon.await.unwrap().unwrap();
    let expected = match mode.as_str() {
        "completion" | "output" | "output_loss" | "hold_continue" | "dual_live" | "dual_truncated" | "dual_loss"
        | "dual_crash" | "dual_backpressure" | "dual_revoke" | "manifest_live" | "manifest_loss"
        | "manifest_stop_race" => "succeeded",
        "cancel" | "hold_stop" | "hold_revoke" | "hold_supersede" | "hold_poll_loss" | "kill_hold" => "cancelled",
        "hold_deadline" => "failed",
        _ => "unknown",
    };
    assert_eq!(
        get_project_job::status(actor.id, org, project, &id.to_string())
            .await?
            .state,
        expected
    );
    let id_str = id.to_string();
    let events = db::query!(
        "SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({id_str} AS uuid)"
    )
    .scalar::<String>()
    .await?
    .unwrap();
    if mode == "crash" {
        assert!(
            matches!(
                events.as_str(),
                "created,claimed,process_authorized,unknown" | "created,claimed,unknown"
            ),
            "{events}"
        );
    } else {
        assert_eq!(
            events,
            match mode.as_str() {
                "completion" | "output" | "output_loss" | "dual_live" | "dual_truncated" | "dual_loss"
                | "dual_crash" | "dual_backpressure" | "dual_revoke" | "manifest_live" | "manifest_loss" =>
                    "created,claimed,process_authorized,succeeded",
                "manifest_stop_race" => "created,claimed,process_authorized,process_stop_requested,succeeded",
                "authorize" => "created,claimed,process_authorized,unknown",
                "cancel" => "created,claimed,cancel_requested,cancelled",
                "hold_continue" => "created,claimed,process_authorized,process_continue_requested,succeeded",
                "hold_stop" | "hold_poll_loss" | "kill_hold" =>
                    "created,claimed,process_authorized,process_stop_requested,cancelled",
                "hold_supersede" =>
                    "created,claimed,process_authorized,process_continue_requested,process_stop_requested,cancelled",
                "hold_revoke" => "created,claimed,process_authorized,cancelled",
                "hold_deadline" => "created,claimed,process_authorized,failed",
                _ => "created,claimed,unknown",
            }
        );
    }
    if mode == "dual_revoke" {
        let r = get_project_job::result(actor.id, org, project, &id.to_string())
            .await?
            .receipt
            .unwrap();
        assert_eq!(r.stderr, "workspace_probe_v1: diagnostic\n");
        let (out,err):(String,String)=db::query!("SELECT process_observed_stdout,process_observed_stderr FROM remote_job_intents WHERE id=CAST({id_str} AS uuid)").select_one_as().await?.unwrap();
        assert_eq!(out, "workspace_probe_");
        assert_eq!(err, "");
    } else if dual {
        let out = page(16, "stdout").await;
        let err = page(4, "stderr").await;
        assert_eq!(out["data"], "v1: ready\n");
        assert_eq!(out["truncated"], false);
        assert_eq!(
            err["data"],
            if mode == "dual_truncated" {
                "s"
            } else {
                "space_probe_v1: diagnostic\n"
            }
        );
        assert_eq!(err["state"], "succeeded");
        assert_eq!(err["source"], "receipt");
        assert_eq!(err["eof"], true);
        assert_eq!(err["truncated"], mode == "dual_truncated");
        let (stored_out,stored_err):(String,String)=db::query!("SELECT process_observed_stdout,process_observed_stderr FROM remote_job_intents WHERE id=CAST({id_str} AS uuid)").select_one_as().await?.unwrap();
        assert_eq!(stored_out, "workspace_probe_v1: ready\n");
        assert_eq!(
            stored_err,
            if mode == "dual_truncated" {
                "works"
            } else {
                "workspace_probe_v1: diagnostic\n"
            }
        );
    }
    if manifest {
        let final_page = page(32, "stdout").await;
        assert_eq!(final_page["data"], &manifest_expected[32..]);
        assert_eq!(final_page["source"], "receipt");
        assert_eq!(final_page["state"], "succeeded");
        assert_eq!(final_page["eof"], true);
        assert_eq!(final_page["truncated"], false);
        assert!(denied(&kill(&token).await));
        let stored =
            db::query!("SELECT process_observed_stdout FROM remote_job_intents WHERE id=CAST({id_str} AS uuid)")
                .scalar::<String>()
                .await?
                .unwrap();
        assert_eq!(stored, manifest_expected);
        assert_eq!(std::fs::read_to_string(root.join("composer.lock")).unwrap(), "not JSON");
        assert!(
            std::fs::symlink_metadata(root.join("package-lock.json"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }
    if hold && mode != "hold_revoke" {
        let final_page = page(0, "stdout").await;
        assert_eq!(final_page["state"], expected);
        assert_eq!(final_page["eof"], true);
        assert_eq!(
            final_page["source"],
            if mode == "hold_continue" { "receipt" } else { "observed" }
        );
        assert_eq!(
            final_page["data"],
            if mode == "hold_continue" {
                "workspace_probe_v1: ready\n"
            } else {
                "workspace_probe_"
            }
        );
        assert!(denied(&interact(&token, "stop").await));
        if mode == "hold_deadline" {
            assert_eq!(page(0, "stderr").await["data"], "Deadline exceeded");
        }
    }
    if matches!(mode.as_str(), "output" | "output_loss") {
        let final_page = page(16, "stdout").await;
        assert_eq!(final_page["state"], "succeeded");
        assert_eq!(final_page["source"], "receipt");
        assert_eq!(final_page["data"], "v1: ready\n");
        assert_eq!(final_page["eof"], true);
        assert!(final_page["next_cursor"].is_null());
        let id_str = id.to_string();
        assert!(
            db::transaction(async |tx| db::query!(
                tx,
                "UPDATE remote_job_intents SET process_observed_stdout='' WHERE id=CAST({id_str} AS uuid)"
            )
            .update()
            .await)
            .await
            .is_err()
        );
    }
    assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 1);
    let store = Store::open(state).unwrap();
    let journal = Journal::open_process(&store.profile_dir(profile), profile)
        .await
        .unwrap();
    assert!(journal.unreconciled_receipts().await.unwrap().is_empty());
    assert!(journal.accept_new(identity, &"ab".repeat(32)).await.is_err());
    println!(
        "Actual daemon process fault {mode}: durable outcome, restart, exact reconciliation twice, no replay passed"
    );
    Ok(())
}

#[cfg(feature = "qa-restricted-runtime")]
async fn ipc_mixed_fixture(
    app: &Application,
    mut pilot: roxi_agent::jobs::managed_pilot::ManagedReadPilot,
    admission: roxi_agent::scheduler::Admission,
    profile: Uuid,
    sibling: Uuid,
    actor: &User,
    other: u64,
    org: &str,
    project: &str,
    workspace: &str,
    binding: &str,
    other_project: &str,
    other_workspace: &str,
    other_binding: &str,
    root: &std::path::Path,
    other_root: &std::path::Path,
    state: &std::path::Path,
    binary: &std::path::Path,
) -> laravel::Result<()> {
    use app::domains::{
        jobs::{
            actions::{create_project_intent, get_project_job},
            dto::intent::Operation,
        },
        projects::{actions::manage_grant, dto::context::TargetSelector},
        quota::actions::request_quota,
    };
    use roxi_agent::{
        connections::{managed_mutation::ManagedMutationSession, managed_process::ManagedProcessSession},
        jobs::mutation::LocalMutationOwner,
        journal::TerminalState,
        process::mutation_worker::MutationControl,
        profiles::Store,
    };
    use serde_json::json;
    use std::{os::unix::fs::PermissionsExt, time::Duration};
    assert!(integrated_runtime::enabled());
    assert_eq!(std::env::var("ROXI_QA_JOB_IPC").as_deref(), Ok("1"));
    let (before, before_other) = (
        request_quota::own_usage(actor.id, org).await?.used,
        request_quota::own_usage(other, org).await?.used,
    );
    manage_grant::set(actor.id, org, project, binding, &actor.id.to_string(), "execute").await?;
    let (token, client) = Box::pin(issue_local_operation_token(app, actor, org, true)).await?;
    let response=integrated_runtime::rpc(&token,"start_process",json!({
        "organization_id":org,"project":project,"machine":"app","workspace":workspace,
        "request_id":Uuid::new_v4().to_string(),"recipe":"workspace_probe_v1","cwd":".","runtime_ms":1000,"output_limit_bytes":4096
    })).await;
    assert_eq!(
        response["result"]["structuredContent"]["intent"]["state"], "pending_approval",
        "{response}"
    );
    let id = Uuid::parse_str(
        response["result"]["structuredContent"]["intent"]["id"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let mut process = ManagedProcessSession::open_local(pilot.store(), profile).await.unwrap();
    let offer = process.offer(id).await.unwrap();
    let (lease, _) = process.claim(pilot.store(), &offer).await.unwrap();
    assert!(process.check(id, lease.dispatch_id).await.unwrap());
    let id_text = id.to_string();
    assert_eq!(db::query!("SELECT state='claimed' AND process_authorized_at IS NULL FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)").scalar::<bool>().await?,Some(true));
    manage_grant::set(actor.id, org, project, binding, &actor.id.to_string(), "read").await?;
    assert!(matches!(
        process.authorize(id, lease.dispatch_id).await,
        Err(roxi_agent::Error::Authentication)
    ));
    // While the first profile is denied at the release boundary, the
    // other account executes its own actual local read, with local consent.
    let target = || TargetSelector {
        machine: "db".into(),
        workspace: Some(other_workspace.into()),
    };
    let read = create_project_intent::execute(
        other,
        org,
        other_project,
        target(),
        Uuid::new_v4().to_string(),
        Operation::ReadFile {
            path: "read.txt".into(),
            offset: None,
            length: None,
        },
    )
    .await?;
    let read_id = Uuid::parse_str(&read.intent.id).unwrap();
    let offered = pilot.offer(sibling, read_id).await.unwrap();
    pilot.approve(sibling, offered, other_root).await.unwrap();
    tokio::time::timeout(Duration::from_secs(12), async {
        while pilot.has_pending() {
            pilot.tick(admission).await.unwrap();
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap();
    let r = get_project_job::result(other, org, other_project, &read_id.to_string()).await?;
    assert_eq!(r.status.state, "succeeded");
    let payload: serde_json::Value = serde_json::from_str(&r.receipt.unwrap().stdout).unwrap();
    assert_eq!(payload["content"], "beta scoped result");
    assert!(
        get_project_job::result(actor.id, org, project, &read_id.to_string())
            .await
            .is_err()
    );
    pilot.shutdown().await.unwrap();
    drop(pilot);

    // Restore only the workspace grant, then independently revoke the
    // originating OAuth token via the real Web service. GO remains denied.
    manage_grant::set(actor.id, org, project, binding, &actor.id.to_string(), "execute").await?;
    assert!(process.check(id, lease.dispatch_id).await.unwrap());
    integrated_runtime::revoke_fixture_token(&token, &client).await;
    assert!(matches!(
        process.authorize(id, lease.dispatch_id).await,
        Err(roxi_agent::Error::Authentication)
    ));
    assert_eq!(db::query!("SELECT state='claimed' AND process_authorized_at IS NULL AND receipt IS NULL FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)").scalar::<bool>().await?,Some(true));

    std::fs::set_permissions(other_root, std::fs::Permissions::from_mode(0o700)).unwrap();
    manage_grant::set(actor.id, org, other_project, other_binding, &other.to_string(), "write").await?;
    let owner = LocalMutationOwner::new(Store::open(state).unwrap(), binary).unwrap();
    let mut session = ManagedMutationSession::open_local(owner.store(), sibling)
        .await
        .unwrap();
    let mutation = create_project_intent::execute(
        other,
        org,
        other_project,
        target(),
        Uuid::new_v4().to_string(),
        Operation::CreateDirectory {
            path: "ipc-qa".into(),
            recursive: None,
        },
    )
    .await?;
    let mutation_id = Uuid::parse_str(&mutation.intent.id).unwrap();
    assert!(session.offer(id).await.is_err());
    let offered = session.offer(mutation_id).await.unwrap();
    assert!(!other_root.join("ipc-qa").exists());
    let receipt = Box::pin(owner.execute_managed(session, offered, other_root, Arc::new(MutationControl::default())))
        .await
        .unwrap();
    assert_eq!(receipt.state, TerminalState::Succeeded);
    assert!(other_root.join("ipc-qa").is_dir());
    let r = get_project_job::result(other, org, other_project, &mutation_id.to_string()).await?;
    assert_eq!(r.status.state, "succeeded");
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&r.receipt.unwrap().stdout).unwrap(),
        json!({"kind":"created","path":"ipc-qa"})
    );
    Box::pin(
        owner.reconcile_managed(
            ManagedMutationSession::open_local(owner.store(), sibling)
                .await
                .unwrap(),
            mutation_id,
        ),
    )
    .await
    .unwrap();
    assert!(other_root.join("ipc-qa").is_dir());
    process.unknown(id, lease.dispatch_id).await.unwrap();
    let final_result = get_project_job::result(actor.id, org, project, &id_text).await?;
    assert_eq!(final_result.status.state, "unknown");
    assert!(final_result.receipt.is_none());
    for (job, expected) in [
        (id, "created,claimed,unknown"),
        (read_id, "created,claimed,succeeded"),
        (mutation_id, "created,claimed,mutation_commit_authorized,succeeded"),
    ] {
        let job = job.to_string();
        let events=db::query!("SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({job} AS uuid)").scalar::<String>().await?.unwrap();
        assert_eq!(events, expected);
    }
    assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 1);
    assert_eq!(request_quota::own_usage(other, org).await?.used, before_other + 2);
    let owner = if matches!(
        std::env::var("ROXI_QA_PROCESS_RECOVERY").as_deref(),
        Ok("mixed_ipc_prepared"
            | "mixed_ipc_ack"
            | "mixed_ipc_drain"
            | "mixed_ipc_output"
            | "mixed_ipc_executable"
            | "mixed_ipc_files")
    ) {
        drop(process);
        drop(owner);
        let (
            fixture_actor,
            fixture_org,
            fixture_project,
            fixture_workspace,
            fixture_binding,
            fixture_state,
            fixture_binary,
            fixture_root,
        ) = (
            actor.clone(),
            org.to_owned(),
            project.to_owned(),
            workspace.to_owned(),
            binding.to_owned(),
            state.to_owned(),
            binary.to_owned(),
            root.to_owned(),
        );
        laravel::task::spawn(async move {
            if std::env::var("ROXI_QA_PROCESS_RECOVERY").as_deref() == Ok("mixed_ipc_drain") {
                return Box::pin(ipc_drain_release_fixture(
                    &fixture_actor,
                    &fixture_org,
                    &fixture_project,
                    &fixture_workspace,
                    profile,
                    &fixture_state,
                    &fixture_binary,
                    &fixture_root,
                ))
                .await;
            }
            if std::env::var("ROXI_QA_PROCESS_RECOVERY").as_deref() == Ok("mixed_ipc_files") {
                return Box::pin(ipc_file_transaction_fixture(
                    &fixture_actor,
                    &fixture_org,
                    &fixture_project,
                    &fixture_workspace,
                    &fixture_binding,
                    profile,
                    &fixture_state,
                    &fixture_binary,
                    &fixture_root,
                ))
                .await;
            }
            if std::env::var("ROXI_QA_PROCESS_RECOVERY").as_deref() == Ok("mixed_ipc_executable") {
                return Box::pin(ipc_executable_output_fixture(
                    &fixture_actor,
                    &fixture_org,
                    &fixture_project,
                    &fixture_workspace,
                    profile,
                    &fixture_state,
                    &fixture_binary,
                    &fixture_root,
                ))
                .await;
            }
            if std::env::var("ROXI_QA_PROCESS_RECOVERY").as_deref() == Ok("mixed_ipc_output") {
                return Box::pin(ipc_output_boundary_fixture(
                    &fixture_actor,
                    &fixture_org,
                    &fixture_project,
                    &fixture_workspace,
                    profile,
                    &fixture_state,
                    &fixture_binary,
                    &fixture_root,
                ))
                .await;
            }
            if std::env::var("ROXI_QA_PROCESS_RECOVERY").as_deref() == Ok("mixed_ipc_ack") {
                return Box::pin(ipc_ack_boundary_fixture(
                    &fixture_actor,
                    &fixture_org,
                    &fixture_project,
                    &fixture_workspace,
                    profile,
                    &fixture_state,
                    &fixture_binary,
                    &fixture_root,
                ))
                .await;
            }
            Box::pin(ipc_prepared_worker_fixture(
                &fixture_actor,
                &fixture_org,
                &fixture_project,
                &fixture_workspace,
                &fixture_binding,
                profile,
                &fixture_state,
                &fixture_binary,
                &fixture_root,
            ))
            .await
        })
        .await
        .unwrap()?;
        LocalMutationOwner::new(Store::open(state).unwrap(), binary).unwrap()
    } else {
        owner
    };
    // Actual restricted Web approval and revocation of a live managed device.
    let other_email = db::query!("SELECT email FROM users WHERE id={other}")
        .scalar::<String>()
        .await?
        .unwrap();
    let mut live = ManagedMutationSession::open_local(owner.store(), sibling)
        .await
        .unwrap();
    let req = owner.store().prepare_managed(sibling).unwrap();
    let request_id = req.request_id.to_string();
    let device = req.device_id.to_string();
    let fp = req.previous_fingerprint.as_deref().expect("active managed pin");
    integrated_runtime::certificate_management(
        &other_email,
        json!({"action":"approve","organization":org,"request":req,"status":302}),
    )
    .await;
    assert_eq!(
        db::query!(
            "SELECT consumed_at IS NULL FROM device_certificate_approvals WHERE request_id=CAST({request_id} AS uuid)"
        )
        .scalar::<bool>()
        .await?,
        Some(true)
    );
    let session_id =
        db::query!("SELECT id::text FROM device_sessions WHERE device_id=CAST({device} AS uuid) AND closed_at IS NULL")
            .scalar::<String>()
            .await?
            .unwrap();
    db::query!("INSERT INTO device_auth_challenges(device_id,nonce,expires_at,certificate_fingerprint) VALUES(CAST({device} AS uuid),repeat('c',64),clock_timestamp()+interval '10 minutes',{fp})").insert().await?;
    let revoke =
        |status| json!({"action":"revoke","organization":org,"device":device,"fingerprint":fp,"status":status});
    integrated_runtime::certificate_management(&actor.email, revoke(404)).await;
    assert_eq!(
        db::query!("SELECT revoked_at IS NULL FROM device_certificate_pins WHERE fingerprint={fp}")
            .scalar::<bool>()
            .await?,
        Some(true)
    );
    integrated_runtime::certificate_management(&other_email, revoke(302)).await;
    assert_eq!(
        db::query!("SELECT revoked_at IS NOT NULL FROM device_certificate_pins WHERE fingerprint={fp}")
            .scalar::<bool>()
            .await?,
        Some(true)
    );
    assert_eq!(db::query!("SELECT consumed_at IS NOT NULL FROM device_certificate_approvals WHERE request_id=CAST({request_id} AS uuid)").scalar::<bool>().await?,Some(true));
    assert_eq!(
        db::query!(
            "SELECT count(*)=0 FROM device_credentials WHERE device_id=CAST({device} AS uuid) AND revoked_at IS NULL"
        )
        .scalar::<bool>()
        .await?,
        Some(true)
    );
    assert_eq!(db::query!("SELECT consumed_at IS NOT NULL FROM device_auth_challenges WHERE device_id=CAST({device} AS uuid) AND nonce=repeat('c',64)").scalar::<bool>().await?,Some(true));
    assert_eq!(db::query!("SELECT closed_at IS NOT NULL AND close_reason='authorization_lost' FROM device_sessions WHERE id=CAST({session_id} AS uuid)").scalar::<bool>().await?,Some(true));
    assert_eq!(db::query!("SELECT count(*)=1 FROM device_certificate_revocations WHERE fingerprint={fp} AND revoked_by={other} AND reason='operator_revoked'").scalar::<bool>().await?,Some(true));
    assert!(live.offer(mutation_id).await.is_err());
    integrated_runtime::certificate_management(&other_email, revoke(404)).await;
    println!(
        "PASS: real Web certificate approval, foreign owner denial, live pin revocation, pending approval/challenge/credential invalidation, session close and exact revocation audit"
    );
    println!(
        "PASS: isolated IPC Read and native Mutation, sibling account continued after workspace/OAuth revocation between Claim and GO; no second claim, exact history/quota"
    );
    Ok(())
}

// The isolated fixture deliberately reconnects more often than a real Agent.
// Observe the actual Issuer window; never rewrite challenge timestamps, relax
// the production rate limit, or retry a job/authorization request.
#[cfg(feature = "qa-restricted-runtime")]
async fn wait_prepared_fixture_challenge_capacity(device: &str) -> laravel::Result<()> {
    use std::time::Duration;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(65);
    let mut reported = false;
    loop {
        let recent = db::query!("SELECT count(*) FROM device_auth_challenges WHERE device_id=CAST({device} AS uuid) AND created_at>clock_timestamp()-interval '1 minute'").scalar::<i64>().await?.unwrap_or(0);
        let pending = db::query!("SELECT count(*) FROM device_auth_challenges WHERE device_id=CAST({device} AS uuid) AND consumed_at IS NULL AND expires_at>clock_timestamp()").scalar::<i64>().await?.unwrap_or(0);
        if recent < 10 && pending < 4 {
            if reported {
                println!("PASS: unchanged Issuer challenge capacity recovered (recent={recent}, pending={pending})");
            }
            return Ok(());
        }
        if !reported {
            println!("QA: waiting for unchanged Issuer challenge window (recent={recent}, pending={pending})");
            reported = true;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "Issuer capacity did not recover: recent={recent}, pending={pending}"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[cfg(feature = "qa-restricted-runtime")]
async fn ipc_prepared_worker_fixture(
    actor: &User,
    org: &str,
    project: &str,
    workspace: &str,
    binding: &str,
    profile: Uuid,
    state: &std::path::Path,
    binary: &std::path::Path,
    root: &std::path::Path,
) -> laravel::Result<()> {
    use app::domains::{identity::actions::local_mcp, projects::actions::manage_grant, quota::actions::request_quota};
    use roxi_agent::{
        connections::managed_process::ManagedProcessSession, jobs::process::LocalProcessOwner, journal::Journal,
        process::process_worker::ProcessControl, profiles::Store,
    };
    use serde_json::json;
    use std::time::Duration;
    let owner = LocalProcessOwner::new(Store::open(state).unwrap(), binary).unwrap();
    let before = request_quota::own_usage(actor.id, org).await?.used;
    let device = owner.store().binding(profile).unwrap().unwrap().device_id.to_string();
    // The preceding fixture already admitted this account. Only issue a
    // fresh independently revocable client/token; never re-admit the binding.
    let account = local_mcp::binding(actor.id).await?.expect("existing process admission");
    assert_eq!(account.organization_id, org);
    assert!(account.can_request_process);
    for mode in ["grant", "oauth", "authority_crash"] {
        let client = local_mcp::register_public_client(
            "Prepared worker acceptance",
            &["http://127.0.0.1:49191/callback".into()],
        )
        .await?;
        let token = integrated_runtime::authorize_fixture(&actor.email, &client).await;
        wait_prepared_fixture_challenge_capacity(&device).await?;
        let mut session = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
        let response = integrated_runtime::rpc(
            &token,
            "start_process",
            json!({
                "organization_id":org,"project":project,"machine":"app","workspace":workspace,
                "request_id":Uuid::new_v4().to_string(),"recipe":"workspace_probe_v1",
                "cwd":".","runtime_ms":1000,"output_limit_bytes":4096
            }),
        )
        .await;
        assert_eq!(
            response["result"]["structuredContent"]["intent"]["state"], "pending_approval",
            "{response}"
        );
        let id = Uuid::parse_str(
            response["result"]["structuredContent"]["intent"]["id"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        let id_text = id.to_string();
        let offer = session.offer(id).await.unwrap();
        let identity = offer.identity();
        let control = Arc::new(ProcessControl::default());
        let (entered, ready) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        control.qa_pause_at_ready(entered, wait);
        let deny = async {
            let pid = tokio::time::timeout(Duration::from_secs(8), ready)
                .await
                .unwrap()
                .unwrap();
            let proc_path = std::path::PathBuf::from(format!("/proc/{pid}"));
            assert!(proc_path.exists(), "verified worker must still be alive");
            let cgroup = std::fs::read_to_string(proc_path.join("cgroup")).unwrap();
            let scope = cgroup
                .lines()
                .find_map(|line| line.strip_prefix("0::"))
                .unwrap()
                .to_owned();
            assert!(scope.contains("roxi-process-") && scope.ends_with(".scope"), "{scope}");
            assert_eq!(db::query!("SELECT state='claimed' AND process_authorized_at IS NULL AND receipt IS NULL AND process_observed_stdout='' AND process_observed_stderr='' FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)").scalar::<bool>().await?, Some(true));
            match mode {
                "grant" => {
                    manage_grant::set(actor.id, org, project, binding, &actor.id.to_string(), "read").await?;
                }
                "oauth" => integrated_runtime::revoke_fixture_token(&token, &client).await,
                "authority_crash" => integrated_runtime::crash_authority().await,
                _ => unreachable!(),
            }
            release.send(()).unwrap();
            Ok::<_, laravel::Error>((proc_path, scope))
        };
        let (result, denied) = tokio::join!(
            Box::pin(owner.execute_managed(session, offer, root, control, |_| Ok(()))),
            Box::pin(deny)
        );
        let (proc_path, scope) = denied?;
        assert!(
            matches!(result, Err(roxi_agent::Error::ProcessOutcomeUnknown)),
            "{result:?}"
        );
        assert!(!proc_path.exists(), "prepared worker must be reaped");
        let scope_path = std::path::Path::new("/sys/fs/cgroup").join(scope.trim_start_matches('/'));
        if scope_path.exists() {
            assert_eq!(
                std::fs::read_to_string(scope_path.join("cgroup.events"))
                    .unwrap()
                    .lines()
                    .find(|line| line.starts_with("populated ")),
                Some("populated 0")
            );
        }
        let journal = Journal::open_process(&owner.store().profile_dir(profile), profile)
            .await
            .unwrap();
        let events: Vec<_> = journal
            .audit(identity)
            .await
            .unwrap()
            .into_iter()
            .map(|(_, event, _)| event)
            .collect();
        assert_eq!(events, ["accepted", "running", "unknown"]);
        assert!(journal.receipt(identity).await.unwrap().is_none());
        journal.close().await;
        if mode == "grant" {
            manage_grant::set(actor.id, org, project, binding, &actor.id.to_string(), "execute").await?;
        } else if mode == "authority_crash" {
            assert_eq!(db::query!("SELECT state='claimed' AND process_authorized_at IS NULL AND receipt IS NULL FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)").scalar::<bool>().await?, Some(true));
            integrated_runtime::restart_authority().await;
        }
        for _ in 0..2 {
            wait_prepared_fixture_challenge_capacity(&device).await?;
            let fresh = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
            owner.reconcile_managed(fresh, id).await.unwrap();
        }
        assert_eq!(db::query!("SELECT state='unknown' AND process_authorized_at IS NULL AND receipt IS NULL AND process_observed_stdout='' AND process_observed_stderr='' FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)").scalar::<bool>().await?, Some(true));
        let history = db::query!("SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({id_text} AS uuid)").scalar::<String>().await?.unwrap();
        assert_eq!(history, "created,claimed,unknown");
        println!(
            "PASS: verified prepared worker denied GO (fault={mode}), reaped, empty scope, exact unknown reconciliation twice"
        );
    }
    assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 3);
    Ok(())
}

#[cfg(feature = "qa-restricted-runtime")]
async fn ipc_ack_boundary_fixture(
    actor: &User,
    org: &str,
    project: &str,
    workspace: &str,
    profile: Uuid,
    state: &std::path::Path,
    binary: &std::path::Path,
    root: &std::path::Path,
) -> laravel::Result<()> {
    use app::domains::{identity::actions::local_mcp, quota::actions::request_quota};
    use roxi_agent::{
        connections::managed_process::ManagedProcessSession,
        jobs::process::LocalProcessOwner,
        journal::{Journal, TerminalState},
        process::process_worker::ProcessControl,
        profiles::Store,
    };
    use serde_json::json;
    let owner = LocalProcessOwner::new(Store::open(state).unwrap(), binary).unwrap();
    let before = request_quota::own_usage(actor.id, org).await?.used;
    let device = owner.store().binding(profile).unwrap().unwrap().device_id.to_string();
    let client = local_mcp::register_public_client(
        "IPC transaction and ACK acceptance",
        &["http://127.0.0.1:49191/callback".into()],
    )
    .await?;
    let token = integrated_runtime::authorize_fixture(&actor.email, &client).await;
    for phase in ["go_uncommitted", "go_committed", "completion_committed"] {
        wait_prepared_fixture_challenge_capacity(&device).await?;
        let mut session = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
        let args = json!({
            "organization_id":org,"project":project,"machine":"app","workspace":workspace,
            "request_id":Uuid::new_v4().to_string(),"recipe":"workspace_probe_v1",
            "cwd":".","runtime_ms":1000,"output_limit_bytes":4096
        });
        let response = integrated_runtime::rpc(&token, "start_process", args.clone()).await;
        assert_eq!(
            response["result"]["structuredContent"]["intent"]["state"], "pending_approval",
            "{response}"
        );
        let id = Uuid::parse_str(
            response["result"]["structuredContent"]["intent"]["id"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        let id_text = id.to_string();
        let replay = integrated_runtime::rpc(&token, "start_process", args).await;
        assert_eq!(replay["result"]["structuredContent"]["intent"]["id"], id_text);
        let offer = session.offer(id).await.unwrap();
        let identity = offer.identity();
        integrated_runtime::arm_authority_boundary(phase, id);
        let (result, ()) = tokio::join!(
            Box::pin(owner.execute_managed(session, offer, root, Arc::new(ProcessControl::default()), |_| Ok(()))),
            integrated_runtime::crash_authority_boundary(phase, id)
        );
        assert!(
            matches!(result, Err(roxi_agent::Error::ProcessOutcomeUnknown)),
            "{phase}: {result:?}"
        );
        let completed = phase == "completion_committed";
        let authorized = phase != "go_uncommitted";
        let server_state = if completed { "succeeded" } else { "claimed" };
        // The dead DB connection must release the transaction, not just
        // hide its uncommitted changes from this independent observer.
        db::transaction(async |tx| {
            assert_eq!(db::query!(tx,"SELECT state={server_state} AND (process_authorized_at IS NOT NULL)={authorized} AND (receipt IS NOT NULL)={completed} FROM remote_job_intents WHERE id=CAST({id_text} AS uuid) FOR UPDATE").scalar::<bool>().await?, Some(true));
            Ok(())
        }).await?;
        let history = db::query!("SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({id_text} AS uuid)").scalar::<String>().await?.unwrap();
        assert_eq!(
            history,
            match phase {
                "go_uncommitted" => "created,claimed",
                "go_committed" => "created,claimed,process_authorized",
                _ => "created,claimed,process_authorized,succeeded",
            }
        );
        let dispatch = db::query!("SELECT dispatch_id::text FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)")
            .scalar::<String>()
            .await?
            .unwrap();
        let journal = Journal::open_process(&owner.store().profile_dir(profile), profile)
            .await
            .unwrap();
        let receipt = journal.receipt(identity).await.unwrap();
        if completed {
            let r = receipt.as_ref().expect("durable local receipt before lost ACK");
            assert_eq!(r.state, TerminalState::Succeeded);
            assert_eq!(r.stdout, "workspace_probe_v1: ready\n");
            let pending = journal.unreconciled_receipts().await.unwrap();
            assert_eq!(pending.len(), 1);
            assert_eq!(pending[0].identity, identity);
            assert_eq!(&pending[0].receipt, r);
        } else {
            assert!(receipt.is_none());
            assert!(journal.unknown_jobs().await.unwrap().contains(&identity));
            assert_eq!(db::query!("SELECT process_observed_stdout='' AND process_observed_stderr='' FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)").scalar::<bool>().await?, Some(true));
        }
        let local_history = journal.audit(identity).await.unwrap();
        journal.close().await;
        integrated_runtime::restart_authority().await;
        for _ in 0..2 {
            wait_prepared_fixture_challenge_capacity(&device).await?;
            let fresh = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
            owner.reconcile_managed(fresh, id).await.unwrap();
        }
        let terminal = if completed { "succeeded" } else { "unknown" };
        assert_eq!(db::query!("SELECT state={terminal} AND dispatch_id=CAST({dispatch} AS uuid) AND (process_authorized_at IS NOT NULL)={authorized} AND (receipt IS NOT NULL)={completed} FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)").scalar::<bool>().await?, Some(true));
        let final_history = db::query!("SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({id_text} AS uuid)").scalar::<String>().await?.unwrap();
        assert_eq!(
            final_history,
            if completed {
                history
            } else {
                format!("{history},unknown")
            }
        );
        let journal = Journal::open_process(&owner.store().profile_dir(profile), profile)
            .await
            .unwrap();
        assert_eq!(journal.receipt(identity).await.unwrap(), receipt);
        assert!(journal.unreconciled_receipts().await.unwrap().is_empty());
        // Reconciliation may mark a receipt delivered, but must never
        // append a second local accepted/running execution event.
        let after = journal.audit(identity).await.unwrap();
        assert_eq!(
            after
                .iter()
                .filter(|(_, e, _)| e == "accepted" || e == "running")
                .count(),
            2
        );
        assert_eq!(
            local_history
                .iter()
                .filter(|(_, e, _)| e == "accepted" || e == "running")
                .count(),
            2
        );
        journal.close().await;
        if let Some(r) = receipt {
            let hub = app::domains::jobs::actions::get_project_job::result(actor.id, org, project, &id_text)
                .await?
                .receipt
                .unwrap();
            assert_eq!(hub.stdout, r.stdout);
            assert_eq!(hub.stderr, r.stderr);
            assert_eq!(hub.exit_code, r.exit_code.unwrap());
        }
        println!(
            "PASS: actual Authority SIGKILL at {phase}; exact transaction/ACK state, same dispatch, two reconciliations, no execution replay"
        );
    }
    assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 3);
    Ok(())
}

#[cfg(feature = "qa-restricted-runtime")]
async fn ipc_output_boundary_fixture(
    actor: &User,
    org: &str,
    project: &str,
    workspace: &str,
    profile: Uuid,
    state: &std::path::Path,
    binary: &std::path::Path,
    root: &std::path::Path,
) -> laravel::Result<()> {
    use app::domains::{identity::actions::local_mcp, quota::actions::request_quota};
    use roxi_agent::{
        connections::managed_process::ManagedProcessSession,
        jobs::process::LocalProcessOwner,
        journal::{Journal, TerminalState},
        process::process_worker::ProcessControl,
        profiles::Store,
    };
    use serde_json::json;
    const OUT: &str = "workspace_probe_v1: ready\n";
    const ERR: &str = "workspace_probe_v1: diagnostic\n";
    let owner = LocalProcessOwner::new(Store::open(state).unwrap(), binary).unwrap();
    let before = request_quota::own_usage(actor.id, org).await?.used;
    let device = owner.store().binding(profile).unwrap().unwrap().device_id.to_string();
    let client = local_mcp::register_public_client(
        "Isolated IPC durable output acceptance",
        &["http://127.0.0.1:49191/callback".into()],
    )
    .await?;
    let token = integrated_runtime::authorize_fixture(&actor.email, &client).await;
    for phase in [
        "stdout_uncommitted",
        "stdout_committed",
        "stderr_uncommitted",
        "stderr_committed",
    ] {
        wait_prepared_fixture_challenge_capacity(&device).await?;
        let mut session = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
        let args = json!({
            "organization_id":org,"project":project,"machine":"app","workspace":workspace,
            "request_id":Uuid::new_v4().to_string(),"recipe":"workspace_probe_dual_v1",
            "cwd":".","runtime_ms":1000,"output_limit_bytes":4096
        });
        let response = integrated_runtime::rpc(&token, "start_process", args.clone()).await;
        assert_eq!(
            response["result"]["structuredContent"]["intent"]["state"], "pending_approval",
            "{response}"
        );
        let id = Uuid::parse_str(
            response["result"]["structuredContent"]["intent"]["id"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        let id_text = id.to_string();
        let replay = integrated_runtime::rpc(&token, "start_process", args).await;
        assert_eq!(replay["result"]["structuredContent"]["intent"]["id"], id_text);
        let offer = session.offer(id).await.unwrap();
        let identity = offer.identity();
        integrated_runtime::arm_authority_boundary(phase, id);
        let (result, ()) = tokio::join!(
            Box::pin(owner.execute_managed(session, offer, root, Arc::new(ProcessControl::default()), |_| Ok(()))),
            integrated_runtime::crash_authority_boundary(phase, id)
        );
        assert!(
            matches!(result, Err(roxi_agent::Error::ProcessOutcomeUnknown)),
            "{phase}: {result:?}"
        );
        let (expected_out, expected_err) = match phase {
            "stdout_uncommitted" => ("", ""),
            "stdout_committed" => (&OUT[..16], ""),
            "stderr_uncommitted" => (OUT, ""),
            "stderr_committed" => (OUT, &ERR[..16]),
            _ => unreachable!(),
        };
        // A fresh locking read proves the transaction is no longer alive.
        db::transaction(async |tx| {
            assert_eq!(db::query!(tx,"SELECT state='claimed' AND process_authorized_at IS NOT NULL AND receipt IS NULL AND process_observed_stdout={expected_out} AND process_observed_stderr={expected_err} FROM remote_job_intents WHERE id=CAST({id_text} AS uuid) FOR UPDATE").scalar::<bool>().await?, Some(true), "{phase}");
            Ok(())
        }).await?;
        let dispatch = db::query!("SELECT dispatch_id::text FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)")
            .scalar::<String>()
            .await?
            .unwrap();
        let history = async || -> laravel::Result<String> {
            Ok(db::query!("SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({id_text} AS uuid)").scalar::<String>().await?.unwrap())
        };
        assert_eq!(history().await?, "created,claimed,process_authorized");
        // Read the on-disk spool independently of the publisher; do not
        // change its contents or synthesize the native worker receipt.
        let path = owner.store().profile_dir(profile).join("process-journal.sqlite");
        let pool =
            sqlx::SqlitePool::connect_with(sqlx::sqlite::SqliteConnectOptions::new().filename(path).read_only(true))
                .await
                .unwrap();
        let spool: (String, String) = sqlx::query_as("SELECT stdout,stderr FROM process_output_spool WHERE job_id=?")
            .bind(&id_text)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(spool, (OUT.into(), ERR.into()));
        pool.close().await;
        let journal = Journal::open_process(&owner.store().profile_dir(profile), profile)
            .await
            .unwrap();
        let receipt = journal
            .receipt(identity)
            .await
            .unwrap()
            .expect("verified native terminal receipt");
        assert_eq!(receipt.state, TerminalState::Succeeded);
        assert_eq!(receipt.stdout, OUT);
        assert_eq!(receipt.stderr, ERR);
        assert_eq!(receipt.exit_code, Some(0));
        assert!(!receipt.truncated);
        let pending = journal.unreconciled_receipts().await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].identity, identity);
        assert_eq!(pending[0].receipt, receipt);
        let local_history = journal.audit(identity).await.unwrap();
        journal.close().await;
        integrated_runtime::restart_authority().await;
        if phase == "stdout_committed" {
            // Fault again during actual durable-spool replay, after the
            // first missing stderr frame commits but before its ACK.
            wait_prepared_fixture_challenge_capacity(&device).await?;
            let fresh = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
            integrated_runtime::arm_authority_boundary("recover_stderr_committed", id);
            let (recovered, ()) = tokio::join!(
                Box::pin(owner.reconcile_managed(fresh, id)),
                integrated_runtime::crash_authority_boundary("recover_stderr_committed", id)
            );
            assert!(recovered.is_err(), "lost recovery ACK must not mark receipt delivered");
            let err_prefix = &ERR[..16];
            assert_eq!(db::query!("SELECT state='claimed' AND receipt IS NULL AND dispatch_id=CAST({dispatch} AS uuid) AND process_observed_stdout={OUT} AND process_observed_stderr={err_prefix} FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)").scalar::<bool>().await?, Some(true));
            let journal = Journal::open_process(&owner.store().profile_dir(profile), profile)
                .await
                .unwrap();
            assert_eq!(journal.unreconciled_receipts().await.unwrap().len(), 1);
            assert_eq!(journal.receipt(identity).await.unwrap(), Some(receipt.clone()));
            assert_eq!(journal.audit(identity).await.unwrap(), local_history);
            journal.close().await;
            assert_eq!(history().await?, "created,claimed,process_authorized");
            integrated_runtime::restart_authority().await;
            println!("PASS: lost ACK during RecoverOutput; exact committed prefixes and pending original receipt");
        }
        for _ in 0..2 {
            wait_prepared_fixture_challenge_capacity(&device).await?;
            let fresh = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
            owner.reconcile_managed(fresh, id).await.unwrap();
            assert_eq!(db::query!("SELECT state='succeeded' AND dispatch_id=CAST({dispatch} AS uuid) AND process_observed_stdout={OUT} AND process_observed_stderr={ERR} AND receipt IS NOT NULL FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)").scalar::<bool>().await?, Some(true), "{phase}");
            assert_eq!(history().await?, "created,claimed,process_authorized,succeeded");
        }
        let journal = Journal::open_process(&owner.store().profile_dir(profile), profile)
            .await
            .unwrap();
        assert_eq!(journal.receipt(identity).await.unwrap(), Some(receipt.clone()));
        assert!(journal.unreconciled_receipts().await.unwrap().is_empty());
        assert_eq!(journal.audit(identity).await.unwrap(), local_history);
        journal.close().await;
        let hub = app::domains::jobs::actions::get_project_job::result(actor.id, org, project, &id_text)
            .await?
            .receipt
            .unwrap();
        assert_eq!(hub.stdout, receipt.stdout);
        assert_eq!(hub.stderr, receipt.stderr);
        assert_eq!(hub.exit_code, 0);
        // Browser/MCP output pagination uses byte cursors too. Verify both
        // streams with small independent pages after reconciliation.
        for (stream, expected) in [("stdout", OUT), ("stderr", ERR)] {
            let mut cursor = 0usize;
            let mut joined = String::new();
            while cursor < expected.len() {
                let page = integrated_runtime::rpc(
                    &token,
                    "read_process_output",
                    json!({
                        "organization_id":org,"project_id":project,"job_id":id_text,
                        "stream":stream,"cursor":cursor,"max_bytes":7
                    }),
                )
                .await;
                let data = &page["result"]["structuredContent"];
                assert_eq!(data["source"], "receipt", "{page}");
                let chunk = data["data"].as_str().unwrap();
                assert!(!chunk.is_empty());
                joined.push_str(chunk);
                let next = cursor + chunk.len();
                assert_eq!(data["eof"], next == expected.len());
                if next == expected.len() {
                    assert!(data["next_cursor"].is_null());
                } else {
                    assert_eq!(data["next_cursor"], next);
                }
                cursor = next;
            }
            assert_eq!(joined, expected);
        }
        println!(
            "PASS: {phase}; exact PostgreSQL prefix after SIGKILL, durable dual-stream spool, cursor/receipt replay twice without execution replay"
        );
    }
    assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 4);
    Ok(())
}

#[cfg(feature = "qa-restricted-runtime")]
async fn ipc_executable_output_fixture(
    actor: &User,
    org: &str,
    project: &str,
    workspace: &str,
    profile: Uuid,
    state: &std::path::Path,
    binary: &std::path::Path,
    root: &std::path::Path,
) -> laravel::Result<()> {
    use app::domains::{identity::actions::local_mcp, quota::actions::request_quota};
    use roxi_agent::{
        connections::managed_process::ManagedProcessSession,
        jobs::process::LocalProcessOwner,
        journal::{Journal, TerminalState},
        process::process_worker::ProcessControl,
        profiles::Store,
    };
    use serde_json::json;
    use std::time::Duration;
    let image = std::env::var("ROXI_QA_DEVELOPER_IMAGE").expect("explicit offline image");
    // All executable paths and output originate from this disposable workspace.
    // 1033 bytes first; the next Persian codepoint straddles byte 4096.
    std::fs::write(
        root.join("Makefile"),
        concat!(
            ".PHONY: staged hold\n",
            "staged:\n",
            "\t@/bin/busybox head -c 1024 /dev/zero | /bin/busybox tr '\\000' a\n",
            "\t@/bin/busybox printf 'سلام\\n'\n",
            "\t@/bin/busybox sleep 2\n",
            "\t@/bin/busybox head -c 3062 /dev/zero | /bin/busybox tr '\\000' b\n",
            "\t@/bin/busybox printf 'سلام\\n'\n",
            "\t@/bin/busybox head -c 6000 /dev/zero | /bin/busybox tr '\\000' c\n",
            "\t@/bin/busybox printf '\\n'\n",
            "\t@/bin/busybox head -c 4095 /dev/zero | /bin/busybox tr '\\000' e >&2\n",
            "\t@/bin/busybox printf '🙂\\n' >&2\n",
            "\t@/bin/busybox head -c 4200 /dev/zero | /bin/busybox tr '\\000' f >&2\n",
            "\t@/bin/busybox printf '\\n' >&2\n",
            "hold: staged\n",
            "\t@/bin/busybox sleep 30\n",
        ),
    )
    .unwrap();
    let prefix = format!("{}سلام\n", "a".repeat(1024));
    let out = format!("{prefix}{}سلام\n{}\n", "b".repeat(3062), "c".repeat(6000));
    let err = format!("{}🙂\n{}\n", "e".repeat(4095), "f".repeat(4200));
    assert_eq!(prefix.len(), 1033);
    assert_eq!(out.floor_char_boundary(4096), 4095);
    assert_eq!(err.floor_char_boundary(4096), 4095);
    let owner = LocalProcessOwner::new(Store::open(state).unwrap(), binary).unwrap();
    let before = request_quota::own_usage(actor.id, org).await?.used;
    let device = owner.store().binding(profile).unwrap().unwrap().device_id.to_string();
    let client = local_mcp::register_public_client(
        "Isolated executable overlapping output replay",
        &["http://127.0.0.1:49191/callback".into()],
    )
    .await?;
    let token = integrated_runtime::authorize_fixture(&actor.email, &client).await;
    for cancelled in [false, true] {
        wait_prepared_fixture_challenge_capacity(&device).await?;
        let mut session = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
        let args = json!({
            "organization_id":org,"project":project,"machine":"app","workspace":workspace,
            "request_id":Uuid::new_v4().to_string(),"recipe":"workspace_executable_v1",
            "cwd":".","runtime_ms":15000,"output_limit_bytes":32768,
            "executable":{"image":image,"entry":"/usr/bin/make","argv":[if cancelled {"hold"} else {"staged"}]}
        });
        let response = integrated_runtime::rpc(&token, "start_process", args.clone()).await;
        assert_eq!(
            response["result"]["structuredContent"]["intent"]["state"], "pending_approval",
            "{response}"
        );
        let id = Uuid::parse_str(
            response["result"]["structuredContent"]["intent"]["id"]
                .as_str()
                .unwrap(),
        )
        .unwrap();
        let id_text = id.to_string();
        let replay = integrated_runtime::rpc(&token, "start_process", args).await;
        assert_eq!(replay["result"]["structuredContent"]["intent"]["id"], id_text);
        let offer = session.offer(id).await.unwrap();
        let identity = offer.identity();
        let phase = if cancelled {
            "stderr_committed"
        } else {
            "executable_stdout_after_prefix_uncommitted"
        };
        integrated_runtime::arm_authority_boundary(phase, id);
        let path = owner.store().profile_dir(profile).join("process-journal.sqlite");
        let fault = async {
            integrated_runtime::wait_authority_boundary(phase, id).await;
            let pool = sqlx::SqlitePool::connect_with(
                sqlx::sqlite::SqliteConnectOptions::new()
                    .filename(&path)
                    .read_only(true),
            )
            .await
            .unwrap();
            // Wait for complete capture, not for the independent Podman
            // cleanup/receipt transaction. Cleanup can outlive an output ACK.
            // Report the observed spool even on a fixture timing failure,
            // then retire the exact armed service rather than abandon it.
            let started = tokio::time::Instant::now();
            let complete = loop {
                let (o, e): (String, String) =
                    sqlx::query_as("SELECT stdout,stderr FROM process_output_spool WHERE job_id=?")
                        .bind(&id_text)
                        .fetch_one(&pool)
                        .await
                        .unwrap();
                let n: i64 = sqlx::query_scalar("SELECT count(*) FROM job_receipts WHERE job_id=?")
                    .bind(&id_text)
                    .fetch_one(&pool)
                    .await
                    .unwrap();
                let ready = o == out && e == err;
                if ready && (cancelled || n == 1 || started.elapsed() >= Duration::from_millis(900))
                    || started.elapsed() >= Duration::from_millis(1300)
                {
                    println!(
                        "QA output boundary {phase}: stdout={} stderr={} expected={}/{} complete={ready} receipt_rows={n} elapsed_ms={}",
                        o.len(),
                        e.len(),
                        out.len(),
                        err.len(),
                        started.elapsed().as_millis()
                    );
                    if !ready {
                        let mismatch = |a: &str, b: &str| a.bytes().zip(b.bytes()).position(|(x, y)| x != y);
                        println!(
                            "QA stdout mismatch {:?}; stderr mismatch {:?}; stderr tail {:?}",
                            mismatch(&o, &out),
                            mismatch(&e, &err),
                            e.chars()
                                .rev()
                                .take(80)
                                .collect::<Vec<_>>()
                                .into_iter()
                                .rev()
                                .collect::<String>()
                        );
                    }
                    if cancelled {
                        assert_eq!(n, 0, "hold worker must still be active");
                    }
                    break ready;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            };
            pool.close().await;
            if cancelled {
                // Commit an explicit operator stop while the actual output
                // reply is withheld, then lose the Authority connection.
                let stop = integrated_runtime::rpc(
                    &token,
                    "kill_process",
                    json!({
                        "organization_id":org,"project_id":project,"job_id":id
                    }),
                )
                .await;
                assert_eq!(
                    stop["result"]["structuredContent"]["process_control_request"], "stop",
                    "{stop}"
                );
            }
            integrated_runtime::crash_authority_boundary(phase, id).await;
            assert!(complete, "complete durable capture at ACK boundary");
        };
        let (result, ()) = tokio::join!(
            Box::pin(owner.execute_managed(session, offer, root, Arc::new(ProcessControl::default()), |_| Ok(()))),
            Box::pin(fault)
        );
        assert!(
            matches!(result, Err(roxi_agent::Error::ProcessOutcomeUnknown)),
            "{phase}: {result:?}"
        );
        let dispatch = db::query!("SELECT dispatch_id::text FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)")
            .scalar::<String>()
            .await?
            .unwrap();
        let (prior_out, prior_err) = db::transaction(async |tx| {
            assert_eq!(db::query!(tx,"SELECT state='claimed' AND process_authorized_at IS NOT NULL AND receipt IS NULL FROM remote_job_intents WHERE id=CAST({id_text} AS uuid) FOR UPDATE").scalar::<bool>().await?, Some(true));
            let o = db::query!(tx,"SELECT process_observed_stdout FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)").scalar::<String>().await?.unwrap();
            let e = db::query!(tx,"SELECT process_observed_stderr FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)").scalar::<String>().await?.unwrap();
            Ok((o,e))
        }).await?;
        assert!(out.starts_with(&prior_out) && err.starts_with(&prior_err));
        if cancelled {
            assert_eq!(prior_err, &err[..4095]);
            assert!(!prior_out.is_empty());
        } else {
            assert_eq!(prior_out, prefix);
            assert!(prior_err.is_empty());
        }
        let journal = Journal::open_process(&owner.store().profile_dir(profile), profile)
            .await
            .unwrap();
        let receipt = journal
            .receipt(identity)
            .await
            .unwrap()
            .expect("verified native executable receipt");
        assert_eq!(
            receipt.state,
            if cancelled {
                TerminalState::Cancelled
            } else {
                TerminalState::Succeeded
            }
        );
        assert_eq!(receipt.exit_code, if cancelled { None } else { Some(0) });
        assert_eq!(receipt.stdout, out);
        assert_eq!(receipt.stderr, err);
        assert!(!receipt.truncated);
        let pending = journal.unreconciled_receipts().await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].identity, identity);
        assert_eq!(
            journal.process_spool(identity, &pending[0].digest).await.unwrap(),
            Some((out.clone(), err.clone()))
        );
        let local_history = journal.audit(identity).await.unwrap();
        journal.close().await;
        assert!(
            roxi_agent::process::sandbox_slots()
                .unwrap()
                .iter()
                .all(|slot| !slot.occupied_or_fenced)
        );
        integrated_runtime::restart_authority().await;
        if !cancelled {
            // RecoverOutput re-frames 1033 committed bytes into a 4095
            // byte frame, verifies the common prefix, appends only the
            // missing suffix, then loses the ACK after commit.
            wait_prepared_fixture_challenge_capacity(&device).await?;
            let fresh = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
            integrated_runtime::arm_authority_boundary("recover_stdout_committed", id);
            let (recovered, ()) = tokio::join!(
                Box::pin(owner.reconcile_managed(fresh, id)),
                integrated_runtime::crash_authority_boundary("recover_stdout_committed", id)
            );
            assert!(recovered.is_err());
            let overlap = &out[..4095];
            assert_eq!(db::query!("SELECT state='claimed' AND dispatch_id=CAST({dispatch} AS uuid) AND receipt IS NULL AND process_observed_stdout={overlap} AND process_observed_stderr='' FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)").scalar::<bool>().await?, Some(true));
            let journal = Journal::open_process(&owner.store().profile_dir(profile), profile)
                .await
                .unwrap();
            assert_eq!(journal.unreconciled_receipts().await.unwrap().len(), 1);
            assert_eq!(journal.audit(identity).await.unwrap(), local_history);
            journal.close().await;
            integrated_runtime::restart_authority().await;
            println!(
                "PASS: real overlapping RecoverOutput committed 4095 UTF-8 bytes from 1033-byte prefix; ACK lost, original receipt still pending"
            );
        }
        let terminal = if cancelled { "cancelled" } else { "succeeded" };
        for _ in 0..2 {
            wait_prepared_fixture_challenge_capacity(&device).await?;
            let fresh = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
            owner.reconcile_managed(fresh, id).await.unwrap();
            assert_eq!(db::query!("SELECT state={terminal} AND dispatch_id=CAST({dispatch} AS uuid) AND process_observed_stdout={out} AND process_observed_stderr={err} AND (receipt IS NULL)={cancelled} FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)").scalar::<bool>().await?, Some(true));
        }
        let history = db::query!("SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({id_text} AS uuid)").scalar::<String>().await?.unwrap();
        assert_eq!(
            history,
            if cancelled {
                "created,claimed,process_authorized,process_stop_requested,cancelled"
            } else {
                "created,claimed,process_authorized,succeeded"
            }
        );
        let journal = Journal::open_process(&owner.store().profile_dir(profile), profile)
            .await
            .unwrap();
        assert_eq!(journal.audit(identity).await.unwrap(), local_history);
        assert_eq!(journal.receipt(identity).await.unwrap(), Some(receipt.clone()));
        assert!(journal.unreconciled_receipts().await.unwrap().is_empty());
        journal.close().await;
        let hub = app::domains::jobs::actions::get_project_job::result(actor.id, org, project, &id_text).await?;
        if cancelled {
            assert!(hub.receipt.is_none());
        } else {
            let r = hub.receipt.unwrap();
            assert_eq!(r.stdout, out);
            assert_eq!(r.stderr, err);
            assert_eq!(r.exit_code, 0);
        }
        for (stream, expected) in [("stdout", &out), ("stderr", &err)] {
            let mut cursor = 0usize;
            let mut joined = String::new();
            while cursor < expected.len() {
                let page = integrated_runtime::rpc(
                    &token,
                    "read_process_output",
                    json!({
                        "organization_id":org,"project_id":project,"job_id":id_text,
                        "stream":stream,"cursor":cursor,"max_bytes":4096
                    }),
                )
                .await;
                let data = &page["result"]["structuredContent"];
                assert_eq!(data["source"], if cancelled { "observed" } else { "receipt" }, "{page}");
                let chunk = data["data"].as_str().unwrap();
                let next = expected.floor_char_boundary((cursor + 4096).min(expected.len()));
                assert_eq!(chunk, &expected[cursor..next]);
                joined.push_str(chunk);
                assert_eq!(data["eof"], next == expected.len());
                if next == expected.len() {
                    assert!(data["next_cursor"].is_null());
                } else {
                    assert_eq!(data["next_cursor"], next);
                }
                cursor = next;
            }
            assert_eq!(&joined, expected);
            let invalid = integrated_runtime::rpc(
                &token,
                "read_process_output",
                json!({
                    "organization_id":org,"project_id":project,"job_id":id_text,
                    "stream":stream,"cursor":4096,"max_bytes":4096
                }),
            )
            .await;
            assert_eq!(invalid["result"]["isError"], true, "{invalid}");
        }
        println!(
            "PASS: real executable {terminal}; multi-frame UTF-8 stdout={} stderr={}, exact spool/dispatch/audit and two reconciliations, empty sandbox slots",
            out.len(),
            err.len()
        );
    }
    assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 2);
    Ok(())
}

#[cfg(feature = "qa-restricted-runtime")]
async fn ipc_file_transaction_fixture(
    actor: &User,
    org: &str,
    project: &str,
    workspace: &str,
    binding: &str,
    profile: Uuid,
    state: &std::path::Path,
    binary: &std::path::Path,
    root: &std::path::Path,
) -> laravel::Result<()> {
    use app::domains::{
        jobs::{
            actions::{create_project_intent, get_project_job},
            dto::intent::Operation,
        },
        projects::{actions::manage_grant, dto::context::TargetSelector},
        quota::actions::request_quota,
    };
    use roxi_agent::{
        connections::{
            credentials::CredentialClient, managed_mutation::ManagedMutationSession, managed_read::ManagedReadSession,
            tls::profile_tls,
        },
        jobs::{managed_pilot::ManagedReadPilot, mutation::LocalMutationOwner, supervisor::ReadSupervisor},
        journal::{Journal, TerminalState},
        process::mutation_worker::MutationControl,
        profiles::Store,
    };
    use std::{
        os::unix::fs::{MetadataExt, PermissionsExt},
        time::Duration,
    };
    std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700)).unwrap();
    let store = Store::open(state).unwrap();
    let device = store.binding(profile).unwrap().unwrap().device_id.to_string();
    let profile_dir = store.profile_dir(profile);
    drop(store);
    let before = request_quota::own_usage(actor.id, org).await?.used;
    let read_session = async |store: &Store| {
        wait_prepared_fixture_challenge_capacity(&device).await.unwrap();
        let cfg = store.managed_config(profile).unwrap().unwrap();
        let tls = profile_tls(store, profile).unwrap();
        let issuer = CredentialClient::new(&cfg.issuer_origin, (*tls).clone()).unwrap();
        let access = issuer.refresh_managed(store, profile).await.unwrap();
        ManagedReadSession::connect(store, profile, &access, tls).await.unwrap()
    };
    let mutation_session = async |store: &Store| {
        wait_prepared_fixture_challenge_capacity(&device).await.unwrap();
        ManagedMutationSession::open_local(store, profile).await.unwrap()
    };
    let submit = async |operation: Operation| -> laravel::Result<Uuid> {
        let target = || TargetSelector {
            machine: "app".into(),
            workspace: Some(workspace.into()),
        };
        let request = Uuid::new_v4().to_string();
        let first =
            create_project_intent::execute(actor.id, org, project, target(), request.clone(), operation.clone())
                .await?;
        let replay = create_project_intent::execute(actor.id, org, project, target(), request, operation).await?;
        assert_eq!(first.intent.id, replay.intent.id);
        assert_eq!(first.intent.state, "pending_approval");
        Ok(Uuid::parse_str(&first.intent.id).unwrap())
    };
    let history = async |id: &str| -> laravel::Result<String> {
        Ok(db::query!(
            "SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({id} AS uuid)"
        )
        .scalar::<String>()
        .await?
        .unwrap())
    };
    let mut lost_claims = Vec::new();
    let mut pending_claims = Vec::new();
    for mutation in [false, true] {
        manage_grant::set(
            actor.id,
            org,
            project,
            binding,
            &actor.id.to_string(),
            if mutation { "write" } else { "read" },
        )
        .await?;
        for committed in [false, true] {
            let phase = match (mutation, committed) {
                (false, false) => "read_claim_uncommitted",
                (false, true) => "read_claim_committed",
                (true, false) => "mutation_claim_uncommitted",
                (true, true) => "mutation_claim_committed",
            };
            let name = format!("ipc-{phase}.txt");
            let path = root.join(&name);
            let operation = if mutation {
                Operation::WriteFile {
                    path: name.clone(),
                    expected_revision: None,
                    content: "must not be written without a claim ACK".into(),
                    mode: None,
                }
            } else {
                std::fs::write(&path, "claim boundary source").unwrap();
                Operation::ReadFile {
                    path: name.clone(),
                    offset: None,
                    length: None,
                }
            };
            let id;
            let identity;
            if mutation {
                let owner = LocalMutationOwner::new(Store::open(state).unwrap(), binary).unwrap();
                let mut session = mutation_session(owner.store()).await;
                id = submit(operation).await?;
                let offer = session.offer(id).await.unwrap();
                identity = offer.identity();
                integrated_runtime::arm_authority_boundary(phase, id);
                let (r, ()) = tokio::join!(
                    Box::pin(owner.execute_managed(session, offer, root, Arc::new(MutationControl::default()))),
                    integrated_runtime::crash_authority_boundary(phase, id)
                );
                assert!(r.is_err(), "{phase}: {r:?}");
                assert!(!path.exists());
            } else {
                let supervisor = ReadSupervisor::isolated_local(Store::open(state).unwrap(), binary).unwrap();
                let mut pilot = ManagedReadPilot::new(supervisor);
                let session = read_session(pilot.store()).await;
                pilot.attach(session).await.unwrap();
                id = submit(operation).await?;
                let offer = pilot.offer(profile, id).await.unwrap();
                identity = offer.identity();
                integrated_runtime::arm_authority_boundary(phase, id);
                let (r, ()) = tokio::join!(
                    pilot.approve(profile, offer, root),
                    integrated_runtime::crash_authority_boundary(phase, id)
                );
                assert!(r.is_err(), "{phase}: {r:?}");
                assert!(!pilot.has_pending());
                assert_eq!(pilot.counts(), (0, 0));
                pilot.shutdown().await.unwrap();
                drop(pilot);
                assert_eq!(std::fs::read_to_string(&path).unwrap(), "claim boundary source");
            }
            let id_text = id.to_string();
            let expected = if committed { "claimed" } else { "pending_approval" };
            db::transaction(async |tx| {
                assert_eq!(db::query!(tx,"SELECT state={expected} AND (dispatch_id IS NOT NULL)={committed} AND receipt IS NULL AND mutation_commit_at IS NULL FROM remote_job_intents WHERE id=CAST({id_text} AS uuid) FOR UPDATE").scalar::<bool>().await?,Some(true));
                Ok(())
            }).await?;
            assert_eq!(
                history(&id_text).await?,
                if committed { "created,claimed" } else { "created" }
            );
            let journal = if mutation {
                Journal::open_mutation(&profile_dir, profile).await.unwrap()
            } else {
                Journal::open(&profile_dir, profile).await.unwrap()
            };
            assert!(journal.audit(identity).await.unwrap().is_empty());
            assert!(journal.receipt(identity).await.unwrap().is_none());
            journal.close().await;
            integrated_runtime::restart_authority().await;
            if committed {
                let dispatch =
                    db::query!("SELECT dispatch_id::text FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)")
                        .scalar::<String>()
                        .await?
                        .unwrap();
                if mutation {
                    let owner = LocalMutationOwner::new(Store::open(state).unwrap(), binary).unwrap();
                    let mut session = mutation_session(owner.store()).await;
                    let offer = session.offer(id).await.unwrap();
                    assert_eq!(offer.dispatch_id.unwrap().to_string(), dispatch);
                    assert!(session.claim(owner.store(), &offer).await.is_err());
                    assert!(owner.reconcile_managed(session, id).await.is_err());
                } else {
                    let store = Store::open(state).unwrap();
                    let mut session = read_session(&store).await;
                    let offer = session.offer(id).await.unwrap();
                    assert_eq!(offer.dispatch_id.unwrap().to_string(), dispatch);
                    assert!(session.claim(&store, &offer).await.is_err());
                }
                assert_eq!(history(&id_text).await?, "created,claimed");
                lost_claims.push((id_text, dispatch));
            } else {
                pending_claims.push(id_text);
            }
            println!("PASS: {phase}; exact claim transaction state, no local execution or receipt, no implicit retry");
        }
    }
    manage_grant::set(actor.id, org, project, binding, &actor.id.to_string(), "read").await?;
    for committed in [false, true] {
        let phase = if committed {
            "read_completion_committed"
        } else {
            "read_completion_uncommitted"
        };
        let name = format!("ipc-{phase}.txt");
        let path = root.join(&name);
        let original = format!("original {phase}");
        std::fs::write(&path, &original).unwrap();
        let supervisor = ReadSupervisor::isolated_local(Store::open(state).unwrap(), binary).unwrap();
        let admission = supervisor.local_admission().unwrap();
        let mut pilot = ManagedReadPilot::new(supervisor);
        let session = read_session(pilot.store()).await;
        pilot.attach(session).await.unwrap();
        let id = submit(Operation::ReadFile {
            path: name,
            offset: None,
            length: None,
        })
        .await?;
        let id_text = id.to_string();
        let offer = pilot.offer(profile, id).await.unwrap();
        let identity = offer.identity();
        pilot.approve(profile, offer, root).await.unwrap();
        integrated_runtime::arm_authority_boundary(phase, id);
        let ((), ()) = tokio::join!(
            async {
                tokio::time::timeout(Duration::from_secs(15), async {
                    while pilot.has_pending() {
                        pilot.tick(admission).await.unwrap();
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                })
                .await
                .unwrap();
            },
            integrated_runtime::crash_authority_boundary(phase, id)
        );
        pilot.shutdown().await.unwrap();
        drop(pilot);
        let expected = if committed { "succeeded" } else { "claimed" };
        db::transaction(async |tx| {
            assert_eq!(db::query!(tx,"SELECT state={expected} AND (receipt IS NOT NULL)={committed} FROM remote_job_intents WHERE id=CAST({id_text} AS uuid) FOR UPDATE").scalar::<bool>().await?,Some(true));
            Ok(())
        }).await?;
        assert_eq!(
            history(&id_text).await?,
            if committed {
                "created,claimed,succeeded"
            } else {
                "created,claimed"
            }
        );
        let dispatch = db::query!("SELECT dispatch_id::text FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)")
            .scalar::<String>()
            .await?
            .unwrap();
        let journal = Journal::open(&profile_dir, profile).await.unwrap();
        let receipt = journal.receipt(identity).await.unwrap().expect("native read receipt");
        assert_eq!(receipt.state, TerminalState::Succeeded);
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&receipt.stdout).unwrap()["content"],
            original
        );
        let pending = journal.unreconciled_receipts().await.unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].identity, identity);
        let local_history = journal.audit(identity).await.unwrap();
        journal.close().await;
        // A replay must deliver the original durable read, not read again.
        std::fs::write(&path, "changed after original read").unwrap();
        integrated_runtime::restart_authority().await;
        for attempt in 0..2 {
            let mut supervisor = ReadSupervisor::isolated_local(Store::open(state).unwrap(), binary).unwrap();
            let mut fresh = read_session(supervisor.store()).await;
            let report = supervisor.reconcile_managed(&mut fresh).await.unwrap();
            assert_eq!(report.reconciled, if attempt == 0 { 1 } else { 0 });
            assert_eq!(report.deferred, 0);
            let ack = fresh
                .complete(
                    id,
                    Uuid::parse_str(&dispatch).unwrap(),
                    &roxi_agent::jobs::read::wire(&receipt).unwrap(),
                )
                .await
                .unwrap();
            assert!(ack.duplicate);
            supervisor.shutdown().await.unwrap();
            drop(supervisor);
            assert_eq!(history(&id_text).await?, "created,claimed,succeeded");
        }
        let journal = Journal::open(&profile_dir, profile).await.unwrap();
        assert_eq!(journal.receipt(identity).await.unwrap(), Some(receipt.clone()));
        assert_eq!(journal.audit(identity).await.unwrap(), local_history);
        assert!(journal.unreconciled_receipts().await.unwrap().is_empty());
        journal.close().await;
        assert_eq!(
            db::query!("SELECT dispatch_id::text FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)")
                .scalar::<String>()
                .await?
                .unwrap(),
            dispatch
        );
        let hub = get_project_job::result(actor.id, org, project, &id_text)
            .await?
            .receipt
            .unwrap();
        assert_eq!(hub.stdout, receipt.stdout);
        assert_eq!(hub.stderr, receipt.stderr);
        assert_eq!(hub.exit_code, 0);
        println!(
            "PASS: {phase}; original native read receipt survives changed source, two reconciliations, duplicate ACK only"
        );
    }
    manage_grant::set(actor.id, org, project, binding, &actor.id.to_string(), "write").await?;
    for phase in [
        "mutation_authorize_uncommitted",
        "mutation_authorize_committed",
        "mutation_completion_uncommitted",
        "mutation_completion_committed",
    ] {
        let complete = phase.starts_with("mutation_completion");
        let committed = phase.ends_with("_committed");
        let authorized = complete || committed;
        let server_completed = complete && committed;
        let expected = if server_completed { "succeeded" } else { "claimed" };
        let name = format!("ipc-{phase}.txt");
        let path = root.join(&name);
        let content = format!("durable native write {phase}");
        let owner = LocalMutationOwner::new(Store::open(state).unwrap(), binary).unwrap();
        let mut session = mutation_session(owner.store()).await;
        let id = submit(Operation::WriteFile {
            path: name,
            expected_revision: None,
            content: content.clone(),
            mode: None,
        })
        .await?;
        let id_text = id.to_string();
        let offer = session.offer(id).await.unwrap();
        let identity = offer.identity();
        integrated_runtime::arm_authority_boundary(phase, id);
        let (r, ()) = tokio::join!(
            Box::pin(owner.execute_managed(session, offer, root, Arc::new(MutationControl::default()))),
            integrated_runtime::crash_authority_boundary(phase, id)
        );
        assert!(
            matches!(r, Err(roxi_agent::Error::MutationOutcomeUnknown)),
            "{phase}: {r:?}"
        );
        db::transaction(async |tx| {
            assert_eq!(db::query!(tx,"SELECT state={expected} AND (receipt IS NOT NULL)={server_completed} AND (mutation_commit_at IS NOT NULL)={authorized} FROM remote_job_intents WHERE id=CAST({id_text} AS uuid) FOR UPDATE").scalar::<bool>().await?,Some(true));
            Ok(())
        }).await?;
        let expected_history = if server_completed {
            "created,claimed,mutation_commit_authorized,succeeded"
        } else if authorized {
            "created,claimed,mutation_commit_authorized"
        } else {
            "created,claimed"
        };
        assert_eq!(history(&id_text).await?, expected_history);
        let dispatch = db::query!("SELECT dispatch_id::text FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)")
            .scalar::<String>()
            .await?
            .unwrap();
        let journal = Journal::open_mutation(&profile_dir, profile).await.unwrap();
        let receipt = journal.receipt(identity).await.unwrap();
        let local_history = journal.audit(identity).await.unwrap();
        let inode = if complete {
            assert_eq!(std::fs::read_to_string(&path).unwrap(), content);
            let r = receipt.as_ref().expect("durable native mutation receipt");
            assert_eq!(r.state, TerminalState::Succeeded);
            let pending = journal.unreconciled_receipts().await.unwrap();
            assert_eq!(pending.len(), 1);
            assert_eq!(pending[0].identity, identity);
            assert_eq!(&pending[0].receipt, r);
            let inode = std::fs::metadata(&path).unwrap().ino();
            // The original file is deliberately edited after receipt. A
            // replay of the native operation would not preserve these bytes.
            std::fs::write(&path, "independent subsequent edit").unwrap();
            Some(inode)
        } else {
            assert!(!path.exists());
            assert!(receipt.is_none());
            assert!(journal.unknown_jobs().await.unwrap().contains(&identity));
            None
        };
        journal.close().await;
        integrated_runtime::restart_authority().await;
        let terminal = if complete { "succeeded" } else { "unknown" };
        for _ in 0..2 {
            owner
                .reconcile_managed(mutation_session(owner.store()).await, id)
                .await
                .unwrap();
            assert_eq!(db::query!("SELECT state={terminal} AND dispatch_id=CAST({dispatch} AS uuid) AND (mutation_commit_at IS NOT NULL)={authorized} AND (receipt IS NOT NULL)={complete} FROM remote_job_intents WHERE id=CAST({id_text} AS uuid)").scalar::<bool>().await?,Some(true));
            if let Some(inode) = inode {
                assert_eq!(std::fs::metadata(&path).unwrap().ino(), inode);
                assert_eq!(std::fs::read_to_string(&path).unwrap(), "independent subsequent edit");
            } else {
                assert!(!path.exists());
            }
        }
        let final_history = if complete {
            "created,claimed,mutation_commit_authorized,succeeded"
        } else if authorized {
            "created,claimed,mutation_commit_authorized,unknown"
        } else {
            "created,claimed,unknown"
        };
        assert_eq!(history(&id_text).await?, final_history);
        let journal = Journal::open_mutation(&profile_dir, profile).await.unwrap();
        assert_eq!(journal.receipt(identity).await.unwrap(), receipt);
        assert_eq!(journal.audit(identity).await.unwrap(), local_history);
        assert!(journal.unreconciled_receipts().await.unwrap().is_empty());
        journal.close().await;
        let pool = sqlx::SqlitePool::connect_with(
            sqlx::sqlite::SqliteConnectOptions::new()
                .filename(profile_dir.join("mutation-journal.sqlite"))
                .read_only(true),
        )
        .await
        .unwrap();
        let staged: i64 = sqlx::query_scalar("SELECT count(*) FROM mutation_staging WHERE job_id=?")
            .bind(&id_text)
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(staged, 0);
        pool.close().await;
        assert!(
            std::fs::read_dir(root).unwrap().all(|e| !e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".roxi-edit-"))
        );
        let hub = get_project_job::result(actor.id, org, project, &id_text).await?;
        if let Some(r) = receipt {
            let remote = hub.receipt.unwrap();
            assert_eq!(remote.stdout, r.stdout);
            assert_eq!(remote.stderr, r.stderr);
            assert_eq!(remote.exit_code, 0);
        } else {
            assert!(hub.receipt.is_none());
        }
        println!(
            "PASS: {phase}; exact authorization/receipt state, twice reconciled original dispatch, no filesystem replay or staging leak"
        );
    }
    // A committed claim whose ACK never arrived is not a new pending job.
    // Wait for the actual lease window; do not rewrite any clock or lease.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(125);
    loop {
        let mut all_expired = true;
        for (id, _) in &lost_claims {
            // The live Scheduler may already have expired this lease.
            all_expired &= db::query!("SELECT state IN ('claimed','unknown') AND lease_expires_at<=clock_timestamp() FROM remote_job_intents WHERE id=CAST({id} AS uuid)").scalar::<bool>().await?==Some(true);
        }
        if all_expired {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "claim lease expiration deadline"
        );
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    integrated_runtime::cli("roxi_qa_scheduler", &["roxi:expire-read-leases"]).await;
    for (id, dispatch) in lost_claims {
        assert_eq!(db::query!("SELECT state='unknown' AND dispatch_id=CAST({dispatch} AS uuid) AND receipt IS NULL AND mutation_commit_at IS NULL FROM remote_job_intents WHERE id=CAST({id} AS uuid)").scalar::<bool>().await?,Some(true));
        assert_eq!(history(&id).await?, "created,claimed,unknown");
    }
    for id in pending_claims {
        assert_eq!(db::query!("SELECT state='pending_approval' AND dispatch_id IS NULL AND receipt IS NULL FROM remote_job_intents WHERE id=CAST({id} AS uuid)").scalar::<bool>().await?,Some(true));
        assert_eq!(history(&id).await?, "created");
    }
    assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 10);
    println!(
        "PASS: natural lost-claim lease expiry via restricted Scheduler, rollback claims stay pending, exactly ten logical requests"
    );
    Ok(())
}

#[cfg(feature = "qa-restricted-runtime")]
async fn ipc_drain_release_fixture(
    actor: &User,
    org: &str,
    project: &str,
    workspace: &str,
    profile: Uuid,
    state: &std::path::Path,
    binary: &std::path::Path,
    root: &std::path::Path,
) -> laravel::Result<()> {
    use app::domains::{identity::actions::local_mcp, quota::actions::request_quota};
    use roxi_agent::{
        connections::managed_process::ManagedProcessSession,
        jobs::process::LocalProcessOwner,
        journal::{Journal, TerminalState},
        process::process_worker::ProcessControl,
        profiles::Store,
    };
    use serde_json::json;
    use std::time::Duration;
    let owner = LocalProcessOwner::new(Store::open(state).unwrap(), binary).unwrap();
    let before = request_quota::own_usage(actor.id, org).await?.used;
    let device = owner.store().binding(profile).unwrap().unwrap().device_id.to_string();
    let client = local_mcp::register_public_client(
        "Active job drain and archived IPC release",
        &["http://127.0.0.1:49191/callback".into()],
    )
    .await?;
    let token = integrated_runtime::authorize_fixture(&actor.email, &client).await;
    let input = |hold: bool| {
        json!({
            "organization_id":org,"project":project,"machine":"app","workspace":workspace,
            "request_id":Uuid::new_v4().to_string(),
            "recipe":if hold {"workspace_probe_hold_v1"} else {"workspace_probe_v1"},
            "cwd":".","runtime_ms":if hold {8000} else {1000},"output_limit_bytes":4096
        })
    };
    let submit = async |hold: bool| {
        let response = integrated_runtime::rpc(&token, "start_process", input(hold)).await;
        assert_eq!(
            response["result"]["structuredContent"]["intent"]["state"], "pending_approval",
            "{response}"
        );
        Uuid::parse_str(
            response["result"]["structuredContent"]["intent"]["id"]
                .as_str()
                .unwrap(),
        )
        .unwrap()
    };
    let set_accepting = async |accepting: bool| -> laravel::Result<()> {
        assert_eq!(
            db::query!("UPDATE roxi_qa_drain.admission SET accepting={accepting} WHERE singleton")
                .update()
                .await?,
            1
        );
        Ok(())
    };
    let snapshot = async || -> laravel::Result<String> {
        db::query!("SELECT md5(coalesce((SELECT string_agg(to_jsonb(j)::text,E'\n' ORDER BY id) FROM remote_job_intents j),''))||'|'||md5(coalesce((SELECT string_agg(to_jsonb(e)::text,E'\n' ORDER BY seq) FROM remote_job_intent_events e),''))||'|'||md5(coalesce((SELECT string_agg(to_jsonb(q)::text,E'\n' ORDER BY organization_id,actor_id) FROM request_quota_policies q),''))").scalar::<String>().await?.ok_or_else(||laravel::abort(500))
    };
    wait_prepared_fixture_challenge_capacity(&device).await?;
    let mut session = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
    let pending = submit(false).await;
    let active = submit(true).await;
    let active_text = active.to_string();
    let pending_text = pending.to_string();
    let offer = session.offer(active).await.unwrap();
    let active_identity = offer.identity();
    let drain = async {
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let ready = db::query!("SELECT state='claimed' AND process_authorized_at IS NOT NULL AND process_observed_stdout<>'' FROM remote_job_intents WHERE id=CAST({active_text} AS uuid)").scalar::<bool>().await?;
                if ready == Some(true) { break; }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            Ok::<_, laravel::Error>(())
        }).await.expect("real worker output before drain")?;
        set_accepting(false).await?;
        assert!(!integrated_runtime::switch_drained_release("roxi_operational_transport", "archived").await?);
        let denied = integrated_runtime::rpc(&token, "start_process", input(false)).await;
        assert_eq!(denied["result"]["isError"], true, "{denied}");
        assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 2);
        let continued = integrated_runtime::rpc(
            &token,
            "interact_process",
            json!({
                "organization_id":org,"project_id":project,"job_id":active,"interaction":"continue"
            }),
        )
        .await;
        assert_eq!(
            continued["result"]["structuredContent"]["process_control_request"], "continue",
            "{continued}"
        );
        println!("PASS: active worker blocks replacement; new intent rejected while drain permits existing control");
        Ok::<_, laravel::Error>(())
    };
    let (result, drained) = tokio::join!(
        Box::pin(owner.execute_managed(session, offer, root, Arc::new(ProcessControl::default()), |_| Ok(()))),
        Box::pin(drain)
    );
    drained?;
    let active_receipt = result.unwrap();
    assert_eq!(active_receipt.state, TerminalState::Succeeded);
    assert_eq!(active_receipt.stdout, "workspace_probe_v1: ready\n");
    let journal = Journal::open_process(&owner.store().profile_dir(profile), profile)
        .await
        .unwrap();
    assert_eq!(
        journal.receipt(active_identity).await.unwrap(),
        Some(active_receipt.clone())
    );
    assert!(journal.unreconciled_receipts().await.unwrap().is_empty());
    journal.close().await;
    assert_eq!(
        db::query!("SELECT count(*) FROM remote_job_intents WHERE state='claimed'")
            .scalar::<i64>()
            .await?,
        Some(0)
    );
    // A previously admitted intent cannot claim after the fence is closed.
    wait_prepared_fixture_challenge_capacity(&device).await?;
    let mut blocked = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
    let offer = blocked.offer(pending).await.unwrap();
    assert!(blocked.claim(owner.store(), &offer).await.is_err());
    drop(blocked);
    assert_eq!(db::query!("SELECT state='pending_approval' AND dispatch_id IS NULL FROM remote_job_intents WHERE id=CAST({pending_text} AS uuid)").scalar::<bool>().await?, Some(true));
    let before_switch = snapshot().await?;
    assert!(integrated_runtime::switch_drained_release("roxi_operational_transport", "archived").await?);
    wait_prepared_fixture_challenge_capacity(&device).await?;
    let fresh = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
    owner.reconcile_managed(fresh, active).await.unwrap();
    assert_eq!(snapshot().await?, before_switch);
    // Current Gateway -> archived Authority must actually reject a new claim
    // under the persistent fence, not just replay an old result.
    wait_prepared_fixture_challenge_capacity(&device).await?;
    let mut blocked = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
    let offer = blocked.offer(pending).await.unwrap();
    assert!(blocked.claim(owner.store(), &offer).await.is_err());
    drop(blocked);
    assert_eq!(snapshot().await?, before_switch);
    set_accepting(true).await?;
    wait_prepared_fixture_challenge_capacity(&device).await?;
    let mut session = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
    let offer = session.offer(pending).await.unwrap();
    let pending_identity = offer.identity();
    let receipt = owner
        .execute_managed(session, offer, root, Arc::new(ProcessControl::default()), |_| Ok(()))
        .await
        .unwrap();
    assert_eq!(receipt.state, TerminalState::Succeeded);
    println!("PASS: current Gateway + archived Authority completed previously fenced job");
    set_accepting(false).await?;
    let before_switch = snapshot().await?;
    assert!(integrated_runtime::switch_drained_release("roxi_qa_gateway", "archived").await?);
    wait_prepared_fixture_challenge_capacity(&device).await?;
    let fresh = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
    owner.reconcile_managed(fresh, pending).await.unwrap();
    assert_eq!(snapshot().await?, before_switch);
    assert!(integrated_runtime::switch_drained_release("roxi_operational_transport", "current").await?);
    wait_prepared_fixture_challenge_capacity(&device).await?;
    let fresh = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
    owner.reconcile_managed(fresh, pending).await.unwrap();
    assert_eq!(snapshot().await?, before_switch);
    set_accepting(true).await?;
    wait_prepared_fixture_challenge_capacity(&device).await?;
    let mut session = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
    let third = submit(false).await;
    let offer = session.offer(third).await.unwrap();
    let third_identity = offer.identity();
    let third_receipt = owner
        .execute_managed(session, offer, root, Arc::new(ProcessControl::default()), |_| Ok(()))
        .await
        .unwrap();
    assert_eq!(third_receipt.state, TerminalState::Succeeded);
    println!("PASS: archived Gateway + current Authority completed new native job");
    set_accepting(false).await?;
    let before_switch = snapshot().await?;
    assert!(integrated_runtime::switch_drained_release("roxi_qa_gateway", "current").await?);
    wait_prepared_fixture_challenge_capacity(&device).await?;
    let fresh = ManagedProcessSession::open_local(owner.store(), profile).await.unwrap();
    owner.reconcile_managed(fresh, third).await.unwrap();
    assert_eq!(snapshot().await?, before_switch);
    let journal = Journal::open_process(&owner.store().profile_dir(profile), profile)
        .await
        .unwrap();
    for (identity, expected) in [
        (active_identity, active_receipt),
        (pending_identity, receipt),
        (third_identity, third_receipt),
    ] {
        assert_eq!(journal.receipt(identity).await.unwrap(), Some(expected.clone()));
        let local = journal.audit(identity).await.unwrap();
        assert_eq!(
            local.iter().map(|(_, e, _)| e.as_str()).collect::<Vec<_>>(),
            ["accepted", "running", "succeeded"]
        );
        let id = identity.id.to_string();
        let events = db::query!(
            "SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({id} AS uuid)"
        )
        .scalar::<String>()
        .await?
        .unwrap();
        assert_eq!(
            events,
            if identity == active_identity {
                "created,claimed,process_authorized,process_continue_requested,succeeded"
            } else {
                "created,claimed,process_authorized,succeeded"
            }
        );
        let hub = app::domains::jobs::actions::get_project_job::result(actor.id, org, project, &id)
            .await?
            .receipt
            .unwrap();
        assert_eq!(hub.stdout, expected.stdout);
        assert_eq!(hub.stderr, expected.stderr);
        assert_eq!(hub.exit_code, expected.exit_code.unwrap());
    }
    assert!(journal.unreconciled_receipts().await.unwrap().is_empty());
    journal.close().await;
    assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 3);
    set_accepting(true).await?;
    println!(
        "PASS: drained binary downgrade/upgrade, both mixed-release directions, exact history/receipt/quota and no execution replay"
    );
    Ok(())
}

#[cfg(all(feature = "local-mcp-oauth", feature = "qa-mutation-faults"))]
async fn process_mixed_fixture(
    app: &Application,
    mut pilot: roxi_agent::jobs::managed_pilot::ManagedReadPilot,
    profile: Uuid,
    sibling: Uuid,
    actor: &User,
    other: u64,
    org: &str,
    project: &str,
    workspace: &str,
    binding: &str,
    root: &std::path::Path,
    other_project: &str,
    other_workspace: &str,
    other_binding: &str,
    other_root: &std::path::Path,
    state: &std::path::Path,
    binary: &std::path::Path,
    faults: Arc<gateway::MutationFaults>,
) -> laravel::Result<()> {
    use app::domains::{
        jobs::{
            actions::{create_project_intent, get_project_job},
            dto::intent::Operation,
        },
        projects::{actions::manage_grant, dto::context::TargetSelector},
        quota::actions::request_quota,
    };
    use laravel::testing::MakesHttpRequests;
    use roxi_agent::daemon::{
        control, mutation_pilot::Request as Mutation, process_pilot::Request as Process, read_pilot::Request as Read,
    };
    use serde_json::json;
    use std::{os::unix::fs::PermissionsExt, time::Duration};
    let mode = std::env::var("ROXI_QA_PROCESS_RECOVERY").unwrap();
    let mutation = match mode.as_str() {
        "mixed_read" => false,
        "mixed_mutation" => true,
        _ => panic!("invalid mixed fixture"),
    };
    manage_grant::set(actor.id, org, project, binding, &actor.id.to_string(), "execute").await?;
    if mutation {
        std::fs::set_permissions(other_root, std::fs::Permissions::from_mode(0o700)).unwrap();
        manage_grant::set(actor.id, org, other_project, other_binding, &other.to_string(), "write").await?;
    }
    let (token, client) = Box::pin(issue_local_operation_token(app, actor, org, true)).await?;
    app::mcp::tools::read_pilot::register_oauth();
    let before = request_quota::own_usage(actor.id, org).await?.used;
    let input = json!({"organization_id":org,"project":project,"machine":"app","workspace":workspace,"request_id":Uuid::new_v4().to_string(),
        "recipe":"workspace_probe_v1","cwd":".","runtime_ms":1000,"output_limit_bytes":4096});
    let response=qa_http(app.post("/api/mcp/projects").header("authorization",format!("Bearer {token}"))
        .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"start_process","arguments":input}}))).await;
    response.assert_ok();
    let result = response.json();
    assert_eq!(
        result["result"]["structuredContent"]["intent"]["state"], "pending_approval",
        "{result}"
    );
    let id = Uuid::parse_str(result["result"]["structuredContent"]["intent"]["id"].as_str().unwrap()).unwrap();
    let gate = Arc::new(gateway::MutationGate::default());
    faults.arm(id, gateway::MutationFault::PauseAuthorize(gate.clone()));
    let other_job = create_project_intent::execute(
        other,
        org,
        other_project,
        TargetSelector {
            machine: "db".into(),
            workspace: Some(other_workspace.into()),
        },
        Uuid::new_v4().to_string(),
        if mutation {
            Operation::CreateDirectory {
                path: "mixed-qa".into(),
                recursive: None,
            }
        } else {
            Operation::ReadFile {
                path: "read.txt".into(),
                offset: None,
                length: None,
            }
        },
    )
    .await?;
    let other_job = Uuid::parse_str(&other_job.intent.id).unwrap();
    let sibling_gate = Arc::new(gateway::MutationGate::default());
    if mutation {
        faults.arm(other_job, gateway::MutationFault::PauseAuthorize(sibling_gate.clone()));
    }
    pilot.shutdown().await.unwrap();
    drop(pilot);
    let daemon_root = state.to_owned();
    let executable = binary.to_owned();
    let (stop, rx) = tokio::sync::oneshot::channel::<()>();
    let daemon = laravel::task::spawn(async move {
        roxi_agent::daemon::run_isolated_process_pilot(&daemon_root, &executable, async {
            let _ = rx.await;
        })
        .await
    });
    let local = async |request: control::Request| control::request(state, &request).await.unwrap();
    let process = async |request: Process| local(control::Request::ProcessPilot { request }).await;
    tokio::time::timeout(Duration::from_secs(8), async {
        while !state.join("control.sock").exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let sibling_status = async || {
        if mutation {
            local(control::Request::MutationPilot {
                request: Mutation::Status { profile_id: sibling },
            })
            .await
        } else {
            local(control::Request::ReadPilot {
                request: Read::Status { profile_id: sibling },
            })
            .await
        }
    };
    if mutation {
        assert!(
            local(control::Request::MutationPilot {
                request: Mutation::Inspect {
                    profile_id: sibling,
                    job_id: other_job
                }
            })
            .await
            .ok
        );
    } else {
        assert!(
            local(control::Request::ReadPilot {
                request: Read::Open { profile_id: sibling }
            })
            .await
            .ok
        );
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let s = sibling_status().await.data.unwrap();
                if s["state"] == "ready" && s["busy"] == false {
                    break;
                }
                assert_ne!(s["state"], "reconnect_required");
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        assert!(
            local(control::Request::ReadPilot {
                request: Read::Inspect {
                    profile_id: sibling,
                    job_id: other_job
                }
            })
            .await
            .ok
        );
    }
    let other_consent = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let s = sibling_status().await.data.unwrap();
            if let Some(id) = s["consent"]["id"].as_str() {
                break Uuid::parse_str(id).unwrap();
            }
            assert_ne!(s["state"], "reconnect_required");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        process(Process::Inspect {
            profile_id: profile,
            job_id: id,
            root: root.to_str().unwrap().into()
        })
        .await
        .ok
    );
    let consent = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let s = process(Process::Status { profile_id: profile }).await.data.unwrap();
            if s["state"] == "awaiting_consent" {
                break s["consent"].clone();
            }
            assert_ne!(s["state"], "rejected");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        process(Process::Approve {
            profile_id: profile,
            consent_id: Uuid::parse_str(consent["id"].as_str().unwrap()).unwrap(),
            digest: consent["approval"]["digest"].as_str().unwrap().into()
        })
        .await
        .ok
    );
    tokio::time::timeout(Duration::from_secs(8), gate.entered())
        .await
        .unwrap();
    assert_eq!(
        process(Process::Status { profile_id: profile }).await.data.unwrap()["state"],
        "active"
    );
    let other_root_string = other_root.to_str().unwrap().to_string();
    let approve = if mutation {
        control::Request::MutationPilot {
            request: Mutation::Approve {
                profile_id: sibling,
                consent_id: other_consent,
                root: other_root_string,
            },
        }
    } else {
        control::Request::ReadPilot {
            request: Read::Approve {
                profile_id: sibling,
                consent_id: other_consent,
                root: other_root_string,
            },
        }
    };
    assert!(local(approve).await.ok);
    if mutation {
        // Both actual native workers reached their GO boundaries while
        // sharing the same scheduler; the sibling has independent authority.
        tokio::time::timeout(Duration::from_secs(2), sibling_gate.entered())
            .await
            .unwrap();
        assert_eq!(
            process(Process::Status { profile_id: profile }).await.data.unwrap()["state"],
            "active"
        );
    }
    // Revoke only the process grant while its real worker is still before GO.
    qa_http(
        app.post("/oauth/revoke")
            .form([("client_id", client.as_str()), ("token", token.as_str())]),
    )
    .await
    .assert_ok();
    gate.release();
    if mutation {
        sibling_gate.release();
    }
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            let a = get_project_job::status(actor.id, org, project, &id.to_string())
                .await
                .unwrap();
            let b = get_project_job::status(other, org, other_project, &other_job.to_string())
                .await
                .unwrap();
            if a.state == "unknown" && b.state == "succeeded" {
                break;
            }
            assert_ne!(a.state, "succeeded");
            assert_ne!(b.state, "failed");
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .unwrap();
    stop.send(()).unwrap();
    daemon.await.unwrap().unwrap();
    let id = id.to_string();
    let events = db::query!(
        "SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({id} AS uuid)"
    )
    .scalar::<String>()
    .await?
    .unwrap();
    assert_eq!(events, "created,claimed,unknown");
    let receipt = get_project_job::result(other, org, other_project, &other_job.to_string()).await?;
    let r = serde_json::to_value(receipt).unwrap();
    if mutation {
        assert!(other_root.join("mixed-qa").is_dir());
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(r["receipt"]["stdout"].as_str().unwrap()).unwrap(),
            json!({"kind":"created","path":"mixed-qa"})
        );
    } else {
        let read: serde_json::Value = serde_json::from_str(r["receipt"]["stdout"].as_str().unwrap()).unwrap();
        assert_eq!(read["path"], "read.txt");
        assert_eq!(read["content"], "beta scoped result");
        assert_eq!(read["bytes"], 18);
    }
    assert_eq!(
        std::fs::read_to_string(root.join("read.txt")).unwrap(),
        "alpha scoped result"
    );
    assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 1);
    println!(
        "Actual mixed daemon {mode}: independent sibling execution, revoked process refused at GO, quota and isolation passed"
    );
    Ok(())
}

#[cfg(all(feature = "local-mcp-oauth", feature = "qa-mutation-faults"))]
async fn executable_process_fixture(
    app: &Application,
    mut pilot: roxi_agent::jobs::managed_pilot::ManagedReadPilot,
    profile: Uuid,
    actor: &User,
    org: &str,
    project: &str,
    workspace: &str,
    binding: &str,
    root: &std::path::Path,
    state: &std::path::Path,
    binary: &std::path::Path,
    faults: Arc<gateway::MutationFaults>,
    mode: &str,
) -> laravel::Result<()> {
    use app::domains::{
        jobs::actions::get_project_job, projects::actions::manage_grant, quota::actions::request_quota,
    };
    use laravel::testing::MakesHttpRequests;
    use roxi_agent::{
        daemon::{control, process_pilot::Request as Process},
        journal::{JobIdentity, Journal, TerminalState},
        profiles::Store,
    };
    use serde_json::json;
    use std::time::Duration;
    let image = std::env::var("ROXI_QA_DEVELOPER_IMAGE").expect("explicit offline image");
    let fixture = std::path::PathBuf::from(std::env::var("ROXI_QA_DEVELOPER_ROOT").expect("explicit fixture root"));
    for file in ["Makefile", "source.txt", "program.c"] {
        std::fs::copy(fixture.join(file), root.join(file)).unwrap();
    }
    // A real repo scoped to the disposable test workspace, not a copied production checkout.
    let git = |args: &[&str]| {
        assert!(
            std::process::Command::new("/usr/bin/git")
                .current_dir(root)
                .args(args)
                .status()
                .unwrap()
                .success()
        );
    };
    git(&["init", "-q"]);
    git(&["add", "Makefile", "source.txt", "program.c"]);
    git(&[
        "-c",
        "user.name=Roxi",
        "-c",
        "user.email=qa@invalid",
        "commit",
        "-qm",
        "managed developer fixture",
    ]);
    let mut make = std::fs::OpenOptions::new()
        .append(true)
        .open(root.join("Makefile"))
        .unwrap();
    use std::io::Write;
    write!(make, "\n.PHONY: managed_hold managed_noisy\nmanaged_hold:\n\t@/bin/busybox echo HOLD_READY\n\t@/bin/busybox sleep 30\nmanaged_noisy:\n\t@/bin/busybox head -c 10000 /dev/zero | /bin/busybox tr '\\000' x\n\t@/bin/busybox printf 'سلام\\n' >&2\n").unwrap();
    drop(make);
    let (entry, argv) = match mode {
        "executable_live" | "executable_legacy" => ("/usr/bin/make", vec!["build", "test"]),
        "executable_git" => ("/usr/bin/git", vec!["log", "-1", "--format=%s"]),
        "executable_fail" => ("/usr/bin/make", vec!["fail"]),
        "executable_stop" | "executable_crash" | "executable_ipc_crash" => ("/usr/bin/make", vec!["managed_hold"]),
        "executable_loss" | "executable_truncated" => ("/usr/bin/make", vec!["managed_noisy"]),
        "executable_policy" => ("/usr/bin/git", vec!["status"]),
        _ => panic!("unsupported executable mode"),
    };
    manage_grant::set(actor.id, org, project, binding, &actor.id.to_string(), "execute").await?;
    let (token, _) = Box::pin(issue_local_operation_token(app, actor, org, true)).await?;
    app::mcp::tools::read_pilot::register_oauth();
    let before = request_quota::own_usage(actor.id, org).await?.used;
    let call = async |name: &str, arguments: serde_json::Value| {
        #[cfg(feature = "qa-restricted-runtime")]
        if integrated_runtime::enabled() {
            return integrated_runtime::rpc(&token, name, arguments).await;
        }
        let response = qa_http(
            app.post("/api/mcp/projects")
                .header("authorization", format!("Bearer {token}"))
                .json(
                    json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}}),
                ),
        )
        .await;
        response.assert_ok();
        response.json()
    };
    let args = json!({"organization_id":org,"project":project,"machine":"app","workspace":workspace,"request_id":Uuid::new_v4().to_string(),
        "recipe":"workspace_executable_v1","cwd":".","runtime_ms":15000,"output_limit_bytes":if mode=="executable_policy"{16}else if mode=="executable_truncated"{5001}else{32768},
        "executable":{"image":image,"entry":entry,"argv":argv}});
    let admitted = call("start_process", args.clone()).await;
    assert_eq!(
        admitted["result"]["structuredContent"]["intent"]["state"], "pending_approval",
        "{admitted}"
    );
    let id = Uuid::parse_str(
        admitted["result"]["structuredContent"]["intent"]["id"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    let retry = call("start_process", args.clone()).await;
    assert_eq!(retry["result"]["structuredContent"]["intent"]["id"], id.to_string());
    let mut changed = args.clone();
    changed["executable"]["argv"] = json!(["different"]);
    let rejected = call("start_process", changed).await;
    assert!(rejected["result"]["isError"] == true || !rejected["error"].is_null());
    let page = async |cursor: u32, stream: &str| {
        let body=call("read_process_output",json!({"organization_id":org,"project_id":project,"job_id":id,"stream":stream,"cursor":cursor,"max_bytes":4096})).await;
        assert_ne!(body["result"]["isError"], true, "{body}");
        body["result"]["structuredContent"].clone()
    };
    let gate = Arc::new(gateway::MutationGate::default());
    #[cfg(feature = "qa-restricted-runtime")]
    let external = integrated_runtime::enabled();
    #[cfg(not(feature = "qa-restricted-runtime"))]
    let external = false;
    if !external
        && matches!(
            mode,
            "executable_live" | "executable_stop" | "executable_loss" | "executable_crash"
        )
    {
        faults.arm(id, gateway::MutationFault::PauseOutput(gate.clone()));
    }
    pilot.shutdown().await.unwrap();
    drop(pilot);
    if mode == "executable_policy" {
        use roxi_agent::{connections::managed_process::ManagedProcessSession, jobs::read::WireReceipt};
        let store = Store::open(state).unwrap();
        let mut session = ManagedProcessSession::open_local(&store, profile).await.unwrap();
        let offer = session.offer(id).await.unwrap();
        let (lease, _) = session.claim(&store, &offer).await.unwrap();
        let dispatch = lease.dispatch_id;
        assert!(session.append_stream(id, dispatch, false, 0, "early").await.is_err());
        session.authorize(id, dispatch).await.unwrap();
        tokio::time::sleep(Duration::from_secs(1)).await;
        assert!(session.append_stream(id, dispatch, false, 1, "gap").await.is_err());
        assert!(
            session
                .append_stream(id, dispatch, false, 0, "01234567890123456")
                .await
                .is_err()
        );
        session.append_stream(id, dispatch, true, 0, "سلام").await.unwrap();
        session.append_stream(id, dispatch, false, 0, "abcd").await.unwrap();
        session.append_stream(id, dispatch, false, 0, "abcd").await.unwrap();
        assert!(session.append_stream(id, dispatch, false, 0, "bad!").await.is_err());
        // Byte cursor 1 is inside the first UTF-8 codepoint.
        assert!(session.append_stream(id, dispatch, true, 1, "x").await.is_err());
        assert!(session.append_stream(id, dispatch, false, 4, "12345").await.is_err());
        let id_text = id.to_string();
        assert!(db::transaction(async |tx|db::query!(tx,"UPDATE remote_job_intents SET process_observed_stdout=process_observed_stdout||'12345' WHERE id=CAST({id_text} AS uuid)").update().await).await.is_err());
        tokio::time::sleep(Duration::from_secs(1)).await;
        let mut receipt = WireReceipt {
            state: "failed".into(),
            exit_code: 2,
            stdout: "abcd".into(),
            stderr: "سلام".into(),
            truncated: false,
        };
        receipt.stdout = "different".into();
        assert!(session.complete(id, dispatch, &receipt).await.is_err());
        receipt.stdout = "abcd".into();
        receipt.exit_code = 0;
        assert!(session.complete(id, dispatch, &receipt).await.is_err());
        receipt.exit_code = 2;
        assert_eq!(session.complete(id, dispatch, &receipt).await.unwrap().state, "failed");
        assert!(session.complete(id, dispatch, &receipt).await.unwrap().duplicate);
        assert!(session.append_stream(id, dispatch, false, 4, "x").await.is_err());
        let result = get_project_job::result(actor.id, org, project, &id_text)
            .await?
            .receipt
            .unwrap();
        assert_eq!(result.exit_code, 2);
        assert_eq!(result.stdout, "abcd");
        assert_eq!(result.stderr, "سلام");
        assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 1);
        println!(
            "Executable protocol policy: real auth, pre-GO/gap/UTF-8 cursor/over-budget/forged receipt/terminal append denied, exact replay accepted"
        );
        return Ok(());
    }
    let start = || {
        let dir = state.to_owned();
        let executable = binary.to_owned();
        let (stop, rx) = tokio::sync::oneshot::channel::<()>();
        let task = laravel::task::spawn(async move {
            roxi_agent::daemon::run_isolated_process_pilot(&dir, &executable, async {
                let _ = rx.await;
            })
            .await
        });
        (stop, task)
    };
    let local = async |request: Process| {
        control::request(state, &control::Request::ProcessPilot { request })
            .await
            .unwrap()
    };
    let ready = async || {
        tokio::time::timeout(Duration::from_secs(8), async {
            while control::request(
                state,
                &control::Request::ProcessPilot {
                    request: Process::Status { profile_id: profile },
                },
            )
            .await
            .is_err()
            {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap()
    };
    let until = async |expected: &str| {
        tokio::time::timeout(Duration::from_secs(40), async {
            loop {
                let status = local(Process::Status { profile_id: profile }).await.data.unwrap();
                if status["state"] == expected {
                    return status;
                }
                assert_ne!(status["state"], "rejected", "{status}");
                assert_ne!(status["state"], "reconcile_rejected", "{status}");
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("daemon did not reach {expected} for {mode}"))
    };
    struct CrashChild(std::process::Child);
    impl Drop for CrashChild {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    #[cfg(feature = "qa-restricted-runtime")]
    if mode == "executable_legacy" {
        // Actual archived pre-executable Agent, never a simulated protocol.
        let legacy = std::env::var("ROXI_QA_LEGACY_AGENT_BINARY").expect("explicit archived Agent");
        assert!(
            !state
                .join("profiles")
                .join(profile.to_string())
                .join("process-journal.sqlite")
                .exists(),
            "old Agent must not open a newer journal"
        );
        let mut old = CrashChild(
            std::process::Command::new(legacy)
                .arg("daemon-process-pilot-isolated")
                .arg(state)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap(),
        );
        ready().await;
        assert!(
            local(Process::Inspect {
                profile_id: profile,
                job_id: id,
                root: root.to_str().unwrap().into()
            })
            .await
            .ok
        );
        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let status = local(Process::Status { profile_id: profile }).await.data.unwrap();
                assert_ne!(status["state"], "awaiting_consent", "old Agent accepted new operation");
                if status["state"] == "rejected" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .unwrap();
        old.0.kill().unwrap();
        old.0.wait().unwrap();
        let before = get_project_job::status(actor.id, org, project, &id.to_string()).await?;
        assert_eq!(before.state, "pending_approval");
        let id_text = id.to_string();
        assert_eq!(
            db::query!("SELECT count(*) FROM remote_job_intent_events WHERE intent_id=CAST({id_text} AS uuid)")
                .scalar::<i64>()
                .await?,
            Some(1)
        );
        println!("Actual legacy Agent rejects new executable offer before claim; upgrade can proceed");
    }
    let mut child = if mode == "executable_crash" {
        Some(CrashChild(
            std::process::Command::new(binary)
                .arg("daemon-process-pilot-isolated")
                .arg(state)
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .unwrap(),
        ))
    } else {
        None
    };
    let normal = if child.is_none() { Some(start()) } else { None };
    ready().await;
    assert!(
        local(Process::Inspect {
            profile_id: profile,
            job_id: id,
            root: root.to_str().unwrap().into()
        })
        .await
        .ok
    );
    let inspected = until("awaiting_consent").await;
    let consent = &inspected["consent"];
    assert_eq!(
        consent["approval"]["body"]["operation"]["executable"],
        args["executable"]
    );
    assert_eq!(consent["approval"]["body"]["job"], id.to_string());
    let consent_id = Uuid::parse_str(consent["id"].as_str().unwrap()).unwrap();
    assert!(
        !local(Process::Approve {
            profile_id: profile,
            consent_id,
            digest: "00".repeat(32)
        })
        .await
        .ok
    );
    assert!(
        local(Process::Approve {
            profile_id: profile,
            consent_id,
            digest: consent["approval"]["digest"].as_str().unwrap().into()
        })
        .await
        .ok
    );
    if !external
        && matches!(
            mode,
            "executable_live" | "executable_stop" | "executable_loss" | "executable_crash"
        )
    {
        tokio::time::timeout(Duration::from_secs(15), gate.entered())
            .await
            .unwrap();
        let observed = page(0, "stdout").await;
        assert_eq!(observed["state"], "claimed");
        assert_eq!(observed["source"], "observed");
        assert_eq!(observed["eof"], false);
        if mode == "executable_crash" {
            assert_eq!(observed["data"], "HOLD_READY\n");
            let path = state
                .join("profiles")
                .join(profile.to_string())
                .join("process-journal.sqlite");
            let pool = sqlx::SqlitePool::connect_with(
                sqlx::sqlite::SqliteConnectOptions::new().filename(path).read_only(true),
            )
            .await
            .unwrap();
            let (run_id, container_id): (String, String) = sqlx::query_as(
                "SELECT run_id,container_id FROM process_sandbox_runtime WHERE job_id=? AND phase='created'",
            )
            .bind(id.to_string())
            .fetch_one(&pool)
            .await
            .unwrap();
            pool.close().await;
            let podman = |args: &[&str]| {
                std::process::Command::new("/usr/bin/podman")
                    .arg("--remote=false")
                    .args(args)
                    .output()
                    .unwrap()
            };
            let running = podman(&["container", "inspect", "--format", "{{.State.Running}}", &container_id]);
            assert!(running.status.success() && running.stdout == b"true\n");
            let child = child.as_mut().unwrap();
            child.0.kill().unwrap();
            child.0.wait().unwrap();
            gate.release();
            assert!(
                roxi_agent::process::sandbox_slots()
                    .unwrap()
                    .iter()
                    .any(|slot| slot.run_id == Some(Uuid::parse_str(&run_id).unwrap()) && slot.occupied_or_fenced)
            );
            let (stop, daemon) = start();
            ready().await;
            assert_eq!(podman(&["container", "exists", &container_id]).status.code(), Some(1));
            assert!(
                roxi_agent::process::sandbox_slots()
                    .unwrap()
                    .iter()
                    .all(|slot| !slot.occupied_or_fenced)
            );
            for _ in 0..2 {
                assert!(
                    local(Process::Reconcile {
                        profile_id: profile,
                        job_id: id
                    })
                    .await
                    .ok
                );
                assert_eq!(until("reconciled").await["job_id"], id.to_string());
            }
            stop.send(()).unwrap();
            daemon.await.unwrap().unwrap();
            let identity = JobIdentity {
                id,
                project_id: Uuid::parse_str(project).unwrap(),
                workspace_id: Uuid::parse_str(workspace).unwrap(),
                actor_id: actor.id,
            };
            let store = Store::open(state).unwrap();
            let journal = Journal::open_process(&store.profile_dir(profile), profile)
                .await
                .unwrap();
            assert_eq!(journal.unknown_jobs().await.unwrap(), vec![identity]);
            assert!(journal.receipt(identity).await.unwrap().is_none());
            journal.close().await;
            let result = get_project_job::result(actor.id, org, project, &id.to_string()).await?;
            assert_eq!(result.status.state, "unknown");
            assert!(result.receipt.is_none());
            let final_page = page(0, "stdout").await;
            assert_eq!(final_page["data"], "HOLD_READY\n");
            assert_eq!(final_page["source"], "observed");
            assert_eq!(final_page["eof"], true);
            assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 1);
            println!(
                "Actual managed executable owner crash: exact live container removed during startup, unknown prefix retained, no replay"
            );
            return Ok(());
        } else if mode == "executable_stop" {
            assert_eq!(observed["data"], "HOLD_READY\n");
            let reply = call(
                "kill_process",
                json!({"organization_id":org,"project_id":project,"job_id":id}),
            )
            .await;
            assert_eq!(
                reply["result"]["structuredContent"]["process_control_request"], "stop",
                "{reply}"
            );
            gate.release();
        } else if mode == "executable_loss" {
            // Withhold the first ACK past the real Runner timeout. The
            // independently captured local receipt must survive disconnection.
            let path = state
                .join("profiles")
                .join(profile.to_string())
                .join("process-journal.sqlite");
            let pool = sqlx::SqlitePool::connect_with(
                sqlx::sqlite::SqliteConnectOptions::new().filename(path).read_only(true),
            )
            .await
            .unwrap();
            tokio::time::timeout(Duration::from_secs(2), async {
                loop {
                    let n: i64 = sqlx::query_scalar("SELECT count(*) FROM job_receipts WHERE job_id=?")
                        .bind(id.to_string())
                        .fetch_one(&pool)
                        .await
                        .unwrap();
                    if n == 1 {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(15)).await;
                }
            })
            .await
            .unwrap();
            pool.close().await;
            tokio::time::sleep(Duration::from_millis(2100)).await;
            gate.release();
        } else {
            assert!(observed["data"].as_str().unwrap().contains("BUILD_OK"));
            gate.release();
        }
    }
    #[cfg(feature = "qa-restricted-runtime")]
    if mode == "executable_ipc_crash" {
        assert!(external);
        // Wait for a committed output prefix from the real running sandbox.
        // No timing-only assumption about when GO or claim occurred.
        tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                let observed = page(0, "stdout").await;
                if observed["data"] == "HOLD_READY\n" {
                    assert_eq!(observed["state"], "claimed");
                    assert_eq!(observed["source"], "observed");
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .expect("committed live output before authority crash");
        integrated_runtime::crash_authority().await;
        // Gateway is still running; loss of control authority must stop
        // the sandbox rather than rerun the accepted job.
        until("idle").await;
        let (stop, daemon) = normal.unwrap();
        stop.send(()).unwrap();
        daemon.await.unwrap().unwrap();
        let identity = JobIdentity {
            id,
            project_id: Uuid::parse_str(project).unwrap(),
            workspace_id: Uuid::parse_str(workspace).unwrap(),
            actor_id: actor.id,
        };
        let store = Store::open(state).unwrap();
        let journal = Journal::open_process(&store.profile_dir(profile), profile)
            .await
            .unwrap();
        let receipt = journal
            .receipt(identity)
            .await
            .unwrap()
            .expect("verified local cancellation receipt");
        assert_eq!(receipt.state, TerminalState::Cancelled);
        assert_eq!(receipt.stdout, "HOLD_READY\n");
        assert_eq!(journal.unreconciled_receipts().await.unwrap().len(), 1);
        journal.close().await;
        drop(store);
        assert!(
            roxi_agent::process::sandbox_slots()
                .unwrap()
                .iter()
                .all(|slot| !slot.occupied_or_fenced)
        );
        let current = get_project_job::result(actor.id, org, project, &id.to_string()).await?;
        assert_eq!(current.status.state, "claimed");
        assert!(current.receipt.is_none());
        integrated_runtime::restart_authority().await;
        let (stop, daemon) = start();
        ready().await;
        for _ in 0..2 {
            assert!(
                local(Process::Reconcile {
                    profile_id: profile,
                    job_id: id
                })
                .await
                .ok
            );
            assert_eq!(until("reconciled").await["job_id"], id.to_string());
        }
        stop.send(()).unwrap();
        daemon.await.unwrap().unwrap();
        let final_result = get_project_job::result(actor.id, org, project, &id.to_string()).await?;
        assert_eq!(final_result.status.state, "cancelled");
        assert!(final_result.receipt.is_none());
        let final_page = page(0, "stdout").await;
        assert_eq!(final_page["data"], "HOLD_READY\n");
        assert_eq!(final_page["eof"], true);
        assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 1);
        let id_text = id.to_string();
        let audit=db::query!("SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({id_text} AS uuid)").scalar::<String>().await?.unwrap();
        assert_eq!(audit, "created,claimed,process_authorized,cancelled");
        let store = Store::open(state).unwrap();
        let journal = Journal::open_process(&store.profile_dir(profile), profile)
            .await
            .unwrap();
        assert!(journal.unreconciled_receipts().await.unwrap().is_empty());
        journal.close().await;
        println!(
            "PASS: real authority SIGKILL after GO/output; local cancellation, two reconciliations, one claim/GO, exact quota and retained output"
        );
        return Ok(());
    }
    until("idle").await;
    let (stop, daemon) = normal.unwrap();
    stop.send(()).unwrap();
    daemon.await.unwrap().unwrap();
    let identity = JobIdentity {
        id,
        project_id: Uuid::parse_str(project).unwrap(),
        workspace_id: Uuid::parse_str(workspace).unwrap(),
        actor_id: actor.id,
    };
    let expected = match mode {
        "executable_stop" => TerminalState::Cancelled,
        "executable_fail" => TerminalState::Failed,
        _ => TerminalState::Succeeded,
    };
    let receipt = {
        let store = Store::open(state).unwrap();
        let journal = Journal::open_process(&store.profile_dir(profile), profile)
            .await
            .unwrap();
        let receipt = journal
            .receipt(identity)
            .await
            .unwrap()
            .expect("verified local receipt");
        assert_eq!(receipt.state, expected, "{receipt:?}");
        let pending = journal.unreconciled_receipts().await.unwrap();
        if mode == "executable_loss" {
            assert_eq!(pending.len(), 1);
            assert_eq!(
                journal.process_spool(identity, &pending[0].digest).await.unwrap(),
                Some((receipt.stdout.clone(), receipt.stderr.clone()))
            );
            assert_eq!(
                get_project_job::status(actor.id, org, project, &id.to_string())
                    .await?
                    .state,
                "claimed"
            );
        } else {
            assert!(pending.is_empty(), "{pending:?}");
        }
        journal.close().await;
        receipt
    };
    // Restart and reconcile twice, including after a real lost output ACK.
    let (stop, daemon) = start();
    ready().await;
    for _ in 0..2 {
        assert!(
            local(Process::Reconcile {
                profile_id: profile,
                job_id: id
            })
            .await
            .ok
        );
        assert_eq!(until("reconciled").await["job_id"], id.to_string());
    }
    stop.send(()).unwrap();
    daemon.await.unwrap().unwrap();
    let final_result = get_project_job::result(actor.id, org, project, &id.to_string()).await?;
    if mode == "executable_stop" {
        assert_eq!(final_result.status.state, "cancelled");
        assert!(final_result.receipt.is_none());
        assert_eq!(page(0, "stdout").await["data"], "HOLD_READY\n");
    } else {
        let hub = final_result.receipt.unwrap();
        assert_eq!(hub.exit_code, receipt.exit_code.unwrap());
        assert_eq!(hub.stdout, receipt.stdout);
        assert_eq!(hub.stderr, receipt.stderr);
        if external {
            let response = call(
                "get_job_result",
                json!({"organization_id":org,"project_id":project,"job_id":id}),
            )
            .await;
            assert_ne!(response["result"]["isError"], true, "{response}");
            let value = &response["result"]["structuredContent"];
            assert_eq!(value["status"]["state"], "succeeded");
            assert_eq!(value["receipt"]["exit_code"], hub.exit_code);
            assert_eq!(value["receipt"]["stdout"], hub.stdout);
            assert_eq!(value["receipt"]["stderr"], hub.stderr);
            for (stream, expected) in [("stdout", &hub.stdout), ("stderr", &hub.stderr)] {
                let output = page(0, stream).await;
                assert_eq!(output["source"], "receipt");
                assert_eq!(output["eof"], true);
                assert_eq!(output["data"], expected.as_str());
            }
            println!("PASS: verified terminal receipt and both streams through independent MCP");
        }
        match mode {
            "executable_live" | "executable_legacy" => {
                assert!(
                    hub.stdout.contains("BUILD_OK")
                        && hub.stdout.contains("COMPILED_OK")
                        && hub.stdout.contains("TEST_OK"),
                    "{hub:?}"
                );
                assert!(hub.stderr.contains("TEST_STDERR"));
            }
            "executable_git" => assert_eq!(hub.stdout, "managed developer fixture\n"),
            "executable_fail" => assert_eq!(hub.exit_code, 2),
            "executable_truncated" => {
                assert!(hub.truncated);
                assert!(hub.stdout.len() + hub.stderr.len() <= 5001);
                assert!(hub.stdout.len() + hub.stderr.len() >= 4998);
                assert!("x".repeat(10000).starts_with(&hub.stdout));
                assert!("سلام\n".starts_with(&hub.stderr));
            }
            "executable_loss" => {
                assert_eq!(hub.stdout, "x".repeat(10000));
                assert_eq!(hub.stderr, "سلام\n");
                let mut cursor = 0;
                let mut out = String::new();
                loop {
                    let p = page(cursor, "stdout").await;
                    out.push_str(p["data"].as_str().unwrap());
                    if p["eof"] == true {
                        break;
                    }
                    cursor = p["next_cursor"].as_u64().unwrap() as u32;
                }
                assert_eq!(out, hub.stdout);
            }
            _ => unreachable!(),
        }
    }
    assert!(
        roxi_agent::process::sandbox_slots()
            .unwrap()
            .iter()
            .all(|slot| !slot.occupied_or_fenced)
    );
    assert!(!root.join("artifact").exists());
    assert_eq!(request_quota::own_usage(actor.id, org).await?.used, before + 1);
    let id_text = id.to_string();
    let audit=db::query!("SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({id_text} AS uuid)").scalar::<String>().await?.unwrap();
    assert_eq!(
        audit,
        match expected {
            TerminalState::Succeeded => "created,claimed,process_authorized,succeeded",
            TerminalState::Failed => "created,claimed,process_authorized,failed",
            TerminalState::Cancelled => "created,claimed,process_authorized,process_stop_requested,cancelled",
        }
    );
    println!(
        "Actual managed executable acceptance: {mode}, local approval, signed GO, scoped result, exact quota, restart/reconcile and sandbox cleanup"
    );
    Ok(())
}

#[cfg(feature = "qa-restricted-runtime")]
async fn restricted_runtime_connections(app: &Application) -> laravel::Result<()> {
    use laravel::config::database::ConnectionConfig;
    let manager = app.resolve::<db::DatabaseManager>().await;
    let target = db::query!("SELECT current_database() || '|' || current_user || '|' || inet_server_port()")
        .scalar::<String>()
        .await?;
    assert_eq!(
        target.as_deref(),
        Some("roxi_remote_commander_operational_qa|roxi_test|55440")
    );
    for (name, role, env) in [
        ("qa_issuer", "roxi_qa_issuer", "ROXI_QA_ISSUER_URL"),
        ("qa_gateway", "roxi_qa_gateway", "ROXI_QA_GATEWAY_URL"),
        ("qa_jobs", "roxi_operational_transport", "ROXI_QA_JOBS_URL"),
    ] {
        let url = std::env::var(env).expect("isolated runtime URL");
        let prefix = format!("postgres://{role}:");
        assert!(
            url.strip_prefix(&prefix)
                .and_then(|s| s.split_once('@'))
                .is_some_and(|(p, t)| p.len() >= 32
                    && p.bytes().all(|b| b.is_ascii_alphanumeric())
                    && t == "127.0.0.1:55440/roxi_remote_commander_operational_qa")
        );
        manager.add_connection(name, ConnectionConfig::new(url).max_connections(4));
        let c = db::connection(name)?;
        assert_eq!(
            db::query!(c, "SELECT current_user::text")
                .scalar::<String>()
                .await?
                .as_deref(),
            Some(role)
        );
        assert_eq!(
            db::query!(c, "SELECT current_database()::text")
                .scalar::<String>()
                .await?
                .as_deref(),
            Some("roxi_remote_commander_operational_qa")
        );
        assert!(
            db::query!(c, "SELECT password FROM users LIMIT 1")
                .scalar::<String>()
                .await
                .is_err()
        );
        assert!(
            db::query!(c, "SELECT secret_hash FROM api_tokens LIMIT 1")
                .scalar::<String>()
                .await
                .is_err()
        );
        assert!(
            db::query!(c, "UPDATE workspace_grants SET capability='execute' WHERE false")
                .update()
                .await
                .is_err()
        );
        if name != "qa_jobs" {
            assert!(
                db::query!(c, "SELECT id FROM remote_job_intents LIMIT 1")
                    .scalar::<String>()
                    .await
                    .is_err()
            );
        } else {
            assert!(
                db::query!(c, "SELECT token_digest FROM device_credentials LIMIT 1")
                    .scalar::<String>()
                    .await
                    .is_err()
            );
        }
        println!("Restricted runtime connection verified: {role}");
    }
    Ok(())
}
