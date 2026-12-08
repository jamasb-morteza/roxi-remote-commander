use crate::{domains::identity::dto::credentials::Registration, models::User};
use laravel::model::create;

pub async fn execute(input: Registration) -> laravel::Result<User> {
    create!(User {
        name: &input.name,
        email: &input.email,
        password: &input.password,
        google_invited: false
    })
    .await
}
