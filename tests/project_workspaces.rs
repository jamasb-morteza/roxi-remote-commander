use app::{
    domains::{
        organizations::{
            actions::{create_organization, remove_member},
            dto::organization::CreateOrganization,
        },
        projects::{
            actions::{
                create_project, create_workspace, list_projects, manage_binding, manage_grant, manage_member,
                show_project,
            },
            policies::project,
        },
    },
    models::User,
};
use laravel::{db, testing::prelude::*};

async fn org(owner: &User, name: &str) -> laravel::Result<String> {
    create_organization::execute(owner.id, CreateOrganization { name: name.into() }).await
}
async fn member(org: &str, user: &User) -> laravel::Result<()> {
    let id = user.id;
    db::query!(
        "INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({org} AS uuid),{id},'member')"
    )
    .insert()
    .await?;
    Ok(())
}
async fn device(org: &str, key: &str) -> laravel::Result<String> {
    let fp = key;
    Ok(db::query!("INSERT INTO devices(organization_id,display_name,public_key,public_key_fingerprint) VALUES(CAST({org} AS uuid),'Fixture host',{key},{fp}) RETURNING id::text").scalar::<String>().await?.unwrap())
}

#[laravel::test]
async fn projects_are_explicit_and_independent_on_one_host(app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let outsider = User::factory().create().await?;
    let o = org(&owner, "Shared org").await?;
    member(&o, &a).await?;
    member(&o, &b).await?;
    let p = create_project::execute(owner.id, &o, "Project A").await?;
    let q = create_project::execute(owner.id, &o, "Project B").await?;
    assert!(create_project::execute(a.id, &o, "Unauthorized").await.is_err());
    let a_id = a.id.to_string();
    let b_id = b.id.to_string();
    manage_member::set(owner.id, &o, &p, &a_id, "developer").await?;
    manage_member::set(owner.id, &o, &q, &b_id, "developer").await?;
    assert!(
        manage_member::set(owner.id, &o, &p, &outsider.id.to_string(), "developer")
            .await
            .is_err()
    );
    assert!(manage_member::set(a.id, &o, &p, &b_id, "developer").await.is_err());
    let w = create_workspace::execute(owner.id, &o, &p, "Source A").await?;
    let x = create_workspace::execute(owner.id, &o, &q, "Source B").await?;
    let d = device(&o, &"ab".repeat(32)).await?;
    let (ba, bb) = tokio::join!(
        manage_binding::create(owner.id, &o, &p, &w, &d, "/opt/fixture-a"),
        manage_binding::create(owner.id, &o, &q, &x, &d, "/opt/fixture-b")
    );
    let ba = ba?;
    let bb = bb?;
    manage_grant::set(owner.id, &o, &p, &ba, &a_id, "execute").await?;
    manage_grant::set(owner.id, &o, &q, &bb, &b_id, "execute").await?;
    assert!(!project::has_active_execution_grant(a.id, &o, &p, &ba));
    assert_eq!(list_projects::execute(a.id, &o).await?.len(), 1);
    assert_eq!(list_projects::execute(b.id, &o).await?.len(), 1);
    assert_eq!(show_project::execute(a.id, &o, &p).await?.bindings.len(), 1);
    assert!(show_project::execute(a.id, &o, &q).await.is_err());
    assert!(
        manage_grant::set(owner.id, &o, &p, &ba, &b_id, "execute")
            .await
            .is_err()
    );
    app.get(format!("/organizations/{o}/projects/{p}"))
        .acting_as(&a)
        .await
        .assert_ok();
    app.get(format!("/organizations/{o}/projects/{q}"))
        .acting_as(&a)
        .await
        .assert_status(404);
    app.get(format!("/organizations/{o}/projects/{p}"))
        .acting_as(&outsider)
        .await
        .assert_status(404);
    manage_binding::revoke(owner.id, &o, &p, &ba).await?;
    assert_eq!(show_project::execute(b.id, &o, &q).await?.bindings[0].state, "pending");
    Ok(())
}

#[laravel::test]
async fn cross_tenant_and_cross_project_foreign_keys_reject_mismatch(_app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let other = User::factory().create().await?;
    let o = org(&owner, "A").await?;
    let z = org(&other, "B").await?;
    let p = create_project::execute(owner.id, &o, "P").await?;
    let q = create_project::execute(owner.id, &o, "Q").await?;
    let w = create_workspace::execute(owner.id, &o, &p, "W").await?;
    let foreign = device(&z, &"cd".repeat(32)).await?;
    let d = device(&o, &"ef".repeat(32)).await?;
    assert!(
        manage_binding::create(owner.id, &o, &p, &w, &foreign, "/opt/a")
            .await
            .is_err()
    );
    assert!(
        manage_binding::create(owner.id, &o, &q, &w, &d, "/opt/a")
            .await
            .is_err()
    );
    for path in ["/", "//", "/opt/../etc", "relative", "/opt/\nfixture"] {
        assert!(manage_binding::create(owner.id, &o, &p, &w, &d, path).await.is_err());
    }
    assert!(db::query!("INSERT INTO workspace_device_bindings(organization_id,project_id,workspace_id,device_id,requested_root) VALUES(CAST({o} AS uuid),CAST({p} AS uuid),CAST({w} AS uuid),CAST({foreign} AS uuid),'/opt/a')").insert().await.is_err());
    assert!(db::query!("INSERT INTO workspace_device_bindings(organization_id,project_id,workspace_id,device_id,requested_root) VALUES(CAST({o} AS uuid),CAST({q} AS uuid),CAST({w} AS uuid),CAST({d} AS uuid),'/opt/a')").insert().await.is_err());
    Ok(())
}

#[laravel::test]
async fn role_change_and_membership_removal_clear_grants(_app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let a = User::factory().create().await?;
    let o = org(&owner, "Org").await?;
    member(&o, &a).await?;
    let p = create_project::execute(owner.id, &o, "P").await?;
    let w = create_workspace::execute(owner.id, &o, &p, "W").await?;
    let d = device(&o, &"12".repeat(32)).await?;
    let b = manage_binding::create(owner.id, &o, &p, &w, &d, "/opt/a").await?;
    let aid = a.id.to_string();
    manage_member::set(owner.id, &o, &p, &aid, "developer").await?;
    manage_grant::set(owner.id, &o, &p, &b, &aid, "execute").await?;
    manage_member::set(owner.id, &o, &p, &aid, "viewer").await?;
    assert!(show_project::execute(a.id, &o, &p).await?.grants.is_empty());
    assert!(manage_grant::set(owner.id, &o, &p, &b, &aid, "execute").await.is_err());
    manage_grant::set(owner.id, &o, &p, &b, &aid, "read").await?;
    assert_eq!(show_project::execute(a.id, &o, &p).await?.grants.len(), 1);
    remove_member::execute(owner.id, &o, a.id as i64).await?;
    assert!(show_project::execute(a.id, &o, &p).await.is_err());
    assert!(show_project::execute(owner.id, &o, &p).await?.grants.is_empty());
    assert!(
        manage_member::remove(owner.id, &o, &p, &owner.id.to_string())
            .await
            .is_err()
    );
    Ok(())
}

