//! Engine skeleton: accepts inbound bytes into a bounded buffer.
//!
//! Responsibilities: the limit on buffered input and [`CoreError`], which also
//! holds the errors of the frame codec.
//!
//! Does not own: I/O, the transport, time or parsing. Parsing and time input
//! arrive in M2.
//!
//! Dependencies: the standard library only.
//!
//! Constraints: no I/O and no operating system calls; single-threaded state.

use std::fmt;

/// Default of [`Limits::max_inbound_bytes`], in bytes (1 MiB).
///
/// Source: project default, not a protocol value; to be tuned in M2.
const DEFAULT_MAX_INBOUND_BYTES: usize = 1024 * 1024;

/// Default of [`Limits::max_message_bytes`], in bytes (4 MiB).
///
/// Source: project default, not a protocol value; chosen to hold a video
/// frame, to be tuned in M3.
const DEFAULT_MAX_MESSAGE_BYTES: usize = 4 * 1024 * 1024;

/// Resource bounds of the core: of an [`Engine`] and of the
/// [`wire`](crate::wire) types. [`Engine`] does not use
/// [`max_message_bytes`](Self::max_message_bytes) yet.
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
}

impl Default for Limits {
    /// Returns the project defaults. Never blocks; safe on any thread.
    fn default() -> Self {
        Self {
            max_inbound_bytes: DEFAULT_MAX_INBOUND_BYTES,
            max_message_bytes: DEFAULT_MAX_MESSAGE_BYTES,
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
}

/// Error of the protocol core.
///
/// Plain data: owns nothing, `Copy`, `Send` and `Sync`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// Further parsing adds variants; callers must already handle unknown ones so
// that this is not a breaking change.
#[non_exhaustive]
pub enum CoreError {
    /// A chunk did not fit in the inbound buffer and none of it was kept.
    InboundFull {
        /// Limit of the buffer that rejected the chunk, in bytes.
        limit: usize,
        /// Length of the rejected chunk, in bytes.
        rejected: usize,
    },
    /// A frame header announced a frame that can never fit in the buffer.
    FrameTooLarge {
        /// Length of the whole frame, header included, in bytes.
        len: usize,
        /// Configured buffer limit, in bytes.
        limit: usize,
    },
    /// A frame to send has a payload too long for its kind, see
    /// [`encode_frame`](crate::wire::encode_frame).
    PayloadTooLong {
        /// Length of the payload, in bytes.
        len: usize,
    },
    /// A message, or all unfinished messages together, passed the limit.
    MessageTooLarge {
        /// Configured limit, in bytes.
        limit: usize,
    },
    /// A frame does not continue what its channel holds.
    UnexpectedFragment {
        /// Channel of the frame.
        channel: u8,
    },
    /// A message is too short to hold its ID.
    ShortMessage {
        /// Channel of the message.
        channel: u8,
    },
    /// Frame flags are unknown or do not fit the rest of the frame.
    BadFlags {
        /// The flag byte.
        flags: u8,
    },
}

impl fmt::Display for CoreError {
    /// Writes the error with its sizes. It contains no received data, so it
    /// is safe to log. Blocks only if the formatter's sink blocks.
    ///
    /// # Errors
    ///
    /// Returns the error of the formatter's sink.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InboundFull { limit, rejected } => write!(
                f,
                "inbound buffer full: {rejected} bytes rejected, limit {limit} bytes"
            ),
            Self::FrameTooLarge { len, limit } => {
                write!(f, "frame of {len} bytes over the limit of {limit} bytes")
            }
            Self::PayloadTooLong { len } => {
                write!(f, "frame payload of {len} bytes is too long to send")
            }
            Self::MessageTooLarge { limit } => {
                write!(f, "message over the limit of {limit} bytes")
            }
            Self::UnexpectedFragment { channel } => {
                write!(f, "unexpected frame on channel {channel}")
            }
            Self::ShortMessage { channel } => {
                write!(f, "message without an ID on channel {channel}")
            }
            Self::BadFlags { flags } => write!(f, "invalid frame flags {flags:#04x}"),
        }
    }
}

impl std::error::Error for CoreError {}

/// The protocol core: a state machine that performs no I/O.
///
/// The caller moves bytes from its transport into [`receive`](Self::receive).
/// M1 only buffers them: nothing consumes the buffer yet, so once it is full
/// every further non-empty chunk is rejected.
///
/// The engine owns a copy of the buffered bytes and frees it on drop. It has
/// no callbacks and nothing to cancel.
///
/// # Thread safety
///
/// `Send` and `Sync`. All mutation needs `&mut self`, so the compiler rules
/// out concurrent calls; no method blocks or locks.
///
/// # Examples
///
/// ```
/// use aa_core::{CoreError, Engine, Limits};
///
/// let mut engine = Engine::new(Limits::default().with_max_inbound_bytes(4));
/// engine.receive(&[1, 2, 3])?;
///
/// // Two more bytes do not fit, so neither is kept.
/// assert_eq!(
///     engine.receive(&[4, 5]),
///     Err(CoreError::InboundFull {
///         limit: 4,
///         rejected: 2,
///     })
/// );
/// assert_eq!(engine.buffered(), 3);
/// # Ok::<(), CoreError>(())
/// ```
///
/// Satisfies: DS-02, Q-01, Q-02
pub struct Engine {
    /// Bounds fixed at construction.
    limits: Limits,
    /// Received bytes. Invariant: `len() <= limits.max_inbound_bytes`; the
    /// capacity can be larger, below twice the limit for non-tiny limits,
    /// because `Vec` grows by doubling.
    inbound: Vec<u8>,
}

impl Engine {
    /// Creates an engine with an empty buffer. Does not allocate or block.
    ///
    /// # Thread safety
    ///
    /// Safe to call from any thread.
    #[must_use]
    pub fn new(limits: Limits) -> Self {
        Self {
            limits,
            inbound: Vec::new(),
        }
    }

    /// Appends a copy of `bytes`, untrusted input of any length, to the
    /// inbound buffer. The caller keeps ownership of `bytes`.
    ///
    /// All or nothing: a chunk is never truncated, because a gap in the
    /// stream would corrupt all later parsing. May allocate; never blocks.
    ///
    /// # Errors
    ///
    /// [`CoreError::InboundFull`] if the chunk does not fit. The buffer is
    /// then unchanged.
    ///
    /// # Thread safety
    ///
    /// Needs exclusive access (`&mut self`).
    pub fn receive(&mut self, bytes: &[u8]) -> Result<(), CoreError> {
        let limit = self.limits.max_inbound_bytes;
        // Compare with the free space: adding the two lengths could overflow,
        // and the subtraction cannot underflow (see the field invariant).
        if bytes.len() > limit - self.inbound.len() {
            return Err(CoreError::InboundFull {
                limit,
                rejected: bytes.len(),
            });
        }
        self.inbound.extend_from_slice(bytes);
        Ok(())
    }

    /// Returns the number of buffered bytes, at most
    /// [`Limits::max_inbound_bytes`]. Never blocks.
    ///
    /// # Thread safety
    ///
    /// Safe to call through a shared reference.
    #[must_use]
    pub fn buffered(&self) -> usize {
        self.inbound.len()
    }
}
