//! End-to-end tests of a session start: the core with real TLS against the
//! fake phone.
//!
//! Responsibilities: authentication and service discovery (also with input one
//! byte at a time), a refused version, a refused certificate, non-TLS handshake
//! bytes and the TLS alert after a failure. The last two cases feed the engine
//! hand-written frames without the fake phone.
//!
//! Does not own: a transport or a real phone.
//!
//! Dependencies: `aa-fake-phone`, `aa-core`, `aa-tls`, `rcgen`.
//!
//! Constraints: no I/O; certificates are generated at run time.

use std::time::Instant;

use aa_core::{CloseReason, Engine, Event, HeadUnit, Limits};
use aa_fake_phone::{FakePhone, Script};
use aa_tls::TlsClient;
use rcgen::{CertifiedKey, generate_simple_self_signed};

/// Piece size that keeps every frame whole.
const WHOLE: usize = usize::MAX;

/// What a finished exchange left behind.
struct Outcome {
    /// Events of the engine, in order.
    events: Vec<Event>,
    /// Whether the phone received authentication complete.
    authenticated: bool,
}

/// Returns a new self-signed head unit certificate and key.
fn credentials() -> CertifiedKey<rcgen::KeyPair> {
    generate_simple_self_signed(vec!["head unit".to_owned()]).expect("generate")
}

/// Runs a session until neither side has bytes to send. The phone follows
/// `script` and accepts the certificate `accepted`. The engine gets the
/// phone's bytes, and the phone the engine's, in pieces of `piece` bytes.
fn exchange(
    head_unit: &CertifiedKey<rcgen::KeyPair>,
    accepted: Vec<u8>,
    script: Script,
    piece: usize,
) -> Outcome {
    let client = TlsClient::new(
        head_unit.cert.pem().as_bytes(),
        head_unit.signing_key.serialize_pem().as_bytes(),
    )
    .expect("credentials");
    let tls = client.connect().expect("connect");
    let mut engine = Engine::new(Limits::default(), HeadUnit::default(), tls, Instant::now());
    let mut phone = FakePhone::new(accepted, script).expect("phone");
    let mut moved = true;
    while moved {
        moved = false;
        while let Some(frame) = engine.poll_transmit() {
            moved = true;
            // A refusing phone still has its alert to deliver.
            for bytes in frame.chunks(piece) {
                let _ = phone.receive(bytes);
            }
        }
        while let Some(frame) = phone.poll_transmit() {
            moved = true;
            for bytes in frame.chunks(piece) {
                engine.receive(bytes, Instant::now());
            }
        }
    }
    Outcome {
        events: std::iter::from_fn(|| engine.poll_event()).collect(),
        authenticated: phone.authenticated(),
    }
}

/// The whole session start succeeds, up to the discovery answer.
///
/// Test case: TC-108
/// Verifies: F-05, I-05
#[test]
fn session_authenticates() {
    let head_unit = credentials();
    let outcome = exchange(
        &head_unit,
        head_unit.cert.der().to_vec(),
        Script::Normal,
        WHOLE,
    );
    assert!(outcome.authenticated);
    assert_eq!(
        outcome.events,
        [
            Event::VersionAgreed { major: 6, minor: 1 },
            Event::Authenticated,
            Event::ServicesAdvertised,
        ]
    );
}

/// A phone that refuses the version is reported.
///
/// Test case: TC-109
/// Verifies: F-04, I-05
#[test]
fn wrong_version_is_reported() {
    let head_unit = credentials();
    let accepted = head_unit.cert.der().to_vec();
    let outcome = exchange(&head_unit, accepted, Script::IncompatibleVersion, WHOLE);
    assert!(!outcome.authenticated);
    assert_eq!(
        outcome.events,
        [Event::Closed(CloseReason::IncompatibleVersion {
            major: 6,
            minor: 1
        })]
    );
}

/// A phone that does not accept the certificate ends the handshake.
///
/// Test case: TC-110
/// Verifies: F-05
#[test]
fn wrong_certificate_is_refused() {
    let other = credentials().cert.der().to_vec();
    let outcome = exchange(&credentials(), other, Script::Normal, WHOLE);
    assert!(!outcome.authenticated);
    assert!(
        matches!(
            outcome.events.last(),
            Some(Event::Closed(CloseReason::Tls(_)))
        ),
        "{:?}",
        outcome.events
    );
}

/// Real TLS still completes when every byte arrives on its own.
///
/// Test case: TC-111
/// Verifies: F-05, Q-01
#[test]
fn session_authenticates_one_byte_at_a_time() {
    let head_unit = credentials();
    let accepted = head_unit.cert.der().to_vec();
    let outcome = exchange(&head_unit, accepted, Script::Normal, 1);
    assert!(outcome.authenticated);
    assert_eq!(outcome.events.len(), 3, "{:?}", outcome.events);
}

/// Bytes that are not TLS, in a handshake message, close the session.
///
/// Test case: TC-112
/// Verifies: F-05, Q-01
#[test]
fn garbage_in_a_real_handshake_closes() {
    let head_unit = credentials();
    let client = TlsClient::new(
        head_unit.cert.pem().as_bytes(),
        head_unit.signing_key.serialize_pem().as_bytes(),
    )
    .expect("credentials");
    let tls = client.connect().expect("connect");
    let mut engine = Engine::new(Limits::default(), HeadUnit::default(), tls, Instant::now());
    // Version 6.1 accepted, then a handshake message of 16 bytes 0xFF.
    engine.receive(&[0, 3, 0, 8, 0, 2, 0, 6, 0, 1, 0, 0], Instant::now());
    engine.receive(&[0, 3, 0, 18, 0, 3], Instant::now());
    engine.receive(&[0xFF; 16], Instant::now());
    let events: Vec<Event> = std::iter::from_fn(|| engine.poll_event()).collect();
    assert!(
        matches!(events.last(), Some(Event::Closed(CloseReason::Tls(_)))),
        "{events:?}"
    );
}

/// After a TLS failure the alert of TLS can still be sent.
///
/// Test case: TC-138
/// Verifies: F-05
#[test]
fn tls_failure_leaves_an_alert_to_send() {
    let head_unit = credentials();
    let client = TlsClient::new(
        head_unit.cert.pem().as_bytes(),
        head_unit.signing_key.serialize_pem().as_bytes(),
    )
    .expect("credentials");
    let tls = client.connect().expect("connect");
    let mut engine = Engine::new(Limits::default(), HeadUnit::default(), tls, Instant::now());
    engine.receive(&[0, 3, 0, 8, 0, 2, 0, 6, 0, 1, 0, 0], Instant::now());
    while engine.poll_transmit().is_some() {}
    engine.receive(&[0, 3, 0, 18, 0, 3], Instant::now());
    engine.receive(&[0xFF; 16], Instant::now());

    let frame = engine.poll_transmit().expect("an alert");
    // Channel 0, one plaintext frame: a handshake message that holds a TLS
    // record of the alert type (21).
    assert_eq!(&frame[..2], [0, 3]);
    assert_eq!(&frame[4..7], [0, 3, 21]);
    assert_eq!(engine.poll_transmit(), None);
}
