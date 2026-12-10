#![cfg(feature = "mcp-for-laravel-rust")]

use laravel::{Application, config::Env, testing::MakesHttpRequests};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

static MCP_AUTH_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

const RESOURCE: &str = "https://roxi.example.invalid/api/mcp/diagnostics";
const ISSUER: &str = "https://identity.example.invalid";
const PATH: &str = "/api/mcp/diagnostics";
const GOOD: &str = "Bearer fixture-verified-diagnostics";
const DENIED: &str = "Bearer fixture-verified-no-scope";

fn fixture_env() -> Env {
    Env::from_iter([
        ("APP_ENV", "testing"),
        ("APP_URL", "https://roxi.example.invalid"),
        ("APP_KEY", "base64:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA="),
        ("DB_CONNECTION", "postgres"),
        (
            "DATABASE_URL",
            "postgres://roxi_test:fixture@127.0.0.1:16432/roxi_remote_commander_testing",
        ),
        ("CACHE_STORE", "memory"),
        ("SESSION_DRIVER", "memory"),
        ("QUEUE_CONNECTION", "sync"),
        ("BROADCAST_CONNECTION", "discard"),
        ("MAIL_MAILER", "log"),
        ("OTEL_SDK_DISABLED", "true"),
        ("MCP_HTTP", "true"),
        ("MCP_ALLOW_WRITES", "false"),
        ("MCP_AUTHORIZATION_SERVERS", ISSUER),
        ("MCP_SCOPES", "diagnostics.read"),
    ])
}

fn request(method: &str, params: Value) -> Value {
    json!({"jsonrpc":"2.0","id":1,"method":method,"params":params})
}

