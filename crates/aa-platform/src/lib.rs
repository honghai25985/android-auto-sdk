//! `aa-platform`: the interfaces that platform adapters implement.
//!
//! Responsibilities: the byte transport traits and their error, implemented by
//! `aa-adapter-tcp` and `aa-adapter-usb`, and the video output, audio output,
//! audio input, touch source and key source traits, implemented by `aa-adapter-gstreamer`.
//!
//! Does not own: any I/O, protocol parsing or reconnection policy.
//!
//! Dependencies: `aa-core`, for the touch and key types.
//!
//! Constraints: transport calls block with timeouts, video, touch and key calls
//! do not block; no async runtime; no `unsafe`.

#![forbid(unsafe_code)]

use std::fmt;
use std::io;
use std::time::Duration;

use aa_core::{Key, TouchAction, TouchPointer};

/// One change of the touchscreen, ready for
/// [`Engine::send_touch`](aa_core::Engine::send_touch).
///
/// Plain data that owns its pointers; `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use aa_core::{TouchAction, TouchPointer};
/// use aa_platform::TouchSample;
///
/// let tap = TouchSample::new(TouchAction::Down, 0, vec![TouchPointer::new(0, 4, 2)]);
/// assert_eq!(tap.pointers.len(), 1);
/// ```
///
/// Satisfies: F-09, DS-11
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TouchSample {
    /// What happened.
    pub action: TouchAction,
    /// Which of the pointers it happened to.
    pub action_index: usize,
    /// Every finger on the screen, in pixels of the video.
    pub pointers: Vec<TouchPointer>,
}

impl TouchSample {
    /// Returns the change `action` of pointer `action_index` of `pointers`.
    ///
    /// Satisfies: F-09
    #[must_use]
    pub fn new(action: TouchAction, action_index: usize, pointers: Vec<TouchPointer>) -> Self {
        Self {
            action,
            action_index,
            pointers,
        }
    }
}

/// Why a [`VideoOutput`] did not take data.
///
/// `Send` and `Sync`; holds no video.
///
/// # Examples
///
/// ```
/// use aa_platform::VideoError;
///
/// let closed = VideoError::Closed("no window".to_owned());
/// assert_eq!(closed.to_string(), "the video output ended: no window");
/// ```
///
/// Satisfies: F-08, DS-11
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum VideoError {
    /// The output is too far behind; the data was dropped. The stream cannot
    /// continue without it, so it has to be started again.
    Full,
    /// The stream could not be decoded or shown. The output works again after
    /// a restart.
    Stream(String),
    /// The output ended, such as by a closed window, and takes no more data.
    Closed(String),
}

impl fmt::Display for VideoError {
    /// Writes the reason.
    ///
    /// # Errors
    ///
    /// Those of the formatter.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Full => f.write_str("the video output is too far behind"),
            Self::Stream(reason) => write!(f, "the video stream failed: {reason}"),
            Self::Closed(reason) => write!(f, "the video output ended: {reason}"),
        }
    }
}

impl std::error::Error for VideoError {}

/// Why an [`AudioOutput`] cannot play, as text.
///
/// `Send` and `Sync`; holds no audio.
///
/// # Examples
///
/// ```
/// use aa_platform::AudioError;
///
/// let error = AudioError("no device".to_owned());
/// assert_eq!(error.to_string(), "the audio output failed: no device");
/// ```
///
/// Satisfies: F-11
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioError(pub String);

impl fmt::Display for AudioError {
    /// Writes the reason.
    ///
    /// # Errors
    ///
    /// Those of the formatter.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the audio output failed: {}", self.0)
    }
}

impl std::error::Error for AudioError {}

