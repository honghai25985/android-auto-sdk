//! Tests of the session start of `aa_core::Engine` against hand-written bytes.
//!
//! Responsibilities: version exchange, handshake order, authentication
//! complete, rejected input and bounded queues.
//!
//! Does not own: real TLS (see `aa-tls` and `aa-fake-phone`).
//!
//! Dependencies: `aa-core` only.
//!
//! Constraints: no I/O.

mod common;

use aa_core::{CloseReason, CoreError, Event, Limits};
use common::*;

/// A new engine asks for version 6.1.
///
/// Test case: TC-083
/// Verifies: F-04
#[test]
fn new_engine_sends_the_version_request() {
    let mut engine = engine_with(Limits::default());
    assert_eq!(sent(&mut engine), [[0, 3, 0, 6, 0, 1, 0, 6, 0, 1]]);
    assert_eq!(engine.poll_event(), None);
}

/// An accepted version is reported and the first TLS flight is sent.
///
/// Test case: TC-084
/// Verifies: F-04
#[test]
fn version_response_starts_tls() {
    let mut engine = engine_with(Limits::default());
    sent(&mut engine);
    engine.receive(&VERSION_OK, now());
    assert_eq!(
        events(&mut engine),
        [Event::VersionAgreed { major: 6, minor: 1 }]
    );
    assert_eq!(
        sent(&mut engine),
        [[0, 3, 0, 7, 0, 3, b'h', b'e', b'l', b'l', b'o']]
    );
}

/// The status 0xffff closes the session with the phone's version.
///
/// Test case: TC-085
/// Verifies: F-04
#[test]
fn incompatible_version_closes() {
    let response = [0, 3, 0, 8, 0, 2, 0, 1, 0, 7, 0xFF, 0xFF];
    assert_eq!(
        close_reason(engine_with(Limits::default()), &response),
        CloseReason::IncompatibleVersion { major: 1, minor: 7 }
    );
}

/// A response without a status is malformed.
///
/// Test case: TC-086
/// Verifies: Q-01
#[test]
fn short_version_response_closes() {
    let response = [0, 3, 0, 4, 0, 2, 0, 6];
    assert_eq!(
        close_reason(engine_with(Limits::default()), &response),
        CloseReason::Protocol(CoreError::MalformedMessage { id: 2 })
    );
}

/// The end of the handshake sends authentication complete once.
///
/// Test case: TC-087
/// Verifies: F-05
#[test]
fn handshake_end_sends_auth_complete() {
    let mut engine = engine_with(Limits::default());
    engine.receive(&VERSION_OK, now());
    sent(&mut engine);
    events(&mut engine);
    engine.receive(&HANDSHAKE_DONE, now());
    assert_eq!(events(&mut engine), [Event::Authenticated]);
    assert_eq!(sent(&mut engine), [[0, 3, 0, 4, 0, 4, 0x08, 0x00]]);
}

/// A TLS failure closes the session.
///
/// Test case: TC-088
/// Verifies: F-05
#[test]
fn tls_failure_closes() {
    let mut engine = engine_with(Limits::default());
    engine.receive(&VERSION_OK, now());
    let bad = [0, 3, 0, 5, 0, 3, b'b', b'a', b'd'];
    let reason = close_reason(engine, &bad);
    assert!(matches!(reason, CloseReason::Tls(_)), "{reason:?}");
}

/// TLS data before the version response is refused.
///
/// Test case: TC-089
/// Verifies: Q-01
#[test]
fn message_out_of_state_closes() {
    assert_eq!(
        close_reason(engine_with(Limits::default()), &HANDSHAKE_DONE),
        CloseReason::UnexpectedMessage { channel: 0, id: 3 }
    );
}

/// Frames are plaintext before authentication and encrypted after it.
///
/// Test case: TC-090
/// Verifies: Q-01
#[test]
fn encryption_must_match_the_state() {
    assert_eq!(
        close_reason(engine_with(Limits::default()), &ENCRYPTED_ID_9),
        CloseReason::Protocol(CoreError::UnexpectedEncrypted { channel: 0 })
    );
    assert_eq!(
        close_reason(authenticated(Limits::default()), &VERSION_OK),
        CloseReason::Protocol(CoreError::UnexpectedPlaintext { channel: 0 })
    );
}

