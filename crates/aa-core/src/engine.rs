//! The session state machine: version, TLS handshake, authentication, service
//! discovery, the channels, ping and goodbye.
//!
//! Responsibilities: the order of the session steps, which channels are open,
//! the events to report and their limits.
//!
//! Does not own: I/O, the transport, reading a clock, cryptography (see
//! [`Tls`]), the send queue (`transmit`), the deadlines (`liveness`) or the
//! protocols of the services (the `services`, `controls` and `audio`
//! submodules).
//!
//! Dependencies: the `wire`, `tls`, `limits`, `config`, `messages`,
//! `transmit`, `liveness`, `error`, `services`, `controls` and `audio`
//! modules.
//!
//! Constraints: no I/O and no operating system calls; single-threaded state.
//!
//! Protocol sources, unverified by this project: LIVI at `85a9bd2`
//! (`native/crates/livi-aa/src/session.rs` and `consts.rs`,
//! `livi-aa-proto/proto/control.proto`) and aasdk at `046b3b3`.

mod audio;
mod controls;
mod services;

pub use controls::{TouchAction, TouchPointer};

use std::collections::{BTreeSet, VecDeque};
use std::fmt;
use std::time::Instant;

use prost::Message as _;

use crate::AudioStream;
use crate::liveness::Liveness;
use crate::messages::{
    ByeByeRequest, ByeByeResponse, ChannelOpenRequest, ChannelOpenResponse, PingRequest,
    PingResponse, ServiceDiscoveryResponse,
};
use crate::transmit::{Header, SendQueue};
use crate::wire::{
    Assembler, FLAG_CONTROL, FLAG_ENCRYPTED, FLAG_LAST, Frame, FrameDecoder, Message,
};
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
/// Message ID of a channel open request (LIVI; unverified).
const CHANNEL_OPEN_REQUEST: u16 = 7;
/// Message ID of a channel open response (LIVI; unverified).
const CHANNEL_OPEN_RESPONSE: u16 = 8;
/// Message ID of a channel close notification (`control.proto` of LIVI at
/// `85a9bd2`). That it comes on the channel that closes, with the control flag
/// as the open request does, is unverified.
const CHANNEL_CLOSE: u16 = 9;
/// Message ID of a ping request (LIVI; unverified).
const PING_REQUEST: u16 = 11;
/// Message ID of a ping response (LIVI; unverified).
const PING_RESPONSE: u16 = 12;
/// Message ID of a navigation focus request (LIVI at `85a9bd2`; unverified).
const NAVIGATION_FOCUS_REQUEST: u16 = 13;
/// Message ID of an audio focus request (LIVI at `85a9bd2`; unverified).
const AUDIO_FOCUS_REQUEST: u16 = 18;
/// Message ID of a goodbye request (LIVI; unverified).
const GOODBYE_REQUEST: u16 = 15;
/// Message ID of a goodbye response (LIVI; unverified).
const GOODBYE_RESPONSE: u16 = 16;
/// Goodbye reason of a selection by the user (LIVI; unverified).
const REASON_USER_SELECTION: i32 = 1;
/// Channel open status of success (LIVI; unverified).
const STATUS_SUCCESS: i32 = 0;
/// Protocol version the SDK asks for (LIVI; unverified).
const VERSION_MAJOR: u16 = 6;
/// Minor part of the requested version (LIVI; unverified).
const VERSION_MINOR: u16 = 1;
/// Version response status of an incompatible version (LIVI; unverified).
const VERSION_INCOMPATIBLE: u16 = 0xFFFF;
/// Body of authentication complete: protobuf field 1, `status`, is 0 for
/// success (LIVI; unverified).
const AUTH_OK: [u8; 2] = [0x08, 0x00];

