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
    };
    assert!(create_intent::execute(a.id, &o, &p, changed).await.is_err());
    let mut invalid = input.clone();
    invalid.operation = Operation::ReadFile {
        path: "../secret".into(),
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
    };
    assert!(create_intent::execute(a.id, &o, &p, invalid).await.is_err());
    let first = create_intent::execute(a.id, &o, &p, input(&binding, 1)).await?;
    assert_eq!(
        create_intent::execute(a.id, &o, &p, input(&binding, 1)).await?.id,
        first.id
    );
    let mut mismatch = input(&binding, 1);
    mismatch.operation = Operation::ReadFile { path: "other".into() };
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
