use app::{
    domains::{
        connections::actions::{open_session, prune_sessions},
        credentials::actions::{create_challenge, exchange_credential, prune_credentials},
        devices::dto::enrollment::{ApproveEnrollment, ClaimEnrollment},
        jobs::{
            actions::{create_intent, list_intents, read_lease},
            dto::intent::{CreateIntent, Operation},
            jobs::expire_read_leases::ExpireReadLeases,
        },
        monitoring::{
            actions::{ingest, prune, rollup},
            dto::observation::{Batch, Observation},
            jobs::prune_observations::PruneObservations,
        },
        organizations::{actions::create_organization, dto::organization::CreateOrganization},
        profiles::{
            actions::{approve_profile, begin_profile, claim_profile},
            dto::profile::BeginProfile,
        },
        projects::actions::{create_project, create_workspace, manage_binding, manage_grant},
    },
    models::User,
};
use laravel::{db, testing::prelude::*};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use uuid::Uuid;

fn key() -> Ed25519KeyPair {
    let der = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    Ed25519KeyPair::from_pkcs8(der.as_ref()).unwrap()
}

async fn enrolled(user: &User, org: &str) -> laravel::Result<(String, Ed25519KeyPair)> {
    let k = key();
    let install = Uuid::new_v4().to_string();
    let g = begin_profile::execute(BeginProfile {
        installation_id: install.clone(),
        display_name: "Worker fixture".into(),
        public_key: hex::encode(k.public_key().as_ref()),
    })
    .await?;
    approve_profile::execute(
        user.id,
        ApproveEnrollment {
            organization_id: org.into(),
            code: g.code,
            fingerprint: g.fingerprint,
        },
    )
    .await?;
    let proof = claim_profile::proof_message(&g.enrollment_id, &install, &g.claim_secret);
    let p = claim_profile::execute(ClaimEnrollment {
        enrollment_id: g.enrollment_id,
        claim_secret: g.claim_secret,
        signature: hex::encode(k.sign(proof.as_bytes()).as_ref()),
    })
    .await?;
    Ok((p.device_id, k))
}

async fn token(device: &str, k: &Ed25519KeyPair) -> laravel::Result<String> {
    let c = create_challenge::execute(device).await?;
    let proof = exchange_credential::proof_message(&c.challenge_id, device, &c.nonce);
    Ok(
        exchange_credential::execute(&c.challenge_id, &hex::encode(k.sign(proof.as_bytes()).as_ref()))
            .await?
            .access_token,
    )
}

#[laravel::test]
async fn expire_read_leases_job_fences_expired_leases_idempotently(_app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let org = create_organization::execute(
        owner.id,
        CreateOrganization {
            name: "Worker lease org".into(),
        },
    )
    .await?;
    let (device_id, k) = enrolled(&owner, &org).await?;
    let tok = token(&device_id, &k).await?;
    let project = create_project::execute(owner.id, &org, "Lease worker project").await?;
    let workspace = create_workspace::execute(owner.id, &org, &project, "Workspace").await?;
    let bind = manage_binding::create(owner.id, &org, &project, &workspace, &device_id, "/tmp/roxi-worker").await?;
    manage_grant::set(owner.id, &org, &project, &bind, &owner.id.to_string(), "read").await?;

    let intent = create_intent::execute(
        owner.id,
        &org,
        &project,
        CreateIntent {
            binding_id: bind,
            request_id: Uuid::new_v4().to_string(),
            operation: Operation::ReadFile {
                path: "README.md".into(),
                offset: None,
                length: None,
            },
        },
    )
    .await?;
    let offer = read_lease::offer(&tok, &intent.id).await?;
    let sig = hex::encode(k.sign(offer.proof_message().as_bytes()).as_ref());
    read_lease::claim(&tok, &intent.id, &sig).await?;

    let iid = &intent.id;
    db::query!("UPDATE remote_job_intents SET lease_expires_at=clock_timestamp()-interval '2 seconds' WHERE id=CAST({iid} AS uuid)")
        .update()
        .await?;

    ExpireReadLeases {}.handle().await?;
    assert_eq!(read_lease::expire().await?, 0);

    let intents = list_intents::execute(owner.id, &org, &project).await?;
    assert!(intents.iter().any(|row| row.id == intent.id && row.state == "unknown"));
    let event_count = db::query!(
        "SELECT count(*) FROM remote_job_intent_events WHERE intent_id=CAST({iid} AS uuid) AND event='unknown'"
    )
    .scalar::<i64>()
    .await?;
    assert_eq!(event_count, Some(1));
    Ok(())
}

