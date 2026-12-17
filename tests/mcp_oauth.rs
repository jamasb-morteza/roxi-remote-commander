#![cfg(feature = "mcp-for-laravel-rust")]

#[path = "fixtures/mcp_oauth_project.rs"]
mod fixture_project;
#[path = "fixtures/mcp_oauth_wire.rs"]
mod fixture_wire;

use app::{
    config::mcp_oauth::McpOAuth,
    domains::{
        identity::{actions::mcp_oauth, services::oauth_introspection::Settings},
        organizations::{actions::create_organization, dto::organization::CreateOrganization},
        projects::actions::create_project,
    },
    models::User,
};
use base64::{Engine, engine::general_purpose::STANDARD};
use http_body_util::{BodyExt, Full};
use hyper::{
    Request, Response,
    body::{Bytes, Incoming},
};
use hyper_util::rt::TokioIo;
use laravel::{db, testing::prelude::*};
use serde_json::{Value, json};
use std::{
    convert::Infallible,
    net::TcpListener,
    sync::{Arc, Mutex},
};
use tokio_rustls::{TlsAcceptor, rustls};

const RESOURCE: &str = "https://roxi.example.invalid/api/mcp/projects";
const CLIENT: &str = "fixture-mcp-client";
const INTROSPECTION_CLIENT: &str = "fixture-resource-server";
const SECRET: &str = "fixture_secret_only_for_tests_000000000000000000";
const PATH: &str = "/api/mcp/projects";

struct Fixture {
    listener: TcpListener,
    acceptor: TlsAcceptor,
    issuer: String,
    resource: String,
    wire_material: Option<WireMaterial>,
}
struct WireMaterial {
    directory: std::path::PathBuf,
}
impl Drop for WireMaterial {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.directory);
    }
}
fn wire_material(cert: &rcgen::CertifiedKey<rcgen::KeyPair>, pem: &str) -> Option<WireMaterial> {
    if std::env::var_os("ROXI_QA_MCP_SDK_DIR").is_none() {
        return None;
    }
    use std::os::unix::fs::DirBuilderExt;
    let directory = std::env::temp_dir().join(format!("roxi-oauth-wire-{}", uuid::Uuid::new_v4()));
    std::fs::DirBuilder::new().mode(0o700).create(&directory).unwrap();
    let material = WireMaterial { directory };
    for (name, bytes) in [
        ("mcp-cert.der", cert.cert.der().as_ref()),
        ("mcp-key.der", cert.signing_key.serialize_der().as_slice()),
        ("ca.pem", pem.as_bytes()),
        ("access.token", b"fixture-good-token-123"),
        ("readonly.token", b"fixture-read-token-123"),
    ] {
        std::fs::write(material.directory.join(name), bytes).unwrap();
    }
    Some(material)
}
static FIXTURE: Mutex<Option<Fixture>> = Mutex::new(None);

fn oauth_app() -> Application {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let issuer = format!("https://127.0.0.1:{}", listener.local_addr().unwrap().port());
    let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).unwrap();
    let server = rustls::ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(
            vec![cert.cert.der().clone()],
            rustls::pki_types::PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der()).into(),
        )
        .unwrap();
    let pem = format!(
        "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
        STANDARD.encode(cert.cert.der().as_ref())
    );
    let wire_material = wire_material(&cert, &pem);
    let resource = if wire_material.is_some() {
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        format!("https://127.0.0.1:{port}{PATH}")
    } else {
        RESOURCE.to_string()
    };
    *FIXTURE.lock().unwrap() = Some(Fixture {
        listener,
        acceptor: TlsAcceptor::from(Arc::new(server)),
        issuer: issuer.clone(),
        resource: resource.clone(),
        wire_material,
    });
    app::testing::configure()
        .with_envs([
            ("MCP_HTTP", "true"),
            ("MCP_ALLOW_WRITES", "true"),
            ("MCP_TOKEN", ""),
            ("MCP_TOKENS", ""),
            ("MCP_PATH", "/mcp"),
            ("MCP_SCOPES", "projects.read jobs.read jobs.submit jobs.cancel"),
            ("ROXI_MCP_OAUTH_TEST_ENABLED", "true"),
            ("ROXI_MCP_OAUTH_INTROSPECTION_CLIENT", INTROSPECTION_CLIENT),
            ("ROXI_MCP_OAUTH_INTROSPECTION_SECRET", SECRET),
            ("ROXI_MCP_OAUTH_ALLOWED_CLIENT", CLIENT),
        ])
        .with_env("APP_URL", resource.strip_suffix(PATH).unwrap())
        .with_env("ROXI_MCP_OAUTH_RESOURCE", &resource)
        .with_env("MCP_AUTHORIZATION_SERVERS", &issuer)
        .with_env("ROXI_MCP_OAUTH_ISSUER", &issuer)
        .with_env("ROXI_MCP_OAUTH_INTROSPECTION_URL", format!("{issuer}/introspect"))
        .with_env("ROXI_MCP_OAUTH_TEST_CA_PEM", pem)
        .create()
}

