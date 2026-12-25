//! `aa-fake-phone`: the phone side of a session, for tests without a phone.
//!
//! The phone answers the version request, runs TLS as the server with a
//! certificate made at run time, accepts only the expected head unit
//! certificate, asks for the services, opens channels, exchanges messages,
//! answers pings and says or answers goodbye. It refuses a wrong channel,
//! encryption flag or version.
//!
//! It shows that both sides of this project agree. It does not show that a
//! real phone behaves this way.
//!
//! Responsibilities: the phone's messages and replies, the scripted faults,
//! projecting a stream (see `projection`) and moving the messages over a
//! connection that the caller opened.
//!
//! Does not own: opening connections, the frame layout, which `aa-core`
//! defines, or the TLS server settings (see `verifier`).
//!
//! Dependencies: `aa-core`, `rustls` with the `ring` provider, `rcgen`,
//! `prost`.
//!
//! Constraints: no `unsafe` code; only [`serve`] does I/O; for tests only.
//!
//! Protocol sources, unverified with a real phone: LIVI at `85a9bd2`
//! (`native/crates/livi-aa`) and aasdk at `046b3b3`.

#![forbid(unsafe_code)]

mod projection;
mod verifier;

use std::collections::{BTreeSet, VecDeque};
use std::fmt;
use std::io::{self, Read, Write};
use std::time::{Duration, Instant};

use aa_core::CoreError;
use aa_core::wire::{
    Assembler, FLAG_CONTROL, FLAG_ENCRYPTED, Frame, FrameDecoder, Message, encode_frame, fragments,
};
use rustls::ServerConnection;

/// Message ID of the version request (LIVI; unverified).
const VERSION_REQUEST: u16 = 1;
/// Message ID of the version response (LIVI; unverified).
const VERSION_RESPONSE: u16 = 2;
/// Message ID that carries TLS handshake bytes (LIVI; unverified).
const TLS_HANDSHAKE: u16 = 3;
/// Message ID of authentication complete (LIVI; unverified).
const AUTH_COMPLETE: u16 = 4;
/// Body of authentication complete that reports success: protobuf field 1,
/// status 0 (LIVI; unverified).
const AUTH_OK: [u8; 2] = [0x08, 0x00];
/// Message ID of the service discovery request (LIVI; unverified).
const SERVICE_DISCOVERY_REQUEST: u16 = 5;
/// Message ID of the service discovery response (LIVI; unverified).
const SERVICE_DISCOVERY_RESPONSE: u16 = 6;
/// Message ID of a channel open request (LIVI; unverified).
const CHANNEL_OPEN_REQUEST: u16 = 7;
/// Message ID of a ping request (LIVI; unverified).
const PING_REQUEST: u16 = 11;
/// Message ID of a ping response (LIVI; unverified).
const PING_RESPONSE: u16 = 12;
/// Message ID of a goodbye request (LIVI; unverified).
const GOODBYE_REQUEST: u16 = 15;
/// Message ID of a goodbye response (LIVI; unverified).
const GOODBYE_RESPONSE: u16 = 16;
/// Body of the phone's goodbye: protobuf field 1, `reason`, is 1 for a
/// selection of the user (LIVI; unverified).
const USER_SELECTION: [u8; 2] = [0x08, 0x01];
/// The channel of the session's own messages (LIVI, aasdk; unverified).
const CONTROL_CHANNEL: u8 = 0;
/// The version that the head unit has to ask for, 6.1 (LIVI; unverified).
const VERSION_ASKED: [u8; 4] = [0, 6, 0, 1];
/// Version 6.1 and status 0, the response body that accepts (LIVI;
/// unverified).
const VERSION_ACCEPTED: [u8; 6] = [0, 6, 0, 1, 0, 0];
/// Version 6.1 and status `0xffff`, the body that refuses (LIVI; unverified).
const VERSION_REFUSED: [u8; 6] = [0, 6, 0, 1, 0xFF, 0xFF];
/// A plaintext message, which is never valid after authentication: the frame
/// of an unused message ID, 99, on the control channel.
const BAD_FRAME: [u8; 6] = [0, 3, 0, 2, 0, 99];
/// Bytes read from the connection at once by [`serve`]: the size of the
/// most data one TLS record carries. The decoder joins frames that are split.
const READ_BYTES: usize = 16 * 1024;
/// Longest silence of a head unit that a projecting phone waits out. A head
/// unit pings every 1.5 s, so this is long past a live one.
const SILENCE: Duration = Duration::from_secs(30);
/// Buffer limit of the phone, in bytes; far above what a test session sends.
const LIMIT_BYTES: usize = 1024 * 1024;

