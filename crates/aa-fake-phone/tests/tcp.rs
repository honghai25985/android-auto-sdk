//! End-to-end tests over TCP on this computer: the runner with real TLS
//! against the fake phone and its scripted faults.
//!
//! Responsibilities: reconnection after each fault and the failures that end
//! the runner.
//!
//! Does not own: the runner's decisions in detail (see `aa-runtime`) or a real
//! phone.
//!
//! Dependencies: `aa-fake-phone`, `aa-runtime`, `aa-adapter-tcp`, `aa-tls`,
//! `rcgen`.
//!
//! Constraints: loopback only; certificates are generated at run time. The
//! silent phone takes the 5 s of the core's timeout.

use std::io::ErrorKind;
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use aa_core::{CloseReason, CoreError, Engine, Event, HeadUnit, Limits, TlsError};
use aa_fake_phone::{FakeError, FakePhone, Script, serve};
use aa_platform::{Transport, TransportError};
use aa_runtime::{Attempt, Fatal, Host, Options, Report, run};
use aa_tls::TlsClient;
use rcgen::{CertifiedKey, KeyPair, generate_simple_self_signed};

/// Longest wait of either side for the other; long enough for a loaded host.
const TIMEOUT: Duration = Duration::from_secs(20);

/// Pause between the sessions: the shortest the runner allows, to keep the
/// tests short.
const PAUSE: Duration = Duration::from_millis(100);

/// Returns a new self-signed head unit certificate and key.
fn credentials() -> CertifiedKey<KeyPair> {
    generate_simple_self_signed(vec!["head unit".to_owned()]).expect("generate")
}

/// An application that stops once a session with the last script has its
/// services.
struct App<'a> {
    /// Address of the fake phone.
    phone: SocketAddr,
    /// Head unit credentials.
    tls: TlsClient,
    /// The stop flag.
    stop: &'a AtomicBool,
    /// Sessions after which a `ServicesAdvertised` event stops the runner.
    wanted: usize,
    /// Sessions started.
    sessions: usize,
    /// Why each session ended.
    closed: Vec<CloseReason>,
    /// Sessions that ended because the link did.
    lost: usize,
}

impl Host for App<'_> {
    type Error = TransportError;

    /// Connects to the fake phone.
    ///
    /// # Errors
    ///
    /// As [`aa_adapter_tcp::connect`].
    fn connect(&mut self, _: Attempt) -> Result<Transport, TransportError> {
        aa_adapter_tcp::connect(self.phone, TIMEOUT)
    }

    /// Returns an engine with real TLS.
    ///
    /// # Errors
    ///
    /// As [`TlsClient::connect`].
    fn engine(&mut self, now: Instant) -> Result<Engine, TlsError> {
        self.sessions += 1;
        let tls = self.tls.connect()?;
        Ok(Engine::new(
            Limits::default(),
            HeadUnit::default(),
            tls,
            now,
        ))
    }

    /// Records how sessions end and stops at the wanted one. It also stops a
    /// runner that goes past it or finds no phone, so that a test fails
    /// instead of hanging.
    fn report(&mut self, report: Report<'_>) {
        if self.sessions > self.wanted || matches!(report, Report::ConnectFailed(_)) {
            self.stop.store(true, Ordering::Relaxed);
        }
        match report {
            Report::Event(Event::ServicesAdvertised) if self.sessions == self.wanted => {
                self.stop.store(true, Ordering::Relaxed);
            }
            Report::Event(Event::Closed(reason)) => self.closed.push(reason.clone()),
            Report::LinkLost(_) => self.lost += 1,
            _ => {}
        }
    }
}

/// Returns the next connection to `listener`.
///
/// # Panics
///
/// If none arrives within [`TIMEOUT`], as when the runner gave up too early.
fn accept(listener: &TcpListener) -> TcpStream {
    let start = Instant::now();
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).expect("blocking");
                return stream;
            }
            Err(error) if error.kind() == ErrorKind::WouldBlock => {}
            Err(error) => panic!("accept: {error}"),
        }
        assert!(start.elapsed() < TIMEOUT, "no connection");
        thread::sleep(PAUSE);
    }
}

/// Runs the runner against a phone that serves one connection for each script,
/// and accepts `head_unit` unless `accepted` names another certificate.
/// Returns the application, the result of the runner and the phone's result
/// for each connection.
fn play<'a>(
    scripts: &[Script],
    accepted: Option<Vec<u8>>,
    stop: &'a AtomicBool,
) -> (App<'a>, Result<(), Fatal>, Vec<Result<(), FakeError>>) {
    let head_unit = credentials();
    let accepted = accepted.unwrap_or_else(|| head_unit.cert.der().to_vec());
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
    listener.set_nonblocking(true).expect("non-blocking");
    let mut app = App {
        phone: listener.local_addr().expect("address"),
        tls: TlsClient::new(
            head_unit.cert.pem().as_bytes(),
            head_unit.signing_key.serialize_pem().as_bytes(),
        )
        .expect("credentials"),
        stop,
        wanted: scripts.len(),
        sessions: 0,
        closed: Vec::new(),
        lost: 0,
    };
    let scripts = scripts.to_vec();
    let phone = thread::spawn(move || {
        let serve_one = |script| {
            let mut stream = accept(&listener);
            stream.set_read_timeout(Some(TIMEOUT)).expect("timeout");
            serve(&mut FakePhone::new(accepted.clone(), script)?, &mut stream)
        };
        scripts.into_iter().map(serve_one).collect()
    });
    let mut options = Options::default();
    options.first_pause = PAUSE;
    options.max_pause = PAUSE;
    let result = run(&mut app, options, stop);
    (app, result, phone.join().expect("phone"))
}

/// The runner authenticates again after each fault, without a restart.
///
/// Test case: TC-163
/// Verifies: F-07, I-05
#[test]
fn a_new_session_follows_every_fault() {
    let stop = AtomicBool::new(false);
    let scripts = [
        Script::Disconnect,
        Script::BadFrame,
        Script::Silent,
        Script::Goodbye,
        Script::Normal,
    ];
    let (app, result, served) = play(&scripts, None, &stop);
    assert_eq!(result, Ok(()));
    assert_eq!(app.sessions, scripts.len());
    assert_eq!(app.lost, 1);
    assert!(
        matches!(
            app.closed.as_slice(),
            [
                CloseReason::Protocol(CoreError::UnexpectedPlaintext { channel: 0 }),
                CloseReason::Timeout,
                CloseReason::PhoneGoodbye { reason: 1 },
                CloseReason::LocalShutdown,
            ]
        ),
        "{:?}",
        app.closed
    );
    assert!(served.iter().all(Result::is_ok), "{served:?}");
}

/// A version or a certificate that the phone refuses ends the runner.
///
/// Test case: TC-164
/// Verifies: F-07, I-05
#[test]
fn refusals_end_the_runner() {
    let stop = AtomicBool::new(false);
    let (app, result, _) = play(&[Script::IncompatibleVersion], None, &stop);
    assert_eq!(
        result,
        Err(Fatal::IncompatibleVersion { major: 6, minor: 1 })
    );
    assert_eq!(app.sessions, 1);

    let other = credentials().cert.der().to_vec();
    let (app, result, served) = play(&[Script::Normal, Script::Normal], Some(other), &stop);
    assert!(matches!(result, Err(Fatal::Tls(_))), "{result:?}");
    assert_eq!(app.sessions, 2);
    assert!(
        served.iter().all(|r| matches!(r, Err(FakeError::Tls(_)))),
        "{served:?}"
    );
}
