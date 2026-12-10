#![cfg(feature = "mcp-for-laravel-rust")]
// MCP tool registration is process-global. Keep this privileged fixture in
// its own integration binary, independent of discovery-only fixtures.
use app::{
    domains::{
        organizations::{actions::create_organization, dto::organization::CreateOrganization},
        projects::actions::{create_project, create_workspace, manage_binding, manage_grant},
    },
    models::User,
};
use laravel::{db, testing::prelude::*};

async fn org(owner: &User, name: &str) -> laravel::Result<String> {
    create_organization::execute(owner.id, CreateOrganization { name: name.into() }).await
}
async fn device(org: &str, key: &str) -> laravel::Result<String> {
    let fp = key;
    Ok(db::query!("INSERT INTO devices(organization_id,display_name,public_key,public_key_fingerprint) VALUES(CAST({org} AS uuid),'Fixture host',{key},{fp}) RETURNING id::text").scalar::<String>().await?.unwrap())
}

async fn connected_device(org: &str, owner: &User, key: &str) -> laravel::Result<(String, String)> {
    let actor = owner.id;
    let installation=db::query!("INSERT INTO agent_installations(organization_id,reported_installation_id) VALUES(CAST({org} AS uuid),gen_random_uuid()) RETURNING id::text").scalar::<String>().await?.unwrap();
    let profile=db::query!("INSERT INTO agent_profiles(organization_id,installation_id,user_id,display_name) VALUES(CAST({org} AS uuid),CAST({installation} AS uuid),{actor},'Fixture profile') RETURNING id::text").scalar::<String>().await?.unwrap();
    let d = device(org, key).await?;
    db::query!(
        "UPDATE devices SET profile_id=CAST({profile} AS uuid),connection_generation=1 WHERE id=CAST({d} AS uuid)"
    )
    .update()
    .await?;
    let credential=db::query!("INSERT INTO device_credentials(organization_id,device_id,token_digest,expires_at) VALUES(CAST({org} AS uuid),CAST({d} AS uuid),{key},clock_timestamp()+interval '10 minutes') RETURNING id::text").scalar::<String>().await?.unwrap();
    let session=db::query!("INSERT INTO device_sessions(organization_id,device_id,credential_id,generation) VALUES(CAST({org} AS uuid),CAST({d} AS uuid),CAST({credential} AS uuid),1) RETURNING id::text").scalar::<String>().await?.unwrap();
    Ok((d, session))
}

#[cfg(feature = "mcp-for-laravel-rust")]
fn mutation_mcp_app() -> Application {
    app::testing::configure()
        .with_envs([
            ("APP_URL", "https://roxi.example.invalid"),
            ("MCP_HTTP", "true"),
            ("MCP_ALLOW_WRITES", "true"),
            ("MCP_TOKEN", ""),
            ("MCP_TOKENS", ""),
            ("MCP_AUTHORIZATION_SERVERS", ""),
            ("MCP_PATH", "/mcp"),
            ("ROXI_MCP_OAUTH_TEST_ENABLED", "false"),
        ])
        .create()
}