/// What the phone does.
///
/// # Examples
///
/// ```
/// use aa_fake_phone::{FakePhone, Script};
///
/// let phone = FakePhone::new(Vec::new(), Script::IncompatibleVersion)?;
/// assert!(!phone.authenticated());
/// # Ok::<(), aa_fake_phone::FakeError>(())
/// ```
///
/// Satisfies: I-05, DS-03
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Script {
    /// Behaves as expected.
    Normal,
    /// Refuses the protocol version.
    IncompatibleVersion,
    /// Behaves as expected up to service discovery, then answers nothing.
    Silent,
    /// Says goodbye as soon as it knows the services.
    Goodbye,
    /// Closes the connection as soon as it knows the services.
    Disconnect,
    /// Sends a frame that breaks the protocol as soon as it knows the
    /// services.
    BadFrame,
}

/// Why the phone gave up. `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use aa_fake_phone::{FakeError, FakePhone, Script};
///
/// let mut phone = FakePhone::new(Vec::new(), Script::Normal)?;
/// // A whole frame with the message ID 99, which the phone does not expect.
/// let refused = phone.receive(&[0, 3, 0, 2, 0, 99]);
/// assert_eq!(refused, Err(FakeError::UnexpectedMessage(99)));
/// # Ok::<(), FakeError>(())
/// ```
///
/// Satisfies: I-05, DS-03
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FakeError {
    /// The phone's own certificate or TLS settings could not be made.
    Setup(String),
    /// TLS failed, for example because the head unit certificate is not the
    /// expected one.
    Tls(String),
    /// The head unit sent bytes that break the frame layout, the encryption
    /// state or the requested version.
    Protocol(CoreError),
    /// The head unit sent a message that the phone does not expect.
    UnexpectedMessage(u16),
    /// The connection of [`serve`] failed.
    Io(io::ErrorKind),
    /// A stream to project has no access unit delimiter.
    Video,
}

impl fmt::Display for FakeError {
    /// Writes the reason.
    ///
    /// # Errors
    ///
    /// Returns the error of the formatter's sink.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Setup(reason) => write!(f, "fake phone setup failed: {reason}"),
            Self::Tls(reason) => write!(f, "TLS failed: {reason}"),
            Self::Protocol(error) => write!(f, "bad input: {error}"),
            Self::UnexpectedMessage(id) => write!(f, "unexpected message with ID {id}"),
            Self::Io(kind) => write!(f, "connection failed: {kind}"),
            Self::Video => f.write_str("the video has no access unit delimiter"),
        }
    }
}

impl std::error::Error for FakeError {}

/// A phone in memory. Move bytes between it and the head unit.
///
/// Owns its buffers and TLS connection. `Send`, not `Sync`; no method blocks.
///
/// # Examples
///
/// ```
/// use aa_fake_phone::{FakePhone, Script};
///
/// let mut phone = FakePhone::new(Vec::new(), Script::Normal)?;
/// // The phone waits for the head unit to speak first.
/// assert!(phone.poll_transmit().is_none());
/// # Ok::<(), aa_fake_phone::FakeError>(())
/// ```
///
/// Satisfies: I-05, DS-03
pub struct FakePhone {
    /// What to do.
    script: Script,
    /// The server side of TLS.
    tls: ServerConnection,
    /// Splits the input into frames.
    decoder: FrameDecoder,
    /// Joins frames into messages.
    assembler: Assembler,
    /// Frames that wait to be sent.
    transmit: VecDeque<Vec<u8>>,
    /// Channels the phone asked to open.
    channels: BTreeSet<u8>,
    /// Encrypted messages of the head unit that wait to be read.
    received: Vec<(u8, u16, Vec<u8>)>,
    /// Whether authentication complete has arrived.
    authenticated: bool,
    /// Whether the script has asked to close the connection.
    disconnected: bool,
    /// What to project, if the phone does.
    projection: Option<projection::Projection>,
}

