//! The byte transport over the USB bulk endpoints of an accessory.
//!
//! Responsibilities: turning bulk IN transfers into a byte stream without
//! losing bytes, splitting writes into bulk OUT transfers, time limits, and the
//! mapping of transfer errors to [`TransportError`].
//!
//! Does not own: discovery, opening the device or protocol parsing.
//!
//! Dependencies: `aa-platform` for the transport traits, `nusb` for USB.
//!
//! Constraints: blocking calls; at most one transfer is pending per direction.
//!
//! Protocol source (AOA):
//! <https://source.android.com/docs/core/interaction/accessories/aoa>.

use std::io;
use std::time::{Duration, Instant};

use aa_platform::{Transport, TransportError, TransportReader, TransportWriter};
use nusb::descriptors::TransferType;
use nusb::transfer::{Buffer, Bulk, Direction, In, Out, TransferError};
use nusb::{Endpoint, Interface};

/// Largest bulk transfer in either direction, in bytes. Project default, to be
/// tuned when real traffic can be measured.
const TRANSFER_BYTES: usize = 16 * 1024;

/// Source of bulk IN transfers of one endpoint.
///
/// The seam between the byte stream logic of [`ChunkReader`] and the USB stack.
///
/// # Thread safety
///
/// `Send`, so it can move to the reading thread. Calls need `&mut self`.
///
/// # Examples
///
/// ```
/// use aa_adapter_usb::BulkIn;
/// use aa_platform::TransportError;
/// use std::time::Duration;
///
/// /// A device that always sends the same byte.
/// struct Constant;
///
/// impl BulkIn for Constant {
///     fn transfer(&mut self, _timeout: Duration) -> Result<Vec<u8>, TransportError> {
///         Ok(vec![7])
///     }
/// }
/// # assert_eq!(Constant.transfer(Duration::ZERO).unwrap(), [7]);
/// ```
///
/// Satisfies: F-02, DS-03
pub trait BulkIn: Send {
    /// Returns the data of the next transfer, which the caller then owns. It is
    /// empty if the device sent a zero-length transfer.
    ///
    /// Blocks until a transfer completes or `timeout` passes; there is no other
    /// cancellation. An implementation must not lose data on a timeout: a
    /// transfer that completes later is returned by a later call.
    ///
    /// # Errors
    ///
    /// - [`TransportError::Timeout`]: no transfer completed in time. The
    ///   endpoint stays usable.
    /// - [`TransportError::Closed`]: the device was unplugged.
    /// - [`TransportError::PermissionDenied`] or [`TransportError::Io`]: the
    ///   platform refused or failed the transfer.
    fn transfer(&mut self, timeout: Duration) -> Result<Vec<u8>, TransportError>;
}

/// Byte stream over bulk IN transfers.
///
/// USB delivers whole transfers, while a reader asks for any number of bytes.
/// This type owns the transfer source and keeps the bytes that did not fit in
/// the caller's buffer for the next read. It buffers at most one transfer.
///
/// # Thread safety
///
/// `Send`, as the source is.
///
/// # Examples
///
/// ```
/// use aa_adapter_usb::{BulkIn, ChunkReader};
/// use aa_platform::{TransportError, TransportReader};
/// use std::time::Duration;
///
/// fn first_byte(source: impl BulkIn) -> Result<u8, TransportError> {
///     let mut buf = [0; 1];
///     ChunkReader::new(source).read(&mut buf, Duration::from_secs(1))?;
///     Ok(buf[0])
/// }
/// ```
///
/// Satisfies: F-02, DS-03
#[derive(Debug)]
pub struct ChunkReader<B> {
    /// Where transfers come from.
    source: B,
    /// Data of the last transfer.
    chunk: Vec<u8>,
    /// Number of bytes of `chunk` already handed out.
    taken: usize,
}

impl<B: BulkIn> ChunkReader<B> {
    /// Creates a reader that owns `source`. Starts no transfer; never blocks.
    #[must_use]
    pub fn new(source: B) -> Self {
        Self {
            source,
            chunk: Vec::new(),
            taken: 0,
        }
    }
}

