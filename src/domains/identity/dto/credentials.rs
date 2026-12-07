use crate::models::User;
use laravel::hash::Password;

#[laravel::input]
#[validate(anyone)]
pub struct Registration {
    #[validate(required, max_length(120))]
    pub name: String,
    #[transform(lowercase)]
    #[validate(required, email, max_length(254), unique(User::email))]
    pub email: String,
    #[validate(required, password, confirmed)]
    pub password: Password,
}

#[laravel::input]
#[validate(anyone)]
pub struct Login {
    #[transform(lowercase)]
    #[validate(required, email, max_length(254))]
    pub email: String,
    #[validate(required)]
    pub password: Password,
}
