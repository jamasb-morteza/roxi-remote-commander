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
