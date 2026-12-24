//! End-to-end tests of a session start: the core with real TLS against the
//! fake phone.
//!
//! Responsibilities: authentication, a refused version and a refused
//! certificate.
//!
//! Does not own: a transport or a real phone.
//!
//! Dependencies: `aa-fake-phone`, `aa-core`, `aa-tls`, `rcgen`.
//!
//! Constraints: no I/O; certificates are generated at run time.

use aa_core::{CloseReason, Engine, Event, Limits};
use aa_fake_phone::{FakePhone, Script};
use aa_tls::TlsClient;
use rcgen::{CertifiedKey, generate_simple_self_signed};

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
/// `script` and accepts the certificate `accepted`.
fn exchange(
    head_unit: &CertifiedKey<rcgen::KeyPair>,
    accepted: Vec<u8>,
    script: Script,
) -> Outcome {
    let client = TlsClient::new(
        head_unit.cert.pem().as_bytes(),
        head_unit.signing_key.serialize_pem().as_bytes(),
    )
    .expect("credentials");
    let mut engine = Engine::new(Limits::default(), client.connect().expect("connect"));
    let mut phone = FakePhone::new(accepted, script).expect("phone");
    let mut moved = true;
    while moved {
        moved = false;
        while let Some(frame) = engine.poll_transmit() {
            moved = true;
            // A refusing phone still has its alert to deliver.
            let _ = phone.receive(&frame);
        }
        while let Some(frame) = phone.poll_transmit() {
            moved = true;
            engine.receive(&frame);
        }
    }
    Outcome {
        events: std::iter::from_fn(|| engine.poll_event()).collect(),
        authenticated: phone.authenticated(),
    }
}

/// The whole session start succeeds, and the phone's first encrypted message
/// arrives.
///
/// Test case: TC-108
/// Verifies: F-05, I-05
#[test]
fn session_authenticates() {
    let head_unit = credentials();
    let outcome = exchange(&head_unit, head_unit.cert.der().to_vec(), Script::Normal);
    assert!(outcome.authenticated);
    assert_eq!(
        outcome.events,
        [
            Event::VersionAgreed { major: 6, minor: 1 },
            Event::Authenticated,
            Event::Unhandled {
                channel: 0,
                id: 5,
                len: 0
            },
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
    let outcome = exchange(&head_unit, accepted, Script::IncompatibleVersion);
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
    let outcome = exchange(&credentials(), other, Script::Normal);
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
