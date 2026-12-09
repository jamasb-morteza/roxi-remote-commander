use app::{
    domains::{
        devices::{
            actions::{approve_enrollment, begin_enrollment, claim_enrollment, revoke_device},
            dto::enrollment::{ApproveEnrollment, BeginEnrollment, ClaimEnrollment, EnrollmentGrant},
            services::enrollment_crypto,
        },
        organizations::{actions::create_organization, dto::organization::CreateOrganization},
    },
    models::User,
};
use laravel::{db, testing::prelude::*};
use ring::{
    rand::SystemRandom,
    signature::{Ed25519KeyPair, KeyPair},
};

fn keypair() -> Ed25519KeyPair {
    let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
    Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap()
}
async fn begin(key: &Ed25519KeyPair) -> laravel::Result<EnrollmentGrant> {
    begin_enrollment::execute(BeginEnrollment {
        display_name: "Fixture device".into(),
        public_key: hex::encode(key.public_key().as_ref()),
    })
    .await
}
fn approve(org: &str, g: &EnrollmentGrant) -> ApproveEnrollment {
    ApproveEnrollment {
        organization_id: org.into(),
        code: g.code.clone(),
        fingerprint: g.fingerprint.clone(),
    }
}
fn claim(g: &EnrollmentGrant, key: &Ed25519KeyPair) -> ClaimEnrollment {
    ClaimEnrollment {
        enrollment_id: g.enrollment_id.clone(),
        claim_secret: g.claim_secret.clone(),
        signature: hex::encode(
            key.sign(enrollment_crypto::proof_message(&g.enrollment_id, &g.claim_secret).as_bytes())
                .as_ref(),
        ),
    }
}
async fn org(user: &User, name: &str) -> laravel::Result<String> {
    create_organization::execute(user.id, CreateOrganization { name: name.into() }).await
}

#[laravel::test]
async fn enrollment_requires_approval_key_proof_and_single_consumption(_app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let outsider = User::factory().create().await?;
    let org = org(&owner, "Fixture org").await?;
    let key = keypair();
    let g = begin(&key).await?;
    assert!(claim_enrollment::execute(claim(&g, &key)).await.is_err());
    assert!(
        approve_enrollment::execute(outsider.id, approve(&org, &g))
            .await
            .is_err()
    );
    let mut invalid = approve(&org, &g);
    invalid.fingerprint = "00".repeat(32);
    assert!(approve_enrollment::execute(owner.id, invalid).await.is_err());
    approve_enrollment::execute(owner.id, approve(&org, &g)).await?;
    assert!(approve_enrollment::execute(owner.id, approve(&org, &g)).await.is_err());
    assert!(claim_enrollment::execute(claim(&g, &keypair())).await.is_err());
    let mut invalid = claim(&g, &key);
    invalid.claim_secret = "00".repeat(32);
    assert!(claim_enrollment::execute(invalid).await.is_err());
    let device = claim_enrollment::execute(claim(&g, &key)).await?;
    assert!(claim_enrollment::execute(claim(&g, &key)).await.is_err());
    let count = db::query!(
        "SELECT count(*) FROM devices WHERE id=CAST({device} AS uuid) AND organization_id=CAST({org} AS uuid)"
    )
    .scalar::<i64>()
    .await?;
    assert_eq!(count, Some(1));
    assert!(revoke_device::execute(outsider.id, &org, &device).await.is_err());
    revoke_device::execute(owner.id, &org, &device).await?;
    let generation = db::query!(
        "SELECT connection_generation FROM devices WHERE id=CAST({device} AS uuid) AND revoked_at IS NOT NULL"
    )
    .scalar::<i64>()
    .await?;
    assert_eq!(generation, Some(1));
    Ok(())
}

#[laravel::test]
async fn expired_and_unverified_approvals_fail(_app: Application) -> laravel::Result<()> {
    let user = User::factory().unverified().create().await?;
    let owner = User::factory().create().await?;
    // Organizations can only be created by verified users. Keep the fixture
    // organization valid, then test that an unverified account cannot approve
    // an enrollment into it.
    let owner_org = org(&owner, "Verified").await?;
    let key = keypair();
    let g = begin(&key).await?;
    assert!(
        approve_enrollment::execute(user.id, approve(&owner_org, &g))
            .await
            .is_err()
    );
    let id = &g.enrollment_id;
    db::query!("UPDATE device_enrollments SET expires_at=now()-interval '1 second' WHERE id=CAST({id} AS uuid)")
        .update()
        .await?;
    assert!(
        approve_enrollment::execute(owner.id, approve(&owner_org, &g))
            .await
            .is_err()
    );
    assert!(claim_enrollment::execute(claim(&g, &key)).await.is_err());
    Ok(())
}

#[laravel::test]
async fn concurrent_claims_cannot_create_duplicate_device(_app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let org = org(&owner, "Concurrent org").await?;
    let key = keypair();
    let g = begin(&key).await?;
    approve_enrollment::execute(owner.id, approve(&org, &g)).await?;
    let (a, b) = tokio::join!(
        claim_enrollment::execute(claim(&g, &key)),
        claim_enrollment::execute(claim(&g, &key))
    );
    assert_ne!(a.is_ok(), b.is_ok());
    let count = db::query!("SELECT count(*) FROM devices WHERE organization_id=CAST({org} AS uuid)")
        .scalar::<i64>()
        .await?;
    assert_eq!(count, Some(1));
    Ok(())
}

#[laravel::test]
async fn only_verified_managers_can_approve_through_panel(app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let member = User::factory().create().await?;
    let admin = User::factory().create().await?;
    let org = org(&owner, "Role test").await?;
    let member_id = member.id;
    let admin_id = admin.id;
    db::query!("INSERT INTO organization_memberships(organization_id,user_id,role) VALUES (CAST({org} AS uuid),{member_id},'member'),(CAST({org} AS uuid),{admin_id},'admin')").insert().await?;
    let key = keypair();
    let g = begin(&key).await?;
    let url = format!("/organizations/{org}/pairing/approve");
    app.post(&url)
        .acting_as(&member)
        .form([("code", g.code.as_str()), ("fingerprint", g.fingerprint.as_str())])
        .await
        .assert_status(403);
    app.post(&url)
        .acting_as(&admin)
        .form([("code", g.code.as_str()), ("fingerprint", g.fingerprint.as_str())])
        .await
        .assert_redirect_to(format!("/organizations/{org}"));
    let id = claim_enrollment::execute(claim(&g, &key)).await?;
    let revoke_url = format!("/organizations/{org}/devices/{id}/revoke");
    app.post(&revoke_url).acting_as(&member).await.assert_status(403);
    app.post(&revoke_url)
        .acting_as(&owner)
        .await
        .assert_redirect_to(format!("/organizations/{org}"));
    Ok(())
}
