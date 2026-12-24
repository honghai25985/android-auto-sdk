//! Frame layout of the Android Auto link: decoding and encoding.
//!
//! Responsibilities: the frame header, its flags and the limit on buffered
//! input.
//!
//! Does not own: I/O, encryption or the meaning of messages.
//!
//! Dependencies: the standard library only.
//!
//! Constraints: no I/O; all input is untrusted.
//!
//! Protocol sources, unverified by this project: LIVI at `85a9bd2`
//! (`native/crates/livi-aa/src/frame.rs`) and aasdk at `046b3b3`
//! (`src/Messenger`).

use crate::CoreError;

/// Flag bit of the first frame of a message (LIVI, aasdk; unverified).
///
/// Satisfies: F-03, DS-08
pub const FLAG_FIRST: u8 = 0x01;
/// Flag bit of the last frame of a message (LIVI, aasdk; unverified).
///
/// Satisfies: F-03, DS-08
pub const FLAG_LAST: u8 = 0x02;
/// Flag bit of a control-type message on a service channel (aasdk;
/// unverified).
///
/// Satisfies: F-03, DS-08
pub const FLAG_CONTROL: u8 = 0x04;
/// Flag bit of an encrypted payload (LIVI, aasdk; unverified).
///
/// Satisfies: F-03, DS-08
pub const FLAG_ENCRYPTED: u8 = 0x08;
/// Most payload bytes of one sent frame (aasdk; unverified).
///
/// Satisfies: F-03, DS-08
pub const MAX_FRAME_PAYLOAD: usize = 16 * 1024;

/// All defined flag bits.
const KNOWN_FLAGS: u8 = FLAG_FIRST | FLAG_LAST | FLAG_CONTROL | FLAG_ENCRYPTED;
/// Header bytes: channel, flags and 16-bit payload length.
const HEADER_LEN: usize = 4;
/// Header bytes when a 32-bit total length follows.
const EXTENDED_HEADER_LEN: usize = 8;

/// One frame. Owns its payload.
///
/// Satisfies: F-03, DS-08
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Channel the frame belongs to.
    pub channel: u8,
    /// `FLAG_*` bits.
    pub flags: u8,
    /// Announced length of the whole message, in bytes. Present exactly on a
    /// first frame that is not the last one. Only a hint: senders disagree on
    /// whether it counts plaintext or encrypted bytes.
    pub total_len: Option<u32>,
    /// Payload, plaintext or encrypted as `flags` says.
    pub payload: Vec<u8>,
}

/// Returns whether a frame with `flags` carries a total length.
fn has_total_len(flags: u8) -> bool {
    flags & (FLAG_FIRST | FLAG_LAST) == FLAG_FIRST
}

/// Splits a byte stream into frames, holding a bounded number of bytes.
///
/// `Send` and `Sync`; no method blocks.
///
/// # Examples
///
/// ```
/// use aa_core::wire::FrameDecoder;
///
/// let mut decoder = FrameDecoder::new(64);
/// decoder.push(&[3, 0x03, 0, 2, 0xAA])?;
/// assert_eq!(decoder.next_frame()?, None);
/// decoder.push(&[0xBB])?;
/// let frame = decoder.next_frame()?.expect("complete");
/// assert_eq!((frame.channel, frame.payload), (3, vec![0xAA, 0xBB]));
/// # Ok::<(), aa_core::CoreError>(())
/// ```
///
/// Satisfies: F-03, Q-01, Q-02, DS-08
#[derive(Debug)]
pub struct FrameDecoder {
    /// Most unread bytes held at once.
    max_buffered_bytes: usize,
    /// Received bytes; those before `read` are already decoded.
    buffer: Vec<u8>,
    /// Offset of the first unread byte. Advancing it instead of removing each
    /// frame keeps decoding linear in the input.
    read: usize,
}

impl FrameDecoder {
    /// Creates an empty decoder that holds at most `max_buffered_bytes`
    /// unread bytes. A frame longer than that, header included, can never be
    /// decoded. Does not allocate.
    ///
    /// Satisfies: Q-02, DS-08
    #[must_use]
    pub fn new(max_buffered_bytes: usize) -> Self {
        Self {
            max_buffered_bytes,
            buffer: Vec::new(),
            read: 0,
        }
    }

