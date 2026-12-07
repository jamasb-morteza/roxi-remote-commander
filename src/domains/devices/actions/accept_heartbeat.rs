use crate::domains::devices::{
    dto::heartbeat::{Heartbeat, MAX_FRAME_BYTES},
    services::session_fence::{Reject, SessionFence},
};
use std::time::Instant;

/// Pure validation spike; not wired to HTTP, MCP or a socket.
pub fn execute(session: &mut SessionFence, frame: &[u8], current_generation: u64, now: Instant) -> Result<(), Reject> {
    if frame.len() > MAX_FRAME_BYTES {
        return Err(Reject::Oversize);
    }
    let decoded: Heartbeat = serde_json::from_slice(frame).map_err(|_| Reject::Malformed)?;
    session.accept(decoded, current_generation, now)
}
