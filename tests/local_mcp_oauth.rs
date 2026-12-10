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
    let client = local_mcp::register_public_client("Local MCP fixture", &[REDIRECT.into()]).await?;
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
        consent
            .assert_ok()
            .assert_header("cache-control", "no-store")
            .assert_header("x-frame-options", "DENY")
            .assert_header("referrer-policy", "no-referrer");
        let page = consent.json();
        assert_eq!(page["client"]["name"], "Local MCP fixture");
        app.post("/oauth/authorize")
            .with_cookies_from(&login)
            .with_cookies_from(&consent)
            .header("sec-fetch-site", "cross-site")
            .header("accept", "application/json")
            .json(json!({"authorization":page["authorization"],"scopes":scopes}))
            .await
            .assert_status(419);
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
        assert_eq!(fields.get("iss").map(String::as_str), Some(origin.as_str()));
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
        let full_code = get_code(&["projects.read", "jobs.read", "jobs.submit", "jobs.cancel"]).await;
        let limited_code = get_code(&["projects.read", "jobs.read"]).await;
        let material = WireMaterial::new(&full_code, &limited_code, &verifier);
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

#[laravel::test(app=pilot)]
async fn reviewed_client_provisioning_and_revocation(app: Application) -> laravel::Result<()> {
    let origin = laravel::config().app.url.clone();
    let resource = format!("{origin}/api/mcp/projects");
    let user = User::factory().create().await?;
    let org = create_organization::execute(
        user.id,
        CreateOrganization {
            name: "Provisioning QA".into(),
        },
    )
    .await?;
    local_mcp::admit(user.id, &org, false).await?;
    for bad in [
        "http://client.example.invalid/callback",
        "https://client.example.invalid/*",
        "https://client.example.invalid/callback#fragment",
        "https://client.example.invalid/callback?query=1",
        "https://user@client.example.invalid/callback",
        "http://127.0.0.1/callback",
    ] {
        assert!(
            local_mcp::register_public_client("Rejected", &[bad.into()])
                .await
                .is_err()
        );
    }
    // Exercise a registered HTTPS callback without making a network request
    // to that callback; the returned redirect is inspected in the fixture.
    let https_redirect = "https://client.example.invalid/oauth/callback";
    let client =
        local_mcp::register_public_client("Reviewed test client", &[REDIRECT.into(), https_redirect.into()]).await?;

    app::mcp::tools::read_pilot::register_oauth();
    let verifier = "r".repeat(64);
    let url = authorize_url(&origin, &resource, &client, &verifier);
    let mut deny_url = reqwest::Url::parse(&url).unwrap();
    let mut params: Vec<_> = deny_url.query_pairs().into_owned().collect();
    params
        .iter_mut()
        .filter(|(k, _)| k == "redirect_uri")
        .for_each(|(_, v)| *v = https_redirect.into());
    deny_url.set_query(None);
    deny_url.query_pairs_mut().extend_pairs(params);
    let consent = app
        .get(deny_url.as_str())
        .acting_as(&user)
        .header("accept", "application/json")
        .await;
    consent.assert_ok();
    let refused = app
        .delete("/oauth/authorize")
        .acting_as(&user)
        .with_cookies_from(&consent)
        .json(json!({"authorization":consent.json()["authorization"]}))
        .await;
    refused.assert_ok();
    let callback = reqwest::Url::parse(refused.json()["redirect_to"].as_str().unwrap()).unwrap();
    assert_eq!(
        callback.origin().ascii_serialization(),
        "https://client.example.invalid"
    );
    assert_eq!(callback.path(), "/oauth/callback");
    let values: std::collections::BTreeMap<_, _> = callback.query_pairs().into_owned().collect();
    assert_eq!(values.get("error").map(String::as_str), Some("access_denied"));
    assert_eq!(values.get("iss").map(String::as_str), Some(origin.as_str()));
    assert_eq!(values.get("state").map(String::as_str), Some("fixture-state"));
    assert!(!values.contains_key("code"));
    let issue = async || -> String {
        let consent = app
            .get(&url)
            .acting_as(&user)
            .header("accept", "application/json")
            .await;
        consent.assert_ok();
        let page = consent.json();
        let answer=app.post("/oauth/authorize").acting_as(&user).with_cookies_from(&consent)
            .json(json!({"authorization":page["authorization"],"scopes":["projects.read","jobs.read","jobs.submit","jobs.cancel"]})).await;
        answer.assert_ok();
        let body = answer.json();
        let callback = reqwest::Url::parse(body["redirect_to"].as_str().unwrap()).unwrap();
        let code = callback
            .query_pairs()
            .find(|(k, _)| k == "code")
            .unwrap()
            .1
            .into_owned();
        let token = app
            .post("/oauth/token")
            .form([
                ("client_id", client.as_str()),
                ("grant_type", "authorization_code"),
                ("redirect_uri", REDIRECT),
                ("resource", resource.as_str()),
                ("code", code.as_str()),
                ("code_verifier", verifier.as_str()),
            ])
            .await;
        token.assert_ok();
        token.json()["access_token"].as_str().unwrap().to_owned()
    };
    let token = issue().await;
    let list = json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}});
    let response = app
        .post("/api/mcp/projects")
        .header("authorization", format!("Bearer {token}"))
        .json(&list)
        .await;
    response.assert_ok();
    assert_eq!(response.json()["result"]["tools"].as_array().unwrap().len(), 5);
    local_mcp::remove_public_client(&client).await?;
    app.post("/api/mcp/projects")
        .header("authorization", format!("Bearer {token}"))
        .json(&list)
        .await
        .assert_status(401);
    app.get(&url).acting_as(&user).await.assert_status(400);
    local_mcp::revoke_binding(user.id, &org).await?;
    assert!(local_mcp::binding(user.id).await?.is_none());
    assert!(local_mcp::admit(user.id, &org, true).await.is_err());
    Ok(())
}

