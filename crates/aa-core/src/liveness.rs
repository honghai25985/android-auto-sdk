//! The deadlines of a session.
//!
//! Responsibilities: when the session setup times out.
//!
//! Does not own: reading a clock; every time is passed in.
//!
//! Dependencies: the standard library only.
//!
//! Constraints: no I/O.
//!
//! Protocol source, unverified with a real phone: the setup timeout is that of
//! LIVI at `85a9bd2`. Based on LIVI by Lasse Heitgres
//! (<https://github.com/f-io/LIVI>).

use std::time::{Duration, Instant};

/// Time from the start of the engine to the discovery request (LIVI at
/// `85a9bd2`; unverified).
const SETUP_TIMEOUT: Duration = Duration::from_secs(30);

/// The deadlines of one session.
pub(crate) struct Liveness {
    /// End of the setup time, until the setup is done.
    setup_deadline: Option<Instant>,
}

impl Liveness {
    /// Starts the setup time at `now`.
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            setup_deadline: Some(now + SETUP_TIMEOUT),
        }
    }

    /// Ends the setup time: the phone asked for the services.
    pub(crate) fn setup_done(&mut self) {
        self.setup_deadline = None;
    }

    /// Returns the next time at which something is due.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.setup_deadline
    }

    /// Returns whether the session ran out of time at `now`.
    pub(crate) fn expired(&self, now: Instant) -> bool {
        self.setup_deadline.is_some_and(|deadline| now >= deadline)
    }
}
