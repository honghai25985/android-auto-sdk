//! Resource bounds of the protocol core.
//!
//! Responsibilities: the limits, their defaults and builder methods.
//!
//! Does not own: enforcing them (see the engine and `wire`).
//!
//! Dependencies: none.
//!
//! Constraints: plain data, no I/O.

/// Default of [`Limits::max_inbound_bytes`], in bytes (1 MiB).
///
/// Source: project default, not a protocol value; to be tuned in M2.
const DEFAULT_MAX_INBOUND_BYTES: usize = 1024 * 1024;

/// Default of [`Limits::max_pending_events`].
///
/// Source: project default. A caller can poll only between `receive` calls, so
/// the value is above what one 16 KiB read can produce. The smallest frame that
/// yields an event is 27 bytes (frame header 4, TLS record header 5, message ID
/// 2, ChaCha20-Poly1305 tag 16; AES-GCM suites need more): 606 per read.
const DEFAULT_MAX_PENDING_EVENTS: usize = 1024;

/// Default of [`Limits::max_pending_transmit_bytes`], in bytes (1 MiB).
///
/// Source: project default, not a protocol value.
const DEFAULT_MAX_PENDING_TRANSMIT_BYTES: usize = 1024 * 1024;

/// Default of [`Limits::max_pending_event_bytes`], in bytes (8 MiB).
///
/// Source: project default, not a protocol value; twice the largest message.
const DEFAULT_MAX_PENDING_EVENT_BYTES: usize = 8 * 1024 * 1024;

/// Default of [`Limits::max_message_bytes`], in bytes (4 MiB).
///
/// Source: project default, not a protocol value; chosen to hold a video
/// frame, to be tuned in M3.
const DEFAULT_MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;

/// Resource bounds of the core: of an [`Engine`](crate::Engine) and of the
/// [`wire`](crate::wire) types.
///
/// Plain data: owns nothing, `Copy`, `Send` and `Sync`.
///
/// Build it from [`Limits::default`] and the `with_*` methods.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// Later bounds add fields; that must not be a breaking change.
#[non_exhaustive]
pub struct Limits {
    /// Most inbound bytes the engine holds at once, in bytes. Any value is
    /// valid; `0` rejects every non-empty chunk. Default: 1 MiB.
    pub max_inbound_bytes: usize,
    /// Most bytes of one reassembled message, and of all unfinished ones
    /// together, in bytes. Used by [`Assembler`](crate::wire::Assembler).
    /// Default: 4 MiB.
    pub max_message_bytes: usize,
    /// Most events that wait to be polled. One more closes the session, and
    /// the closing event is added on top. Default: 1024.
    pub max_pending_events: usize,
    /// Most bytes of frames that wait to be sent. More closes the session.
    /// Default: 1 MiB.
    pub max_pending_transmit_bytes: usize,
    /// Most bytes of message bodies, video data and audio data in the events
    /// that wait to be polled. More closes the session. Keep it at or above
    /// [`max_message_bytes`](Self::max_message_bytes), or one valid message
    /// closes the session. Default: 8 MiB.
    pub max_pending_event_bytes: usize,
}

impl Default for Limits {
    /// Returns the project defaults. Never blocks; safe on any thread.
    fn default() -> Self {
        Self {
            max_inbound_bytes: DEFAULT_MAX_INBOUND_BYTES,
            max_message_bytes: DEFAULT_MAX_MESSAGE_BYTES,
            max_pending_events: DEFAULT_MAX_PENDING_EVENTS,
            max_pending_transmit_bytes: DEFAULT_MAX_PENDING_TRANSMIT_BYTES,
            max_pending_event_bytes: DEFAULT_MAX_PENDING_EVENT_BYTES,
        }
    }
}

impl Limits {
    /// Returns these limits with [`max_inbound_bytes`](Self::max_inbound_bytes)
    /// set to `bytes`; any value is valid. Never blocks; safe on any thread.
    ///
    /// # Examples
    ///
    /// ```
    /// use aa_core::Limits;
    ///
    /// let limits = Limits::default().with_max_inbound_bytes(4);
    /// assert_eq!(limits.max_inbound_bytes, 4);
    /// ```
    ///
    /// Satisfies: Q-01
    #[must_use]
    pub fn with_max_inbound_bytes(mut self, bytes: usize) -> Self {
        self.max_inbound_bytes = bytes;
        self
    }

    /// Returns these limits with [`max_message_bytes`](Self::max_message_bytes)
    /// set to `bytes`; any value is valid. Never blocks; safe on any thread.
    ///
    /// Keep it at or below
    /// [`max_pending_event_bytes`](Self::max_pending_event_bytes), or one
    /// valid message can close the session.
    ///
    /// # Examples
    ///
    /// ```
    /// use aa_core::Limits;
    ///
    /// let limits = Limits::default().with_max_message_bytes(4);
    /// assert_eq!(limits.max_message_bytes, 4);
    /// ```
    ///
    /// Satisfies: Q-02
    #[must_use]
    pub fn with_max_message_bytes(mut self, bytes: usize) -> Self {
        self.max_message_bytes = bytes;
        self
    }

    /// Returns these limits with [`max_pending_events`](Self::max_pending_events)
    /// set to `count`; any value is valid. Never blocks; safe on any thread.
    ///
    /// # Examples
    ///
    /// ```
    /// use aa_core::Limits;
    ///
    /// let limits = Limits::default().with_max_pending_events(4);
    /// assert_eq!(limits.max_pending_events, 4);
    /// ```
    ///
    /// Satisfies: Q-02
    #[must_use]
    pub fn with_max_pending_events(mut self, count: usize) -> Self {
        self.max_pending_events = count;
        self
    }

    /// Returns these limits with [`max_pending_transmit_bytes`](Self::max_pending_transmit_bytes)
    /// set to `bytes`; any value is valid. Never blocks; safe on any thread.
    ///
    /// # Examples
    ///
    /// ```
    /// use aa_core::Limits;
    ///
    /// let limits = Limits::default().with_max_pending_transmit_bytes(4);
    /// assert_eq!(limits.max_pending_transmit_bytes, 4);
    /// ```
    ///
    /// Satisfies: Q-02
    #[must_use]
    pub fn with_max_pending_transmit_bytes(mut self, bytes: usize) -> Self {
        self.max_pending_transmit_bytes = bytes;
        self
    }

    /// Returns these limits with [`max_pending_event_bytes`](Self::max_pending_event_bytes)
    /// set to `bytes`; any value is valid. Never blocks; safe on any thread.
    ///
    /// # Examples
    ///
    /// ```
    /// use aa_core::Limits;
    ///
    /// let limits = Limits::default().with_max_pending_event_bytes(4);
    /// assert_eq!(limits.max_pending_event_bytes, 4);
    /// ```
    ///
    /// Satisfies: Q-02
    #[must_use]
    pub fn with_max_pending_event_bytes(mut self, bytes: usize) -> Self {
        self.max_pending_event_bytes = bytes;
        self
    }
}
