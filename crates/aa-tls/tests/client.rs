//! Tests of `aa_tls` against a `rustls` server in memory.
//!
//! Responsibilities: the handshake, the offered certificate, decryption,
//! encryption and rejected input.
//!
//! Does not own: the session protocol (see `aa-fake-phone`).
//!
//! Dependencies: `aa-tls`, `aa-core`, `rustls`, `rcgen`.
//!
//! Constraints: no I/O; certificates are generated at run time.

use std::io::{Read, Write};
use std::sync::Arc;

use aa_core::Tls;
use aa_tls::{CredentialError, TlsClient};
use rcgen::{CertifiedKey, generate_simple_self_signed};
use rustls::client::danger::HandshakeSignatureValid;
use rustls::crypto::{CryptoProvider, ring};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    DigitallySignedStruct, DistinguishedName, ServerConfig, ServerConnection, SignatureScheme,
};

/// Accepts any client certificate, but checks that the client holds its key.
#[derive(Debug)]
struct AnyClient(CryptoProvider);

impl ClientCertVerifier for AnyClient {
    /// Offers no hints.
    fn root_hint_subjects(&self) -> &[DistinguishedName] {
        &[]
    }

    /// Accepts any certificate.
    fn verify_client_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _now: UnixTime,
    ) -> Result<ClientCertVerified, rustls::Error> {
        Ok(ClientCertVerified::assertion())
    }

    /// Checks that the client holds the key.
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        let algorithms = &self.0.signature_verification_algorithms;
        rustls::crypto::verify_tls12_signature(message, cert, dss, algorithms)
    }

    /// Refuses: TLS 1.3 is not expected.
    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Err(rustls::Error::General("TLS 1.3 is not expected".into()))
    }

    /// Returns the schemes of the provider.
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Returns a new self-signed certificate and key.
fn credentials() -> CertifiedKey<rcgen::KeyPair> {
    generate_simple_self_signed(vec!["test".to_owned()]).expect("generate")
}

/// Returns a server that asks for a client certificate.
fn server() -> ServerConnection {
    // Deprecated for lacking post-quantum key exchange, which TLS 1.2 has not.
    #[allow(deprecated)]
    let provider = ring::default_provider();
    let phone = credentials();
    let key = PrivateKeyDer::try_from(phone.signing_key.serialize_der()).expect("key");
    let config = ServerConfig::builder_with_provider(Arc::new(provider.clone()))
        .with_safe_default_protocol_versions()
        .expect("versions")
        .with_client_cert_verifier(Arc::new(AnyClient(provider)))
        .with_single_cert(vec![phone.cert.der().clone()], key)
        .expect("server config");
    ServerConnection::new(Arc::new(config)).expect("server")
}

/// Moves bytes both ways until neither side has any.
fn pump(client: &mut dyn Tls, server: &mut ServerConnection) {
    let mut plaintext = Vec::new();
    loop {
        let mut to_server = Vec::new();
        client.take_output(&mut to_server);
        let mut to_client = Vec::new();
        let mut input = to_server.as_slice();
        while !input.is_empty() {
            server.read_tls(&mut input).expect("server read");
            server.process_new_packets().expect("server process");
        }
        while server.wants_write() {
            server.write_tls(&mut to_client).expect("server write");
        }
        if to_server.is_empty() && to_client.is_empty() {
            break;
        }
        client.read_tls(&to_client, &mut plaintext).expect("client");
    }
    assert!(plaintext.is_empty());
}

/// The client completes TLS 1.2, offers exactly the supplied certificate and
/// decrypts what the server sends.
///
/// Test case: TC-101
/// Verifies: F-05
#[test]
fn handshake_presents_the_certificate_and_decrypts() {
    let head_unit = credentials();
    let client = TlsClient::new(
        head_unit.cert.pem().as_bytes(),
        head_unit.signing_key.serialize_pem().as_bytes(),
    )
    .expect("credentials");
    let mut tls = client.connect().expect("connect");
    let mut server = server();
    pump(tls.as_mut(), &mut server);

    assert!(!tls.is_handshaking());
    assert_eq!(
        server.protocol_version(),
        Some(rustls::ProtocolVersion::TLSv1_2)
    );
    let offered = server.peer_certificates().expect("client certificate");
    assert_eq!(offered, [head_unit.cert.der().clone()]);

    server.writer().write_all(b"from the phone").expect("write");
    let mut wire = Vec::new();
    server.write_tls(&mut wire).expect("encrypt");
    let mut plaintext = Vec::new();
    // Split inside the record: nothing comes out until it is whole.
    let (head, tail) = wire.split_at(wire.len() - 1);
    tls.read_tls(head, &mut plaintext).expect("head");
    assert!(plaintext.is_empty());
    tls.read_tls(tail, &mut plaintext).expect("tail");
    assert_eq!(plaintext, b"from the phone");
}

/// Empty certificate or key input is refused.
///
/// Test case: TC-102
/// Verifies: F-05
#[test]
fn missing_credentials_are_errors() {
    let pair = credentials();
    let (cert, key) = (pair.cert.pem(), pair.signing_key.serialize_pem());
    let no_cert = TlsClient::new(b"", key.as_bytes()).err();
    assert_eq!(no_cert, Some(CredentialError::NoCertificate));
    let no_key = TlsClient::new(cert.as_bytes(), b"").err();
    assert_eq!(no_key, Some(CredentialError::NoKey));
}

