//! Tests of the runner against a scripted link and a stand-in for TLS.
//!
//! Responsibilities: the life of a session, reconnection, recovery and the
//! reasons to give up.
//!
//! Does not own: a real transport or real TLS (see the tests of
//! `aa-fake-phone`).
//!
//! Dependencies: `aa-runtime`, `aa-core`, `aa-platform`.
//!
//! Constraints: no I/O; pauses are the shortest allowed or are interrupted.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use aa_core::{Engine, HeadUnit, Limits, Tls, TlsError};
use aa_platform::{Transport, TransportError, TransportReader, TransportWriter};
use aa_runtime::{Attempt, Fatal, Host, Options, Report, run};

/// Version response 6.1 with status 0.
const VERSION_OK: &[u8] = &[0, 3, 0, 8, 0, 2, 0, 6, 0, 1, 0, 0];
/// Version response 6.1 with status "incompatible".
const VERSION_REFUSED: &[u8] = &[0, 3, 0, 8, 0, 2, 0, 6, 0, 1, 0xFF, 0xFF];
/// Handshake message that ends the stand-in's handshake.
const HANDSHAKE_DONE: &[u8] = &[0, 3, 0, 6, 0, 3, b'd', b'o', b'n', b'e'];
/// Handshake message that the stand-in rejects.
const HANDSHAKE_BAD: &[u8] = &[0, 3, 0, 5, 0, 3, b'b', b'a', b'd'];
/// An encrypted record that the stand-in rejects.
const BAD_RECORD: &[u8] = &[0, 0x0B, 0, 3, b'b', b'a', b'd'];
/// Encrypted service discovery request of the phone: it has accepted the head
/// unit.
const DISCOVERY: &[u8] = &[0, 0x0B, 0, 3, b'E', 0, 5];
/// Encrypted goodbye request of the phone.
const GOODBYE: &[u8] = &[0, 0x0B, 0, 5, b'E', 0, 15, 8, 1];
/// What the head unit answers to it.
const GOODBYE_ANSWER: &[u8] = &[0, 0x0B, 0, 3, b'E', 0, 16];
/// Encrypted goodbye response of the phone.
const GOODBYE_RESPONSE: &[u8] = &[0, 0x0B, 0, 3, b'E', 0, 16];
/// The goodbye request that the head unit sends itself.
const OWN_GOODBYE: &[u8] = &[0, 0x0B, 0, 5, b'E', 0, 15, 8, 1];
/// Most bytes the runner may ask a transport for at once.
const MAX_READ: usize = 16 * 1024;

/// A stand-in for TLS: `done` ends the handshake, `bad` fails, decryption
/// drops the first byte and encryption puts `E` before each write.
#[derive(Default)]
struct FakeTls {
    /// Whether `done` has arrived.
    done: bool,
    /// Bytes that wait to be taken.
    written: Vec<u8>,
}

impl Tls for FakeTls {
    /// Takes `done` or `bad`; after the handshake, drops the first byte.
    ///
    /// # Errors
    ///
    /// For `bad`.
    fn read_tls(&mut self, input: &[u8], plaintext: &mut Vec<u8>) -> Result<(), TlsError> {
        if input == b"bad" {
            return Err(TlsError {
                reason: "bad record".to_owned(),
            });
        }
        if self.done {
            plaintext.extend_from_slice(&input[1..]);
        }
        self.done |= input == b"done";
        Ok(())
    }

    /// Keeps `E` and the message.
    ///
    /// # Errors
    ///
    /// None.
    fn write_plaintext(&mut self, plaintext: &[u8]) -> Result<(), TlsError> {
        self.written.push(b'E');
        self.written.extend_from_slice(plaintext);
        Ok(())
    }

    /// Moves the kept bytes to `out`.
    fn take_output(&mut self, out: &mut Vec<u8>) {
        out.append(&mut self.written);
    }

    /// Whether `done` is still awaited.
    fn is_handshaking(&self) -> bool {
        !self.done
    }
}