#[laravel::test]
async fn prune_observations_job_respects_retention_and_preserves_audit_events(
    _app: Application,
) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let org = create_organization::execute(
        owner.id,
        CreateOrganization {
            name: "Prune org".into(),
        },
    )
    .await?;
    let (device_id, k) = enrolled(&owner, &org).await?;
    let tok = token(&device_id, &k).await?;

    let project = create_project::execute(owner.id, &org, "Audit separation project").await?;
    let workspace = create_workspace::execute(owner.id, &org, &project, "Workspace").await?;
    let bind = manage_binding::create(owner.id, &org, &project, &workspace, &device_id, "/tmp/roxi-prune").await?;
    manage_grant::set(owner.id, &org, &project, &bind, &owner.id.to_string(), "read").await?;
    create_intent::execute(
        owner.id,
        &org,
        &project,
        CreateIntent {
            binding_id: bind,
            request_id: Uuid::new_v4().to_string(),
            operation: Operation::ReadFile {
                path: "Cargo.toml".into(),
                offset: None,
                length: None,
            },
        },
    )
    .await?;
    let audit_before = db::query!("SELECT count(*) FROM remote_job_intent_events")
        .scalar::<i64>()
        .await?;
    assert_eq!(audit_before, Some(1));

    let now_ms = db::query!("SELECT (extract(epoch from clock_timestamp())*1000)::bigint")
        .scalar::<i64>()
        .await?
        .unwrap();
    let old_id = Uuid::new_v4();
    let fresh_id = Uuid::new_v4();
    let mk_obs = |sample_id: Uuid, offset_ms: i64| Observation {
        sample_id,
        observed_at_ms: now_ms - offset_ms,
        cpu_usage_usec: Some(100),
        memory_current_bytes: Some(1024),
        memory_peak_bytes: Some(2048),
        swap_current_bytes: Some(0),
        pids_current: Some(2),
        io_read_bytes: None,
        io_write_bytes: None,
        oom_kills: Some(0),
        disk_available_bytes: Some(10_000),
        disk_total_bytes: Some(20_000),
    };
    ingest::execute(
        &tok,
        Batch {
            samples: vec![mk_obs(old_id, 1000), mk_obs(fresh_id, 500)],
        },
    )
    .await?;

    let old_str = old_id.to_string();
    db::query!(
        "UPDATE device_resource_samples SET received_at=clock_timestamp()-interval '8 days' WHERE sample_id=CAST({old_str} AS uuid)"
    )
    .update()
    .await?;

    PruneObservations {}.handle().await?;
    assert_eq!(prune::execute().await?, 0);

    let remaining =
        db::query!("SELECT count(*) FROM device_resource_samples WHERE device_id=CAST({device_id} AS uuid)")
            .scalar::<i64>()
            .await?;
    assert_eq!(remaining, Some(1));

    let audit_after = db::query!("SELECT count(*) FROM remote_job_intent_events")
        .scalar::<i64>()
        .await?;
    assert_eq!(audit_after, audit_before);
    Ok(())
}

#[laravel::test]
async fn monitoring_rollup_is_tenant_and_actor_scoped(_app: Application) -> laravel::Result<()> {
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let outsider = User::factory().create().await?;
    let org = create_organization::execute(
        a.id,
        CreateOrganization {
            name: "Rollup org".into(),
        },
    )
    .await?;
    let bid = b.id;
    db::query!(
        "INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({org} AS uuid),{bid},'member')"
    )
    .insert()
    .await?;

    let (device_a, k) = enrolled(&a, &org).await?;
    let tok = token(&device_a, &k).await?;

    let now_ms = db::query!("SELECT (extract(epoch from clock_timestamp())*1000)::bigint")
        .scalar::<i64>()
        .await?
        .unwrap();
    let s1 = Uuid::new_v4();
    let s2 = Uuid::new_v4();
    let s_old = Uuid::new_v4();
    let mk = |sample_id: Uuid, observed_at_ms: i64, mem: i64, oom: i64| Observation {
        sample_id,
        observed_at_ms,
        cpu_usage_usec: Some(500),
        memory_current_bytes: Some(mem),
        memory_peak_bytes: Some(mem),
        swap_current_bytes: Some(0),
        pids_current: Some(4),
        io_read_bytes: None,
        io_write_bytes: None,
        oom_kills: Some(oom),
        disk_available_bytes: Some(50_000),
        disk_total_bytes: Some(100_000),
    };
    ingest::execute(
        &tok,
        Batch {
            samples: vec![
                mk(s1, now_ms - 2000, 1000, 1),
                mk(s2, now_ms - 1000, 3000, 2),
                mk(s_old, now_ms - 3000, 9999, 9),
            ],
        },
    )
    .await?;

    let s_old_str = s_old.to_string();
    db::query!(
        "UPDATE device_resource_samples SET received_at=clock_timestamp()-interval '48 hours' WHERE sample_id=CAST({s_old_str} AS uuid)"
    )
    .update()
    .await?;

    let r = rollup::execute(a.id, &org, &device_a).await?;
    assert_eq!(r.sample_count, 2);
    assert_eq!(r.max_memory_bytes, Some(3000));
    assert_eq!(r.avg_memory_bytes, Some(2000.0));
    assert_eq!(r.total_oom_kills, Some(3));
    assert_eq!(r.latest_observed_at_ms, Some(now_ms - 1000));

    // Same-org non-admin member cannot read another user's device metrics.
    assert!(rollup::execute(b.id, &org, &device_a).await.is_err());
    // Outsider cannot read device metrics.
    assert!(rollup::execute(outsider.id, &org, &device_a).await.is_err());

    Ok(())
}

