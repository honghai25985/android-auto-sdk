//! `aa-tls`: the TLS client of a session, built on `rustls`.
//!
//! The head unit is the TLS client and speaks TLS 1.2 only. It offers the
//! certificate that the integrator supplies.
//!
//! Protocol sources, unverified with a real phone: the role, the version and
//! not verifying the phone come from LIVI at `85a9bd2`
//! (`native/crates/livi-aa/src/tls.rs`) and aasdk at `046b3b3`
//! (`src/Transport/SSLWrapper.cpp`, `src/Messenger/Cryptor.cpp`).
//!
//! # Security
//!
//! **The phone is not verified**: any server certificate is accepted, and its
//! handshake signature is not checked. The project has no trust anchor for
//! phones. The phone authenticates the head unit; the head unit does not
//! authenticate the phone, so the link does not resist an attacker in the
//! middle.
//!
//! Responsibilities: loading the credentials and implementing
//! [`aa_core::Tls`].
//!
//! Does not own: reading files, I/O or the framing of TLS bytes.
//!
//! Dependencies: `aa-core`, `rustls` with the `ring` provider.
//!
//! Constraints: no `unsafe` code; never writes or logs the key.

#![forbid(unsafe_code)]

use std::fmt;
use std::io::{self, Read, Write};
use std::net::Ipv4Addr;
use std::sync::Arc;

use aa_core::{Tls, TlsError};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::client::{ResolvesClientCert, Resumption};
use rustls::crypto::{CryptoProvider, ring};
use rustls::pki_types::pem::{self, PemObject};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, ServerName, UnixTime};
use rustls::sign::CertifiedKey;
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme};

/// Why the supplied credentials cannot be used. Holds no key bytes.
///
/// `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use aa_tls::{CredentialError, TlsClient};
///
/// let error = TlsClient::new(b"", b"").err();
/// assert_eq!(error, Some(CredentialError::NoCertificate));
/// ```
///
/// Satisfies: F-05, Q-04, DS-07
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CredentialError {
    /// The certificate input holds no PEM certificate.
    NoCertificate,
    /// The key input holds no unencrypted PEM private key. An encrypted key
    /// is not read.
    NoKey,
    /// The input is damaged, or the key type is not supported.
    Invalid(String),
}

impl fmt::Display for CredentialError {
    /// Writes the reason.
    ///
    /// # Errors
    ///
    /// Returns the error of the formatter's sink.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoCertificate => f.write_str("no certificate supplied"),
            Self::NoKey => f.write_str("no private key supplied"),
            Self::Invalid(reason) => write!(f, "unusable credentials: {reason}"),
        }
    }
}

impl std::error::Error for CredentialError {}

/// Loaded credentials, from which each session takes a new TLS connection.
///
/// It has no `Debug`, so that the key cannot be printed. `Send` and `Sync`.
///
/// # Examples
///
/// ```no_run
/// use std::time::Instant;
///
/// use aa_core::{Engine, HeadUnit, Limits};
/// use aa_tls::TlsClient;
///
/// let certificate = std::fs::read("head-unit.crt")?;
/// let key = std::fs::read("head-unit.key")?;
/// let client = TlsClient::new(&certificate, &key)?;
/// let tls = client.connect()?;
/// let engine = Engine::new(Limits::default(), HeadUnit::default(), tls, Instant::now());
/// # Ok::<(), Box<dyn std::error::Error>>(())
/// ```
///
/// Satisfies: F-05, DS-07, DS-09
pub struct TlsClient {
    /// Settings shared by all connections, the credentials included.
    config: Arc<ClientConfig>,
}

