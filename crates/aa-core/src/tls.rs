//! The TLS interface of the core.
//!
//! Responsibilities: the byte-in, byte-out contract of the handshake, of
//! decryption and of encryption, and its error.
//!
//! Does not own: cryptography or credentials (see the `aa-tls` crate).
//!
//! Dependencies: the standard library only.
//!
//! Constraints: no I/O and no time; implementations must not block.

use std::fmt;

/// One TLS client connection to the phone, driven by bytes.
///
/// A new value has its first handshake bytes ready in
/// [`take_output`](Self::take_output). Use one value per session.
///
/// # Thread safety
///
/// `Send`, so that an [`Engine`](crate::Engine) can move between threads.
/// Calls need `&mut self`.
///
/// Satisfies: F-05, F-18, DS-09
// Dependency injection: tests swap TLS, and the core stays free of rustls.
pub trait Tls: Send {
    /// Takes TLS bytes from the phone, handshake or encrypted records, and
    /// appends any decrypted bytes to `plaintext`. The bytes are untrusted
    /// and may end inside a record; the rest follows in a later call.
    ///
    /// # Errors
    ///
    /// [`TlsError`] if the bytes are not valid TLS or the phone closed the
    /// connection. The connection is then unusable.
    fn read_tls(&mut self, input: &[u8], plaintext: &mut Vec<u8>) -> Result<(), TlsError>;

    /// Encrypts all of `plaintext`. The TLS bytes are held, without a limit,
    /// until [`take_output`](Self::take_output) takes them, so the caller
    /// bounds what it writes.
    ///
    /// # Errors
    ///
    /// [`TlsError`] while the handshake runs, and the connection stays usable;
    /// or if encryption fails, and the connection is then unusable.
    fn write_plaintext(&mut self, plaintext: &[u8]) -> Result<(), TlsError>;

    /// Appends the TLS bytes that wait to be sent to `out`, and forgets them.
    fn take_output(&mut self, out: &mut Vec<u8>);

    /// Returns whether the handshake is still running.
    fn is_handshaking(&self) -> bool;
}

/// Why TLS failed.
///
/// Plain data, `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use aa_core::TlsError;
///
/// let error = TlsError {
///     reason: "bad record".to_owned(),
/// };
/// assert_eq!(error.to_string(), "TLS failed: bad record");
/// ```
///
/// Satisfies: F-05, F-18, DS-09
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TlsError {
    /// Description for a person. Must hold no key or payload bytes, so that it
    /// is safe to log.
    pub reason: String,
}

impl fmt::Display for TlsError {
    /// Writes the reason.
    ///
    /// # Errors
    ///
    /// Returns the error of the formatter's sink.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TLS failed: {}", self.reason)
    }
}

impl std::error::Error for TlsError {}
