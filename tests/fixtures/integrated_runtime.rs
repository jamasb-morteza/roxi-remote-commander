// Disposable integration fixture: independent native service processes.
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::process::{Child, Command};
#[path = "isolated_network.rs"]
mod isolated_network;
fn ipc() -> bool {
    std::env::var("ROXI_QA_JOB_IPC").as_deref() == Ok("1")
}
fn network() -> bool {
    std::env::var("ROXI_QA_NETWORK").as_deref() == Ok("1")
}

pub fn enabled() -> bool {
    std::env::var("ROXI_QA_INTEGRATED").as_deref() == Ok("1")
}
fn root() -> PathBuf {
    PathBuf::from(std::env::var("ROXI_QA_INTEGRATED_ROOT").unwrap())
}
fn command(role: &str, args: &[&str]) -> Command {
    let dir = root().join(role);
    let mut cmd = Command::new(std::env::var("ROXI_QA_INTEGRATED_EXE").unwrap());
    cmd.env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("HOME", &dir)
        .env("LANG", "C.UTF-8")
        .env("ROXI_QA_RESTRICTED_RUNTIME", "1")
        .env("ROXI_QA_INTEGRATED", "1")
        .env("ROXI_QA_SERVICE_ROLE", role)
        .env("ROXI_QA_SERVICE_ROOT", &dir)
        .env("ROXI_QA_SERVICE_CREDENTIAL_FILE", dir.join("service.credentials"))
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::null())
        .kill_on_drop(true);
    cmd
}
const LISTENERS: [&str; 4] = ["roxi_qa_issuer", "roxi_qa_gateway", "roxi_qa_web", "roxi_qa_mcp"];
fn combined() -> bool {
    std::env::var("ROXI_QA_COMBINED").as_deref() == Ok("1")
}
fn ingress() -> bool {
    std::env::var("ROXI_QA_INGRESS").as_deref() == Ok("1")
}
async fn assert_ingress() {
    let c = client();
    for (path, status) in [
        ("/login", 200),
        ("/api/mcp/not-a-tool", 404),
        ("/__qa_wrong_backend_identity", 502),
    ] {
        let response = c.get(format!("https://127.0.0.1:55445{path}")).send().await.unwrap();
        assert_eq!(response.status().as_u16(), status, "ingress path {path}");
    }
    if network() {
        for port in [55449, 55446] {
            assert!(
                tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_err(),
                "private backend port exposed"
            );
        }
        // Probe through the fixture operator's Unix socket, not an exposed
        // host port. Verify correct server trust/name and no client identity.
        for (role, host) in [
            ("roxi_qa_web", "roxi-web.qa.invalid"),
            ("roxi_qa_mcp", "roxi-mcp.qa.invalid"),
        ] {
            let socket = root().join("links").join(role).join("in.sock");
            let ca = root().join("ingress/backend-ca.pem");
            let mut child = Command::new("openssl")
                .args([
                    "s_client",
                    "-quiet",
                    "-tls1_3",
                    "-verify_return_error",
                    "-verify_hostname",
                    host,
                    "-servername",
                    host,
                    "-CAfile",
                ])
                .arg(ca)
                .arg("-unix")
                .arg(socket)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            use tokio::io::AsyncWriteExt;
            child
                .stdin
                .take()
                .unwrap()
                .write_all(b"GET /login HTTP/1.1\r\nHost: 127.0.0.1:55445\r\nConnection: close\r\n\r\n")
                .await
                .unwrap();
            let out = tokio::time::timeout(Duration::from_secs(8), child.wait_with_output())
                .await
                .unwrap()
                .unwrap();
            assert!(!out.status.success());
            let err = String::from_utf8_lossy(&out.stderr);
            assert!(
                err.contains("certificate required"),
                "expected TLS client certificate alert: {err}"
            );
            assert!(out.stdout.is_empty());
        }
        println!(
            "PASS: no private host backend ports; correct TLS server identity without ingress client cert rejected"
        );
        return;
    }
    let ca = reqwest::Certificate::from_pem(&std::fs::read(root().join("ingress/backend-ca.pem")).unwrap()).unwrap();
    for (host, port, path) in [
        ("roxi-web.qa.invalid", 55449, "/login"),
        ("roxi-mcp.qa.invalid", 55446, "/api/mcp/projects"),
    ] {
        let client = reqwest::Client::builder()
            .no_proxy()
            .add_root_certificate(ca.clone())
            .resolve(host, std::net::SocketAddr::from(([127, 0, 0, 1], port)))
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        assert!(
            client
                .get(format!("https://{host}:{port}{path}"))
                .header("Host", "127.0.0.1:55445")
                .send()
                .await
                .is_err(),
            "private backend accepted a request without ingress client identity"
        );
    }
    println!(
        "PASS: Caddy route fencing, wrong backend TLS name rejected, direct backend without client certificate rejected"
    );
}
async fn containers(args: &[&str]) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("deploy/scripts/qa-integrated-containers.sh");
    let out = Command::new("bash")
        .arg(path)
        .args(args)
        .kill_on_drop(true)
        .output()
        .await
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "Combined fixture command {:?} failed: {} {}",
        args,
        stdout,
        String::from_utf8_lossy(&out.stderr)
    );
    stdout.into_owned()
}
pub async fn crash_authority() {
    assert!(ipc() && network() && combined());
    println!("{}", containers(&["authority-crash"]).await);
}
pub fn arm_authority_boundary(phase: &str, job: uuid::Uuid) {
    assert!(ipc() && network() && combined());
    match std::env::var("ROXI_QA_PROCESS_RECOVERY").as_deref() {
        Ok("mixed_ipc_ack") => assert!(matches!(
            phase,
            "go_uncommitted" | "go_committed" | "completion_committed"
        )),
        Ok("mixed_ipc_output") => assert!(matches!(
            phase,
            "stdout_uncommitted"
                | "stdout_committed"
                | "stderr_uncommitted"
                | "stderr_committed"
                | "recover_stderr_committed"
        )),
        Ok("mixed_ipc_executable") => assert!(matches!(
            phase,
            "executable_stdout_after_prefix_uncommitted" | "recover_stdout_committed" | "stderr_committed"
        )),
        Ok("mixed_ipc_files") => assert!(matches!(
            phase,
            "read_claim_uncommitted"
                | "read_claim_committed"
                | "read_completion_uncommitted"
                | "read_completion_committed"
                | "mutation_claim_uncommitted"
                | "mutation_claim_committed"
                | "mutation_authorize_uncommitted"
                | "mutation_authorize_committed"
                | "mutation_completion_uncommitted"
                | "mutation_completion_committed"
        )),
        _ => panic!("unsupported IPC fault fixture"),
    }
    let dir = root().join("links/authority");
    assert!(!dir.join("fault-hit").exists());
    use std::{io::Write, os::unix::fs::OpenOptionsExt};
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o644)
        .open(dir.join("fault-arm"))
        .unwrap();
    // The test harness has umask 077; permit the isolated Authority UID to read.
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(std::fs::Permissions::from_mode(0o644)).unwrap();
    write!(file, "{phase}:{job}").unwrap();
}
pub async fn wait_authority_boundary(phase: &str, job: uuid::Uuid) {
    let dir = root().join("links/authority");
    let marker = dir.join("fault-hit");
    tokio::time::timeout(Duration::from_secs(10), async {
        while !marker.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("Authority reached the exact fault boundary");
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), format!("{phase}:{job}"));
    assert!(!dir.join("fault-arm").exists());
}
pub async fn crash_authority_boundary(phase: &str, job: uuid::Uuid) {
    wait_authority_boundary(phase, job).await;
    println!("{}", containers(&["authority-boundary-crash"]).await);
    std::fs::remove_file(root().join("links/authority/fault-hit")).unwrap();
}
// The QA operator alone owns the persistent admission fence. Never
// stop a runtime until admission is closed and all claims have settled.
pub async fn switch_drained_release(role: &str, release: &str) -> laravel::Result<bool> {
    assert!(ipc() && network() && combined());
    assert_eq!(
        std::env::var("ROXI_QA_PROCESS_RECOVERY").as_deref(),
        Ok("mixed_ipc_drain")
    );
    let out = Command::new("bash")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("deploy/scripts/qa-integrated-containers.sh"))
        .args(["switch-release", role, release])
        .kill_on_drop(true)
        .output()
        .await
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    println!("{stdout}");
    if out.status.code() == Some(75) {
        assert!(stdout.contains("QA release switch refused"));
        return Ok(false);
    }
    assert!(
        out.status.success(),
        "Release switch failed: {stdout} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    Ok(true)
}
pub async fn restart_authority() {
    assert!(ipc() && network() && combined());
    println!(
        "{}",
        containers(&["start", "roxi_operational_transport", "serve-job-authority"]).await
    );
}
pub struct Services(Vec<(String, Child)>, Option<isolated_network::NetworkRelays>);
impl Services {
    pub async fn start(pki: &Path) -> Self {
        let mut services = Self(Vec::new(), None);
        for role in LISTENERS {
            let dir = root().join(role);
            for (source, target) in [
                ("server.der", "cert.der"),
                ("server.der.key", "key.der"),
                ("ca.der", "root.der"),
            ] {
                std::fs::copy(pki.join(source), dir.join(target)).unwrap();
            }
            if role == "roxi_qa_issuer" {
                let online = dir.join("online");
                std::fs::create_dir_all(&online).unwrap();
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&online, std::fs::Permissions::from_mode(0o700)).unwrap();
                for name in ["root.der", "issuer.der", "issuer.pkcs8"] {
                    std::fs::copy(pki.join("online").join(name), online.join(name)).unwrap();
                }
            }
        }
        std::fs::copy(pki.join("ca.pem"), root().join("client-ca.pem")).unwrap();
        if combined() {
            if ingress() {
                let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("deploy/scripts/qa-ingress-pki.sh");
                let out = Command::new("bash").arg(script).arg(pki).output().await.unwrap();
                assert!(
                    out.status.success(),
                    "Fixture PKI failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
            }
            if network() {
                services.1 = Some(isolated_network::NetworkRelays::start(&root()).await);
            }
            println!("{}", containers(&["prepare"]).await);
            if ipc() {
                println!(
                    "{}",
                    containers(&["start", "roxi_operational_transport", "serve-job-authority"]).await
                );
            }
            for role in LISTENERS {
                let arg = if role == "roxi_qa_issuer" || role == "roxi_qa_gateway" {
                    "serve-transport"
                } else {
                    "serve-private"
                };
                println!("{}", containers(&["start", role, arg]).await);
            }
            println!(
                "{}",
                containers(&[
                    "start",
                    "roxi_qa_worker",
                    "queue:work",
                    "database",
                    "--queue",
                    "diagnostics",
                    "--sleep",
                    "1",
                    "--concurrency",
                    "1"
                ])
                .await
            );
            println!("{}", containers(&["start", "roxi_qa_scheduler", "schedule:work"]).await);
            println!("{}", containers(&["assert"]).await);
            if ingress() {
                println!("{}", containers(&["ingress-start"]).await);
                if network() {
                    println!("{}", containers(&["network-assert"]).await);
                }
                assert_ingress().await;
            }
            return services;
        }
        for role in LISTENERS {
            let dir = root().join(role);
            let log = dir.join("service.log");
            let f = std::fs::File::create(&log).unwrap();
            let arg = if role == "roxi_qa_issuer" || role == "roxi_qa_gateway" {
                "serve-transport"
            } else {
                "serve-private"
            };
            let child = command(role, &[arg])
                .stdout(f.try_clone().unwrap())
                .stderr(f)
                .spawn()
                .unwrap();
            services.0.push((role.into(), child));
            let child = &mut services.0.last_mut().unwrap().1;
            tokio::time::timeout(Duration::from_secs(12), async {
                loop {
                    let logs = std::fs::read_to_string(&log).unwrap_or_default();
                    assert!(child.try_wait().unwrap().is_none(), "QA service exited: {role}: {logs}");
                    if logs.contains("QA SERVICE READY") {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(30)).await;
                }
            })
            .await
            .unwrap();
            println!("Independent service ready: {role} PID {}", child.id().unwrap());
        }
        services
    }
    pub async fn stop(mut self) {
        if combined() {
            if ingress() {
                println!("{}", containers(&["ingress-stop"]).await);
            }
            for role in [
                "roxi_qa_worker",
                "roxi_qa_scheduler",
                "roxi_qa_mcp",
                "roxi_qa_web",
                "roxi_qa_gateway",
                "roxi_qa_issuer",
            ] {
                println!("{}", containers(&["stop", role]).await);
            }
            if ipc() {
                println!("{}", containers(&["stop", "roxi_operational_transport"]).await);
            }
            if let Some(relays) = self.1.take() {
                relays.stop().await;
            }
            return;
        }
        for (role, mut child) in self.0.drain(..) {
            child.kill().await.unwrap();
            child.wait().await.unwrap();
            println!("Independent service stopped: {role}");
        }
    }
}
pub async fn cli(role: &str, args: &[&str]) {
    if combined() {
        if role == "roxi_qa_worker" {
            // The already-running real worker owns the queue. Do not start a
            // competing consumer just to satisfy the CLI probe.
            tokio::time::timeout(Duration::from_secs(20), async {
                loop {
                    let logs = containers(&["logs", role]).await;
                    if logs.contains("ROXI_NATIVE_QUEUE_PROBE_COMPLETED") {
                        println!("PASS: concurrent native Worker completed probe");
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            })
            .await
            .unwrap();
        } else {
            let mut command = vec!["exec", role];
            command.extend_from_slice(args);
            println!("{}", containers(&command).await);
        }
        return;
    }
    let out = command(role, args).output().await.unwrap();
    assert!(
        out.status.success(),
        "QA CLI failed: {role}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    println!("{} {}", role, String::from_utf8_lossy(&out.stdout));
}
fn client() -> reqwest::Client {
    let ca = reqwest::Certificate::from_pem(&std::fs::read(root().join("client-ca.pem")).unwrap()).unwrap();
    reqwest::Client::builder()
        .no_proxy()
        .add_root_certificate(ca)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap()
}
pub async fn rpc(token: &str, name: &str, arguments: serde_json::Value) -> serde_json::Value {
    let response=client().post(if ingress() {"https://127.0.0.1:55445/api/mcp/projects"} else {"https://127.0.0.1:55446/api/mcp/projects"})
        .header("Host","127.0.0.1:55445").header("Accept","application/json")
        .bearer_auth(token).json(&serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}}))
        .send().await.unwrap();
    assert_eq!(response.status(), 200);
    response.json().await.unwrap()
}

