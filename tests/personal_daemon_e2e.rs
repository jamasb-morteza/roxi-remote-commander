#![cfg(feature = "local-mcp-oauth")]

use app::{
    domains::{
        connections::{
            actions::issue_certificate,
            dto::issuance::IssueRequest,
            services::{gateway, issuer::NativeIssuer, issuer_http},
        },
        devices::dto::enrollment::{ApproveEnrollment, ClaimEnrollment},
        identity::actions::local_mcp,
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
use laravel::testing::prelude::*;
use roxi_agent::{daemon::run_personal_until, profiles::Store};
use serde_json::{Value, json};
use std::{os::unix::fs::PermissionsExt, path::PathBuf, process::Command, sync::Arc, time::Duration};
use tokio::{net::TcpListener, sync::oneshot};
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use uuid::Uuid;

const ORIGIN: &str = concat!("https", "://roxi-personal-e2e.example.invalid");
const RESOURCE: &str = concat!("https", "://roxi-personal-e2e.example.invalid/api/mcp/projects");
const REDIRECT: &str = concat!("http", "://127.0.0.1:49491/callback");
const PASSWORD: &str = "Strong-personal-e2e-password-42!";

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn personal_e2e_app() -> Application {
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

fn build_pki() -> (
    TempDir,
    Vec<u8>,
    Arc<NativeIssuer>,
    Vec<CertificateDer<'static>>,
    PrivateKeyDer<'static>,
) {
    let dir = std::env::temp_dir().join(format!("roxi-personal-pki-{}", Uuid::new_v4()));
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
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:prime256v1",
        "-nodes",
        "-keyout",
        "ca.key",
        "-out",
        "ca.pem",
        "-days",
        "30",
        "-subj",
        "/CN=Roxi Personal E2E CA",
        "-addext",
        "basicConstraints=critical,CA:TRUE",
        "-addext",
        "keyUsage=critical,keyCertSign,cRLSign",
    ]);
    run(&[
        "req",
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:prime256v1",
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
        "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature,keyEncipherment\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:localhost,IP:127.0.0.1\n",
    ).unwrap();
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
        "30",
        "-extfile",
        "server.ext",
    ]);
    run(&["x509", "-in", "ca.pem", "-outform", "DER", "-out", "ca.der"]);
    run(&["x509", "-in", "server.pem", "-outform", "DER", "-out", "server.der"]);
    run(&[
        "pkcs8", "-topk8", "-nocrypt", "-in", "ca.key", "-outform", "DER", "-out", "ca.pkcs8",
    ]);
    run(&[
        "pkcs8",
        "-topk8",
        "-nocrypt",
        "-in",
        "server.key",
        "-outform",
        "DER",
        "-out",
        "server.pkcs8",
    ]);

    let ca_der = std::fs::read(dir.join("ca.der")).unwrap();
    let ca_key = PrivatePkcs8KeyDer::from(std::fs::read(dir.join("ca.pkcs8")).unwrap());
    let issuer = Arc::new(
        NativeIssuer::new(ca_der.clone(), ca_key)
            .unwrap()
            .with_test_validity(3600)
            .unwrap(),
    );
    let server_chain = vec![CertificateDer::from(std::fs::read(dir.join("server.der")).unwrap())];
    let server_key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
        std::fs::read(dir.join("server.pkcs8")).unwrap(),
    ));
    (TempDir(dir), ca_der, issuer, server_chain, server_key)
}

