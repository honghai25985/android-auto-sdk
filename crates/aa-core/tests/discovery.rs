//! Tests of service discovery and the setup timeout of `aa_core::Engine`.
//!
//! Responsibilities: the discovery response, the services it lists and the
//! deadline of the session setup.
//!
//! Does not own: the steps before authentication (see `session.rs`).
//!
//! Dependencies: `aa-core` only.
//!
//! Constraints: no I/O; time is passed in.

mod common;

use std::time::{Duration, Instant};

use aa_core::{CloseReason, Engine, Event, HeadUnit, Limits, Service};
use common::*;

/// Time the phone has to ask for the services.
const SETUP: Duration = Duration::from_secs(30);

/// Returns a head unit with the services `ids` and no identity strings.
fn anonymous(ids: &[u8]) -> HeadUnit {
    let mut head_unit = HeadUnit::default();
    for text in [
        &mut head_unit.manufacturer,
        &mut head_unit.model,
        &mut head_unit.model_year,
        &mut head_unit.vehicle_id,
        &mut head_unit.make,
        &mut head_unit.head_unit_model,
        &mut head_unit.software_build,
        &mut head_unit.software_version,
        &mut head_unit.display_name,
    ] {
        text.clear();
    }
    head_unit.services = ids.iter().copied().map(Service::new).collect();
    head_unit
}

/// Returns an authenticated engine that started at `start`.
fn waiting(head_unit: HeadUnit, start: Instant) -> Engine {
    let mut engine = engine_at(Limits::default(), head_unit, start);
    engine.receive(&VERSION_OK, start);
    engine.receive(&HANDSHAKE_DONE, start);
    sent(&mut engine);
    events(&mut engine);
    engine
}

/// Returns the body of the discovery response that the engine sends.
fn response_body(mut engine: Engine) -> Vec<u8> {
    engine.receive(&DISCOVERY_REQUEST, now());
    assert_eq!(events(&mut engine), [Event::ServicesAdvertised]);
    let frames = sent(&mut engine);
    let [frame] = frames.as_slice() else {
        panic!("frames: {frames:?}");
    };
    // Channel 0, one encrypted frame; then the stand-in's `E` and message 6.
    assert_eq!(&frame[..2], [0, 0x0B]);
    assert_eq!(&frame[4..7], [b'E', 0, 6]);
    frame[7..].to_vec()
}

/// The response lists exactly the registered services.
///
/// Test case: TC-118
/// Verifies: F-06
#[test]
fn discovery_lists_the_registered_services() {
    let body = response_body(waiting(anonymous(&[3, 4]), now()));
    // Two services with their IDs, then the left-hand driver position.
    assert_eq!(body, [0x0a, 2, 8, 3, 0x0a, 2, 8, 4, 0x30, 0]);
}

/// Without configuration nothing is advertised, and the identity is generic.
///
/// Test case: TC-119
/// Verifies: F-06
#[test]
fn nothing_is_advertised_by_default() {
    let body = response_body(waiting(HeadUnit::default(), now()));
    // Field 1, a service, would come first.
    assert_eq!(body.first(), Some(&0x12));
    assert!(body.windows(6).any(|w| w == b"aa-lib"));
}

/// A phone that does not ask in time ends the session.
///
/// Test case: TC-120
/// Verifies: F-07
#[test]
fn setup_times_out() {
    let start = now();
    let mut engine = waiting(HeadUnit::default(), start);
    engine.tick(start + Duration::from_millis(29_999));
    assert_eq!(engine.poll_event(), None);
    engine.tick(start + SETUP);
    assert_eq!(events(&mut engine), [Event::Closed(CloseReason::Timeout)]);

    // A late request does not revive a session without a tick.
    let mut late = waiting(HeadUnit::default(), start);
    late.receive(&DISCOVERY_REQUEST, start + SETUP);
    assert_eq!(events(&mut late), [Event::Closed(CloseReason::Timeout)]);
    assert!(sent(&mut late).is_empty());
}

/// The engine names its next deadline.
///
/// Test case: TC-121
/// Verifies: F-07
#[test]
fn next_deadline_is_the_setup_timeout() {
    let start = now();
    let mut engine = engine_at(Limits::default(), HeadUnit::default(), start);
    assert_eq!(engine.next_deadline(), Some(start + SETUP));
    engine.tick(start + SETUP);
    assert_eq!(engine.next_deadline(), None);
}

/// Discovery happens once.
///
/// Test case: TC-122
/// Verifies: Q-01
#[test]
fn second_discovery_request_closes() {
    let mut engine = waiting(HeadUnit::default(), now());
    engine.receive(&DISCOVERY_REQUEST, now());
    events(&mut engine);
    assert_eq!(
        close_reason(engine, &DISCOVERY_REQUEST),
        CloseReason::UnexpectedMessage { channel: 0, id: 5 }
    );
}

/// Channel 0 and repeated IDs are not services.
///
/// Test case: TC-123
/// Verifies: F-06
#[test]
fn invalid_services_are_not_advertised() {
    let body = response_body(waiting(anonymous(&[0, 3, 3]), now()));
    assert_eq!(body, [0x0a, 2, 8, 3, 0x30, 0]);
}

/// An answer that does not fit the send queue ends the session, and no part of
/// it is left to send.
///
/// Test case: TC-143
/// Verifies: Q-02
#[test]
fn discovery_response_over_the_send_limit_closes() {
    let mut limits = Limits::default();
    // Room for the session start, not for the answer.
    limits.max_pending_transmit_bytes = 32;
    let mut engine = engine_at(limits, HeadUnit::default(), now());
    engine.receive(&VERSION_OK, now());
    sent(&mut engine);
    engine.receive(&HANDSHAKE_DONE, now());
    sent(&mut engine);
    events(&mut engine);
    engine.receive(&DISCOVERY_REQUEST, now());
    assert_eq!(events(&mut engine), [Event::Closed(CloseReason::Overflow)]);
    assert!(sent(&mut engine).is_empty());
}