struct WireMaterial(std::path::PathBuf);
impl Drop for WireMaterial {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
impl WireMaterial {
    fn new(full: &str, limited: &str, verifier: &str) -> Self {
        use std::os::unix::fs::DirBuilderExt;
        let directory = std::env::temp_dir().join(format!("roxi-local-oauth-wire-{}", uuid::Uuid::new_v4()));
        std::fs::DirBuilder::new().mode(0o700).create(&directory).unwrap();
        let material = Self(directory);
        let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()]).unwrap();
        let pem = format!(
            "-----BEGIN CERTIFICATE-----\n{}\n-----END CERTIFICATE-----\n",
            base64::engine::general_purpose::STANDARD.encode(cert.cert.der().as_ref())
        );
        let approved = serde_json::to_vec(&json!({"full":full,"limited":limited,"verifier":verifier})).unwrap();
        for (name, bytes) in [
            ("mcp-cert.der", cert.cert.der().as_ref()),
            ("mcp-key.der", cert.signing_key.serialize_der().as_slice()),
            ("ca.pem", pem.as_bytes()),
            ("approved-codes.json", approved.as_slice()),
        ] {
            std::fs::write(material.0.join(name), bytes).unwrap();
        }
        material
    }
}

#[laravel::test(app=pilot)]
async fn local_oauth_mutation_requires_explicit_account_scope_and_workspace_grant(
    app: Application,
) -> laravel::Result<()> {
    use app::domains::{projects::actions::manage_grant, quota::actions::request_quota};
    let origin = laravel::config().app.url.clone();
    let resource = format!("{origin}/api/mcp/projects");
    let user = User::factory().create().await?;
    let normal = User::factory().create().await?;
    let org = create_organization::execute(
        user.id,
        CreateOrganization {
            name: "OAuth mutation QA".into(),
        },
    )
    .await?;
    let normal_org = create_organization::execute(
        normal.id,
        CreateOrganization {
            name: "Ordinary OAuth QA".into(),
        },
    )
    .await?;
    let project = create_project::execute(user.id, &org, "Write source").await?;
    let workspace = fixture_project::workspace(&user, &org, &project).await?;
    let binding = laravel::db::query!(
        "SELECT id::text FROM workspace_device_bindings WHERE workspace_id=CAST({workspace} AS uuid)"
    )
    .scalar::<String>()
    .await?
    .unwrap();
    local_mcp::admit_mutation(user.id, &org).await?;
    local_mcp::admit(normal.id, &normal_org, true).await?;
    assert!(local_mcp::admit_mutation(normal.id, &normal_org).await.is_err());
    let client = local_mcp::register_public_client("Mutation consent fixture", &[REDIRECT.into()]).await?;
    app::mcp::tools::read_pilot::register_oauth();
    let metadata = app.get("/.well-known/oauth-protected-resource/api/mcp/projects").await;
    metadata.assert_ok();
    assert!(
        metadata.json()["scopes_supported"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == "files.write")
    );
    let verifier = "w".repeat(64);
    let url = authorize_url(&origin, &resource, &client, &verifier).replace("jobs.cancel", "jobs.cancel+files.write");
    let issue = async |actor: &User, scopes: &[&str]| -> String {
        let consent = app
            .get(&url)
            .acting_as(actor)
            .header("accept", "application/json")
            .await;
        consent.assert_ok();
        let page = consent.json();
        let approval = app
            .post("/oauth/authorize")
            .acting_as(actor)
            .with_cookies_from(&consent)
            .json(json!({"authorization":page["authorization"],"scopes":scopes}))
            .await;
        approval.assert_ok();
        let callback = reqwest::Url::parse(approval.json()["redirect_to"].as_str().unwrap()).unwrap();
        let code = callback
            .query_pairs()
            .find(|(k, _)| k == "code")
            .unwrap()
            .1
            .into_owned();
        let token = app
            .post("/oauth/token")
            .form([
                ("client_id", client.as_str()),
                ("grant_type", "authorization_code"),
                ("redirect_uri", REDIRECT),
                ("resource", resource.as_str()),
                ("code", code.as_str()),
                ("code_verifier", verifier.as_str()),
            ])
            .await;
        token.assert_ok();
        token.json()["access_token"].as_str().unwrap().to_owned()
    };
    let ordinary = issue(
        &normal,
        &[
            "projects.read",
            "jobs.read",
            "jobs.submit",
            "jobs.cancel",
            "files.write",
        ],
    )
    .await;
    let without_scope = issue(&user, &["projects.read", "jobs.read", "jobs.submit", "jobs.cancel"]).await;
    let with_scope = issue(
        &user,
        &[
            "projects.read",
            "jobs.read",
            "jobs.submit",
            "jobs.cancel",
            "files.write",
        ],
    )
    .await;
    let tools = async |token: &str| {
        let r = app
            .post("/api/mcp/projects")
            .header("authorization", format!("Bearer {token}"))
            .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
            .await;
        r.assert_ok();
        r.json()["result"]["tools"].clone()
    };
    for token in [&ordinary, &without_scope] {
        assert!(
            !tools(token)
                .await
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == "write_file")
        );
    }
    let available = tools(&with_scope).await;
    assert_eq!(available.as_array().unwrap().len(), 10);
    assert!(available.as_array().unwrap().iter().any(|t| {
        t["name"] == "edit_file"
            && t["securitySchemes"][0]["scopes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s == "files.write")
    }));
    let args = json!({"organization_id":org,"project":project,"machine":"dev","workspace":workspace,"request_id":uuid::Uuid::new_v4().to_string(),"path":"source.txt","content":"isolated OAuth mutation"});
    let call = async |token: &str| {
        let response = app
            .post("/api/mcp/projects")
            .header("authorization", format!("Bearer {token}"))
            .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"write_file","arguments":args}}))
            .await;
        response.assert_ok();
        response.json()
    };
    let denied = |body: serde_json::Value| assert!(body.get("error").is_some() || body["result"]["isError"] == true);
    let before = request_quota::own_usage(user.id, &org).await?.used;
    denied(call(&with_scope).await);
    manage_grant::set(user.id, &org, &project, &binding, &user.id.to_string(), "write").await?;
    denied(call(&without_scope).await);
    denied(call(&ordinary).await);
    let accepted = call(&with_scope).await;
    assert_eq!(
        accepted["result"]["structuredContent"]["intent"]["state"],
        "pending_approval"
    );
    assert!(!accepted.to_string().contains("isolated OAuth mutation"));
    assert_eq!(
        call(&with_scope).await["result"]["structuredContent"]["intent"]["id"],
        accepted["result"]["structuredContent"]["intent"]["id"]
    );
    assert_eq!(request_quota::own_usage(user.id, &org).await?.used, before + 1);
    app.post("/api/mcp/filesystem-mutations")
        .header("authorization", format!("Bearer {with_scope}"))
        .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .await
        .assert_status(404);
    local_mcp::revoke_binding(user.id, &org).await?;
    app.post("/api/mcp/projects")
        .header("authorization", format!("Bearer {with_scope}"))
        .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .await
        .assert_status(401);
    Ok(())
}