#[laravel::test]
async fn prune_credentials_and_stale_sessions_clean_up_expired_state(_app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let org = create_organization::execute(
        owner.id,
        CreateOrganization {
            name: "Retention cleanup org".into(),
        },
    )
    .await?;
    let (device_stale, k_stale) = enrolled(&owner, &org).await?;
    let (device_fresh, k_fresh) = enrolled(&owner, &org).await?;

    // Issue two credentials for device_stale so the first becomes revoked, and create an expired challenge.
    let tok_old = token(&device_stale, &k_stale).await?;
    let _tok_stale_active = token(&device_stale, &k_stale).await?;
    let stale_challenge = create_challenge::execute(&device_stale).await?;
    let cid = &stale_challenge.challenge_id;
    db::query!(
        "UPDATE device_auth_challenges SET expires_at=clock_timestamp()-interval '2 days' WHERE id=CAST({cid} AS uuid)"
    )
    .update()
    .await?;
    db::query!(
        "UPDATE device_credentials SET revoked_at=clock_timestamp()-interval '8 days' WHERE device_id=CAST({device_stale} AS uuid) AND revoked_at IS NOT NULL"
    )
    .update()
    .await?;

    let pruned_creds = prune_credentials::execute().await?;
    assert_eq!(pruned_creds, 2);
    assert_eq!(
        db::query!("SELECT count(*) FROM device_credentials WHERE device_id=CAST({device_stale} AS uuid) AND revoked_at IS NULL")
            .scalar::<i64>()
            .await?,
        Some(1)
    );
    let _ = tok_old;

    // Open a stale session and a fresh session; only the stale session (>60s) should close with 'timeout'.
    let tok_stale = token(&device_stale, &k_stale).await?;
    let tok_fresh = token(&device_fresh, &k_fresh).await?;
    let stale_session = open_session::execute(&tok_stale).await?;
    let fresh_session = open_session::execute(&tok_fresh).await?;
    let sid = &stale_session.session_id;
    db::query!(
        "UPDATE device_sessions SET last_seen_at=clock_timestamp()-interval '90 seconds' WHERE id=CAST({sid} AS uuid)"
    )
    .update()
    .await?;

    let closed = prune_sessions::execute().await?;
    assert_eq!(closed, 1);
    assert_eq!(
        db::query!("SELECT close_reason FROM device_sessions WHERE id=CAST({sid} AS uuid)")
            .scalar::<Option<String>>()
            .await?
            .flatten()
            .as_deref(),
        Some("timeout")
    );
    let fid = &fresh_session.session_id;
    assert_eq!(
        db::query!("SELECT closed_at IS NULL FROM device_sessions WHERE id=CAST({fid} AS uuid)")
            .scalar::<bool>()
            .await?,
        Some(true)
    );
    Ok(())
}

#[laravel::test]
async fn monitoring_rollup_http_endpoint_enforces_scope_and_cache_control(app: Application) -> laravel::Result<()> {
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let org = create_organization::execute(
        a.id,
        CreateOrganization {
            name: "Rollup HTTP org".into(),
        },
    )
    .await?;
    let bid = b.id;
    db::query!(
        "INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({org} AS uuid),{bid},'member')"
    )
    .insert()
    .await?;

    let (device_a, k) = enrolled(&a, &org).await?;
    let tok = token(&device_a, &k).await?;
    let now_ms = db::query!("SELECT (extract(epoch from clock_timestamp())*1000)::bigint")
        .scalar::<i64>()
        .await?
        .unwrap();
    ingest::execute(
        &tok,
        Batch {
            samples: vec![Observation {
                sample_id: Uuid::new_v4(),
                observed_at_ms: now_ms - 1000,
                cpu_usage_usec: Some(200),
                memory_current_bytes: Some(4096),
                memory_peak_bytes: Some(4096),
                swap_current_bytes: Some(0),
                pids_current: Some(3),
                io_read_bytes: None,
                io_write_bytes: None,
                oom_kills: Some(1),
                disk_available_bytes: Some(10_000),
                disk_total_bytes: Some(20_000),
            }],
        },
    )
    .await?;

    let path = format!("/organizations/{org}/monitoring/{device_a}/rollup");
    app.get(&path).await.assert_status(302);
    app.get(&path).acting_as(&b).await.assert_status(404);
    let res = app.get(&path).acting_as(&a).await;
    res.assert_ok().assert_header_contains("cache-control", "no-store");
    let body = res.json();
    assert_eq!(body["sample_count"], 1);
    assert_eq!(body["max_memory_bytes"], 4096);
    assert_eq!(body["total_oom_kills"], 1);
    Ok(())
}
