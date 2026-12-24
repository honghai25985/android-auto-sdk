//! `aa-fake-phone`: the phone side of a session start, for tests without a
//! phone.
//!
//! The phone answers the version request, runs TLS as the server with a
//! certificate made at run time, accepts only the expected head unit
//! certificate and, after authentication complete, asks for the services.
//!
//! It shows that both sides of this project agree. It does not show that a
//! real phone behaves this way.
//!
//! Responsibilities: the phone's replies and the scripted faults.
//!
//! Does not own: a transport (TCP is not built yet) or the frame layout, which
//! `aa-core` defines.
//!
//! Dependencies: `aa-core`, `rustls` with the `ring` provider, `rcgen`.
//!
//! Constraints: no `unsafe` code; no I/O; for tests only.
//!
//! Protocol sources, unverified with a real phone: LIVI at `85a9bd2`
//! (`native/crates/livi-aa`) and aasdk at `046b3b3`.

#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::fmt;
use std::io::Write;
use std::sync::Arc;

use aa_core::CoreError;
use aa_core::wire::{
    Assembler, FLAG_ENCRYPTED, Frame, FrameDecoder, Message, encode_frame, fragments,
};
use rustls::client::danger::HandshakeSignatureValid;
use rustls::crypto::{CryptoProvider, ring};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    DigitallySignedStruct, DistinguishedName, ServerConfig, ServerConnection, SignatureScheme,
};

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
/// Version 6.1 and status 0, the response body that accepts (LIVI;
/// unverified).
const VERSION_ACCEPTED: [u8; 6] = [0, 6, 0, 1, 0, 0];
/// Version 6.1 and status `0xffff`, the body that refuses (LIVI; unverified).
const VERSION_REFUSED: [u8; 6] = [0, 6, 0, 1, 0xFF, 0xFF];
/// Buffer limit of the phone, in bytes; far above what a session start sends.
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
    /// The head unit sent bytes that break the frame layout.
    Protocol(CoreError),
    /// The head unit sent a message that the phone does not expect.
    UnexpectedMessage(u16),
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
    /// Whether authentication complete has arrived.
    authenticated: bool,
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
            tls: server(expected_certificate_der)?,
            decoder: FrameDecoder::new(LIMIT_BYTES),
            assembler: Assembler::new(LIMIT_BYTES),
            transmit: VecDeque::new(),
            authenticated: false,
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
        while let Some(frame) = self.decoder.next_frame().map_err(FakeError::Protocol)? {
            if let Some(message) = self.assembler.push(frame).map_err(FakeError::Protocol)? {
                self.answer(&message)?;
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

    /// Returns whether authentication complete has arrived.
    ///
    /// Satisfies: F-05, DS-03
    #[must_use]
    pub fn authenticated(&self) -> bool {
        self.authenticated
    }

    /// Replies to one message of the head unit.
    ///
    /// # Errors
    ///
    /// [`FakeError`] if the message or its TLS bytes are refused.
    fn answer(&mut self, message: &Message) -> Result<(), FakeError> {
        match message.id {
            VERSION_REQUEST => {
                let body = match self.script {
                    Script::Normal => VERSION_ACCEPTED,
                    Script::IncompatibleVersion => VERSION_REFUSED,
                };
                self.send(VERSION_RESPONSE, &body)
            }
            TLS_HANDSHAKE => self.handshake(&message.body),
            AUTH_COMPLETE if !self.tls.is_handshaking() && message.body == AUTH_OK => {
                self.authenticated = true;
                self.send_encrypted(SERVICE_DISCOVERY_REQUEST)
            }
            other => Err(FakeError::UnexpectedMessage(other)),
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
            self.send(TLS_HANDSHAKE, &output)?;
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
    fn send(&mut self, id: u16, body: &[u8]) -> Result<(), FakeError> {
        let mut message = id.to_be_bytes().to_vec();
        message.extend_from_slice(body);
        for fragment in fragments(&message) {
            self.queue(fragment.flags, fragment.total_len, fragment.chunk.to_vec())?;
        }
        Ok(())
    }

    /// Queues an encrypted message without a body on the control channel. It
    /// fits in one frame.
    ///
    /// # Errors
    ///
    /// [`FakeError`] if it cannot be encrypted or encoded.
    fn send_encrypted(&mut self, id: u16) -> Result<(), FakeError> {
        self.tls
            .writer()
            .write_all(&id.to_be_bytes())
            .map_err(tls_error)?;
        let payload = self.tls_output()?;
        for fragment in fragments(&id.to_be_bytes()) {
            self.queue(
                fragment.flags | FLAG_ENCRYPTED,
                fragment.total_len,
                payload.clone(),
            )?;
        }
        Ok(())
    }

    /// Encodes one control channel frame into the send queue.
    ///
    /// # Errors
    ///
    /// [`FakeError::Protocol`] if it cannot be encoded.
    fn queue(
        &mut self,
        flags: u8,
        total_len: Option<u32>,
        payload: Vec<u8>,
    ) -> Result<(), FakeError> {
        let frame = Frame {
            channel: 0,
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

/// Turns a TLS or I/O error into the phone's error.
fn tls_error(error: impl fmt::Display) -> FakeError {
    FakeError::Tls(error.to_string())
}

/// Returns a TLS 1.2 server with a new certificate that accepts only the
/// client certificate `expected_der`.
///
/// # Errors
///
/// [`FakeError::Setup`] if the certificate or the settings cannot be made.
fn server(expected_der: Vec<u8>) -> Result<ServerConnection, FakeError> {
    let setup = |error: &dyn fmt::Display| FakeError::Setup(error.to_string());
    let own =
        rcgen::generate_simple_self_signed(vec!["phone".to_owned()]).map_err(|e| setup(&e))?;
    let key = PrivateKeyDer::try_from(own.signing_key.serialize_der()).map_err(|e| setup(&e))?;
    // ring is deprecated for lacking post-quantum key exchange, which TLS 1.2
    // does not have.
    #[allow(deprecated)]
    let provider = ring::default_provider();
    let verifier = Arc::new(ExpectedHeadUnit {
        certificate: expected_der,
        provider: provider.clone(),
    });
    let config = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_protocol_versions(&[&rustls::version::TLS12])
        .map_err(|e| setup(&e))?
        .with_client_cert_verifier(verifier)
        .with_single_cert(vec![own.cert.der().clone()], key)
        .map_err(|e| setup(&e))?;
    ServerConnection::new(Arc::new(config)).map_err(|e| setup(&e))
}

/// Accepts one head unit certificate, from a client that holds its key.
#[derive(Debug)]
struct ExpectedHeadUnit {
    /// The DER bytes that the client must offer.
    certificate: Vec<u8>,
    /// Supplies the signature algorithms.
    provider: CryptoProvider,
}

impl ClientCertVerifier for ExpectedHeadUnit {
    /// Offers no hints.
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    /// Compares the offered certificate with the expected one.
    ///
    /// # Errors
    ///
    /// If they differ.
    fn verify_client_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        if end_entity.as_ref() != self.certificate {
            return Err(rustls::Error::General(
                "not the expected head unit certificate".to_owned(),
            ));
        }
        Ok(ClientCertVerified::assertion())
    }

    /// Checks that the client holds the key of its certificate.
    ///
    /// # Errors
    ///
    /// If the signature does not fit.
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        certificate: &CertificateDer<'_>,
        signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.provider.signature_verification_algorithms;
        rustls::crypto::verify_tls12_signature(message, certificate, signature, algorithms)
    }

    /// Refuses: TLS 1.3 is not offered.
    ///
    /// # Errors
    ///
    /// Always.
    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _certificate: &CertificateDer<'_>,
        _signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.3 is not offered".to_owned()))
    }

    /// Returns the schemes of the provider.
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}
