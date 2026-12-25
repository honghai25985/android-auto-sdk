//! The session state machine: version, TLS handshake, authentication and
//! service discovery.
//!
//! Responsibilities: the order of the session steps, the events to report and
//! their limit.
//!
//! Does not own: I/O, the transport, reading a clock, cryptography (see
//! [`Tls`]), the send queue (`transmit`), the deadlines (`liveness`) or the
//! services themselves.
//!
//! Dependencies: the `wire`, `tls`, `limits`, `config`, `messages`,
//! `transmit`, `liveness` and `error` modules.
//!
//! Constraints: no I/O and no operating system calls; single-threaded state.
//!
//! Protocol sources, unverified by this project: LIVI at `85a9bd2`
//! (`native/crates/livi-aa/src/session.rs` and `consts.rs`,
//! `livi-aa-proto/proto/control.proto`) and aasdk at `046b3b3`.

use std::collections::{BTreeSet, VecDeque};
use std::time::Instant;

use prost::Message as _;

use crate::liveness::Liveness;
use crate::messages::{ServiceDiscoveryResponse, ServiceEntry};
use crate::transmit::SendQueue;
use crate::wire::{Assembler, FLAG_ENCRYPTED, Frame, FrameDecoder, Message};
use crate::{CoreError, HeadUnit, Limits, Tls, TlsError};

/// Channel of the session's own messages (LIVI, aasdk; unverified).
const CONTROL_CHANNEL: u8 = 0;
/// Message ID of the version request (LIVI; unverified).
const VERSION_REQUEST: u16 = 1;
/// Message ID of the version response (LIVI; unverified).
const VERSION_RESPONSE: u16 = 2;
/// Message ID that carries TLS handshake bytes (LIVI; unverified).
const TLS_HANDSHAKE: u16 = 3;
/// Message ID of authentication complete (LIVI; unverified).
const AUTH_COMPLETE: u16 = 4;
/// Message ID of the service discovery request (LIVI; unverified).
const DISCOVERY_REQUEST: u16 = 5;
/// Message ID of the service discovery response (LIVI; unverified).
const DISCOVERY_RESPONSE: u16 = 6;
/// Protocol version the SDK asks for (LIVI; unverified).
const VERSION_MAJOR: u16 = 6;
/// Minor part of the requested version (LIVI; unverified).
const VERSION_MINOR: u16 = 1;
/// Version response status of an incompatible version (LIVI; unverified).
const VERSION_INCOMPATIBLE: u16 = 0xFFFF;
/// Body of authentication complete: protobuf field 1, `status`, is 0 for
/// success (LIVI; unverified).
const AUTH_OK: [u8; 2] = [0x08, 0x00];

/// Something the engine reports. Owns its data; holds no payload bytes.
///
/// Satisfies: F-04, F-05, DS-09
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Event {
    /// The phone accepted the version request.
    VersionAgreed {
        /// Major version of the phone's response.
        major: u16,
        /// Minor version of the phone's response.
        minor: u16,
    },
    /// The TLS handshake ended and authentication complete was queued.
    Authenticated,
    /// The phone asked for the services and the answer was queued.
    ServicesAdvertised,
    /// A message that the engine does not handle yet was ignored.
    Unhandled {
        /// Channel it arrived on.
        channel: u8,
        /// Message ID.
        id: u16,
        /// Length of its body, in bytes.
        len: usize,
    },
    /// The session ended. It is the last event.
    Closed(CloseReason),
}

/// Why a session ended. Holds no payload bytes.
///
/// Satisfies: F-04, F-05, DS-09
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CloseReason {
    /// The phone reported that the versions are incompatible.
    IncompatibleVersion {
        /// Major version of the phone's response.
        major: u16,
        /// Minor version of the phone's response.
        minor: u16,
    },
    /// The handshake or decryption failed.
    Tls(TlsError),
    /// The phone sent bytes that break the protocol.
    Protocol(CoreError),
    /// A message arrived in a state that does not expect it.
    UnexpectedMessage {
        /// Channel it arrived on.
        channel: u8,
        /// Message ID.
        id: u16,
    },
    /// Events or frames to send passed their limit, because the caller did
    /// not poll them.
    Overflow,
    /// The phone did not act in time.
    Timeout,
}

