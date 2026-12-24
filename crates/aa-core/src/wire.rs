//! Frames of the Android Auto link: codec, fragmentation and reassembly.
//!
//! Responsibilities: the frame header, its flags, the split of messages into
//! frames and the limits on buffered input and reassembly.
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

use std::collections::BTreeMap;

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
/// Most message bytes in one sent frame, before encryption (aasdk;
/// unverified). An encrypted payload is longer than the bytes it carries.
///
/// Satisfies: F-03, DS-08
pub const MAX_FRAME_PAYLOAD: usize = 16 * 1024;

/// All defined flag bits.
const KNOWN_FLAGS: u8 = FLAG_FIRST | FLAG_LAST | FLAG_CONTROL | FLAG_ENCRYPTED;
/// Header bytes: channel, flags and 16-bit payload length.
const HEADER_LEN: usize = 4;
/// Header bytes when a 32-bit total length follows.
const EXTENDED_HEADER_LEN: usize = 8;
/// Bytes of the message ID at the start of a message (LIVI; unverified).
const MESSAGE_ID_LEN: usize = 2;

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
/// - [`CoreError::PayloadTooLong`]: a plaintext payload over
///   [`MAX_FRAME_PAYLOAD`], or an encrypted one over what the 16-bit length
///   field can state.
///
/// # Examples
///
/// ```
/// use aa_core::wire::{FLAG_FIRST, FLAG_LAST, Frame, encode_frame};
///
/// let frame = Frame {
///     channel: 3,
///     flags: FLAG_FIRST | FLAG_LAST,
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
    // Encryption adds bytes to a full fragment, so only plaintext has the
    // lower cap.
    let too_long = flags & FLAG_ENCRYPTED == 0 && len > MAX_FRAME_PAYLOAD;
    let wire_len = u16::try_from(len)
        .ok()
        .filter(|_| !too_long)
        .ok_or(CoreError::PayloadTooLong { len })?;
    out.extend_from_slice(&[frame.channel, flags]);
    out.extend_from_slice(&wire_len.to_be_bytes());
    if let Some(total_len) = frame.total_len {
        out.extend_from_slice(&total_len.to_be_bytes());
    }
    out.extend_from_slice(&frame.payload);
    Ok(())
}

/// One piece of a message, ready to be put in a [`Frame`].
///
/// Satisfies: F-03, DS-08
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Fragment<'a> {
    /// [`FLAG_FIRST`] and [`FLAG_LAST`] as they apply; the caller adds the
    /// other flags.
    pub flags: u8,
    /// Total length of the message, on a first fragment that is not the last.
    pub total_len: Option<u32>,
    /// Bytes of this piece, at most [`MAX_FRAME_PAYLOAD`], borrowed from the
    /// message.
    pub chunk: &'a [u8],
}

/// Splits `message` into fragments in sending order. An empty message is one
/// empty fragment. Does not allocate or block.
///
/// # Examples
///
/// ```
/// use aa_core::wire::{FLAG_FIRST, FLAG_LAST, MAX_FRAME_PAYLOAD, fragments};
///
/// let message = vec![0; MAX_FRAME_PAYLOAD + 1];
/// let flags: Vec<u8> = fragments(&message).map(|f| f.flags).collect();
/// assert_eq!(flags, [FLAG_FIRST, FLAG_LAST]);
/// ```
///
/// Satisfies: F-03, DS-08
pub fn fragments(message: &[u8]) -> impl Iterator<Item = Fragment<'_>> {
    let count = message.len().div_ceil(MAX_FRAME_PAYLOAD).max(1);
    (0..count).map(move |index| {
        let start = index * MAX_FRAME_PAYLOAD;
        let end = message.len().min(start + MAX_FRAME_PAYLOAD);
        let mut flags = 0;
        if index == 0 {
            flags |= FLAG_FIRST;
        }
        if index + 1 == count {
            flags |= FLAG_LAST;
        }
        // The total is only a hint, so saturating is enough for a message
        // over 4 GiB.
        let total_len =
            has_total_len(flags).then(|| u32::try_from(message.len()).unwrap_or(u32::MAX));
        Fragment {
            flags,
            total_len,
            chunk: &message[start..end],
        }
    })
}

/// A reassembled message. Owns its body.
///
/// Satisfies: F-03, DS-08
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// Channel it arrived on.
    pub channel: u8,
    /// [`FLAG_CONTROL`] and [`FLAG_ENCRYPTED`] as on its frames.
    pub flags: u8,
    /// Message ID.
    pub id: u16,
    /// Bytes after the ID.
    pub body: Vec<u8>,
}

