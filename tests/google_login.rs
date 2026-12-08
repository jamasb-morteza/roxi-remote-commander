use app::{
    domains::identity::{actions::google_login, services::google_token::VerifiedGoogleIdentity},
    models::User,
};
use laravel::{db, testing::prelude::*};

fn identity(email: &str, subject: &str, nonce: &str) -> VerifiedGoogleIdentity {
    VerifiedGoogleIdentity {
        email: email.into(),
        subject: subject.into(),
        nonce: nonce.into(),
    }
}

#[laravel::test]
async fn google_only_invited_users_can_link_and_nonce_is_single_use(_app: Application) -> laravel::Result<()> {
    let user = User::factory().unverified().create().await?;
    let email = user.email.clone();
    let id = user.id;
    db::query!("UPDATE users SET google_invited=true WHERE id={id}")
        .update()
        .await?;
    let linked = google_login::execute(identity(&email, "google-1", "nonce-1")).await?;
    assert_eq!(linked.id, id);
    assert!(linked.email_verified_at.is_some());
    assert_eq!(linked.google_subject.as_deref(), Some("google-1"));
    assert!(
        google_login::execute(identity(&email, "google-1", "nonce-1"))
            .await
            .is_err()
    );
    assert!(
        google_login::execute(identity(&email, "google-2", "nonce-2"))
            .await
            .is_err()
    );
    assert_eq!(
        google_login::execute(identity(&email, "google-1", "nonce-3")).await?.id,
        id
    );
    let ordinary = User::factory().create().await?;
    assert!(
        google_login::execute(identity(&ordinary.email, "google-3", "nonce-4"))
            .await
            .is_err()
    );
    assert!(
        google_login::execute(identity("unknown@gmail.com", "google-4", "nonce-5"))
            .await
            .is_err()
    );
    let other = User::factory().unverified().create().await?;
    let other_id = other.id;
    db::query!("UPDATE users SET google_invited=true WHERE id={other_id}")
        .update()
        .await?;
    assert!(
        google_login::execute(identity(&other.email, "google-1", "nonce-6"))
            .await
            .is_err()
    );
    Ok(())
}

fn google_app() -> Application {
    app::testing::configure()
        .with_envs([
            ("ROXI_GOOGLE_ONLY", "true"),
            ("GOOGLE_CLIENT_ID", "123-fixture.apps.googleusercontent.com"),
        ])
        .create()
}

#[laravel::test(app = google_app)]
async fn google_only_disables_password_registration_and_unbound_tokens(app: Application) -> laravel::Result<()> {
    app.get("/login").await.assert_ok();
    app.get("/register").await.assert_status(404);
    app.post("/login")
        .form([("email", "pilot@gmail.com"), ("password", "wrong")])
        .await
        .assert_status(404);
    app.post("/auth/google/credential")
        .json(serde_json::json!({"credential":"fake"}))
        .await
        .assert_status(403);
    let user = User::factory().unverified().create().await?;
    app.post("/verify-email").acting_as(&user).await.assert_status(404);
    Ok(())
}
