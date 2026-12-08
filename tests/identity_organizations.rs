use app::models::User;
use laravel::{db, testing::prelude::*};

#[laravel::test]
async fn registration_creates_session(app: Application) -> laravel::Result<()> {
    let response = app
        .post("/register")
        .form([
            ("name", "Roxi Fixture"),
            ("email", "Fixture@Example.test"),
            ("password", "A-strong-fixture-password-42!"),
            ("password_confirmation", "A-strong-fixture-password-42!"),
        ])
        .await;
    response.assert_redirect_to("/dashboard");
    let user = User::query()
        .filter(User::email.eq("fixture@example.test"))
        .first()
        .await?
        .expect("registered user");
    response.assert_authenticated_as(&user);
    app.get("/dashboard").with_cookies_from(&response).await.assert_ok();
    let logout = app.post("/logout").with_cookies_from(&response).await;
    logout.assert_redirect_to("/login").assert_guest();
    Ok(())
}

#[laravel::test]
async fn login_and_guest_protection(app: Application) -> laravel::Result<()> {
    let user = laravel::model::create!(User::factory(){password:"A-strong-fixture-password-42!"}).await?;
    app.get("/dashboard").await.assert_redirect_to("/login");
    app.post("/login")
        .form([("email", user.email.as_str()), ("password", "wrong")])
        .await
        .assert_guest();
    app.post("/login")
        .form([
            ("email", user.email.as_str()),
            ("password", "A-strong-fixture-password-42!"),
        ])
        .await
        .assert_redirect_to("/dashboard")
        .assert_authenticated_as(&user);
    Ok(())
}

#[laravel::test]
async fn organization_access_is_scoped_to_membership(app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let stranger = User::factory().create().await?;
    app.post("/organizations")
        .acting_as(&owner)
        .form([("name", "Fixture Workspace")])
        .await
        .assert_redirect_to("/dashboard");
    let owner_id = owner.id;
    let id = db::query!(
        "SELECT organization_id::text FROM organization_memberships WHERE user_id={owner_id} AND role='owner'"
    )
    .scalar::<String>()
    .await?
    .expect("owner membership");
    let url = format!("/organizations/{id}");
    app.get(&url).acting_as(&owner).await.assert_ok();
    app.get(&url).acting_as(&stranger).await.assert_status(404);
    app.get("/organizations/not-a-uuid")
        .acting_as(&owner)
        .await
        .assert_status(404);
    app.get("/dashboard")
        .acting_as(&stranger)
        .await
        .assert_ok()
        .assert_dont_see("Fixture Workspace");
    Ok(())
}

#[laravel::test]
async fn email_verification_is_signed_and_account_bound(app: Application) -> laravel::Result<()> {
    let mail = laravel::mail::fake();
    let user = User::factory().unverified().create().await?;
    let other = User::factory().unverified().create().await?;
    app.get("/verify-email").acting_as(&user).await.assert_ok();
    app.post("/verify-email").acting_as(&user).await.assert_redirect();
    let emails = mail.queued::<laravel::auth::VerificationEmail>();
    assert_eq!(emails.len(), 1);
    let link = &emails[0].mailable().url;
    app.get(link).acting_as(&other).await.assert_status(403);
    app.get(format!("{link}&tampered=1"))
        .acting_as(&user)
        .await
        .assert_status(403);
    app.get(link).acting_as(&user).await.assert_redirect_to("/dashboard");
    let id = user.id;
    let verified = db::query!("SELECT email_verified_at IS NOT NULL FROM users WHERE id={id}")
        .scalar::<bool>()
        .await?;
    assert_eq!(verified, Some(true));
    Ok(())
}