#[cfg(feature = "mcp-for-laravel-rust")]
#[laravel::test(app=mutation_mcp_app)]
async fn authenticated_mcp_mutation_intents_require_dedicated_scope_and_write_grant(
    app: Application,
) -> laravel::Result<()> {
    use app::domains::{
        identity::actions::mcp_pilot,
        projects::{actions::manage_machine, dto::context::MachineContextInput},
        quota::actions::request_quota,
    };
    use serde_json::{Value, json};
    let owner = User::factory().create().await?;
    let o = org(&owner, "MCP mutation QA").await?;
    let p = create_project::execute(owner.id, &o, "Source project").await?;
    let w = create_workspace::execute(owner.id, &o, &p, "Source").await?;
    let (d, _) = connected_device(&o, &owner, &"95".repeat(32)).await?;
    let b = manage_binding::create(owner.id, &o, &p, &w, &d, "/opt/mutation-mcp-qa").await?;
    manage_machine::set(
        owner.id,
        &o,
        &p,
        MachineContextInput {
            device_id: d,
            alias: "dev".into(),
            machine_role: "development".into(),
            environment: "testing".into(),
            description: None,
        },
    )
    .await?;
    let write_token = mcp_pilot::issue_mutation(owner.id, &o, 600).await?;
    let old_token = mcp_pilot::issue(owner.id, &o, true, 600).await?;
    let readonly = mcp_pilot::issue(owner.id, &o, false, 600).await?;
    let foreign_org = org(&owner, "Another org").await?;
    let foreign = mcp_pilot::issue_mutation(owner.id, &foreign_org, 600).await?;
    app::mcp::tools::mutation_pilot::register();
    let endpoint = "/api/mcp/filesystem-mutations";
    let args = json!({"organization_id":o,"project":p,"machine":"dev","workspace":"Source","request_id":uuid::Uuid::new_v4().to_string(),"path":"src/a.txt","content":"fixture-only-text"});
    let rpc = |name: &str, args: Value| json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}});
    let call = async |token: &str, name: &str, args: Value| {
        app.post(endpoint)
            .header("authorization", format!("Bearer {token}"))
            .json(rpc(name, args))
            .await
    };
    let denied = |response: &laravel::testing::TestResponse| {
        // Depending on whether the endpoint or tool denies, the transport
        // hides the endpoint or sends an RPC error. Never accept a structured pending intent.
        let body = response.text();
        assert!(!body.contains("pending_approval"));
    };
    let before = request_quota::own_usage(owner.id, &o).await?.used;
    app.post(endpoint)
        .json(rpc("write_file", args.clone()))
        .await
        .assert_status(404);
    manage_grant::set(owner.id, &o, &p, &b, &owner.id.to_string(), "read").await?;
    denied(&call(&write_token, "write_file", args.clone()).await);
    manage_grant::set(owner.id, &o, &p, &b, &owner.id.to_string(), "write").await?;
    for token in [&old_token, &readonly, &foreign] {
        denied(&call(token, "write_file", args.clone()).await);
    }
    let list = app
        .post(endpoint)
        .header("authorization", format!("Bearer {write_token}"))
        .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .await;
    list.assert_ok();
    assert!(
        list.json()["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["name"] == "write_file")
    );
    let first = call(&write_token, "write_file", args.clone()).await;
    first.assert_ok();
    let result = first.json();
    let job = result["result"]["structuredContent"]["intent"]["id"].as_str().unwrap();
    assert_eq!(
        result["result"]["structuredContent"]["intent"]["state"],
        "pending_approval"
    );
    assert!(!first.text().contains("fixture-only-text"));
    let retry = call(&write_token, "write_file", args.clone()).await;
    assert_eq!(retry.json()["result"]["structuredContent"]["intent"]["id"], job);
    let mut conflicting = args.clone();
    conflicting["content"] = json!("changed fixture");
    denied(&call(&write_token, "write_file", conflicting).await);
    let edit = json!({"organization_id":o,"project":p,"machine":"dev","workspace":"Source","request_id":uuid::Uuid::new_v4().to_string(),"path":"src/a.txt","expected_revision":"a".repeat(64),"old_text":"old","new_text":"new"});
    let edited = call(&write_token, "edit_file", edit).await;
    edited.assert_ok();
    assert_eq!(
        edited.json()["result"]["structuredContent"]["intent"]["state"],
        "pending_approval"
    );
    assert_eq!(request_quota::own_usage(owner.id, &o).await?.used, before + 2);
    let id = mcp_pilot::authenticate(&write_token).await?.unwrap().id;
    mcp_pilot::revoke(owner.id, &o, &id).await?;
    call(&write_token, "write_file", args).await.assert_status(404);
    Ok(())
}