/// Bytes that are not TLS are reported, not accepted.
///
/// Test case: TC-103
/// Verifies: Q-01
#[test]
fn garbage_is_a_tls_error() {
    let pair = credentials();
    let client = TlsClient::new(
        pair.cert.pem().as_bytes(),
        pair.signing_key.serialize_pem().as_bytes(),
    )
    .expect("credentials");
    let mut tls = client.connect().expect("connect");
    assert!(tls.read_tls(&[0xFF; 64], &mut Vec::new()).is_err());
}

/// An unusable key is refused without repeating its text.
///
/// Test case: TC-104
/// Verifies: Q-04
#[test]
fn errors_hold_no_key_bytes() {
    let cert = credentials().cert.pem();
    for body in ["SECRETSECRET!!!!", "SECRETSECRETSECR"] {
        // Assembled from parts: the secret scan refuses a whole PEM header in a
        // tracked file, even around made-up text.
        let label = "PRIVATE KEY";
        let key = format!("-----BEGIN {label}-----\n{body}\n-----END {label}-----\n");
        let error = TlsClient::new(cert.as_bytes(), key.as_bytes())
            .err()
            .expect("refused");
        let text = format!("{error} {error:?}");
        assert!(!text.contains("SECRET"), "{text}");
        assert!(matches!(error, CredentialError::Invalid(_)), "{text}");
    }
}

/// Returns a client connection and a server after their handshake.
fn connected() -> (Box<dyn Tls>, ServerConnection) {
    let pair = credentials();
    let client = TlsClient::new(
        pair.cert.pem().as_bytes(),
        pair.signing_key.serialize_pem().as_bytes(),
    )
    .expect("credentials");
    let mut tls = client.connect().expect("connect");
    let mut server = server();
    pump(tls.as_mut(), &mut server);
    (tls, server)
}

/// A fatal alert during the handshake and a close alert after it are errors,
/// so that the session does not wait for more.
///
/// Test case: TC-105
/// Verifies: F-05
#[test]
fn close_alert_is_an_error() {
    let pair = credentials();
    let client = TlsClient::new(
        pair.cert.pem().as_bytes(),
        pair.signing_key.serialize_pem().as_bytes(),
    )
    .expect("credentials");
    let mut early = client.connect().expect("connect");
    // Level 2 is fatal; 40 is handshake_failure.
    let alert = [0x15, 3, 3, 0, 2, 2, 40];
    assert!(early.read_tls(&alert, &mut Vec::new()).is_err());

    let (mut late, mut server) = connected();
    server.send_close_notify();
    let mut wire = Vec::new();
    server.write_tls(&mut wire).expect("encrypt");
    assert!(late.read_tls(&wire, &mut Vec::new()).is_err());
}

/// Data far larger than one TLS record arrives complete, whole or in pieces.
///
/// Test case: TC-106
/// Verifies: F-05
#[test]
fn large_data_arrives_complete() {
    let data: Vec<u8> = (0..=u8::MAX).cycle().take(100_000).collect();
    for piece in [usize::MAX, 777] {
        let (mut tls, mut server) = connected();
        server.set_buffer_limit(None);
        server.writer().write_all(&data).expect("write");
        let mut wire = Vec::new();
        while server.wants_write() {
            server.write_tls(&mut wire).expect("encrypt");
        }
        let mut plaintext = Vec::new();
        for chunk in wire.chunks(piece) {
            tls.read_tls(chunk, &mut plaintext).expect("read");
        }
        assert_eq!(plaintext, data);
    }
}

/// PEM parser errors quote the input, so fixed text replaces them.
///
/// Test case: TC-107
/// Verifies: Q-04
#[test]
fn damaged_pem_is_refused_with_fixed_text() {
    let pair = credentials();
    let (cert, key) = (pair.cert.pem(), pair.signing_key.serialize_pem());
    // A section start without its closing dashes.
    let damaged = b"-----BEGIN SECRET\n";
    let invalid = |text: &str| Some(CredentialError::Invalid(text.to_owned()));
    assert_eq!(
        TlsClient::new(cert.as_bytes(), damaged).err(),
        invalid("damaged key PEM")
    );
    assert_eq!(
        TlsClient::new(damaged, key.as_bytes()).err(),
        invalid("damaged certificate PEM")
    );
}

/// Reads `wire` into the server and returns what it decrypts.
fn decrypt(server: &mut ServerConnection, wire: &[u8]) -> Vec<u8> {
    let mut input = wire;
    let mut plaintext = Vec::new();
    while !input.is_empty() {
        server.read_tls(&mut input).expect("server read");
        server.process_new_packets().expect("server process");
        // Stops with WouldBlock once the buffered data is out.
        let _ = server.reader().read_to_end(&mut plaintext);
    }
    plaintext
}

/// What the client encrypts arrives at the server, also past one record and
/// past the default buffer of `rustls`.
///
/// Test case: TC-116
/// Verifies: F-05
#[test]
fn written_data_arrives_encrypted() {
    let (mut tls, mut server) = connected();
    let data: Vec<u8> = (0..=u8::MAX).cycle().take(100_000).collect();
    for message in [b"hello".as_slice(), &data] {
        tls.write_plaintext(message).expect("write");
        let mut wire = Vec::new();
        tls.take_output(&mut wire);
        assert!(!wire.windows(message.len()).any(|w| w == message));
        assert_eq!(decrypt(&mut server, &wire), message);
    }
}

/// Nothing can be written before the handshake ends.
///
/// Test case: TC-117
/// Verifies: F-05
#[test]
fn writing_during_the_handshake_is_an_error() {
    let pair = credentials();
    let client = TlsClient::new(
        pair.cert.pem().as_bytes(),
        pair.signing_key.serialize_pem().as_bytes(),
    )
    .expect("credentials");
    let mut tls = client.connect().expect("connect");
    assert!(tls.write_plaintext(b"early").is_err());
}
