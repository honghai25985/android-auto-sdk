//! Tests of how `aa_core::Engine` keeps a session alive by ping.
//!
//! Responsibilities: ping requests and answers, the silence timeout and the
//! times that the phone asks for.
//!
//! Does not own: the setup timeout (see `discovery.rs`).
//!
//! Dependencies: `aa-core` only.
//!
//! Constraints: no I/O; time is passed in.

mod common;

use std::time::{Duration, Instant};

use aa_core::{CloseReason, CoreError, Engine, Event, HeadUnit, Limits};
use common::*;

/// Protobuf varints of the times used below, in milliseconds.
const MS_0: &[u8] = &[0];
/// 1 ms.
const MS_1: &[u8] = &[1];
/// 2 000 ms.
const MS_2000: &[u8] = &[0xD0, 0x0F];
/// 3 000 ms.
const MS_3000: &[u8] = &[0xB8, 0x17];
/// 8 000 ms.
const MS_8000: &[u8] = &[0xC0, 0x3E];
/// 9 000 ms.
const MS_9000: &[u8] = &[0xA8, 0x46];
/// The largest value of the field.
const MS_HUGE: &[u8] = &[0xFF, 0xFF, 0xFF, 0xFF, 0x0F];

/// A ping answer of the phone: a message that causes no event.
const PONG: [u8; 9] = [0, 0x0B, 0, 5, b'E', 0, 12, 8, 1];

/// Returns the time `ms` milliseconds after `start`.
fn after(start: Instant, ms: u64) -> Instant {
    start + Duration::from_millis(ms)
}

/// Returns the version response fields that ask for these ping times.
fn settings(timeout: &[u8], interval: &[u8]) -> Vec<u8> {
    let len = u8::try_from(timeout.len() + interval.len() + 2).expect("short");
    // Field 1 (connection), field 1 (ping), then its two fields.
    let mut bytes = vec![0x0A, len + 2, 0x0A, len, 0x08];
    bytes.extend_from_slice(timeout);
    bytes.push(0x10);
    bytes.extend_from_slice(interval);
    bytes
}

/// Returns a running engine that started at `start`, after a version response
/// followed by `options`. Its queues are empty.
fn running(start: Instant, options: &[u8]) -> Engine {
    let mut engine = engine_at(Limits::default(), HeadUnit::default(), start);
    let mut version = VERSION_OK.to_vec();
    version[3] += u8::try_from(options.len()).expect("short options");
    version.extend_from_slice(options);
    for bytes in [&version[..], &HANDSHAKE_DONE, &DISCOVERY_REQUEST] {
        engine.receive(bytes, start);
    }
    sent(&mut engine);
    events(&mut engine);
    engine
}

/// Returns the timestamps of the ping requests waiting to be sent.
fn pings(engine: &mut Engine) -> Vec<u64> {
    sent(engine)
        .iter()
        .map(|frame| {
            // Channel 0, encrypted; message 11, field 1 as a varint.
            assert_eq!(&frame[..2], [0, 0x0B]);
            assert_eq!(&frame[4..8], [b'E', 0, 11, 8]);
            frame[8..]
                .iter()
                .rev()
                .fold(0, |value, byte| (value << 7) | u64::from(byte & 0x7F))
        })
        .collect()
}

/// Asserts that the session pings every `interval` ms and ends after
/// `timeout` ms of silence.
fn assert_times(mut engine: Engine, start: Instant, interval: u64, timeout: u64) {
    engine.tick(after(start, interval - 1));
    assert!(pings(&mut engine).is_empty());
    engine.tick(after(start, interval));
    assert_eq!(pings(&mut engine), [interval * 1_000_000]);
    engine.tick(after(start, timeout - 1));
    assert_eq!(engine.poll_event(), None);
    engine.tick(after(start, timeout));
    assert_eq!(events(&mut engine), [Event::Closed(CloseReason::Timeout)]);
}

