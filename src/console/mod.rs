mod inspire;

use laravel::schedule::{self, Schedule};

#[schedule::tasks]
fn schedule(schedule: &mut Schedule) {
    schedule.command("roxi:expire-read-leases").every_minute();
}

mod queue_probe;

pub mod expire_read_leases;