#[tokio::test]
async fn isolated_http_resource_server_and_production_gate() {
    let _guard = MCP_AUTH_LOCK.lock().await;
    // Test-only verifier: simulated outcomes of upstream token validation.
    // Never use these tokens or this verifier in deployed application code.
    mcp::authenticate_with(|token| async move {
        match token.as_str() {
            "fixture-verified-diagnostics" => Some(mcp::Caller::new("fixture-user").allow(["diagnostics.read"])),
            "fixture-verified-no-scope" => Some(mcp::Caller::new("fixture-user-no-scope")),
            _ => None,
        }
    });
    // Intentionally bypass app::configure only inside the isolated test executable.
    let app = Application::configure()
        .replace_env(fixture_env())
        .with_auth(|auth, _| {
            auth.session::<laravel::model::Users<app::models::User>>();
        })
        .with_routing(|routing, _| {
            routing.web(app::routes::web::routes);
        })
        .with_providers(|providers| {
            providers.add(mcp::McpServiceProvider);
            providers.add(app::mcp::provider::RoxiMcpServiceProvider);
        })
        .create();
    let list = request("tools/list", json!({}));
    let call = request(
        "tools/call",
        json!({"name":"service_status","arguments":{"format":"summary"}}),
    );
    let missing = app.post(PATH).json(&list).await;
    missing
        .assert_status(401)
        .assert_header_contains("www-authenticate", "resource_metadata=");
    for token in [
        "fixture-expired",
        "fixture-wrong-audience",
        "fixture-wrong-issuer",
        "fixture-revoked",
        "fixture-invalid-signature",
    ] {
        app.post(PATH)
            .header("authorization", format!("Bearer {token}"))
            .json(&list)
            .await
            .assert_status(401);
    }
    app.post(PATH)
        .header("authorization", DENIED)
        .json(&call)
        .await
        .assert_status(403)
        .assert_header_contains("www-authenticate", "insufficient_scope");
    app.post(PATH)
        .header("authorization", GOOD)
        .header("origin", "https://untrusted.example.invalid")
        .json(&list)
        .await
        .assert_status(403);
    let default_list = app.post("/api/mcp").header("authorization", DENIED).json(&list).await;
    default_list.assert_ok();
    assert_eq!(default_list.json()["result"]["tools"], json!([]));
    let default_call = app
        .post("/api/mcp")
        .header("authorization", DENIED)
        .json(&call)
        .await
        .json();
    assert!(default_call.get("error").is_some() || default_call["result"]["isError"] == true);
    let metadata = app
        .get("/.well-known/oauth-protected-resource/api/mcp/diagnostics")
        .await;
    metadata.assert_ok();
    assert_eq!(metadata.json()["resource"], RESOURCE);
    assert_eq!(metadata.json()["authorization_servers"], json!([ISSUER]));
    assert_eq!(metadata.json()["scopes_supported"], json!(["diagnostics.read"]));
    let init = app
        .post(PATH)
        .header("authorization", GOOD)
        .json(request(
            "initialize",
            json!({"protocolVersion":"2025-11-25","capabilities":{},"clientInfo":{"name":"fixture","version":"1"}}),
        ))
        .await;
    init.assert_ok();
    assert_eq!(init.json()["result"]["protocolVersion"], "2025-11-25");
    let tools = app.post(PATH).header("authorization", GOOD).json(&list).await;
    tools.assert_ok();
    let body = tools.json();
    let tools = body["result"]["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["name"], "service_status");
    assert_eq!(tools[0]["annotations"]["readOnlyHint"], true);
    let result = app.post(PATH).header("authorization", GOOD).json(&call).await;
    result.assert_ok();
    assert_eq!(
        result.json()["result"]["structuredContent"]["remote_execution_enabled"],
        false
    );
    let unknown = app
        .post(PATH)
        .header("authorization", GOOD)
        .json(request("tools/call", json!({"name":"start_process","arguments":{}})))
        .await
        .json();
    assert!(unknown.get("error").is_some() || unknown["result"]["isError"] == true);
    let modern = app.post(PATH).header("authorization", GOOD)
        .header("mcp-protocol-version", "2026-07-28").header("mcp-method", "tools/list")
        .json(request("tools/list", json!({"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}))).await;
    modern.assert_ok();
    assert_eq!(modern.json()["result"]["tools"][0]["name"], "service_status");
    let mismatched = app.post(PATH).header("authorization", GOOD)
        .header("mcp-protocol-version", "2026-07-28").header("mcp-method", "tools/call")
        .json(request("tools/list", json!({"_meta":{"io.modelcontextprotocol/protocolVersion":"2026-07-28","io.modelcontextprotocol/clientCapabilities":{}}}))).await;
    mismatched.assert_status(400);
    // The production builder retains hard overrides regardless of provided environment.
    let gated = app::configure().replace_env(fixture_env()).create();
    gated
        .post(PATH)
        .header("authorization", GOOD)
        .json(&call)
        .await
        .assert_status(404);
    gated
        .post("/api/mcp/projects")
        .header("authorization", GOOD)
        .json(&list)
        .await
        .assert_status(404);
}

#[derive(Clone)]
struct SimulatedTokenRecord {
    subject: String,
    audience: String,
    scopes: Vec<String>,
    expires_at_epoch_secs: u64,
    revoked: bool,
}

#[derive(Clone, Default)]
struct SimulatedOAuthIdp {
    tokens: Arc<Mutex<BTreeMap<String, SimulatedTokenRecord>>>,
}

impl SimulatedOAuthIdp {
    fn now_secs() -> u64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs()
    }

    fn issue(&self, token: &str, subject: &str, audience: &str, scopes: &[&str], ttl_secs: i64) {
        let now = Self::now_secs();
        let expires_at_epoch_secs = if ttl_secs >= 0 {
            now.saturating_add(ttl_secs as u64)
        } else {
            now.saturating_sub((-ttl_secs) as u64)
        };
        self.tokens.lock().unwrap().insert(
            token.to_owned(),
            SimulatedTokenRecord {
                subject: subject.to_owned(),
                audience: audience.to_owned(),
                scopes: scopes.iter().map(|s| (*s).to_owned()).collect(),
                expires_at_epoch_secs,
                revoked: false,
            },
        );
    }

    fn revoke(&self, token: &str) {
        if let Some(record) = self.tokens.lock().unwrap().get_mut(token) {
            record.revoked = true;
        }
    }

    fn validate(&self, token: &str, expected_audience: &str) -> Option<mcp::Caller> {
        let now = Self::now_secs();
        let guard = self.tokens.lock().unwrap();
        let rec = guard.get(token)?;
        if rec.revoked || rec.expires_at_epoch_secs <= now || rec.audience != expected_audience {
            return None;
        }
        Some(mcp::Caller::new(rec.subject.clone()).allow(rec.scopes.iter().map(String::as_str)))
    }
}

#[tokio::test]
async fn simulated_oauth_idp_and_concurrent_multi_client_mcp_acceptance() {
    let _guard = MCP_AUTH_LOCK.lock().await;
    let idp = SimulatedOAuthIdp::default();
    let tok_a = "sim-oauth-client-a-token";
    let tok_b = "sim-oauth-client-b-token";
    let tok_expired = "sim-oauth-expired-token";
    let tok_wrong_aud = "sim-oauth-wrong-audience-token";

    idp.issue(tok_a, "client-a", RESOURCE, &["diagnostics.read"], 300);
    idp.issue(tok_b, "client-b", RESOURCE, &["diagnostics.read"], 300);
    idp.issue(tok_expired, "client-expired", RESOURCE, &["diagnostics.read"], -10);
    idp.issue(
        tok_wrong_aud,
        "client-wrong-aud",
        "https://other-service.example.invalid/mcp",
        &["diagnostics.read"],
        300,
    );

    let idp_verifier = idp.clone();
    mcp::authenticate_with(move |token| {
        let idp_verifier = idp_verifier.clone();
        async move { idp_verifier.validate(&token, RESOURCE) }
    });

    let app = Application::configure()
        .replace_env(fixture_env())
        .with_auth(|auth, _| {
            auth.session::<laravel::model::Users<app::models::User>>();
        })
        .with_routing(|routing, _| {
            routing.web(app::routes::web::routes);
        })
        .with_providers(|providers| {
            providers.add(mcp::McpServiceProvider);
            providers.add(app::mcp::provider::RoxiMcpServiceProvider);
        })
        .create();

    let list = request("tools/list", json!({}));
    let call = request(
        "tools/call",
        json!({"name":"service_status","arguments":{"format":"summary"}}),
    );

    // Concurrent multi-client requests on shared host both succeed.
    let (res_a_list, res_b_list, res_a_call, res_b_call) = tokio::join!(
        app.post(PATH)
            .header("authorization", format!("Bearer {tok_a}"))
            .json(&list),
        app.post(PATH)
            .header("authorization", format!("Bearer {tok_b}"))
            .json(&list),
        app.post(PATH)
            .header("authorization", format!("Bearer {tok_a}"))
            .json(&call),
        app.post(PATH)
            .header("authorization", format!("Bearer {tok_b}"))
            .json(&call),
    );
    res_a_list.assert_ok();
    res_b_list.assert_ok();
    res_a_call.assert_ok();
    res_b_call.assert_ok();
    assert_eq!(res_a_list.json()["result"]["tools"][0]["name"], "service_status");
    assert_eq!(
        res_b_call.json()["result"]["structuredContent"]["remote_execution_enabled"],
        false
    );

    // Expired and wrong-audience tokens are rejected.
    app.post(PATH)
        .header("authorization", format!("Bearer {tok_expired}"))
        .json(&list)
        .await
        .assert_status(401);
    app.post(PATH)
        .header("authorization", format!("Bearer {tok_wrong_aud}"))
        .json(&list)
        .await
        .assert_status(401);

    // Operational tool call remains rejected even with valid OAuth token.
    let forbidden_tool = app
        .post(PATH)
        .header("authorization", format!("Bearer {tok_a}"))
        .json(request("tools/call", json!({"name":"start_process","arguments":{}})))
        .await
        .json();
    assert!(forbidden_tool.get("error").is_some() || forbidden_tool["result"]["isError"] == true);

    // Revoking Client B immediately fences Client B without impacting Client A.
    idp.revoke(tok_b);
    let _ = Duration::from_millis(1);
    app.post(PATH)
        .header("authorization", format!("Bearer {tok_b}"))
        .json(&call)
        .await
        .assert_status(401);
    app.post(PATH)
        .header("authorization", format!("Bearer {tok_a}"))
        .json(&call)
        .await
        .assert_ok();
}