#[laravel::test]
async fn owner_invites_verified_user_and_only_invitee_can_accept(app: Application) -> laravel::Result<()> {
    let owner = User::factory().create().await?;
    let member = User::factory().create().await?;
    let outsider = User::factory().create().await?;
    let org = app::domains::organizations::actions::create_organization::execute(
        owner.id,
        app::domains::organizations::dto::organization::CreateOrganization {
            name: "Members fixture".into(),
        },
    )
    .await?;
    let invite_url = format!("/organizations/{org}/invitations");
    app.post(&invite_url)
        .acting_as(&outsider)
        .form([("email", member.email.as_str()), ("role", "member")])
        .await
        .assert_status(404);
    app.post(&invite_url)
        .acting_as(&owner)
        .form([("email", member.email.as_str()), ("role", "owner")])
        .await
        .assert_invalid(&["role"]);
    app.post(&invite_url)
        .acting_as(&owner)
        .form([("email", member.email.as_str()), ("role", "member")])
        .await
        .assert_redirect_to(format!("/organizations/{org}"));
    let member_id = member.id;
    let invitation=db::query!("SELECT id::text FROM organization_invitations WHERE invitee_id={member_id} AND organization_id=CAST({org} AS uuid)").scalar::<String>().await?.unwrap();
    let accept = format!("/invitations/{invitation}/accept");
    app.post(&accept).acting_as(&outsider).await.assert_status(404);
    app.get(format!("/organizations/{org}"))
        .acting_as(&member)
        .await
        .assert_status(404);
    app.post(&accept)
        .acting_as(&member)
        .await
        .assert_redirect_to("/dashboard");
    app.post(&accept).acting_as(&member).await.assert_status(404);
    app.get(format!("/organizations/{org}"))
        .acting_as(&member)
        .await
        .assert_ok();
    let change = format!("/organizations/{org}/members/{}/role", member.id);
    app.post(&change)
        .acting_as(&member)
        .form([("role", "admin")])
        .await
        .assert_status(404);
    app.post(&change)
        .acting_as(&owner)
        .form([("role", "admin")])
        .await
        .assert_redirect_to(format!("/organizations/{org}"));
    let role = db::query!(
        "SELECT role FROM organization_memberships WHERE organization_id=CAST({org} AS uuid) AND user_id={member_id}"
    )
    .scalar::<String>()
    .await?;
    assert_eq!(role.as_deref(), Some("admin"));
    app.post(format!("/organizations/{org}/members/{}/remove", owner.id))
        .acting_as(&owner)
        .await
        .assert_status(404);
    app.post(format!("/organizations/{org}/members/{}/remove", member.id))
        .acting_as(&owner)
        .await
        .assert_redirect_to(format!("/organizations/{org}"));
    app.get(format!("/organizations/{org}"))
        .acting_as(&member)
        .await
        .assert_status(404);
    Ok(())
}

fn invitation_only_app() -> Application {
    app::testing::configure()
        .with_env("ROXI_WEB_INVITE_ONLY", "true")
        .create()
}

#[laravel::test(app = invitation_only_app)]
async fn invitation_only_blocks_public_registration_before_validation(app: Application) -> laravel::Result<()> {
    app.get("/register").await.assert_status(404);
    app.post("/register")
        .form([("email", "invalid")])
        .await
        .assert_status(404);
    app.post("/register")
        .form([
            ("name", "Uninvited"),
            ("email", "uninvited@example.test"),
            ("password", "A-strong-fixture-password-42!"),
            ("password_confirmation", "A-strong-fixture-password-42!"),
        ])
        .await
        .assert_status(404);
    assert!(
        User::query()
            .filter(User::email.eq("uninvited@example.test"))
            .first()
            .await?
            .is_none()
    );
    app.get("/login").await.assert_ok();
    Ok(())
}

fn local_auth_app() -> Application {
    app::testing::configure()
        .with_envs([
            ("ROXI_WEB_LOCAL_AUTH", "true"),
            ("ROXI_GOOGLE_ONLY", "false"),
            ("ROXI_WEB_INVITE_ONLY", "false"),
            ("MAIL_MAILER", "log"),
        ])
        .create()
}

