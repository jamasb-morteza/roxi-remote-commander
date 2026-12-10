use roxi_agent::{
    connections::tls::profile_tls,
    profiles::{CsrRequest, Store},
};
use std::{fs, os::unix::fs::PermissionsExt, path::Path, process::Command};
fn run(dir: &Path, args: &[&str]) {
    let result = Command::new("openssl").current_dir(dir).args(args).output().unwrap();
    assert!(
        result.status.success(),
        "fixture openssl failure: {}",
        String::from_utf8_lossy(&result.stderr)
    );
}
fn ca(dir: &Path, name: &str) {
    run(
        dir,
        &[
            "req",
            "-x509",
            "-newkey",
            "ec",
            "-pkeyopt",
            "ec_paramgen_curve:prime256v1",
            "-nodes",
            "-keyout",
            &format!("{name}.key"),
            "-out",
            &format!("{name}.pem"),
            "-days",
            "2",
            "-subj",
            "/CN=Roxi fixture",
            "-addext",
            "basicConstraints=critical,CA:TRUE",
            "-addext",
            "keyUsage=critical,keyCertSign,cRLSign",
        ],
    );
    run(
        dir,
        &[
            "x509",
            "-in",
            &format!("{name}.pem"),
            "-outform",
            "DER",
            "-out",
            &format!("{name}.der"),
        ],
    );
}
fn issue(dir: &Path, request: &CsrRequest, issuer: &str, tag: &str, usage: &str, days: &str) -> Vec<u8> {
    let csr = format!("{tag}.csr");
    let ext = format!("{tag}.cnf");
    let cert = format!("{tag}.der");
    fs::write(dir.join(&csr), hex::decode(&request.csr_hex).unwrap()).unwrap();
    run(dir, &["req", "-inform", "DER", "-in", &csr, "-verify", "-noout"]);
    fs::write(
        dir.join(&ext),
        format!("basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage={usage}\n"),
    )
    .unwrap();
    run(
        dir,
        &[
            "x509",
            "-req",
            "-inform",
            "DER",
            "-in",
            &csr,
            "-CA",
            &format!("{issuer}.pem"),
            "-CAkey",
            &format!("{issuer}.key"),
            "-CAcreateserial",
            "-days",
            days,
            "-extfile",
            &ext,
            "-outform",
            "DER",
            "-out",
            &cert,
        ],
    );
    fs::read(dir.join(cert)).unwrap()
}

// OpenSSL 4 rejects `-days 0`. Use explicit historical validity dates instead,
// which keeps the expired-certificate fixture deterministic across OpenSSL versions.
fn issue_expired(dir: &Path, request: &CsrRequest, issuer: &str, tag: &str, usage: &str) -> Vec<u8> {
    let csr = format!("{tag}.csr");
    let csr_pem = format!("{tag}.csr.pem");
    let config = format!("{tag}.ca.cnf");
    let index = format!("{tag}.index");
    let serial = format!("{tag}.serial");
    let pem = format!("{tag}.pem");
    let cert = format!("{tag}.der");

    fs::write(dir.join(&csr), hex::decode(&request.csr_hex).unwrap()).unwrap();
    run(dir, &["req", "-inform", "DER", "-in", &csr, "-verify", "-noout"]);
    run(dir, &["req", "-inform", "DER", "-in", &csr, "-out", &csr_pem]);
    fs::write(dir.join(&index), b"").unwrap();
    fs::write(dir.join(&serial), b"01\n").unwrap();
    fs::write(
        dir.join(&config),
        format!(
            "[ ca ]\ndefault_ca = CA_default\n[ CA_default ]\ndir = .\ndatabase = $dir/{index}\nnew_certs_dir = $dir\ncertificate = $dir/{issuer}.pem\nprivate_key = $dir/{issuer}.key\nserial = $dir/{serial}\ndefault_md = sha256\npolicy = policy_any\nunique_subject = no\n[ policy_any ]\ncommonName = optional\n[ leaf_ext ]\nbasicConstraints = critical,CA:FALSE\nkeyUsage = critical,digitalSignature\nextendedKeyUsage = {usage}\n"
        ),
    )
    .unwrap();

    run(
        dir,
        &[
            "ca",
            "-batch",
            "-config",
            &config,
            "-in",
            &csr_pem,
            "-out",
            &pem,
            "-startdate",
            "20000101000000Z",
            "-enddate",
            "20000102000000Z",
            "-extensions",
            "leaf_ext",
        ],
    );
    run(dir, &["x509", "-in", &pem, "-outform", "DER", "-out", &cert]);
    fs::read(dir.join(cert)).unwrap()
}

