#![cfg(feature = "local-mcp-oauth")]
#[path = "fixtures/mcp_oauth_project.rs"]
mod fixture_project;

use app::{
    domains::{
        identity::actions::local_mcp,
        organizations::{actions::create_organization, dto::organization::CreateOrganization},
        projects::actions::{create_project, manage_grant, project_context},
    },
    models::User,
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use laravel::testing::prelude::*;
use serde_json::json;

const ORIGIN: &str = concat!("https", "://roxi-prod.example.invalid");
const RESOURCE: &str = concat!("https", "://roxi-prod.example.invalid/api/mcp/projects");
const REDIRECT: &str = concat!("http", "://127.0.0.1:49291/callback");
const PASSWORD: &str = "Strong-prod-opt-in-password-42!";

fn base_production_envs() -> [(&'static str, &'static str); 15] {
    [
        ("APP_ENV", "production"),
        ("APP_DEBUG", "false"),
        ("APP_URL", ORIGIN),
        ("BCRYPT_ROUNDS", "4"),
        ("BROADCAST_CONNECTION", "discard"),
        ("CACHE_STORE", "memory"),
        ("FEATURE_STORE", "memory"),
        ("INERTIA_SSR", "false"),
        ("MAIL_MAILER", "log"),
        ("OTEL_SDK_DISABLED", "true"),
        ("QUEUE_CONNECTION", "sync"),
        ("SEARCH_ENGINE", "database"),
        ("SESSION_DRIVER", "memory"),
        ("SMS_SENDER", "log"),
        ("WORKFLOW_STORE", "memory"),
    ]
}

fn production_default_app(database_url: &str) -> Application {
    app::configure()
        .for_testing(env!("CARGO_MANIFEST_DIR"))
        .with_envs(base_production_envs())
        .with_env("DATABASE_URL", database_url)
        .with_envs([
            ("ROXI_WEB_LOCAL_AUTH", "true"),
            ("ROXI_GOOGLE_ONLY", "false"),
            ("ROXI_PRODUCTION_OPERATIONS_ENABLED", "false"),
            ("ROXI_MCP_OAUTH_TEST_ENABLED", "false"),
            ("ROXI_MCP_LOCAL_OAUTH_TEST_ENABLED", "false"),
            ("MCP_HTTP", "false"),
            ("MCP_ALLOW_WRITES", "false"),
            ("MCP_TOKEN", ""),
            ("MCP_TOKENS", ""),
        ])
        .create()
}

fn production_opt_in_app(database_url: &str) -> Application {
    app::configure_production_local_oauth(app::configure().for_testing(env!("CARGO_MANIFEST_DIR")))
        .with_envs(base_production_envs())
        .with_env("DATABASE_URL", database_url)
        .with_envs([
            ("ROXI_WEB_LOCAL_AUTH", "true"),
            ("ROXI_GOOGLE_ONLY", "false"),
            ("GOOGLE_CLIENT_ID", ""),
            ("ROXI_PRODUCTION_OPERATIONS_ENABLED", "true"),
            ("ROXI_MCP_OAUTH_TEST_ENABLED", "false"),
            ("ROXI_MCP_LOCAL_OAUTH_TEST_ENABLED", "false"),
            ("MCP_TOKEN", ""),
            ("MCP_TOKENS", ""),
            ("MCP_PATH", "/mcp"),
            ("MCP_AUTHORIZATION_SERVERS", ORIGIN),
            ("ROXI_MCP_OAUTH_ISSUER", ORIGIN),
            ("ROXI_MCP_OAUTH_RESOURCE", RESOURCE),
        ])
        .create()
}

fn authorize_url(client: &str, verifier: &str) -> String {
    let challenge = URL_SAFE_NO_PAD.encode(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()).as_ref());
    let mut url = reqwest::Url::parse(&format!("{ORIGIN}/oauth/authorize")).unwrap();
    url.query_pairs_mut().extend_pairs([
        ("client_id", client),
        ("redirect_uri", REDIRECT),
        ("response_type", "code"),
        ("state", "prod-opt-in-state"),
        ("resource", RESOURCE),
        (
            "scope",
            "projects.read jobs.read jobs.submit jobs.cancel files.write process.request",
        ),
        ("code_challenge_method", "S256"),
        ("code_challenge", &challenge),
    ]);
    url.to_string()
}