/// Where the session is.
// State machine: the states decide which message is valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// Waiting for the version response.
    Version,
    /// Exchanging TLS handshake messages.
    Handshake,
    /// Authentication complete was sent; messages are encrypted and the phone
    /// has to ask for the services.
    Discovery,
    /// The services are advertised.
    Running,
    /// Ended; input is ignored.
    Closed,
}

/// The protocol core: a state machine that performs no I/O.
///
/// Make one engine per connection. Pass the current time into
/// [`receive`](Self::receive) and [`tick`](Self::tick), and call `tick` no
/// later than [`next_deadline`](Self::next_deadline). Move the bytes of
/// [`poll_transmit`](Self::poll_transmit) to the phone and the phone's bytes
/// into [`receive`](Self::receive), and drain
/// [`poll_event`](Self::poll_event) after each call.
///
/// The engine owns its TLS connection and buffers and frees them on drop. It
/// has no callbacks and nothing to cancel.
///
/// # Thread safety
///
/// `Send`, not `Sync`. All mutation needs `&mut self`; no method blocks or
/// locks.
///
/// # Examples
///
/// ```
/// use std::time::Instant;
///
/// use aa_core::{Engine, HeadUnit, Limits, Tls, TlsError};
///
/// struct NoTls;
/// impl Tls for NoTls {
///     fn read_tls(&mut self, _: &[u8], _: &mut Vec<u8>) -> Result<(), TlsError> {
///         Ok(())
///     }
///     fn write_plaintext(&mut self, _: &[u8]) -> Result<(), TlsError> {
///         Ok(())
///     }
///     fn take_output(&mut self, _: &mut Vec<u8>) {}
///     fn is_handshaking(&self) -> bool {
///         true
///     }
/// }
///
/// let tls = Box::new(NoTls);
/// let mut engine = Engine::new(Limits::default(), HeadUnit::default(), tls, Instant::now());
/// // The first frame to send is the version request.
/// assert!(engine.poll_transmit().is_some());
/// assert_eq!(engine.poll_event(), None);
/// ```
///
/// Satisfies: DS-02, DS-09, Q-01, Q-02
pub struct Engine {
    /// Bounds fixed at construction.
    limits: Limits,
    /// The TLS connection of this session.
    tls: Box<dyn Tls>,
    /// Where the session is.
    state: State,
    /// Splits the input into frames.
    decoder: FrameDecoder,
    /// Joins frames into messages.
    assembler: Assembler,
    /// Encoded frames that wait to be sent.
    transmit: SendQueue,
    /// What to tell the phone about the head unit.
    head_unit: HeadUnit,
    /// The deadlines.
    liveness: Liveness,
    /// Events that wait to be polled.
    events: VecDeque<Event>,
}

impl Engine {
    /// Creates an engine for a new connection that started at `now`, and
    /// queues the version request. `tls` must be a new connection. Allocates;
    /// does not block.
    ///
    /// If the version request does not fit in the send limit, the engine is
    /// already closed with [`CloseReason::Overflow`].
    ///
    /// Satisfies: F-04, DS-09
    #[must_use]
    pub fn new(limits: Limits, head_unit: HeadUnit, tls: Box<dyn Tls>, now: Instant) -> Self {
        let mut engine = Self {
            limits,
            tls,
            state: State::Version,
            decoder: FrameDecoder::new(limits.max_inbound_bytes),
            assembler: Assembler::new(limits.max_message_bytes),
            transmit: SendQueue::new(limits.max_pending_transmit_bytes),
            head_unit,
            liveness: Liveness::new(now),
            events: VecDeque::new(),
        };
        let mut version = VERSION_MAJOR.to_be_bytes().to_vec();
        version.extend_from_slice(&VERSION_MINOR.to_be_bytes());
        if let Err(reason) = engine.send_plain(VERSION_REQUEST, &version) {
            engine.close(reason);
        }
        engine
    }

    /// Takes bytes from the phone, untrusted and split anywhere, and handles
    /// every frame they complete. After the session closed they are ignored.
    ///
    /// One call must not exceed the free space of the inbound buffer
    /// ([`Limits::max_inbound_bytes`]). Events can only be polled between
    /// calls, so pass at most 16 KiB per call: more can fill the event queue
    /// ([`Limits::max_pending_events`]) and close a healthy session.
    ///
    /// A failure closes the session and is reported as [`Event::Closed`].
    /// A deadline that passed by `now` closes the session first, see
    /// [`tick`](Self::tick). May allocate; never blocks.
    ///
    /// Satisfies: F-04, F-05, F-07, Q-01, DS-09
    pub fn receive(&mut self, bytes: &[u8], now: Instant) {
        self.tick(now);
        if self.state == State::Closed {
            return;
        }
        if let Err(reason) = self.handle_input(bytes) {
            self.close(reason);
        }
    }