#[laravel::test(app = local_auth_app)]
async fn local_registration_and_password_login_require_no_google_or_mail(app: Application) -> laravel::Result<()> {
    let email = "local-pilot@example.test";
    let password = "Strong-local-fixture-password-42!";
    app.get("/register").await.assert_ok();
    let registration = app
        .post("/register")
        .form([
            ("name", "Local Pilot"),
            ("email", email),
            ("password", password),
            ("password_confirmation", password),
        ])
        .await;
    registration.assert_redirect_to("/dashboard");
    let user = User::query().filter(User::email.eq(email)).first().await?.unwrap();
    assert!(user.email_verified_at.is_none());
    assert!(!user.google_invited);
    registration.assert_authenticated_as(&user);
    app.post("/verify-email").acting_as(&user).await.assert_status(404);
    app.post("/organizations")
        .acting_as(&user)
        .form([("name", "Unauthorized")])
        .await
        .assert_status(403);
    let logged_in = app
        .post("/login")
        .form([("email", email), ("password", password)])
        .await;
    logged_in.assert_authenticated_as(&user);
    app.get("/dashboard").with_cookies_from(&logged_in).await.assert_ok();
    let id = user.id;
    // Simulate trusted operator confirmation; no browser route can set this field.
    db::query!("UPDATE users SET email_verified_at=now() WHERE id={id}")
        .update()
        .await?;
    app.post("/organizations")
        .with_cookies_from(&logged_in)
        .form([("name", "Approved workspace")])
        .await
        .assert_redirect_to("/dashboard");
    Ok(())
}

#[laravel::test]
async fn operator_provision_is_atomic_and_scoped(_app: Application) -> laravel::Result<()> {
    use app::domains::identity::actions::provision_admin::{self, Account, Organization};
    let owner = User::factory().create().await?;
    let target = User::factory().unverified().create().await?;
    let org = app::domains::organizations::actions::create_organization::execute(
        owner.id,
        app::domains::organizations::dto::organization::CreateOrganization {
            name: "Existing org".into(),
        },
    )
    .await?;
    let org_id = uuid::Uuid::parse_str(&org).unwrap();
    let id = target.id;
    assert!(
        provision_admin::execute(Account::Existing { id, password: None }, Organization::Existing(org_id))
            .await
            .is_err()
    );
    let password = laravel::hash::make("fixture-operator-password-42!").await?;
    let (actual, role) = provision_admin::execute(
        Account::Existing {
            id,
            password: Some(password),
        },
        Organization::Existing(org_id),
    )
    .await?;
    assert_eq!(actual, org);
    assert_eq!(role, "admin");
    assert_eq!(
        db::query!("SELECT email_verified_at IS NOT NULL FROM users WHERE id={id}")
            .scalar::<bool>()
            .await?,
        Some(true)
    );
    let (_, role) = provision_admin::execute(
        Account::Existing {
            id: owner.id,
            password: None,
        },
        Organization::Existing(org_id),
    )
    .await?;
    assert_eq!(role, "owner");
    let email = "new-admin-fixture@example.test".to_owned();
    let password = laravel::hash::make("fixture-operator-password-42!").await?;
    assert!(
        provision_admin::execute(
            Account::New {
                name: "New account".into(),
                email: email.clone(),
                password
            },
            Organization::Existing(uuid::Uuid::nil())
        )
        .await
        .is_err()
    );
    assert!(User::query().filter(User::email.eq(&email)).first().await?.is_none());
    let password = laravel::hash::make("fixture-operator-password-42!").await?;
    let (_, role) = provision_admin::execute(
        Account::New {
            name: "New account".into(),
            email: email.clone(),
            password,
        },
        Organization::New("New workspace".into()),
    )
    .await?;
    assert_eq!(role, "owner");
    assert!(
        User::query()
            .filter(User::email.eq(&email))
            .first()
            .await?
            .unwrap()
            .email_verified_at
            .is_some()
    );
    Ok(())
}