    /// Appends a copy of `bytes`, all of them or none. May allocate.
    ///
    /// # Errors
    ///
    /// [`CoreError::InboundFull`] if they do not fit.
    ///
    /// Satisfies: Q-02, DS-08
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), CoreError> {
        self.buffer.drain(..self.read);
        self.read = 0;
        let limit = self.max_buffered_bytes;
        // The buffer never exceeds the limit, so this cannot underflow.
        if bytes.len() > limit - self.buffer.len() {
            return Err(CoreError::InboundFull {
                limit,
                rejected: bytes.len(),
            });
        }
        self.buffer.extend_from_slice(bytes);
        Ok(())
    }

    /// Returns the next complete frame, or `None` until more bytes arrive.
    ///
    /// Accepts any payload length that the header can state.
    ///
    /// # Errors
    ///
    /// [`CoreError::BadFlags`] or [`CoreError::FrameTooLarge`]. The stream
    /// cannot be resynchronized, so discard the decoder.
    ///
    /// Satisfies: F-03, Q-01, DS-08
    pub fn next_frame(&mut self) -> Result<Option<Frame>, CoreError> {
        let unread = &self.buffer[self.read..];
        let Some(&[channel, flags, len_high, len_low]) = unread.first_chunk::<HEADER_LEN>() else {
            return Ok(None);
        };
        if flags & !KNOWN_FLAGS != 0 {
            return Err(CoreError::BadFlags { flags });
        }
        let header_len = if has_total_len(flags) {
            EXTENDED_HEADER_LEN
        } else {
            HEADER_LEN
        };
        let frame_len = header_len + usize::from(u16::from_be_bytes([len_high, len_low]));
        if frame_len > self.max_buffered_bytes {
            return Err(CoreError::FrameTooLarge {
                len: frame_len,
                limit: self.max_buffered_bytes,
            });
        }
        let Some(frame) = unread.get(..frame_len) else {
            return Ok(None);
        };
        let total_len = frame[HEADER_LEN..header_len]
            .first_chunk()
            .map(|bytes| u32::from_be_bytes(*bytes));
        let frame = Frame {
            channel,
            flags,
            total_len,
            payload: frame[header_len..].to_vec(),
        };
        self.read += frame_len;
        Ok(Some(frame))
    }
}

/// Appends the wire form of `frame` to `out`, which is unchanged on error.
///
/// # Errors
///
/// - [`CoreError::BadFlags`]: unknown flag bits, or `total_len` is present or
///   missing against what the flags require.
/// - [`CoreError::PayloadTooLong`]: more than [`MAX_FRAME_PAYLOAD`] bytes.
///
/// # Examples
///
/// ```
/// use aa_core::wire::{Frame, encode_frame};
///
/// let frame = Frame {
///     channel: 3,
///     flags: 0x03,
///     total_len: None,
///     payload: vec![0xAA],
/// };
/// let mut out = Vec::new();
/// encode_frame(&frame, &mut out)?;
/// assert_eq!(out, [3, 0x03, 0, 1, 0xAA]);
/// # Ok::<(), aa_core::CoreError>(())
/// ```
///
/// Satisfies: F-03, Q-01, DS-08
pub fn encode_frame(frame: &Frame, out: &mut Vec<u8>) -> Result<(), CoreError> {
    let flags = frame.flags;
    if flags & !KNOWN_FLAGS != 0 || frame.total_len.is_some() != has_total_len(flags) {
        return Err(CoreError::BadFlags { flags });
    }
    let len = frame.payload.len();
    let wire_len = u16::try_from(len)
        .ok()
        .filter(|_| len <= MAX_FRAME_PAYLOAD)
        .ok_or(CoreError::PayloadTooLong { len })?;
    out.extend_from_slice(&[frame.channel, flags]);
    out.extend_from_slice(&wire_len.to_be_bytes());
    if let Some(total_len) = frame.total_len {
        out.extend_from_slice(&total_len.to_be_bytes());
    }
    out.extend_from_slice(&frame.payload);
    Ok(())
}
