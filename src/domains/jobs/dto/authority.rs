//! Private, versioned job authority contract; not an Agent or public API.
use super::{managed_mutation, managed_process, managed_read};
use crate::domains::connections::dto::session::SessionIdentity;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub const VERSION: u16 = 1;
pub const MAX_BYTES: usize = 512 * 1024;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Scope {
    pub session_id: Uuid,
    pub organization_id: Uuid,
    pub device_id: Uuid,
    pub profile_id: Uuid,
    pub generation: i64,
    pub certificate_fingerprint: String,
}

impl Scope {
    pub fn from_session(session: &SessionIdentity, fingerprint: &str) -> Option<Self> {
        let scope = Self {
            session_id: session.session_id.parse().ok()?,
            organization_id: session.organization_id.parse().ok()?,
            device_id: session.device_id.parse().ok()?,
            profile_id: session.profile_id.parse().ok()?,
            generation: session.generation,
            certificate_fingerprint: fingerprint.into(),
        };
        scope.valid().then_some(scope)
    }

    pub fn valid(&self) -> bool {
        !self.session_id.is_nil()
            && !self.organization_id.is_nil()
            && !self.device_id.is_nil()
            && !self.profile_id.is_nil()
            && self.generation > 0
            && self.certificate_fingerprint.len() == 64
            && self
                .certificate_fingerprint
                .bytes()
                .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
    }

    pub fn session(&self) -> SessionIdentity {
        SessionIdentity {
            session_id: self.session_id.to_string(),
            organization_id: self.organization_id.to_string(),
            device_id: self.device_id.to_string(),
            profile_id: self.profile_id.to_string(),
            generation: self.generation,
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "lane", content = "command", rename_all = "snake_case", deny_unknown_fields)]
pub enum Command {
    Read(managed_read::Command),
    Mutation(managed_mutation::Command),
    Process(managed_process::Command),
}

impl Command {
    pub fn job(&self) -> Uuid {
        match self {
            Self::Read(c) => c.job(),
            Self::Mutation(c) => c.job(),
            Self::Process(c) => c.job(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub version: u16,
    pub request_id: Uuid,
    pub scope: Scope,
    pub command: Command,
}
impl Request {
    pub fn valid(&self) -> bool {
        self.version == VERSION && !self.request_id.is_nil() && self.scope.valid() && !self.command.job().is_nil()
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "lane", content = "outcome", rename_all = "snake_case", deny_unknown_fields)]
pub enum Outcome {
    Read(managed_read::Outcome),
    Mutation(managed_mutation::Outcome),
    Process(managed_process::Outcome),
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Reply {
    pub version: u16,
    pub request_id: Uuid,
    pub outcome: Outcome,
}
