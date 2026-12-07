use crate::{
    domains::organizations::{
        actions::{accept_invitation, change_member_role, invite_member, remove_member},
        dto::organization::{ChangeMemberRole, InviteMember},
    },
    models::User,
};
use laravel::{auth::Authenticated, prelude::*};

pub async fn invite(
    user: Authenticated<User>,
    Params(org): Params<String>,
    Valid(input): Valid<InviteMember>,
) -> laravel::Result<Redirect> {
    invite_member::execute(user.id, &org, input).await?;
    Ok(Redirect::to(format!("/organizations/{org}")).with("status", "Invitation created."))
}
pub async fn accept(user: Authenticated<User>, Params(id): Params<String>) -> laravel::Result<Redirect> {
    accept_invitation::execute(user.id, &id).await?;
    Ok(Redirect::to("/dashboard"))
}
pub async fn change(
    user: Authenticated<User>,
    Params((org, target)): Params<(String, i64)>,
    Valid(input): Valid<ChangeMemberRole>,
) -> laravel::Result<Redirect> {
    change_member_role::execute(user.id, &org, target, &input.role).await?;
    Ok(Redirect::to(format!("/organizations/{org}")))
}
pub async fn remove(
    user: Authenticated<User>,
    Params((org, target)): Params<(String, i64)>,
) -> laravel::Result<Redirect> {
    remove_member::execute(user.id, &org, target).await?;
    Ok(Redirect::to(format!("/organizations/{org}")))
}
