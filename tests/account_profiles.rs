use app::{
    domains::{
        devices::{
            actions::{approve_enrollment, claim_enrollment, list_devices, revoke_device},
            dto::enrollment::{ApproveEnrollment, ClaimEnrollment, EnrollmentGrant},
        },
        organizations::{
            actions::{create_organization, remove_member},
            dto::organization::CreateOrganization,
        },
        profiles::{
            actions::{approve_profile, begin_profile, claim_profile, list_profiles, revoke_profile},
            dto::profile::{BeginProfile, ProfileIdentity},
        },
        projects::actions::{
            create_project, create_workspace, manage_binding, manage_grant, manage_member, show_project,
        },
    },
    models::User,
};
use laravel::{db, testing::prelude::*};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};
const INSTALL: &str = "11111111-1111-4111-8111-111111111111";
fn key() -> Ed25519KeyPair {
    let der = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    Ed25519KeyPair::from_pkcs8(der.as_ref()).unwrap()
}
async fn org(owner: &User) -> laravel::Result<String> {
    create_organization::execute(
        owner.id,
        CreateOrganization {
            name: "Profile fixture".into(),
        },
    )
    .await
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
async fn begin(k: &Ed25519KeyPair) -> laravel::Result<EnrollmentGrant> {
    begin_profile::execute(BeginProfile {
        installation_id: INSTALL.into(),
        display_name: "Shared fixture host".into(),
        public_key: hex::encode(k.public_key().as_ref()),
    })
    .await
}
fn approval(o: &str, g: &EnrollmentGrant) -> ApproveEnrollment {
    ApproveEnrollment {
        organization_id: o.into(),
        code: g.code.clone(),
        fingerprint: g.fingerprint.clone(),
    }
}
fn claim(g: &EnrollmentGrant, k: &Ed25519KeyPair) -> ClaimEnrollment {
    ClaimEnrollment {
        enrollment_id: g.enrollment_id.clone(),
        claim_secret: g.claim_secret.clone(),
        signature: hex::encode(
            k.sign(claim_profile::proof_message(&g.enrollment_id, INSTALL, &g.claim_secret).as_bytes())
                .as_ref(),
        ),
    }
}
async fn enroll(user: &User, o: &str, k: &Ed25519KeyPair) -> laravel::Result<ProfileIdentity> {
    let g = begin(k).await?;
    approve_profile::execute(user.id, approval(o, &g)).await?;
    claim_profile::execute(claim(&g, k)).await
}
#[laravel::test]
async fn independent_accounts_share_installation_and_projects(app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let o = org(&owner).await?;
    member(&o, &a).await?;
    member(&o, &b).await?;
    let ka = key();
    let kb = key();
    let (pa, pb) = tokio::join!(enroll(&a, &o, &ka), enroll(&b, &o, &kb));
    let pa = pa?;
    let pb = pb?;
    assert_eq!(pa.installation_id, pb.installation_id);
    assert_ne!(pa.profile_id, pb.profile_id);
    assert_ne!(pa.device_id, pb.device_id);
    assert_eq!(list_profiles::execute(a.id, &o).await?.len(), 1);
    assert_eq!(list_profiles::execute(b.id, &o).await?.len(), 1);
    assert_eq!(list_profiles::execute(owner.id, &o).await?.len(), 2);
    assert_eq!(list_devices::execute(a.id, &o).await?.len(), 1);
    let p = create_project::execute(owner.id, &o, "Project A").await?;
    let q = create_project::execute(owner.id, &o, "Project B").await?;
    let w = create_workspace::execute(owner.id, &o, &p, "Source A").await?;
    let x = create_workspace::execute(owner.id, &o, &q, "Source B").await?;
    let aid = a.id.to_string();
    let bid = b.id.to_string();
    manage_member::set(owner.id, &o, &p, &aid, "developer").await?;
    manage_member::set(owner.id, &o, &q, &bid, "developer").await?;
    let ba = manage_binding::create(owner.id, &o, &p, &w, &pa.device_id, "/opt/fixture-a").await?;
    let bb = manage_binding::create(owner.id, &o, &q, &x, &pb.device_id, "/opt/fixture-b").await?;
    manage_grant::set(owner.id, &o, &p, &ba, &aid, "execute").await?;
    manage_grant::set(owner.id, &o, &q, &bb, &bid, "execute").await?;
    let route = format!("/organizations/{o}/profiles/{}/revoke", pa.profile_id);
    app.post(&route).acting_as(&b).await.assert_status(404);
    app.post(&route)
        .acting_as(&a)
        .await
        .assert_redirect_to(format!("/organizations/{o}"));
    assert!(list_profiles::execute(a.id, &o).await?[0].revoked);
    assert!(!list_profiles::execute(b.id, &o).await?[0].revoked);
    assert_eq!(show_project::execute(a.id, &o, &p).await?.bindings[0].state, "revoked");
    assert_eq!(show_project::execute(b.id, &o, &q).await?.bindings[0].state, "pending");
    let da = pa.device_id;
    let dbid = pb.device_id;
    assert_eq!(
        db::query!("SELECT connection_generation FROM devices WHERE id=CAST({da} AS uuid)")
            .scalar::<i64>()
            .await?,
        Some(1)
    );
    assert_eq!(
        db::query!("SELECT connection_generation FROM devices WHERE id=CAST({dbid} AS uuid)")
            .scalar::<i64>()
            .await?,
        Some(0)
    );
    Ok(())
}
#[laravel::test]
async fn pairing_is_account_bound_and_not_legacy_compatible(app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let a = User::factory().create().await?;
    let unverified = User::factory().unverified().create().await?;
    let outsider = User::factory().create().await?;
    let o = org(&owner).await?;
    member(&o, &a).await?;
    member(&o, &unverified).await?;
    let k = key();
    let g = begin(&k).await?;
    assert!(claim_profile::execute(claim(&g, &k)).await.is_err());
    assert!(approve_enrollment::execute(owner.id, approval(&o, &g)).await.is_err());
    assert!(approve_profile::execute(unverified.id, approval(&o, &g)).await.is_err());
    assert!(approve_profile::execute(outsider.id, approval(&o, &g)).await.is_err());
    let url = format!("/organizations/{o}/profiles/approve");
    app.post(&url)
        .acting_as(&a)
        .form([("code", g.code.as_str()), ("fingerprint", g.fingerprint.as_str())])
        .await
        .assert_redirect_to(format!("/organizations/{o}"));
    assert!(approve_profile::execute(owner.id, approval(&o, &g)).await.is_err());
    assert!(claim_enrollment::execute(claim(&g, &k)).await.is_err());
    assert!(claim_profile::execute(claim(&g, &key())).await.is_err());
    let identity = claim_profile::execute(claim(&g, &k)).await?;
    assert!(claim_profile::execute(claim(&g, &k)).await.is_err());
    let pid = identity.profile_id;
    assert_eq!(
        db::query!("SELECT user_id FROM agent_profiles WHERE id=CAST({pid} AS uuid)")
            .scalar::<i64>()
            .await?,
        Some(a.id as i64)
    );
    Ok(())
}
#[laravel::test]
async fn profile_revocation_prevents_stale_pairing_and_key_reuse(_app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let a = User::factory().create().await?;
    let o = org(&owner).await?;
    member(&o, &a).await?;
    let k = key();
    let p = enroll(&a, &o, &k).await?;
    assert!(enroll(&a, &o, &key()).await.is_err());
    let stale_key = key();
    let stale = begin(&stale_key).await?;
    approve_profile::execute(a.id, approval(&o, &stale)).await?;
    revoke_device::execute(owner.id, &o, &p.device_id).await?;
    assert!(claim_profile::execute(claim(&stale, &stale_key)).await.is_err());
    assert!(enroll(&a, &o, &k).await.is_err());
    let fresh = enroll(&a, &o, &key()).await?;
    assert_ne!(fresh.profile_id, p.profile_id);
    assert_eq!(fresh.installation_id, p.installation_id);
    Ok(())
}
#[laravel::test]
async fn tenants_do_not_share_installation_identity_and_removed_member_is_revoked(
    _app: Application,
) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let other = User::factory().create().await?;
    let a = User::factory().create().await?;
    let o = org(&owner).await?;
    let z = org(&other).await?;
    member(&o, &a).await?;
    member(&z, &a).await?;
    let p = enroll(&a, &o, &key()).await?;
    let q = enroll(&a, &z, &key()).await?;
    assert_ne!(p.installation_id, q.installation_id);
    assert!(revoke_profile::execute(owner.id, &o, &q.profile_id).await.is_err());
    remove_member::execute(owner.id, &o, a.id as i64).await?;
    assert!(list_profiles::execute(a.id, &o).await?.is_empty());
    assert!(list_profiles::execute(owner.id, &o).await?[0].revoked);
    assert!(!list_profiles::execute(a.id, &z).await?[0].revoked);
    Ok(())
}