/// A decrypted message that is not handled yet is reported.
///
/// Test case: TC-091
/// Verifies: F-05
#[test]
fn encrypted_message_is_reported() {
    let mut engine = authenticated(Limits::default());
    engine.receive(&ENCRYPTED_ID_9, now());
    let expected = Event::Unhandled {
        channel: 0,
        id: 9,
        len: 1,
    };
    assert_eq!(events(&mut engine), [expected]);
}

/// Input split into single bytes gives the same frames and events.
///
/// Test case: TC-092
/// Verifies: F-05
#[test]
fn single_bytes_give_the_same_result() {
    let wire = [&VERSION_OK[..], &HANDSHAKE_DONE, &ENCRYPTED_ID_9].concat();
    let mut whole = engine_with(Limits::default());
    whole.receive(&wire, now());
    let mut split = engine_with(Limits::default());
    for byte in &wire {
        split.receive(&[*byte], now());
    }
    assert_eq!(sent(&mut split), sent(&mut whole));
    let expected = events(&mut whole);
    assert_eq!(expected.len(), 3);
    assert_eq!(events(&mut split), expected);
}

/// A closed session ignores input and queues nothing.
///
/// Test case: TC-093
/// Verifies: Q-01
#[test]
fn nothing_happens_after_closed() {
    let mut engine = engine_with(Limits::default());
    engine.receive(&[0, 0x13, 0, 0], now());
    assert_eq!(
        events(&mut engine),
        [Event::Closed(CloseReason::Protocol(CoreError::BadFlags {
            flags: 0x13
        }))]
    );
    assert_eq!(engine.poll_transmit(), None);
    engine.receive(&VERSION_OK, now());
    assert_eq!(engine.poll_event(), None);
    assert_eq!(engine.poll_transmit(), None);
}

/// A full event queue closes the session.
///
/// Test case: TC-094
/// Verifies: Q-02
#[test]
fn unpolled_events_are_bounded() {
    let mut engine = authenticated(Limits::default().with_max_pending_events(2));
    for _ in 0..100 {
        engine.receive(&ENCRYPTED_ID_9, now());
    }
    let all = events(&mut engine);
    assert_eq!(all.len(), 3);
    assert_eq!(all[2], Event::Closed(CloseReason::Overflow));
}

/// A frame over the send limit closes the session.
///
/// Test case: TC-095
/// Verifies: Q-02
#[test]
fn unpolled_transmit_is_bounded() {
    let mut engine = engine_with(Limits::default().with_max_pending_transmit_bytes(8));
    assert_eq!(engine.poll_transmit(), None);
    assert_eq!(
        engine.poll_event(),
        Some(Event::Closed(CloseReason::Overflow))
    );
}

/// Closing while a message is handled leaves nothing to send.
///
/// Test case: TC-096
/// Verifies: Q-02
#[test]
fn overflow_leaves_nothing_to_send() {
    let mut engine = engine_with(Limits::default().with_max_pending_events(0));
    sent(&mut engine);
    engine.receive(&VERSION_OK, now());
    assert_eq!(events(&mut engine), [Event::Closed(CloseReason::Overflow)]);
    assert_eq!(engine.poll_transmit(), None);
}

/// Every handshake flight of TLS is sent, not only the first.
///
/// Test case: TC-097
/// Verifies: F-05
#[test]
fn handshake_replies_are_sent() {
    let mut engine = engine_with(Limits::default());
    engine.receive(&VERSION_OK, now());
    sent(&mut engine);
    events(&mut engine);
    engine.receive(&[0, 3, 0, 5, 0, 3, b'm', b'i', b'd'], now());
    assert_eq!(
        sent(&mut engine),
        [[0, 3, 0, 6, 0, 3, b'm', b'o', b'r', b'e']]
    );
    assert_eq!(engine.poll_event(), None);
}