impl FakePhone {
    /// Creates a phone that accepts only the head unit certificate
    /// `expected_certificate_der`, and makes its own certificate. Allocates.
    ///
    /// # Errors
    ///
    /// [`FakeError::Setup`] if the certificate or the TLS server cannot be
    /// made.
    ///
    /// Satisfies: I-05, F-05, DS-03
    pub fn new(expected_certificate_der: Vec<u8>, script: Script) -> Result<Self, FakeError> {
        Ok(Self {
            script,
            tls: verifier::server(expected_certificate_der)?,
            decoder: FrameDecoder::new(LIMIT_BYTES),
            assembler: Assembler::new(LIMIT_BYTES),
            transmit: VecDeque::new(),
            channels: BTreeSet::new(),
            received: Vec::new(),
            authenticated: false,
            disconnected: false,
            projection: None,
        })
    }

    /// Takes bytes from the head unit and queues the replies.
    ///
    /// # Errors
    ///
    /// [`FakeError`] on input that the phone refuses. Frames queued before,
    /// a TLS alert included, can still be polled.
    ///
    /// Satisfies: I-05, DS-03
    pub fn receive(&mut self, bytes: &[u8]) -> Result<(), FakeError> {
        self.decoder.push(bytes).map_err(FakeError::Protocol)?;
        while let Some(mut frame) = self.decoder.next_frame().map_err(FakeError::Protocol)? {
            self.decrypt(&mut frame)?;
            if let Some(message) = self.assembler.push(frame).map_err(FakeError::Protocol)? {
                self.answer(message)?;
            }
        }
        Ok(())
    }

    /// Returns the next frame to send, or `None`.
    ///
    /// Satisfies: I-05, DS-03
    pub fn poll_transmit(&mut self) -> Option<Vec<u8>> {
        self.transmit.pop_front()
    }

    /// Returns whether the script has closed the connection, which whoever
    /// moves the bytes then has to do.
    ///
    /// Satisfies: I-05, DS-03
    #[must_use]
    pub fn disconnected(&self) -> bool {
        self.disconnected
    }

    /// Returns whether authentication complete has arrived.
    ///
    /// Satisfies: F-05, DS-03
    #[must_use]
    pub fn authenticated(&self) -> bool {
        self.authenticated
    }

    /// Asks to open the channel of the service `id`. Call only after
    /// [`authenticated`](Self::authenticated) returns true.
    ///
    /// # Errors
    ///
    /// [`FakeError`] if the request cannot be encrypted or encoded.
    ///
    /// Satisfies: I-05, DS-03
    pub fn open_channel(&mut self, id: u8) -> Result<(), FakeError> {
        // Protobuf fields 1 (priority, 0) and 2 (service ID, a varint).
        let mut body = vec![0x08, 0x00, 0x10];
        if id < 0x80 {
            body.push(id);
        } else {
            body.extend_from_slice(&[id, 1]);
        }
        self.channels.insert(id);
        self.send_encrypted(id, FLAG_CONTROL, CHANNEL_OPEN_REQUEST, &body)
    }

    /// Sends a message of a service on `channel`. Call only
    /// after [`authenticated`](Self::authenticated) returns true.
    ///
    /// # Errors
    ///
    /// [`FakeError`] if it cannot be encrypted or framed.
    ///
    /// Satisfies: I-05, DS-03
    pub fn send(&mut self, channel: u8, id: u16, body: &[u8]) -> Result<(), FakeError> {
        self.send_encrypted(channel, 0, id, body)
    }

