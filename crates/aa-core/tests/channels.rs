//! Tests of the channels of `aa_core::Engine`.
//!
//! Responsibilities: opening channels, messages in both directions, the bounds
//! of what waits to be sent and polled, and what a printed event holds.
//!
//! Does not own: the steps before the channels (see `session.rs` and
//! `discovery.rs`).
//!
//! Dependencies: `aa-core` only.
//!
//! Constraints: no I/O.

mod common;

use aa_core::{CloseReason, Engine, Event, HeadUnit, Limits, SendError, Service};
use common::*;

/// Returns a running engine with the services 3 and 4, its queues emptied.
fn running(limits: Limits) -> Engine {
    let mut head_unit = HeadUnit::default();
    head_unit.services = vec![Service::new(3), Service::new(4)];
    let mut engine = engine_at(limits, head_unit, now());
    for bytes in [&VERSION_OK[..], &HANDSHAKE_DONE, &DISCOVERY_REQUEST] {
        engine.receive(bytes, now());
    }
    sent(&mut engine);
    events(&mut engine);
    engine
}

/// Returns an encrypted frame with the whole message `id` and `body`, shorter
/// than 250 bytes. `flags` are those of the frame.
fn frame(channel: u8, flags: u8, id: u8, body: &[u8]) -> Vec<u8> {
    let len = u8::try_from(body.len() + 3).expect("short body");
    let mut frame = vec![channel, flags, 0, len, b'E', 0, id];
    frame.extend_from_slice(body);
    frame
}

/// Returns a channel open request on `channel` for `service`.
fn open_request(channel: u8, service: u8) -> Vec<u8> {
    // Priority 0, then the service ID; a control message.
    frame(channel, 0x0F, 7, &[8, 0, 0x10, service])
}

/// Returns a running engine with channel 3 open, its queues emptied.
fn opened(limits: Limits) -> Engine {
    let mut engine = running(limits);
    engine.receive(&open_request(3, 3), now());
    sent(&mut engine);
    events(&mut engine);
    engine
}

/// A request for a registered service opens its channel.
///
/// Test case: TC-124
/// Verifies: F-03
#[test]
fn registered_service_opens_its_channel() {
    let mut engine = running(Limits::default());
    engine.receive(&open_request(3, 3), now());
    assert_eq!(events(&mut engine), [Event::ChannelOpened { channel: 3 }]);
    // Channel 3, one encrypted control frame: message 8 with status 0.
    assert_eq!(sent(&mut engine), [frame(3, 0x0F, 8, &[8, 0])]);
}

/// Only one request for a registered service on its own channel is accepted.
///
/// Test case: TC-125
/// Verifies: Q-01
#[test]
fn other_channel_open_requests_close() {
    let unexpected = |channel| CloseReason::UnexpectedMessage { channel, id: 7 };
    let limits = Limits::default();
    // Unregistered service.
    assert_eq!(
        close_reason(running(limits), &open_request(5, 5)),
        unexpected(5)
    );
    // Service of another channel.
    assert_eq!(
        close_reason(running(limits), &open_request(3, 4)),
        unexpected(3)
    );
    // Opened twice.
    assert_eq!(
        close_reason(opened(limits), &open_request(3, 3)),
        unexpected(3)
    );
    // A field that ends in the middle.
    assert_eq!(
        close_reason(running(limits), &frame(3, 0x0F, 7, &[8])),
        CloseReason::Protocol(aa_core::CoreError::MalformedMessage { id: 7 })
    );
    // A message on a channel that is not open.
    assert_eq!(
        close_reason(running(limits), &frame(3, 0x0B, 9, &[1])),
        CloseReason::UnexpectedMessage { channel: 3, id: 9 }
    );
}

/// A message on an open channel arrives whole; a control message that is not
/// handled does not.
///
/// Test case: TC-126
/// Verifies: F-03
#[test]
fn message_on_an_open_channel_arrives() {
    let mut engine = opened(Limits::default());
    engine.receive(&frame(3, 0x0B, 7, &[1, 2]), now());
    engine.receive(&frame(3, 0x0F, 9, &[1]), now());
    assert_eq!(
        events(&mut engine),
        [
            Event::Message {
                channel: 3,
                id: 7,
                body: vec![1, 2]
            },
            Event::Unhandled {
                channel: 3,
                id: 9,
                len: 1
            },
        ]
    );
}