    /// Acts on the time `now`: a deadline that passed closes the session with
    /// [`CloseReason::Timeout`]. Never blocks.
    ///
    /// Satisfies: F-07, DS-09
    pub fn tick(&mut self, now: Instant) {
        if self.state != State::Closed && self.liveness.expired(now) {
            self.close(CloseReason::Timeout);
        }
    }

    /// Returns when [`tick`](Self::tick) has to be called at the latest, or
    /// `None` if nothing is due. Never blocks.
    ///
    /// Satisfies: F-07, DS-09
    #[must_use]
    pub fn next_deadline(&self) -> Option<Instant> {
        match self.state {
            State::Closed => None,
            _ => self.liveness.next_deadline(),
        }
    }

    /// Returns the next frame to send, whole, or `None`. Never blocks.
    ///
    /// Satisfies: F-05, DS-09
    pub fn poll_transmit(&mut self) -> Option<Vec<u8>> {
        self.transmit.pop()
    }

    /// Returns the oldest waiting event, or `None`. Never blocks.
    ///
    /// Satisfies: F-05, DS-09
    pub fn poll_event(&mut self) -> Option<Event> {
        self.events.pop_front()
    }

    /// Buffers `bytes` and handles the frames they complete.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn handle_input(&mut self, bytes: &[u8]) -> Result<(), CloseReason> {
        self.decoder.push(bytes).map_err(CloseReason::Protocol)?;
        while self.state != State::Closed {
            let Some(frame) = self.decoder.next_frame().map_err(CloseReason::Protocol)? else {
                break;
            };
            self.handle_frame(frame)?;
        }
        Ok(())
    }

    /// Checks the encryption of `frame` against the state, decrypts it and
    /// handles the message it completes.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn handle_frame(&mut self, mut frame: Frame) -> Result<(), CloseReason> {
        let channel = frame.channel;
        let encrypted = frame.flags & FLAG_ENCRYPTED != 0;
        let authenticated = !matches!(self.state, State::Version | State::Handshake);
        if encrypted != authenticated {
            let error = if encrypted {
                CoreError::UnexpectedEncrypted { channel }
            } else {
                CoreError::UnexpectedPlaintext { channel }
            };
            return Err(CloseReason::Protocol(error));
        }
        if encrypted {
            let mut plaintext = Vec::new();
            self.tls
                .read_tls(&frame.payload, &mut plaintext)
                .map_err(CloseReason::Tls)?;
            frame.payload = plaintext;
        }
        match self.assembler.push(frame).map_err(CloseReason::Protocol)? {
            Some(message) => self.handle_message(&message),
            None => Ok(()),
        }
    }

    /// Handles one message as the state expects it.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn handle_message(&mut self, message: &Message) -> Result<(), CloseReason> {
        let Message {
            channel, id, body, ..
        } = message;
        let (channel, id) = (*channel, *id);
        match (self.state, channel, id) {
            (State::Version, CONTROL_CHANNEL, VERSION_RESPONSE) => self.on_version(body),
            (State::Handshake, CONTROL_CHANNEL, TLS_HANDSHAKE) => self.on_handshake(body),
            (State::Discovery, CONTROL_CHANNEL, DISCOVERY_REQUEST) => self.on_discovery(),
            (State::Running, CONTROL_CHANNEL, DISCOVERY_REQUEST) => {
                Err(CloseReason::UnexpectedMessage { channel, id })
            }
            (State::Discovery | State::Running, ..) => {
                self.report(Event::Unhandled {
                    channel,
                    id,
                    len: body.len(),
                });
                Ok(())
            }
            _ => Err(CloseReason::UnexpectedMessage { channel, id }),
        }
    }

    /// Checks the version response and starts the handshake.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn on_version(&mut self, body: &[u8]) -> Result<(), CloseReason> {
        // Major, minor and status; settings that may follow are ignored.
        let Some(
            &[
                major_high,
                major_low,
                minor_high,
                minor_low,
                status_high,
                status_low,
            ],
        ) = body.first_chunk()
        else {
            return Err(CloseReason::Protocol(CoreError::MalformedMessage {
                id: VERSION_RESPONSE,
            }));
        };
        let major = u16::from_be_bytes([major_high, major_low]);
        let minor = u16::from_be_bytes([minor_high, minor_low]);
        if u16::from_be_bytes([status_high, status_low]) == VERSION_INCOMPATIBLE {
            return Err(CloseReason::IncompatibleVersion { major, minor });
        }
        self.state = State::Handshake;
        self.send_tls_output()?;
        // Last, because a full queue closes the session and nothing may be
        // queued after that.
        self.report(Event::VersionAgreed { major, minor });
        Ok(())
    }

    /// Passes handshake bytes to TLS, sends its answer and, once the
    /// handshake ended, authentication complete.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn on_handshake(&mut self, body: &[u8]) -> Result<(), CloseReason> {
        let mut plaintext = Vec::new();
        self.tls
            .read_tls(body, &mut plaintext)
            .map_err(CloseReason::Tls)?;
        // The phone has nothing to say before authentication complete.
        if !plaintext.is_empty() {
            return Err(CloseReason::Protocol(CoreError::MalformedMessage {
                id: TLS_HANDSHAKE,
            }));
        }
        self.send_tls_output()?;
        if self.tls.is_handshaking() {
            return Ok(());
        }
        self.send_plain(AUTH_COMPLETE, &AUTH_OK)?;
        self.state = State::Discovery;
        self.report(Event::Authenticated);
        Ok(())
    }

    /// Sends the handshake bytes that TLS has ready, if any.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn send_tls_output(&mut self) -> Result<(), CloseReason> {
        let mut output = Vec::new();
        self.tls.take_output(&mut output);
        if output.is_empty() {
            return Ok(());
        }
        self.send_plain(TLS_HANDSHAKE, &output)
    }

    /// Answers the discovery request with the services of the head unit. The
    /// request is not read: it names the phone, which is personal data.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn on_discovery(&mut self) -> Result<(), CloseReason> {
        let body = discovery_response(&self.head_unit).encode_to_vec();
        self.send_encrypted(DISCOVERY_RESPONSE, &body)?;
        self.liveness.setup_done();
        self.state = State::Running;
        self.report(Event::ServicesAdvertised);
        Ok(())
    }

    /// Queues an unencrypted control message.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn send_plain(&mut self, id: u16, body: &[u8]) -> Result<(), CloseReason> {
        self.transmit.push_plain(CONTROL_CHANNEL, id, body)
    }

    /// Queues an encrypted control message.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn send_encrypted(&mut self, id: u16, body: &[u8]) -> Result<(), CloseReason> {
        let tls = self.tls.as_mut();
        self.transmit
            .push_encrypted(tls, CONTROL_CHANNEL, 0, id, body)
    }

    /// Queues `event`, or closes the session if the queue is full.
    fn report(&mut self, event: Event) {
        if self.events.len() >= self.limits.max_pending_events {
            self.close(CloseReason::Overflow);
        } else {
            self.events.push_back(event);
        }
    }

    /// Ends the session: drops buffered input and unsent frames, and reports
    /// `reason` once.
    fn close(&mut self, reason: CloseReason) {
        if self.state == State::Closed {
            return;
        }
        self.state = State::Closed;
        self.decoder = FrameDecoder::new(0);
        self.assembler = Assembler::new(0);
        self.transmit.clear();
        self.events.push_back(Event::Closed(reason));
    }
}

/// Returns the discovery response of `head_unit`.
fn discovery_response(head_unit: &HeadUnit) -> ServiceDiscoveryResponse {
    let text = |value: &str| (!value.is_empty()).then(|| value.to_owned());
    // Channel 0 carries the control messages, and an ID counts once.
    let mut seen = BTreeSet::from([CONTROL_CHANNEL]);
    let services = head_unit
        .services
        .iter()
        .filter(|service| seen.insert(service.id))
        .map(|service| ServiceEntry {
            id: i32::from(service.id),
        })
        .collect();
    ServiceDiscoveryResponse {
        services,
        manufacturer: text(&head_unit.manufacturer),
        model: text(&head_unit.model),
        model_year: text(&head_unit.model_year),
        vehicle_id: text(&head_unit.vehicle_id),
        driver_position: Some(i32::from(head_unit.right_hand_drive)),
        head_unit_make: text(&head_unit.make),
        head_unit_model: text(&head_unit.head_unit_model),
        software_build: text(&head_unit.software_build),
        software_version: text(&head_unit.software_version),
        display_name: text(&head_unit.display_name),
    }
}