#[laravel::test]
async fn duplicate_profile_claims_and_expired_requests_fail_closed(_app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let a = User::factory().create().await?;
    let o = org(&owner).await?;
    member(&o, &a).await?;
    let expired = begin(&key()).await?;
    let id = expired.enrollment_id.clone();
    db::query!(
        "UPDATE device_enrollments SET expires_at=clock_timestamp()-interval '1 second' WHERE id=CAST({id} AS uuid)"
    )
    .update()
    .await?;
    assert!(approve_profile::execute(a.id, approval(&o, &expired)).await.is_err());
    assert!(
        begin_profile::execute(BeginProfile {
            installation_id: "00000000-0000-0000-0000-000000000000".into(),
            display_name: "Fixture".into(),
            public_key: hex::encode(key().public_key().as_ref())
        })
        .await
        .is_err()
    );
    let ka = key();
    let kb = key();
    let ga = begin(&ka).await?;
    let gb = begin(&kb).await?;
    approve_profile::execute(a.id, approval(&o, &ga)).await?;
    approve_profile::execute(a.id, approval(&o, &gb)).await?;
    let (x, y) = tokio::join!(
        claim_profile::execute(claim(&ga, &ka)),
        claim_profile::execute(claim(&gb, &kb))
    );
    assert_ne!(x.is_ok(), y.is_ok());
    assert_eq!(list_profiles::execute(a.id, &o).await?.len(), 1);
    Ok(())
}