/// Plays one stream of uncompressed audio, signed 16-bit little-endian, in a
/// format chosen when it is made.
///
/// No method blocks on the sound. Calls need `&mut self`; `Send` and `Sync`
/// are not required.
///
/// # Examples
///
/// ```
/// use aa_platform::{AudioError, AudioOutput};
///
/// /// Counts the bytes it is given.
/// struct Counter(usize);
///
/// impl AudioOutput for Counter {
///     fn push(&mut self, samples: &[u8]) -> Result<(), AudioError> {
///         self.0 += samples.len();
///         Ok(())
///     }
///
///     fn set_volume(&mut self, _: f64) {}
/// }
///
/// let mut output = Counter(0);
/// output.push(&[0, 0])?;
/// assert_eq!(output.0, 2);
/// # Ok::<(), AudioError>(())
/// ```
///
/// Satisfies: F-11
pub trait AudioOutput {
    /// Takes a copy of `samples` to play after what waits. An output that is
    /// too far behind drops them.
    ///
    /// # Errors
    ///
    /// [`AudioError`] if the output cannot play any more.
    fn push(&mut self, samples: &[u8]) -> Result<(), AudioError>;

    /// Sets how loud the samples are played, from 0 (silent) to 1 (as they
    /// are).
    fn set_volume(&mut self, volume: f64);
}

/// Records one stream of uncompressed audio, signed 16-bit little-endian, in a
/// format chosen when it is made. Nothing is recorded until
/// [`start`](Self::start), and nothing after [`stop`](Self::stop).
///
/// No method blocks on the sound. Calls need `&mut self`; `Send` and `Sync`
/// are not required.
///
/// # Examples
///
/// ```
/// use aa_platform::{AudioError, AudioInput};
///
/// /// A microphone in a silent room.
/// struct Silent;
///
/// impl AudioInput for Silent {
///     fn start(&mut self) -> Result<(), AudioError> {
///         Ok(())
///     }
///
///     fn stop(&mut self) {}
///
///     fn poll(&mut self) -> Result<Option<Vec<u8>>, AudioError> {
///         Ok(None)
///     }
/// }
///
/// let mut input = Silent;
/// input.start()?;
/// assert_eq!(input.poll()?, None);
/// # Ok::<(), AudioError>(())
/// ```
///
/// Satisfies: F-12
pub trait AudioInput {
    /// Opens the device and records.
    ///
    /// # Errors
    ///
    /// [`AudioError`] if there is no device or it cannot be opened.
    fn start(&mut self) -> Result<(), AudioError>;

    /// Stops recording, drops what waits and closes the device.
    fn stop(&mut self);

    /// Returns the oldest recorded samples that wait, or `None`. Never blocks.
    ///
    /// # Errors
    ///
    /// [`AudioError`] if the device failed.
    fn poll(&mut self) -> Result<Option<Vec<u8>>, AudioError>;
}

/// Shows encoded video, H.264 with start codes.
///
/// No method blocks on the video. Calls need `&mut self`; `Send` and `Sync`
/// are not required.
///
/// # Examples
///
/// ```
/// use aa_platform::{VideoError, VideoOutput};
///
/// /// Counts the bytes of the stream.
/// struct Counter(usize);
///
/// impl VideoOutput for Counter {
///     fn restart(&mut self) -> Result<(), VideoError> {
///         self.0 = 0;
///         Ok(())
///     }
///
///     fn push(&mut self, data: &[u8], _: Option<u64>) -> Result<(), VideoError> {
///         self.0 += data.len();
///         Ok(())
///     }
///
///     fn check(&mut self) -> Result<(), VideoError> {
///         Ok(())
///     }
/// }
///
/// let mut output = Counter(0);
/// output.push(&[0, 0, 0, 1], None)?;
/// assert_eq!(output.0, 4);
/// # Ok::<(), VideoError>(())
/// ```
///
/// Satisfies: F-08, DS-11
pub trait VideoOutput {
    /// Forgets what was pushed and waits for a new stream.
    ///
    /// # Errors
    ///
    /// [`VideoError::Closed`] if the output cannot start again.
    fn restart(&mut self) -> Result<(), VideoError>;

    /// Takes a copy of `data`, the next piece of the stream. `timestamp_us` is
    /// the phone's time of it, or `None` for codec configuration.
    ///
    /// # Errors
    ///
    /// See [`VideoError`].
    fn push(&mut self, data: &[u8], timestamp_us: Option<u64>) -> Result<(), VideoError>;

