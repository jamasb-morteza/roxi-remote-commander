#![cfg(any(target_os = "linux", target_os = "windows"))]
pub mod cli;
pub mod connections;
pub mod journal;
pub mod platform;
pub mod profiles;
pub mod resources;
#[cfg(target_os = "linux")]
pub mod scheduler;
pub type Result<T> = std::result::Result<T, Error>;
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("local I/O failed")]
    Io(#[from] std::io::Error),
    #[error("local journal failed")]
    Db(#[from] sqlx::Error),
    #[error("invalid or unauthorized input")]
    Invalid,
    #[error("resource capacity exceeded")]
    Capacity,
    #[error("conflicting state")]
    Conflict,
    #[error("file mutation may have committed; durability is uncertain, re-read before retrying")]
    MutationOutcomeUnknown,
    #[error("sandbox command did not complete successfully; see JSON receipt")]
    ProcessExited,
    #[error("process outcome unknown; inspect the durable journal before any new request")]
    ProcessOutcomeUnknown,
    #[error("transport unavailable")]
    Transport,
    #[error("authentication rejected")]
    Authentication,
    #[error("unsupported or unsafe isolation")]
    Isolation,
}

pub mod filesystem;

pub mod daemon;

pub mod process;

pub mod jobs;
