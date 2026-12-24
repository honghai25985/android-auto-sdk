//! Tests of the public API of `aa_core::Engine`: the bound on buffered input.
//!
//! Responsibilities: the limit, rejection of a whole chunk and empty input.
//!
//! Does not own: parsing tests; the engine does not parse yet.
//!
//! Dependencies: `aa-core` only.
//!
//! Constraints: no I/O.

use aa_core::{CoreError, Engine, Limits};

/// A chunk that does not fit is rejected whole; one that fits exactly is kept.
///
/// Test case: TC-025
/// Verifies: Q-01
#[test]
fn inbound_buffer_is_bounded_and_all_or_nothing() {
    let mut engine = Engine::new(Limits::default().with_max_inbound_bytes(4));

    assert_eq!(engine.receive(&[1, 2, 3]), Ok(()));
    assert_eq!(engine.buffered(), 3);

    let full = CoreError::InboundFull {
        limit: 4,
        rejected: 2,
    };
    assert_eq!(engine.receive(&[4, 5]), Err(full));
    assert_eq!(engine.buffered(), 3);

    assert_eq!(engine.receive(&[]), Ok(()));
    assert_eq!(engine.receive(&[4]), Ok(()));
    assert_eq!(engine.buffered(), 4);
}

/// The default limit is 1 MiB, inclusive.
///
/// Test case: TC-026
/// Verifies: Q-01
#[test]
fn default_limit_is_one_mebibyte() {
    let limit = Limits::default().max_inbound_bytes;
    assert_eq!(limit, 1024 * 1024);

    let mut engine = Engine::new(Limits::default());
    assert_eq!(engine.receive(&vec![0; limit]), Ok(()));
    assert!(engine.receive(&[0]).is_err());
}

/// The builder method sets the limit that the engine enforces; the last call
/// wins.
///
/// Test case: TC-061
/// Verifies: Q-01
#[test]
fn builder_sets_the_inbound_limit() {
    let limits = Limits::default()
        .with_max_inbound_bytes(9)
        .with_max_inbound_bytes(0);
    assert_eq!(limits.max_inbound_bytes, 0);
    assert!(Engine::new(limits).receive(&[1]).is_err());
}
