#![cfg(feature = "local-mcp-oauth")]
#[path = "fixtures/mcp_oauth_project.rs"]
mod fixture_project;
#[path = "fixtures/mcp_oauth_wire.rs"]
mod fixture_wire;
use app::{
    domains::{
        identity::actions::local_mcp,
        organizations::{actions::create_organization, dto::organization::CreateOrganization},
        projects::actions::create_project,
    },
    models::User,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use laravel::testing::prelude::*;
use laravel_rust_oauth::Client;
use serde_json::json;

const ORIGIN: &str = "https://roxi.example.invalid";
const REDIRECT: &str = "http://127.0.0.1:49191/callback";
const PASSWORD: &str = "Strong-local-fixture-password-42!";
fn pilot() -> Application {
    let origin = if std::env::var_os("ROXI_QA_MCP_SDK_DIR").is_some() {
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        format!("https://127.0.0.1:{port}")
    } else {
        ORIGIN.to_string()
    };
    let resource = format!("{origin}/api/mcp/projects");
    app::mcp::local_oauth::configure(app::testing::configure())
        .with_envs([
            ("MCP_HTTP", "true"),
            ("MCP_ALLOW_WRITES", "true"),
            ("MCP_TOKEN", ""),
            ("MCP_TOKENS", ""),
            ("MCP_PATH", "/mcp"),
            ("ROXI_MCP_OAUTH_TEST_ENABLED", "true"),
            ("ROXI_MCP_LOCAL_OAUTH_TEST_ENABLED", "true"),
            ("ROXI_WEB_LOCAL_AUTH", "true"),
            ("ROXI_GOOGLE_ONLY", "false"),
            ("GOOGLE_CLIENT_ID", ""),
        ])
        .with_env("APP_URL", &origin)
        .with_env("MCP_AUTHORIZATION_SERVERS", &origin)
        .with_env("ROXI_MCP_OAUTH_ISSUER", &origin)
        .with_env("ROXI_MCP_OAUTH_RESOURCE", &resource)
        .create()
}
fn authorize_url(origin: &str, resource: &str, client: &str, verifier: &str) -> String {
    let challenge = URL_SAFE_NO_PAD.encode(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()).as_ref());
    let mut url = reqwest::Url::parse(&format!("{origin}/oauth/authorize")).unwrap();
    url.query_pairs_mut().extend_pairs([
        ("client_id", client),
        ("redirect_uri", REDIRECT),
        ("response_type", "code"),
        ("state", "fixture-state"),
        ("resource", resource),
        ("scope", "projects.read jobs.read jobs.submit jobs.cancel"),
        ("code_challenge_method", "S256"),
        ("code_challenge", &challenge),
    ]);
    url.to_string()
}
#[laravel::test(app=pilot)]
async fn local_account_consent_code_refresh_and_mcp(app: Application) -> laravel::Result<()> {
    let origin = laravel::config().app.url.clone();
    let resource_value = format!("{origin}/api/mcp/projects");
    let resource = resource_value.as_str();
    let user = laravel::model::create!(User::factory(){password:PASSWORD}).await?;
    let org = create_organization::execute(
        user.id,
        CreateOrganization {
            name: "Local OAuth fixture".into(),
        },
    )
    .await?;
    let project = create_project::execute(user.id, &org, "Local project").await?;
    local_mcp::admit(user.id, &org, true).await?;
    let client = Client::public("Local MCP fixture", [REDIRECT]).await?.client.client_id;
    app::mcp::tools::read_pilot::register_oauth();
    let metadata = app.get("/.well-known/oauth-authorization-server").await;
    metadata.assert_ok();
    assert_eq!(metadata.json()["issuer"], origin);
    assert_eq!(metadata.json()["client_id_metadata_document_supported"], false);
    let verifier = "v".repeat(64);
    let url = authorize_url(&origin, resource, &client, &verifier);
    app.get(&url).await.assert_redirect_to("/login");
    app.get(url.replace("49191", "49192")).await.assert_status(400);
    let mut wrong_url = reqwest::Url::parse(&url).unwrap();
    let mut parameters: Vec<_> = wrong_url.query_pairs().into_owned().collect();
    parameters
        .iter_mut()
        .filter(|(k, _)| k == "resource")
        .for_each(|(_, v)| *v = "https://other.invalid/api/mcp/projects".into());
    wrong_url.set_query(None);
    wrong_url.query_pairs_mut().extend_pairs(parameters);
    app.get(wrong_url.as_str()).await.assert_status(400);
    let login = app
        .post("/login")
        .form([("email", user.email.as_str()), ("password", PASSWORD)])
        .await;
    login.assert_authenticated_as(&user);
    let get_code = async |scopes: &[&str]| -> String {
        let consent = app
            .get(&url)
            .with_cookies_from(&login)
            .header("accept", "application/json")
            .await;
        consent.assert_ok();
        let page = consent.json();
        assert_eq!(page["client"]["name"], "Local MCP fixture");
        let approval = app
            .post("/oauth/authorize")
            .with_cookies_from(&login)
            .with_cookies_from(&consent)
            .json(json!({"authorization":page["authorization"],"scopes":scopes}))
            .await;
        approval.assert_ok();
        let answer = approval.json();
        let callback = reqwest::Url::parse(answer["redirect_to"].as_str().expect("consent redirect")).unwrap();
        assert_eq!(callback.path(), "/callback");
        let fields: std::collections::BTreeMap<_, _> = callback.query_pairs().into_owned().collect();
        assert_eq!(fields.get("state").map(String::as_str), Some("fixture-state"));
        fields.get("code").expect("authorization code").clone()
    };
    let code = get_code(&["projects.read", "jobs.read", "jobs.submit", "jobs.cancel"]).await;
    let exchange = [
        ("client_id", client.as_str()),
        ("grant_type", "authorization_code"),
        ("redirect_uri", REDIRECT),
        ("resource", resource),
        ("code", code.as_str()),
        ("code_verifier", verifier.as_str()),
    ];
    let mut wrong = exchange;
    wrong[5] = ("code_verifier", "wrong-verifier");
    app.post("/oauth/token").form(wrong).await.assert_status(400);
    let tokens = app.post("/oauth/token").form(exchange).await;
    tokens.assert_ok();
    let tokens = tokens.json();
    let access = tokens["access_token"].as_str().unwrap();
    let refresh = tokens["refresh_token"].as_str().unwrap();
    if std::env::var_os("ROXI_QA_MCP_SDK_DIR").is_some() {
        fixture_project::workspace(&user, &org, &project).await?;
        let limited_code = get_code(&["projects.read", "jobs.read"]).await;
        let mut limited_exchange = exchange;
        limited_exchange[4] = ("code", &limited_code);
        let limited = app.post("/oauth/token").form(limited_exchange).await;
        limited.assert_ok();
        let limited = limited.json();
        let limited_access = limited["access_token"].as_str().unwrap();
        let material = WireMaterial::new(access, limited_access);
        let before = app::domains::quota::actions::request_quota::own_usage(user.id, &org)
            .await?
            .used;
        fixture_wire::run(&app, resource, &origin, &org, &project, &client, &material.0).await?;
        assert_eq!(
            app::domains::quota::actions::request_quota::own_usage(user.id, &org)
                .await?
                .used,
            before + 1
        );
        app.post("/oauth/revoke")
            .form([("client_id", client.as_str()), ("token", limited_access)])
            .await
            .assert_ok();
    }

    let list = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_projects","arguments":{}}});
    let result = app
        .post("/api/mcp/projects")
        .header("authorization", format!("Bearer {access}"))
        .json(&list)
        .await;
    result.assert_ok();
    assert_eq!(
        result.json()["result"]["structuredContent"]["projects"][0]["id"],
        project
    );
    let rotated = app
        .post("/oauth/token")
        .form([
            ("client_id", client.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh),
            ("resource", resource),
        ])
        .await;
    rotated.assert_ok();
    let rotated = rotated.json();
    let new_access = rotated["access_token"].as_str().unwrap();
    assert_ne!(access, new_access);
    app.post("/api/mcp/projects")
        .header("authorization", format!("Bearer {access}"))
        .json(&list)
        .await
        .assert_status(401);
    app.post("/api/mcp/projects")
        .header("authorization", format!("Bearer {new_access}"))
        .json(&list)
        .await
        .assert_ok();
    app.post("/oauth/token")
        .form([
            ("client_id", client.as_str()),
            ("grant_type", "refresh_token"),
            ("refresh_token", refresh),
            ("resource", resource),
        ])
        .await
        .assert_status(400);
    app.post("/api/mcp/projects")
        .header("authorization", format!("Bearer {new_access}"))
        .json(&list)
        .await
        .assert_status(401);
    let code = get_code(&["projects.read", "jobs.read"]).await;
    let mut restricted_exchange = exchange;
    restricted_exchange[4] = ("code", &code);
    let restricted = app.post("/oauth/token").form(restricted_exchange).await;
    restricted.assert_ok();
    let restricted = restricted.json();
    let access = restricted["access_token"].as_str().unwrap();
    let tools = json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}});
    let discovered = app
        .post("/api/mcp/projects")
        .header("authorization", format!("Bearer {access}"))
        .json(&tools)
        .await;
    discovered.assert_ok();
    assert_eq!(discovered.json()["result"]["tools"].as_array().unwrap().len(), 5);
    app.post("/oauth/revoke")
        .form([("client_id", client.as_str()), ("token", access)])
        .await
        .assert_ok();
    app.post("/api/mcp/projects")
        .header("authorization", format!("Bearer {access}"))
        .json(&list)
        .await
        .assert_status(401);
    let code = get_code(&["projects.read"]).await;
    let mut replay_exchange = exchange;
    replay_exchange[4] = ("code", &code);
    let first = app.post("/oauth/token").form(replay_exchange).await;
    first.assert_ok();
    let first = first.json();
    let access = first["access_token"].as_str().unwrap();
    app.post("/api/mcp/projects")
        .header("authorization", format!("Bearer {access}"))
        .json(&list)
        .await
        .assert_ok();
    app.post("/oauth/token").form(replay_exchange).await.assert_status(400);
    app.post("/api/mcp/projects")
        .header("authorization", format!("Bearer {access}"))
        .json(&list)
        .await
        .assert_status(401);
    // Membership removal is irreversible for this pilot binding.
    let code = get_code(&["projects.read"]).await;
    let mut member_exchange = exchange;
    member_exchange[4] = ("code", &code);
    let issued = app.post("/oauth/token").form(member_exchange).await;
    issued.assert_ok();
    let issued = issued.json();
    let access = issued["access_token"].as_str().unwrap();
    let actor = user.id;
    laravel::db::query!(
        "DELETE FROM organization_memberships WHERE organization_id=CAST({org} AS uuid) AND user_id={actor}"
    )
    .delete()
    .await?;
    assert!(local_mcp::binding(actor).await?.is_none());
    laravel::db::query!(
        "INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({org} AS uuid),{actor},'owner')"
    )
    .insert()
    .await?;
    assert!(local_mcp::admit(actor, &org, true).await.is_err());
    app.post("/api/mcp/projects")
        .header("authorization", format!("Bearer {access}"))
        .json(&list)
        .await
        .assert_status(401);
    Ok(())
}

