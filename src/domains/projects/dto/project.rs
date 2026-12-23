#[laravel::input]
#[validate(authenticated)]
pub struct CreateNamedResource {
    #[validate(required, max_length(120))]
    pub name: String,
}
#[laravel::input]
#[validate(authenticated)]
pub struct TransferProjectInput {
    #[validate(required, max_length(36))]
    pub target_organization_id: String,
}
#[laravel::input]
#[validate(authenticated)]
pub struct ProjectMemberInput {
    #[validate(required, max_length(20))]
    pub user_id: String,
    #[validate(required, one_of(["developer", "viewer"]))]
    pub role: String,
}
#[laravel::input]
#[validate(authenticated)]
pub struct BindingInput {
    #[validate(required, max_length(36))]
    pub device_id: String,
    #[validate(required, max_length(4096))]
    pub requested_root: String,
}
#[laravel::input]
#[validate(authenticated)]
pub struct GrantInput {
    #[validate(required, max_length(20))]
    pub user_id: String,
    #[validate(max_length(20))]
    pub capability: Option<String>,
    pub capabilities: Option<Vec<String>>,
}
#[laravel::input]
#[validate(authenticated)]
pub struct QuickFolderInput {
    #[validate(required, max_length(120))]
    pub name: String,
    #[validate(required, max_length(36))]
    pub device_id: String,
    #[validate(required, max_length(4096))]
    pub requested_root: String,
    #[validate(max_length(20))]
    pub capability: Option<String>,
    pub capabilities: Option<Vec<String>>,
}