fn reply(status: u16, body: impl Into<Bytes>) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header("content-type", "application/json")
        .body(Full::new(body.into()))
        .unwrap()
}
async fn introspect(
    req: Request<Incoming>,
    issuer: String,
    resource: String,
) -> Result<Response<Full<Bytes>>, Infallible> {
    if req.method() == "GET"
        && matches!(
            req.uri().path(),
            "/.well-known/oauth-authorization-server" | "/.well-known/openid-configuration"
        )
    {
        return Ok(reply(200,json!({"issuer":issuer,"authorization_endpoint":format!("{issuer}/authorize"),
            "token_endpoint":format!("{issuer}/token"),"response_types_supported":["code"],
            "grant_types_supported":["authorization_code"],"code_challenge_methods_supported":["S256"],
            "token_endpoint_auth_methods_supported":["none"],"scopes_supported":["projects.read","jobs.read","jobs.submit","jobs.cancel"]}).to_string()));
    }

    let auth = format!("Basic {}", STANDARD.encode(format!("{INTROSPECTION_CLIENT}:{SECRET}")));
    if req.uri().path() != "/introspect"
        || req.method() != "POST"
        || req.headers().get("authorization").and_then(|v| v.to_str().ok()) != Some(auth.as_str())
    {
        return Ok(reply(401, "{}"));
    }
    let bytes = req.into_body().collect().await.unwrap().to_bytes();
    let query = reqwest::Url::parse(&format!("https://form.invalid/?{}", String::from_utf8_lossy(&bytes))).unwrap();
    let fields: std::collections::BTreeMap<_, _> = query.query_pairs().into_owned().collect();
    if fields.get("token_type_hint").map(String::as_str) != Some("access_token") {
        return Ok(reply(400, "{}"));
    }
    let now = time::OffsetDateTime::now_utc().unix_timestamp();
    let mut claims = json!({"active":true,"iss":issuer,"sub":"alice-subject","aud":[resource],"exp":now+300,"nbf":now-2,"iat":now-2,"scope":"projects.read jobs.read jobs.submit jobs.cancel","client_id":CLIENT,"token_type":"Bearer"});
    match fields.get("token").map(String::as_str).unwrap_or_default() {
        "fixture-good-token-123" => {}
        "fixture-read-token-123" => claims["scope"] = json!("projects.read jobs.read"),
        "fixture-bob-token-123" => claims["sub"] = json!("bob-subject"),
        "fixture-unlinked-token-123" => claims["sub"] = json!("unlinked-subject"),
        "fixture-expired-token-123" => claims["exp"] = json!(now - 1),
        "fixture-future-token-123" => claims["nbf"] = json!(now + 60),
        "fixture-future-issued-token-123" => claims["iat"] = json!(now + 60),
        "fixture-wrong-issuer-token-123" => claims["iss"] = json!("https://foreign.invalid"),
        "fixture-wrong-audience-token-123" => claims["aud"] = json!(["https://foreign.invalid"]),
        "fixture-missing-audience-token-123" => {
            claims.as_object_mut().unwrap().remove("aud");
        }
        "fixture-wrong-client-token-123" => claims["client_id"] = json!("other-client"),
        "fixture-refresh-token-123" => claims["token_type"] = json!("refresh_token"),
        "fixture-inactive-token-123" => claims["active"] = json!(false),
        "fixture-no-scope-token-123" => claims["scope"] = json!("projects.read.extra jobs.read"),
        "fixture-missing-exp-token-123" => {
            claims.as_object_mut().unwrap().remove("exp");
        }
        "fixture-oversized-token-123" => return Ok(reply(200, " ".repeat(33000))),
        "fixture-malformed-token-123" => return Ok(reply(200, "{")),
        "fixture-redirect-token-123" => {
            return Ok(Response::builder()
                .status(302)
                .header("location", "https://other.invalid/steal")
                .body(Full::new(Bytes::new()))
                .unwrap());
        }
        "fixture-provider-error-123" => return Ok(reply(503, "{}")),
        _ => claims = json!({"active":false}),
    }
    Ok(reply(200, claims.to_string()))
}
fn rpc(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":1,"method":method,"params":params})
}
fn tool(name: &str, args: Value) -> Value {
    rpc("tools/call", json!({"name":name,"arguments":args}))
}