pub async fn certificate_management(email: &str, action: serde_json::Value) {
    use std::os::unix::fs::DirBuilderExt;
    let dir = root().join(format!("certificate-client-{}", hex::encode(email.as_bytes())));
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)
        .unwrap();
    std::fs::copy(root().join("client-ca.pem"), dir.join("cert.pem")).unwrap();
    let mut fixture = action;
    fixture["email"] = serde_json::json!(email);
    fixture["password"] = serde_json::json!("password");
    std::fs::write(dir.join("fixture.json"), serde_json::to_vec(&fixture).unwrap()).unwrap();
    let output = Command::new("python3")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/restricted-application-client.py"))
        .arg(&dir)
        .arg("--certificate-management")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output()
        .await
        .unwrap();
    std::fs::remove_file(dir.join("fixture.json")).unwrap();
    assert!(
        output.status.success(),
        "Certificate management fixture: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    println!("{}", String::from_utf8_lossy(&output.stdout));
}
pub async fn revoke_fixture_token(token: &str, client_id: &str) {
    let body = form_urlencoded::Serializer::new(String::new())
        .append_pair("client_id", client_id)
        .append_pair("token", token)
        .finish();
    let response = client()
        .post("https://127.0.0.1:55445/oauth/revoke")
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(body)
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 200);
}
pub async fn authorize_fixture(email: &str, client_id: &str) -> String {
    let dir = root().join("oauth-client");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(root().join("client-ca.pem"), dir.join("cert.pem")).unwrap();
    std::fs::write(
        dir.join("fixture.json"),
        serde_json::to_vec(&serde_json::json!({
            "email": email, "password": "password", "client": client_id
        }))
        .unwrap(),
    )
    .unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/restricted-application-client.py");
    let output = Command::new("python3")
        .arg(script)
        .arg(&dir)
        .arg("--process-token-only")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .output()
        .await
        .unwrap();
    std::fs::remove_file(dir.join("fixture.json")).unwrap();
    assert!(
        output.status.success(),
        "Independent OAuth fixture failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let token = String::from_utf8(output.stdout).unwrap();
    assert!(token.starts_with("roximcp_"));
    println!("PASS: real HTTPS Web login, consent and PKCE for process scope");
    token
}