/// The send limit covers all unsent frames together.
///
/// Test case: TC-098
/// Verifies: Q-02
#[test]
fn transmit_limit_counts_unsent_frames() {
    // The version request has 10 bytes and the first TLS flight 11.
    let limits = Limits::default().with_max_pending_transmit_bytes(16);
    assert_eq!(
        close_reason(engine_with(limits), &VERSION_OK),
        CloseReason::Overflow
    );

    let mut polled = engine_with(limits);
    sent(&mut polled);
    polled.receive(&VERSION_OK, now());
    assert_eq!(sent(&mut polled).len(), 1);
}

/// Each encrypted frame is decrypted before its fragments are joined.
///
/// Test case: TC-099
/// Verifies: F-05
#[test]
fn fragments_are_decrypted_before_joining() {
    let mut engine = authenticated(Limits::default());
    engine.receive(&[0, 0x09, 0, 3, 0, 0, 0, 4, b'E', 0, 9], now());
    engine.receive(&[0, 0x0A, 0, 3, b'E', 7, 8], now());
    let expected = Event::Unhandled {
        channel: 0,
        id: 9,
        len: 2,
    };
    assert_eq!(events(&mut engine), [expected]);
}

/// Decrypted data before authentication is refused, not dropped.
///
/// Test case: TC-100
/// Verifies: Q-01
#[test]
fn plaintext_during_the_handshake_closes() {
    let mut engine = engine_with(Limits::default());
    engine.receive(&VERSION_OK, now());
    let leak = [0, 3, 0, 6, 0, 3, b'l', b'e', b'a', b'k'];
    assert_eq!(
        close_reason(engine, &leak),
        CloseReason::Protocol(CoreError::MalformedMessage { id: 3 })
    );
}

/// With the default limits, one full read of the smallest encrypted messages
/// does not overflow before the caller can poll.
///
/// Test case: TC-113
/// Verifies: Q-02
#[test]
fn one_read_of_small_messages_fits_the_defaults() {
    // 27 bytes is the smallest frame with a TLS record that holds a message
    // ID: header, then 23 bytes that the stand-in "decrypts" by dropping one.
    let mut frame = vec![0, 0x0B, 0, 23, b'E', 0, 9];
    frame.resize(27, 0);
    let count = 16 * 1024 / frame.len();
    let mut engine = authenticated(Limits::default());
    engine.receive(&frame.repeat(count), now());
    let all = events(&mut engine);
    assert_eq!(all.len(), count);
    assert!(matches!(all.last(), Some(Event::Unhandled { .. })));
}

/// A frame that ends a message and gives no data from TLS closes the session
/// as that, also when the frames before it would make a whole message.
///
/// Test case: TC-284
/// Verifies: F-05, Q-01
#[test]
fn frame_without_data_closes() {
    let expected = CloseReason::Protocol(CoreError::NoPlaintext { channel: 0 });
    let alone = [0, 0x0B, 0, 1, b'E'];
    assert_eq!(
        close_reason(authenticated(Limits::default()), &alone),
        expected
    );
    // A first frame with a whole ID, then a last one with nothing.
    let split = [0, 0x09, 0, 3, 0, 0, 0, 9, b'E', 0, 11, 0, 0x0A, 0, 1, b'E'];
    assert_eq!(
        close_reason(authenticated(Limits::default()), &split),
        expected
    );
}

/// More bytes in one call than the engine holds is the caller's fault, and is
/// reported as that. A call within the limit that does not fit next to what
/// already waits is not.
///
/// Test case: TC-285
/// Verifies: Q-02
#[test]
fn oversized_input_closes() {
    let limits = Limits::default().with_max_inbound_bytes(8);
    assert_eq!(
        close_reason(engine_with(limits), &[0; 9]),
        CloseReason::InputTooLarge { limit: 8, len: 9 }
    );
    let mut engine = engine_with(limits);
    engine.receive(&[0, 3, 0, 4, 0, 2], now());
    assert_eq!(
        close_reason(engine, &[0; 3]),
        CloseReason::Protocol(CoreError::InboundFull {
            limit: 8,
            rejected: 3
        })
    );
}
