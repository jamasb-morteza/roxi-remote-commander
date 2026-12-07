//! Independent regression tests for enrollment authorization boundaries.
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
    Ed25519KeyPair::from_pkcs8(Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap().as_ref()).unwrap()
}
async fn begin(key: &Ed25519KeyPair) -> laravel::Result<EnrollmentGrant> {
    begin_enrollment::execute(BeginEnrollment {
        display_name: "Security fixture".into(),
        public_key: hex::encode(key.public_key().as_ref()),
    })
    .await
}
fn approval(org: &str, grant: &EnrollmentGrant) -> ApproveEnrollment {
    ApproveEnrollment {
        organization_id: org.into(),
        code: grant.code.clone(),
        fingerprint: grant.fingerprint.clone(),
    }
}
fn claim(grant: &EnrollmentGrant, key: &Ed25519KeyPair) -> ClaimEnrollment {
    let message = enrollment_crypto::proof_message(&grant.enrollment_id, &grant.claim_secret);
    ClaimEnrollment {
        enrollment_id: grant.enrollment_id.clone(),
        claim_secret: grant.claim_secret.clone(),
        signature: hex::encode(key.sign(message.as_bytes()).as_ref()),
    }
}
async fn organization(owner: &User) -> laravel::Result<String> {
    create_organization::execute(
        owner.id,
        CreateOrganization {
            name: "Security test organization".into(),
        },
    )
    .await
}

#[laravel::test]
async fn demoted_approver_cannot_finish_enrollment(_app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let manager = User::factory().create().await?;
    let org = organization(&owner).await?;
    let uid = manager.id;
    db::query!(
        "INSERT INTO organization_memberships(organization_id,user_id,role) VALUES (CAST({org} AS uuid),{uid},'admin')"
    )
    .insert()
    .await?;
    let key = keypair();
    let grant = begin(&key).await?;
    approve_enrollment::execute(manager.id, approval(&org, &grant)).await?;
    db::query!(
        "UPDATE organization_memberships SET role='member' WHERE organization_id=CAST({org} AS uuid) AND user_id={uid}"
    )
    .update()
    .await?;
    assert!(claim_enrollment::execute(claim(&grant, &key)).await.is_err());
    assert_eq!(
        db::query!("SELECT count(*) FROM devices WHERE organization_id=CAST({org} AS uuid)")
            .scalar::<i64>()
            .await?,
        Some(0)
    );
    Ok(())
}

#[laravel::test]
async fn same_device_key_cannot_be_registered_in_another_tenant(_app: Application) -> laravel::Result<()> {
    let a = User::factory().create().await?;
    let b = User::factory().create().await?;
    let org_a = organization(&a).await?;
    let org_b = organization(&b).await?;
    let key = keypair();
    let first = begin(&key).await?;
    approve_enrollment::execute(a.id, approval(&org_a, &first)).await?;
    let device = claim_enrollment::execute(claim(&first, &key)).await?;
    let second = begin(&key).await?;
    approve_enrollment::execute(b.id, approval(&org_b, &second)).await?;
    assert!(claim_enrollment::execute(claim(&second, &key)).await.is_err());
    assert!(revoke_device::execute(b.id, &org_b, &device).await.is_err());
    assert_eq!(
        db::query!("SELECT count(*) FROM devices WHERE organization_id=CAST({org_b} AS uuid)")
            .scalar::<i64>()
            .await?,
        Some(0)
    );
    revoke_device::execute(a.id, &org_a, &device).await?;
    assert!(claim_enrollment::execute(claim(&second, &key)).await.is_err());
    Ok(())
}

#[laravel::test]
async fn enrollment_secrets_are_stored_as_digests(_app: Application) -> laravel::Result<()> {
    let key = keypair();
    let grant = begin(&key).await?;
    let id = &grant.enrollment_id;
    let expected_code = enrollment_crypto::digest_hex(&grant.code);
    let expected_claim = enrollment_crypto::digest_hex(&grant.claim_secret);
    let count=db::query!("SELECT count(*) FROM device_enrollments WHERE id=CAST({id} AS uuid) AND code_digest={expected_code} AND claim_digest={expected_claim}").scalar::<i64>().await?;
    assert_eq!(count, Some(1));
    assert_ne!(expected_code, grant.code);
    assert_ne!(expected_claim, grant.claim_secret);
    Ok(())
}

#[laravel::test]
async fn web_pairing_enforces_membership_verification_and_revocation(_app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let member = User::factory().create().await?;
    let outsider = User::factory().create().await?;
    let unverified = User::factory().unverified().create().await?;
    let org = organization(&owner).await?;
    let uid = member.id;
    let unverified_id = unverified.id;
    db::query!("INSERT INTO organization_memberships(organization_id,user_id,role) VALUES (CAST({org} AS uuid),{uid},'member'),(CAST({org} AS uuid),{unverified_id},'admin')").insert().await?;
    let key = keypair();
    let grant = begin(&key).await?;
    let url = format!("/organizations/{org}/pairing/approve");
    let form = [
        ("code", grant.code.as_str()),
        ("fingerprint", grant.fingerprint.as_str()),
    ];
    _app.post(&url).form(form).await.assert_redirect_to("/login");
    _app.post(&url).acting_as(&member).form(form).await.assert_status(403);
    _app.post(&url).acting_as(&outsider).form(form).await.assert_status(404);
    _app.post(&url)
        .acting_as(&unverified)
        .form(form)
        .await
        .assert_status(404);
    _app.post(&url)
        .acting_as(&owner)
        .form(form)
        .await
        .assert_redirect_to(format!("/organizations/{org}"));
    let device = claim_enrollment::execute(claim(&grant, &key)).await?;
    let revoke_url = format!("/organizations/{org}/devices/{device}/revoke");
    _app.post(&revoke_url).acting_as(&member).await.assert_status(403);
    _app.post(&revoke_url)
        .acting_as(&owner)
        .await
        .assert_redirect_to(format!("/organizations/{org}"));
    assert_eq!(
        db::query!("SELECT count(*) FROM devices WHERE id=CAST({device} AS uuid) AND revoked_at IS NOT NULL")
            .scalar::<i64>()
            .await?,
        Some(1)
    );
    Ok(())
}