#[laravel::test]
async fn project_http_routes_enforce_verified_owner(app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let user = User::factory().unverified().create().await?;
    let o = org(&owner, "O").await?;
    let route = format!("/organizations/{o}/projects");
    app.post(&route)
        .form([("name", "Guest")])
        .await
        .assert_redirect_to("/login");
    app.post(&route)
        .acting_as(&user)
        .form([("name", "Denied")])
        .await
        .assert_status(404);
    app.post(&route)
        .acting_as(&owner)
        .form([("name", "HTTP Project")])
        .await
        .assert_redirect();
    let p = list_projects::execute(owner.id, &o).await?.pop().unwrap();
    let base = format!("/organizations/{o}/projects/{}", p.id);
    app.post(format!("{base}/workspaces"))
        .acting_as(&owner)
        .form([("name", "Source")])
        .await
        .assert_redirect_to(&base);
    app.get(&base).acting_as(&owner).await.assert_ok();
    Ok(())
}

#[laravel::test]
async fn read_intent_is_scoped_durable_idempotent_and_never_dispatched(_app: Application) -> laravel::Result<()> {
    use app::domains::jobs::{
        actions::{cancel_intent, create_intent, list_intents},
        dto::intent::{CreateIntent, Operation},
    };
    let owner = User::factory().create().await?;
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let o = org(&owner, "Intent org").await?;
    member(&o, &a).await?;
    member(&o, &b).await?;
    let p = create_project::execute(owner.id, &o, "Intent project").await?;
    let w = create_workspace::execute(owner.id, &o, &p, "Fixture").await?;
    let d = device(&o, &"31".repeat(32)).await?;
    let binding = manage_binding::create(owner.id, &o, &p, &w, &d, "/opt/fixture").await?;
    for u in [&a, &b] {
        manage_member::set(owner.id, &o, &p, &u.id.to_string(), "developer").await?;
    }
    let input = CreateIntent {
        binding_id: binding.clone(),
        request_id: "12345678-4321-4321-8321-123456789abc".into(),
        operation: Operation::ReadFile {
            path: "src/lib.rs".into(),
            offset: None,
            length: None,
        },
    };
    assert!(create_intent::execute(a.id, &o, &p, input.clone()).await.is_err());
    manage_grant::set(owner.id, &o, &p, &binding, &a.id.to_string(), "read").await?;
    let first = create_intent::execute(a.id, &o, &p, input.clone()).await?;
    assert_eq!(first.state, "pending_approval");
    let repeat = create_intent::execute(a.id, &o, &p, input.clone()).await?;
    assert_eq!(first.id, repeat.id);
    let mut changed = input.clone();
    changed.operation = Operation::ReadFile {
        path: "README.md".into(),
        offset: None,
        length: None,
    };
    assert!(create_intent::execute(a.id, &o, &p, changed).await.is_err());
    let mut invalid = input.clone();
    invalid.operation = Operation::ReadFile {
        path: "../secret".into(),
        offset: None,
        length: None,
    };
    assert!(create_intent::execute(a.id, &o, &p, invalid).await.is_err());
    assert!(create_intent::execute(b.id, &o, &p, input.clone()).await.is_err());
    assert!(list_intents::execute(b.id, &o, &p).await?.is_empty());
    assert!(cancel_intent::execute(b.id, &o, &p, &first.id).await.is_err());
    cancel_intent::execute(a.id, &o, &p, &first.id).await?;
    cancel_intent::execute(a.id, &o, &p, &first.id).await?;
    assert_eq!(
        create_intent::execute(a.id, &o, &p, input.clone()).await?.state,
        "cancelled"
    );
    assert_eq!(list_intents::execute(a.id, &o, &p).await?.len(), 1);
    let id = &first.id;
    assert_eq!(
        db::query!("SELECT count(*) FROM remote_job_intent_events WHERE intent_id=CAST({id} AS uuid)")
            .scalar::<i64>()
            .await?,
        Some(2)
    );
    assert!(!project::has_active_execution_grant(a.id, &o, &p, &binding));
    manage_binding::revoke(owner.id, &o, &p, &binding).await?;
    assert!(create_intent::execute(a.id, &o, &p, input).await.is_err());
    Ok(())
}

#[laravel::test]
async fn job_request_panel_enforces_membership_and_explicit_grants(app: Application) -> laravel::Result<()> {
    use app::domains::jobs::actions::list_intents;
    let owner = User::factory().create().await?;
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let o = org(&owner, "Job panel fixture").await?;
    member(&o, &a).await?;
    member(&o, &b).await?;
    let p = create_project::execute(owner.id, &o, "Project").await?;
    manage_member::set(owner.id, &o, &p, &a.id.to_string(), "developer").await?;
    let w = create_workspace::execute(owner.id, &o, &p, "Source").await?;
    let d = device(&o, &"35".repeat(32)).await?;
    let binding = manage_binding::create(owner.id, &o, &p, &w, &d, "/opt/fixture").await?;
    let path = format!("/organizations/{o}/projects/{p}/jobs");
    let form = [
        ("binding_id", binding.as_str()),
        ("request_id", "12345678-4321-4321-8321-123456789abc"),
        ("path", "src/lib.rs"),
    ];
    app.get(&path).await.assert_redirect_to("/login");
    app.get(&path).acting_as(&b).await.assert_status(404);
    app.post(&path).acting_as(&a).form(form).await.assert_status(404);
    manage_grant::set(owner.id, &o, &p, &binding, &a.id.to_string(), "read").await?;
    app.post(&path).acting_as(&a).form(form).await.assert_redirect_to(&path);
    app.get(&path).acting_as(&a).await.assert_ok();
    let rows = list_intents::execute(a.id, &o, &p).await?;
    assert_eq!(rows.len(), 1);
    let cancel = format!("{path}/{}/cancel", rows[0].id);
    app.post(&cancel).acting_as(&b).await.assert_status(404);
    app.post(&cancel).acting_as(&a).await.assert_redirect_to(&path);
    assert_eq!(list_intents::execute(a.id, &o, &p).await?[0].state, "cancelled");
    Ok(())
}

