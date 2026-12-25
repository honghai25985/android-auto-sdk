//! The frames that wait to be sent.
//!
//! Responsibilities: split a message into frames, encrypt them, and bound what
//! waits.
//!
//! Does not own: which message to send (see the engine).
//!
//! Dependencies: the `wire`, `tls` modules and the engine's close reason.
//!
//! Constraints: no I/O.

use std::collections::VecDeque;

use crate::wire::{FLAG_ENCRYPTED, FLAG_FIRST, FLAG_LAST, Frame, encode_frame, fragments};
use crate::{CloseReason, Tls};

/// Which message an encrypted one is.
#[derive(Clone, Copy)]
pub(crate) struct Header {
    /// Channel of the frames.
    pub(crate) channel: u8,
    /// Flags added to those of every frame.
    pub(crate) flags: u8,
    /// Message ID.
    pub(crate) id: u16,
}

/// Bounded queue of encoded frames.
pub(crate) struct SendQueue {
    /// Encoded frames, oldest first.
    frames: VecDeque<Vec<u8>>,
    /// Sum of the lengths in `frames`.
    bytes: usize,
    /// Most bytes that may wait.
    limit: usize,
}

impl SendQueue {
    /// Creates an empty queue of at most `limit` bytes.
    pub(crate) fn new(limit: usize) -> Self {
        Self {
            frames: VecDeque::new(),
            bytes: 0,
            limit,
        }
    }

    /// Returns the oldest frame and forgets it.
    pub(crate) fn pop(&mut self) -> Option<Vec<u8>> {
        let frame = self.frames.pop_front()?;
        self.bytes -= frame.len();
        Some(frame)
    }

    /// Forgets every frame.
    pub(crate) fn clear(&mut self) {
        self.frames.clear();
        self.bytes = 0;
    }

    /// Queues an unencrypted message.
    ///
    /// # Errors
    ///
    /// [`CloseReason::Overflow`] if the queue would pass its limit, and
    /// [`CloseReason::Protocol`] if a frame cannot be encoded.
    pub(crate) fn push_plain(
        &mut self,
        channel: u8,
        id: u16,
        body: &[u8],
    ) -> Result<(), CloseReason> {
        for fragment in fragments(&message(id, body)) {
            self.push(&Frame {
                channel,
                flags: fragment.flags,
                total_len: fragment.total_len,
                payload: fragment.chunk.to_vec(),
            })?;
        }
        Ok(())
    }

    /// Queues a message as `header` says, each frame encrypted by `tls` on its
    /// own.
    ///
    /// # Errors
    ///
    /// As [`push_plain`](Self::push_plain), and [`CloseReason::Tls`] if
    /// encryption fails.
    pub(crate) fn push_encrypted(
        &mut self,
        tls: &mut dyn Tls,
        header: Header,
        body: &[u8],
    ) -> Result<(), CloseReason> {
        let message = message(header.id, body);
        // Checked before encrypting, because TLS holds output without a limit.
        if message.len() > self.limit - self.bytes {
            return Err(CloseReason::Overflow);
        }
        for fragment in fragments(&message) {
            tls.write_plaintext(fragment.chunk)
                .map_err(CloseReason::Tls)?;
            let mut payload = Vec::new();
            tls.take_output(&mut payload);
            self.push(&Frame {
                channel: header.channel,
                flags: fragment.flags | header.flags | FLAG_ENCRYPTED,
                // The plaintext length, as aasdk sends it and as a phone states it in
                // its own frames (TC-916).
                total_len: fragment.total_len,
                payload,
            })?;
        }
        Ok(())
    }

    /// Queues `record`, a TLS record that holds no message, as one encrypted
    /// frame. It must fit a frame.
    ///
    /// # Errors
    ///
    /// As [`push_plain`](Self::push_plain).
    pub(crate) fn push_record(&mut self, channel: u8, record: Vec<u8>) -> Result<(), CloseReason> {
        self.push(&Frame {
            channel,
            flags: FLAG_FIRST | FLAG_LAST | FLAG_ENCRYPTED,
            total_len: None,
            payload: record,
        })
    }

    /// Encodes `frame` into the queue.
    ///
    /// # Errors
    ///
    /// As [`push_plain`](Self::push_plain).
    fn push(&mut self, frame: &Frame) -> Result<(), CloseReason> {
        let mut wire = Vec::new();
        encode_frame(frame, &mut wire).map_err(CloseReason::Protocol)?;
        if wire.len() > self.limit - self.bytes {
            return Err(CloseReason::Overflow);
        }
        self.bytes += wire.len();
        self.frames.push_back(wire);
        Ok(())
    }
}

/// Returns the message ID followed by the body.
fn message(id: u16, body: &[u8]) -> Vec<u8> {
    let mut message = id.to_be_bytes().to_vec();
    message.extend_from_slice(body);
    message
}
