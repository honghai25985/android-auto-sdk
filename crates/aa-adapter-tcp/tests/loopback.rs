//! Tests of the TCP transport against a peer on the loopback interface.
//!
//! Responsibilities: data transfer, peer close, timeouts, connection failure
//! and use of both halves at the same time.
//!
//! Does not own: tests with a remote host or with the phone.
//!
//! Dependencies: `aa-adapter-tcp`, `aa-platform`.
//!
//! Constraints: socket calls have timeouts, so a failing transport should not
//! hang a test; `accept` and thread joins have no bound of their own.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use aa_adapter_tcp::connect;
use aa_platform::{Transport, TransportError};

/// Bound for calls that are expected to succeed; long enough for a loaded host.
const TIMEOUT: Duration = Duration::from_secs(10);

/// Timeout of calls that are expected to expire.
const SHORT: Duration = Duration::from_millis(100);

/// Pause of the slow peer between reads; with [`DRAIN_CHUNK_BYTES`] it drains
/// about 3 MiB/s. Test value: often enough that each write call progresses.
const DRAIN_PAUSE: Duration = Duration::from_millis(20);

/// Bytes the slow peer reads at once. Test value.
const DRAIN_CHUNK_BYTES: usize = 64 * 1024;

/// Far more than the socket buffers hold, so a write of it blocks. Test value.
const BLOCKING_WRITE_BYTES: usize = 64 * 1024 * 1024;

/// Most time a write with a 300 ms timeout may take: slack for a loaded host,
/// still well below the 20 s the slow peer needs for all the data.
const WRITE_BOUND: Duration = Duration::from_secs(5);

/// Listens on a free loopback port.
fn listen() -> (TcpListener, SocketAddr) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = listener.local_addr().unwrap();
    (listener, addr)
}

/// Connects a transport and accepts the peer's end of it.
fn pair() -> (Transport, TcpStream) {
    let (listener, addr) = listen();
    let link = connect(addr, TIMEOUT).unwrap();
    // The handshake is already done, so this does not block.
    let (peer, _) = listener.accept().unwrap();
    peer.set_read_timeout(Some(TIMEOUT)).unwrap();
    peer.set_write_timeout(Some(TIMEOUT)).unwrap();
    (link, peer)
}

/// One MiB of bytes whose pattern does not repeat at buffer boundaries.
fn payload(seed: usize) -> Vec<u8> {
    (0..1024 * 1024)
        .map(|i| u8::try_from((i + seed) % 251).unwrap())
        .collect()
}

/// Large data arrives unchanged in both directions, through partial reads.
///
/// Test case: TC-027
/// Verifies: F-02
#[test]
fn round_trip() {
    let (mut link, mut peer) = pair();
    let (up, down) = (payload(0), payload(1));
    let (expected, reply) = (up.clone(), down.clone());
    let echo = thread::spawn(move || {
        let mut received = vec![0; expected.len()];
        peer.read_exact(&mut received).unwrap();
        assert!(received == expected);
        peer.write_all(&reply).unwrap();
        peer
    });

    // The largest timeout must not overflow a deadline.
    link.writer.write_all(&up, Duration::MAX).unwrap();

    let mut received = Vec::with_capacity(down.len());
    // Small and odd, so that reads split the data at many places.
    let mut buf = [0; 7];
    while received.len() < down.len() {
        let len = link.reader.read(&mut buf, TIMEOUT).unwrap();
        assert!(len > 0);
        received.extend_from_slice(&buf[..len]);
    }
    assert!(received == down);
    echo.join().unwrap();
}

/// A closed peer is `Closed` on both halves, never `Ok(0)`.
///
/// Test case: TC-028
/// Verifies: F-02
#[test]
fn peer_close_is_closed() {
    let (mut link, peer) = pair();
    drop(peer);

    let mut buf = [0; 8];
    // Twice: the end of the link must be reported again, not only once.
    for _ in 0..2 {
        let result = link.reader.read(&mut buf, TIMEOUT);
        assert!(matches!(result, Err(TransportError::Closed)), "{result:?}");
    }
    assert!(matches!(link.reader.read(&mut [], TIMEOUT), Ok(0)));

    // The first writes can succeed until the peer's reset arrives.
    let deadline = Instant::now() + TIMEOUT;
    let error = loop {
        match link.writer.write_all(&buf, TIMEOUT) {
            Ok(()) => assert!(Instant::now() < deadline, "writes keep succeeding"),
            Err(error) => break error,
        }
        thread::sleep(Duration::from_millis(1));
    };
    assert!(matches!(error, TransportError::Closed), "{error:?}");
}

