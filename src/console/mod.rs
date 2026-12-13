mod inspire;

use laravel::schedule::{self, Schedule};

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.command("roxi:expire-read-leases").every_minute();
    schedule.command("roxi:prune-sessions").every_minute();
    schedule.command("roxi:prune-credentials").hourly();
    schedule.command("roxi:prune-observations").hourly();
    schedule.command("roxi:prune-google-logins").hourly();
}

mod queue_probe;

pub mod expire_read_leases;
pub mod prune_maintenance;

pub mod managed_transport;

mod alpha_user;

mod request_quota;

#[cfg(feature = "local-mcp-oauth")]
mod mcp_owner;