impl<B: BulkIn> TransportReader for ChunkReader<B> {
    /// See [`TransportReader::read`].
    ///
    /// # Errors
    ///
    /// As specified by the trait.
    ///
    /// Satisfies: F-02, DS-03
    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, TransportError> {
        if buf.is_empty() {
            return Ok(0);
        }
        // The trait defines this result even if bytes are left over.
        if timeout.is_zero() {
            return Err(TransportError::Timeout);
        }
        let start = Instant::now();
        // A loop, because a zero-length transfer carries no bytes but does not
        // end the link either. The time limit bounds it.
        while self.taken == self.chunk.len() {
            let left = remaining(start, timeout).ok_or(TransportError::Timeout)?;
            self.chunk = self.source.transfer(left)?;
            self.taken = 0;
        }
        let rest = &self.chunk[self.taken..];
        let len = rest.len().min(buf.len());
        buf[..len].copy_from_slice(&rest[..len]);
        self.taken += len;
        Ok(len)
    }
}

/// Bulk IN endpoint of an open accessory.
struct NusbIn {
    /// The endpoint, which keeps its interface claimed.
    endpoint: Endpoint<Bulk, In>,
    /// Error of a transfer that also carried data, reported by the next call.
    failed: Option<TransportError>,
}

impl BulkIn for NusbIn {
    /// See [`BulkIn::transfer`].
    ///
    /// # Errors
    ///
    /// As specified by the trait.
    ///
    /// Satisfies: F-02, DS-03
    fn transfer(&mut self, timeout: Duration) -> Result<Vec<u8>, TransportError> {
        if let Some(error) = self.failed.take() {
            return Err(error);
        }
        // After a timeout the transfer is still pending and may complete at any
        // time. Cancelling it could drop received bytes, so wait for it again.
        if self.endpoint.pending() == 0 {
            // A size that is not a multiple of the packet size is rejected.
            let len = TRANSFER_BYTES.next_multiple_of(self.endpoint.max_packet_size());
            self.endpoint.submit(Buffer::new(len));
        }
        let done = self
            .endpoint
            .wait_next_complete(timeout)
            .ok_or(TransportError::Timeout)?;
        let data = done.buffer.into_vec();
        match done.status.map_err(transfer_error) {
            Err(error) if data.is_empty() => Err(error),
            // A failed transfer can carry data, which must not be lost.
            status => {
                self.failed = status.err();
                Ok(data)
            }
        }
    }
}

/// Bulk OUT endpoint of an open accessory, which keeps its interface claimed.
struct NusbOut(Endpoint<Bulk, Out>);

impl NusbOut {
    /// Sends one transfer of `chunk`, which may be empty, and returns the bytes
    /// accepted. `start` and `timeout` are those of the whole write.
    ///
    /// # Errors
    ///
    /// As [`TransportWriter::write_all`].
    fn transfer(
        &mut self,
        chunk: &[u8],
        start: Instant,
        timeout: Duration,
    ) -> Result<usize, TransportError> {
        let left = remaining(start, timeout).ok_or(TransportError::Timeout)?;
        self.0.submit(Buffer::from(chunk));
        // On a timeout the transfer stays pending. The link is unusable then,
        // and dropping the endpoint cancels it.
        let done = self
            .0
            .wait_next_complete(left)
            .ok_or(TransportError::Timeout)?;
        done.status.map_err(transfer_error)?;
        Ok(done.actual_len)
    }
}

/// Whether `len` bytes fill packets of `max_packet` bytes exactly, so that
/// nothing shows the receiver where they end.
fn ends_on_packet_boundary(len: usize, max_packet: usize) -> bool {
    len > 0 && len.is_multiple_of(max_packet)
}

impl TransportWriter for NusbOut {
    /// See [`TransportWriter::write_all`].
    ///
    /// # Errors
    ///
    /// As specified by the trait.
    ///
    /// Satisfies: F-02, DS-03
    fn write_all(&mut self, data: &[u8], timeout: Duration) -> Result<(), TransportError> {
        // An earlier write timed out, so part of its data may be sent. Its
        // completion must not be taken for one of this write.
        if !data.is_empty() && self.0.pending() > 0 {
            return Err(TransportError::Closed);
        }
        let start = Instant::now();
        let max_packet = self.0.max_packet_size();
        write_transfers(data, max_packet, |chunk| {
            self.transfer(chunk, start, timeout)
        })
    }
}

/// Sends `data` as bulk OUT transfers of an endpoint with packets of
/// `max_packet` bytes. `submit` sends one transfer and returns the bytes accepted.
///
/// # Errors
///
/// The first error of `submit`; no transfer follows it.
fn write_transfers(
    mut data: &[u8],
    max_packet: usize,
    mut submit: impl FnMut(&[u8]) -> Result<usize, TransportError>,
) -> Result<(), TransportError> {
    // The phone holds a write that fills its last packet until a shorter one
    // follows (seen with one phone, TC-914), so an empty transfer ends it.
    let end_with_empty = ends_on_packet_boundary(data.len(), max_packet);
    while !data.is_empty() {
        let chunk = &data[..data.len().min(TRANSFER_BYTES)];
        let sent = submit(chunk)?;
        data = &data[sent..];
    }
    if end_with_empty {
        submit(&[])?;
    }
    Ok(())
}

