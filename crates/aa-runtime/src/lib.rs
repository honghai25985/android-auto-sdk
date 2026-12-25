//! `aa-runtime`: the default runner of the SDK.
//!
//! Responsibilities: connecting, moving bytes between a transport and the
//! protocol core, supplying time, and reconnecting after a session ends.
//!
//! Does not own: any protocol (see `aa-core`), TLS or transport.
//!
//! Dependencies: `aa-core` and `aa-platform`.
//!
//! Constraints: one thread, blocking calls with short timeouts; no `unsafe`.

#![forbid(unsafe_code)]

use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use aa_core::{CloseReason, Engine, Event, TlsError};
use aa_platform::{Transport, TransportError};

/// Most bytes passed to the core in one call, which bounds the events that one
/// call can queue.
const READ_BYTES: usize = 16 * 1024;
/// Least inbound limit of an engine: one read, and as much again for a frame
/// that still waits for its end. Project bound: phones are expected to send
/// frames of at most 16 KiB (unverified).
const MIN_INBOUND_BYTES: usize = 2 * READ_BYTES;
/// Longest single wait for input, and so the delay before a stop request is
/// seen. Project default.
const POLL_INTERVAL: Duration = Duration::from_millis(100);
/// Longest wait for input while a session runs, and so the longest delay
/// before [`Host::drive`] is called again. Project default, short against the
/// 150 ms touch-to-display target (T-02).
const SESSION_WAIT: Duration = Duration::from_millis(10);
/// Shortest wait for input, so that a deadline that is due cannot make the
/// loop spin.
const MIN_WAIT: Duration = Duration::from_millis(1);
/// Longest wait for a frame to be accepted by the transport. Project default.
const WRITE_TIMEOUT: Duration = Duration::from_secs(5);
/// Most reads that throw away stale input, so that a peer which never stops
/// sending cannot hold the runner. With [`READ_BYTES`], at most 1 MiB.
const DISCARD_READS: usize = 64;
/// Pause before the first reconnection. Project default.
const FIRST_PAUSE: Duration = Duration::from_millis(500);
/// Longest pause between connections, from the M2 design.
const MAX_PAUSE: Duration = Duration::from_secs(5);
/// Shortest pause between connections, so that no setting can make [`run`]
/// spin.
const MIN_PAUSE: Duration = Duration::from_millis(100);
/// TLS failures in a row after which [`run`] gives up, if no phone has
/// accepted the head unit. One can be left-over input, which recovery removes.
const TLS_FAILURES: u32 = 2;

/// How [`run`] paces its connections.
///
/// # Examples
///
/// ```
/// use std::time::Duration;
///
/// let mut options = aa_runtime::Options::default();
/// options.max_pause = Duration::from_secs(2);
/// ```
///
/// Satisfies: F-07
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Options {
    /// Pause before the first reconnection. It doubles until a phone accepts
    /// the head unit, which restores it.
    pub first_pause: Duration,
    /// Longest pause. Both pauses are raised to 100 ms if shorter.
    pub max_pause: Duration,
}

impl Default for Options {
    /// Returns a pause of 0.5 s that grows to 5 s.
    fn default() -> Self {
        Self {
            first_pause: FIRST_PAUSE,
            max_pause: MAX_PAUSE,
        }
    }
}

/// What [`Host::connect`] is asked to do.
///
/// # Examples
///
/// ```
/// use aa_runtime::Attempt;
///
/// fn needs_reset(attempt: Attempt) -> bool {
///     attempt == Attempt::Recover
/// }
/// ```
///
/// Satisfies: F-07
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Attempt {
    /// Connect.
    Fresh,
    /// The link may hold an unfinished session, because the last one failed or
    /// the host ended it, or this is the first connection, after an earlier run
    /// of the program:
    /// reset the link, such as a USB device, before connecting. The runner then
    /// discards input that is left over.
    Recover,
}

