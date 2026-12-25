//! The TLS server of the fake phone and its check of the head unit.
//!
//! Responsibilities: a server with a certificate made at run time that accepts
//! only the expected head unit certificate.
//!
//! Does not own: moving TLS bytes (see the phone).
//!
//! Dependencies: `rustls` with the `ring` provider, `rcgen`.
//!
//! Constraints: no I/O; for tests only.

use std::fmt;
use std::sync::Arc;

use rustls::client::danger::HandshakeSignatureValid;
use rustls::crypto::{CryptoProvider, ring};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, UnixTime};
use rustls::server::danger::{ClientCertVerified, ClientCertVerifier};
use rustls::{
    DigitallySignedStruct, DistinguishedName, ServerConfig, ServerConnection, SignatureScheme,
};

use crate::FakeError;

/// Returns a TLS 1.2 server with a new certificate that accepts only the
/// client certificate `expected_der`.
///
/// # Errors
///
/// [`FakeError::Setup`] if the certificate or the settings cannot be made.
pub(crate) fn server(expected_der: Vec<u8>) -> Result<ServerConnection, FakeError> {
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
