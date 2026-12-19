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

    // 1b. read_file (offset/length/tail), read_multiple_files, get_file_info, list_directory (depth), edit_file (expected_replacements)
    std::fs::create_dir_all(canonical_ws.join("nested/sub")).unwrap();
    std::fs::set_permissions(canonical_ws.join("nested"), std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(canonical_ws.join("nested/sub"), std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(
        canonical_ws.join("nested/sub/notes.txt"),
        "tag a\ntag b\nline 3\nline 4\nline 5",
    )
    .unwrap();
    std::fs::set_permissions(
        canonical_ws.join("nested/sub/notes.txt"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();

    let tail_submit = mcp_call(
        "read_file",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "path": "nested/sub/notes.txt",
            "offset": -2
        }),
    )
    .await;
    let tail_done = wait_job(tail_submit["intent"]["id"].as_str().expect("tail job id")).await;
    assert_eq!(
        tail_done["status"]["state"], "succeeded",
        "tail read failed: {tail_done}"
    );
    let tail_payload: Value = serde_json::from_str(tail_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert_eq!(tail_payload["content"], "line 4\nline 5");
    assert_eq!(tail_payload["total_lines"], 5);
    assert_eq!(tail_payload["start_line"], 3);
    let notes_rev = tail_payload["revision"].as_str().unwrap().to_owned();

    let multi_submit = mcp_call(
        "read_multiple_files",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "paths": ["hello.txt", "does-not-exist.txt", "nested/sub/notes.txt"]
        }),
    )
    .await;
    let multi_done = wait_job(multi_submit["intent"]["id"].as_str().expect("multi job id")).await;
    assert_eq!(
        multi_done["status"]["state"], "succeeded",
        "read_multiple_files failed: {multi_done}"
    );
    let multi_payload: Value = serde_json::from_str(multi_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert_eq!(multi_payload["files"][0]["ok"], true);
    assert_eq!(multi_payload["files"][0]["content"], "hello personal-mvp\nline two");
    assert_eq!(multi_payload["files"][1]["ok"], false);
    assert_eq!(multi_payload["files"][1]["error"], "not_found");
    assert_eq!(multi_payload["files"][2]["ok"], true);

    let info_submit = mcp_call(
        "get_file_info",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "path": "nested/sub/notes.txt"
        }),
    )
    .await;
    let info_done = wait_job(info_submit["intent"]["id"].as_str().expect("info job id")).await;
    assert_eq!(
        info_done["status"]["state"], "succeeded",
        "get_file_info failed: {info_done}"
    );
    let info_payload: Value = serde_json::from_str(info_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert_eq!(info_payload["kind"], "file");
    assert_eq!(info_payload["is_utf8_text"], true);
    assert_eq!(info_payload["line_count"], 5);
    assert_eq!(info_payload["revision"], notes_rev);

    let list_submit = mcp_call(
        "list_directory",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "path": ".",
            "depth": 3
        }),
    )
    .await;
    let list_done = wait_job(list_submit["intent"]["id"].as_str().expect("list job id")).await;
    assert_eq!(
        list_done["status"]["state"], "succeeded",
        "list_directory depth failed: {list_done}"
    );
    let list_payload: Value = serde_json::from_str(list_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    let entry_names: Vec<&str> = list_payload["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["name"].as_str())
        .collect();
    assert!(
        entry_names.contains(&"nested/sub/notes.txt"),
        "missing nested file in {entry_names:?}"
    );

    let multi_edit_submit = mcp_call(
        "edit_file",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "path": "nested/sub/notes.txt",
            "expected_revision": notes_rev,
            "old_text": "tag",
            "new_text": "label",
            "expected_replacements": 2
        }),
    )
    .await;
    let multi_edit_done = wait_job(multi_edit_submit["intent"]["id"].as_str().expect("multi edit job id")).await;
    assert_eq!(
        multi_edit_done["status"]["state"], "succeeded",
        "multi edit failed: {multi_edit_done}"
    );
    assert_eq!(
        std::fs::read_to_string(canonical_ws.join("nested/sub/notes.txt")).unwrap(),
        "label a\nlabel b\nline 3\nline 4\nline 5"
    );

    // 1c. create_directory (recursive), write_file (append), start_search (recursive files & content with pagination)
    let mkdir_submit = mcp_call(
        "create_directory",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "path": "pkg/deep/logs",
            "recursive": true
        }),
    )
    .await;
    let mkdir_done = wait_job(mkdir_submit["intent"]["id"].as_str().expect("mkdir job id")).await;
    assert_eq!(
        mkdir_done["status"]["state"], "succeeded",
        "recursive mkdir failed: {mkdir_done}"
    );
    assert!(canonical_ws.join("pkg/deep/logs").is_dir());

    let chunk1_submit = mcp_call(
        "write_file",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "path": "pkg/deep/logs/app.log",
            "content": "Event Alpha\nline 2"
        }),
    )
    .await;
    let chunk1_done = wait_job(chunk1_submit["intent"]["id"].as_str().expect("chunk1 job id")).await;
    assert_eq!(chunk1_done["status"]["state"], "succeeded");
    let chunk1_meta: Value = serde_json::from_str(chunk1_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    let chunk1_rev = chunk1_meta["revision"].as_str().unwrap().to_owned();

    let chunk2_submit = mcp_call(
        "write_file",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "path": "pkg/deep/logs/app.log",
            "expected_revision": chunk1_rev,
            "content": "|cont\nevent ALPHA 2",
            "mode": "append"
        }),
    )
    .await;
    let chunk2_done = wait_job(chunk2_submit["intent"]["id"].as_str().expect("chunk2 job id")).await;
    assert_eq!(
        chunk2_done["status"]["state"], "succeeded",
        "append failed: {chunk2_done}"
    );
    assert_eq!(
        std::fs::read_to_string(canonical_ws.join("pkg/deep/logs/app.log")).unwrap(),
        "Event Alpha\nline 2|cont\nevent ALPHA 2"
    );

    let search_files_submit = mcp_call(
        "start_search",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "paths": ["."],
            "query": "*.log",
            "search_type": "files"
        }),
    )
    .await;
    let search_files_done = wait_job(search_files_submit["intent"]["id"].as_str().expect("search files id")).await;
    assert_eq!(search_files_done["status"]["state"], "succeeded");
    let search_files_payload: Value =
        serde_json::from_str(search_files_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert_eq!(search_files_payload["hits"][0]["path"], "pkg/deep/logs/app.log");

    let search_content_submit = mcp_call(
        "start_search",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "paths": ["."],
            "query": "alpha",
            "search_type": "content",
            "ignore_case": true,
            "file_pattern": "*.log",
            "max_results": 1,
            "offset": 1
        }),
    )
    .await;
    let search_content_done = wait_job(
        search_content_submit["intent"]["id"]
            .as_str()
            .expect("search content id"),
    )
    .await;
    assert_eq!(search_content_done["status"]["state"], "succeeded");
    let search_content_payload: Value =
        serde_json::from_str(search_content_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert_eq!(search_content_payload["hits"].as_array().unwrap().len(), 1);
    assert_eq!(search_content_payload["hits"][0]["line"], 3);
    assert_eq!(search_content_payload["has_more"], false);

    // 1d. get_repo_brief + apply_batch_edits
    std::fs::create_dir_all(canonical_ws.join("mini_crate/src")).unwrap();
    std::fs::set_permissions(canonical_ws.join("mini_crate"), std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::set_permissions(
        canonical_ws.join("mini_crate/src"),
        std::fs::Permissions::from_mode(0o700),
    )
    .unwrap();
    std::fs::write(
        canonical_ws.join("mini_crate/Cargo.toml"),
        "[package]\nname = \"mini_crate\"\nversion = \"0.1.0\"\nedition = \"2021\"\n",
    )
    .unwrap();
    std::fs::set_permissions(
        canonical_ws.join("mini_crate/Cargo.toml"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    std::fs::write(
        canonical_ws.join("mini_crate/src/lib.rs"),
        "pub fn answer() -> u32 { \"wrong\" }\n",
    )
    .unwrap();
    std::fs::set_permissions(
        canonical_ws.join("mini_crate/src/lib.rs"),
        std::fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    std::fs::write(canonical_ws.join("mini_crate/README.md"), "# Mini Crate\nTest crate.\n").unwrap();

    let brief_submit = mcp_call(
        "get_repo_brief",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "path": "mini_crate",
            "max_depth": 2
        }),
    )
    .await;
    let brief_done = wait_job(brief_submit["intent"]["id"].as_str().expect("brief job id")).await;
    assert_eq!(
        brief_done["status"]["state"], "succeeded",
        "repo brief failed: {brief_done}"
    );
    let brief_payload: Value = serde_json::from_str(brief_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert!(brief_payload["stack"].as_array().unwrap().iter().any(|v| v == "rust"));
    assert!(brief_payload["readme_excerpt"].as_str().unwrap().contains("Mini Crate"));

    let lib_info_submit = mcp_call(
        "get_file_info",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "path": "mini_crate/src/lib.rs"
        }),
    )
    .await;
    let lib_info_done = wait_job(lib_info_submit["intent"]["id"].as_str().expect("lib info id")).await;
    let lib_info_payload: Value = serde_json::from_str(lib_info_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    let lib_rev = lib_info_payload["revision"].as_str().unwrap().to_owned();

    // 2. owner_shell_v1 + run_verify (failing -> apply_batch_edits fix -> passing)
    manage_grant::set(user.id, &org, &project, &binding_id, &user.id.to_string(), "execute").await?;

    let verify_fail_submit = mcp_call(
        "run_verify",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "cwd": "mini_crate",
            "kind": "auto",
            "runtime_ms": 30000
        }),
    )
    .await;
    let verify_fail_done = wait_job(verify_fail_submit["intent"]["id"].as_str().expect("verify fail id")).await;
    assert_eq!(verify_fail_done["status"]["state"], "failed");
    let verify_fail_report: Value =
        serde_json::from_str(verify_fail_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert_eq!(verify_fail_report["ok"], false);
    assert_eq!(verify_fail_report["kind"], "cargo_check");
    assert_eq!(verify_fail_report["errors"][0]["code"], "E0308");

    manage_grant::set(user.id, &org, &project, &binding_id, &user.id.to_string(), "write").await?;
    let batch_submit = mcp_call(
        "apply_batch_edits",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "edits": [
                {
                    "path": "mini_crate/src/lib.rs",
                    "expected_revision": lib_rev,
                    "old_text": "\"wrong\"",
                    "new_text": "42"
                }
            ]
        }),
    )
    .await;
    let batch_done = wait_job(batch_submit["intent"]["id"].as_str().expect("batch job id")).await;
    assert_eq!(
        batch_done["status"]["state"], "succeeded",
        "batch edit failed: {batch_done}"
    );

    manage_grant::set(user.id, &org, &project, &binding_id, &user.id.to_string(), "execute").await?;
    let verify_ok_submit = mcp_call(
        "run_verify",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "cwd": "mini_crate",
            "kind": "cargo_check",
            "runtime_ms": 30000
        }),
    )
    .await;
    let verify_ok_done = wait_job(verify_ok_submit["intent"]["id"].as_str().expect("verify ok id")).await;
    assert_eq!(
        verify_ok_done["status"]["state"], "succeeded",
        "verify ok failed: {verify_ok_done}"
    );
    let verify_ok_report: Value = serde_json::from_str(verify_ok_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert_eq!(verify_ok_report["ok"], true);
    assert!(verify_ok_report["errors"].as_array().unwrap().is_empty());

    // 2b. get_code_outline + read_symbol + patch_and_verify (rollback on fail)
    let outline_submit = mcp_call(
        "get_code_outline",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "path": "mini_crate/src/lib.rs"
        }),
    )
    .await;
    let outline_done = wait_job(outline_submit["intent"]["id"].as_str().expect("outline id")).await;
    assert_eq!(outline_done["status"]["state"], "succeeded");
    let outline_payload: Value = serde_json::from_str(outline_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert_eq!(outline_payload["language"], "rust");
    assert_eq!(outline_payload["symbols"][0]["name"], "answer");
    let lib_rev2 = outline_payload["revision"].as_str().unwrap().to_owned();

    let sym_submit = mcp_call(
        "read_symbol",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "path": "mini_crate/src/lib.rs",
            "symbol": "answer"
        }),
    )
    .await;
    let sym_done = wait_job(sym_submit["intent"]["id"].as_str().expect("sym id")).await;
    assert_eq!(sym_done["status"]["state"], "succeeded");
    let sym_payload: Value = serde_json::from_str(sym_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert!(sym_payload["content"].as_str().unwrap().contains("42"));

    let pv_fail_submit = mcp_call(
        "patch_and_verify",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "cwd": "mini_crate",
            "edits": [
                {
                    "path": "mini_crate/src/lib.rs",
                    "expected_revision": lib_rev2,
                    "old_text": "42",
                    "new_text": "\"broken\""
                }
            ],
            "kind": "cargo_check",
            "rollback_on_fail": true,
            "runtime_ms": 30000
        }),
    )
    .await;
    let pv_fail_done = wait_job(pv_fail_submit["intent"]["id"].as_str().expect("pv fail id")).await;
    assert_eq!(pv_fail_done["status"]["state"], "failed");
    let pv_fail_report: Value = serde_json::from_str(pv_fail_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert_eq!(pv_fail_report["ok"], false);
    assert_eq!(pv_fail_report["rolled_back"], true);
    assert_eq!(
        std::fs::read_to_string(canonical_ws.join("mini_crate/src/lib.rs")).unwrap(),
        "pub fn answer() -> u32 { 42 }\n"
    );

    // 2c. git_smart_diff + git_checkpoint (init git in mini_crate, modify, diff, checkpoint, restore)
    let git_init = std::process::Command::new("git")
        .args(["init"])
        .current_dir(canonical_ws.join("mini_crate"))
        .status()
        .unwrap();
    assert!(git_init.success());
    let git_add = std::process::Command::new("git")
        .args(["add", "."])
        .current_dir(canonical_ws.join("mini_crate"))
        .status()
        .unwrap();
    assert!(git_add.success());
    let git_commit = std::process::Command::new("git")
        .args(["commit", "-m", "initial"])
        .current_dir(canonical_ws.join("mini_crate"))
        .env("GIT_AUTHOR_NAME", "E2E")
        .env("GIT_AUTHOR_EMAIL", "e2e@roxi.local")
        .env("GIT_COMMITTER_NAME", "E2E")
        .env("GIT_COMMITTER_EMAIL", "e2e@roxi.local")
        .status()
        .unwrap();
    assert!(git_commit.success());
    std::fs::write(
        canonical_ws.join("mini_crate/src/lib.rs"),
        "pub fn answer() -> u32 { 99 }\n",
    )
    .unwrap();

    let diff_submit = mcp_call(
        "git_smart_diff",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "cwd": "mini_crate"
        }),
    )
    .await;
    let diff_done = wait_job(diff_submit["intent"]["id"].as_str().expect("diff id")).await;
    assert_eq!(diff_done["status"]["state"], "succeeded", "diff failed: {diff_done}");
    let diff_payload: Value = serde_json::from_str(diff_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert_eq!(diff_payload["ok"], true);
    assert!(diff_payload["patch"].as_str().unwrap().contains("99"));

    let cp_create_submit = mcp_call(
        "git_checkpoint",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "cwd": "mini_crate",
            "action": "create",
            "label": "snap99"
        }),
    )
    .await;
    let cp_create_done = wait_job(cp_create_submit["intent"]["id"].as_str().expect("cp create id")).await;
    assert_eq!(cp_create_done["status"]["state"], "succeeded");
    let cp_payload: Value = serde_json::from_str(cp_create_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    let cp_name = cp_payload["checkpoint"].as_str().unwrap().to_owned();

    std::fs::write(
        canonical_ws.join("mini_crate/src/lib.rs"),
        "pub fn answer() -> u32 { 100 }\n",
    )
    .unwrap();

    let cp_restore_submit = mcp_call(
        "git_checkpoint",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "cwd": "mini_crate",
            "action": "restore",
            "checkpoint": cp_name
        }),
    )
    .await;
    let cp_restore_done = wait_job(cp_restore_submit["intent"]["id"].as_str().expect("cp restore id")).await;
    assert_eq!(cp_restore_done["status"]["state"], "succeeded");
    assert_eq!(
        std::fs::read_to_string(canonical_ws.join("mini_crate/src/lib.rs")).unwrap(),
        "pub fn answer() -> u32 { 99 }\n"
    );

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

    // 3. Priority 3: query_output, compare_machines, and inspect_service
    let q_summary = mcp_call(
        "query_output",
        json!({
            "organization_id": org,
            "project_id": project,
            "job_id": p_job,
            "stream": "both",
            "mode": "summary"
        }),
    )
    .await;
    assert_eq!(q_summary["state"], "succeeded");
    assert_eq!(q_summary["total_lines"], 3);

    let q_search = mcp_call(
        "query_output",
        json!({
            "organization_id": org,
            "project_id": project,
            "job_id": p_job,
            "stream": "both",
            "mode": "search",
            "pattern": "personal-mvp|stderr-ok"
        }),
    )
    .await;
    assert_eq!(q_search["matches"].as_array().unwrap().len(), 2);

    let cmp_submit = mcp_call(
        "compare_machines",
        json!({
            "organization_id": org,
            "project": project,
            "machines": ["laptop"],
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "kind": "file_info",
            "path": "hello.txt"
        }),
    )
    .await;
    assert_eq!(cmp_submit["phase"], "submitted");
    let cmp_job_id = cmp_submit["job_ids"][0].as_str().expect("compare job id").to_owned();
    let cmp_done = wait_job(&cmp_job_id).await;
    assert_eq!(cmp_done["status"]["state"], "succeeded");

    let cmp_collect = mcp_call(
        "compare_machines",
        json!({
            "organization_id": org,
            "project": project,
            "job_ids": [cmp_job_id]
        }),
    )
    .await;
    assert_eq!(cmp_collect["phase"], "compared");
    assert_eq!(cmp_collect["all_completed"], true);
    assert_eq!(cmp_collect["in_sync"], true);
    assert!(cmp_collect["machines"][0]["revision"].as_str().is_some());

    let svc_submit = mcp_call(
        "inspect_service",
        json!({
            "organization_id": org,
            "project": project,
            "machine": "laptop",
            "workspace": "Repo",
            "request_id": Uuid::new_v4().to_string(),
            "service": "systemd-journald.service",
            "scope": "system",
            "log_lines": 5
        }),
    )
    .await;
    let svc_done = wait_job(svc_submit["intent"]["id"].as_str().expect("svc job id")).await;
    assert_eq!(
        svc_done["status"]["state"], "succeeded",
        "inspect_service failed: {svc_done}"
    );
    let svc_payload: Value = serde_json::from_str(svc_done["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert_eq!(svc_payload["ok"], true);
    assert_eq!(svc_payload["platform"], "linux");
    assert_eq!(svc_payload["active_state"], "active");

    // 4. Priority 3 Sync-First Bounded Wait: read_file, edit_file, start_process, and compare_machines
    // complete inline in a single MCP call when wait_ms > 0.
    let combined_caps = vec!["read".to_string(), "write".to_string(), "execute".to_string()];
    manage_grant::set_capabilities(
        user.id,
        &org,
        &project,
        &binding_id,
        &user.id.to_string(),
        None,
        Some(&combined_caps),
    )
    .await?;
    let sync_read = mcp_call(
        "read_file",
        json!({
            "project": project,
            "path": "./hello.txt",
            "wait_ms": 5000
        }),
    )
    .await;
    assert_eq!(
        sync_read["completed"], true,
        "sync read did not complete inline: {sync_read}"
    );
    assert_eq!(sync_read["intent"]["state"], "succeeded");
    assert_eq!(sync_read["status"]["state"], "succeeded");
    let sync_read_body: Value = serde_json::from_str(sync_read["receipt"]["stdout"].as_str().unwrap()).unwrap();
    let sync_rev = sync_read_body["revision"].as_str().unwrap().to_owned();
    assert_eq!(sync_read_body["content"], "hello personal-mvp\nline two");

    let sync_edit = mcp_call(
        "edit_file",
        json!({
            "project": project,
            "path": "hello.txt",
            "expected_revision": sync_rev,
            "old_text": "line two",
            "new_text": "line two sync",
            "wait_ms": 5000
        }),
    )
    .await;
    assert_eq!(
        sync_edit["completed"], true,
        "sync edit did not complete inline: {sync_edit}"
    );
    assert_eq!(sync_edit["status"]["state"], "succeeded");
    assert_eq!(
        std::fs::read_to_string(canonical_ws.join("hello.txt")).unwrap(),
        "hello personal-mvp\nline two sync"
    );

    // 4b. Desktop-Commander-style ergonomics: optional project (unique in org), optional expected_revision,
    // parameter aliases (file_path, old_string, new_string, pattern), edit snippet, char-level diff, and ignore_case=true default.
    let alias_edit = mcp_call(
        "edit_file",
        json!({
            "file_path": "./hello.txt",
            "old_string": "line two sync",
            "new_string": "line two ERGONOMIC",
            "wait_ms": 5000
        }),
    )
    .await;
    assert_eq!(alias_edit["completed"], true, "alias edit failed: {alias_edit}");
    assert_eq!(alias_edit["status"]["state"], "succeeded");
    let alias_edit_body: Value = serde_json::from_str(alias_edit["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert!(
        alias_edit_body["snippet"]
            .as_str()
            .unwrap_or("")
            .contains("line two ERGONOMIC"),
        "expected snippet in edit receipt: {alias_edit_body}"
    );

    let mismatch_edit = mcp_call(
        "edit_file",
        json!({
            "file_path": "hello.txt",
            "old_string": "line two ERGONXMIC",
            "new_string": "never",
            "wait_ms": 5000
        }),
    )
    .await;
    assert_eq!(
        mismatch_edit["completed"], true,
        "mismatch edit did not complete: {mismatch_edit}"
    );
    assert_eq!(mismatch_edit["status"]["state"], "failed");
    let mismatch_stderr = mismatch_edit["receipt"]["stderr"].as_str().unwrap_or("");
    assert!(
        mismatch_stderr.starts_with("Mutation failed: ") && mismatch_stderr.contains("{-O-}{+X+}"),
        "expected char-level diff in stderr, got: {mismatch_stderr}"
    );

    let alias_search = mcp_call(
        "start_search",
        json!({
            "paths": ["hello.txt"],
            "pattern": "ergonomic",
            "wait_ms": 5000
        }),
    )
    .await;
    assert_eq!(alias_search["completed"], true, "alias search failed: {alias_search}");
    assert_eq!(alias_search["status"]["state"], "succeeded");
    let alias_search_body: Value = serde_json::from_str(alias_search["receipt"]["stdout"].as_str().unwrap()).unwrap();
    assert!(
        !alias_search_body["hits"].as_array().unwrap().is_empty(),
        "expected case-insensitive default hit: {alias_search_body}"
    );

    let sync_proc = mcp_call(
        "start_process",
        json!({
            "project": project,
            "recipe": "owner_shell_v1",
            "cwd": ".",
            "runtime_ms": 5000,
            "output_limit_bytes": 4096,
            "shell_command": "printf sync-shell-ok",
            "wait_ms": 5000
        }),
    )
    .await;
    assert_eq!(
        sync_proc["completed"], true,
        "sync process did not complete inline: {sync_proc}"
    );
    assert_eq!(sync_proc["status"]["state"], "succeeded");
    assert_eq!(sync_proc["receipt"]["stdout"], "sync-shell-ok");

    // Direct `run_command` tool with minimal arguments (defaults: cwd=".", timeout_ms=60s, output_limit_bytes=256KiB)
    let run_cmd_simple = mcp_call(
        "run_command",
        json!({
            "command": "printf run-cmd-default-ok",
            "wait_ms": 5000
        }),
    )
    .await;
    assert_eq!(
        run_cmd_simple["completed"], true,
        "run_command default did not complete inline: {run_cmd_simple}"
    );
    assert_eq!(run_cmd_simple["status"]["state"], "succeeded");
    assert_eq!(run_cmd_simple["receipt"]["stdout"], "run-cmd-default-ok");

    // `run_command` with `cmd` alias and large output (>64 KiB streamed via 32 KiB chunks)
    let run_cmd_large = mcp_call(
        "run_command",
        json!({
            "cmd": "head -c 81920 /dev/zero | tr '\\0' 'L'",
            "timeout_ms": 300_000,
            "output_limit_bytes": 524_288,
            "wait_ms": 8000
        }),
    )
    .await;
    assert_eq!(
        run_cmd_large["completed"], true,
        "run_command large did not complete inline: {run_cmd_large}"
    );
    assert_eq!(run_cmd_large["status"]["state"], "succeeded");
    let large_stdout = run_cmd_large["receipt"]["stdout"].as_str().unwrap();
    assert_eq!(large_stdout.len(), 81_920);
    assert_eq!(run_cmd_large["receipt"]["truncated"], false);
    let large_job_id = run_cmd_large["intent"]["id"].as_str().unwrap();
    let large_page = mcp_call(
        "read_process_output",
        json!({
            "project_id": project,
            "job_id": large_job_id,
            "stream": "stdout",
            "cursor": 65_536,
            "max_bytes": 16_384
        }),
    )
    .await;
    assert_eq!(large_page["data"].as_str().unwrap().len(), 16_384);
    assert_eq!(large_page["eof"], true);

    let sync_cmp = mcp_call(
        "compare_machines",
        json!({
            "project": project,
            "machines": ["laptop"],
            "kind": "file_info",
            "path": "hello.txt",
            "wait_ms": 5000
        }),
    )
    .await;
    assert_eq!(
        sync_cmp["phase"], "compared",
        "sync compare_machines did not auto-collect: {sync_cmp}"
    );
    assert_eq!(sync_cmp["all_completed"], true);
    assert_eq!(sync_cmp["in_sync"], true);

    // wait_ms=0 returns immediately without waiting.
    let async_read = mcp_call(
        "read_file",
        json!({
            "project": project,
            "path": "hello.txt",
            "wait_ms": 0
        }),
    )
    .await;
    assert_eq!(async_read["completed"], false);
    assert!(async_read["receipt"].is_null());

    // wait_ms above maximum (10000) is rejected with invalid_wait_ms.
    let invalid_wait_res = app
        .post("/api/mcp/projects")
        .header("authorization", format!("Bearer {mcp_token}"))
        .header("accept", "application/json, text/event-stream")
        .json(json!({
            "jsonrpc": "2.0",
            "id": 999,
            "method": "tools/call",
            "params": {
                "name": "read_file",
                "arguments": {
                    "project": project,
                    "path": "hello.txt",
                    "wait_ms": 20000
                }
            }
        }))
        .await;
    let invalid_wait_json = invalid_wait_res.json();
    assert!(
        invalid_wait_json.get("error").is_some() || invalid_wait_json["result"]["isError"] == true,
        "expected invalid wait_ms rejection: {invalid_wait_json}"
    );

    let _ = stop_tx.send(());
    let _ = tokio::time::timeout(Duration::from_secs(5), daemon_task).await;
    issuer_task.abort();
    gw_task.abort();
    Ok(())
}
