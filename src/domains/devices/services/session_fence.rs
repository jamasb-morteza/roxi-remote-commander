use crate::domains::devices::dto::heartbeat::{Heartbeat, HeartbeatBody, OFFLINE_THRESHOLD_SECS, PROTOCOL_VERSION};
use std::time::{Duration, Instant};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reject {
    InvalidSession,
    Revoked,
    StaleGeneration,
    WrongDirection,
    UnsupportedVersion,
    Replay,
    SequenceGap,
    SequenceExhausted,
    InvalidMessageId,
    Oversize,
    Malformed,
    ClockRegression,
}

/// Prototype for an already authenticated device session. No authentication is performed here.
#[derive(Debug)]
pub struct SessionFence {
    session_id: Uuid,
    generation: u64,
    last_sequence: u64,
    last_seen: Instant,
    revoked: bool,
}

impl SessionFence {
    pub fn new(session_id: Uuid, generation: u64, now: Instant) -> Result<Self, Reject> {
        if session_id.is_nil() || generation == 0 {
            return Err(Reject::InvalidSession);
        }
        Ok(Self {
            session_id,
            generation,
            last_sequence: 0,
            last_seen: now,
            revoked: false,
        })
    }

    pub fn revoke(&mut self) {
        self.revoked = true;
    }
    pub fn last_sequence(&self) -> u64 {
        self.last_sequence
    }

    pub fn is_online(&self, now: Instant) -> bool {
        !self.revoked
            && now
                .checked_duration_since(self.last_seen)
                .is_some_and(|elapsed| elapsed < Duration::from_secs(OFFLINE_THRESHOLD_SECS))
    }

    pub fn accept(&mut self, frame: Heartbeat, current_generation: u64, now: Instant) -> Result<(), Reject> {
        if self.revoked {
            return Err(Reject::Revoked);
        }
        if frame.version != PROTOCOL_VERSION {
            return Err(Reject::UnsupportedVersion);
        }
        if frame.session_id != self.session_id {
            return Err(Reject::InvalidSession);
        }
        if frame.generation != self.generation || self.generation != current_generation {
            return Err(Reject::StaleGeneration);
        }
        if frame.body != HeartbeatBody::Heartbeat {
            return Err(Reject::WrongDirection);
        }
        if frame.message_id.is_nil() {
            return Err(Reject::InvalidMessageId);
        }
        if frame.sequence <= self.last_sequence {
            return Err(Reject::Replay);
        }
        let next = self.last_sequence.checked_add(1).ok_or(Reject::SequenceExhausted)?;
        if frame.sequence != next {
            return Err(Reject::SequenceGap);
        }
        if now < self.last_seen {
            return Err(Reject::ClockRegression);
        }
        self.last_sequence = frame.sequence;
        self.last_seen = now;
        Ok(())
    }
}