#[laravel::test]
async fn browser_link_requires_verified_membership_and_signed_status(app: Application) -> laravel::Result<()> {
    use serde_json::json;
    let owner = User::factory().create().await?;
    let outsider = User::factory().create().await?;
    let unverified = User::factory().unverified().create().await?;
    let o = org(&owner).await?;
    member(&o, &unverified).await?;
    let k = key();
    let g = begin(&k).await?;
    let proof = format!(
        "roxi-profile-status-v1\n{}\n{}\n{}",
        g.enrollment_id, INSTALL, g.claim_secret
    );
    let payload = json!({"enrollment_id":g.enrollment_id,"claim_secret":g.claim_secret,"signature":hex::encode(k.sign(proof.as_bytes()).as_ref())});
    let path = "/api/agent/v1/pairing/status";
    app.get("/connect").await.assert_redirect_to("/login");
    app.get("/connect").acting_as(&unverified).await.assert_status(403);
    app.get("/connect")
        .acting_as(&owner)
        .await
        .assert_ok()
        .assert_dont_see(&g.claim_secret);
    let res = app.post(path).json(&payload).await;
    res.assert_ok().assert_header_contains("cache-control", "no-store");
    assert_eq!(res.json()["state"], "pending");
    let mut forged = payload.clone();
    forged["signature"] = json!(hex::encode(key().sign(proof.as_bytes()).as_ref()));
    app.post(path).json(&forged).await.assert_status(403);
    let approve = [
        ("organization_id", o.as_str()),
        ("code", g.code.as_str()),
        ("fingerprint", g.fingerprint.as_str()),
    ];
    app.post("/connect")
        .acting_as(&outsider)
        .form(approve)
        .await
        .assert_status(404);
    app.post("/connect")
        .acting_as(&unverified)
        .form(approve)
        .await
        .assert_status(404);
    app.post("/connect")
        .acting_as(&owner)
        .form(approve)
        .await
        .assert_redirect_to("/dashboard");
    assert_eq!(app.post(path).json(&payload).await.json()["state"], "approved");
    app.post("/connect")
        .acting_as(&owner)
        .form(approve)
        .await
        .assert_status(404);
    // Status signatures cannot claim the device.
    let mut invalid_claim = claim(&g, &k);
    invalid_claim.signature = payload["signature"].as_str().unwrap().into();
    assert!(claim_profile::execute(invalid_claim).await.is_err());
    claim_profile::execute(claim(&g, &k)).await?;
    app.post(path).json(&payload).await.assert_status(404);
    let expired = begin(&key()).await?;
    let id = expired.enrollment_id;
    db::query!(
        "UPDATE device_enrollments SET expires_at=clock_timestamp()-interval '1 second' WHERE id=CAST({id} AS uuid)"
    )
    .update()
    .await?;
    let expired_proof = format!("roxi-profile-status-v1\n{}\n{}\n{}", id, INSTALL, expired.claim_secret);
    app.post(path).json(json!({"enrollment_id":id,"claim_secret":expired.claim_secret,"signature":hex::encode(k.sign(expired_proof.as_bytes()).as_ref())})).await.assert_status(404);
    Ok(())
}

