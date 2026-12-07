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

pub use app::{configure, create};
