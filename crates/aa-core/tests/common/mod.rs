//! Shared stand-ins and helpers of the session tests.
//!
//! Responsibilities: a fake TLS, message bytes and engine setup.
//!
//! Does not own: the assertions of the tests.
//!
//! Dependencies: `aa-core` only.
//!
//! Constraints: no I/O.

use std::time::Instant;

use aa_core::{CloseReason, Engine, Event, HeadUnit, Limits, Service, Tls, TlsError};

/// A stand-in for TLS: its first flight is `hello`, the input `mid` is answered
/// with `more`, `done` ends the handshake, `bad` fails and leaves `alert` to be
/// sent, `leak` yields plaintext,
/// decryption drops the first byte of each input, and encryption puts `E`
/// before each write.
#[derive(Default)]
pub struct FakeTls {
    /// Whether `done` has arrived.
    done: bool,
    /// Whether the first flight was taken.
    greeted: bool,
    /// "Encrypted" bytes that wait to be taken: each write after an `E`.
    written: Vec<u8>,
    /// Whether the second flight waits to be taken.
    answer: bool,
}

impl Tls for FakeTls {
    fn read_tls(&mut self, input: &[u8], plaintext: &mut Vec<u8>) -> Result<(), TlsError> {
        if input == b"bad" {
            // As TLS does, leave an alert to be sent.
            self.written.extend_from_slice(b"alert");
            return Err(TlsError {
                reason: "bad record".to_owned(),
            });
        }
        if self.done {
            plaintext.extend_from_slice(&input[1..]);
        }
        if input == b"leak" {
            plaintext.extend_from_slice(input);
        }
        self.answer |= input == b"mid";
        self.done |= input == b"done";
        Ok(())
    }

    fn write_plaintext(&mut self, plaintext: &[u8]) -> Result<(), TlsError> {
        self.written.push(b'E');
        self.written.extend_from_slice(plaintext);
        Ok(())
    }

    fn take_output(&mut self, out: &mut Vec<u8>) {
        out.append(&mut self.written);
        if !self.greeted {
            out.extend_from_slice(b"hello");
            self.greeted = true;
        }
        if std::mem::take(&mut self.answer) {
            out.extend_from_slice(b"more");
        }
    }

    fn is_handshaking(&self) -> bool {
        !self.done
    }
}

/// Version response 6.1 with status 0.
pub const VERSION_OK: [u8; 12] = [0, 0x03, 0, 8, 0, 2, 0, 6, 0, 1, 0, 0];
/// TLS data that ends the fake handshake.
pub const HANDSHAKE_DONE: [u8; 10] = [0, 0x03, 0, 6, 0, 3, b'd', b'o', b'n', b'e'];
/// Encrypted message on channel 0 with ID 9, which is not handled, and a byte.
#[allow(dead_code, reason = "not used by every test file")]
pub const ENCRYPTED_ID_9: [u8; 8] = [0, 0x0B, 0, 4, b'E', 0, 9, 9];
/// Encrypted service discovery request without a body.
#[allow(dead_code, reason = "not used by every test file")]
pub const DISCOVERY_REQUEST: [u8; 7] = [0, 0x0B, 0, 3, b'E', 0, 5];

/// Returns the current time. Tests that do not measure time pass it on.
pub fn now() -> Instant {
    Instant::now()
}

/// Returns an engine over [`FakeTls`].
#[allow(dead_code, reason = "not used by every test file")]
pub fn engine_with(limits: Limits) -> Engine {
    engine_at(limits, HeadUnit::default(), now())
}

/// Returns an engine over [`FakeTls`] that started at `start`.
pub fn engine_at(limits: Limits, head_unit: HeadUnit, start: Instant) -> Engine {
    Engine::new(limits, head_unit, Box::new(FakeTls::default()), start)
}

/// Returns every frame waiting to be sent.
pub fn sent(engine: &mut Engine) -> Vec<Vec<u8>> {
    std::iter::from_fn(|| engine.poll_transmit()).collect()
}

/// Returns every waiting event.
pub fn events(engine: &mut Engine) -> Vec<Event> {
    std::iter::from_fn(|| engine.poll_event()).collect()
}

/// Returns an engine that has sent authentication complete, with its queues
/// emptied.
#[allow(dead_code, reason = "not used by every test file")]
pub fn authenticated(limits: Limits) -> Engine {
    let mut engine = engine_with(limits);
    engine.receive(&VERSION_OK, now());
    engine.receive(&HANDSHAKE_DONE, now());
    sent(&mut engine);
    events(&mut engine);
    engine
}

/// Feeds `bytes` to a new engine and returns the reason it closed.
///
/// # Panics
///
/// Panics if the last event is not `Closed`.
#[allow(dead_code, reason = "not used by every test file")]
pub fn close_reason(mut engine: Engine, bytes: &[u8]) -> CloseReason {
    engine.receive(bytes, now());
    match events(&mut engine).pop() {
        Some(Event::Closed(reason)) => reason,
        other => panic!("not closed: {other:?}"),
    }
}

/// Returns the encrypted frame that carries message `id` with `body` on
/// `channel`, as [`FakeTls`] reads and writes it.
#[allow(dead_code, reason = "not used by every test file")]
pub fn frame(channel: u8, id: u16, body: &[u8]) -> Vec<u8> {
    let len = u16::try_from(body.len() + 3).expect("one frame");
    let mut frame = vec![channel, 0x0B];
    frame.extend_from_slice(&len.to_be_bytes());
    frame.push(b'E');
    frame.extend_from_slice(&id.to_be_bytes());
    frame.extend_from_slice(body);
    frame
}

/// Returns an engine that offers `services`, has advertised them and has the
/// channel of each one open, with its queues emptied.
#[allow(dead_code, reason = "not used by every test file")]
pub fn running(limits: Limits, services: Vec<Service>) -> Engine {
    let mut head_unit = HeadUnit::default();
    // A channel is opened once, however often its number is listed.
    let ids: std::collections::BTreeSet<u8> = services.iter().map(|service| service.id).collect();
    head_unit.services = services;
    let mut engine = engine_at(limits, head_unit, now());
    engine.receive(&VERSION_OK, now());
    engine.receive(&HANDSHAKE_DONE, now());
    engine.receive(&DISCOVERY_REQUEST, now());
    for id in ids {
        let mut open = frame(id, 7, &[0x08, 0x00, 0x10, id]);
        // The request carries the control flag.
        open[1] = 0x0F;
        engine.receive(&open, now());
    }
    sent(&mut engine);
    events(&mut engine);
    engine
}