    /// Says whether the output still works, so that an end, such as a closed
    /// window, is noticed while no data arrives.
    ///
    /// # Errors
    ///
    /// [`VideoError::Closed`] from the end on, and [`VideoError::Stream`]
    /// once for a failed stream, which a restart clears.
    fn check(&mut self) -> Result<(), VideoError>;
}

/// Gives the touches of the user on the video.
///
/// Calls need `&mut self`; `Send` and `Sync` are not required.
///
/// # Examples
///
/// ```
/// use aa_platform::{TouchSample, TouchSource};
///
/// /// A screen that nobody touches.
/// struct Untouched;
///
/// impl TouchSource for Untouched {
///     fn poll_touch(&mut self) -> Option<TouchSample> {
///         None
///     }
///
///     fn reset_touch(&mut self) {}
/// }
///
/// assert_eq!(Untouched.poll_touch(), None);
/// ```
///
/// Satisfies: F-09, DS-11
pub trait TouchSource {
    /// Returns the oldest change that waits, or `None`. Never blocks.
    fn poll_touch(&mut self) -> Option<TouchSample>;

    /// Forgets the fingers that are down and the changes that wait, for a new
    /// session, which has seen none of them.
    fn reset_touch(&mut self);
}

/// One key or knob event of the head unit, ready for
/// [`Engine::send_key`](aa_core::Engine::send_key) or
/// [`Engine::send_rotary`](aa_core::Engine::send_rotary).
///
/// Plain data: `Copy`, `Send` and `Sync`.
///
/// Satisfies: F-14, DS-11
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum KeySample {
    /// A key was pressed or released.
    Key {
        /// Which key.
        key: Key,
        /// Whether it is now down.
        down: bool,
    },
    /// The knob turned by this many steps, positive clockwise.
    Rotary(i32),
}

/// Gives the keys and knob turns of the user.
///
/// Calls need `&mut self`; `Send` and `Sync` are not required.
///
/// # Examples
///
/// ```
/// use aa_platform::{KeySample, KeySource};
///
/// /// A panel without buttons.
/// struct NoButtons;
///
/// impl KeySource for NoButtons {
///     fn poll_key(&mut self) -> Option<KeySample> {
///         None
///     }
///
///     fn reset_keys(&mut self) {}
/// }
///
/// assert_eq!(NoButtons.poll_key(), None);
/// ```
///
/// Satisfies: F-14, DS-11
pub trait KeySource {
    /// Returns the oldest event that waits, or `None`. Never blocks.
    fn poll_key(&mut self) -> Option<KeySample>;

    /// Forgets the keys that are held and the events that wait, for a new
    /// session, which has seen none of them.
    fn reset_keys(&mut self);
}

/// Receiving half of a connected byte link.
///
/// The link is a byte stream: one `read` can return less than the peer sent in
/// one write, or bytes of several writes.
///
/// # Thread safety
///
/// `Send`, so it can move to its own thread, apart from the writer. Calls need
/// `&mut self`. `Sync` is not required.
///
/// # Examples
///
/// ```
/// use aa_platform::{TransportError, TransportReader};
/// use std::time::Duration;
///
/// fn read_header(reader: &mut dyn TransportReader) -> Result<[u8; 4], TransportError> {
///     let mut header = [0; 4];
///     let mut filled = 0;
///     while filled < header.len() {
///         filled += reader.read(&mut header[filled..], Duration::from_secs(1))?;
///     }
///     Ok(header)
/// }
/// ```
///
/// Satisfies: F-02, DS-03
pub trait TransportReader: Send {
    /// Reads at most `buf.len()` bytes into `buf`, which the caller owns.
    ///
    /// Returns the number of bytes read, `n > 0`; `Ok(0)` only if `buf` is
    /// empty, so a caller cannot spin on a dead link.
    ///
    /// Blocks until at least one byte arrives or `timeout` passes. A zero
    /// `timeout` does not block. No received bytes are lost: a later read
    /// returns them. There is no other cancellation. Use a bounded timeout if
    /// another thread must be able to stop the reader.
    ///
    /// # Errors
    ///
    /// After any error other than [`TransportError::Timeout`] the transport is
    /// finished; drop both halves.
    ///
    /// - [`TransportError::Timeout`]: nothing arrived in time, or `timeout` is
    ///   zero. The link stays usable.
    /// - [`TransportError::Closed`]: the link ended.
    /// - [`TransportError::PermissionDenied`] or [`TransportError::Io`]: the
    ///   platform refused or failed the read.
    fn read(&mut self, buf: &mut [u8], timeout: Duration) -> Result<usize, TransportError>;
}