/// A read from a peer that sends nothing ends after its timeout.
///
/// Test case: TC-029
/// Verifies: F-02
#[test]
fn silent_peer_times_out() {
    let (mut link, _peer) = pair();
    let start = Instant::now();

    let result = link.reader.read(&mut [0; 8], SHORT);

    assert!(matches!(result, Err(TransportError::Timeout)), "{result:?}");
    // Allow for timer rounding below and a loaded host above.
    assert!(start.elapsed() >= SHORT / 2);
    assert!(start.elapsed() < TIMEOUT);
}

/// Connecting to a port without a listener fails.
///
/// Test case: TC-030
/// Verifies: F-02
#[test]
fn refused_connection_is_error() {
    let (listener, addr) = listen();
    // Race: another process could take the freed port before the connect. This
    // is unlikely, as the kernel does not hand it out again at once.
    drop(listener);

    let error = connect(addr, TIMEOUT).err().unwrap();

    assert!(
        matches!(&error, TransportError::Io(e) if e.kind() == std::io::ErrorKind::ConnectionRefused),
        "{error:?}"
    );
}

/// A zero timeout, which `std::net` rejects, is reported as `Timeout`.
///
/// Test case: TC-031
/// Verifies: F-02
#[test]
fn zero_timeout_is_timeout_not_panic() {
    let (_listener, addr) = listen();
    let result = connect(addr, Duration::ZERO);
    assert!(matches!(result, Err(TransportError::Timeout)));

    let (mut link, _peer) = pair();
    let read = link.reader.read(&mut [0; 8], Duration::ZERO);
    assert!(matches!(read, Err(TransportError::Timeout)), "{read:?}");
    let written = link.writer.write_all(&[1], Duration::ZERO);
    assert!(
        matches!(written, Err(TransportError::Timeout)),
        "{written:?}"
    );
}

/// The write timeout bounds the whole call: a peer that drains slowly, so that
/// every system call makes progress, cannot extend it.
///
/// Test case: TC-032
/// Verifies: F-02
#[test]
fn write_timeout_covers_the_whole_call() {
    let (mut link, mut peer) = pair();
    let (stop, stopped) = mpsc::channel::<()>();
    let drain = thread::spawn(move || {
        let mut buf = vec![0; DRAIN_CHUNK_BYTES];
        while stopped.recv_timeout(DRAIN_PAUSE) == Err(mpsc::RecvTimeoutError::Timeout) {
            if !matches!(peer.read(&mut buf), Ok(1..)) {
                break;
            }
        }
    });
    let data = vec![0; BLOCKING_WRITE_BYTES];
    let start = Instant::now();

    let result = link.writer.write_all(&data, SHORT * 3);

    assert!(matches!(result, Err(TransportError::Timeout)), "{result:?}");
    assert!(start.elapsed() < WRITE_BOUND);
    // Ends the drain thread, which would otherwise wait for more data.
    drop(stop);
    drain.join().unwrap();
}

/// Reading works while a write of the other half is blocked.
///
/// Test case: TC-034
/// Verifies: F-02
#[test]
fn read_works_while_write_is_blocked() {
    // The peer reads nothing, so the write blocks until its timeout.
    let (mut link, mut peer) = pair();
    let mut writer = link.writer;
    let write = thread::spawn(move || {
        let data = vec![0; BLOCKING_WRITE_BYTES];
        // 2 s: the write must stay blocked while both reads below run.
        writer.write_all(&data, SHORT * 20)
    });
    let mut buf = [0; 8];

    let silent = link.reader.read(&mut buf, SHORT);
    assert!(matches!(silent, Err(TransportError::Timeout)), "{silent:?}");
    peer.write_all(&[7]).unwrap();
    assert!(matches!(link.reader.read(&mut buf, TIMEOUT), Ok(1)));
    assert_eq!(buf[0], 7);
    assert!(!write.is_finished());

    let written = write.join().unwrap();
    assert!(
        matches!(written, Err(TransportError::Timeout)),
        "{written:?}"
    );
}
