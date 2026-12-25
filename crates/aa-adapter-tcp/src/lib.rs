//! `aa-adapter-tcp`: the transport interface of `aa-platform` over TCP.
//!
//! Responsibilities: connecting as a TCP client, timeouts and the mapping of
//! I/O errors to [`TransportError`].
//!
//! Does not own: listening, name resolution, reconnection or protocol parsing.
//!
//! Dependencies: `aa-platform` and `std::net`.
//!
//! Constraints: blocking sockets; no `unsafe` code.

#![forbid(unsafe_code)]

use std::io::{self, ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use aa_platform::{Transport, TransportError, TransportReader, TransportWriter};

/// Connects to `addr` and returns the link, whose halves share one socket.
/// The socket closes when both halves are dropped.
///
/// Blocks until the connection is established or refused, or `timeout`
/// passes. There is no other cancellation.
///
/// # Errors
///
/// - [`TransportError::Timeout`]: no connection in time, or `timeout` is zero.
/// - [`TransportError::PermissionDenied`]: the platform forbids the
///   connection.
/// - [`TransportError::Closed`]: the peer reset the connection while it was
///   being set up.
/// - [`TransportError::Io`]: any other failure, such as a refused connection.
///
/// # Thread safety
///
/// Safe to call from any thread. The halves are `Send` and can read and write
/// at the same time.
///
/// # Examples
///
/// ```
/// use std::net::{Ipv4Addr, TcpListener};
/// use std::time::Duration;
///
/// let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
/// let timeout = Duration::from_secs(1);
///
/// let mut link = aa_adapter_tcp::connect(listener.local_addr()?, timeout)?;
/// link.writer.write_all(b"hello", timeout)?;
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// Satisfies: F-02, DS-03
pub fn connect(addr: SocketAddr, timeout: Duration) -> Result<Transport, TransportError> {
    // std rejects a zero timeout as invalid input.
    if timeout.is_zero() {
        return Err(TransportError::Timeout);
    }
    let stream = open(addr, timeout)?;
    // Both handles refer to one socket. The read and write timeouts are
    // separate socket options, so the halves do not disturb each other.
    let writer = stream.try_clone().map_err(map_error)?;
    Ok(Transport {
        reader: Box::new(Reader(stream)),
        writer: Box::new(Writer(writer)),
    })
}

/// Returns a connected socket that sends each write at once. Frames are small
/// and timely, such as touches, and the kernel would otherwise hold one back
/// until the peer acknowledges the one before it.
///
/// # Errors
///
/// As [`connect`].
fn open(addr: SocketAddr, timeout: Duration) -> Result<TcpStream, TransportError> {
    let stream = TcpStream::connect_timeout(&addr, timeout).map_err(map_error)?;
    stream.set_nodelay(true).map_err(map_error)?;
    Ok(stream)
}

/// Receiving half: the only user of the socket's read timeout.
struct Reader(TcpStream);

impl TransportReader for Reader {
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
        let start = Instant::now();
        loop {
            let left = remaining(start, timeout)?;
            self.0.set_read_timeout(Some(left)).map_err(map_error)?;
            match self.0.read(buf) {
                // End of stream: the peer closed its side.
                Ok(0) => return Err(TransportError::Closed),
                Ok(len) => return Ok(len),
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(map_stream_error(error)),
            }
        }
    }
}

/// Sending half: the only user of the socket's write timeout.
struct Writer(TcpStream);

impl TransportWriter for Writer {
    /// See [`TransportWriter::write_all`].
    ///
    /// # Errors
    ///
    /// As specified by the trait.
    ///
    /// Satisfies: F-02, DS-03
    fn write_all(&mut self, mut data: &[u8], timeout: Duration) -> Result<(), TransportError> {
        let start = Instant::now();
        // Not `Write::write_all`: the socket timeout applies to each system
        // call, so it must shrink as the deadline gets closer.
        while !data.is_empty() {
            let left = remaining(start, timeout)?;
            self.0.set_write_timeout(Some(left)).map_err(map_error)?;
            match self.0.write(data) {
                Ok(0) => return Err(TransportError::Closed),
                Ok(len) => data = &data[len..],
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => return Err(map_stream_error(error)),
            }
        }
        Ok(())
    }
}

/// Returns the non-zero part of `timeout` left since `start`, or
/// [`TransportError::Timeout`] if none is left. Subtracting, instead of adding
/// to `start`, cannot overflow.
fn remaining(start: Instant, timeout: Duration) -> Result<Duration, TransportError> {
    timeout
        .checked_sub(start.elapsed())
        .filter(|left| !left.is_zero())
        .ok_or(TransportError::Timeout)
}

/// Maps an error of connecting or setting up the socket, taking ownership.
fn map_error(error: io::Error) -> TransportError {
    match error.kind() {
        // Unix reports an expired socket timeout as `WouldBlock`.
        ErrorKind::WouldBlock | ErrorKind::TimedOut => TransportError::Timeout,
        ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted | ErrorKind::BrokenPipe => {
            TransportError::Closed
        }
        ErrorKind::PermissionDenied => TransportError::PermissionDenied,
        _ => TransportError::Io(error),
    }
}

/// Maps an error of a read or write on a connected socket, taking ownership.
fn map_stream_error(error: io::Error) -> TransportError {
    match error.kind() {
        // ETIMEDOUT: the kernel gave up on the peer, so the link is dead. An
        // expired socket timeout is `WouldBlock` on Unix, not this.
        ErrorKind::TimedOut => TransportError::Closed,
        _ => map_error(error),
    }
}

#[cfg(test)]
mod tests {
    //! Unit tests of the error mapping and the socket options; a dead link
    //! cannot be produced on loopback.

    use std::net::{Ipv4Addr, TcpListener};

    use super::*;

    /// On a connected socket, a kernel timeout is a dead link, while an
    /// expired socket timeout is not; while connecting, both are timeouts.
    ///
    /// Test case: TC-033
    /// Verifies: F-02
    #[test]
    fn kernel_timeout_on_a_stream_is_closed() {
        let stream = |kind: ErrorKind| map_stream_error(kind.into());

        assert!(matches!(
            stream(ErrorKind::TimedOut),
            TransportError::Closed
        ));
        assert!(matches!(
            stream(ErrorKind::WouldBlock),
            TransportError::Timeout
        ));
        assert!(matches!(
            stream(ErrorKind::BrokenPipe),
            TransportError::Closed
        ));
        let connecting = map_error(ErrorKind::TimedOut.into());
        assert!(matches!(connecting, TransportError::Timeout));
    }

    /// The socket does not hold small writes back.
    ///
    /// Test case: TC-293
    /// Verifies: F-02
    #[test]
    fn writes_are_not_delayed() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
        let address = listener.local_addr().expect("address");
        let stream = open(address, Duration::from_secs(10)).expect("connect");
        assert!(stream.nodelay().expect("option"));
    }
}