/// What [`run`] tells its host. Holds no payload bytes, but
/// [`Report::Event`] borrows an [`Event`], whose message bodies the host must
/// not log.
///
/// # Examples
///
/// ```
/// use aa_runtime::Report;
///
/// fn log(report: &Report<'_>) {
///     match report {
///         Report::ConnectFailed(why) => eprintln!("connect: {why}"),
///         Report::LinkLost(error) => eprintln!("link: {error}"),
///         _ => {}
///     }
/// }
/// ```
///
/// Satisfies: F-07, Q-04
#[derive(Debug)]
#[non_exhaustive]
pub enum Report<'a> {
    /// An event of the session.
    Event(&'a Event),
    /// [`Host::connect`] failed, with this message.
    ConnectFailed(&'a str),
    /// The transport failed and the session is over.
    LinkLost(&'a TransportError),
    /// The runner waits this long before it connects again.
    Waiting(Duration),
}

/// What [`run`] needs from the application.
///
/// # Thread safety
///
/// Calls come from the thread that runs [`run`], one at a time, so neither
/// `Send` nor `Sync` is required.
///
/// # Examples
///
/// See [`run`].
///
/// Satisfies: F-07, DS-09
pub trait Host {
    /// Why a connection failed. Its text must hold no secrets.
    type Error: fmt::Display;

    /// Returns a new link to the phone. Should return in bounded time, because
    /// a stop request is only seen afterwards.
    ///
    /// # Errors
    ///
    /// The runner reports the error, pauses and asks again.
    fn connect(&mut self, attempt: Attempt) -> Result<Transport, Self::Error>;

    /// Returns the protocol core of one session, made at `now`.
    ///
    /// # Errors
    ///
    /// [`TlsError`] if TLS cannot be set up; the runner gives up.
    fn engine(&mut self, now: Instant) -> Result<Engine, TlsError>;

    /// Lets the host act on the running session, such as to send a touch.
    /// Called on each turn of the session loop, at `now`: at least every
    /// 10 ms while nothing blocks, and after each read. Should not block,
    /// because the session waits. What the host queues in `engine` is sent in
    /// the same turn. The host must leave events, frames and input to the
    /// runner: a call of [`Engine::poll_event`] hides events from
    /// [`report`](Self::report), one of [`Engine::poll_transmit`] drops frames
    /// that the phone needs, and one of [`Engine::receive`] mixes bytes into
    /// its stream. Each session has a new engine, so state such as
    /// [`Engine::set_driving_restricted`] must be applied to every one, in
    /// [`engine`](Self::engine) or here. The default does nothing.
    ///
    /// Satisfies: F-09, F-10, DS-09
    fn drive(&mut self, engine: &mut Engine, now: Instant) {
        let _ = (engine, now);
    }

    /// Takes note of what happened. Should not block, because the session
    /// waits.
    fn report(&mut self, report: Report<'_>);
}

/// A failure that would repeat with every connection.
///
/// # Examples
///
/// ```
/// use aa_runtime::Fatal;
///
/// let fatal = Fatal::IncompatibleVersion { major: 6, minor: 1 };
/// assert!(fatal.to_string().contains("6.1"));
/// ```
///
/// Satisfies: F-07, DS-09
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Fatal {
    /// The phone reported that the versions are incompatible.
    IncompatibleVersion {
        /// Major version of the phone's response.
        major: u16,
        /// Minor version of the phone's response.
        minor: u16,
    },
    /// TLS failed twice in a row and no phone has accepted the head unit, as
    /// when the phone refuses the certificate.
    Tls(TlsError),
    /// [`Host::engine`] could not set up TLS.
    Setup(TlsError),
    /// The engine of [`Host::engine`] holds too few inbound bytes for the
    /// runner: a session would end when much data arrives at once. See
    /// [`Limits::max_inbound_bytes`](aa_core::Limits::max_inbound_bytes).
    InboundLimitTooSmall {
        /// The engine's limit, in bytes.
        limit: usize,
        /// The least that the runner needs, in bytes.
        needed: usize,
    },
}

impl fmt::Display for Fatal {
    /// Writes what went wrong.
    ///
    /// # Errors
    ///
    /// Those of the formatter.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::IncompatibleVersion { major, minor } => {
                write!(
                    f,
                    "the phone rejects the protocol version ({major}.{minor})"
                )
            }
            Self::Tls(error) => write!(f, "TLS failed before the phone accepted: {error}"),
            Self::Setup(error) => write!(f, "TLS cannot be set up: {error}"),
            Self::InboundLimitTooSmall { limit, needed } => write!(
                f,
                "the engine's inbound limit of {limit} bytes is below the {needed} the runner needs"
            ),
        }
    }
}

