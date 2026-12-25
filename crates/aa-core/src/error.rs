//! The error of the protocol core.
//!
//! Responsibilities: [`CoreError`] and its message.
//!
//! Does not own: what closes a session (see `CloseReason` in the engine).
//!
//! Dependencies: the standard library only.
//!
//! Constraints: errors hold sizes and identifiers, never received data.

use std::fmt;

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
    /// TLS gave no data for an encrypted frame that ends a message, as when
    /// the frame holds no complete record.
    NoPlaintext {
        /// Channel of the frame.
        channel: u8,
    },
    /// A message is too short to hold its ID.
    ShortMessage {
        /// Channel of the message.
        channel: u8,
    },
    /// A plaintext frame arrived after authentication.
    UnexpectedPlaintext {
        /// Channel of the frame.
        channel: u8,
    },
    /// An encrypted frame arrived before authentication.
    UnexpectedEncrypted {
        /// Channel of the frame.
        channel: u8,
    },
    /// The body of a message does not fit its ID.
    MalformedMessage {
        /// Message ID.
        id: u16,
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
            Self::NoPlaintext { channel } => {
                write!(f, "no data from TLS for a frame on channel {channel}")
            }
            Self::ShortMessage { channel } => {
                write!(f, "message without an ID on channel {channel}")
            }
            Self::UnexpectedPlaintext { channel } => {
                write!(f, "unencrypted frame on channel {channel}")
            }
            Self::UnexpectedEncrypted { channel } => {
                write!(
                    f,
                    "encrypted frame on channel {channel} before authentication"
                )
            }
            Self::MalformedMessage { id } => write!(f, "malformed message with ID {id}"),
            Self::BadFlags { flags } => write!(f, "invalid frame flags {flags:#04x}"),
        }
    }
}

impl std::error::Error for CoreError {}
