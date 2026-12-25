//! Tests of how `aa_core::Engine` ends a session by goodbye.
//!
//! Responsibilities: the phone's goodbye and the caller's shutdown.
//!
//! Also: what stays to be sent after a TLS failure, against the stand-in.
//!
//! Does not own: the alert bytes of real TLS (see the tests of
//! `aa-fake-phone`).
//!
//! Dependencies: `aa-core` only.
//!
//! Constraints: no I/O; time is passed in.

mod common;

use std::time::Duration;

use aa_core::{CloseReason, CoreError, Engine, Event, HeadUnit, Limits, SendError, TlsError};
use common::*;

/// Time the phone has to answer a goodbye.
const WAIT: Duration = Duration::from_secs(1);
/// An encrypted goodbye request with reason 1, a selection of the user.
const GOODBYE: [u8; 9] = [0, 0x0B, 0, 5, b'E', 0, 15, 8, 1];
/// An encrypted goodbye response.
const GOODBYE_ANSWER: [u8; 7] = [0, 0x0B, 0, 3, b'E', 0, 16];

/// Returns the events after a shutdown's end.
fn closed_by_shutdown() -> [Event; 1] {
    [Event::Closed(CloseReason::LocalShutdown)]
}

/// The phone's goodbye is answered, and the answer can still be sent.
///
/// Test case: TC-135
/// Verifies: F-07
#[test]
fn phone_goodbye_is_answered() {
    let mut engine = authenticated(Limits::default());
    engine.receive(&GOODBYE, now());
    assert_eq!(
        events(&mut engine),
        [Event::Closed(CloseReason::PhoneGoodbye { reason: 1 })]
    );
    assert_eq!(sent(&mut engine), [GOODBYE_ANSWER]);
    assert_eq!(engine.next_deadline(), None);

    assert_eq!(
        close_reason(
            authenticated(Limits::default()),
            &[0, 0x0B, 0, 4, b'E', 0, 15, 8]
        ),
        CloseReason::Protocol(CoreError::MalformedMessage { id: 15 })
    );
}

/// A shutdown says goodbye and ends on the answer or after one second.
///
/// Test case: TC-136
/// Verifies: F-07
#[test]
fn shutdown_says_goodbye_and_waits() {
    let start = now();
    let mut engine = authenticated(Limits::default());
    engine.shutdown(start);
    assert_eq!(sent(&mut engine), [GOODBYE]);
    assert_eq!(engine.poll_event(), None);
    assert_eq!(engine.next_deadline(), Some(start + WAIT));
    assert_eq!(engine.send_message(3, 9, &[]), Err(SendError::Closed));
    // Other messages no longer matter.
    engine.receive(&ENCRYPTED_ID_9, start);
    assert_eq!(engine.poll_event(), None);
    engine.receive(&GOODBYE_ANSWER, start);
    assert_eq!(events(&mut engine), closed_by_shutdown());

    let mut unanswered = authenticated(Limits::default());
    unanswered.shutdown(start);
    unanswered.tick(start + Duration::from_millis(999));
    assert_eq!(unanswered.poll_event(), None);
    unanswered.tick(start + WAIT);
    assert_eq!(events(&mut unanswered), closed_by_shutdown());

    // Both sides say goodbye at once.
    let mut both = authenticated(Limits::default());
    both.shutdown(start);
    sent(&mut both);
    both.receive(&GOODBYE, start);
    assert_eq!(sent(&mut both), [GOODBYE_ANSWER]);
    assert_eq!(events(&mut both), closed_by_shutdown());
}

/// However often a session is shut down, it ends once.
///
/// Test case: TC-137
/// Verifies: F-07
#[test]
fn shutdown_ends_a_session_once() {
    let start = now();
    let mut early: Engine = engine_with(Limits::default());
    early.shutdown(start);
    early.shutdown(start);
    assert_eq!(events(&mut early), closed_by_shutdown());
    assert!(sent(&mut early).is_empty());

    let mut twice = authenticated(Limits::default());
    twice.shutdown(start);
    twice.shutdown(start + Duration::from_millis(500));
    assert_eq!(sent(&mut twice), [GOODBYE]);
    twice.tick(start + WAIT);
    twice.shutdown(start + WAIT);
    assert_eq!(events(&mut twice), closed_by_shutdown());
}

/// A TLS failure after authentication keeps what was queued and adds the alert.
///
/// Test case: TC-147
/// Verifies: F-05
#[test]
fn tls_failure_keeps_the_queue_and_adds_the_alert() {
    let mut engine = authenticated(Limits::default());
    // A ping of the phone, so that its answer is waiting.
    engine.receive(&[0, 0x0B, 0, 5, b'E', 0, 11, 8, 1], now());
    engine.receive(&[0, 0x0B, 0, 3, b'b', b'a', b'd'], now());
    assert_eq!(
        events(&mut engine),
        [Event::Closed(CloseReason::Tls(TlsError {
            reason: "bad record".to_owned()
        }))]
    );
    assert_eq!(
        sent(&mut engine),
        [
            &[0, 0x0B, 0, 5, b'E', 0, 12, 8, 1][..],
            &[0, 0x0B, 0, 5, b'a', b'l', b'e', b'r', b't'],
        ]
    );
}

/// A running session stops pinging once it said goodbye.
///
/// Test case: TC-148
/// Verifies: F-07
#[test]
fn no_ping_after_a_goodbye() {
    let start = now();
    let mut engine = engine_at(Limits::default(), HeadUnit::default(), start);
    // The phone asks for a ping every 100 ms, less than the goodbye wait.
    let mut version = VERSION_OK.to_vec();
    version.extend_from_slice(&[0x0A, 6, 0x0A, 4, 0x08, 100, 0x10, 100]);
    version[3] += 8;
    for bytes in [&version[..], &HANDSHAKE_DONE, &DISCOVERY_REQUEST] {
        engine.receive(bytes, start);
    }
    sent(&mut engine);
    events(&mut engine);

    engine.shutdown(start);
    engine.tick(start + Duration::from_millis(500));
    assert_eq!(sent(&mut engine), [GOODBYE]);
    assert_eq!(engine.poll_event(), None);
}

/// A shutdown does not hide that the phone was already too late.
///
/// Test case: TC-149
/// Verifies: F-07
#[test]
fn shutdown_after_a_deadline_reports_the_timeout() {
    let start = now();
    let mut engine = engine_at(Limits::default(), HeadUnit::default(), start);
    engine.shutdown(start + Duration::from_secs(30));
    assert_eq!(events(&mut engine), [Event::Closed(CloseReason::Timeout)]);
}
