use crate::domains::organizations::http::handlers::memberships;
use crate::domains::profiles::http::handlers::profiles;
use crate::domains::projects::http::handlers::projects;
use crate::domains::{devices::http::handlers::devices, identity::http::handlers::verification};
use laravel::http::middleware::PreventRequestForgery;
use laravel::prelude::*;

use crate::domains::{identity::http::handlers::sessions, organizations::http::handlers::organizations};
use crate::http::handlers::{agent_download, docs, welcome};
use laravel::auth::{Authenticate, RedirectIfAuthenticated};
use laravel::http::middleware::Throttle;

pub fn routes(route: &mut Router) {
    route.get("/", welcome::show);
    route.get("/docs", docs::show);
    route
        .get("/commander/install", agent_download::install_script)
        .middleware(Throttle::per_minute(30).bucket("agent-download"));
    route
        .get("/install.sh", agent_download::install_script)
        .middleware(Throttle::per_minute(30).bucket("agent-download"));
    route
        .get("/downloads/roxicommander-linux-x86_64", agent_download::agent_binary)
        .middleware(Throttle::per_minute(15).bucket("agent-download"));
    route
        .get(
            "/downloads/roxicommander-linux-x86_64.sha256",
            agent_download::agent_checksum,
        )
        .middleware(Throttle::per_minute(30).bucket("agent-download"));
    route.middleware(RedirectIfAuthenticated).group(|route| {
        route.get("/login", sessions::show_login);
        route
            .post(
                "/auth/google/credential",
                crate::domains::identity::http::handlers::google::login,
            )
            .middleware(Throttle::per_minute(10).bucket("google-login"));
        route
            .get("/register", sessions::show_register)
            .middleware(crate::http::middleware::allow_public_registration);
        route
            .post("/login", sessions::login)
            .middleware(crate::http::middleware::allow_password_auth)
            .middleware(Throttle::per_minute(5).bucket("login"));
        route
            .post("/register", sessions::register)
            .middleware(crate::http::middleware::allow_public_registration)
            .middleware(Throttle::per_minute(3).bucket("register"));
    });
    route.middleware(Authenticate).group(|route| {
        route.post("/logout", sessions::logout);
        route
            .post(
                "/connect/managed/reapprove",
                crate::domains::profiles::http::handlers::enrollment::reapprove_managed,
            )
            .middleware(crate::http::middleware::allow_enrollment)
            .middleware(Throttle::per_minute(5).bucket("browser-enrollment"));
        route
            .post(
                "/connect/managed",
                crate::domains::profiles::http::handlers::enrollment::store_managed,
            )
            .middleware(crate::http::middleware::allow_enrollment)
            .middleware(Throttle::per_minute(5).bucket("browser-enrollment"));
        route.get("/connect", crate::domains::profiles::http::handlers::enrollment::show);
        route
            .post("/connect", crate::domains::profiles::http::handlers::enrollment::store)
            .middleware(crate::http::middleware::allow_enrollment)
            .middleware(Throttle::per_minute(5).bucket("browser-enrollment"));

        route.get("/verify-email", verification::notice);
        route
            .post("/verify-email", verification::resend)
            .middleware(crate::http::middleware::allow_mail_verification)
            .middleware(Throttle::per_minute(3).bucket("verify-resend"));
        route
            .get("/verify-email/{id}/{hash}", verification::verify)
            .middleware(crate::http::middleware::allow_mail_verification)
            .middleware(Throttle::per_minute(6).bucket("verify-link"));
        route
            .post("/organizations/{id}/pairing/approve", devices::approve)
            .middleware(Throttle::per_minute(5).bucket("pair-approve"));
        route
            .post("/organizations/{id}/devices/{device_id}/revoke", devices::revoke)
            .middleware(Throttle::per_minute(10).bucket("device-revoke"));
        route
            .post("/organizations/{org}/profiles/approve", profiles::approve)
            .middleware(Throttle::per_minute(5).bucket("profile-approve"));
        route
            .post("/organizations/{org}/profiles/{profile}/revoke", profiles::revoke)
            .middleware(Throttle::per_minute(10).bucket("profile-revoke"));
        route.get("/dashboard", organizations::index);
        route
            .post("/organizations/{id}/invitations", memberships::invite)
            .middleware(Throttle::per_minute(10).bucket("org-invite"));
        route
            .post("/invitations/{id}/accept", memberships::accept)
            .middleware(Throttle::per_minute(10).bucket("org-accept"));
        route
            .post("/organizations/{id}/members/{user_id}/role", memberships::change)
            .middleware(Throttle::per_minute(10).bucket("org-role"));
        route
            .post("/organizations/{id}/members/{user_id}/remove", memberships::remove)
            .middleware(Throttle::per_minute(10).bucket("org-remove"));
        route
            .post("/organizations", organizations::store)
            .middleware(Throttle::per_minute(10).bucket("organizations"));
        route.get("/organizations/{id}", organizations::show);
        route
            .post("/organizations/{id}/mcp/enable", organizations::enable_mcp)
            .middleware(Throttle::per_minute(15).bucket("org-mcp-toggle"));
        route
            .post("/organizations/{id}/mcp/disable", organizations::disable_mcp)
            .middleware(Throttle::per_minute(15).bucket("org-mcp-toggle"));
        route
            .post(
                "/organizations/{id}/certificates/approve",
                crate::domains::connections::http::handlers::certificates::approve,
            )
            .middleware(Throttle::per_minute(5).bucket("certificate-approve"));
        route
            .post(
                "/organizations/{org}/certificates/{device}/{fingerprint}/revoke",
                crate::domains::connections::http::handlers::certificates::revoke,
            )
            .middleware(Throttle::per_minute(5).bucket("certificate-revoke"));
        route.get(
            "/organizations/{id}/monitoring",
            crate::domains::monitoring::http::handlers::monitoring::show,
        );
        route.get(
            "/organizations/{id}/monitoring/{device}/rollup",
            crate::domains::monitoring::http::handlers::monitoring::rollup,
        );
        route
            .post("/organizations/{org}/projects", projects::store)
            .middleware(Throttle::per_minute(30).bucket("project-write"));
        route.get("/organizations/{org}/projects/{project}", projects::show);
        route
            .post("/organizations/{org}/projects/{project}/rename", projects::rename)
            .middleware(Throttle::per_minute(30).bucket("project-write"));
        route
            .post("/organizations/{org}/projects/{project}/transfer", projects::transfer)
            .middleware(Throttle::per_minute(20).bucket("project-write"));
        route
            .post("/organizations/{org}/projects/{project}/delete", projects::destroy)
            .middleware(Throttle::per_minute(20).bucket("project-write"));
        route
            .post(
                "/organizations/{org}/projects/{project}/machines",
                projects::machine_context,
            )
            .middleware(Throttle::per_minute(30).bucket("project-write"));
        route.get(
            "/organizations/{org}/projects/{project}/jobs/{job}/result",
            crate::domains::jobs::http::handlers::intents::result,
        );
        route.get(
            "/organizations/{org}/projects/{project}/jobs",
            crate::domains::jobs::http::handlers::intents::show,
        );
        route
            .post(
                "/organizations/{org}/projects/{project}/jobs",
                crate::domains::jobs::http::handlers::intents::store,
            )
            .middleware(Throttle::per_minute(20).bucket("job-intent"));
        route
            .post(
                "/organizations/{org}/projects/{project}/jobs/routed",
                crate::domains::jobs::http::handlers::intents::store_routed,
            )
            .middleware(Throttle::per_minute(20).bucket("job-intent"));
        route
            .post(
                "/organizations/{org}/projects/{project}/jobs/{job}/cancel",
                crate::domains::jobs::http::handlers::intents::cancel,
            )
            .middleware(Throttle::per_minute(20).bucket("job-intent"));

        route
            .post("/organizations/{org}/projects/{project}/members", projects::set_member)
            .middleware(Throttle::per_minute(30).bucket("project-write"));
        route
            .post(
                "/organizations/{org}/projects/{project}/members/{user}/remove",
                projects::remove_member,
            )
            .middleware(Throttle::per_minute(30).bucket("project-write"));
        route
            .post(
                "/organizations/{org}/projects/{project}/workspaces",
                projects::workspace,
            )
            .middleware(Throttle::per_minute(30).bucket("project-write"));
        route
            .post("/organizations/{org}/projects/{project}/folders", projects::add_folder)
            .middleware(Throttle::per_minute(30).bucket("project-write"));
        route
            .post(
                "/organizations/{org}/projects/{project}/workspaces/{workspace}/bindings",
                projects::bind,
            )
            .middleware(Throttle::per_minute(30).bucket("project-write"));
        route
            .post(
                "/organizations/{org}/projects/{project}/bindings/{binding}/revoke",
                projects::revoke_binding,
            )
            .middleware(Throttle::per_minute(30).bucket("project-write"));
        route
            .post(
                "/organizations/{org}/projects/{project}/bindings/{binding}/grants",
                projects::grant,
            )
            .middleware(Throttle::per_minute(30).bucket("project-write"));
        route
            .post(
                "/organizations/{org}/projects/{project}/bindings/{binding}/grants/{user}/remove",
                projects::remove_grant,
            )
            .middleware(Throttle::per_minute(30).bucket("project-write"));
    });

    route
        .fallback(async || laravel::abort(404))
        .without_middleware::<PreventRequestForgery>();
}
