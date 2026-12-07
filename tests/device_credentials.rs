use app::{
    domains::{
        credentials::actions::{authenticate_device, create_challenge, exchange_credential},
        organizations::{
            actions::{create_organization, remove_member},
            dto::organization::CreateOrganization,
        },
        profiles::actions::{claim_profile, revoke_profile},
    },
    models::User,
};
use laravel::{db, testing::prelude::*};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
use serde_json::{Value, json};
const BASE: &str = "/api/agent/v1";
const INSTALL: &str = "12345678-1234-4234-8234-123456789abc";
fn key() -> Ed25519KeyPair {
    let der = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    Ed25519KeyPair::from_pkcs8(der.as_ref()).unwrap()
}
fn field<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().expect("response field")
}
async fn pair(app: &Application, user: &User, org: &str, k: &Ed25519KeyPair) -> Value {
    let r=app.post(format!("{BASE}/pairing/begin")).json(json!({"installation_id":INSTALL,"display_name":"Fixture","public_key":hex::encode(k.public_key().as_ref())})).await;
    r.assert_ok().assert_header_contains("cache-control", "no-store");
    let g = r.json();
    let proof = claim_profile::proof_message(field(&g, "enrollment_id"), INSTALL, field(&g, "claim_secret"));
    let payload = json!({"enrollment_id":field(&g,"enrollment_id"),"claim_secret":field(&g,"claim_secret"),"signature":hex::encode(k.sign(proof.as_bytes()).as_ref())});
    app.post(format!("{BASE}/pairing/claim"))
        .json(&payload)
        .await
        .assert_status(404);
    app.post(format!("/organizations/{org}/profiles/approve"))
        .acting_as(user)
        .form([("code", field(&g, "code")), ("fingerprint", field(&g, "fingerprint"))])
        .await
        .assert_redirect();
    let r = app.post(format!("{BASE}/pairing/claim")).json(&payload).await;
    r.assert_ok();
    let p = r.json();
    app.post(format!("{BASE}/pairing/claim"))
        .json(&payload)
        .await
        .assert_status(404);
    p
}
async fn token(app: &Application, device: &str, k: &Ed25519KeyPair) -> String {
    let r = app
        .post(format!("{BASE}/auth/challenge"))
        .json(json!({"device_id":device}))
        .await;
    r.assert_ok();
    let c = r.json();
    let proof = exchange_credential::proof_message(field(&c, "challenge_id"), device, field(&c, "nonce"));
    let payload =
        json!({"challenge_id":field(&c,"challenge_id"),"signature":hex::encode(k.sign(proof.as_bytes()).as_ref())});
    let r = app.post(format!("{BASE}/auth/exchange")).json(&payload).await;
    r.assert_ok().assert_header_contains("cache-control", "no-store");
    let t = r.json();
    assert_eq!(t["expires_in"], 300);
    app.post(format!("{BASE}/auth/exchange"))
        .json(&payload)
        .await
        .assert_status(401);
    field(&t, "access_token").to_owned()
}
#[laravel::test]
async fn independent_profile_credentials_rotate_and_revoke(app: Application) -> laravel::Result<()> {
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let org = create_organization::execute(a.id, CreateOrganization { name: "Fixture".into() }).await?;
    let bid = b.id;
    db::query!(
        "INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({org} AS uuid),{bid},'member')"
    )
    .insert()
    .await?;
    let ka = key();
    let kb = key();
    let pa = pair(&app, &a, &org, &ka).await;
    let pb = pair(&app, &b, &org, &kb).await;
    let da = field(&pa, "device_id");
    let dbid = field(&pb, "device_id");
    let ta = token(&app, da, &ka).await;
    let tb = token(&app, dbid, &kb).await;
    let principal = authenticate_device::execute(&ta).await?;
    assert_eq!(principal.user_id, a.id as i64);
    assert_eq!(principal.device_id, da);
    assert_eq!(principal.profile_id, field(&pa, "profile_id"));
    let r = app
        .get(format!("{BASE}/auth/identity"))
        .header("authorization", format!("Bearer {ta}"))
        .await;
    r.assert_ok();
    assert_eq!(r.json()["device_id"], da);
    let newer = token(&app, da, &ka).await;
    assert!(authenticate_device::execute(&ta).await.is_err());
    assert!(authenticate_device::execute(&newer).await.is_ok());
    assert!(authenticate_device::execute(&tb).await.is_ok());
    let digest = app::domains::devices::services::enrollment_crypto::digest_hex(&newer);
    let saved = db::query!("SELECT token_digest FROM device_credentials WHERE token_digest={digest}")
        .scalar::<String>()
        .await?
        .unwrap();
    assert_eq!(saved, digest);
    assert_ne!(saved, newer);
    revoke_profile::execute(a.id, &org, field(&pa, "profile_id")).await?;
    assert!(authenticate_device::execute(&newer).await.is_err());
    assert!(authenticate_device::execute(&tb).await.is_ok());
    assert!(create_challenge::execute(da).await.is_err());
    remove_member::execute(a.id, &org, b.id as i64).await?;
    assert!(authenticate_device::execute(&tb).await.is_err());
    Ok(())
}
#[laravel::test]
async fn wrong_signature_expiration_and_replay_are_denied(app: Application) -> laravel::Result<()> {
    let a = User::factory().create().await?;
    let org = create_organization::execute(a.id, CreateOrganization { name: "Fixture".into() }).await?;
    let k = key();
    let p = pair(&app, &a, &org, &k).await;
    let d = field(&p, "device_id");
    let c = create_challenge::execute(d).await?;
    let msg = exchange_credential::proof_message(&c.challenge_id, d, &c.nonce);
    assert!(
        exchange_credential::execute(&c.challenge_id, &hex::encode(key().sign(msg.as_bytes()).as_ref()))
            .await
            .is_err()
    );
    let sig = hex::encode(k.sign(msg.as_bytes()).as_ref());
    let id = &c.challenge_id;
    db::query!(
        "UPDATE device_auth_challenges SET expires_at=clock_timestamp()-interval '1 second' WHERE id=CAST({id} AS uuid)"
    )
    .update()
    .await?;
    assert!(exchange_credential::execute(id, &sig).await.is_err());
    let c = create_challenge::execute(d).await?;
    let msg = exchange_credential::proof_message(&c.challenge_id, d, &c.nonce);
    let sig = hex::encode(k.sign(msg.as_bytes()).as_ref());
    let (x, y) = tokio::join!(
        exchange_credential::execute(&c.challenge_id, &sig),
        exchange_credential::execute(&c.challenge_id, &sig)
    );
    assert_ne!(x.is_ok(), y.is_ok());
    let t = x.ok().or(y.ok()).unwrap();
    assert!(authenticate_device::execute(&t.access_token).await.is_ok());
    db::query!("UPDATE device_credentials SET expires_at=clock_timestamp()-interval '1 second' WHERE device_id=CAST({d} AS uuid)").update().await?;
    assert!(authenticate_device::execute(&t.access_token).await.is_err());
    app.get(format!("{BASE}/auth/identity")).await.assert_status(401);
    app.get(format!("{BASE}/auth/identity"))
        .header("authorization", "Bearer invalid")
        .await
        .assert_status(401);
    app.post(format!("{BASE}/auth/challenge"))
        .json(json!({"device_id":d,"user_id":123}))
        .await
        .assert_status(422);
    Ok(())
}