#[laravel::test(app=oauth_app)]
async fn oauth_resource_server_checks_tls_token_claims_and_local_account_scope(
    app: Application,
) -> laravel::Result<()> {
    let fixture = FIXTURE.lock().unwrap().take().unwrap();
    let issuer = fixture.issuer.clone();
    let resource = fixture.resource.clone();
    let wire_material = fixture.wire_material;
    let listener = tokio::net::TcpListener::from_std(fixture.listener).unwrap();
    let server = tokio::spawn(async move {
        loop {
            let (socket, _) = listener.accept().await.unwrap();
            let acceptor = fixture.acceptor.clone();
            let issuer = fixture.issuer.clone();
            let resource = fixture.resource.clone();
            tokio::spawn(async move {
                if let Ok(stream) = acceptor.accept(socket).await {
                    let service =
                        hyper::service::service_fn(move |req| introspect(req, issuer.clone(), resource.clone()));
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                }
            });
        }
    });
    let config = laravel::config().section::<McpOAuth>().clone();
    let settings = Settings::from_config(&config, true).unwrap();
    assert!(settings.verify("fixture-good-token-123").await.is_some());
    let mut untrusted = config.clone();
    untrusted.test_ca_pem = None;
    assert!(
        Settings::from_config(&untrusted, true)
            .unwrap()
            .verify("fixture-good-token-123")
            .await
            .is_none()
    );
    assert!(Settings::from_config(&config, false).is_none());
    let mut invalid = config.clone();
    invalid.introspection_url = Some("https://foreign.invalid/introspect".into());
    assert!(Settings::from_config(&invalid, true).is_none());
    invalid = config.clone();
    invalid.introspection_url = Some(format!("{issuer}/introspect?target=bad"));
    assert!(Settings::from_config(&invalid, true).is_none());

    let alice = User::factory().create().await?;
    let bob = User::factory().create().await?;
    let unverified = User::factory().unverified().create().await?;
    let org_a = create_organization::execute(alice.id, CreateOrganization { name: "OAuth A".into() }).await?;
    let org_b = create_organization::execute(bob.id, CreateOrganization { name: "OAuth B".into() }).await?;
    let pa = create_project::execute(alice.id, &org_a, "Alice project").await?;
    let pb = create_project::execute(bob.id, &org_b, "Bob project").await?;
    let a = mcp_oauth::bind(&issuer, "alice-subject", alice.id, &org_a, true).await?;
    let b = mcp_oauth::bind(&issuer, "bob-subject", bob.id, &org_b, false).await?;
    assert!(
        mcp_oauth::bind(&issuer, "alice-subject", bob.id, &org_b, true)
            .await
            .is_err()
    );
    assert!(
        mcp_oauth::bind(&issuer, "not-member", bob.id, &org_a, true)
            .await
            .is_err()
    );
    let uid = unverified.id;
    db::query!("INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({org_a} AS uuid),{uid},'member')").insert().await?;
    assert!(mcp_oauth::bind(&issuer, "unverified", uid, &org_a, true).await.is_err());
    app::mcp::tools::read_pilot::register_oauth();
    let list = rpc("tools/list", json!({}));
    app.post(PATH)
        .json(&list)
        .await
        .assert_status(401)
        .assert_header_contains("www-authenticate", "resource_metadata=");
    let metadata = app.get("/.well-known/oauth-protected-resource/api/mcp/projects").await;
    metadata.assert_ok();
    assert_eq!(metadata.json()["resource"], resource);
    let root = app.get("/.well-known/oauth-protected-resource").await;
    root.assert_ok();
    assert_eq!(root.json()["resource"], resource);
    app.get("/.well-known/oauth-protected-resource/api/mcp")
        .await
        .assert_status(404);

    assert_eq!(metadata.json()["authorization_servers"], json!([issuer]));
    for token in [
        "fixture-expired-token-123",
        "fixture-future-token-123",
        "fixture-future-issued-token-123",
        "fixture-wrong-issuer-token-123",
        "fixture-wrong-audience-token-123",
        "fixture-missing-audience-token-123",
        "fixture-wrong-client-token-123",
        "fixture-refresh-token-123",
        "fixture-inactive-token-123",
        "fixture-no-scope-token-123",
        "fixture-missing-exp-token-123",
        "fixture-oversized-token-123",
        "fixture-malformed-token-123",
        "fixture-redirect-token-123",
        "fixture-provider-error-123",
        "fixture-unlinked-token-123",
        "unknown-token-1234567",
        "rxp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    ] {
        app.post(PATH)
            .header("authorization", format!("Bearer {token}"))
            .json(&list)
            .await
            .assert_status(401);
    }
    let good = "Bearer fixture-good-token-123";
    let ro = "Bearer fixture-read-token-123";
    let bob_auth = "Bearer fixture-bob-token-123";
    app.post(PATH)
        .header("authorization", good)
        .header("origin", "https://untrusted.invalid")
        .json(&list)
        .await
        .assert_status(403);
    app.post("/api/mcp")
        .header("authorization", good)
        .json(&list)
        .await
        .assert_status(404);
    app.post("/api/mcp/diagnostics")
        .header("authorization", good)
        .json(&list)
        .await
        .assert_status(404);
    app.post(PATH)
        .header("authorization", good)
        .header("host", "forged.invalid")
        .json(&list)
        .await
        .assert_status(404);
    let response = app.post(PATH).header("authorization", good).json(&list).await;
    response.assert_ok();
    assert!(
        response.json()["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "read_file")
    );
    let tools = response.json()["result"]["tools"].as_array().unwrap().clone();
    assert_eq!(tools.len(), 16);
    for t in tools {
        let ability = match t["name"].as_str().unwrap() {
            "list_projects" | "get_project_context" | "list_project_machines" => "projects.read",
            "read_file"
            | "read_multiple_files"
            | "get_file_info"
            | "get_repo_brief"
            | "get_code_outline"
            | "read_symbol"
            | "start_search"
            | "list_directory"
            | "compare_machines" => "jobs.submit",
            "get_job_status" | "get_job_result" | "query_output" => "jobs.read",
            "cancel_job" => "jobs.cancel",
            _ => panic!("unexpected tool"),
        };
        let scopes = if ability == "projects.read" {
            json!(["projects.read"])
        } else {
            json!(["projects.read", ability])
        };
        let expected = json!([{"type":"oauth2","scopes":scopes}]);
        assert_eq!(t["_meta"]["securitySchemes"], expected);
        assert_eq!(t["securitySchemes"], expected);
    }
    // A caller whose token expires after transport admission must get a
    // structured OAuth challenge, without entering domain actions.
    let expired = mcp::Caller::new(format!("roxi-oauth:{a}:1")).allow(["projects.read"]);
    let answer = mcp::testing::client()
        .acting_as(expired)
        .tool("list_projects", json!({}))
        .await;
    answer.assert_has_errors();
    let challenge = answer.result()["_meta"]["mcp/www_authenticate"][0].as_str().unwrap();
    assert!(challenge.contains("error=\"invalid_token\"") && challenge.contains("error_description="));
    assert!(challenge.contains(&format!(
        "{}/.well-known/oauth-protected-resource{PATH}",
        resource.strip_suffix(PATH).unwrap()
    )));
    for auth in [ro, bob_auth] {
        let r = app.post(PATH).header("authorization", auth).json(&list).await;
        r.assert_ok();
        assert!(
            !r.json()["result"]["tools"].as_array().unwrap().iter().any(|t| matches!(
                t["name"].as_str(),
                Some(
                    "read_file"
                        | "read_multiple_files"
                        | "get_file_info"
                        | "get_repo_brief"
                        | "get_code_outline"
                        | "read_symbol"
                        | "start_search"
                        | "list_directory"
                        | "compare_machines"
                        | "cancel_job"
                )
            ))
        );
    }
    let projects = tool("list_projects", json!({}));
    let r = app.post(PATH).header("authorization", good).json(&projects).await;
    r.assert_ok();
    assert_eq!(r.json()["result"]["structuredContent"]["projects"][0]["id"], pa);
    let r = app.post(PATH).header("authorization", bob_auth).json(&projects).await;
    r.assert_ok();
    assert_eq!(r.json()["result"]["structuredContent"]["projects"][0]["id"], pb);
    let denied = tool("get_project_context", json!({"organization_id":org_b,"project":pb}));
    let r = app.post(PATH).header("authorization", good).json(&denied).await;
    r.assert_ok();
    assert_eq!(r.json()["result"]["isError"], true);
    let forged = tool("list_projects", json!({"actor_id":bob.id}));
    let r = app.post(PATH).header("authorization", good).json(&forged).await;
    assert!(r.json().get("error").is_some() || r.json()["result"]["isError"] == true);
    let input = tool(
        "read_file",
        json!({"organization_id":org_a,"project":pa,"machine":"dev","request_id":uuid::Uuid::new_v4().to_string(),"path":"README.md"}),
    );
    let r = app.post(PATH).header("authorization", ro).json(&input).await;
    assert!(r.json().get("error").is_some() || r.json()["result"]["isError"] == true);
    fixture_project::workspace(&alice, &org_a, &pa).await?;
    let quota = app::domains::quota::actions::request_quota::own_usage(alice.id, &org_a)
        .await?
        .used;
    let submitted = app.post(PATH).header("authorization", good).json(&input).await;
    submitted.assert_ok();
    let body = submitted.json();
    assert_eq!(
        body["result"]["structuredContent"]["intent"]["state"],
        "pending_approval"
    );
    let job = body["result"]["structuredContent"]["intent"]["id"].as_str().unwrap();
    let replay = app.post(PATH).header("authorization", good).json(&input).await;
    assert_eq!(replay.json()["result"]["structuredContent"]["intent"]["id"], job);

    // Priority 1 & 2 MCP ergonomics: optional organization_id, optional machine (auto-picked when unique),
    // raw device UUID in machine, deterministic non-UUID request_id, ./ path normalization, and granular errors.
    let ctx_no_org = tool("get_project_context", json!({"project": pa}));
    let ctx_res = app.post(PATH).header("authorization", good).json(&ctx_no_org).await;
    ctx_res.assert_ok();
    let device_uuid = ctx_res.json()["result"]["structuredContent"]["machines"][0]["device_id"]
        .as_str()
        .unwrap()
        .to_string();

    let ergonomic_req = tool(
        "read_file",
        json!({"project": pa, "machine": device_uuid, "request_id": "req-roxi-brief-001", "path": "./README.md"}),
    );
    let erg_first = app.post(PATH).header("authorization", good).json(&ergonomic_req).await;
    erg_first.assert_ok();
    let erg_body = erg_first.json();
    assert_eq!(
        erg_body["result"]["structuredContent"]["intent"]["state"], "pending_approval",
        "{erg_body}"
    );
    let erg_job = erg_body["result"]["structuredContent"]["intent"]["id"]
        .as_str()
        .unwrap()
        .to_string();
    // Same non-UUID request_id replays idempotently.
    let erg_replay = app.post(PATH).header("authorization", good).json(&ergonomic_req).await;
    assert_eq!(
        erg_replay.json()["result"]["structuredContent"]["intent"]["id"],
        erg_job
    );
    // Reusing the same non-UUID request_id with a different operation yields explicit request_id_conflict.
    let erg_conflict = app
        .post(PATH)
        .header("authorization", good)
        .json(&tool(
            "read_file",
            json!({"project": pa, "request_id": "req-roxi-brief-001", "path": "Cargo.toml"}),
        ))
        .await
        .json();
    assert_eq!(erg_conflict["result"]["isError"], true, "{erg_conflict}");
    assert!(
        erg_conflict["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .contains("request_id_conflict"),
        "{erg_conflict}"
    );
    // Omitting organization_id, machine, and request_id succeeds when project has a single machine.
    let minimal_req = app
        .post(PATH)
        .header("authorization", good)
        .json(&tool("read_file", json!({"project": pa, "path": "./README.md"})))
        .await;
    minimal_req.assert_ok();
    let minimal_body = minimal_req.json();
    assert_eq!(
        minimal_body["result"]["structuredContent"]["intent"]["state"], "pending_approval",
        "{minimal_body}"
    );
    // Granular error codes replace the generic "discovery limit exceeded" message.
    let bad_path = app
        .post(PATH)
        .header("authorization", good)
        .json(&tool("read_file", json!({"project": pa, "path": "../etc/passwd"})))
        .await
        .json();
    assert_eq!(bad_path["result"]["isError"], true, "{bad_path}");
    let bad_path_msg = bad_path["result"]["content"][0]["text"].as_str().unwrap_or("");
    assert!(bad_path_msg.contains("invalid_path"), "{bad_path}");
    assert!(!bad_path_msg.contains("discovery limit"), "{bad_path}");

    let bad_machine = app
        .post(PATH)
        .header("authorization", good)
        .json(&tool(
            "read_file",
            json!({"project": pa, "machine": "id:not-a-uuid", "path": "README.md"}),
        ))
        .await
        .json();
    assert_eq!(bad_machine["result"]["isError"], true, "{bad_machine}");
    assert!(
        bad_machine["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .contains("invalid_machine_selector"),
        "{bad_machine}"
    );

    let missing_machine = app
        .post(PATH)
        .header("authorization", good)
        .json(&tool(
            "read_file",
            json!({"project": pa, "machine": "nonexistent-host", "path": "README.md"}),
        ))
        .await
        .json();
    assert_eq!(missing_machine["result"]["isError"], true, "{missing_machine}");
    assert!(
        missing_machine["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or("")
            .contains("machine_not_found"),
        "{missing_machine}"
    );

    let status = tool(
        "get_job_result",
        json!({"organization_id":org_a,"project_id":pa,"job_id":job}),
    );
    assert_eq!(
        app.post(PATH).header("authorization", ro).json(&status).await.json()["result"]["structuredContent"]["status"]
            ["state"],
        "pending_approval"
    );
    let cancel = tool(
        "cancel_job",
        json!({"organization_id":org_a,"project_id":pa,"job_id":job}),
    );
    let denied = app.post(PATH).header("authorization", ro).json(&cancel).await.json();
    assert!(denied.get("error").is_some() || denied["result"]["isError"] == true);
    assert_eq!(
        app.post(PATH).header("authorization", good).json(&cancel).await.json()["result"]["structuredContent"]["state"],
        "cancelled"
    );
    assert_eq!(
        app::domains::quota::actions::request_quota::own_usage(alice.id, &org_a)
            .await?
            .used,
        quota + 3
    );
    if let Some(material) = wire_material.as_ref() {
        let before = app::domains::quota::actions::request_quota::own_usage(alice.id, &org_a)
            .await?
            .used;
        fixture_wire::run(&app, &resource, &issuer, &org_a, &pa, CLIENT, &material.directory).await?;
        assert_eq!(
            app::domains::quota::actions::request_quota::own_usage(alice.id, &org_a)
                .await?
                .used,
            before + 1
        );
    }
    // Membership deletion permanently removes the old mapping; rejoining cannot revive it.
    let uid = bob.id;
    db::query!("DELETE FROM organization_memberships WHERE organization_id=CAST({org_b} AS uuid) AND user_id={uid}")
        .delete()
        .await?;
    assert!(mcp_oauth::lookup(&issuer, "bob-subject").await?.is_none());
    db::query!(
        "INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({org_b} AS uuid),{uid},'owner')"
    )
    .insert()
    .await?;
    assert!(
        mcp_oauth::current(&issuer, &b, time::OffsetDateTime::now_utc().unix_timestamp() + 60)
            .await
            .is_err()
    );
    app.post(PATH)
        .header("authorization", bob_auth)
        .json(&list)
        .await
        .assert_status(401);
    mcp_oauth::revoke(&a).await?;
    app.post(PATH)
        .header("authorization", good)
        .json(&list)
        .await
        .assert_status(401);
    server.abort();
    Ok(())
}