#[laravel::test(app = personal_e2e_app)]
async fn personal_daemon_auto_executes_read_write_edit_and_owner_shell_over_mcp(
    app: Application,
) -> laravel::Result<()> {
    let user = laravel::model::create!(User::factory() { password: PASSWORD }).await?;
    let org = create_organization::execute(
        user.id,
        CreateOrganization {
            name: "Personal E2E org".into(),
        },
    )
    .await?;
    let project = create_project::execute(user.id, &org, "Personal E2E project").await?;
    let workspace = create_workspace::execute(user.id, &org, &project, "Repo").await?;

    let (_pki_dir, ca_der, issuer, server_chain, server_key) = build_pki();
    let issuer_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer_port = issuer_listener.local_addr().unwrap().port();
    let gw_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let gw_port = gw_listener.local_addr().unwrap().port();

    let issuer_origin = format!("https://localhost:{issuer_port}");
    let gw_origin = format!("https://localhost:{gw_port}");

    let roots = issuer.roots();
    let gw_chain = server_chain.clone();
    let gw_key = server_key.clone_key();
    let issuer_task = laravel::task::spawn({
        let issuer = issuer.clone();
        async move {
            if let Err(e) = issuer_http::serve(issuer_listener, issuer, server_chain, server_key).await {
                eprintln!("ISSUER_SERVE_ERR: {e}");
            }
        }
    });
    let gw_task = laravel::task::spawn(async move {
        if let Err(e) = gateway::serve_mtls_ops_pilot(gw_listener, roots, gw_chain, gw_key).await {
            eprintln!("GW_SERVE_ERR: {e}");
        }
    });

    let agent_dir = TempDir(std::env::temp_dir().join(format!("roxi-agent-e2e-{}", Uuid::new_v4())));
    let ws_dir = TempDir(std::env::temp_dir().join(format!("roxi-ws-e2e-{}", Uuid::new_v4())));
    std::fs::create_dir_all(&ws_dir.0).unwrap();
    std::fs::set_permissions(&ws_dir.0, std::fs::Permissions::from_mode(0o700)).unwrap();
    let canonical_ws = std::fs::canonicalize(&ws_dir.0).unwrap();

    let (profile_id, binding_id) = {
        let store = Store::open(&agent_dir.0).unwrap();
        let profile = store.create(&gw_origin, "personal-e2e").unwrap();
        store.set_trust_anchor(profile.id, &ca_der).unwrap();
        let install_id = store.installation_id().unwrap().to_string();

        let offer = begin_profile::execute(BeginProfile {
            installation_id: install_id.clone(),
            display_name: "Personal E2E runner".into(),
            public_key: profile.public_key.clone(),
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
        let proof = claim_profile::proof_message(&offer.enrollment_id, &install_id, &offer.claim_secret);
        let sig = store.sign(profile.id, proof.as_bytes()).unwrap();
        let claimed = claim_profile::execute(ClaimEnrollment {
            enrollment_id: offer.enrollment_id,
            claim_secret: offer.claim_secret,
            signature: sig,
        })
        .await?;
        let binding_struct = roxi_agent::profiles::ServerBinding {
            profile_id: Uuid::parse_str(&claimed.profile_id).unwrap(),
            device_id: Uuid::parse_str(&claimed.device_id).unwrap(),
            installation_id: Uuid::parse_str(&install_id).unwrap(),
        };
        let profile_dir = store.profile_dir(profile.id);
        let binding_path = profile_dir.join("server-binding.json");
        std::fs::write(&binding_path, serde_json::to_vec(&binding_struct).unwrap()).unwrap();
        std::fs::set_permissions(&binding_path, std::fs::Permissions::from_mode(0o600)).unwrap();

        let managed_cfg = roxi_agent::profiles::ManagedConfig {
            issuer_origin: issuer_origin.clone(),
            gateway_origin: Some(gw_origin.clone()),
            organization_id: Uuid::parse_str(&org).unwrap(),
        };
        let managed_path = profile_dir.join("managed-tls.json");
        std::fs::write(&managed_path, serde_json::to_vec(&managed_cfg).unwrap()).unwrap();
        std::fs::set_permissions(&managed_path, std::fs::Permissions::from_mode(0o600)).unwrap();

        let managed_req = store.prepare_managed(profile.id).unwrap();
        let issue_req = IssueRequest {
            request_id: managed_req.request_id.to_string(),
            organization_id: managed_req.organization_id.to_string(),
            device_id: managed_req.device_id.to_string(),
            previous_fingerprint: managed_req.previous_fingerprint.clone(),
            csr_hex: managed_req.csr_hex.clone(),
            signature: managed_req.signature.clone(),
        };
        issue_certificate::approve(user.id, &issue_req).await?;

        let binding_id = manage_binding::create(
            user.id,
            &org,
            &project,
            &workspace,
            &claimed.device_id,
            canonical_ws.to_str().unwrap(),
        )
        .await?;
        manage_machine::set(
            user.id,
            &org,
            &project,
            MachineContextInput {
                device_id: claimed.device_id.clone(),
                alias: "laptop".into(),
                machine_role: "development".into(),
                environment: "development".into(),
                description: None,
            },
        )
        .await?;

        store
            .set_owner_workspace_root(
                profile.id,
                Uuid::parse_str(&project).unwrap(),
                Uuid::parse_str(&workspace).unwrap(),
                Uuid::parse_str(&binding_id).unwrap(),
                &canonical_ws,
            )
            .unwrap();
        store
            .set_owner_policy_flags(profile.id, true, true, true, true)
            .unwrap();
        store.set_enabled(profile.id, true).unwrap();
        (profile.id, binding_id)
    };

    local_mcp::admit_full(user.id, &org).await?;
    let client_id = local_mcp::register_public_client("Personal E2E MCP", &[REDIRECT.into()]).await?;
    app::mcp::tools::read_pilot::register_oauth();

    let verifier = "e".repeat(64);
    let challenge = URL_SAFE_NO_PAD.encode(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()).as_ref());
    let mut auth_url = reqwest::Url::parse(&format!("{ORIGIN}/oauth/authorize")).unwrap();
    auth_url.query_pairs_mut().extend_pairs([
        ("client_id", client_id.as_str()),
        ("redirect_uri", REDIRECT),
        ("response_type", "code"),
        ("state", "e2e-state"),
        ("resource", RESOURCE),
        (
            "scope",
            "projects.read jobs.read jobs.submit jobs.cancel files.write process.request",
        ),
        ("code_challenge_method", "S256"),
        ("code_challenge", challenge.as_str()),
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
    let tok = app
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
    tok.assert_ok();
    let mcp_token = tok.json()["access_token"].as_str().unwrap().to_owned();

    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let daemon_dir = agent_dir.0.clone();
    let daemon_task = tokio::spawn(async move {
        let _ = run_personal_until(&daemon_dir, async {
            let _ = stop_rx.await;
        })
        .await;
    });

    for _ in 0..50 {
        if let Ok(reply) =
            roxi_agent::daemon::control::request(&agent_dir.0, &roxi_agent::daemon::control::Request::Status).await
        {
            if reply
                .profiles
                .iter()
                .any(|p| p.id == profile_id && p.state == Some(roxi_agent::connections::supervisor::State::Online))
            {
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }

    let mcp_call = async |name: &str, arguments: Value| -> Value {
        let r = app
            .post("/api/mcp/projects")
            .header("authorization", format!("Bearer {mcp_token}"))
            .header("accept", "application/json, text/event-stream")
            .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":arguments}}))
            .await;
        r.assert_ok();
        r.json()["result"]["structuredContent"].clone()
    };

    let wait_job = async |job_id: &str| -> Value {
        for _ in 0..60 {
            let res = mcp_call(
                "get_job_result",
                json!({"organization_id": org, "project_id": project, "job_id": job_id}),
            )
            .await;
            let state = res["status"]["state"].as_str().unwrap_or("");
            if matches!(state, "succeeded" | "failed" | "cancelled" | "unknown") {
                return res;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        panic!("job {job_id} did not finish in time");
    };

    // 1. write_file -> read_file -> edit_file
    manage_grant::set(user.id, &org, &project, &binding_id, &user.id.to_string(), "write").await?;

    let w_submit = mcp_call(
        "write_file",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "path": "hello.txt",
            "content": "hello roxi\nline two"
        }),
    )
    .await;
    let w_job = w_submit["intent"]["id"].as_str().expect("write job id").to_owned();
    let w_done = wait_job(&w_job).await;
    assert_eq!(w_done["status"]["state"], "succeeded", "write failed: {w_done}");
    assert_eq!(
        std::fs::read_to_string(canonical_ws.join("hello.txt")).unwrap(),
        "hello roxi\nline two"
    );

    let r_submit = mcp_call(
        "read_file",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "path": "hello.txt"
        }),
    )
    .await;
    let r_job = r_submit["intent"]["id"].as_str().expect("read job id").to_owned();
    let r_done = wait_job(&r_job).await;
    assert_eq!(r_done["status"]["state"], "succeeded", "read failed: {r_done}");
    let read_payload: Value = serde_json::from_str(r_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert_eq!(read_payload["content"], "hello roxi\nline two");
    let rev = read_payload["revision"].as_str().unwrap().to_owned();

    let e_submit = mcp_call(
        "edit_file",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "path": "hello.txt",
            "expected_revision": rev,
            "old_text": "roxi",
            "new_text": "personal-mvp"
        }),
    )
    .await;
    let e_job = e_submit["intent"]["id"].as_str().expect("edit job id").to_owned();
    let e_done = wait_job(&e_job).await;
    assert_eq!(e_done["status"]["state"], "succeeded", "edit failed: {e_done}");
    assert_eq!(
        std::fs::read_to_string(canonical_ws.join("hello.txt")).unwrap(),
        "hello personal-mvp\nline two"
    );

    // 2. owner_shell_v1 execution
    manage_grant::set(user.id, &org, &project, &binding_id, &user.id.to_string(), "execute").await?;

    let p_submit = mcp_call(
        "start_process",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "recipe": "owner_shell_v1",
            "cwd": ".",
            "runtime_ms": 10000,
            "output_limit_bytes": 4096,
            "shell_command": "cat hello.txt && printf 'stderr-ok\\n' >&2"
        }),
    )
    .await;
    let p_job = p_submit["intent"]["id"].as_str().expect("process job id").to_owned();
    let p_done = wait_job(&p_job).await;
    assert_eq!(p_done["status"]["state"], "succeeded", "shell failed: {p_done}");

    let out_page = mcp_call(
        "read_process_output",
        json!({"organization_id": org, "project_id": project, "job_id": p_job, "stream": "stdout"}),
    )
    .await;
    assert_eq!(out_page["data"], "hello personal-mvp\nline two");
    let err_page = mcp_call(
        "read_process_output",
        json!({"organization_id": org, "project_id": project, "job_id": p_job, "stream": "stderr"}),
    )
    .await;
    assert_eq!(err_page["data"], "stderr-ok\n");

    let _ = stop_tx.send(());
    let _ = tokio::time::timeout(Duration::from_secs(5), daemon_task).await;
    issuer_task.abort();
    gw_task.abort();
    Ok(())
}