fn bootstrap_app() -> Application {
    use rcgen::{BasicConstraints, CertificateParams, IsCa, KeyPair, KeyUsagePurpose};
    let mut params = CertificateParams::default();
    params.is_ca = IsCa::Ca(BasicConstraints::Constrained(1));
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let root = params.self_signed(&KeyPair::generate().unwrap()).unwrap();
    app::testing::configure()
        .with_env("ROXI_BOOTSTRAP_ROOT_HEX", hex::encode(root.der()))
        .with_env("ROXI_BOOTSTRAP_ISSUER_ORIGIN", "https://issuer.example.test")
        .with_env("ROXI_BOOTSTRAP_GATEWAY_ORIGIN", "https://agent.example.test")
        .create()
}

#[laravel::test(app = bootstrap_app)]
async fn managed_bootstrap_api_commits_csr_before_browser_approval(app: Application) -> laravel::Result<()> {
    use serde_json::json;
    let root = app.get("/api/agent/v1/bootstrap").await;
    root.assert_ok().assert_header_contains("cache-control", "no-store");
    let cfg: roxi_agent::connections::bootstrap::Configuration = serde_json::from_value(root.json()).unwrap();
    assert!(cfg.validate("https://web.example.test").is_ok());
    let owner = User::factory().create().await?;
    let outsider = User::factory().create().await?;
    let o = org(&owner).await?;
    let k = key();
    let request_id = "12345678-1234-4234-8234-123456789abc";
    let digest = "ab".repeat(32);
    let msg = format!("roxi-enrollment-csr-v1\n{INSTALL}\n{request_id}\n{digest}");
    let body = json!({"installation_id":INSTALL,"display_name":"Managed fixture","public_key":hex::encode(k.public_key().as_ref()),"certificate":{"request_id":request_id,"csr_digest":digest,"signature":hex::encode(k.sign(msg.as_bytes()).as_ref())}});
    let mut bad = body.clone();
    bad["certificate"]["csr_digest"] = json!("cd".repeat(32));
    app.post("/api/agent/v1/pairing/managed/begin")
        .json(&bad)
        .await
        .assert_status(403);
    let r = app.post("/api/agent/v1/pairing/managed/begin").json(&body).await;
    r.assert_ok().assert_header_contains("cache-control", "no-store");
    let data = r.json();
    let id = data["enrollment_id"].as_str().unwrap();
    let secret = data["claim_secret"].as_str().unwrap();
    let code = data["code"].as_str().unwrap();
    let fp = data["fingerprint"].as_str().unwrap();
    let msg = claim_profile::proof_message(id, INSTALL, secret);
    let claim =
        json!({"enrollment_id":id,"claim_secret":secret,"signature":hex::encode(k.sign(msg.as_bytes()).as_ref())});
    let route = "/api/agent/v1/pairing/managed/claim";
    app.post(route).json(&claim).await.assert_status(404);
    let form = [
        ("organization_id", o.as_str()),
        ("code", code),
        ("fingerprint", fp),
        ("csr_digest", digest.as_str()),
    ];
    app.post("/connect/managed")
        .acting_as(&outsider)
        .form(form)
        .await
        .assert_status(404);
    app.post("/connect/managed")
        .acting_as(&owner)
        .form(form)
        .await
        .assert_redirect_to("/dashboard");
    app.post("/api/agent/v1/pairing/claim")
        .json(&claim)
        .await
        .assert_status(404);
    let result = app.post(route).json(&claim).await;
    result.assert_ok().assert_header_contains("cache-control", "no-store");
    assert_eq!(result.json()["organization_id"], o);
    let original = result.json();
    let device = original["binding"]["device_id"].as_str().unwrap().to_owned();
    let expiry=db::query!("SELECT extract(epoch FROM expires_at)::text FROM device_certificate_approvals WHERE request_id=CAST({request_id} AS uuid)").scalar::<String>().await?;
    let replay = app.post(route).json(&claim).await;
    replay.assert_ok();
    assert_eq!(replay.json(), original);
    assert_eq!(
        db::query!("SELECT count(*) FROM devices WHERE id=CAST({device} AS uuid)")
            .scalar::<i64>()
            .await?,
        Some(1)
    );
    assert_eq!(db::query!("SELECT extract(epoch FROM expires_at)::text FROM device_certificate_approvals WHERE request_id=CAST({request_id} AS uuid)").scalar::<String>().await?,expiry);
    let reapprove = "/connect/managed/reapprove";
    app.post(reapprove)
        .acting_as(&owner)
        .form(form)
        .await
        .assert_status(409);
    db::query!("UPDATE device_certificate_approvals SET expires_at=clock_timestamp()-interval '1 second' WHERE request_id=CAST({request_id} AS uuid)").update().await?;
    app.post(route).json(&claim).await.assert_ok();
    assert_eq!(db::query!("SELECT expires_at<clock_timestamp() FROM device_certificate_approvals WHERE request_id=CAST({request_id} AS uuid)").scalar::<bool>().await?,Some(true));
    member(&o, &outsider).await?;
    app.post(reapprove)
        .acting_as(&outsider)
        .form(form)
        .await
        .assert_status(404);
    let wrong_digest = "00".repeat(32);
    let wrong = [
        ("organization_id", o.as_str()),
        ("code", code),
        ("fingerprint", fp),
        ("csr_digest", wrong_digest.as_str()),
    ];
    app.post(reapprove)
        .acting_as(&owner)
        .form(wrong)
        .await
        .assert_status(404);
    app.post(reapprove)
        .acting_as(&owner)
        .form(form)
        .await
        .assert_redirect_to("/dashboard");
    assert_eq!(db::query!("SELECT expires_at>clock_timestamp() FROM device_certificate_approvals WHERE request_id=CAST({request_id} AS uuid)").scalar::<bool>().await?,Some(true));
    app.post(reapprove)
        .acting_as(&owner)
        .form(form)
        .await
        .assert_status(409);
    let mut forged = claim.clone();
    forged["signature"] = json!(hex::encode(key().sign(msg.as_bytes()).as_ref()));
    app.post(route).json(&forged).await.assert_status(403);
    let cancel_msg = format!("roxi-profile-cancel-v1\n{id}\n{INSTALL}\n{secret}");
    let cancel = json!({"enrollment_id":id,"claim_secret":secret,"signature":hex::encode(k.sign(cancel_msg.as_bytes()).as_ref())});
    app.post("/api/agent/v1/pairing/managed/cancel")
        .json(&cancel)
        .await
        .assert_status(404);
    db::query!(
        "UPDATE device_enrollments SET consumed_at=clock_timestamp()-interval '25 hours' WHERE id=CAST({id} AS uuid)"
    )
    .update()
    .await?;
    app.post(route).json(&claim).await.assert_status(404);
    db::query!("UPDATE device_enrollments SET consumed_at=clock_timestamp() WHERE id=CAST({id} AS uuid)")
        .update()
        .await?;
    db::query!("UPDATE devices SET revoked_at=clock_timestamp() WHERE id=CAST({device} AS uuid)")
        .update()
        .await?;
    app.post(route).json(&claim).await.assert_status(404);
    Ok(())
}