#[laravel::test]
async fn ordinary_application_has_no_local_oauth_endpoints_or_schema(app: Application) -> laravel::Result<()> {
    app.get("/.well-known/oauth-authorization-server")
        .await
        .assert_status(404);
    app.get("/oauth/authorize").await.assert_status(404);
    app.post("/oauth/token").await.assert_status(404);
    let present = laravel::db::query!("SELECT to_regclass('public.mcp_local_account_bindings') IS NOT NULL")
        .scalar::<bool>()
        .await?
        .unwrap();
    assert!(!present);
    Ok(())
}

struct WireMaterial(std::path::PathBuf);
impl Drop for WireMaterial {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
impl WireMaterial {
    fn new(access: &str, limited: &str) -> Self {
        use std::os::unix::fs::DirBuilderExt;
        let directory = std::env::temp_dir().join(format!("roxi-local-oauth-wire-{}", uuid::Uuid::new_v4()));
        std::fs::DirBuilder::new().mode(0o700).create(&directory).unwrap();
        let material = Self(directory);
        let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).unwrap();
        let pem = format!(
            "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
            base64::engine::general_purpose::STANDARD.encode(cert.cert.der().as_ref())
        );
        for (name, bytes) in [
            ("mcp-cert.der", cert.cert.der().as_ref()),
            ("mcp-key.der", cert.signing_key.serialize_der().as_slice()),
            ("ca.pem", pem.as_bytes()),
            ("access.token", access.as_bytes()),
            ("readonly.token", limited.as_bytes()),
        ] {
            std::fs::write(material.0.join(name), bytes).unwrap();
        }
        material
    }
}
