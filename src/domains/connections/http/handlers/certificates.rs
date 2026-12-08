use crate::{
    domains::connections::{actions::issue_certificate, dto::issuance::IssueRequest},
    models::User,
};
use laravel::{auth::Authenticated, prelude::*};

#[laravel::input]
#[validate(authenticated)]
pub struct ApproveInput {
    #[validate(required, max_length(20000))]
    pub request_json: String,
}
pub async fn approve(
    user: Authenticated<User>,
    Params(org): Params<String>,
    Valid(input): Valid<ApproveInput>,
) -> laravel::Result<Redirect> {
    laravel::abort_unless(crate::config::managed_transport::enabled(), 404)?;
    let req: IssueRequest = serde_json::from_str(&input.request_json).map_err(|_| laravel::abort(422))?;
    laravel::abort_unless(req.organization_id == org, 404)?;
    issue_certificate::approve(user.id, &req).await?;
    Ok(Redirect::to(format!("/organizations/{org}/monitoring")))
}

pub async fn revoke(
    user: Authenticated<User>,
    Params((org, device, fingerprint)): Params<(String, String, String)>,
) -> laravel::Result<Redirect> {
    crate::domains::connections::actions::certificate_pins::revoke(user.id, &org, &device, &fingerprint).await?;
    Ok(Redirect::to(format!("/organizations/{org}/monitoring")))
}