    /// Returns the encrypted messages of the head unit since the last call, as
    /// channel, message ID and body.
    ///
    /// Satisfies: I-05, DS-03
    pub fn received(&mut self) -> Vec<(u8, u16, Vec<u8>)> {
        std::mem::take(&mut self.received)
    }

    /// Replaces the payload of an encrypted frame by its plaintext.
    ///
    /// # Errors
    ///
    /// [`FakeError::Protocol`] if the frame is encrypted before authentication
    /// or plaintext after it, and [`FakeError::Tls`] if it cannot be
    /// decrypted.
    fn decrypt(&mut self, frame: &mut Frame) -> Result<(), FakeError> {
        let channel = frame.channel;
        let encrypted = frame.flags & FLAG_ENCRYPTED != 0;
        if encrypted != self.authenticated {
            let error = if encrypted {
                CoreError::UnexpectedEncrypted { channel }
            } else {
                CoreError::UnexpectedPlaintext { channel }
            };
            return Err(FakeError::Protocol(error));
        }
        if !encrypted {
            return Ok(());
        }
        let mut input = frame.payload.as_slice();
        let mut plaintext = Vec::new();
        while !input.is_empty() {
            if self.tls.read_tls(&mut input).map_err(tls_error)? == 0 {
                return Err(tls_error("input after the end of the connection"));
            }
            self.tls.process_new_packets().map_err(tls_error)?;
            match self.tls.reader().read_to_end(&mut plaintext) {
                Err(error) if error.kind() != io::ErrorKind::WouldBlock => {
                    return Err(tls_error(error));
                }
                _ => {}
            }
        }
        frame.payload = plaintext;
        Ok(())
    }

    /// Replies to one message of the head unit.
    ///
    /// # Errors
    ///
    /// [`FakeError`] if the message, its channel or its TLS bytes are refused.
    fn answer(&mut self, message: Message) -> Result<(), FakeError> {
        if self.authenticated {
            return self.answer_encrypted(message);
        }
        if message.channel != CONTROL_CHANNEL {
            return Err(FakeError::UnexpectedMessage(message.id));
        }
        match message.id {
            VERSION_REQUEST => self.answer_version(&message.body),
            TLS_HANDSHAKE => self.handshake(&message.body),
            AUTH_COMPLETE if !self.tls.is_handshaking() && message.body == AUTH_OK => {
                self.authenticated = true;
                self.send_encrypted(CONTROL_CHANNEL, 0, SERVICE_DISCOVERY_REQUEST, &[])
            }
            other => Err(FakeError::UnexpectedMessage(other)),
        }
    }

    /// Answers the version request.
    ///
    /// # Errors
    ///
    /// [`FakeError::Protocol`] if it does not ask for version 6.1.
    fn answer_version(&mut self, body: &[u8]) -> Result<(), FakeError> {
        if body != VERSION_ASKED {
            return Err(FakeError::Protocol(CoreError::MalformedMessage {
                id: VERSION_REQUEST,
            }));
        }
        let answer = match self.script {
            Script::IncompatibleVersion => VERSION_REFUSED,
            Script::Normal
            | Script::Silent
            | Script::Goodbye
            | Script::Disconnect
            | Script::BadFrame => VERSION_ACCEPTED,
        };
        self.send_plain(VERSION_RESPONSE, &answer)
    }