/// One thing the scripted link does when it is read.
#[derive(Clone, Copy)]
enum Step {
    /// Delivers these bytes.
    Data(&'static [u8]),
    /// Has nothing for this read.
    Quiet,
    /// Asks the runner to stop, as another thread would.
    Stop,
    /// Ends the link.
    Unplug,
    /// Fails the read, as a stuck device does.
    Stuck,
    /// As the first step: the link refuses every write.
    Deaf,
    /// The link refuses writes from here on.
    GoDeaf,
}

/// The receiving half: plays its steps, then stays quiet. The third field
/// makes the sending half fail; the fourth records the timeout of every read.
struct Reader(
    VecDeque<Step>,
    Arc<AtomicBool>,
    Arc<AtomicBool>,
    Arc<Mutex<Vec<Duration>>>,
);

impl TransportReader for Reader {
    /// Plays the next step.
    ///
    /// # Errors
    ///
    /// [`TransportError::Closed`] or [`TransportError::Io`] for the steps that
    /// fail the link, and [`TransportError::Timeout`] when nothing is delivered.
    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, TransportError> {
        assert!(buf.len() <= MAX_READ, "read of {}", buf.len());
        self.3.lock().expect("lock").push(timeout);
        match self.0.pop_front() {
            Some(Step::Data(bytes)) => {
                buf[..bytes.len()].copy_from_slice(bytes);
                Ok(bytes.len())
            }
            Some(Step::Unplug) => Err(TransportError::Closed),
            Some(Step::Stuck) => Err(TransportError::Io(std::io::Error::other("stuck"))),
            step => {
                if matches!(step, Some(Step::GoDeaf)) {
                    self.2.store(true, Ordering::Relaxed);
                }
                if matches!(step, Some(Step::Stop)) {
                    self.1.store(true, Ordering::Relaxed);
                }
                thread::sleep(timeout.min(Duration::from_millis(1)));
                Err(TransportError::Timeout)
            }
        }
    }
}

/// The sending half: keeps what it is given, unless the flag is set.
struct Writer(Arc<Mutex<Vec<u8>>>, Arc<AtomicBool>);

impl TransportWriter for Writer {
    /// Keeps `data`.
    ///
    /// # Errors
    ///
    /// [`TransportError::Timeout`] once the link refuses writes.
    fn write_all(&mut self, data: &[u8], _: Duration) -> Result<(), TransportError> {
        if self.1.load(Ordering::Relaxed) {
            return Err(TransportError::Timeout);
        }
        self.0.lock().expect("lock").extend_from_slice(data);
        Ok(())
    }
}

/// A host whose connections follow a script. Once it is used up, `connect`
/// asks the runner to stop.
#[derive(Default)]
struct Script {
    /// Steps of each connection; `None` makes `connect` fail.
    links: VecDeque<Option<Vec<Step>>>,
    /// The stop flag.
    stop: Arc<AtomicBool>,
    /// What each `connect` was told.
    attempts: Vec<Attempt>,
    /// Bytes written to each link.
    written: Vec<Arc<Mutex<Vec<u8>>>>,
    /// Reports, as text.
    reports: Vec<String>,
    /// Makes `engine` fail.
    no_tls: bool,
    /// The inbound limit of the engine, if not the default.
    inbound: Option<usize>,
    /// Makes `drive` end the session once the services are advertised.
    hang_up: bool,
    /// The timeout of every read.
    waits: Arc<Mutex<Vec<Duration>>>,
}

impl Script {
    /// Returns a host that offers `links` in order.
    fn new(links: impl IntoIterator<Item = Option<Vec<Step>>>) -> Self {
        Self {
            links: links.into_iter().collect(),
            ..Self::default()
        }
    }

    /// Runs the runner with the shortest pauses.
    fn run(&mut self) -> Result<(), Fatal> {
        let mut options = Options::default();
        options.first_pause = Duration::from_millis(100);
        options.max_pause = Duration::from_millis(400);
        let stop = Arc::clone(&self.stop);
        run(self, options, &stop)
    }

    /// Returns what was written to link `index`.
    fn sent(&self, index: usize) -> Vec<u8> {
        self.written[index].lock().expect("lock").clone()
    }

    /// Returns how many reports contain `text`.
    fn count(&self, text: &str) -> usize {
        self.reports.iter().filter(|r| r.contains(text)).count()
    }
}

impl Host for Script {
    type Error = &'static str;