#[laravel::test]
async fn monitoring_ingestion_is_device_scoped_and_idempotent(app: Application) -> laravel::Result<()> {
    use app::domains::{connections::actions::open_session, monitoring::actions::overview};
    let owner = User::factory().create().await?;
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let outsider = User::factory().create().await?;
    let org = create_organization::execute(
        owner.id,
        CreateOrganization {
            name: "Telemetry fixture".into(),
        },
    )
    .await?;
    let aid = a.id;
    let bid = b.id;
    db::query!("INSERT INTO organization_memberships(organization_id,user_id,role) VALUES(CAST({org} AS uuid),{aid},'member'),(CAST({org} AS uuid),{bid},'member')").insert().await?;
    let ka = key();
    let kb = key();
    let pa = pair(&app, &a, &org, &ka).await;
    let pb = pair(&app, &b, &org, &kb).await;
    let da = field(&pa, "device_id");
    let dbid = field(&pb, "device_id");
    let ta = token(&app, da, &ka).await;
    let tb = token(&app, dbid, &kb).await;
    let now = db::query!("SELECT (extract(epoch from clock_timestamp())*1000)::bigint")
        .scalar::<i64>()
        .await?
        .unwrap();
    let sample = json!({"sample_id":"12345678-4321-4321-8321-123456789abc","observed_at_ms":now,"cpu_usage_usec":100,"memory_current_bytes":4096,"memory_peak_bytes":8192,"swap_current_bytes":null,"pids_current":2,"io_read_bytes":null,"io_write_bytes":null,"oom_kills":0,"disk_available_bytes":10000,"disk_total_bytes":20000});
    let payload = json!({"samples":[sample.clone()]});
    let path = format!("{BASE}/telemetry");
    app.post(&path).json(&payload).await.assert_status(401);
    let first = app
        .post(&path)
        .header("authorization", format!("Bearer {ta}"))
        .json(&payload)
        .await;
    first.assert_ok();
    assert_eq!(first.json()["inserted"], 1);
    let replay = app
        .post(&path)
        .header("authorization", format!("Bearer {ta}"))
        .json(&payload)
        .await;
    replay.assert_ok();
    assert_eq!(replay.json()["duplicates"], 1);
    let mut changed = sample.clone();
    changed["memory_current_bytes"] = 9000.into();
    app.post(&path)
        .header("authorization", format!("Bearer {ta}"))
        .json(json!({"samples":[changed.clone()]}))
        .await
        .assert_status(409);
    changed["device_id"] = dbid.into();
    app.post(&path)
        .header("authorization", format!("Bearer {ta}"))
        .json(json!({"samples":[changed]}))
        .await
        .assert_status(422);
    let mut invalid = sample.clone();
    invalid["cpu_usage_usec"] = (-1).into();
    app.post(&path)
        .header("authorization", format!("Bearer {ta}"))
        .json(json!({"samples":[invalid]}))
        .await
        .assert_status(422);
    let a_rows = overview::execute(a.id, &org).await?;
    assert_eq!(a_rows.len(), 1);
    assert!(a_rows[0].sample.is_some());
    assert!(!a_rows[0].online);
    let b_rows = overview::execute(b.id, &org).await?;
    assert_eq!(b_rows.len(), 1);
    assert!(b_rows[0].sample.is_none());
    assert_eq!(overview::execute(owner.id, &org).await?.len(), 2);
    assert!(overview::execute(outsider.id, &org).await.is_err());
    let session = open_session::execute(&tb).await?;
    assert!(overview::execute(b.id, &org).await?[0].online);
    let sid = &session.session_id;
    db::query!(
        "UPDATE device_sessions SET last_seen_at=clock_timestamp()-interval '61 seconds' WHERE id=CAST({sid} AS uuid)"
    )
    .update()
    .await?;
    assert!(!overview::execute(b.id, &org).await?[0].online);
    app.get(format!("/organizations/{org}/monitoring"))
        .acting_as(&a)
        .await
        .assert_ok();
    app.get(format!("/organizations/{org}/monitoring"))
        .acting_as(&outsider)
        .await
        .assert_status(404);
    revoke_profile::execute(a.id, &org, field(&pa, "profile_id")).await?;
    app.post(&path)
        .header("authorization", format!("Bearer {ta}"))
        .json(&payload)
        .await
        .assert_status(401);
    app.post(&path)
        .header("authorization", format!("Bearer {tb}"))
        .json(&payload)
        .await
        .assert_ok();
    Ok(())
}
