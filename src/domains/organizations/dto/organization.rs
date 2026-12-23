#[laravel::input]
#[validate(authenticated)]
pub struct CreateOrganization {
    #[validate(required, max_length(120))]
    pub name: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct InviteMember {
    #[transform(lowercase)]
    #[validate(required, email, max_length(254))]
    pub email: String,
    #[validate(required, one_of(["member", "admin"]))]
    pub role: String,
}

#[laravel::input]
#[validate(authenticated)]
pub struct ChangeMemberRole {
    #[validate(required, one_of(["member", "admin"]))]
    pub role: String,
}