/// A message that still waits for frames.
#[derive(Debug)]
struct Partial {
    /// Control and encrypted bits of the first frame; later ones must match.
    flags: u8,
    /// Payload received so far.
    data: Vec<u8>,
}

/// Joins the frames of each channel into messages, within a size limit.
///
/// Takes frames whose payload is already plaintext. `Send` and `Sync`; no
/// method blocks.
///
/// # Examples
///
/// ```
/// use aa_core::wire::{Assembler, FLAG_FIRST, FLAG_LAST, Frame};
///
/// let mut assembler = Assembler::new(64);
/// let frame = Frame {
///     channel: 0,
///     flags: FLAG_FIRST | FLAG_LAST,
///     total_len: None,
///     payload: vec![0, 1, 9],
/// };
/// let message = assembler.push(frame)?.expect("complete");
/// assert_eq!((message.id, message.body), (1, vec![9]));
/// # Ok::<(), aa_core::CoreError>(())
/// ```
///
/// Satisfies: F-03, Q-01, Q-02, DS-08
#[derive(Debug)]
pub struct Assembler {
    /// Most bytes of one message, and of all partial messages together.
    max_message_bytes: usize,
    /// Unfinished messages by channel, so at most 256.
    partials: BTreeMap<u8, Partial>,
    /// Sum of the data lengths in `partials`, at most `max_message_bytes`.
    partial_bytes: usize,
}

impl Assembler {
    /// Creates an assembler for messages of at most `max_message_bytes`, ID
    /// included. Does not allocate.
    ///
    /// Satisfies: Q-02, DS-08
    #[must_use]
    pub fn new(max_message_bytes: usize) -> Self {
        Self {
            max_message_bytes,
            partials: BTreeMap::new(),
            partial_bytes: 0,
        }
    }

    /// Takes the next frame of the link and returns the message it completes,
    /// if any. May allocate.
    ///
    /// # Errors
    ///
    /// - [`CoreError::UnexpectedFragment`]: the frame does not continue what
    ///   its channel holds.
    /// - [`CoreError::MessageTooLarge`]: the announced total, the message or
    ///   all partial messages together pass the limit.
    /// - [`CoreError::ShortMessage`]: no room for a message ID.
    ///
    /// The channel state is then undefined, so discard the assembler.
    ///
    /// Satisfies: F-03, Q-01, Q-02, DS-08
    pub fn push(&mut self, frame: Frame) -> Result<Option<Message>, CoreError> {
        let channel = frame.channel;
        let flags = frame.flags & (FLAG_CONTROL | FLAG_ENCRYPTED);
        let last = frame.flags & FLAG_LAST != 0;
        let unexpected = CoreError::UnexpectedFragment { channel };
        let limit = self.max_message_bytes;
        let too_large = CoreError::MessageTooLarge { limit };

        let data = if frame.flags & FLAG_FIRST != 0 {
            if self.partials.contains_key(&channel) {
                return Err(unexpected);
            }
            if usize::try_from(frame.total_len.unwrap_or(0)).map_or(true, |n| n > limit) {
                return Err(too_large);
            }
            frame.payload
        } else {
            let mut partial = self.partials.remove(&channel).ok_or(unexpected)?;
            if partial.flags != flags {
                return Err(unexpected);
            }
            self.partial_bytes -= partial.data.len();
            partial.data.extend_from_slice(&frame.payload);
            partial.data
        };

        // A finished message leaves at once, so only unfinished ones count
        // towards the sum.
        let held = if last { 0 } else { self.partial_bytes };
        if data.len() > limit - held {
            return Err(too_large);
        }
        if !last {
            self.partial_bytes += data.len();
            self.partials.insert(channel, Partial { flags, data });
            return Ok(None);
        }
        into_message(channel, flags, data).map(Some)
    }
}

/// Splits the ID off the joined payload of a message.
///
/// # Errors
///
/// [`CoreError::ShortMessage`] if `data` is shorter than an ID.
fn into_message(channel: u8, flags: u8, mut data: Vec<u8>) -> Result<Message, CoreError> {
    let Some(&id) = data.first_chunk::<MESSAGE_ID_LEN>() else {
        return Err(CoreError::ShortMessage { channel });
    };
    data.drain(..MESSAGE_ID_LEN);
    Ok(Message {
        channel,
        flags,
        id: u16::from_be_bytes(id),
        body: data,
    })
}
