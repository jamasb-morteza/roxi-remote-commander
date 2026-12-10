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
use laravel::testing::prelude::*;
use serde_json::json;
use std::path::PathBuf;

const PATH: &str = "/api/mcp/projects";
fn root() -> PathBuf {
    PathBuf::from(std::env::var("ROXI_QA_IDP_DIR").expect("Use the disposable provider acceptance script"))
}
fn read(name: &str) -> String {
    std::fs::read_to_string(root().join(name)).unwrap()
}
fn provider_app() -> Application {
    let issuer = std::env::var("ROXI_QA_ISSUER").unwrap();
    let resource = std::env::var("ROXI_QA_RESOURCE").unwrap();
    let fixture: serde_json::Value = serde_json::from_str(&read("fixture.json")).unwrap();
    assert!(issuer.starts_with("https://127.0.0.1:"));
    app::testing::configure()
        .with_envs([
            ("MCP_HTTP", "true"),
            ("MCP_ALLOW_WRITES", "true"),
            ("MCP_TOKEN", ""),
            ("MCP_TOKENS", ""),
            ("MCP_PATH", "/mcp"),
            ("MCP_SCOPES", "projects.read jobs.read jobs.submit jobs.cancel"),
            ("ROXI_MCP_OAUTH_TEST_ENABLED", "true"),
            ("ROXI_MCP_OAUTH_ALLOWED_CLIENT", "roxi-mcp-qa"),
            ("ROXI_MCP_OAUTH_INTROSPECTION_CLIENT", "roxi-resource-qa"),
        ])
        .with_env("MCP_AUTHORIZATION_SERVERS", &issuer)
        .with_env("ROXI_MCP_OAUTH_ISSUER", &issuer)
        .with_env("APP_URL", resource.strip_suffix(PATH).unwrap())
        .with_env("ROXI_MCP_OAUTH_RESOURCE", &resource)
        .with_env(
            "ROXI_MCP_OAUTH_INTROSPECTION_URL",
            format!("{issuer}/protocol/openid-connect/token/introspect"),
        )
        .with_env(
            "ROXI_MCP_OAUTH_INTROSPECTION_SECRET",
            fixture["secret"].as_str().unwrap(),
        )
        .with_env("ROXI_MCP_OAUTH_TEST_CA_PEM", read("ca.pem"))
        .create()
}
#[laravel::test(app=provider_app)]
#[ignore = "explicit disposable real IdP acceptance"]
async fn real_provider_pkce_token_acceptance(app: Application) -> laravel::Result<()> {
    let c = laravel::config().section::<McpOAuth>().clone();
    let settings = Settings::from_config(&c, true).unwrap();
    let token = read("access.token");
    let limited = read("readonly.token");
    let verified = settings
        .verify(&token)
        .await
        .expect("actual provider-issued access token");
    assert!(verified.scopes.contains(&"jobs.submit"));
    let ro = settings
        .verify(&limited)
        .await
        .expect("actual provider-issued restricted token");
    assert!(!ro.scopes.contains(&"jobs.submit"));
    assert_eq!(verified.subject, ro.subject);
    let mut wrong = c.clone();
    wrong.resource = Some("https://other.invalid/api/mcp/projects".into());
    assert!(
        Settings::from_config(&wrong, true)
            .unwrap()
            .verify(&token)
            .await
            .is_none()
    );
    let (signed, signature) = token.rsplit_once('.').unwrap();
    let mut signature = signature.as_bytes().to_vec();
    signature[0] = if signature[0] == b'A' { b'B' } else { b'A' };
    let tampered = format!("{signed}.{}", String::from_utf8(signature).unwrap());
    assert!(settings.verify(&tampered).await.is_none());
    let user = User::factory().create().await?;
    let org = create_organization::execute(
        user.id,
        CreateOrganization {
            name: "Real IdP fixture".into(),
        },
    )
    .await?;
    let project = create_project::execute(user.id, &org, "Real IdP project").await?;
    let binding = mcp_oauth::bind(&settings.issuer, &verified.subject, user.id, &org, true).await?;
    app::mcp::tools::read_pilot::register_oauth();
    let list = json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}});
    let call = json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"list_projects","arguments":{}}});
    let auth = format!("Bearer {token}");
    let result = app.post(PATH).header("authorization", &auth).json(&call).await;
    result.assert_ok();
    assert_eq!(
        result.json()["result"]["structuredContent"]["projects"][0]["id"],
        project
    );
    let response = app.post(PATH).header("authorization", &auth).json(&list).await;
    assert!(
        response.json()["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "read_file")
    );
    let response = app
        .post(PATH)
        .header("authorization", format!("Bearer {limited}"))
        .json(&list)
        .await;
    assert!(
        !response.json()["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "read_file")
    );
    fixture_project::workspace(&user, &org, &project).await?;
    let input = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"read_file","arguments":{"organization_id":org,"project":project,"machine":"dev","workspace":"Source","request_id":uuid::Uuid::new_v4().to_string(),"path":"README.md"}}});
    let response = app.post(PATH).header("authorization", &auth).json(&input).await;
    response.assert_ok();
    assert_eq!(
        response.json()["result"]["structuredContent"]["intent"]["state"],
        "pending_approval"
    );
    if std::env::var_os("ROXI_QA_MCP_SDK_DIR").is_some() {
        fixture_wire::run(
            &app,
            &settings.resource,
            &settings.issuer,
            &org,
            &project,
            "roxi-mcp-qa",
            &root(),
        )
        .await?;
    }
    mcp_oauth::revoke(&binding).await?;
    app.post(PATH)
        .header("authorization", &auth)
        .json(&call)
        .await
        .assert_status(401);
    Ok(())
}
#[laravel::test(app=provider_app)]
#[ignore = "explicit disposable real IdP acceptance after provider logout"]
async fn revoked_provider_token_is_denied(app: Application) -> laravel::Result<()> {
    let c = laravel::config().section::<McpOAuth>().clone();
    let settings = Settings::from_config(&c, true).unwrap();
    let token = read("access.token");
    assert!(settings.verify(&token).await.is_none());
    let user = User::factory().create().await?;
    let org = create_organization::execute(
        user.id,
        CreateOrganization {
            name: "Revoked IdP fixture".into(),
        },
    )
    .await?;
    mcp_oauth::bind(&settings.issuer, &read("subject"), user.id, &org, true).await?;
    app::mcp::tools::read_pilot::register_oauth();
    app.post(PATH)
        .header("authorization", format!("Bearer {token}"))
        .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .await
        .assert_status(401);
    Ok(())
}