impl TlsClient {
    /// Loads a certificate chain, head unit certificate first, and its private
    /// key from PEM data, which the caller keeps. The certificate content and
    /// its match with the key are not checked; the phone rejects the handshake
    /// if they are wrong.
    ///
    /// # Errors
    ///
    /// [`CredentialError`] if either input is missing or unusable.
    ///
    /// Satisfies: F-05, Q-04, DS-07
    pub fn new(certificate_pem: &[u8], key_pem: &[u8]) -> Result<Self, CredentialError> {
        // PEM errors can quote the input, which may be the key, so they are
        // replaced by fixed text.
        let certificates = CertificateDer::pem_slice_iter(certificate_pem)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| CredentialError::Invalid("damaged certificate PEM".to_owned()))?;
        if certificates.is_empty() {
            return Err(CredentialError::NoCertificate);
        }
        let key = PrivateKeyDer::from_pem_slice(key_pem).map_err(|error| match error {
            pem::Error::NoItemsFound => CredentialError::NoKey,
            _ => CredentialError::Invalid("damaged key PEM".to_owned()),
        })?;
        // rustls deprecates ring for lacking post-quantum key exchange, which
        // exists only in TLS 1.3; this link is TLS 1.2. ring needs no cmake,
        // which keeps the cross and Yocto builds simple.
        #[allow(deprecated)]
        let provider = Arc::new(ring::default_provider());
        let signing_key = provider
            .key_provider
            .load_private_key(key)
            .map_err(|error| CredentialError::Invalid(error.to_string()))?;
        // A resolver offers the certificate as it is. The stricter built-in
        // path would parse it and can refuse old certificate versions.
        let identity = HeadUnit(Arc::new(CertifiedKey::new(certificates, signing_key)));
        let mut config = ClientConfig::builder_with_provider(Arc::clone(&provider))
            .with_protocol_versions(&[&rustls::version::TLS12])
            .map_err(|error| CredentialError::Invalid(error.to_string()))?
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(UnverifiedPhone(provider)))
            .with_client_cert_resolver(Arc::new(identity));
        // Every phone has the same placeholder name, so a resumed session
        // could be offered to a different phone.
        config.resumption = Resumption::disabled();
        Ok(Self {
            config: Arc::new(config),
        })
    }

    /// Returns a new connection with its first handshake bytes ready.
    ///
    /// # Errors
    ///
    /// [`TlsError`] if `rustls` cannot start a connection.
    ///
    /// Satisfies: F-05, DS-09
    pub fn connect(&self) -> Result<Box<dyn Tls>, TlsError> {
        // The phone has no host name. An IP address makes rustls send none.
        let name = ServerName::IpAddress(Ipv4Addr::UNSPECIFIED.into());
        let mut connection =
            ClientConnection::new(Arc::clone(&self.config), name).map_err(|e| failed(&e))?;
        // The caller bounds what it writes; a limit here would make large
        // writes fail.
        connection.set_buffer_limit(None);
        Ok(Box::new(Connection(connection)))
    }
}

/// Turns a library error into the core's error.
fn failed(error: &dyn fmt::Display) -> TlsError {
    TlsError {
        reason: error.to_string(),
    }
}

/// One `rustls` connection.
struct Connection(ClientConnection);

impl Tls for Connection {
    /// Feeds `input` to `rustls` and collects what it decrypts.
    ///
    /// # Errors
    ///
    /// [`TlsError`] if `rustls` rejects the bytes, the phone closed the TLS
    /// connection, or input follows its end.
    fn read_tls(&mut self, mut input: &[u8], plaintext: &mut Vec<u8>) -> Result<(), TlsError> {
        while !input.is_empty() {
            let taken = self.0.read_tls(&mut input).map_err(|e| failed(&e))?;
            if taken == 0 {
                return Err(failed(&"input after the end of the connection"));
            }
            let state = self.0.process_new_packets().map_err(|e| failed(&e))?;
            // Drained in the loop, because rustls bounds what it holds.
            match self.0.reader().read_to_end(plaintext) {
                Err(error) if error.kind() != io::ErrorKind::WouldBlock => {
                    return Err(failed(&error));
                }
                _ => {}
            }
            // No more data can follow, so waiting for it would never end.
            // shortcut: rustls ignores a warning-level close during the
            // handshake; the setup timeout of the session (not built yet) has
            // to end that case.
            if state.peer_has_closed() {
                return Err(failed(&"the phone closed the TLS connection"));
            }
        }
        Ok(())
    }

    /// Encrypts `plaintext` into the waiting TLS bytes.
    ///
    /// # Errors
    ///
    /// [`TlsError`] while the handshake runs, or if `rustls` cannot write.
    fn write_plaintext(&mut self, plaintext: &[u8]) -> Result<(), TlsError> {
        // rustls would keep early data for later instead of refusing it.
        if self.0.is_handshaking() {
            return Err(failed(&"the handshake has not ended"));
        }
        self.0.writer().write_all(plaintext).map_err(|e| failed(&e))
    }

    /// Moves the waiting TLS bytes to `out`.
    fn take_output(&mut self, out: &mut Vec<u8>) {
        // Writing into a `Vec` cannot fail; the check only ends the loop.
        while self.0.wants_write() && self.0.write_tls(out).is_ok() {}
    }

    /// Returns whether the handshake is still running.
    fn is_handshaking(&self) -> bool {
        self.0.is_handshaking()
    }
}

/// Offers the head unit certificate, whatever the phone asks for.
#[derive(Debug)]
struct HeadUnit(Arc<CertifiedKey>);

impl ResolvesClientCert for HeadUnit {
    /// Returns the one identity.
    fn resolve(
        &self,
        _root_hint_subjects: &[&[u8]],
        _schemes: &[SignatureScheme],
    ) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0))
    }

    /// There is always a certificate.
    fn has_certs(&self) -> bool {
        true
    }
}

/// Accepts any phone, see the crate documentation.
#[derive(Debug)]
struct UnverifiedPhone(Arc<CryptoProvider>);

impl ServerCertVerifier for UnverifiedPhone {
    /// Accepts without looking at the certificate.
    ///
    /// # Errors
    ///
    /// None.
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    /// Accepts without checking the signature.
    ///
    /// # Errors
    ///
    /// None.
    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _certificate: &CertificateDer<'_>,
        _signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    /// Accepts without checking; TLS 1.3 is not offered.
    ///
    /// # Errors
    ///
    /// None.
    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _certificate: &CertificateDer<'_>,
        _signature: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    /// Returns the schemes of the provider.
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}