async fn cleanup_slot() -> laravel::Result<()> {
    laravel::db::query!("DELETE FROM remote_job_intents").delete().await?;
    laravel::db::query!("DELETE FROM mcp_local_account_bindings")
        .delete()
        .await?;
    laravel::db::query!("DELETE FROM oauth_grants").delete().await?;
    laravel::db::query!("DELETE FROM api_tokens").delete().await?;
    laravel::db::query!("DELETE FROM oauth_clients").delete().await?;
    laravel::db::query!("DELETE FROM workspace_grants").delete().await?;
    laravel::db::query!("DELETE FROM workspace_device_bindings")
        .delete()
        .await?;
    laravel::db::query!("DELETE FROM project_machine_context")
        .delete()
        .await?;
    laravel::db::query!("DELETE FROM workspaces").delete().await?;
    laravel::db::query!("DELETE FROM project_memberships").delete().await?;
    laravel::db::query!("DELETE FROM projects").delete().await?;
    laravel::db::query!("DELETE FROM device_sessions").delete().await?;
    laravel::db::query!("DELETE FROM device_credentials").delete().await?;
    laravel::db::query!("DELETE FROM devices").delete().await?;
    laravel::db::query!("DELETE FROM agent_profiles").delete().await?;
    laravel::db::query!("DELETE FROM agent_installations").delete().await?;
    laravel::db::query!("DELETE FROM organization_memberships")
        .delete()
        .await?;
    laravel::db::query!("DELETE FROM organizations").delete().await?;
    laravel::db::query!("DELETE FROM users").delete().await?;
    Ok(())
}

fn migrator_app() -> Application {
    app::mcp::local_oauth::configure(app::testing::configure()).create()
}

