//! Explicit deployment switch. Tests use their isolated listeners; production requires
//! an operator-owned service environment. A normal web process never reads CA keys.
pub fn production_enabled() -> bool {
    laravel::config().app.env.as_str() == "production"
        && std::env::var("ROXI_MANAGED_TRANSPORT_ENABLED").as_deref() == Ok("1")
}
pub fn enabled() -> bool {
    laravel::config().app.env.as_str() == "testing" || production_enabled()
}