#[test]
fn csr_import_rotation_and_key_isolation() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    ca(d, "ca");
    ca(d, "other");
    let s = Store::open(&d.join("state")).unwrap();
    let a = s.create("https://server.example.test", "A").unwrap();
    let b = s.create("https://server.example.test", "B").unwrap();
    for p in [&a, &b] {
        s.set_trust_anchor(p.id, &fs::read(d.join("ca.der")).unwrap()).unwrap();
    }
    let first = s.create_tls_csr(a.id).unwrap();
    let second = s.create_tls_csr(a.id).unwrap();
    let other = s.create_tls_csr(b.id).unwrap();
    assert_ne!(first.csr_hex, second.csr_hex);
    assert_ne!(first.csr_hex, other.csr_hex);
    let key = s
        .profile_dir(a.id)
        .join("tls")
        .join(first.generation.to_string())
        .join("key.pkcs8");
    assert_eq!(fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(
        fs::metadata(key.parent().unwrap()).unwrap().permissions().mode() & 0o777,
        0o700
    );
    let leaf = issue(d, &first, "ca", "first", "clientAuth", "1");
    let next = issue(d, &second, "ca", "second", "clientAuth", "1");
    let wrong_ca = issue(d, &second, "other", "badca", "clientAuth", "1");
    let wrong_eku = issue(d, &second, "ca", "badeku", "serverAuth", "1");
    let expired = issue_expired(d, &second, "ca", "expired", "clientAuth");
    assert!(s.import_tls_certificate(a.id, second.generation, &expired).is_err());
    assert!(s.import_tls_certificate(a.id, second.generation, &wrong_ca).is_err());
    assert!(s.import_tls_certificate(a.id, second.generation, &wrong_eku).is_err());
    assert!(s.import_tls_certificate(a.id, second.generation, &leaf).is_err());
    assert!(s.import_tls_certificate(b.id, other.generation, &leaf).is_err());
    assert!(s.import_tls_certificate(b.id, first.generation, &leaf).is_err());
    assert!(s.import_tls_certificate(a.id, first.generation, b"invalid").is_err());
    let f = s.import_tls_certificate(a.id, first.generation, &leaf).unwrap();
    assert!(s.tls_status(a.id).unwrap().is_none());
    assert!(
        s.activate_tls_certificate(a.id, first.generation, &"0".repeat(64))
            .is_err()
    );
    s.activate_tls_certificate(a.id, first.generation, &f.fingerprint)
        .unwrap();
    let _ = profile_tls(&s, a.id).unwrap();
    let n = s.import_tls_certificate(a.id, second.generation, &next).unwrap();
    assert_eq!(s.tls_status(a.id).unwrap().unwrap().fingerprint, f.fingerprint);
    assert!(s.tls_status(b.id).unwrap().is_none());
    s.activate_tls_certificate(a.id, second.generation, &n.fingerprint)
        .unwrap();
    assert_eq!(s.tls_status(a.id).unwrap().unwrap().fingerprint, n.fingerprint);
    assert!(s.import_tls_certificate(a.id, second.generation, &leaf).is_err());
    assert!(s.discard_tls_generation(a.id, second.generation).is_err());
    assert!(s.discard_tls_generation(b.id, first.generation).is_err());
    s.discard_tls_generation(a.id, first.generation).unwrap();
    assert!(
        !s.profile_dir(a.id)
            .join("tls")
            .join(first.generation.to_string())
            .exists()
    );
    assert_eq!(s.tls_status(a.id).unwrap().unwrap().fingerprint, n.fingerprint);
    drop(s);
    let s = Store::open(&d.join("state")).unwrap();
    assert_eq!(s.tls_status(a.id).unwrap().unwrap().fingerprint, n.fingerprint);
    let key = s
        .profile_dir(a.id)
        .join("tls")
        .join(second.generation.to_string())
        .join("key.pkcs8");
    fs::set_permissions(&key, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(profile_tls(&s, a.id).is_err());
    assert!(s.tls_status(a.id).is_err());
    assert!(profile_tls(&s, b.id).is_ok());
}

#[tokio::test]
async fn local_certificate_control_works_without_restarting_daemon() {
    use roxi_agent::daemon::{
        certificates::{CertificateRequest, local_request},
        control,
    };
    use std::process::Stdio;
    use tokio::{
        io::{AsyncBufReadExt, BufReader},
        process::Command as AsyncCommand,
        time::{Duration, timeout},
    };
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    ca(dir, "ca");
    let root = dir.join("state");
    let store = Store::open(&root).unwrap();
    let a = store.create("https://server.example.test", "A").unwrap();
    let b = store.create("https://server.example.test", "B").unwrap();
    for p in [&a, &b] {
        store
            .set_trust_anchor(p.id, &fs::read(dir.join("ca.der")).unwrap())
            .unwrap();
    }
    drop(store);
    let mut child = AsyncCommand::new(env!("CARGO_BIN_EXE_roxi-agent"))
        .arg("daemon")
        .arg(&root)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let pid = child.id().unwrap();
    let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
    timeout(Duration::from_secs(8), lines.next_line())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    assert!(Store::open(&root).is_err());
    let req = local_request(&root, CertificateRequest::Csr { profile_id: a.id })
        .await
        .unwrap();
    let request = CsrRequest {
        generation: uuid::Uuid::parse_str(req["generation"].as_str().unwrap()).unwrap(),
        csr_hex: req["csr_hex"].as_str().unwrap().into(),
    };
    let cert = issue(dir, &request, "ca", "live", "clientAuth", "1");
    assert!(
        local_request(
            &root,
            CertificateRequest::Import {
                profile_id: b.id,
                generation: request.generation,
                certificate_hex: hex::encode(&cert)
            }
        )
        .await
        .is_err()
    );
    let staged = local_request(
        &root,
        CertificateRequest::Import {
            profile_id: a.id,
            generation: request.generation,
            certificate_hex: hex::encode(&cert),
        },
    )
    .await
    .unwrap();
    assert!(
        local_request(&root, CertificateRequest::Status { profile_id: a.id })
            .await
            .unwrap()
            .is_null()
    );
    assert!(
        local_request(
            &root,
            CertificateRequest::Activate {
                profile_id: a.id,
                generation: request.generation,
                fingerprint: "0".repeat(64)
            }
        )
        .await
        .is_err()
    );
    let fingerprint = staged["fingerprint"].as_str().unwrap().to_string();
    local_request(
        &root,
        CertificateRequest::Activate {
            profile_id: a.id,
            generation: request.generation,
            fingerprint: fingerprint.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(
        local_request(&root, CertificateRequest::Status { profile_id: a.id })
            .await
            .unwrap()["fingerprint"],
        fingerprint
    );
    assert!(
        local_request(&root, CertificateRequest::Status { profile_id: b.id })
            .await
            .unwrap()
            .is_null()
    );
    assert!(
        local_request(
            &root,
            CertificateRequest::Discard {
                profile_id: a.id,
                generation: request.generation
            }
        )
        .await
        .is_err()
    );
    let status = control::request(&root, &control::Request::Status).await.unwrap();
    assert!(status.ok);
    assert_eq!(status.profiles.len(), 2);
    assert!(status.profiles.iter().all(|p| !p.enabled));
    assert_eq!(child.id(), Some(pid));
    assert!(child.try_wait().unwrap().is_none());
    assert_eq!(unsafe { libc::kill(pid as i32, libc::SIGTERM) }, 0);
    assert!(
        timeout(Duration::from_secs(8), child.wait())
            .await
            .unwrap()
            .unwrap()
            .success()
    );
    let store = Store::open(&root).unwrap();
    assert_eq!(store.tls_status(a.id).unwrap().unwrap().fingerprint, fingerprint);
}