/// What the phone holds of the audio focus.
///
/// Plain data: `Copy`, `Send` and `Sync`.
///
/// Satisfies: F-11
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AudioFocus {
    /// Held for good: the caller's own sound should stop.
    Gain,
    /// Held for a while.
    Transient,
    /// Held for a while, and other sound may go on quietly.
    MayDuck,
    /// Not held.
    Released,
}

/// Something the engine reports. Owns its data.
///
/// `Debug` prints the length of a message body or of video data, never its
/// bytes, so that a log of events holds no audio, video or personal data.
///
/// Satisfies: F-03, F-04, F-05, Q-04, DS-09, F-08, DS-10
#[derive(Clone, PartialEq, Eq)]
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
    /// The phone opened the channel of a service. It may close it and open it
    /// again; [`send_message`](Engine::send_message) fails in between.
    ChannelOpened {
        /// Number of the channel and of the service.
        channel: u8,
    },
    /// A message for the service of an open channel that the caller runs.
    Message {
        /// Channel it arrived on.
        channel: u8,
        /// Message ID, of the service's own numbering.
        id: u16,
        /// Bytes after the ID, untrusted.
        body: Vec<u8>,
    },
    /// The phone started the video stream. A repeated start is not reported.
    VideoStarted {
        /// Channel of the video service.
        channel: u8,
    },
    /// Encoded video, H.264 with start codes as the phone sent it (unverified).
    VideoData {
        /// Channel of the video service.
        channel: u8,
        /// Time the phone gave the data, in microseconds on its own clock, or
        /// `None` for codec configuration.
        timestamp_us: Option<u64>,
        /// The data, untrusted.
        data: Vec<u8>,
    },
    /// The phone stopped the video stream. Reported once for each
    /// [`VideoStarted`](Self::VideoStarted) while the session lasts;
    /// [`Closed`](Self::Closed) also ends a running stream.
    VideoStopped {
        /// Channel of the video service.
        channel: u8,
    },
    /// The phone asked who shows the screen. The engine has answered with who
    /// does, which [`Engine::set_video_focus`] changes.
    VideoFocusRequested {
        /// Channel of the video service.
        channel: u8,
        /// Whether the phone asked for the head unit's own screen.
        native: bool,
    },
    /// The phone started an audio stream. A repeated start is not reported.
    AudioStarted {
        /// Channel of the audio service.
        channel: u8,
        /// What it plays.
        stream: AudioStream,
    },
    /// Audio as the phone sent it: samples in the format of `stream`.
    AudioData {
        /// Channel of the audio service.
        channel: u8,
        /// What it plays.
        stream: AudioStream,
        /// Time the phone gave the data, in microseconds on its own clock, or
        /// `None` for codec configuration.
        timestamp_us: Option<u64>,
        /// The data, untrusted.
        data: Vec<u8>,
    },
    /// The phone stopped an audio stream. Reported once for each
    /// [`AudioStarted`](Self::AudioStarted) while the session lasts.
    AudioStopped {
        /// Channel of the audio service.
        channel: u8,
        /// What it played.
        stream: AudioStream,
    },
    /// The phone asked for or gave back the audio focus. The engine has granted
    /// it.
    AudioFocusChanged {
        /// What the phone holds now.
        focus: AudioFocus,
    },
    /// The phone opened the microphone: record, and send the sound with
    /// [`Engine::send_microphone`], until
    /// [`MicrophoneClosed`](Self::MicrophoneClosed) or
    /// [`Closed`](Self::Closed).
    MicrophoneOpened {
        /// Channel of the microphone.
        channel: u8,
    },
    /// The phone closed the microphone: stop recording.
    MicrophoneClosed {
        /// Channel of the microphone.
        channel: u8,
    },
    /// A message that the engine does not handle yet was ignored.
    Unhandled {
        /// Channel it arrived on.
        channel: u8,
        /// Message ID.
        id: u16,
        /// Length of its body, in bytes.
        len: usize,
    },
    /// The session ended. It is the last event. Frames may still wait, such as
    /// a goodbye answer or a TLS alert: send what
    /// [`Engine::poll_transmit`] returns before closing the connection.
    Closed(CloseReason),
}

