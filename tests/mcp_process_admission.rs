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
fn process_mcp_app() -> Application {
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

#[laravel::test(app=process_mcp_app)]
async fn process_admission_has_separate_authority_and_no_dispatch(app: Application) -> laravel::Result<()> {
    use app::domains::{
        identity::actions::mcp_pilot,
        jobs::{
            actions::{create_intent, create_project_intent, get_project_job},
            dto::{
                intent::{CreateIntent, Operation},
                read_lease::OfferRow,
            },
        },
        projects::{
            actions::{manage_machine, manage_member},
            dto::context::{MachineContextInput, TargetSelector},
        },
        quota::actions::request_quota,
    };
    use serde_json::{Value, json};
    let owner = User::factory().create().await?;
    let sibling = User::factory().create().await?;
    let o = org(&owner, "Process admission QA").await?;
    let p = create_project::execute(owner.id, &o, "Process project").await?;
    let w = create_workspace::execute(owner.id, &o, &p, "Source").await?;
    let (d, session) = connected_device(&o, &owner, &"96".repeat(32)).await?;
    let b = manage_binding::create(owner.id, &o, &p, &w, &d, "/opt/process-qa").await?;
    let context = |environment: &str| MachineContextInput {
        device_id: d.clone(),
        alias: "dev".into(),
        machine_role: "development".into(),
        environment: environment.into(),
        description: None,
    };
    manage_machine::set(owner.id, &o, &p, context("testing")).await?;
    let process = mcp_pilot::issue_process(owner.id, &o, 600).await?;
    let ordinary = mcp_pilot::issue(owner.id, &o, true, 600).await?;
    let write = mcp_pilot::issue_mutation(owner.id, &o, 600).await?;
    let readonly = mcp_pilot::issue(owner.id, &o, false, 600).await?;
    let foreign_org = org(&owner, "Foreign process QA").await?;
    let foreign = mcp_pilot::issue_process(owner.id, &foreign_org, 600).await?;
    let sibling_id = sibling.id;
    db::query!("INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({o} AS uuid),{sibling_id},'member')").insert().await?;
    manage_member::set(owner.id, &o, &p, &sibling.id.to_string(), "developer").await?;
    manage_grant::set(owner.id, &o, &p, &b, &sibling.id.to_string(), "execute").await?;
    let sibling_token = mcp_pilot::issue_process(sibling.id, &o, 600).await?;
    app::mcp::tools::process_pilot::register();
    let endpoint = "/api/mcp/process-admission";
    let args = json!({"organization_id":o,"project":p,"machine":"dev","workspace":"Source","request_id":uuid::Uuid::new_v4().to_string(),"recipe":"workspace_probe_v1","cwd":".","runtime_ms":1000,"output_limit_bytes":4096});
    let rpc = |name: &str, args: Value| json!({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":name,"arguments":args}});
    let call = async |token: &str, name: &str, args: Value| {
        // Keep the app/router's poll stack separate from this integration fixture.
        laravel::task::spawn(std::future::IntoFuture::into_future(
            app.post(endpoint)
                .header("authorization", format!("Bearer {token}"))
                .json(rpc(name, args)),
        ))
        .await
        .unwrap()
    };
    let denied = |r: &laravel::testing::TestResponse| {
        assert!(!r.text().contains("pending_approval"), "unexpected admission");
        if r.status().as_u16() == 200 {
            let v = r.json();
            assert!(
                v.get("error").is_some() || v["result"]["isError"] == true,
                "unexpected successful reply: {v}"
            );
        }
    };
    let before = request_quota::own_usage(owner.id, &o).await?.used;
    app.post(endpoint)
        .json(rpc("start_process", args.clone()))
        .await
        .assert_status(404);
    manage_grant::set(owner.id, &o, &p, &b, &owner.id.to_string(), "read").await?;
    denied(&call(&process, "start_process", args.clone()).await);
    manage_grant::set(owner.id, &o, &p, &b, &owner.id.to_string(), "write").await?;
    denied(&call(&process, "start_process", args.clone()).await);
    manage_grant::set(owner.id, &o, &p, &b, &owner.id.to_string(), "execute").await?;
    for token in [&ordinary, &write, &readonly, &foreign] {
        denied(&call(token, "start_process", args.clone()).await);
    }
    for env in ["production", "staging", "other"] {
        manage_machine::set(owner.id, &o, &p, context(env)).await?;
        denied(&call(&process, "start_process", args.clone()).await);
    }
    manage_machine::set(owner.id, &o, &p, context("development")).await?;
    for (field, value) in [
        ("cwd", json!("../outside")),
        ("cwd", json!("/")),
        ("cwd", json!("a//b")),
        ("recipe", json!("unreviewed_recipe")),
        ("runtime_ms", json!(8001)),
        ("runtime_ms", json!(0)),
        ("output_limit_bytes", json!(32769)),
        ("output_limit_bytes", json!(0)),
        ("command", json!("unsupported")),
        ("argv", json!([])),
        ("env", json!({})),
        ("pid", json!(1)),
    ] {
        let mut bad = args.clone();
        bad[field] = value;
        denied(&call(&process, "start_process", bad).await);
    }
    let raw:Operation=serde_json::from_value(json!({"kind":"start_process","recipe":"workspace_probe_v1","cwd":".","runtime_ms":1000,"output_limit_bytes":4096})).unwrap();
    assert!(
        create_intent::execute(
            owner.id,
            &o,
            &p,
            CreateIntent {
                binding_id: b.clone(),
                request_id: uuid::Uuid::new_v4().to_string(),
                operation: raw.clone()
            }
        )
        .await
        .is_err()
    );
    let list = app
        .post(endpoint)
        .header("authorization", format!("Bearer {process}"))
        .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .await;
    list.assert_ok();
    let names = list.json()["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        names,
        [
            "start_process",
            "list_processes",
            "read_process_output",
            "get_job_status",
            "get_job_result",
            "cancel_job"
        ]
        .into_iter()
        .map(str::to_string)
        .collect()
    );
    // Existing read endpoint remains unchanged, even for the dedicated token.
    let read_list = app
        .post("/api/mcp/projects")
        .header("authorization", format!("Bearer {process}"))
        .json(json!({"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}))
        .await;
    read_list.assert_ok();
    assert!(
        !read_list.json()["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| matches!(
                t["name"].as_str(),
                Some("start_process" | "list_processes" | "read_process_output" | "write_file")
            ))
    );
    assert_eq!(request_quota::own_usage(owner.id, &o).await?.used, before);
    let response = call(&process, "start_process", args.clone()).await;
    response.assert_ok();
    let body = response.json();
    let intent = &body["result"]["structuredContent"]["intent"];
    assert_eq!(intent["state"], "pending_approval", "{body}");
    let job = intent["id"].as_str().unwrap().to_owned();
    assert_eq!(
        call(&process, "start_process", args.clone()).await.json()["result"]["structuredContent"]["intent"]["id"],
        job
    );
    let mut changed = args.clone();
    changed["runtime_ms"] = json!(2000);
    denied(&call(&process, "start_process", changed).await);
    assert_eq!(request_quota::own_usage(owner.id, &o).await?.used, before + 1);
    let status_args = json!({"organization_id":o,"project_id":p,"job_id":job});
    let output_args = json!({"organization_id":o,"project_id":p,"job_id":job,"stream":"stdout","max_bytes":8});
    let pending = call(&process, "read_process_output", output_args.clone()).await.json();
    let pending = &pending["result"]["structuredContent"];
    assert_eq!(pending["state"], "pending_approval");
    assert_eq!(pending["available"], false);
    assert_eq!(pending["eof"], false);
    assert!(pending["next_cursor"].is_null());
    denied(&call(&sibling_token, "read_process_output", output_args.clone()).await);
    denied(&call(&ordinary, "read_process_output", output_args.clone()).await);
    let ordinary_result = app
        .post("/api/mcp/projects")
        .header("authorization", format!("Bearer {ordinary}"))
        .json(rpc("get_job_result", status_args.clone()))
        .await;
    denied(&ordinary_result);
    let list_args = json!({"organization_id":o,"project_id":p});
    let listed = call(&process, "list_processes", list_args.clone()).await.json();
    assert_eq!(listed["result"]["structuredContent"]["execution_enabled"], false);
    assert_eq!(
        listed["result"]["structuredContent"]["requests"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let sibling_list = call(&sibling_token, "list_processes", list_args.clone()).await.json();
    assert_eq!(
        sibling_list["result"]["structuredContent"]["requests"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    denied(&call(&sibling_token, "get_job_status", status_args.clone()).await);
    denied(&call(&sibling_token, "cancel_job", status_args.clone()).await);
    let result = call(&process, "get_job_result", status_args.clone()).await.json();
    assert_eq!(
        result["result"]["structuredContent"]["status"]["state"],
        "pending_approval"
    );
    assert!(result["result"]["structuredContent"]["receipt"].is_null());
    // DB fence cannot be bypassed via old read lane, mutation lane, or
    // rewriting the accepted operation. Savepoints isolate expected failures.
    for kind in ["read_file", "write_file"] {
        assert!(db::transaction(async |tx|{
            db::query!(tx,"UPDATE remote_job_intents SET operation=jsonb_set(operation,'{{kind}}',to_jsonb(CAST({kind} AS text))) WHERE id=CAST({job} AS uuid)").update().await
        }).await.is_err());
    }
    for mutation in [false, true] {
        assert!(db::transaction(async |tx|{
            db::query!(tx,"UPDATE remote_job_intents SET state='claimed',dispatch_id=gen_random_uuid(),claimed_at=clock_timestamp(),lease_expires_at=clock_timestamp()+interval '120 seconds',managed_session_id=CAST({session} AS uuid),mutation_managed={mutation} WHERE id=CAST({job} AS uuid)").update().await
        }).await.is_err());
    }
    let row:OfferRow=db::query!("SELECT j.id::text AS id,j.organization_id::text AS organization_id,j.project_id::text AS project_id,b.workspace_id::text AS workspace_id,j.binding_id::text AS binding_id,j.device_id::text AS device_id,j.actor_id,b.requested_root,j.operation_digest,j.operation::text AS operation_json,d.public_key,j.state,j.dispatch_id::text AS dispatch_id FROM remote_job_intents j JOIN workspace_device_bindings b ON b.id=j.binding_id JOIN devices d ON d.id=j.device_id WHERE j.id=CAST({job} AS uuid)").select_one_as().await?.unwrap();
    assert!(row.offer().is_err());
    assert!(db::query!("SELECT dispatch_id IS NULL AND managed_session_id IS NULL AND receipt IS NULL AND mutation_commit_at IS NULL FROM remote_job_intents WHERE id=CAST({job} AS uuid)").scalar::<bool>().await?.unwrap());
    // Downgrading the current grant denies even existing process metadata.
    manage_grant::set(owner.id, &o, &p, &b, &owner.id.to_string(), "read").await?;
    denied(&call(&process, "get_job_status", status_args.clone()).await);
    denied(&call(&process, "read_process_output", output_args).await);
    assert!(get_project_job::status(owner.id, &o, &p, &job).await.is_err());
    assert_eq!(
        call(&process, "list_processes", list_args.clone()).await.json()["result"]["structuredContent"]["requests"]
            .as_array()
            .unwrap()
            .len(),
        0
    );
    manage_grant::set(owner.id, &o, &p, &b, &owner.id.to_string(), "execute").await?;
    for _ in 0..2 {
        let r = call(&process, "cancel_job", status_args.clone()).await.json();
        assert_eq!(r["result"]["structuredContent"]["state"], "cancelled", "{r}");
    }
    assert_eq!(db::query!("SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({job} AS uuid)").scalar::<String>().await?.unwrap(),"created,cancelled");
    assert!(
        db::transaction(async |tx| db::query!(
            tx,
            "UPDATE remote_job_intents SET state='pending_approval',finished_at=NULL WHERE id=CAST({job} AS uuid)"
        )
        .update()
        .await)
        .await
        .is_err()
    );
    assert_eq!(request_quota::own_usage(owner.id, &o).await?.used, before + 1);
    // Exact replay of the cancelled request returns its original immutable job.
    let retry = call(&process, "start_process", args.clone()).await.json();
    assert_eq!(retry["result"]["structuredContent"]["intent"]["state"], "cancelled");
    assert_eq!(retry["result"]["structuredContent"]["intent"]["id"], job);
    let credential = mcp_pilot::authenticate(&process).await?.unwrap().id;
    mcp_pilot::revoke(owner.id, &o, &credential).await?;
    call(&process, "start_process", args).await.assert_status(404);
    // Verify the domain rejects an offline target without charging a request.
    db::query!("UPDATE device_sessions SET closed_at=clock_timestamp(),close_reason='disconnected' WHERE id=CAST({session} AS uuid)")
        .update()
        .await?;
    assert!(
        create_project_intent::execute(
            owner.id,
            &o,
            &p,
            TargetSelector {
                machine: "dev".into(),
                workspace: Some(w)
            },
            uuid::Uuid::new_v4().to_string(),
            raw
        )
        .await
        .is_err()
    );
    assert_eq!(request_quota::own_usage(owner.id, &o).await?.used, before + 1);
    Ok(())
}

#[test]
fn process_contract_has_identical_hub_and_agent_encoding() {
    let input = serde_json::json!({"kind":"start_process","recipe":"workspace_probe_v1","cwd":"src","runtime_ms":1000,"output_limit_bytes":4096});
    let hub: app::domains::jobs::dto::intent::Operation = serde_json::from_value(input.clone()).unwrap();
    let agent: roxi_agent::jobs::process::ProcessRequest = serde_json::from_value(input).unwrap();
    hub.validate().unwrap();
    agent.validate().unwrap();
    assert_eq!(serde_json::to_vec(&hub).unwrap(), serde_json::to_vec(&agent).unwrap());
}

#[test]
fn manifest_contract_is_identical_at_both_boundaries() {
    use app::domains::jobs::dto::{intent::Operation, process as hub};
    use roxi_agent::jobs::process as runner;
    let input = serde_json::json!({"kind":"start_process","recipe":"workspace_manifest_check_v1","cwd":".","runtime_ms":1000,"output_limit_bytes":128});
    let h: Operation = serde_json::from_value(input.clone()).unwrap();
    let r: runner::ProcessRequest = serde_json::from_value(input.clone()).unwrap();
    h.validate().unwrap();
    r.validate().unwrap();
    assert_eq!(serde_json::to_vec(&h).unwrap(), serde_json::to_vec(&r).unwrap());
    for name in hub::MANIFEST_FILES {
        for state in hub::MANIFEST_STATES {
            assert_eq!(hub::manifest_record(name, state), runner::manifest_record(name, state));
        }
    }
    let report = hub::MANIFEST_FILES
        .iter()
        .zip(hub::MANIFEST_STATES)
        .map(|(n, s)| hub::manifest_record(n, s))
        .collect::<String>();
    assert_eq!(report.len(), 128);
    assert!(hub::valid_manifest_report(&report));
    assert!(runner::valid_manifest_report(&report));
    for text in [
        report[..127].to_owned(),
        report.replace("  valid", " broken"),
        report.replace("composer.json", "secret.txt   "),
    ] {
        assert!(!hub::valid_manifest_report(&text));
        assert!(!runner::valid_manifest_report(&text));
    }
    let mut invalid = input;
    invalid["output_limit_bytes"] = 127.into();
    assert!(
        serde_json::from_value::<Operation>(invalid.clone())
            .unwrap()
            .validate()
            .is_err()
    );
    assert!(
        serde_json::from_value::<runner::ProcessRequest>(invalid)
            .unwrap()
            .validate()
            .is_err()
    );
}

#[test]
fn executable_contract_is_versioned_and_matches_runner() {
    use app::domains::jobs::dto::intent::Operation;
    use roxi_agent::jobs::process::ProcessRequest;
    let input = serde_json::json!({"kind":"start_process","recipe":"workspace_executable_v1","cwd":".","runtime_ms":10000,"output_limit_bytes":32768,
        "executable":{"image":format!("sha256:{}","ab".repeat(32)),"entry":"/usr/bin/git","argv":["log","literal ; $(not-a-shell)","سلام"]}});
    let hub: Operation = serde_json::from_value(input.clone()).unwrap();
    let runner: ProcessRequest = serde_json::from_value(input.clone()).unwrap();
    hub.validate().unwrap();
    runner.validate().unwrap();
    assert_eq!(serde_json::to_vec(&hub).unwrap(), serde_json::to_vec(&runner).unwrap());
    for (field, value) in [
        ("cwd", serde_json::json!("subdir")),
        ("runtime_ms", serde_json::json!(10001)),
        ("output_limit_bytes", serde_json::json!(32769)),
        ("recipe", serde_json::json!("workspace_probe_v1")),
        ("executable", serde_json::Value::Null),
    ] {
        let mut bad = input.clone();
        bad[field] = value;
        assert!(
            serde_json::from_value::<Operation>(bad.clone())
                .unwrap()
                .validate()
                .is_err()
        );
        assert!(
            serde_json::from_value::<ProcessRequest>(bad)
                .unwrap()
                .validate()
                .is_err()
        );
    }
    for (field, value) in [
        ("image", serde_json::json!("latest")),
        ("entry", serde_json::json!("/usr/../bin/git")),
        ("argv", serde_json::json!(["bad\0arg"])),
    ] {
        let mut bad = input.clone();
        bad["executable"][field] = value;
        assert!(
            serde_json::from_value::<Operation>(bad.clone())
                .unwrap()
                .validate()
                .is_err()
        );
        assert!(
            serde_json::from_value::<ProcessRequest>(bad)
                .unwrap()
                .validate()
                .is_err()
        );
    }
}