    /// Records `attempt` and offers the next link.
    ///
    /// # Errors
    ///
    /// If the script has no phone, or is used up, which also asks to stop.
    fn connect(&mut self, attempt: Attempt) -> Result<Transport, Self::Error> {
        self.attempts.push(attempt);
        let Some(link) = self.links.pop_front() else {
            self.stop.store(true, Ordering::Relaxed);
            return Err("no more links");
        };
        let mut steps = link.ok_or("no phone")?;
        let written = Arc::new(Mutex::new(Vec::new()));
        self.written.push(Arc::clone(&written));
        let deaf = Arc::new(AtomicBool::new(matches!(steps.first(), Some(Step::Deaf))));
        // The runner drops what waits in the first link, so nothing does.
        if self.written.len() == 1 {
            steps.insert(0, Step::Quiet);
        }
        Ok(Transport {
            reader: Box::new(Reader(
                steps.into(),
                Arc::clone(&self.stop),
                Arc::clone(&deaf),
                Arc::clone(&self.waits),
            )),
            writer: Box::new(Writer(written, deaf)),
        })
    }

    /// Returns an engine with the stand-in for TLS.
    ///
    /// # Errors
    ///
    /// If `no_tls` is set.
    fn engine(&mut self, now: Instant) -> Result<Engine, TlsError> {
        if self.no_tls {
            return Err(TlsError {
                reason: "no TLS".to_owned(),
            });
        }
        let tls = Box::new(FakeTls::default());
        let mut limits = Limits::default();
        if let Some(bytes) = self.inbound {
            limits = limits.with_max_inbound_bytes(bytes);
        }
        Ok(Engine::new(limits, HeadUnit::default(), tls, now))
    }

    /// Says goodbye once if `hang_up` is set and the phone knows the services, as a
    /// host that sends on its own.
    fn drive(&mut self, engine: &mut Engine, now: Instant) {
        if self.hang_up && self.count("ServicesAdvertised") > 0 {
            engine.shutdown(now);
            self.hang_up = false;
        }
    }