    /// Records a message sent after authentication and replies as the script
    /// says.
    ///
    /// # Errors
    ///
    /// [`FakeError`] if the message is not one the head unit sends on that
    /// channel.
    fn answer_encrypted(&mut self, message: Message) -> Result<(), FakeError> {
        let Message {
            channel, id, body, ..
        } = message;
        let expected = if channel == CONTROL_CHANNEL {
            matches!(
                id,
                SERVICE_DISCOVERY_RESPONSE
                    | PING_REQUEST
                    | PING_RESPONSE
                    | GOODBYE_REQUEST
                    | GOODBYE_RESPONSE
            )
        } else {
            self.channels.contains(&channel)
        };
        if !expected {
            return Err(FakeError::UnexpectedMessage(id));
        }
        let reply = match (self.script, channel, id) {
            (Script::Silent, ..) => None,
            (Script::Goodbye, CONTROL_CHANNEL, SERVICE_DISCOVERY_RESPONSE) => {
                Some((GOODBYE_REQUEST, USER_SELECTION.to_vec()))
            }
            // The answer to a ping is its own body.
            (_, CONTROL_CHANNEL, PING_REQUEST) => Some((PING_RESPONSE, body.clone())),
            (_, CONTROL_CHANNEL, GOODBYE_REQUEST) => Some((GOODBYE_RESPONSE, Vec::new())),
            _ => None,
        };
        if (channel, id) == (CONTROL_CHANNEL, SERVICE_DISCOVERY_RESPONSE) {
            match self.script {
                Script::Disconnect => self.disconnected = true,
                Script::BadFrame => self.transmit.push_back(BAD_FRAME.to_vec()),
                _ => {}
            }
        }
        if self.script != Script::Silent {
            self.project_on(channel, id, &body)?;
            if (channel, id) == (CONTROL_CHANNEL, SERVICE_DISCOVERY_RESPONSE) {
                self.open_projection()?;
            }
        }
        self.received.push((channel, id, body));
        match reply {
            Some((id, body)) => self.send_encrypted(CONTROL_CHANNEL, 0, id, &body),
            None => Ok(()),
        }
    }

    /// Feeds handshake bytes to TLS and queues its answer, an alert included.
    ///
    /// # Errors
    ///
    /// [`FakeError::Tls`] if TLS rejects the bytes.
    fn handshake(&mut self, mut input: &[u8]) -> Result<(), FakeError> {
        let mut result = Ok(());
        while result.is_ok() && !input.is_empty() {
            result = match self.tls.read_tls(&mut input) {
                // Nothing taken: the connection has ended.
                Ok(0) => Err(tls_error("input after the end of the connection")),
                Ok(_) => self.tls.process_new_packets().map(drop).map_err(tls_error),
                Err(error) => Err(tls_error(error)),
            };
        }
        let output = self.tls_output()?;
        if !output.is_empty() {
            self.send_plain(TLS_HANDSHAKE, &output)?;
        }
        result
    }

    /// Takes the bytes that TLS has ready.
    ///
    /// # Errors
    ///
    /// [`FakeError::Tls`] if they cannot be written out.
    fn tls_output(&mut self) -> Result<Vec<u8>, FakeError> {
        let mut output = Vec::new();
        while self.tls.wants_write() {
            self.tls.write_tls(&mut output).map_err(tls_error)?;
        }
        Ok(output)
    }

    /// Queues a plaintext message on the control channel.
    ///
    /// # Errors
    ///
    /// [`FakeError::Protocol`] if a frame cannot be encoded.
    fn send_plain(&mut self, id: u16, body: &[u8]) -> Result<(), FakeError> {
        let mut message = id.to_be_bytes().to_vec();
        message.extend_from_slice(body);
        for fragment in fragments(&message) {
            self.queue(
                CONTROL_CHANNEL,
                fragment.flags,
                fragment.total_len,
                fragment.chunk.to_vec(),
            )?;
        }
        Ok(())
    }

    /// Queues a message, each frame encrypted on its own. `flags` are added to
    /// those of every frame.
    ///
    /// # Errors
    ///
    /// [`FakeError`] if it cannot be encrypted or framed.
    fn send_encrypted(
        &mut self,
        channel: u8,
        flags: u8,
        id: u16,
        body: &[u8],
    ) -> Result<(), FakeError> {
        let mut message = id.to_be_bytes().to_vec();
        message.extend_from_slice(body);
        for fragment in fragments(&message) {
            self.tls
                .writer()
                .write_all(fragment.chunk)
                .map_err(tls_error)?;
            let payload = self.tls_output()?;
            self.queue(
                channel,
                fragment.flags | FLAG_ENCRYPTED | flags,
                // The plaintext length, as aasdk sends it and a phone states it
                // (TC-916).
                fragment.total_len,
                payload,
            )?;
        }
        Ok(())
    }

