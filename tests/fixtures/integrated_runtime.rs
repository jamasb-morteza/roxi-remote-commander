// Disposable integration fixture: independent native service processes.
use std::{
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::process::{Child, Command};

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
pub struct Services(Vec<(String, Child)>);
impl Services {
    pub async fn start(pki: &Path) -> Self {
        let mut services = Self(Vec::new());
        for role in ["roxi_qa_issuer", "roxi_qa_gateway", "roxi_qa_web", "roxi_qa_mcp"] {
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
        std::fs::copy(pki.join("ca.pem"), root().join("client-ca.pem")).unwrap();
        services
    }
    pub async fn stop(mut self) {
        for (role, mut child) in self.0.drain(..) {
            child.kill().await.unwrap();
            child.wait().await.unwrap();
            println!("Independent service stopped: {role}");
        }
    }
}
pub async fn cli(role: &str, args: &[&str]) {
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
    let response=client().post("https://127.0.0.1:55446/api/mcp/projects")
        .header("Host","127.0.0.1:55445").header("Accept","application/json")
        .bearer_auth(token).json(&serde_json::json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}}))
        .send().await.unwrap();
    assert_eq!(response.status(), 200);
    response.json().await.unwrap()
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