/// A large message leaves in frames that are encrypted on their own.
///
/// Test case: TC-127
/// Verifies: F-03
#[test]
fn large_message_leaves_in_encrypted_frames() {
    let mut engine = opened(Limits::default());
    assert_eq!(engine.send_message(3, 9, &vec![0xAB; 40_000]), Ok(()));
    let frames = sent(&mut engine);
    // Channel and flags: first, middle and last, each encrypted.
    let heads: Vec<_> = frames.iter().map(|f| (f[0], f[1])).collect();
    assert_eq!(heads, [(3, 0x09), (3, 0x08), (3, 0x0A)]);
    // The first frame carries the total length of the plaintext.
    assert_eq!(frames[0][4..8], 40_002_u32.to_be_bytes());
    assert_eq!(frames[0][8..11], [b'E', 0, 9]);
}

/// Nothing is sent on a channel that is not open, or after the end.
///
/// Test case: TC-128
/// Verifies: F-03
#[test]
fn sending_needs_an_open_channel() {
    let mut engine = opened(Limits::default());
    assert_eq!(
        engine.send_message(4, 9, &[1]),
        Err(SendError::ChannelNotOpen)
    );
    assert_eq!(
        engine.send_message(0, 9, &[1]),
        Err(SendError::ChannelNotOpen)
    );
    assert!(sent(&mut engine).is_empty());
    engine.receive(&open_request(3, 3), now());
    assert_eq!(engine.send_message(3, 9, &[1]), Err(SendError::Closed));
}

/// Message bytes that wait to be polled are bounded.
///
/// Test case: TC-129
/// Verifies: Q-02
#[test]
fn waiting_message_bytes_are_bounded() {
    let limits = Limits::default().with_max_pending_event_bytes(8);
    let message = frame(3, 0x0B, 9, &[0; 5]);

    let mut polled = opened(limits);
    for _ in 0..3 {
        polled.receive(&message, now());
        assert_eq!(events(&mut polled).len(), 1);
    }

    let mut engine = opened(limits);
    engine.receive(&message, now());
    engine.receive(&message, now());
    assert_eq!(
        events(&mut engine).pop(),
        Some(Event::Closed(CloseReason::Overflow))
    );
}

/// Printing an event does not print what the phone sent.
///
/// Test case: TC-144
/// Verifies: Q-04
#[test]
fn printed_events_hold_no_message_bytes() {
    let event = Event::Message {
        channel: 3,
        id: 9,
        body: vec![0xAB; 2],
    };
    assert_eq!(
        format!("{event:?}"),
        "Message { channel: 3, id: 9, len: 2 }"
    );
}

/// A message that does not fit the send queue ends the session.
///
/// Test case: TC-145
/// Verifies: Q-02
#[test]
fn message_over_the_send_limit_closes() {
    let mut engine = opened(Limits::default().with_max_pending_transmit_bytes(256));
    assert_eq!(engine.send_message(3, 9, &[0; 256]), Err(SendError::Closed));
    assert_eq!(events(&mut engine), [Event::Closed(CloseReason::Overflow)]);
    assert!(sent(&mut engine).is_empty());
}

/// The close of a channel whose service the engine does not run is reported,
/// and the channel takes no more messages.
///
/// Test case: TC-296
/// Verifies: F-03
#[test]
fn a_closed_channel_of_an_unrun_service_is_reported() {
    let mut engine = opened(Limits::default());
    engine.receive(&frame(3, 0x0F, 9, &[]), now());
    assert_eq!(
        events(&mut engine),
        [Event::Unhandled {
            channel: 3,
            id: 9,
            len: 0
        }]
    );
    assert_eq!(
        engine.send_message(3, 0x8000, b""),
        Err(SendError::ChannelNotOpen)
    );
}
