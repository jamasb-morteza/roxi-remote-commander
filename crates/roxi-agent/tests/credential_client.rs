mod support;
use ring::signature::{ED25519, UnparsedPublicKey};
use roxi_agent::{Error, connections::credentials::CredentialClient, profiles::Store};
use serde_json::{Value, json};
use std::time::Duration;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
    time::timeout,
};
use uuid::Uuid;
use zeroize::Zeroizing;
async fn request<S: AsyncReadExt + Unpin>(s: &mut S) -> (String, String, Value) {
    let mut head = Vec::new();
    loop {
        let byte = s.read_u8().await.unwrap();
        head.push(byte);
        assert!(head.len() < 8192);
        if head.ends_with(b"\r\n\r\n") {
            break;
        }
    }
    let text = String::from_utf8(head).unwrap();
    let line = text.lines().next().unwrap().to_string();
    let n = text
        .lines()
        .find_map(|x| {
            let (k, v) = x.split_once(':')?;
            if k.eq_ignore_ascii_case("content-length") {
                Some(v.trim().parse::<usize>().unwrap())
            } else {
                None
            }
        })
        .unwrap_or(0);
    assert!(n <= 4096);
    let mut b = vec![0; n];
    s.read_exact(&mut b).await.unwrap();
    let data = if b.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&b).unwrap()
    };
    (line, text, data)
}
async fn reply<S: AsyncWriteExt + Unpin>(s: &mut S, code: &str, body: &Value) {
    let b = body.to_string();
    let head = format!(
        "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        b.len()
    );
    s.write_all(head.as_bytes()).await.unwrap();
    s.write_all(b.as_bytes()).await.unwrap();
    s.shutdown().await.unwrap();
}
#[tokio::test]
async fn real_https_pairing_and_signed_refresh_with_fixture() {
    let (acceptor, tls) = support::tls_fixture();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("https://localhost:{}", listener.local_addr().unwrap().port());
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("agent")).unwrap();
    let p = store.create(&origin, "Fixture").unwrap();
    let other = store.create("https://other.invalid", "Other").unwrap();
    let public = hex::decode(&p.public_key).unwrap();
    let expected_install = store.installation_id().unwrap();
    let enrol = Uuid::new_v4();
    let profile = Uuid::new_v4();
    let device = Uuid::new_v4();
    let install = Uuid::new_v4();
    let org = Uuid::new_v4();
    use roxi_agent::{
        jobs::{
            read::{Offer, Operation, wire},
            supervisor::ReadSupervisor,
        },
        scheduler::{Admission, Scope},
    };
    let root = tmp.path().join("workspace");
    std::fs::create_dir(&root).unwrap();
    std::fs::write(root.join("read.txt"), "verified HTTPS read").unwrap();
    let operation = Operation::ReadFile {
        path: "read.txt".into(),
        offset: None,
        length: None,
    };
    let expected_offer = Offer {
        id: Uuid::new_v4(),
        organization_id: org,
        project_id: Uuid::new_v4(),
        workspace_id: Uuid::new_v4(),
        binding_id: Uuid::new_v4(),
        device_id: device,
        actor_id: 42,
        requested_root: root.to_str().unwrap().into(),
        operation_digest: hex::encode(ring::digest::digest(
            &ring::digest::SHA256,
            &serde_json::to_vec(&operation).unwrap(),
        )),
        operation,
        state: "pending_approval".into(),
        dispatch_id: None,
    };
    let dispatch = Uuid::new_v4();
    let server_offer = expected_offer.clone();
    let server = tokio::spawn(async move {
        let key = UnparsedPublicKey::new(&ED25519, public.clone());
        let secret = "ef".repeat(32);
        let mut token = Zeroizing::new(String::new());
        let mut challenge = Uuid::nil();
        let mut nonce = String::new();
        let mut generation = 0i64;
        for i in 0..16 {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut s = acceptor.accept(tcp).await.unwrap();
            let (line, headers, data) = request(&mut s).await;
            let response = match i {
                0 => {
                    assert!(line.starts_with("POST /api/agent/v1/pairing/begin "));
                    assert_eq!(data["installation_id"], expected_install.to_string());
                    assert_eq!(data["public_key"], hex::encode(&public));
                    json!({"enrollment_id":enrol,"code":"ab".repeat(12),"claim_secret":secret,"fingerprint":hex::encode(ring::digest::digest(&ring::digest::SHA256,&public))})
                }
                1 => {
                    assert!(line.starts_with("POST /api/agent/v1/pairing/claim "));
                    assert_eq!(data["enrollment_id"], enrol.to_string());
                    assert_eq!(data["claim_secret"], secret);
                    let proof = format!("roxi-profile-enrollment-v1\n{enrol}\n{expected_install}\n{secret}");
                    key.verify(
                        proof.as_bytes(),
                        &hex::decode(data["signature"].as_str().unwrap()).unwrap(),
                    )
                    .unwrap();
                    json!({"profile_id":profile,"device_id":device,"installation_id":install})
                }
                2 | 5 => {
                    assert!(line.starts_with("POST /api/agent/v1/auth/challenge "));
                    assert_eq!(data["device_id"], device.to_string());
                    challenge = Uuid::new_v4();
                    nonce = format!("{:064x}", i);
                    json!({"challenge_id":challenge,"device_id":device,"nonce":nonce,"expires_in":60})
                }
                3 | 6 => {
                    assert!(line.starts_with("POST /api/agent/v1/auth/exchange "));
                    assert_eq!(data["challenge_id"], challenge.to_string());
                    let proof = format!("roxi-device-access-v1\n{challenge}\n{device}\n{nonce}");
                    key.verify(
                        proof.as_bytes(),
                        &hex::decode(data["signature"].as_str().unwrap()).unwrap(),
                    )
                    .unwrap();
                    generation += 1;
                    *token = format!("{:064x}", i);
                    json!({"access_token":token.as_str(),"token_type":"Bearer","expires_in":300})
                }
                4 | 7 => {
                    assert!(line.starts_with("GET /api/agent/v1/auth/identity "));
                    assert!(headers.lines().any(|l| {
                        l.split_once(':').is_some_and(|(k, v)| {
                            k.eq_ignore_ascii_case("authorization") && v.trim() == format!("Bearer {}", token.as_str())
                        })
                    }));
                    json!({"organization_id":org,"profile_id":profile,"device_id":device,"user_id":42,"generation":generation})
                }
                8 => {
                    assert!(line.starts_with("POST /api/agent/v1/telemetry "));
                    assert!(headers.lines().any(|l| {
                        l.split_once(':').is_some_and(|(k, v)| {
                            k.eq_ignore_ascii_case("authorization") && v.trim() == format!("Bearer {}", token.as_str())
                        })
                    }));
                    let samples = data["samples"].as_array().unwrap();
                    assert_eq!(samples.len(), 1);
                    assert!(samples[0].get("cgroup_path").is_none());
                    assert!(samples[0].get("project_id").is_none());
                    assert!(samples[0]["io_write_bytes"].is_null());
                    json!({"inserted":1,"duplicates":0})
                }
                9 => {
                    assert!(line.starts_with(&format!("GET /api/agent/v1/jobs/{} ", server_offer.id)));
                    assert!(headers.contains(token.as_str()));
                    serde_json::to_value(&server_offer).unwrap()
                }
                10 => {
                    assert!(line.starts_with(&format!("POST /api/agent/v1/jobs/{}/claim ", server_offer.id)));
                    assert!(headers.contains(token.as_str()));
                    key.verify(
                        server_offer.proof_message().as_bytes(),
                        &hex::decode(data["signature"].as_str().unwrap()).unwrap(),
                    )
                    .unwrap();
                    json!({"dispatch_id":dispatch,"expires_in":120})
                }
                11 | 14 => {
                    assert!(line.starts_with(&format!("POST /api/agent/v1/jobs/{}/complete ", server_offer.id)));
                    assert!(headers.contains(token.as_str()));
                    assert_eq!(data["dispatch_id"], dispatch.to_string());
                    assert_eq!(data["receipt"]["state"], "succeeded");
                    assert!(
                        data["receipt"]["stdout"]
                            .as_str()
                            .unwrap()
                            .contains("verified HTTPS read")
                    );
                    if i == 11 {
                        reply(&mut s, "503 Service Unavailable", &json!({})).await;
                        continue;
                    }
                    json!({"state":"succeeded","duplicate":true})
                }
                12 | 13 => {
                    assert!(line.starts_with(&format!("GET /api/agent/v1/jobs/{} ", server_offer.id)));
                    let mut o = server_offer.clone();
                    o.state = "succeeded".into();
                    o.dispatch_id = Some(if i == 12 { Uuid::new_v4() } else { dispatch });
                    serde_json::to_value(o).unwrap()
                }
                _ => {
                    reply(&mut s, "403 Forbidden", &json!({})).await;
                    break;
                }
            };
            reply(&mut s, "200 OK", &response).await;
        }
    });
    let c = CredentialClient::new(&origin, (*tls).clone()).unwrap();
    assert!(matches!(c.begin(&store, other.id).await, Err(Error::Authentication)));
    let offer = c.begin(&store, p.id).await.unwrap();
    assert_eq!(offer.code.len(), 24);
    let b = c.claim(&store, p.id, &offer).await.unwrap();
    assert_eq!(b.device_id, device);
    assert_eq!(store.binding(p.id).unwrap(), Some(b));
    let a = c.refresh(&store, p.id).await.unwrap();
    let b = c.refresh(&store, p.id).await.unwrap();
    assert_ne!(a.token.as_str(), b.token.as_str());
    assert_eq!(b.principal.user_id, 42);
    assert_eq!(b.principal.generation, 2);
    let sample = roxi_agent::resources::Sample {
        scope: "own_cgroup_not_worker".into(),
        timestamp_unix_ms: 1,
        ..Default::default()
    };
    let observation = roxi_agent::connections::credentials::Observation::from_sample(Uuid::new_v4(), &sample).unwrap();
    let ack = c.submit_observations(&store, p.id, &b, &[observation]).await.unwrap();
    assert_eq!(ack.inserted, 1);
    let mut supervisor = ReadSupervisor::local_read(store).unwrap();
    let offer = c
        .read_offer(supervisor.store(), p.id, &b, expected_offer.id)
        .await
        .unwrap();
    supervisor.register(p.id, &b.principal, &offer, &root).unwrap();
    let started = std::time::Instant::now();
    let lease = c.claim_read(supervisor.store(), p.id, &b, &offer).await.unwrap();
    let scope = Scope {
        profile: p.id,
        project: offer.project_id,
    };
    let identity = offer.identity();
    let digest = offer.supervised_digest(dispatch);
    supervisor
        .submit(p.id, &b.principal, offer, lease, started)
        .await
        .unwrap();
    timeout(Duration::from_secs(8), async {
        while supervisor.counts() != (0, 0) {
            supervisor
                .pump(Admission {
                    disk_free: Some(1_000_000_000),
                    isolation_verified: true,
                    memory_available: Some(1_000_000_000),
                    min_memory_available: 1,
                })
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let receipt = wire(&supervisor.receipt(scope, identity, &digest).await.unwrap().unwrap()).unwrap();
    assert!(matches!(
        c.complete_read(supervisor.store(), p.id, &b, identity.id, dispatch, &receipt)
            .await,
        Err(Error::Transport)
    ));
    // A changed lease must not disclose a stored receipt or trigger a new claim.
    assert_eq!(supervisor.reconcile_http(p.id, &c, &b).await.unwrap().deferred, 1);
    // Exact receipt can be replayed after the execution owner closes and reopens.
    drop(supervisor);
    let mut supervisor = ReadSupervisor::local_read(Store::open(&tmp.path().join("agent")).unwrap()).unwrap();
    let report = supervisor.reconcile_http(p.id, &c, &b).await.unwrap();
    assert_eq!(report.reconciled, 1);
    assert_eq!(report.deferred, 0);
    assert_eq!(supervisor.reconcile_http(p.id, &c, &b).await.unwrap().reconciled, 0);
    assert!(matches!(
        c.refresh(supervisor.store(), p.id).await,
        Err(Error::Authentication)
    ));
    timeout(Duration::from_secs(8), server).await.unwrap().unwrap();
    let binding = std::fs::read_to_string(supervisor.store().profile_dir(p.id).join("server-binding.json")).unwrap();
    assert!(!binding.contains(a.token.as_str()) && !binding.contains(b.token.as_str()));
    drop(supervisor);
    // Actual daemon process startup fences a previously running job exactly once.
    let store = Store::open(&tmp.path().join("agent")).unwrap();
    let journal = roxi_agent::journal::Journal::open(&store.profile_dir(p.id), p.id)
        .await
        .unwrap();
    let inflight = roxi_agent::journal::JobIdentity {
        id: Uuid::new_v4(),
        ..identity
    };
    journal.accept_new(inflight, &"ab".repeat(32)).await.unwrap();
    journal.mark_running(inflight).await.unwrap();
    journal.close().await;
    drop(store);
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_roxi-agent"))
        .arg("daemon")
        .arg(tmp.path().join("agent"))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    use tokio::io::AsyncBufReadExt;
    let mut lines = tokio::io::BufReader::new(child.stdout.take().unwrap()).lines();
    let line = timeout(Duration::from_secs(8), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["event"], "monitor_sample");
    assert_eq!(unsafe { libc::kill(child.id().unwrap() as i32, libc::SIGTERM) }, 0);
    assert!(
        timeout(Duration::from_secs(8), child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
    let store = Store::open(&tmp.path().join("agent")).unwrap();
    let journal = roxi_agent::journal::Journal::open(&store.profile_dir(p.id), p.id)
        .await
        .unwrap();
    assert_eq!(journal.unknown_jobs().await.unwrap(), vec![inflight]);
    assert!(journal.unreconciled_receipts().await.unwrap().is_empty());
    assert_eq!(journal.recover_after_process_restart().await.unwrap(), 0);
}

#[tokio::test]
async fn browser_authorization_url_and_signed_poll_use_separate_proof() {
    let (acceptor, tls) = support::tls_fixture();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("https://localhost:{}", listener.local_addr().unwrap().port());
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("agent")).unwrap();
    let p = store.create(&origin, "Browser fixture").unwrap();
    let public = hex::decode(&p.public_key).unwrap();
    let install = store.installation_id().unwrap();
    let enrollment = Uuid::new_v4();
    let secret = "ef".repeat(32);
    let expected_secret = secret.clone();
    let server = tokio::spawn(async move {
        let key = UnparsedPublicKey::new(&ED25519, public.clone());
        for i in 0..3 {
            let (tcp, _) = listener.accept().await.unwrap();
            let mut stream = acceptor.accept(tcp).await.unwrap();
            let (line, _, data) = request(&mut stream).await;
            let body = if i == 0 {
                assert!(line.starts_with("POST /api/agent/v1/pairing/begin "));
                json!({"enrollment_id":enrollment,"code":"ab".repeat(12),"claim_secret":expected_secret,"fingerprint":hex::encode(ring::digest::digest(&ring::digest::SHA256,&public))})
            } else {
                assert!(line.starts_with("POST /api/agent/v1/pairing/status "));
                assert_eq!(data["enrollment_id"], enrollment.to_string());
                assert_eq!(data["claim_secret"], expected_secret);
                let proof = format!("roxi-profile-status-v1\n{enrollment}\n{install}\n{expected_secret}");
                let sig = hex::decode(data["signature"].as_str().unwrap()).unwrap();
                key.verify(proof.as_bytes(), &sig).unwrap();
                let claim = format!("roxi-profile-enrollment-v1\n{enrollment}\n{install}\n{expected_secret}");
                assert!(key.verify(claim.as_bytes(), &sig).is_err());
                json!({"state":if i==1 {"pending"} else {"approved"}})
            };
            reply(&mut stream, "200 OK", &body).await;
        }
    });
    let client = CredentialClient::new(&origin, (*tls).clone()).unwrap();
    let offer = client.begin(&store, p.id).await.unwrap();
    let link = client.authorization_url(&offer);
    assert!(link.starts_with(&format!("{origin}/connect#code=")));
    assert!(!link.contains(&secret));
    assert!(!link.contains(&enrollment.to_string()));
    assert!(!client.approved(&store, p.id, &offer).await.unwrap());
    assert!(client.approved(&store, p.id, &offer).await.unwrap());
    assert!(store.binding(p.id).unwrap().is_none());
    timeout(Duration::from_secs(8), server).await.unwrap().unwrap();
}
