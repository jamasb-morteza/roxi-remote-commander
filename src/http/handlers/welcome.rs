use laravel::inertia::{self, Page, props};

pub async fn show() -> Page {
    inertia::render(
        "Welcome",
        props! { laravelVersion => laravel::VERSION, registrationOpen => crate::config::alpha_web::registration_open() },
    )
}
