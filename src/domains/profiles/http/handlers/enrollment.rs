use crate::{
    domains::{
        devices::dto::enrollment::ApproveEnrollment, organizations::actions::list_organizations,
        profiles::actions::approve_profile,
    },
    models::User,
};
use laravel::{
    auth::Authenticated,
    inertia::{self, Page, props},
    prelude::*,
};

pub async fn show(user: Authenticated<User>, request: Request) -> laravel::Result<Page> {
    laravel::abort_unless(crate::config::alpha_web::enrollment_allowed(&request), 404)?;
    laravel::abort_unless(user.email_verified_at.is_some(), 403)?;
    let organizations = list_organizations::execute(user.id).await?;
    Ok(inertia::render(
        "Connect",
        props! { organizations=>organizations, accountEmail=>&user.email },
    ))
}

#[laravel::input]
#[validate(authenticated)]
pub struct Approval {
    #[validate(required, max_length(36))]
    pub organization_id: String,
    #[validate(required, max_length(24))]
    pub code: String,
    #[validate(required, max_length(64))]
    pub fingerprint: String,
}

pub async fn store(user: Authenticated<User>, Valid(input): Valid<Approval>) -> laravel::Result<Redirect> {
    approve_profile::execute(
        user.id,
        ApproveEnrollment {
            organization_id: input.organization_id,
            code: input.code,
            fingerprint: input.fingerprint,
        },
    )
    .await?;
    Ok(Redirect::to("/dashboard").with("status", "Device approved. Return to the agent to finish enrollment."))
}

#[laravel::input]
#[validate(authenticated)]
pub struct ManagedApproval {
    #[validate(required, max_length(36))]
    pub organization_id: String,
    #[validate(required, max_length(24))]
    pub code: String,
    #[validate(required, max_length(64))]
    pub fingerprint: String,
    #[validate(required, max_length(64))]
    pub csr_digest: String,
}

pub async fn store_managed(
    user: Authenticated<User>,
    Valid(input): Valid<ManagedApproval>,
) -> laravel::Result<Redirect> {
    approve_profile::execute_managed(
        user.id,
        ApproveEnrollment {
            organization_id: input.organization_id,
            code: input.code,
            fingerprint: input.fingerprint,
        },
        &input.csr_digest,
    )
    .await?;
    Ok(Redirect::to("/dashboard").with(
        "status",
        "Device and exact certificate request approved. Return to the agent.",
    ))
}

pub async fn reapprove_managed(
    user: Authenticated<User>,
    Valid(input): Valid<ManagedApproval>,
) -> laravel::Result<Redirect> {
    crate::domains::profiles::actions::reapprove_certificate::execute(
        user.id,
        ApproveEnrollment {
            organization_id: input.organization_id,
            code: input.code,
            fingerprint: input.fingerprint,
        },
        &input.csr_digest,
    )
    .await?;
    Ok(Redirect::to("/dashboard").with(
        "status",
        "Initial certificate request reapproved. Resume the same agent profile.",
    ))
}
