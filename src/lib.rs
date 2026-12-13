mod app;
pub mod config;
mod console;
pub mod domains;
pub mod events;
pub mod http;
pub mod listeners;
#[cfg(feature = "mcp-for-laravel-rust")]
pub mod mcp;
pub mod models;
pub mod routes;
#[path = "../database/seeders/mod.rs"]
pub mod seeders;
pub mod testing;

#[cfg(feature = "local-mcp-oauth")]
pub use app::configure_production_local_oauth;
pub use app::{configure, configure_runtime, create};