impl fmt::Debug for Event {
    /// Writes the event without the bytes of a message body.
    ///
    /// # Errors
    ///
    /// Those of the formatter.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::VersionAgreed { major, minor } => f
                .debug_struct("VersionAgreed")
                .field("major", major)
                .field("minor", minor)
                .finish(),
            Self::Authenticated => f.write_str("Authenticated"),
            Self::ServicesAdvertised => f.write_str("ServicesAdvertised"),
            Self::ChannelOpened { channel } => f
                .debug_struct("ChannelOpened")
                .field("channel", channel)
                .finish(),
            Self::Message { channel, id, body } => f
                .debug_struct("Message")
                .field("channel", channel)
                .field("id", id)
                .field("len", &body.len())
                .finish(),
            Self::VideoStarted { channel } => f
                .debug_struct("VideoStarted")
                .field("channel", channel)
                .finish(),
            Self::VideoData {
                channel,
                timestamp_us,
                data,
            } => f
                .debug_struct("VideoData")
                .field("channel", channel)
                .field("timestamp_us", timestamp_us)
                .field("len", &data.len())
                .finish(),
            Self::VideoStopped { channel } => f
                .debug_struct("VideoStopped")
                .field("channel", channel)
                .finish(),
            Self::VideoFocusRequested { channel, native } => f
                .debug_struct("VideoFocusRequested")
                .field("channel", channel)
                .field("native", native)
                .finish(),
            Self::AudioStarted { channel, stream } => f
                .debug_struct("AudioStarted")
                .field("channel", channel)
                .field("stream", stream)
                .finish(),
            Self::AudioData {
                channel,
                stream,
                timestamp_us,
                data,
            } => f
                .debug_struct("AudioData")
                .field("channel", channel)
                .field("stream", stream)
                .field("timestamp_us", timestamp_us)
                .field("len", &data.len())
                .finish(),
            Self::AudioStopped { channel, stream } => f
                .debug_struct("AudioStopped")
                .field("channel", channel)
                .field("stream", stream)
                .finish(),
            Self::AudioFocusChanged { focus } => f
                .debug_struct("AudioFocusChanged")
                .field("focus", focus)
                .finish(),
            Self::MicrophoneOpened { channel } => f
                .debug_struct("MicrophoneOpened")
                .field("channel", channel)
                .finish(),
            Self::MicrophoneClosed { channel } => f
                .debug_struct("MicrophoneClosed")
                .field("channel", channel)
                .finish(),
            Self::Unhandled { channel, id, len } => f
                .debug_struct("Unhandled")
                .field("channel", channel)
                .field("id", id)
                .field("len", len)
                .finish(),
            Self::Closed(reason) => f.debug_tuple("Closed").field(reason).finish(),
        }
    }
}

/// Why [`Engine::send_message`], [`Engine::send_touch`],
/// [`Engine::send_key`], [`Engine::send_rotary`] or [`Engine::set_sensor`] did
/// not queue a message.
///
/// Satisfies: F-03, F-09, F-14, F-15, DS-09, DS-10
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SendError {
    /// The channel is not open.
    ChannelNotOpen,
    /// The touch has no pointer or too many, names none of them as the one
    /// that changed, or lies outside the advertised size.
    InvalidTouch,
    /// The key is not one that the input service offers, or cannot be sent
    /// this way.
    KeyNotOffered,
    /// No sensor service offers this sensor.
    SensorNotOffered,
    /// A position or a fuel level is outside its range.
    InvalidSensor,
    /// The session ended, possibly because of this message (see the last
    /// [`Event::Closed`]), or is ending with a goodbye.
    Closed,
}