#[laravel::test]
async fn request_quota_counts_only_admitted_logical_requests_and_is_account_scoped(
    app: Application,
) -> laravel::Result<()> {
    use app::domains::{
        jobs::{
            actions::{cancel_intent, create_intent},
            dto::intent::{CreateIntent, Operation},
        },
        quota::actions::request_quota,
    };
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let outsider = User::factory().create().await?;
    let o = org(&a, "Quota A").await?;
    let other = org(&a, "Quota B").await?;
    member(&o, &b).await?;
    let p = create_project::execute(a.id, &o, "P").await?;
    let q = create_project::execute(a.id, &o, "Q").await?;
    let w = create_workspace::execute(a.id, &o, &p, "W").await?;
    let x = create_workspace::execute(a.id, &o, &q, "X").await?;
    let d = device(&o, &"71".repeat(32)).await?;
    let binding = manage_binding::create(a.id, &o, &p, &w, &d, "/opt/quota-a").await?;
    let second = manage_binding::create(a.id, &o, &q, &x, &d, "/opt/quota-b").await?;
    for (project, binding) in [(&p, &binding), (&q, &second)] {
        manage_grant::set(a.id, &o, project, binding, &a.id.to_string(), "read").await?;
    }
    manage_member::set(a.id, &o, &p, &b.id.to_string(), "developer").await?;
    manage_grant::set(a.id, &o, &p, &binding, &b.id.to_string(), "read").await?;
    let input = |binding: &str, n: u64| CreateIntent {
        binding_id: binding.into(),
        request_id: format!("12345678-4321-4321-8321-{n:012x}"),
        operation: Operation::ReadFile {
            path: "src/lib.rs".into(),
            offset: None,
            length: None,
        },
    };
    let initial = request_quota::own_usage(a.id, &o).await?;
    assert_eq!((initial.used, initial.remaining), (0, None));
    assert!(request_quota::own_usage(outsider.id, &o).await.is_err());
    assert!(request_quota::configure(&o, outsider.id, Some(3), "day").await.is_err());
    assert!(request_quota::configure(&o, a.id, Some(-1), "day").await.is_err());
    assert!(request_quota::configure(&o, a.id, Some(2), "hour").await.is_err());
    request_quota::configure(&o, a.id, Some(2), "day").await?;
    assert!(
        create_intent::execute(outsider.id, &o, &p, input(&binding, 1))
            .await
            .is_err()
    );
    let mut invalid = input(&binding, 1);
    invalid.operation = Operation::ReadFile {
        path: "../secret".into(),
        offset: None,
        length: None,
    };
    assert!(create_intent::execute(a.id, &o, &p, invalid).await.is_err());
    let first = create_intent::execute(a.id, &o, &p, input(&binding, 1)).await?;
    assert_eq!(
        create_intent::execute(a.id, &o, &p, input(&binding, 1)).await?.id,
        first.id
    );
    let mut mismatch = input(&binding, 1);
    mismatch.operation = Operation::ReadFile {
        path: "other".into(),
        offset: None,
        length: None,
    };
    assert_eq!(
        create_intent::execute(a.id, &o, &p, mismatch)
            .await
            .unwrap_err()
            .status()
            .as_u16(),
        409
    );
    create_intent::execute(a.id, &o, &q, input(&second, 2)).await?;
    let usage = request_quota::own_usage(a.id, &o).await?;
    assert_eq!((usage.used, usage.remaining), (2, Some(0)));
    let err = create_intent::execute(a.id, &o, &q, input(&second, 3))
        .await
        .unwrap_err();
    assert_eq!(err.status().as_u16(), 429);
    assert!(err.to_string().contains("request_quota_exhausted"));
    // Replays still succeed when quota is exhausted; cancellation does not refund.
    cancel_intent::execute(a.id, &o, &p, &first.id).await?;
    assert_eq!(
        create_intent::execute(a.id, &o, &p, input(&binding, 1)).await?.id,
        first.id
    );
    assert_eq!(request_quota::own_usage(a.id, &o).await?.used, 2);
    create_intent::execute(b.id, &o, &p, input(&binding, 1)).await?;
    assert_eq!(request_quota::own_usage(b.id, &o).await?.used, 1);
    assert_eq!(request_quota::own_usage(a.id, &other).await?.used, 0);
    let path = format!("/organizations/{o}/projects/{q}/jobs");
    let denied = input(&second, 4);
    app.post(&path)
        .acting_as(&a)
        .form([
            ("binding_id", denied.binding_id.as_str()),
            ("request_id", denied.request_id.as_str()),
            ("path", "src/lib.rs"),
        ])
        .await
        .assert_status(429);
    app.get(&path).acting_as(&a).await.assert_ok();
    assert_eq!(request_quota::own_usage(a.id, &o).await?.used, 2);
    request_quota::configure(&o, a.id, None, "week").await?;
    assert_eq!(request_quota::own_usage(a.id, &o).await?.remaining, None);
    create_intent::execute(a.id, &o, &q, input(&second, 3)).await?;
    assert_eq!(request_quota::own_usage(a.id, &o).await?.used, 3);
    request_quota::configure(&o, a.id, Some(0), "month").await?;
    assert_eq!(request_quota::own_usage(a.id, &o).await?.remaining, Some(0));
    Ok(())
}

