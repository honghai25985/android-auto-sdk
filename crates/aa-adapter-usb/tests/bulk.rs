//! Tests of the byte stream over bulk IN transfers, against scripted transfers.
//!
//! Responsibilities: leftover bytes, zero-length transfers and time limits.
//!
//! Does not own: tests of a real USB endpoint.
//!
//! Dependencies: `aa-adapter-usb`, `aa-platform`.
//!
//! Constraints: uses no USB device.

use std::collections::VecDeque;
use std::time::Duration;

use aa_adapter_usb::{BulkIn, ChunkReader};
use aa_platform::{TransportError, TransportReader};

/// Time limit of calls that are expected to succeed.
const TIMEOUT: Duration = Duration::from_secs(10);

/// Time limit of calls that are expected to expire.
const SHORT: Duration = Duration::from_millis(50);

/// Results of the coming transfers, in order. A transfer beyond the script
/// fails the test.
struct Script(VecDeque<Result<Vec<u8>, TransportError>>);

impl BulkIn for Script {
    /// Returns the next scripted result at once; the time limit is ignored.
    ///
    /// # Errors
    ///
    /// The scripted error.
    ///
    /// # Panics
    ///
    /// If the script is used up.
    fn transfer(&mut self, _: Duration) -> Result<Vec<u8>, TransportError> {
        self.0.pop_front().expect("unexpected transfer")
    }
}

/// A device that only sends zero-length transfers.
struct Silent;

impl BulkIn for Silent {
    /// Returns an empty transfer at once; the time limit is ignored.
    ///
    /// # Errors
    ///
    /// None.
    fn transfer(&mut self, _: Duration) -> Result<Vec<u8>, TransportError> {
        Ok(Vec::new())
    }
}

/// A reader over the given transfer results.
fn reader<const N: usize>(transfers: [Result<Vec<u8>, TransportError>; N]) -> ChunkReader<Script> {
    ChunkReader::new(Script(transfers.into()))
}

/// A transfer larger than the buffer is handed out piece by piece, without a
/// second transfer.
///
/// Test case: TC-051
/// Verifies: F-02
#[test]
fn chunk_reader_keeps_leftover() {
    // A counting pattern, so that lost or reordered bytes change the result.
    let sent: Vec<u8> = (0..=u8::MAX).cycle().take(512).collect();
    let mut reader = reader([Ok(sent.clone())]);
    let mut received = Vec::new();
    let mut buf = [0; 100];
    while received.len() < sent.len() {
        let len = reader.read(&mut buf, TIMEOUT).unwrap();
        assert!(len > 0);
        received.extend_from_slice(&buf[..len]);
    }
    assert_eq!(received, sent);
}

/// A zero-length transfer is skipped; it neither ends the link nor returns 0.
///
/// Test case: TC-052
/// Verifies: F-02
#[test]
fn zero_length_transfer_is_not_eof() {
    let mut reader = reader([Ok(Vec::new()), Ok(vec![1, 2, 3])]);
    let mut buf = [0; 8];
    assert!(matches!(reader.read(&mut buf, TIMEOUT), Ok(3)));
    assert_eq!(buf[..3], [1, 2, 3]);
}

/// A device that sends nothing but zero-length transfers cannot hold the
/// caller past its time limit.
///
/// Test case: TC-053
/// Verifies: F-02
#[test]
fn endless_zero_length_transfers_time_out() {
    let result = ChunkReader::new(Silent).read(&mut [0; 8], SHORT);
    assert!(matches!(result, Err(TransportError::Timeout)), "{result:?}");
}

/// A timeout leaves the link usable, and a disconnect is reported.
///
/// Test case: TC-054
/// Verifies: F-02
#[test]
fn transfer_errors_are_returned() {
    let mut reader = reader([
        Err(TransportError::Timeout),
        Ok(vec![7]),
        Err(TransportError::Closed),
    ]);
    let mut buf = [0; 8];
    let result = reader.read(&mut buf, TIMEOUT);
    assert!(matches!(result, Err(TransportError::Timeout)), "{result:?}");
    assert!(matches!(reader.read(&mut buf, TIMEOUT), Ok(1)));
    assert_eq!(buf[0], 7);
    let result = reader.read(&mut buf, TIMEOUT);
    assert!(matches!(result, Err(TransportError::Closed)), "{result:?}");
}

/// An empty buffer and a zero time limit return at once, without a transfer and
/// without losing buffered bytes.
///
/// Test case: TC-055
/// Verifies: F-02
#[test]
fn empty_buffer_or_zero_timeout_starts_no_transfer() {
    let mut reader = reader([Ok(vec![1, 2])]);
    let mut buf = [0; 1];
    // Before the first transfer, and while a byte is left over.
    for expected in [1, 2] {
        assert!(matches!(reader.read(&mut [], TIMEOUT), Ok(0)));
        let result = reader.read(&mut buf, Duration::ZERO);
        assert!(matches!(result, Err(TransportError::Timeout)), "{result:?}");
        assert!(matches!(reader.read(&mut buf, TIMEOUT), Ok(1)));
        assert_eq!(buf, [expected]);
    }
}
