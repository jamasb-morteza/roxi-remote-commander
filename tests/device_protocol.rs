use app::domains::devices::{
    actions::accept_heartbeat,
    dto::heartbeat::{Heartbeat, HeartbeatBody, MAX_FRAME_BYTES},
    services::session_fence::{Reject, SessionFence},
};
use std::time::{Duration, Instant};
use uuid::Uuid;

fn frame(sequence: u64) -> Heartbeat {
    Heartbeat {
        version: 1,
        session_id: Uuid::from_u128(1),
        generation: 3,
        sequence,
        message_id: Uuid::from_u128(100 + sequence as u128),
        body: HeartbeatBody::Heartbeat,
    }
}
fn session(now: Instant) -> SessionFence {
    SessionFence::new(Uuid::from_u128(1), 3, now).unwrap()
}

#[test]
fn heartbeat_updates_liveness_without_accepting_replays() {
    let now = Instant::now();
    let mut s = session(now);
    s.accept(frame(1), 3, now + Duration::from_secs(20)).unwrap();
    assert_eq!(
        s.accept(frame(1), 3, now + Duration::from_secs(40)),
        Err(Reject::Replay)
    );
    assert!(s.is_online(now + Duration::from_secs(79)));
    assert!(!s.is_online(now + Duration::from_secs(80)));
    assert_eq!(s.last_sequence(), 1);
}

#[test]
fn stale_generation_fences_previous_session() {
    let now = Instant::now();
    let mut s = session(now);
    assert_eq!(s.accept(frame(1), 4, now), Err(Reject::StaleGeneration));
    let mut f = frame(1);
    f.generation = 4;
    assert_eq!(s.accept(f, 4, now), Err(Reject::StaleGeneration));
    assert_eq!(s.last_sequence(), 0);
}

#[test]
fn rejected_frames_do_not_advance_sequence() {
    let now = Instant::now();
    let mut s = session(now);
    let mut f = frame(1);
    f.version = 2;
    assert_eq!(s.accept(f, 3, now), Err(Reject::UnsupportedVersion));
    let mut f = frame(1);
    f.session_id = Uuid::from_u128(2);
    assert_eq!(s.accept(f, 3, now), Err(Reject::InvalidSession));
    let mut f = frame(1);
    f.body = HeartbeatBody::HeartbeatAck;
    assert_eq!(s.accept(f, 3, now), Err(Reject::WrongDirection));
    let mut f = frame(1);
    f.message_id = Uuid::nil();
    assert_eq!(s.accept(f, 3, now), Err(Reject::InvalidMessageId));
    assert_eq!(s.accept(frame(2), 3, now), Err(Reject::SequenceGap));
    assert_eq!(s.last_sequence(), 0);
    s.accept(frame(1), 3, now).unwrap();
    s.accept(frame(2), 3, now).unwrap();
}

#[test]
fn revoked_session_rejects_even_valid_frame() {
    let now = Instant::now();
    let mut s = session(now);
    s.revoke();
    assert_eq!(s.accept(frame(1), 3, now), Err(Reject::Revoked));
    assert!(!s.is_online(now));
}

#[test]
fn validates_wire_shape_and_limits_before_state_change() {
    let now = Instant::now();
    let mut s = session(now);
    assert_eq!(
        accept_heartbeat::execute(&mut s, &vec![0; MAX_FRAME_BYTES + 1], 3, now),
        Err(Reject::Oversize)
    );
    assert_eq!(
        accept_heartbeat::execute(&mut s, b"not json", 3, now),
        Err(Reject::Malformed)
    );
    let mut json = serde_json::to_value(frame(1)).unwrap();
    json["unexpected"] = true.into();
    assert_eq!(
        accept_heartbeat::execute(&mut s, &serde_json::to_vec(&json).unwrap(), 3, now),
        Err(Reject::Malformed)
    );
    assert_eq!(s.last_sequence(), 0);
    accept_heartbeat::execute(&mut s, &serde_json::to_vec(&frame(1)).unwrap(), 3, now).unwrap();
}

#[test]
fn session_constructor_rejects_invalid_identity_and_clock_regression() {
    let now = Instant::now();
    assert!(SessionFence::new(Uuid::nil(), 3, now).is_err());
    assert!(SessionFence::new(Uuid::from_u128(1), 0, now).is_err());
    let mut s = session(now + Duration::from_secs(1));
    assert_eq!(s.accept(frame(1), 3, now), Err(Reject::ClockRegression));
}