    /// Encodes one frame into the send queue.
    ///
    /// # Errors
    ///
    /// [`FakeError::Protocol`] if it cannot be encoded.
    fn queue(
        &mut self,
        channel: u8,
        flags: u8,
        total_len: Option<u32>,
        payload: Vec<u8>,
    ) -> Result<(), FakeError> {
        let frame = Frame {
            channel,
            flags,
            total_len,
            payload,
        };
        let mut wire = Vec::new();
        encode_frame(&frame, &mut wire).map_err(FakeError::Protocol)?;
        self.transmit.push_back(wire);
        Ok(())
    }
}

/// Speaks for `phone` on `stream`, a connection with a head unit, until the
/// head unit closes it or the script does. The caller then drops the stream.
///
/// Blocks on the stream. Set its read timeout to bound the wait for a head
/// unit that stays connected and quiet. A projecting phone sends 30 pictures a
/// second and reads in between: set the timeout to about 10 ms. Its expiry
/// then ends the call only after 30 seconds without input.
///
/// # Errors
///
/// [`FakeError`] if the phone refuses the input, after sending what it had
/// queued, such as a TLS alert, and [`FakeError::Io`] if the stream fails for
/// another reason than a reset by the head unit.
///
/// # Examples
///
/// ```no_run
/// use std::net::TcpListener;
///
/// use aa_fake_phone::{FakePhone, Script, serve};
///
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// let head_unit_certificate_der = Vec::new();
/// let (mut stream, _) = TcpListener::bind("127.0.0.1:5277")?.accept()?;
/// let mut phone = FakePhone::new(head_unit_certificate_der, Script::Normal)?;
/// serve(&mut phone, &mut stream)?;
/// # Ok(())
/// # }
/// ```
///
/// Satisfies: I-05, DS-03
pub fn serve(phone: &mut FakePhone, stream: &mut (impl Read + Write)) -> Result<(), FakeError> {
    let mut buf = vec![0; READ_BYTES];
    let mut refused = Ok(());
    // When the next picture is due.
    let mut due = Instant::now();
    let mut heard = Instant::now();
    loop {
        play_due(phone, &mut due)?;
        while let Some(frame) = phone.poll_transmit() {
            if let Err(error) = stream.write_all(&frame) {
                return refused.and(closed(&error));
            }
        }
        if phone.disconnected() || refused.is_err() {
            return refused;
        }
        match stream.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(len) => {
                heard = Instant::now();
                refused = phone.receive(&buf[..len]);
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            // Time for the next picture.
            Err(error)
                if phone.projection.is_some()
                    && heard.elapsed() < SILENCE
                    && matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
            Err(error) => return closed(&error),
        }
    }
}

/// Has a projecting `phone` queue its picture if the one `due` has come, and
/// moves `due` on.
///
/// # Errors
///
/// As [`FakePhone::play`].
fn play_due(phone: &mut FakePhone, due: &mut Instant) -> Result<(), FakeError> {
    let now = Instant::now();
    if !phone.projecting() || now < *due {
        return Ok(());
    }
    let picture = Duration::from_micros(projection::PICTURE_US);
    // From when it was due, so that late wake-ups do not add up; after a long
    // pause, from now, so that no burst follows.
    *due = (*due + picture).max(now.checked_sub(picture).unwrap_or(now));
    phone.play()
}

/// Judges a failure of the connection: a head unit that left is no fault.
///
/// # Errors
///
/// [`FakeError::Io`] for any other failure.
fn closed(error: &io::Error) -> Result<(), FakeError> {
    match error.kind() {
        io::ErrorKind::ConnectionReset | io::ErrorKind::BrokenPipe => Ok(()),
        kind => Err(FakeError::Io(kind)),
    }
}

/// Turns a TLS or I/O error into the phone's error.
fn tls_error(error: impl fmt::Display) -> FakeError {
    FakeError::Tls(error.to_string())
}