#[laravel::test]
async fn request_quota_calendar_windows_use_utc_and_existing_ledger(_app: Application) -> laravel::Result<()> {
    use app::domains::{
        jobs::{
            actions::create_intent,
            dto::intent::{CreateIntent, Operation},
        },
        quota::{actions::request_quota, dto::usage::Usage},
    };
    let a = User::factory().create().await?;
    let o = org(&a, "Calendar").await?;
    let p = create_project::execute(a.id, &o, "P").await?;
    let w = create_workspace::execute(a.id, &o, &p, "W").await?;
    let d = device(&o, &"72".repeat(32)).await?;
    let binding = manage_binding::create(a.id, &o, &p, &w, &d, "/opt/calendar").await?;
    manage_grant::set(a.id, &o, &p, &binding, &a.id.to_string(), "read").await?;
    let j = create_intent::execute(
        a.id,
        &o,
        &p,
        CreateIntent {
            binding_id: binding,
            request_id: "12345678-4321-4321-8321-000000000001".into(),
            operation: Operation::ReadFile {
                path: "README.md".into(),
                offset: None,
                length: None,
            },
        },
    )
    .await?;
    let id = &j.id;
    db::query!("UPDATE remote_job_intents SET created_at='2026-12-06T23:59:59.999999Z' WHERE id=CAST({id} AS uuid)")
        .update()
        .await?;
    let actor = a.id;
    for (window, at, used, start, end) in [
        (
            "day",
            "2026-12-06T23:59:59.999999Z",
            1,
            "2026-12-06T00:00:00Z",
            "2026-12-07T00:00:00Z",
        ),
        (
            "day",
            "2026-12-07T00:00:00Z",
            0,
            "2026-12-07T00:00:00Z",
            "2026-12-08T00:00:00Z",
        ),
        (
            "week",
            "2026-12-07T00:00:00Z",
            0,
            "2026-12-07T00:00:00Z",
            "2026-12-14T00:00:00Z",
        ),
        (
            "month",
            "2026-12-31T23:59:59Z",
            1,
            "2026-12-01T00:00:00Z",
            "2027-01-01T00:00:00Z",
        ),
        (
            "month",
            "2027-01-01T00:00:00Z",
            0,
            "2027-01-01T00:00:00Z",
            "2027-02-01T00:00:00Z",
        ),
    ] {
        request_quota::configure(&o, actor, Some(5), window).await?;
        let usage: Usage = db::query!(
            "SELECT * FROM roxi_request_quota_snapshot(CAST({o} AS uuid),{actor},CAST({at} AS timestamptz))"
        )
        .select_one_as()
        .await?
        .unwrap();
        assert_eq!((usage.used, usage.remaining), (used, Some(5 - used)));
        assert_eq!((usage.window_start.as_str(), usage.resets_at.as_str()), (start, end));
    }
    Ok(())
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

#[laravel::test]
async fn project_context_routes_two_machines_with_explicit_grants_and_no_fallback(
    app: Application,
) -> laravel::Result<()> {
    use app::domains::{
        jobs::{actions::create_project_intent, dto::intent::Operation},
        projects::{
            actions::{manage_machine, project_context},
            dto::context::{MachineContextInput, TargetSelector},
        },
        quota::actions::request_quota,
    };
    let owner = User::factory().create().await?;
    let developer = User::factory().create().await?;
    let outsider = User::factory().create().await?;
    let unverified = User::factory().unverified().create().await?;
    let o = org(&owner, "Multi-machine").await?;
    let other = org(&outsider, "Other org").await?;
    member(&o, &developer).await?;
    member(&o, &unverified).await?;
    let p = create_project::execute(owner.id, &o, "Roxi fixture").await?;
    let q = create_project::execute(owner.id, &o, "Other project").await?;
    let duplicate = create_project::execute(owner.id, &o, "Roxi fixture").await?;
    let actor = developer.id;
    manage_member::set(owner.id, &o, &p, &actor.to_string(), "developer").await?;
    let w = create_workspace::execute(owner.id, &o, &p, "Source").await?;
    let x = create_workspace::execute(owner.id, &o, &p, "Database").await?;
    let another = create_workspace::execute(owner.id, &o, &q, "Source").await?;
    let (a, sa) = connected_device(&o, &owner, &"81".repeat(32)).await?;
    let (b, sb) = connected_device(&o, &owner, &"82".repeat(32)).await?;
    let foreign = device(&other, &"83".repeat(32)).await?;
    let ba = manage_binding::create(owner.id, &o, &p, &w, &a, "/opt/app").await?;
    let bb = manage_binding::create(owner.id, &o, &p, &x, &b, "/opt/db").await?;
    let shared = manage_binding::create(owner.id, &o, &q, &another, &a, "/opt/other").await?;
    let meta = |device: &str, alias: &str, role: &str, env: &str| MachineContextInput {
        device_id: device.into(),
        alias: alias.into(),
        machine_role: role.into(),
        environment: env.into(),
        description: Some("Fixture purpose".into()),
    };
    assert!(
        manage_machine::set(actor, &o, &p, meta(&a, "app", "application", "development"))
            .await
            .is_err()
    );
    assert!(
        manage_machine::set(owner.id, &o, &p, meta(&foreign, "foreign", "database", "production"))
            .await
            .is_err()
    );
    assert!(
        manage_machine::set(
            owner.id,
            &o,
            &duplicate,
            meta(&a, "absent", "application", "development")
        )
        .await
        .is_err()
    );
    assert!(
        manage_machine::set(owner.id, &o, &p, meta(&a, "INVALID", "application", "development"))
            .await
            .is_err()
    );
    manage_machine::set(owner.id, &o, &p, meta(&a, "app", "application", "development")).await?;
    assert_eq!(
        manage_machine::set(owner.id, &o, &p, meta(&b, "app", "database", "production"))
            .await
            .unwrap_err()
            .status()
            .as_u16(),
        409
    );
    manage_machine::set(owner.id, &o, &p, meta(&b, "db", "database", "production")).await?;
    manage_machine::set(owner.id, &o, &q, meta(&a, "other-app", "application", "testing")).await?;
    assert_eq!(manage_machine::list(owner.id, &o, &p).await?.len(), 2);
    assert!(manage_machine::list(actor, &o, &p).await?.is_empty());
    assert!(project_context::get(owner.id, &o, "Roxi fixture").await.is_err());
    assert!(project_context::get(owner.id, &o, &p).await?.machines.is_empty());
    assert!(project_context::list(unverified.id, None).await?.is_empty());
    assert_eq!(project_context::list(actor, None).await?.len(), 1);
    assert!(project_context::get(outsider.id, &o, &p).await.is_err());
    assert!(project_context::get(actor, &o, &q).await.is_err());
    assert!(project_context::get(actor, &other, &p).await.is_err());
    manage_grant::set(owner.id, &o, &p, &ba, &actor.to_string(), "read").await?;
    let context = project_context::get(actor, &o, "Roxi fixture").await?;
    assert_eq!(context.machines.len(), 1);
    assert_eq!(context.machines[0].device_id, a);
    assert!(context.machines[0].online);
    assert!(!context.remote_execution_enabled);
    assert!(context.local_approval_required);
    let select = |machine: &str, workspace: Option<&str>| TargetSelector {
        machine: machine.into(),
        workspace: workspace.map(str::to_owned),
    };
    assert!(
        project_context::resolve(actor, &o, &p, &select("db", None))
            .await
            .is_err()
    );
    manage_grant::set(owner.id, &o, &p, &bb, &actor.to_string(), "read").await?;
    let context = project_context::get(actor, &o, &p).await?;
    assert_eq!(context.machines.len(), 2);
    assert_eq!(
        project_context::resolve(actor, &o, &p, &select("role:database", None))
            .await?
            .device_id,
        b
    );
    assert_eq!(
        project_context::resolve(actor, &o, &p, &select("app", Some("Source")))
            .await?
            .workspace
            .binding_id,
        ba
    );
    assert!(
        project_context::resolve(actor, &o, &p, &select("app", Some("Database")))
            .await
            .is_err()
    );
    manage_machine::set(owner.id, &o, &p, meta(&b, "db", "application", "production")).await?;
    assert_eq!(
        project_context::resolve(actor, &o, &p, &select("role:application", None))
            .await
            .unwrap_err()
            .status()
            .as_u16(),
        409
    );
    db::query!(
        "UPDATE device_sessions SET last_seen_at=clock_timestamp()-interval '61 seconds' WHERE id=CAST({sb} AS uuid)"
    )
    .update()
    .await?;
    // The offline candidate still makes role selection ambiguous.
    assert!(
        project_context::resolve(actor, &o, &p, &select("role:application", None))
            .await
            .unwrap_err()
            .to_string()
            .contains("ambiguous_machine")
    );
    assert!(
        project_context::resolve(actor, &o, &p, &select("db", None))
            .await
            .unwrap_err()
            .to_string()
            .contains("target_runner_offline")
    );
    let extra = create_workspace::execute(owner.id, &o, &p, "Extra").await?;
    let be = manage_binding::create(owner.id, &o, &p, &extra, &a, "/opt/extra").await?;
    manage_grant::set(owner.id, &o, &p, &be, &actor.to_string(), "read").await?;
    assert!(
        project_context::resolve(actor, &o, &p, &select("app", None))
            .await
            .unwrap_err()
            .to_string()
            .contains("ambiguous_workspace")
    );
    let req = "12345678-4321-4321-8321-000000000033";
    let operation = || Operation::ReadFile {
        path: "README.md".into(),
        offset: None,
        length: None,
    };
    request_quota::configure(&o, actor, Some(1), "day").await?;
    let routed = create_project_intent::execute(
        actor,
        &o,
        "Roxi fixture",
        select("app", Some(&w)),
        req.into(),
        operation(),
    )
    .await?;
    assert_eq!(routed.intent.state, "pending_approval");
    assert_eq!(routed.target.device_id, a);
    assert_eq!(routed.target.workspace.requested_root, "/opt/app");
    assert_eq!(routed.target.alias.as_deref(), Some("app"));
    manage_machine::set(owner.id, &o, &p, meta(&a, "renamed", "application", "development")).await?;
    let replay =
        create_project_intent::execute(actor, &o, &p, select("renamed", Some(&w)), req.into(), operation()).await?;
    assert_eq!(routed.intent.id, replay.intent.id);
    assert_eq!(replay.target.alias.as_deref(), Some("app"));
    let job_path = format!("/organizations/{o}/projects/{p}/jobs/routed");
    let stable_machine = format!("id:{a}");
    let form = [
        ("machine", stable_machine.as_str()),
        ("workspace", w.as_str()),
        ("request_id", req),
        ("path", "README.md"),
    ];
    app.post(&job_path).form(form).await.assert_redirect_to("/login");
    app.post(&job_path)
        .acting_as(&outsider)
        .form(form)
        .await
        .assert_status(404);
    app.post(&job_path)
        .acting_as(&developer)
        .form(form)
        .await
        .assert_redirect_to(format!("/organizations/{o}/projects/{p}/jobs"));
    let history = app::domains::jobs::actions::list_intents::execute(actor, &o, &p).await?;
    assert_eq!(history.len(), 1);
    assert_eq!(history[0].project_target.as_ref().unwrap()["alias"], "app");
    let jid = &routed.intent.id;
    let tamper = db::transaction(async |tx| {
        db::query!(
            tx,
            "UPDATE remote_job_intents SET project_target=NULL WHERE id=CAST({jid} AS uuid)"
        )
        .update()
        .await?;
        Ok(())
    })
    .await;
    assert!(tamper.is_err());

    assert_eq!(request_quota::own_usage(actor, &o).await?.used, 1);
    assert!(
        create_project_intent::execute(actor, &o, &p, select("renamed", Some(&extra)), req.into(), operation())
            .await
            .is_err()
    );
    assert_eq!(request_quota::own_usage(actor, &o).await?.used, 1);
    manage_grant::set(owner.id, &o, &q, &shared, &owner.id.to_string(), "read").await?;
    assert_eq!(
        project_context::resolve(owner.id, &o, &q, &select("other-app", None))
            .await?
            .device_id,
        a
    );
    let route = format!("/organizations/{o}/projects/{p}/machines");
    let form = [
        ("device_id", a.as_str()),
        ("alias", "web-app"),
        ("machine_role", "application"),
        ("environment", "development"),
        ("description", "App fixture"),
    ];
    app.post(&route)
        .acting_as(&developer)
        .form(form)
        .await
        .assert_status(404);
    app.post(&route).acting_as(&owner).form(form).await.assert_redirect();
    app.get(format!("/organizations/{o}/projects/{p}"))
        .acting_as(&developer)
        .await
        .assert_ok();
    manage_grant::remove(owner.id, &o, &p, &ba, &actor.to_string()).await?;
    assert!(
        project_context::resolve(actor, &o, &p, &select("web-app", Some(&w)))
            .await
            .is_err()
    );
    db::query!(
        "UPDATE device_sessions SET last_seen_at=clock_timestamp()-interval '61 seconds' WHERE id=CAST({sa} AS uuid)"
    )
    .update()
    .await?;
    assert!(
        project_context::resolve(actor, &o, &p, &select("web-app", Some(&extra)))
            .await
            .unwrap_err()
            .to_string()
            .contains("target_runner_offline")
    );
    manage_binding::revoke(owner.id, &o, &p, &bb).await?;
    assert_eq!(project_context::get(actor, &o, &p).await?.machines.len(), 1);
    Ok(())
}

#[cfg(feature = "mcp-for-laravel-rust")]
#[laravel::test]
async fn mcp_project_discovery_requires_scoped_authenticated_fixture_actor(_app: Application) -> laravel::Result<()> {
    use serde_json::json;
    let owner = User::factory().create().await?;
    let outsider = User::factory().create().await?;
    let o = org(&owner, "MCP discovery").await?;
    let p = create_project::execute(owner.id, &o, "Fixture").await?;
    let w = create_workspace::execute(owner.id, &o, &p, "Source").await?;
    let (d, _) = connected_device(&o, &owner, &"91".repeat(32)).await?;
    let b = manage_binding::create(owner.id, &o, &p, &w, &d, "/opt/mcp").await?;
    manage_grant::set(owner.id, &o, &p, &b, &owner.id.to_string(), "read").await?;
    app::routes::mcp::register();
    let allowed =
        mcp::testing::client().acting_as(mcp::Caller::new(format!("roxi-user:{}", owner.id)).allow(["projects.read"]));
    let denied = mcp::testing::client().acting_as(mcp::Caller::new(format!("roxi-user:{}", owner.id)));
    let foreign = mcp::testing::client()
        .acting_as(mcp::Caller::new(format!("roxi-user:{}", outsider.id)).allow(["projects.read"]));
    let unmapped = mcp::testing::client().acting_as(mcp::Caller::trusted("developer"));
    let args = json!({"organization_id":o,"project":p});
    let result = allowed.tool("list_projects", json!({})).await;
    result.assert_ok();
    assert_eq!(result.structured()["projects"][0]["id"], p);
    for tool in ["get_project_context", "list_project_machines"] {
        let response = allowed.tool(tool, args.clone()).await;
        response.assert_ok();
        assert_eq!(response.structured()["machines"][0]["device_id"], d);
        assert_eq!(
            response.structured()["machines"][0]["workspaces"][0]["requested_root"],
            "/opt/mcp"
        );
        assert_eq!(response.structured()["remote_execution_enabled"], false);
        denied.tool(tool, args.clone()).await.assert_has_errors();
        foreign.tool(tool, args.clone()).await.assert_has_errors();
        unmapped.tool(tool, args.clone()).await.assert_has_errors();
    }
    allowed
        .tool(
            "get_project_context",
            json!({"organization_id":o,"project":p,"actor_id":outsider.id}),
        )
        .await
        .assert_has_errors();
    allowed.tool("start_process", json!({})).await.assert_has_errors();
    Ok(())
}

#[laravel::test]
async fn filesystem_mutation_admission_is_explicit_scoped_and_never_read_dispatchable(
    _app: Application,
) -> laravel::Result<()> {
    use app::domains::{
        devices::services::enrollment_crypto as crypto,
        jobs::{
            actions::{cancel_intent, create_intent, create_project_intent, get_project_job, read_lease},
            dto::intent::{CreateIntent, Operation},
        },
        projects::{
            actions::manage_machine,
            dto::context::{MachineContextInput, TargetSelector},
        },
        quota::actions::request_quota,
    };
    let owner = User::factory().create().await?;
    let developer = User::factory().create().await?;
    let outsider = User::factory().create().await?;
    let o = org(&owner, "Mutation QA").await?;
    member(&o, &developer).await?;
    let p = create_project::execute(owner.id, &o, "Mutation source").await?;
    manage_member::set(owner.id, &o, &p, &developer.id.to_string(), "developer").await?;
    let w = create_workspace::execute(owner.id, &o, &p, "Source").await?;
    let token = "9c".repeat(32);
    let digest = crypto::digest_hex(&token);
    let (d, _) = connected_device(&o, &owner, &digest).await?;
    let b = manage_binding::create(owner.id, &o, &p, &w, &d, "/opt/mutation-qa").await?;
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
    let target = TargetSelector {
        machine: "dev".into(),
        workspace: Some(w.clone()),
    };
    let request = uuid::Uuid::new_v4().to_string();
    let write = Operation::WriteFile {
        path: "src/a.txt".into(),
        expected_revision: None,
        content: "fixture write".into(),
        mode: None,
    };
    let before = request_quota::own_usage(developer.id, &o).await?.used;
    for capability in ["read", "execute"] {
        manage_grant::set(owner.id, &o, &p, &b, &developer.id.to_string(), capability).await?;
        assert!(
            create_project_intent::execute(developer.id, &o, &p, target.clone(), request.clone(), write.clone())
                .await
                .is_err()
        );
    }
    assert!(
        create_project_intent::execute(owner.id, &o, &p, target.clone(), request.clone(), write.clone())
            .await
            .is_err()
    );
    manage_grant::set(owner.id, &o, &p, &b, &developer.id.to_string(), "write").await?;
    assert!(
        create_project_intent::execute(outsider.id, &o, &p, target.clone(), request.clone(), write.clone())
            .await
            .is_err()
    );
    assert!(
        create_intent::execute(
            developer.id,
            &o,
            &p,
            CreateIntent {
                binding_id: b.clone(),
                request_id: request.clone(),
                operation: write.clone()
            }
        )
        .await
        .is_err()
    );
    for operation in [
        Operation::WriteFile {
            path: "../outside".into(),
            expected_revision: None,
            content: "x".into(),
            mode: None,
        },
        Operation::WriteFile {
            path: "src/a".into(),
            expected_revision: Some("invalid".into()),
            content: "x".into(),
            mode: None,
        },
        Operation::WriteFile {
            path: "src/a".into(),
            expected_revision: None,
            content: "x".repeat(65536),
            mode: None,
        },
        Operation::EditFile {
            path: "src/a".into(),
            expected_revision: Some("a".repeat(64)),
            old_text: "".into(),
            new_text: "x".into(),
            expected_replacements: None,
        },
    ] {
        assert!(
            create_project_intent::execute(developer.id, &o, &p, target.clone(), request.clone(), operation)
                .await
                .is_err()
        );
    }
    assert_eq!(request_quota::own_usage(developer.id, &o).await?.used, before);
    let device = app::domains::projects::actions::project_context::resolve(developer.id, &o, &p, &target)
        .await?
        .device_id;
    manage_machine::set(
        owner.id,
        &o,
        &p,
        MachineContextInput {
            device_id: device.clone(),
            alias: "dev".into(),
            machine_role: "development".into(),
            environment: "production".into(),
            description: None,
        },
    )
    .await?;
    assert!(
        create_project_intent::execute(developer.id, &o, &p, target.clone(), request.clone(), write.clone())
            .await
            .is_err()
    );
    manage_machine::set(
        owner.id,
        &o,
        &p,
        MachineContextInput {
            device_id: device,
            alias: "dev".into(),
            machine_role: "development".into(),
            environment: "testing".into(),
            description: None,
        },
    )
    .await?;
    let first =
        create_project_intent::execute(developer.id, &o, &p, target.clone(), request.clone(), write.clone()).await?;
    assert_eq!(first.intent.state, "pending_approval");
    assert_eq!(first.target.workspace.requested_capability, "write");
    let retry =
        create_project_intent::execute(developer.id, &o, &p, target.clone(), request.clone(), write.clone()).await?;
    assert_eq!(retry.intent.id, first.intent.id);
    let changed = Operation::EditFile {
        path: "src/a.txt".into(),
        expected_revision: Some("b".repeat(64)),
        old_text: "fixture".into(),
        new_text: "new".into(),
        expected_replacements: None,
    };
    assert!(
        create_project_intent::execute(developer.id, &o, &p, target.clone(), request.clone(), changed.clone())
            .await
            .is_err()
    );
    let edit = create_project_intent::execute(
        developer.id,
        &o,
        &p,
        target.clone(),
        uuid::Uuid::new_v4().to_string(),
        changed.clone(),
    )
    .await?;
    // Ensure the two independently compiled wire DTOs serialize identically.
    for op in [write.clone(), changed] {
        let wire = serde_json::to_string(&op).unwrap();
        let native: roxi_agent::filesystem::Mutation = serde_json::from_str(&wire).unwrap();
        assert_eq!(wire, serde_json::to_string(&native).unwrap());
        assert!(serde_json::from_str::<roxi_agent::jobs::read::Operation>(&wire).is_err());
    }
    let id = &first.intent.id;
    assert!(read_lease::offer(&token, id).await.is_err());
    assert!(read_lease::claim(&token, id, &"0".repeat(128)).await.is_err());
    let direct=db::transaction(async |tx|{
        db::query!(tx,"UPDATE remote_job_intents SET state='claimed',dispatch_id=gen_random_uuid(),claimed_at=clock_timestamp(),lease_expires_at=clock_timestamp()+interval '120 seconds' WHERE id=CAST({id} AS uuid)").update().await?;
        Ok(())
    }).await;
    assert!(direct.is_err(), "DB mutation dispatch fence");
    assert_eq!(
        get_project_job::status(developer.id, &o, &p, id).await?.state,
        "pending_approval"
    );
    // A read against the very same binding remains operational.
    let read = create_project_intent::execute(
        developer.id,
        &o,
        &p,
        target.clone(),
        uuid::Uuid::new_v4().to_string(),
        Operation::ReadFile {
            path: "src/a.txt".into(),
            offset: None,
            length: None,
        },
    )
    .await?;
    assert!(read_lease::offer(&token, &read.intent.id).await.is_ok());
    cancel_intent::execute(developer.id, &o, &p, &edit.intent.id).await?;
    assert_eq!(
        get_project_job::status(developer.id, &o, &p, &edit.intent.id)
            .await?
            .state,
        "cancelled"
    );
    assert_eq!(request_quota::own_usage(developer.id, &o).await?.used, before + 3);
    let edit_id = &edit.intent.id;
    let events=db::query!("SELECT string_agg(event,',' ORDER BY seq) FROM remote_job_intent_events WHERE intent_id=CAST({edit_id} AS uuid)").scalar::<String>().await?.unwrap();
    assert_eq!(events, "created,cancelled");

    manage_member::set(owner.id, &o, &p, &developer.id.to_string(), "viewer").await?;
    assert!(
        manage_grant::set(owner.id, &o, &p, &b, &developer.id.to_string(), "write")
            .await
            .is_err()
    );
    assert!(
        create_project_intent::execute(developer.id, &o, &p, target, request, write)
            .await
            .is_err()
    );
    Ok(())
}

#[laravel::test]
async fn project_owner_can_rename_project_and_non_owners_are_denied(_app: Application) -> laravel::Result<()> {
    use app::domains::projects::actions::rename_project;
    let owner = User::factory().create().await?;
    let developer = User::factory().create().await?;
    let outsider = User::factory().create().await?;
    let o = org(&owner, "Rename Org").await?;
    let project = create_project::execute(owner.id, &o, "Initial Name").await?;
    member(&o, &developer).await?;
    manage_member::set(owner.id, &o, &project, &developer.id.to_string(), "developer").await?;

    // Verified owner can rename and whitespace is trimmed.
    rename_project::execute(owner.id, &o, &project, "  Renamed Project  ").await?;
    assert_eq!(
        show_project::execute(owner.id, &o, &project).await?.project.name,
        "Renamed Project"
    );

    // Empty or overlong names are rejected.
    assert!(rename_project::execute(owner.id, &o, &project, "   ").await.is_err());
    assert!(
        rename_project::execute(owner.id, &o, &project, &"x".repeat(121))
            .await
            .is_err()
    );

    // Developer and outsider cannot rename the project.
    assert!(
        rename_project::execute(developer.id, &o, &project, "Hacked")
            .await
            .is_err()
    );
    assert!(
        rename_project::execute(outsider.id, &o, &project, "Hacked")
            .await
            .is_err()
    );
    assert_eq!(
        show_project::execute(owner.id, &o, &project).await?.project.name,
        "Renamed Project"
    );
    Ok(())
}

#[laravel::test]
async fn quick_folder_creates_workspace_binding_grant_and_default_machine_context(
    _app: Application,
) -> laravel::Result<()> {
    use app::domains::projects::actions::{manage_machine, quick_folder};
    let owner = User::factory().create().await?;
    let o = org(&owner, "Quick Org").await?;
    let project = create_project::execute(owner.id, &o, "Quick Project").await?;
    let device_id = device(&o, &"cd".repeat(32)).await?;

    let binding_id = quick_folder::execute(
        owner.id,
        &o,
        &project,
        "Main Repo",
        &device_id,
        "/home/user/projects/demo",
        "execute",
    )
    .await?;

    let detail = show_project::execute(owner.id, &o, &project).await?;
    assert_eq!(detail.workspaces.len(), 1);
    assert_eq!(detail.workspaces[0].name, "Main Repo");
    assert_eq!(detail.bindings.len(), 1);
    assert_eq!(detail.bindings[0].id, binding_id);
    assert_eq!(detail.bindings[0].requested_root, "/home/user/projects/demo");
    assert_eq!(detail.grants.len(), 1);
    assert_eq!(detail.grants[0].capability, "execute");

    let machines = manage_machine::list(owner.id, &o, &project).await?;
    assert_eq!(machines.len(), 1);
    assert_eq!(machines[0].alias.as_deref(), Some("fixture-host"));
    assert_eq!(machines[0].environment.as_deref(), Some("development"));
    assert_eq!(machines[0].machine_role.as_deref(), Some("development"));

    // Invalid relative path is rejected atomically without creating a workspace.
    assert!(
        quick_folder::execute(
            owner.id,
            &o,
            &project,
            "Bad Folder",
            &device_id,
            "relative/path",
            "read",
        )
        .await
        .is_err()
    );
    assert_eq!(show_project::execute(owner.id, &o, &project).await?.workspaces.len(), 1);
    Ok(())
}

#[laravel::test]
async fn multiselect_grant_capabilities_support_combined_read_write_execute(_app: Application) -> laravel::Result<()> {
    use app::domains::projects::actions::{project_context, quick_folder};
    let owner = User::factory().create().await?;
    let viewer = User::factory().create().await?;
    let o = org(&owner, "MultiCap Org").await?;
    member(&o, &viewer).await?;
    let project = create_project::execute(owner.id, &o, "MultiCap Project").await?;
    manage_member::set(owner.id, &o, &project, &viewer.id.to_string(), "viewer").await?;
    let device_id = device(&o, &"ef".repeat(32)).await?;

    let all_caps = vec!["read".to_string(), "write".to_string(), "execute".to_string()];
    let binding_id = quick_folder::execute_with_capabilities(
        owner.id,
        &o,
        &project,
        "Full Access Repo",
        &device_id,
        "/home/user/projects/full",
        None,
        Some(&all_caps),
    )
    .await?;

    let detail = show_project::execute(owner.id, &o, &project).await?;
    assert_eq!(detail.grants.len(), 1);
    assert_eq!(detail.grants[0].capability, "execute");
    assert_eq!(detail.grants[0].capabilities, vec!["read", "write", "execute"]);

    let ctx = project_context::get(owner.id, &o, &project).await?;
    assert_eq!(ctx.machines.len(), 1);
    assert_eq!(
        ctx.machines[0].workspaces[0].requested_capabilities,
        vec!["read", "write", "execute"]
    );

    // Update owner grant to Read + Edit only (no execute)
    let rw_caps = vec!["write".to_string()];
    manage_grant::set_capabilities(
        owner.id,
        &o,
        &project,
        &binding_id,
        &owner.id.to_string(),
        None,
        Some(&rw_caps),
    )
    .await?;
    let updated = show_project::execute(owner.id, &o, &project).await?;
    assert_eq!(updated.grants[0].capability, "write");
    assert_eq!(updated.grants[0].capabilities, vec!["read", "write"]);

    // Viewer cannot receive write or execute capabilities, only read
    assert!(
        manage_grant::set_capabilities(
            owner.id,
            &o,
            &project,
            &binding_id,
            &viewer.id.to_string(),
            None,
            Some(&all_caps),
        )
        .await
        .is_err()
    );
    manage_grant::set_capabilities(
        owner.id,
        &o,
        &project,
        &binding_id,
        &viewer.id.to_string(),
        None,
        Some(&vec!["read".to_string()]),
    )
    .await?;
    Ok(())
}

#[laravel::test]
async fn project_owner_can_transfer_and_delete_project_and_non_owners_are_denied(
    app: Application,
) -> laravel::Result<()> {
    use app::domains::projects::actions::{delete_project, transfer_project};

    let owner = User::factory().create().await?;
    let developer = User::factory().create().await?;
    let shared_dev = User::factory().create().await?;
    let outsider = User::factory().create().await?;
    let src_org = org(&owner, "Source Org").await?;
    let dst_org = org(&owner, "Destination Org").await?;
    let other_org = org(&outsider, "Outsider Org").await?;
    member(&src_org, &developer).await?;
    member(&src_org, &shared_dev).await?;
    member(&dst_org, &shared_dev).await?;

    let project_id = create_project::execute(owner.id, &src_org, "Movable Project").await?;
    let ws_id = create_workspace::execute(owner.id, &src_org, &project_id, "Main Folder").await?;
    let src_only_dev = device(&src_org, &"55".repeat(32)).await?;
    let src_only_binding =
        manage_binding::create(owner.id, &src_org, &project_id, &ws_id, &src_only_dev, "/opt/movable").await?;
    manage_grant::set(
        owner.id,
        &src_org,
        &project_id,
        &src_only_binding,
        &owner.id.to_string(),
        "read",
    )
    .await?;

    // Non-owner and transfer to unauthorized org are rejected.
    manage_member::set(owner.id, &src_org, &project_id, &developer.id.to_string(), "developer").await?;
    manage_member::set(owner.id, &src_org, &project_id, &shared_dev.id.to_string(), "developer").await?;
    assert!(
        transfer_project::execute(developer.id, &src_org, &project_id, &dst_org)
            .await
            .is_err()
    );
    assert!(
        transfer_project::execute(owner.id, &src_org, &project_id, &other_org)
            .await
            .is_err()
    );

    // An active pending job blocks transfer with 409 Conflict.
    let owner_id = owner.id;
    let digest = "aa".repeat(32);
    let active_intent_id: String = db::query!(
        "INSERT INTO remote_job_intents(organization_id, project_id, binding_id, device_id, actor_id, request_id, operation_digest, operation, state)
         VALUES(CAST({src_org} AS uuid), CAST({project_id} AS uuid), CAST({src_only_binding} AS uuid), CAST({src_only_dev} AS uuid), {owner_id}, gen_random_uuid(), {digest}, '{{}}'::jsonb, 'pending_approval')
         RETURNING id::text"
    )
    .scalar::<String>()
    .await?
    .unwrap();
    db::query!(
        "INSERT INTO remote_job_intent_events(intent_id, event) VALUES(CAST({active_intent_id} AS uuid), 'created')"
    )
    .insert()
    .await?;
    app.post(format!("/organizations/{src_org}/projects/{project_id}/transfer"))
        .acting_as(&owner)
        .form([("target_organization_id", dst_org.as_str())])
        .await
        .assert_status(409);

    // Once the job reaches a terminal state (e.g. cancelled), transfer succeeds atomically:
    // project & workspace UUIDs stay intact, shared_dev is kept, developer (not in dst_org)
    // is dropped, and source-org-only device binding is detached cleanly.
    db::query!(
        "UPDATE remote_job_intents SET state='cancelled', finished_at=clock_timestamp() WHERE id=CAST({active_intent_id} AS uuid)"
    )
    .update()
    .await?;
    db::query!(
        "INSERT INTO remote_job_intent_events(intent_id, event) VALUES(CAST({active_intent_id} AS uuid), 'cancelled')"
    )
    .insert()
    .await?;

    app.post(format!("/organizations/{src_org}/projects/{project_id}/transfer"))
        .acting_as(&owner)
        .form([("target_organization_id", dst_org.as_str())])
        .await
        .assert_redirect();
    assert!(show_project::execute(owner.id, &src_org, &project_id).await.is_err());
    let moved = show_project::execute(owner.id, &dst_org, &project_id).await?;
    assert_eq!(moved.project.name, "Movable Project");
    assert_eq!(moved.workspaces.len(), 1);
    assert_eq!(moved.workspaces[0].id, ws_id);
    assert!(moved.bindings.is_empty());
    assert!(moved.members.iter().any(|m| m.user_id == shared_dev.id.to_string()));
    assert!(!moved.members.iter().any(|m| m.user_id == developer.id.to_string()));

    // Non-owner cannot delete; verified owner can delete via HTTP route.
    app.post(format!("/organizations/{dst_org}/projects/{project_id}/delete"))
        .acting_as(&shared_dev)
        .await
        .assert_status(404);
    app.post(format!("/organizations/{dst_org}/projects/{project_id}/delete"))
        .acting_as(&owner)
        .await
        .assert_redirect();
    assert!(delete_project::execute(owner.id, &dst_org, &project_id).await.is_err());
    Ok(())
}
