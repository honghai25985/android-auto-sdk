//! Tests of the public API of `aa_core::Limits`.
//!
//! Responsibilities: the defaults and builder methods of the session limits.
//!
//! Does not own: what the engine does at a limit (see `session.rs`).
//!
//! Dependencies: `aa-core` only.
//!
//! Constraints: no I/O.

use aa_core::Limits;

/// The defaults are bounded, and each builder replaces its own field.
///
/// Test case: TC-082
/// Verifies: Q-02
#[test]
fn limits_have_defaults_and_builders() {
    let defaults = Limits::default();
    assert_eq!(defaults.max_inbound_bytes, 1024 * 1024);
    assert_eq!(defaults.max_pending_events, 1024);
    assert_eq!(defaults.max_pending_transmit_bytes, 1024 * 1024);
    assert_eq!(defaults.max_pending_event_bytes, 8 * 1024 * 1024);

    let limits = defaults
        .with_max_inbound_bytes(1)
        .with_max_pending_events(2)
        .with_max_pending_transmit_bytes(3)
        .with_max_pending_event_bytes(4);
    assert_eq!(limits.max_inbound_bytes, 1);
    assert_eq!(limits.max_pending_events, 2);
    assert_eq!(limits.max_pending_transmit_bytes, 3);
    assert_eq!(limits.max_pending_event_bytes, 4);
}