impl std::error::Error for Fatal {}

/// How one session ended.
enum End {
    /// The core closed it.
    Closed {
        /// Why.
        reason: CloseReason,
        /// Whether the phone had accepted the head unit.
        accepted: bool,
        /// Whether the link also refused a last frame without being closed.
        stuck: bool,
    },
    /// The transport failed.
    Lost {
        /// How.
        error: TransportError,
        /// Whether the phone had accepted the head unit.
        accepted: bool,
    },
}

/// Runs sessions, one after another, until `stop` is true or a failure would
/// repeat. On `stop` a running session says goodbye first.
///
/// Blocks the calling thread. Another thread ends it by setting `stop`, which
/// is seen within 100 ms, apart from the time inside [`Host`] methods, each
/// frame being written (5 s at most) and the goodbye (1 s at most).
///
/// # Thread safety
///
/// Runs wholly on the calling thread; `stop` is the only thing shared.
///
/// # Errors
///
/// [`Fatal`] if the phone rejects the version, if TLS cannot be set up, if TLS
/// fails twice in a row while no phone has accepted the head unit, or if the
/// engine's inbound limit is below 32 KiB. Other failures lead to
/// a new connection.
///
/// # Examples
///
/// ```no_run
/// use std::sync::atomic::AtomicBool;
/// use std::time::{Duration, Instant};
///
/// use aa_core::{Engine, HeadUnit, Limits, Tls, TlsError};
/// use aa_platform::{Transport, TransportError};
/// use aa_runtime::{Attempt, Host, Options, Report};
///
/// struct App {
///     tls: fn() -> Result<Box<dyn Tls>, TlsError>,
///     connect: fn() -> Result<Transport, TransportError>,
/// }
///
/// impl Host for App {
///     type Error = TransportError;
///
///     fn connect(&mut self, _: Attempt) -> Result<Transport, TransportError> {
///         (self.connect)()
///     }
///
///     fn engine(&mut self, now: Instant) -> Result<Engine, TlsError> {
///         let tls = (self.tls)()?;
///         Ok(Engine::new(Limits::default(), HeadUnit::default(), tls, now))
///     }
///
///     fn report(&mut self, report: Report<'_>) {
///         eprintln!("{report:?}");
///     }
/// }
///
/// # fn example(mut app: App) -> Result<(), aa_runtime::Fatal> {
/// let stop = AtomicBool::new(false);
/// aa_runtime::run(&mut app, Options::default(), &stop)
/// # }
/// ```
///
/// Satisfies: F-07, DS-09, Q-02
pub fn run<H: Host>(host: &mut H, options: Options, stop: &AtomicBool) -> Result<(), Fatal> {
    let stopped = || stop.load(Ordering::Relaxed);
    let mut attempt = Attempt::Recover;
    let max_pause = options.max_pause.max(MIN_PAUSE);
    let mut pause = options.first_pause;
    let mut history = History::default();
    while !stopped() {
        match host.connect(attempt) {
            Err(error) => host.report(Report::ConnectFailed(&error.to_string())),
            Ok(mut link) => {
                if stopped() {
                    break;
                }
                if attempt == Attempt::Recover {
                    discard_input(&mut link, stop);
                }
                let engine = host.engine(Instant::now()).map_err(Fatal::Setup)?;
                let limit = engine.limits().max_inbound_bytes;
                if limit < MIN_INBOUND_BYTES {
                    return Err(Fatal::InboundLimitTooSmall {
                        limit,
                        needed: MIN_INBOUND_BYTES,
                    });
                }
                let end = session(host, link, engine, stop);
                // What a session does while it is being stopped is no fault.
                if stopped() {
                    break;
                }
                let accepted;
                (attempt, accepted) = judge(host, end, &mut history)?;
                if accepted {
                    pause = options.first_pause;
                }
            }
        }
        if stopped() {
            break;
        }
        let wait = pause.clamp(MIN_PAUSE, max_pause);
        host.report(Report::Waiting(wait));
        sleep_unless(stop, wait);
        pause = wait.saturating_mul(2);
    }
    Ok(())
}

/// What earlier sessions say about whether a TLS failure would repeat.
#[derive(Default)]
struct History {
    /// Whether any phone has accepted the head unit.
    accepted: bool,
    /// Sessions in a row that TLS ended.
    tls_failures: u32,
}

