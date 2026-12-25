//! The deadlines of a session.
//!
//! Responsibilities: when the session setup times out, when the next ping is
//! due, when the phone has been silent too long (with the ping times that the
//! phone asks for) and how long a goodbye waits for its answer.
//!
//! Does not own: reading a clock (every time is passed in) or sending.
//!
//! Dependencies: `prost` and the `messages` module.
//!
//! Constraints: no I/O.
//!
//! Protocol source, unverified with a real phone: the timeouts, the ping times
//! and where the phone states its own are those of LIVI at `85a9bd2`. One
//! phone answered every ping at the default times (TC-915). Based on
//! LIVI by Lasse Heitgres (<https://github.com/f-io/LIVI>).

use std::ops::RangeInclusive;
use std::time::{Duration, Instant};

use prost::Message as _;

use crate::messages::VersionOptions;

/// Time from the start of the engine to the discovery request (LIVI at
/// `85a9bd2`; unverified).
const SETUP_TIMEOUT: Duration = Duration::from_secs(30);
/// Time between pings if the phone names none (LIVI at `85a9bd2`; unverified).
const DEFAULT_PING_INTERVAL: Duration = Duration::from_millis(1500);
/// Silence that ends a session if the phone names none (LIVI at `85a9bd2`;
/// unverified).
const DEFAULT_PING_TIMEOUT: Duration = Duration::from_secs(5);
/// Time the phone has to answer a goodbye (LIVI at `85a9bd2`; unverified).
const GOODBYE_WAIT: Duration = Duration::from_secs(1);
/// Ping times accepted from the phone, in milliseconds. Project choice: less
/// would keep the caller busy, more would hide a lost link.
const PING_SETTING_MS: RangeInclusive<u32> = 100..=60_000;

/// The deadlines of one session.
pub(crate) struct Liveness {
    /// Zero of the ping timestamps.
    start: Instant,
    /// End of the setup time, until the setup is done.
    setup_deadline: Option<Instant>,
    /// Time between pings.
    interval: Duration,
    /// Silence that ends a running session.
    timeout: Duration,
    /// When the last message of the phone arrived.
    last_heard: Instant,
    /// When the next ping is due, once the setup is done.
    next_ping: Option<Instant>,
    /// End of the wait for a goodbye answer, once a goodbye was sent. It
    /// replaces every other deadline.
    goodbye_deadline: Option<Instant>,
}

impl Liveness {
    /// Starts the setup time at `now`.
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            start: now,
            setup_deadline: Some(now + SETUP_TIMEOUT),
            interval: DEFAULT_PING_INTERVAL,
            timeout: DEFAULT_PING_TIMEOUT,
            last_heard: now,
            next_ping: None,
            goodbye_deadline: None,
        }
    }

    /// Takes the ping times from `options`, the bytes after the status of the
    /// version response. They are untrusted: a time that is missing, unreadable
    /// or out of range keeps its default. The timeout covers at least two
    /// intervals, so that a ping can be answered before it ends the session.
    pub(crate) fn use_settings(&mut self, options: &[u8]) {
        let ping = VersionOptions::decode(options)
            .ok()
            .and_then(|options| options.connection)
            .and_then(|connection| connection.ping);
        let Some(ping) = ping else {
            return;
        };
        let accept = |ms: Option<u32>| {
            ms.filter(|ms| PING_SETTING_MS.contains(ms))
                .map(|ms| Duration::from_millis(ms.into()))
        };
        self.interval = accept(ping.interval_ms).unwrap_or(self.interval);
        self.timeout = accept(ping.timeout_ms)
            .unwrap_or(self.timeout)
            .max(self.interval * 2);
    }

    /// Ends the setup time: the phone asked for the services. Pings start with
    /// the next [`heard`](Self::heard).
    pub(crate) fn setup_done(&mut self) {
        self.setup_deadline = None;
    }

    /// Starts the wait for the answer to a goodbye sent at `now`.
    pub(crate) fn closing(&mut self, now: Instant) {
        self.goodbye_deadline = Some(now + GOODBYE_WAIT);
    }

    /// Records that a message of the phone arrived at `now`.
    pub(crate) fn heard(&mut self, now: Instant) {
        // A clock that goes back must not shorten the time.
        self.last_heard = self.last_heard.max(now);
        if self.setup_deadline.is_none() && self.next_ping.is_none() {
            self.next_ping = Some(self.last_heard + self.interval);
        }
    }

    /// Returns the next time at which something is due.
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        match self.goodbye_deadline.or(self.setup_deadline) {
            Some(deadline) => Some(deadline),
            None => self.next_ping.map(|ping| ping.min(self.silence_deadline())),
        }
    }

    /// Returns whether the session ran out of time at `now`.
    pub(crate) fn expired(&self, now: Instant) -> bool {
        let deadline = self.goodbye_deadline.or(self.setup_deadline);
        now >= deadline.unwrap_or_else(|| self.silence_deadline())
    }

    /// Returns the timestamp of a ping that is due at `now`, in nanoseconds
    /// since the start, and schedules the next one. Pings that were missed are
    /// not made up.
    pub(crate) fn ping_due(&mut self, now: Instant) -> Option<i64> {
        if self.goodbye_deadline.is_some() || now < self.next_ping? {
            return None;
        }
        self.next_ping = Some(now + self.interval);
        let elapsed = now.saturating_duration_since(self.start);
        Some(i64::try_from(elapsed.as_nanos()).unwrap_or(i64::MAX))
    }

    /// Returns when the silence of the phone ends a running session.
    fn silence_deadline(&self) -> Instant {
        self.last_heard + self.timeout
    }
}