    /// Keeps the report as text.
    fn report(&mut self, report: Report<'_>) {
        self.reports.push(format!("{report:?}"));
    }
}

/// Returns a link whose phone refuses the handshake. It is quiet first, so that
/// recovery leaves it whole.
// As `authenticated`.
#[allow(clippy::unnecessary_wraps)]
fn refusing() -> Option<Vec<Step>> {
    Some(vec![
        Step::Quiet,
        Step::Data(VERSION_OK),
        Step::Data(HANDSHAKE_BAD),
    ])
}

/// Returns a link whose phone accepts the head unit and then does `then`.
// An entry of `Script::links`, so that callers need no wrapping.
#[allow(clippy::unnecessary_wraps)]
fn authenticated(then: &[Step]) -> Option<Vec<Step>> {
    let mut steps = vec![
        Step::Data(VERSION_OK),
        Step::Data(HANDSHAKE_DONE),
        Step::Data(DISCOVERY),
    ];
    steps.extend_from_slice(then);
    Some(steps)
}

/// A session is run, its last frames are sent and a new one follows.
///
/// Test case: TC-150
/// Verifies: F-07
#[test]
fn a_new_session_follows_a_goodbye() {
    let mut host = Script::new([
        authenticated(&[Step::Data(GOODBYE)]),
        authenticated(&[Step::Unplug]),
    ]);
    assert_eq!(host.run(), Ok(()));
    assert_eq!(
        host.attempts,
        [Attempt::Recover, Attempt::Fresh, Attempt::Fresh]
    );
    assert!(host.sent(0).ends_with(GOODBYE_ANSWER));
    assert_eq!(host.count("PhoneGoodbye"), 1);
    assert_eq!(host.count("LinkLost(Closed)"), 1);
    assert_eq!(host.count("Authenticated"), 2);
}

/// A stop says goodbye and returns.
///
/// Test case: TC-151
/// Verifies: F-07
#[test]
fn stop_says_goodbye() {
    let mut host = Script::new([authenticated(&[Step::Quiet, Step::Stop])]);
    assert_eq!(host.run(), Ok(()));
    assert_eq!(host.attempts, [Attempt::Recover]);
    assert!(host.sent(0).ends_with(OWN_GOODBYE));
    assert_eq!(host.count("LocalShutdown"), 1);

    // What the phone does after our goodbye is not a fault.
    let mut closing = Script::new([authenticated(&[Step::Stop, Step::Unplug])]);
    assert_eq!(closing.run(), Ok(()));
    assert_eq!(closing.count("LinkLost"), 0);
}

/// Failures that would repeat end the runner.
///
/// Test case: TC-152
/// Verifies: F-07
#[test]
fn repeating_failures_give_up() {
    let mut old = Script::new([Some(vec![Step::Data(VERSION_REFUSED)])]);
    assert_eq!(
        old.run(),
        Err(Fatal::IncompatibleVersion { major: 6, minor: 1 })
    );
    assert_eq!(old.attempts, [Attempt::Recover]);

    let mut refused = Script::new([refusing(), refusing()]);
    assert!(matches!(refused.run(), Err(Fatal::Tls(_))));
    assert_eq!(refused.attempts, [Attempt::Recover, Attempt::Recover]);

    let mut broken = Script::new([Some(vec![])]);
    broken.no_tls = true;
    assert!(matches!(broken.run(), Err(Fatal::Setup(_))));
}

/// One TLS failure can be left-over input, so it takes two in a row, and a
/// phone that has accepted the head unit once is never given up on.
///
/// Test case: TC-160
/// Verifies: F-07
#[test]
fn a_passing_tls_failure_is_retried() {
    // Failure, another kind of failure, failure: not in a row.
    let mut apart = Script::new([
        refusing(),
        Some(vec![Step::Quiet, Step::Data(GOODBYE)]),
        refusing(),
    ]);
    assert_eq!(apart.run(), Ok(()));
    assert_eq!(apart.attempts.len(), 4);

    let mut accepted = Script::new([authenticated(&[Step::Unplug]), refusing(), refusing()]);
    assert_eq!(accepted.run(), Ok(()));
    assert_eq!(accepted.attempts.len(), 4);
}

/// A link that stays open but fails is reset before the next session.
///
/// Test case: TC-161
/// Verifies: F-07
#[test]
fn a_stuck_link_is_recovered() {
    let mut host = Script::new([
        // The read fails.
        authenticated(&[Step::Stuck]),
        // The first write fails.
        Some(vec![Step::Deaf]),
        // The answer to a goodbye cannot be written. Quiet first, so that
        // recovery leaves the session whole.
        Some(vec![
            Step::Quiet,
            Step::Data(VERSION_OK),
            Step::Data(HANDSHAKE_DONE),
            Step::GoDeaf,
            Step::Data(GOODBYE),
        ]),
    ]);
    assert_eq!(host.run(), Ok(()));
    assert_eq!(
        host.attempts,
        [
            Attempt::Recover,
            Attempt::Recover,
            Attempt::Recover,
            Attempt::Recover
        ]
    );
    assert_eq!(host.count("PhoneGoodbye"), 1);
}

/// After a failed session the link is told to recover, and what is left in it
/// is thrown away before the next session starts.
///
/// Test case: TC-153
/// Verifies: F-07
#[test]
fn a_failed_session_recovers() {
    let mut host = Script::new([
        // A TLS failure after authentication, then an unexpected message.
        authenticated(&[Step::Data(BAD_RECORD)]),
        Some(vec![
            Step::Data(GOODBYE),
            Step::Quiet,
            Step::Data(VERSION_OK),
            Step::Data(HANDSHAKE_DONE),
            Step::Data(GOODBYE),
        ]),
        Some(vec![Step::Data(GOODBYE)]),
        Some(vec![
            Step::Quiet,
            Step::Data(VERSION_OK),
            Step::Data(HANDSHAKE_DONE),
            Step::Unplug,
        ]),
    ]);
    assert_eq!(host.run(), Ok(()));
    assert_eq!(
        host.attempts,
        [
            Attempt::Recover,
            Attempt::Recover,
            Attempt::Fresh,
            // The third link failed before authentication.
            Attempt::Recover,
            Attempt::Fresh
        ]
    );
    // The stale goodbye on the second link did not reach the new session.
    assert_eq!(host.count("Authenticated"), 3);
}

/// Stale input that never ends does not stop the runner.
///
/// Test case: TC-154
/// Verifies: Q-02
#[test]
fn endless_stale_input_is_bounded() {
    let mut host = Script::new([
        authenticated(&[Step::Data(BAD_RECORD)]),
        Some(vec![Step::Data(GOODBYE); 100_000]),
    ]);
    let start = Instant::now();
    assert_eq!(host.run(), Ok(()));
    // Well before the setup timeout of the session that follows.
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(host.attempts.len(), 3);
}

/// Failed connections are retried after pauses that grow to the maximum, and
/// an accepted session starts them over.
///
/// Test case: TC-155
/// Verifies: F-07
#[test]
fn pauses_grow_to_the_maximum() {
    let mut host = Script::new([None, None, None, None, authenticated(&[Step::Unplug]), None]);
    assert_eq!(host.run(), Ok(()));
    let pauses: Vec<_> = host
        .reports
        .iter()
        .filter(|r| r.starts_with("Waiting"))
        .collect();
    assert_eq!(
        pauses,
        [
            "Waiting(100ms)",
            "Waiting(200ms)",
            "Waiting(400ms)",
            "Waiting(400ms)",
            "Waiting(100ms)",
            "Waiting(200ms)"
        ]
    );
}

/// Pauses of zero do not make the runner spin.
///
/// Test case: TC-162
/// Verifies: Q-02
#[test]
fn a_zero_pause_is_raised() {
    let mut host = Script::new([None]);
    let mut options = Options::default();
    options.first_pause = Duration::ZERO;
    options.max_pause = Duration::ZERO;
    let stop = Arc::clone(&host.stop);
    assert_eq!(run(&mut host, options, &stop), Ok(()));
    assert_eq!(host.count("Waiting(100ms)"), 1);
}

/// A stop during a long pause returns at once.
///
/// Test case: TC-156
/// Verifies: F-07
#[test]
fn stop_interrupts_a_pause() {
    let mut host = Script::new([None]);
    let stop = Arc::clone(&host.stop);
    let stopper = thread::spawn({
        let stop = Arc::clone(&stop);
        move || {
            thread::sleep(Duration::from_millis(100));
            stop.store(true, Ordering::Relaxed);
        }
    });
    let mut options = Options::default();
    options.first_pause = Duration::from_secs(60);
    options.max_pause = Duration::from_secs(60);
    let start = Instant::now();
    assert_eq!(run(&mut host, options, &stop), Ok(()));
    assert!(start.elapsed() < Duration::from_secs(10));
    stopper.join().expect("thread");
}

/// The host can act on the running engine, and what that queues is sent.
///
/// Test case: TC-190
/// Verifies: F-09
#[test]
fn host_can_send_through_the_engine() {
    let mut host = Script::new([authenticated(&[Step::Quiet, Step::Data(GOODBYE_RESPONSE)])]);
    host.hang_up = true;
    assert_eq!(host.run(), Ok(()));
    let sent = host.sent(0);
    assert!(
        sent.windows(OWN_GOODBYE.len()).any(|w| w == OWN_GOODBYE),
        "{sent:?}"
    );
}

/// A session never waits long for input, so that the host can act often.
///
/// Test case: TC-192
/// Verifies: F-09
#[test]
fn session_waits_are_short() {
    let mut host = Script::new([authenticated(&[Step::Quiet, Step::Quiet, Step::Unplug])]);
    assert_eq!(host.run(), Ok(()));
    let waits = host.waits.lock().expect("lock");
    assert!(!waits.is_empty());
    // The first read drops old input, before the session.
    let longest = waits.iter().skip(1).max().copied();
    assert!(longest <= Some(Duration::from_millis(10)), "{longest:?}");
}

/// An engine that cannot hold a read and the rest of a frame would fail when
/// much data arrives at once, so the runner ends before it starts a session.
///
/// Test case: TC-287
/// Verifies: F-07, Q-02
#[test]
fn a_too_small_engine_gives_up() {
    let needed = 32 * 1024;
    let mut host = Script::new([authenticated(&[])]);
    host.inbound = Some(needed - 1);
    assert_eq!(
        host.run(),
        Err(Fatal::InboundLimitTooSmall {
            limit: needed - 1,
            needed
        })
    );
    assert!(host.sent(0).is_empty());

    let mut enough = Script::new([authenticated(&[Step::Stop])]);
    enough.inbound = Some(needed);
    assert_eq!(enough.run(), Ok(()));
}

/// After the host ends a session itself, what the phone had still sent is
/// dropped before the next one.
///
/// Test case: TC-289
/// Verifies: F-07
#[test]
fn a_hang_up_drops_leftover_input() {
    let hang_up = authenticated(&[Step::Quiet, Step::Data(GOODBYE_RESPONSE)]);
    // A frame of the old session waits in the second link.
    let next = Some(vec![
        Step::Data(GOODBYE_RESPONSE),
        Step::Quiet,
        Step::Data(VERSION_OK),
        Step::Data(HANDSHAKE_DONE),
        Step::Stop,
    ]);
    let mut host = Script::new([hang_up, next]);
    host.hang_up = true;
    assert_eq!(host.run(), Ok(()));
    assert_eq!(host.attempts, [Attempt::Recover, Attempt::Recover]);
    assert_eq!(host.count("Unexpected"), 0, "{:?}", host.reports);
    assert_eq!(host.count("Authenticated"), 2, "{:?}", host.reports);
}