impl fmt::Display for SendError {
    /// Writes what went wrong.
    ///
    /// # Errors
    ///
    /// Those of the formatter.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::ChannelNotOpen => "the channel is not open",
            Self::InvalidTouch => "the touch is not valid",
            Self::KeyNotOffered => "the key is not offered",
            Self::SensorNotOffered => "the sensor is not offered",
            Self::InvalidSensor => "the sensor value is out of range",
            Self::Closed => "the session is closed",
        })
    }
}

impl std::error::Error for SendError {}

/// Why a session ended. Holds no payload bytes.
///
/// Satisfies: F-04, F-05, F-18, DS-09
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
    /// Events, their message bytes or frames to send passed their limit,
    /// because the caller did not poll them or sent too much.
    Overflow,
    /// One [`Engine::receive`] call passed more bytes than the engine can
    /// hold, see [`Limits::max_inbound_bytes`].
    InputTooLarge {
        /// The limit, in bytes.
        limit: usize,
        /// Length of the bytes that were passed.
        len: usize,
    },
    /// The phone did not act in time.
    Timeout,
    /// The phone said goodbye. The answer still waits to be sent.
    PhoneGoodbye {
        /// Reason the phone gave; 1 is a selection of the user.
        reason: i32,
    },
    /// The caller ended the session with [`Engine::shutdown`].
    LocalShutdown,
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
    /// A goodbye was sent; waiting for the answer.
    Closing,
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
    /// Sum of the message body and video data lengths in `events`.
    event_bytes: usize,
    /// The channels that the phone opened.
    open_channels: BTreeSet<u8>,
    /// What the services that the engine runs remember.
    services: services::State,
    /// When the session started; input times count from it.
    started: Instant,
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
            event_bytes: 0,
            open_channels: BTreeSet::new(),
            services: services::State::default(),
            started: now,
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
    /// Satisfies: F-04, F-05, F-07, F-18, Q-01, DS-09
    pub fn receive(&mut self, bytes: &[u8], now: Instant) {
        self.tick(now);
        if self.state == State::Closed {
            return;
        }
        if let Err(reason) = self.handle_input(bytes, now) {
            self.close(reason);
        }
    }

    /// Acts on the time `now`: a deadline that passed closes the session with
    /// [`CloseReason::Timeout`], and a running session queues a ping when one
    /// is due. May allocate; never blocks.
    ///
    /// Satisfies: F-07, DS-09
    pub fn tick(&mut self, now: Instant) {
        if self.state == State::Closed {
            return;
        }
        if self.liveness.expired(now) {
            // The phone need not answer a goodbye.
            self.close(if self.state == State::Closing {
                CloseReason::LocalShutdown
            } else {
                CloseReason::Timeout
            });
            return;
        }
        if let Some(timestamp_ns) = self.liveness.ping_due(now) {
            let ping = PingRequest { timestamp_ns }.encode_to_vec();
            if let Err(reason) = self.send_encrypted(PING_REQUEST, &ping) {
                self.close(reason);
            }
        }
    }

    /// Ends the session. After authentication the phone is told goodbye, and
    /// the session ends when it answers or one second after `now`; before, it
    /// ends at once. Either way [`CloseReason::LocalShutdown`] is reported,
    /// unless something else ends the session first: a deadline that passed by
    /// `now` counts first, see [`tick`](Self::tick). More calls do nothing.
    /// May allocate; never blocks.
    ///
    /// Satisfies: F-07, DS-09
    pub fn shutdown(&mut self, now: Instant) {
        self.tick(now);
        match self.state {
            State::Version | State::Handshake => self.close(CloseReason::LocalShutdown),
            State::Discovery | State::Running => {
                let request = ByeByeRequest {
                    reason: REASON_USER_SELECTION,
                };
                if let Err(reason) = self.send_encrypted(GOODBYE_REQUEST, &request.encode_to_vec())
                {
                    self.close(reason);
                    return;
                }
                self.state = State::Closing;
                self.liveness.closing(now);
            }
            State::Closing | State::Closed => {}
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

    /// Returns the limits that the engine was created with.
    ///
    /// Satisfies: Q-02, DS-09
    #[must_use]
    pub fn limits(&self) -> Limits {
        self.limits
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
        let event = self.events.pop_front()?;
        self.event_bytes -= held_bytes(&event);
        Some(event)
    }

    /// Queues the message `id` with `body` for the service of `channel`,
    /// encrypted and split into frames. Collect them with
    /// [`poll_transmit`](Self::poll_transmit). May allocate; never blocks.
    ///
    /// # Errors
    ///
    /// [`SendError::ChannelNotOpen`] before the phone opened `channel`, or after it
    /// closed it.
    /// [`SendError::Closed`] after the session ended, and if this message ends
    /// it, because it passes [`Limits::max_pending_transmit_bytes`] or cannot
    /// be encrypted.
    ///
    /// Satisfies: F-03, Q-02, DS-09
    pub fn send_message(&mut self, channel: u8, id: u16, body: &[u8]) -> Result<(), SendError> {
        if matches!(self.state, State::Closing | State::Closed) {
            return Err(SendError::Closed);
        }
        if !self.open_channels.contains(&channel) {
            return Err(SendError::ChannelNotOpen);
        }
        let tls = self.tls.as_mut();
        self.transmit
            .push_encrypted(
                tls,
                Header {
                    channel,
                    flags: 0,
                    id,
                },
                body,
            )
            .map_err(|reason| {
                self.close(reason);
                SendError::Closed
            })
    }

    /// Buffers `bytes`, which arrived at `now`, and handles the frames they
    /// complete.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn handle_input(&mut self, bytes: &[u8], now: Instant) -> Result<(), CloseReason> {
        // Too many bytes at once is the caller's doing, not the phone's.
        self.decoder.push(bytes).map_err(|error| match error {
            CoreError::InboundFull { limit, rejected } if rejected > limit => {
                CloseReason::InputTooLarge {
                    limit,
                    len: rejected,
                }
            }
            error => CloseReason::Protocol(error),
        })?;
        while self.state != State::Closed {
            let Some(frame) = self.decoder.next_frame().map_err(CloseReason::Protocol)? else {
                break;
            };
            self.handle_frame(frame, now)?;
        }
        Ok(())
    }

    /// Checks the encryption of `frame` against the state, decrypts it and
    /// handles the message it completes.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn handle_frame(&mut self, mut frame: Frame, now: Instant) -> Result<(), CloseReason> {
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
            // The message would be cut off where this frame should end it.
            if plaintext.is_empty() && frame.flags & FLAG_LAST != 0 {
                return Err(CloseReason::Protocol(CoreError::NoPlaintext { channel }));
            }
            frame.payload = plaintext;
        }
        match self.assembler.push(frame).map_err(CloseReason::Protocol)? {
            Some(message) => {
                self.handle_message(message)?;
                // After it, so that the discovery request starts the pings.
                self.liveness.heard(now);
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// Handles one message as the state expects it.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn handle_message(&mut self, message: Message) -> Result<(), CloseReason> {
        let Message {
            channel,
            flags,
            id,
            body,
        } = message;
        match (self.state, channel, id) {
            (
                State::Discovery | State::Running | State::Closing,
                CONTROL_CHANNEL,
                GOODBYE_REQUEST,
            ) => self.on_goodbye(&body),
            (State::Closing, CONTROL_CHANNEL, GOODBYE_RESPONSE) => {
                self.close(CloseReason::LocalShutdown);
                Ok(())
            }
            (State::Version, CONTROL_CHANNEL, VERSION_RESPONSE) => self.on_version(&body),
            (State::Handshake, CONTROL_CHANNEL, TLS_HANDSHAKE) => self.on_handshake(&body),
            (State::Discovery, CONTROL_CHANNEL, DISCOVERY_REQUEST) => self.on_discovery(),
            (State::Running, CONTROL_CHANNEL, DISCOVERY_REQUEST) => {
                Err(CloseReason::UnexpectedMessage { channel, id })
            }
            (State::Discovery | State::Running, CONTROL_CHANNEL, PING_REQUEST) => {
                self.on_ping(&body)
            }
            (State::Running, CONTROL_CHANNEL, AUDIO_FOCUS_REQUEST) => {
                self.on_audio_focus(id, &body)
            }
            (State::Running, CONTROL_CHANNEL, NAVIGATION_FOCUS_REQUEST) => {
                self.on_navigation_focus()
            }
            // The answer to a ping only shows that the phone is there, and
            // nothing else matters after our goodbye.
            (State::Running, CONTROL_CHANNEL, PING_RESPONSE) | (State::Closing, ..) => Ok(()),
            (State::Discovery | State::Running, CONTROL_CHANNEL, _) => {
                self.ignore(channel, id, body.len());
                Ok(())
            }
            (State::Running, ..) => self.on_channel_message(Message {
                channel,
                flags,
                id,
                body,
            }),
            _ => Err(CloseReason::UnexpectedMessage { channel, id }),
        }
    }

    /// Checks the version response and starts the handshake.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn on_version(&mut self, body: &[u8]) -> Result<(), CloseReason> {
        // Major, minor and status; settings may follow them.
        let Some((
            &[
                major_high,
                major_low,
                minor_high,
                minor_low,
                status_high,
                status_low,
            ],
            settings,
        )) = body.split_first_chunk()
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
        self.liveness.use_settings(settings);
        self.services.phone_major = major;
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

    /// Answers a ping of the phone with its timestamp.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn on_ping(&mut self, body: &[u8]) -> Result<(), CloseReason> {
        let ping = PingRequest::decode(body)
            .map_err(|_| CloseReason::Protocol(CoreError::MalformedMessage { id: PING_REQUEST }))?;
        let answer = PingResponse {
            timestamp_ns: ping.timestamp_ns,
        };
        self.send_encrypted(PING_RESPONSE, &answer.encode_to_vec())
    }

    /// Answers the phone's goodbye and ends the session. The answer stays to
    /// be sent.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn on_goodbye(&mut self, body: &[u8]) -> Result<(), CloseReason> {
        let request = ByeByeRequest::decode(body).map_err(|_| {
            CloseReason::Protocol(CoreError::MalformedMessage {
                id: GOODBYE_REQUEST,
            })
        })?;
        self.send_encrypted(GOODBYE_RESPONSE, &ByeByeResponse {}.encode_to_vec())?;
        self.finish(if self.state == State::Closing {
            CloseReason::LocalShutdown
        } else {
            CloseReason::PhoneGoodbye {
                reason: request.reason,
            }
        });
        Ok(())
    }

    /// Handles a message on a channel other than the control channel: the
    /// request that opens it, or a message for its service.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn on_channel_message(&mut self, message: Message) -> Result<(), CloseReason> {
        let Message {
            channel,
            flags,
            id,
            body,
        } = message;
        // The control flag tells control messages from those of the service,
        // whose IDs overlap.
        let control = flags & FLAG_CONTROL != 0;
        let open = self.open_channels.contains(&channel);
        match (open, control, id) {
            (false, true, CHANNEL_OPEN_REQUEST) => self.on_channel_open(channel, &body),
            (false, ..) | (true, true, CHANNEL_OPEN_REQUEST) => {
                Err(CloseReason::UnexpectedMessage { channel, id })
            }
            (true, true, CHANNEL_CLOSE) => {
                self.on_channel_close(channel, body.len());
                Ok(())
            }
            (true, true, _) => {
                self.ignore(channel, id, body.len());
                Ok(())
            }
            (true, false, _) => self.on_service_message(channel, id, body),
        }
    }

    /// Opens `channel` if the request names its registered service.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn on_channel_open(&mut self, channel: u8, body: &[u8]) -> Result<(), CloseReason> {
        let request = ChannelOpenRequest::decode(body).map_err(|_| {
            CloseReason::Protocol(CoreError::MalformedMessage {
                id: CHANNEL_OPEN_REQUEST,
            })
        })?;
        let registered = self.head_unit.services.iter().any(|s| s.id == channel);
        if !registered || request.service_id != i32::from(channel) {
            return Err(CloseReason::UnexpectedMessage {
                channel,
                id: CHANNEL_OPEN_REQUEST,
            });
        }
        let response = ChannelOpenResponse {
            status: STATUS_SUCCESS,
        };
        let tls = self.tls.as_mut();
        self.transmit.push_encrypted(
            tls,
            Header {
                channel,
                flags: FLAG_CONTROL,
                id: CHANNEL_OPEN_RESPONSE,
            },
            &response.encode_to_vec(),
        )?;
        self.open_channels.insert(channel);
        self.report(Event::ChannelOpened { channel });
        Ok(())
    }

    /// Closes `channel`, so that the phone can open it again, and ends what
    /// its service was doing. A service that the engine does not run is
    /// reported as not handled, with the `len` of the message body.
    fn on_channel_close(&mut self, channel: u8, len: usize) {
        self.open_channels.remove(&channel);
        if !self.end_service(channel) {
            self.ignore(channel, CHANNEL_CLOSE, len);
        }
    }

    /// Reports a message that is not handled.
    fn ignore(&mut self, channel: u8, id: u16, len: usize) {
        self.report(Event::Unhandled { channel, id, len });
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
        self.transmit.push_encrypted(
            tls,
            Header {
                channel: CONTROL_CHANNEL,
                flags: 0,
                id,
            },
            body,
        )
    }

    /// Queues `event`, or closes the session if the queue is full.
    fn report(&mut self, event: Event) {
        let bytes = held_bytes(&event);
        let free = self.limits.max_pending_event_bytes - self.event_bytes;
        if self.events.len() >= self.limits.max_pending_events || bytes > free {
            self.close(CloseReason::Overflow);
        } else {
            self.event_bytes += bytes;
            self.events.push_back(event);
        }
    }

    /// Ends the session because of `reason`: what waits to be sent is dropped.
    /// After a TLS failure it is kept instead and followed by the alert of
    /// TLS, which the phone could not read if earlier records were missing.
    fn close(&mut self, reason: CloseReason) {
        if self.state == State::Closed {
            return;
        }
        if matches!(reason, CloseReason::Tls(_)) {
            self.send_alert();
        } else {
            self.transmit.clear();
        }
        self.finish(reason);
    }

    /// Queues what TLS has to say after it failed. The session ends either
    /// way, so an alert that does not fit is left out.
    fn send_alert(&mut self) {
        let mut alert = Vec::new();
        self.tls.take_output(&mut alert);
        if alert.is_empty() {
            return;
        }
        // Best effort: see above.
        let _ = if self.state == State::Handshake {
            self.transmit
                .push_plain(CONTROL_CHANNEL, TLS_HANDSHAKE, &alert)
        } else {
            self.transmit.push_record(CONTROL_CHANNEL, alert)
        };
    }

    /// Marks the session ended and reports `reason`; the send queue stays.
    fn finish(&mut self, reason: CloseReason) {
        self.state = State::Closed;
        self.decoder = FrameDecoder::new(0);
        self.assembler = Assembler::new(0);
        self.events.push_back(Event::Closed(reason));
    }
}

/// Returns the bytes of phone data that `event` holds.
fn held_bytes(event: &Event) -> usize {
    match event {
        Event::Message { body, .. } => body.len(),
        Event::VideoData { data, .. } | Event::AudioData { data, .. } => data.len(),
        _ => 0,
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
        .map(|service| services::entry(*service))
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