/// Sending half of a connected byte link.
///
/// # Thread safety
///
/// `Send`, so it can move to its own thread, apart from the reader. Calls need
/// `&mut self`. `Sync` is not required.
///
/// # Examples
///
/// ```
/// use aa_platform::{TransportError, TransportWriter};
/// use std::time::Duration;
///
/// fn greet(writer: &mut dyn TransportWriter) -> Result<(), TransportError> {
///     writer.write_all(b"hello", Duration::from_secs(1))
/// }
/// ```
///
/// Satisfies: F-02, DS-03
pub trait TransportWriter: Send {
    /// Sends all of `data`, which the caller keeps. Empty `data` succeeds.
    ///
    /// Blocks until the platform has accepted every byte or `timeout`, which
    /// covers the whole call, passes. Success does not mean that the peer has
    /// received the bytes. A zero `timeout` does not block. There is no other
    /// cancellation.
    ///
    /// # Errors
    ///
    /// After any error the link is unusable, because part of `data` may have
    /// been sent; drop both halves.
    ///
    /// - [`TransportError::Timeout`]: not all bytes were accepted in time, or
    ///   `timeout` is zero and `data` is not empty.
    /// - [`TransportError::Closed`]: the link ended.
    /// - [`TransportError::PermissionDenied`] or [`TransportError::Io`]: the
    ///   platform refused or failed the write.
    fn write_all(&mut self, data: &[u8], timeout: Duration) -> Result<(), TransportError>;
}

/// A connected byte link, split so that two threads can read and write at the
/// same time.
///
/// Owns both halves. Drop both to close the link: dropping only one need not
/// tell the peer.
///
/// # Thread safety
///
/// `Send` but not `Sync`; move each half to the thread that uses it.
///
/// # Examples
///
/// ```
/// use aa_platform::{Transport, TransportError};
/// use std::time::Duration;
///
/// fn echo_once(mut link: Transport) -> Result<(), TransportError> {
///     let mut buf = [0; 64];
///     let timeout = Duration::from_secs(1);
///     let len = link.reader.read(&mut buf, timeout)?;
///     link.writer.write_all(&buf[..len], timeout)
/// }
/// ```
///
/// Satisfies: F-02, DS-03
pub struct Transport {
    /// Receiving half.
    pub reader: Box<dyn TransportReader>,
    /// Sending half.
    pub writer: Box<dyn TransportWriter>,
}

/// Why a transport operation failed.
///
/// Owns its [`io::Error`], if any.
///
/// # Thread safety
///
/// `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use aa_platform::TransportError;
///
/// let error = TransportError::Closed;
/// assert_eq!(error.to_string(), "transport closed");
/// ```
///
/// Satisfies: F-02, DS-03
#[derive(Debug)]
// Other transports may need new reasons; callers must already handle unknown
// ones so that adding one is not a breaking change.
#[non_exhaustive]
pub enum TransportError {
    /// The operation did not finish within its timeout.
    Timeout,
    /// The link ended: closed or reset by the peer, or unplugged.
    Closed,
    /// The platform denied access to the device or network.
    PermissionDenied,
    /// Any other platform error.
    Io(io::Error),
}

impl fmt::Display for TransportError {
    /// Writes the reason. It contains no transferred data, so it is safe to
    /// log. Blocks only if the formatter's sink blocks.
    ///
    /// # Errors
    ///
    /// Returns the error of the formatter's sink.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout => f.write_str("transport timed out"),
            Self::Closed => f.write_str("transport closed"),
            Self::PermissionDenied => f.write_str("transport permission denied"),
            Self::Io(error) => write!(f, "transport I/O error: {error}"),
        }
    }
}

impl std::error::Error for TransportError {
    /// Returns the [`io::Error`] of [`TransportError::Io`], borrowed from
    /// `self`, and `None` for the other variants. Never blocks.
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}