/// A running session pings at a steady interval, one request at a time.
///
/// Test case: TC-130
/// Verifies: F-07
#[test]
fn ping_leaves_every_interval() {
    let start = now();
    let mut engine = running(start, &[]);
    assert_eq!(engine.next_deadline(), Some(after(start, 1500)));
    engine.tick(after(start, 1500));
    engine.tick(after(start, 1500));
    assert_eq!(pings(&mut engine), [1_500_000_000]);
    assert_eq!(engine.next_deadline(), Some(after(start, 3000)));
    engine.tick(after(start, 3000));
    assert_eq!(pings(&mut engine), [3_000_000_000]);
}

/// The phone's ping is answered with its own timestamp.
///
/// Test case: TC-131
/// Verifies: F-07
#[test]
fn phone_ping_is_answered() {
    let start = now();
    let mut engine = running(start, &[]);
    engine.receive(&[0, 0x0B, 0, 5, b'E', 0, 11, 8, 42], start);
    assert_eq!(sent(&mut engine), [[0, 0x0B, 0, 5, b'E', 0, 12, 8, 42]]);
    engine.receive(&PONG, start);
    assert_eq!(engine.poll_event(), None);
    assert!(sent(&mut engine).is_empty());
}

/// Silence ends the session, and any message starts the time again.
///
/// Test case: TC-132
/// Verifies: F-07
#[test]
fn silence_times_out() {
    let start = now();
    assert_times(running(start, &[]), start, 1500, 5000);

    let mut heard = running(start, &[]);
    heard.receive(&PONG, after(start, 4000));
    heard.tick(after(start, 8999));
    assert_eq!(heard.poll_event(), None);
    heard.tick(after(start, 9000));
    assert_eq!(events(&mut heard), [Event::Closed(CloseReason::Timeout)]);

    // Not only an answer to a ping counts.
    let mut other = running(start, &[]);
    other.receive(&ENCRYPTED_ID_9, after(start, 4000));
    events(&mut other);
    other.tick(after(start, 8999));
    assert_eq!(other.poll_event(), None);
}

/// The phone's ping times replace the defaults.
///
/// Test case: TC-133
/// Verifies: F-07
#[test]
fn phone_settings_replace_the_defaults() {
    let start = now();
    assert_times(
        running(start, &settings(MS_9000, MS_3000)),
        start,
        3000,
        9000,
    );
}

/// Unusable settings keep the defaults, and the timeout covers two intervals.
///
/// Test case: TC-134
/// Verifies: Q-01
#[test]
fn unusable_settings_keep_the_defaults() {
    let start = now();
    for options in [settings(MS_0, MS_0), Vec::new(), vec![0xFF]] {
        assert_times(running(start, &options), start, 1500, 5000);
    }
    assert_times(
        running(start, &settings(MS_2000, MS_8000)),
        start,
        8000,
        16_000,
    );
}

/// Extreme settings and a clock that goes back do no harm.
///
/// Test case: TC-142
/// Verifies: Q-01
#[test]
fn extreme_settings_and_old_times_do_no_harm() {
    let start = now();
    for options in [settings(MS_HUGE, MS_HUGE), settings(MS_1, MS_1)] {
        assert_times(running(start, &options), start, 1500, 5000);
    }

    let mut engine = running(start, &[]);
    engine.receive(&PONG, after(start, 4000));
    pings(&mut engine);
    engine.tick(start);
    engine.receive(&PONG, start);
    assert!(sent(&mut engine).is_empty());
    assert_eq!(engine.poll_event(), None);
    // The older message does not move the deadline back.
    engine.tick(after(start, 8999));
    assert_eq!(engine.poll_event(), None);
}

/// A ping of the phone that cannot be read ends the session.
///
/// Test case: TC-146
/// Verifies: Q-01
#[test]
fn unreadable_phone_ping_closes() {
    // A field that ends in the middle.
    let cut_off = [0, 0x0B, 0, 4, b'E', 0, 11, 8];
    assert_eq!(
        close_reason(running(now(), &[]), &cut_off),
        CloseReason::Protocol(CoreError::MalformedMessage { id: 11 })
    );
}