#[laravel::test(app = bootstrap_app)]
async fn managed_cancel_is_signed_idempotent_and_blocks_approval_and_claim(app: Application) -> laravel::Result<()> {
    use serde_json::json;
    let owner = User::factory().create().await?;
    let o = org(&owner).await?;
    let k = key();
    let request_id = uuid::Uuid::new_v4().to_string();
    let digest = "ab".repeat(32);
    let proof = format!("roxi-enrollment-csr-v1\n{INSTALL}\n{request_id}\n{digest}");
    let body = json!({"installation_id":INSTALL,"display_name":"Cancel fixture","public_key":hex::encode(k.public_key().as_ref()),"certificate":{"request_id":request_id,"csr_digest":digest,"signature":hex::encode(k.sign(proof.as_bytes()).as_ref())}});
    let result = app.post("/api/agent/v1/pairing/managed/begin").json(&body).await;
    result.assert_ok();
    let data = result.json();
    let id = data["enrollment_id"].as_str().unwrap();
    let secret = data["claim_secret"].as_str().unwrap();
    let proof = format!("roxi-profile-cancel-v1\n{id}\n{INSTALL}\n{secret}");
    let mut payload = json!({"enrollment_id":id,"claim_secret":secret,"signature":hex::encode(key().sign(proof.as_bytes()).as_ref())});
    let route = "/api/agent/v1/pairing/managed/cancel";
    app.post(route).json(&payload).await.assert_status(403);
    payload["signature"] = json!(hex::encode(k.sign(proof.as_bytes()).as_ref()));
    let form = [
        ("organization_id", o.as_str()),
        ("code", data["code"].as_str().unwrap()),
        ("fingerprint", data["fingerprint"].as_str().unwrap()),
        ("csr_digest", digest.as_str()),
    ];
    app.post("/connect/managed")
        .acting_as(&owner)
        .form(form)
        .await
        .assert_redirect_to("/dashboard");
    app.post(route).json(&payload).await.assert_ok();
    app.post(route).json(&payload).await.assert_ok();
    app.post("/connect/managed")
        .acting_as(&owner)
        .form(form)
        .await
        .assert_status(404);
    let proof = claim_profile::proof_message(id, INSTALL, secret);
    payload["signature"] = json!(hex::encode(k.sign(proof.as_bytes()).as_ref()));
    app.post("/api/agent/v1/pairing/managed/claim")
        .json(&payload)
        .await
        .assert_status(404);
    Ok(())
}