/// Opens the first bulk IN and the first bulk OUT endpoint of `interface`, as
/// AOA specifies. Each half keeps the interface claimed.
///
/// Never blocks on the device.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidData`] if an endpoint is missing or unusable, or the
/// platform's error if one cannot be opened.
///
/// Satisfies: F-02, DS-03
pub(crate) fn open_endpoints(interface: &Interface) -> io::Result<Transport> {
    let input = interface.endpoint(bulk_address(interface, Direction::In)?)?;
    let output = interface.endpoint(bulk_address(interface, Direction::Out)?)?;
    Ok(Transport {
        reader: Box::new(ChunkReader::new(NusbIn {
            endpoint: input,
            failed: None,
        })),
        writer: Box::new(NusbOut(output)),
    })
}

/// Address of the first bulk endpoint of `interface` in `direction`.
///
/// # Errors
///
/// [`io::ErrorKind::InvalidData`] if there is none.
fn bulk_address(interface: &Interface, direction: Direction) -> io::Result<u8> {
    interface
        .descriptor()
        .and_then(|descriptor| {
            descriptor.endpoints().find(|endpoint| {
                endpoint.transfer_type() == TransferType::Bulk
                    && endpoint.direction() == direction
                    // The device supplies this value. Transfer sizes are
                    // divided by it, so zero would panic.
                    && endpoint.max_packet_size() > 0
            })
        })
        .map(|endpoint| endpoint.address())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "missing bulk endpoint"))
}

/// Returns the non-zero part of `timeout` left since `start`, or `None` if none
/// is left. Subtracting, instead of adding to `start`, cannot overflow.
pub(crate) fn remaining(start: Instant, timeout: Duration) -> Option<Duration> {
    timeout
        .checked_sub(start.elapsed())
        .filter(|left| !left.is_zero())
}

/// Maps the error of a bulk transfer.
fn transfer_error(error: TransferError) -> TransportError {
    match error {
        // No bulk transfer is waited for after this crate cancels it, so a
        // cancelled one was ended by the platform, which has given up the
        // device.
        TransferError::Disconnected | TransferError::Cancelled => TransportError::Closed,
        other => TransportError::Io(other.into()),
    }
}

#[cfg(test)]
mod tests {
    //! Unit tests of the error mapping and the packet boundary rule, which need
    //! no device.

    use super::*;

    /// A lost device closes the link; other failures keep their reason.
    ///
    /// Test case: TC-057
    /// Verifies: F-02
    #[test]
    fn lost_device_is_closed() {
        for lost in [TransferError::Disconnected, TransferError::Cancelled] {
            assert!(matches!(transfer_error(lost), TransportError::Closed));
        }
        for failure in [TransferError::Stall, TransferError::Fault] {
            assert!(matches!(transfer_error(failure), TransportError::Io(_)));
        }
    }

    /// Lengths of the transfers that a write of `len` bytes makes.
    fn transfers_of(len: usize) -> Vec<usize> {
        let mut sent = Vec::new();
        write_transfers(&vec![0; len], 512, |chunk| {
            sent.push(chunk.len());
            Ok(chunk.len())
        })
        .unwrap();
        sent
    }

    /// The empty transfer follows all the data of a write that fills its last
    /// packet, and only that one.
    ///
    /// Test case: TC-266
    /// Verifies: F-02
    #[test]
    fn empty_transfer_follows_the_data() {
        assert_eq!(transfers_of(512), [512, 0]);
        assert_eq!(transfers_of(511), [511]);
        assert_eq!(transfers_of(TRANSFER_BYTES + 512), [TRANSFER_BYTES, 512, 0]);
        assert_eq!(transfers_of(0), [0; 0]);
    }

    /// A write that fills its last packet needs an empty transfer after it.
    ///
    /// Test case: TC-265
    /// Verifies: F-02
    #[test]
    fn full_last_packet_needs_an_empty_transfer() {
        for full in [512, 1024, TRANSFER_BYTES] {
            assert!(ends_on_packet_boundary(full, 512), "{full}");
        }
        for short in [0, 1, 511, 513] {
            assert!(!ends_on_packet_boundary(short, 512), "{short}");
        }
    }
}