/// Returns how to connect after `end`, and whether the phone had accepted the
/// head unit. Notes the session in `history`.
///
/// # Errors
///
/// [`Fatal`] if the failure would repeat.
fn judge(host: &mut impl Host, end: End, history: &mut History) -> Result<(Attempt, bool), Fatal> {
    Ok(match end {
        End::Lost { error, accepted } => {
            host.report(Report::LinkLost(&error));
            history.accepted |= accepted;
            history.tls_failures = 0;
            // A closed link is gone; a stuck one needs a reset.
            let attempt = match error {
                TransportError::Closed => Attempt::Fresh,
                _ => Attempt::Recover,
            };
            (attempt, accepted)
        }
        End::Closed {
            reason,
            accepted,
            stuck,
        } => {
            history.accepted |= accepted;
            if !matches!(reason, CloseReason::Tls(_)) {
                history.tls_failures = 0;
            }
            let attempt = match reason {
                CloseReason::IncompatibleVersion { major, minor } => {
                    return Err(Fatal::IncompatibleVersion { major, minor });
                }
                CloseReason::Tls(error) => {
                    history.tls_failures += 1;
                    if !history.accepted && history.tls_failures >= TLS_FAILURES {
                        return Err(Fatal::Tls(error));
                    }
                    Attempt::Recover
                }
                // The phone said it is done. After the host's own goodbye it
                // may still have sent data, which a new session must not get.
                CloseReason::PhoneGoodbye { .. } if !stuck => Attempt::Fresh,
                _ => Attempt::Recover,
            };
            (attempt, accepted)
        }
    })
}

/// Moves bytes between `link` and `engine` until one of them ends the session.
/// Drops both.
fn session(
    host: &mut impl Host,
    mut link: Transport,
    mut engine: Engine,
    stop: &AtomicBool,
) -> End {
    let mut buf = vec![0; READ_BYTES];
    let mut accepted = false;
    loop {
        if stop.load(Ordering::Relaxed) {
            // Does nothing once a goodbye was sent.
            engine.shutdown(Instant::now());
        }
        // Before the events, so that a session that this ends is seen now.
        host.drive(&mut engine, Instant::now());
        let mut closed = None;
        while let Some(event) = engine.poll_event() {
            host.report(Report::Event(&event));
            match event {
                Event::ServicesAdvertised => accepted = true,
                Event::Closed(reason) => closed = Some(reason),
                _ => {}
            }
        }
        // After `Closed`, frames such as the goodbye answer can still wait.
        let mut stuck = false;
        while let Some(frame) = engine.poll_transmit() {
            if let Err(error) = link.writer.write_all(&frame, WRITE_TIMEOUT) {
                if closed.is_some() {
                    stuck = !matches!(error, TransportError::Closed);
                    break;
                }
                return End::Lost { error, accepted };
            }
        }
        if let Some(reason) = closed {
            return End::Closed {
                reason,
                accepted,
                stuck,
            };
        }
        let now = Instant::now();
        let wait = engine.next_deadline().map_or(SESSION_WAIT, |deadline| {
            deadline
                .saturating_duration_since(now)
                .clamp(MIN_WAIT, SESSION_WAIT)
        });
        match link.reader.read(&mut buf, wait) {
            Ok(len) => engine.receive(&buf[..len], Instant::now()),
            Err(TransportError::Timeout) => engine.tick(Instant::now()),
            Err(error) => return End::Lost { error, accepted },
        }
    }
}

/// Reads and drops what an earlier session left in `link`, until it is quiet or
/// `stop` is true. A failure of the link shows again in the session that
/// follows.
fn discard_input(link: &mut Transport, stop: &AtomicBool) {
    let mut buf = vec![0; READ_BYTES];
    for _ in 0..DISCARD_READS {
        if stop.load(Ordering::Relaxed) || link.reader.read(&mut buf, POLL_INTERVAL).is_err() {
            break;
        }
    }
}

/// Sleeps for `pause`, or less once `stop` is true.
fn sleep_unless(stop: &AtomicBool, pause: Duration) {
    let start = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let Some(left) = pause.checked_sub(start.elapsed()).filter(|l| !l.is_zero()) else {
            break;
        };
        thread::sleep(left.min(POLL_INTERVAL));
    }
}