#[laravel::test(app = migrator_app)]
async fn production_gate_is_fail_closed_by_default_and_opens_on_explicit_opt_in(
    _migrator: Application,
) -> laravel::Result<()> {
    let slot_db = laravel::db::query!("SELECT current_database()")
        .scalar::<String>()
        .await?
        .expect("slot database name");
    let base_url = std::env::var("DATABASE_URL").expect("isolated DATABASE_URL");
    let (prefix, _) = base_url.rsplit_once('/').expect("database URL path");
    let slot_url = format!("{prefix}/{slot_db}");

    // 1. Default production (ROXI_PRODUCTION_OPERATIONS_ENABLED=false) remains completely fail-closed.
    let closed = production_default_app(&slot_url);
    closed
        .scope(async || -> laravel::Result<()> {
            cleanup_slot().await?;
            assert!(!app::config::alpha_web::production_operations_enabled());
            assert!(!app::config::alpha_web::operations_enabled());
            assert!(!app::mcp::local_oauth::enabled());
            closed
                .get("/.well-known/oauth-authorization-server")
                .await
                .assert_status(404);
            closed
                .get("/.well-known/oauth-protected-resource/api/mcp/projects")
                .await
                .assert_status(404);
            closed
                .post("/api/mcp/projects")
                .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
                .await
                .assert_status(404);

            let user = laravel::model::create!(User::factory() { password: PASSWORD }).await?;
            let org = create_organization::execute(
                user.id,
                CreateOrganization {
                    name: "Closed prod org".into(),
                },
            )
            .await?;
            let project = create_project::execute(user.id, &org, "Closed prod project").await?;
            let _workspace = fixture_project::workspace(&user, &org, &project).await?;
            let closed_ctx = project_context::get(user.id, &org, &project).await?;
            assert!(!closed_ctx.supported_intent_operations.contains(&"list_directory"));
            assert!(!closed_ctx.supported_intent_operations.contains(&"read_multiple_files"));
            assert!(!closed_ctx.supported_intent_operations.contains(&"get_file_info"));
            assert!(!closed_ctx.supported_intent_operations.contains(&"get_repo_brief"));
            let binding = closed_ctx.machines[0].workspaces[0].binding_id.clone();
            let err = manage_grant::set(user.id, &org, &project, &binding, &user.id.to_string(), "write")
                .await
                .unwrap_err();
            assert_eq!(err.status().as_u16(), 404);
            cleanup_slot().await?;
            Ok(())
        })
        .await?;
    drop(closed);

    // 2. Explicit production opt-in enables local OAuth + unified MCP operational endpoint.
    let app = production_opt_in_app(&slot_url);
    app.scope(async || -> laravel::Result<()> {
        assert!(app::config::alpha_web::production_operations_enabled());
        assert!(app::config::alpha_web::operations_enabled());
        assert!(app::mcp::local_oauth::enabled());

        let metadata = app.get("/.well-known/oauth-authorization-server").await;
        metadata.assert_ok();
        assert_eq!(metadata.json()["issuer"], ORIGIN);

        let resource_meta = app.get("/.well-known/oauth-protected-resource/api/mcp/projects").await;
        resource_meta.assert_ok();
        assert_eq!(resource_meta.json()["resource"], RESOURCE);

        let user = laravel::model::create!(User::factory() { password: PASSWORD }).await?;
        let org = create_organization::execute(
            user.id,
            CreateOrganization {
                name: "Personal prod org".into(),
            },
        )
        .await?;
        let project = create_project::execute(user.id, &org, "Personal prod project").await?;
        let _workspace = fixture_project::workspace(&user, &org, &project).await?;
        let ctx = project_context::get(user.id, &org, &project).await?;
        assert!(ctx.supported_intent_operations.contains(&"list_directory"));
        assert!(ctx.supported_intent_operations.contains(&"read_multiple_files"));
        assert!(ctx.supported_intent_operations.contains(&"get_file_info"));
        assert!(ctx.supported_intent_operations.contains(&"get_repo_brief"));
        let binding_id = ctx.machines[0].workspaces[0].binding_id.clone();
        manage_grant::set(user.id, &org, &project, &binding_id, &user.id.to_string(), "write").await?;

        local_mcp::admit_full(user.id, &org).await?;
        let binding = local_mcp::binding(user.id).await?.expect("owner binding");
        assert!(binding.can_submit && binding.can_mutate && binding.can_request_process);

        let client = local_mcp::register_public_client("Personal MCP client", &[REDIRECT.into()]).await?;
        let verifier = "p".repeat(64);
        let url = authorize_url(&client, &verifier);

        let login = app
            .post("/login")
            .form([("email", user.email.as_str()), ("password", PASSWORD)])
            .await;
        login.assert_authenticated_as(&user);

        let consent = app
            .get(&url)
            .with_cookies_from(&login)
            .header("accept", "application/json")
            .await;
        consent.assert_ok();
        let page = consent.json();

        let approval = app
            .post("/oauth/authorize")
            .with_cookies_from(&login)
            .with_cookies_from(&consent)
            .json(json!({
                "authorization": page["authorization"],
                "scopes": [
                    "projects.read",
                    "jobs.read",
                    "jobs.submit",
                    "jobs.cancel",
                    "files.write",
                    "process.request"
                ]
            }))
            .await;
        approval.assert_ok();
        let callback = reqwest::Url::parse(approval.json()["redirect_to"].as_str().expect("consent redirect")).unwrap();
        let code = callback
            .query_pairs()
            .find_map(|(k, v)| (k == "code").then(|| v.into_owned()))
            .expect("authorization code");

        let token_resp = app
            .post("/oauth/token")
            .form([
                ("client_id", client.as_str()),
                ("grant_type", "authorization_code"),
                ("redirect_uri", REDIRECT),
                ("resource", RESOURCE),
                ("code", code.as_str()),
                ("code_verifier", verifier.as_str()),
            ])
            .await;
        token_resp.assert_ok();
        let access_token = token_resp.json()["access_token"].as_str().unwrap().to_owned();

        // No manual register_oauth() call: RoxiMcpServiceProvider::register auto-registered the full endpoint.
        let list = app
            .post("/api/mcp/projects")
            .header("authorization", format!("Bearer {access_token}"))
            .header("accept", "application/json, text/event-stream")
            .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
            .await;
        list.assert_ok();
        let body = list.json();
        let names: Vec<&str> = body["result"]["tools"]
            .as_array()
            .expect("tools array")
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        for expected in [
            "list_projects",
            "read_file",
            "read_multiple_files",
            "get_file_info",
            "get_repo_brief",
            "get_code_outline",
            "read_symbol",
            "list_directory",
            "write_file",
            "edit_file",
            "apply_batch_edits",
            "start_process",
            "read_process_output",
            "kill_process",
            "run_verify",
            "git_smart_diff",
            "git_checkpoint",
            "patch_and_verify",
            "query_output",
            "compare_machines",
            "inspect_service",
        ] {
            assert!(names.contains(&expected), "missing tool {expected} in {names:?}");
        }
        local_mcp::remove_public_client(&client).await?;
        cleanup_slot().await?;
        Ok(())
    })
    .await?;
    Ok(())
}
