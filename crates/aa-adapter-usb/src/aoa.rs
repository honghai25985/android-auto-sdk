//! AOA negotiation: the vendor control requests that switch a phone to
//! accessory mode.
//!
//! Responsibilities: request order, identification strings and validation of
//! the device's reply.
//!
//! Does not own: the USB stack (behind [`ControlIo`]), discovery or waiting for
//! the phone to re-enumerate.
//!
//! Dependencies: `aa-platform` for [`TransportError`].
//!
//! Constraints: blocking; time limits come from the [`ControlIo`]
//! implementation.
//!
//! Protocol source (AOA):
//! <https://source.android.com/docs/core/interaction/accessories/aoa>.

use std::fmt;
use std::io;

use aa_platform::TransportError;

/// AOA "get protocol" request number.
const GET_PROTOCOL: u8 = 51;
/// AOA "send identifying string" request number.
const SEND_STRING: u8 = 52;
/// AOA "start accessory mode" request number.
const START: u8 = 53;
/// Size of the reply to [`GET_PROTOCOL`], in bytes: a little-endian `u16`
/// (AOA).
const VERSION_LEN: usize = 2;
/// Largest identification string on the wire, in bytes, including the
/// terminating NUL (AOA).
const MAX_STRING_LEN: usize = 256;

/// Vendor control requests to one USB device.
///
/// In every method, `request` is the `bRequest` and `index` the `wIndex` field
/// of the USB setup packet. Every request is of vendor type, has the device as
/// recipient and has value 0.
///
/// # Blocking and cancellation
///
/// Calls block. An implementation must bound each call with its own timeout;
/// there is no other cancellation.
///
/// # Thread safety
///
/// Calls take `&self`. Neither `Send` nor `Sync` is required.
///
/// # Errors
///
/// - [`TransportError::Timeout`]: the request did not finish in time.
/// - [`TransportError::Closed`]: the device was unplugged.
/// - [`TransportError::PermissionDenied`]: the platform denied access.
/// - [`TransportError::Io`]: any other failure. Its kind is
///   [`io::ErrorKind::Unsupported`] only if the device stalled the request.
///
/// Satisfies: F-01, DS-04
pub trait ControlIo {
    /// Reads from the device into `buf`, which the caller owns, and returns the
    /// number of bytes read, at most `buf.len()`.
    ///
    /// # Errors
    ///
    /// See the trait.
    fn control_in(&self, request: u8, index: u16, buf: &mut [u8]) -> Result<usize, TransportError>;

    /// Sends all of `data`, which the caller keeps, to the device.
    ///
    /// # Errors
    ///
    /// See the trait.
    fn control_out(&self, request: u8, index: u16, data: &[u8]) -> Result<(), TransportError>;
}

/// The strings that identify the accessory to the phone.
///
/// Borrows its strings. Each must have no NUL and at most 255 bytes of UTF-8.
/// The fields are in AOA string index order, 0 to 5.
///
/// # Thread safety
///
/// `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use aa_adapter_usb::AccessoryIdentity;
///
/// let identity = AccessoryIdentity {
///     serial: "0002",
///     ..AccessoryIdentity::default()
/// };
/// assert_eq!(identity.model, "Android Auto");
/// ```
///
/// Satisfies: F-01, DS-04
#[derive(Clone, Copy, Debug)]
pub struct AccessoryIdentity<'a> {
    /// Manufacturer name.
    pub manufacturer: &'a str,
    /// Model name.
    pub model: &'a str,
    /// Human-readable description.
    pub description: &'a str,
    /// Accessory version.
    pub version: &'a str,
    /// Web address of the accessory.
    pub uri: &'a str,
    /// Serial number.
    pub serial: &'a str,
}

impl Default for AccessoryIdentity<'_> {
    /// The identity that selects Android Auto on the phone, with this project's
    /// description, version, address and serial. Never blocks.
    fn default() -> Self {
        Self {
            // These two values: LIVI (https://github.com/f-io/LIVI), revision
            // 85a9bd239d69932633ae9004ebf92ff8921cb479,
            // native/crates/livi-aa/src/usb.rs.
            manufacturer: "Android",
            model: "Android Auto",
            description: "Android Auto receiver SDK",
            version: env!("CARGO_PKG_VERSION"),
            uri: "https://github.com/honghai25985/android-auto-sdk",
            serial: "0001",
        }
    }
}

/// Why a phone could not be put into accessory mode.
///
/// Owns its [`TransportError`], if any.
///
/// # Thread safety
///
/// `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use aa_adapter_usb::AoaError;
///
/// assert_eq!(AoaError::NoDevice.to_string(), "no USB device found");
/// ```
///
/// Satisfies: F-01, DS-04
#[derive(Debug)]
// Later versions may need new reasons; callers must already handle unknown ones.
#[non_exhaustive]
pub enum AoaError {
    /// The device does not speak AOA.
    Unsupported,
    /// The protocol version reply has the wrong length.
    ShortReply {
        /// Bytes the device sent.
        len: usize,
    },
    /// An identification string is too long or contains a NUL.
    InvalidString {
        /// AOA string index of the field, 0 to 5.
        index: u16,
    },
    /// The USB system, the device or a request failed.
    Transport(TransportError),
    /// No suitable USB device is connected.
    NoDevice,
    /// The phone did not come back in accessory mode in time.
    ReenumerationTimeout,
    /// The platform denied access to the USB device node.
    PermissionDenied,
}

impl fmt::Display for AoaError {
    /// Writes the reason. It contains no transferred data, so it is safe to
    /// log. Blocks only if the formatter's sink blocks.
    ///
    /// # Errors
    ///
    /// Returns the error of the formatter's sink.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("device does not support accessory mode"),
            Self::ShortReply { len } => write!(f, "protocol version reply of {len} bytes"),
            Self::InvalidString { index } => {
                write!(f, "identification string {index} is too long or has a NUL")
            }
            Self::Transport(error) => write!(f, "USB operation failed: {error}"),
            Self::NoDevice => f.write_str("no USB device found"),
            Self::ReenumerationTimeout => {
                f.write_str("phone did not reconnect in accessory mode in time")
            }
            Self::PermissionDenied => {
                f.write_str("USB permission denied; check the udev rules of the device")
            }
        }
    }
}

impl std::error::Error for AoaError {
    /// Returns the [`TransportError`] of [`AoaError::Transport`], borrowed from
    /// `self`, and `None` for the other variants. Never blocks.
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Transport(error) => Some(error),
            _ => None,
        }
    }
}

impl From<TransportError> for AoaError {
    /// Keeps [`AoaError::PermissionDenied`] its own variant, whose message names
    /// the udev rules; wraps every other reason in [`AoaError::Transport`].
    /// Takes ownership of `error`. Never blocks.
    fn from(error: TransportError) -> Self {
        match error {
            TransportError::PermissionDenied => Self::PermissionDenied,
            other => Self::Transport(other),
        }
    }
}

/// Asks the device behind `io` to restart in accessory mode and returns its AOA
/// protocol version, which is at least 1.
///
/// Does not wait for the device to reconnect. All strings are checked before the
/// first request.
///
/// The device may leave the bus during the start request, which can show up as
/// a disconnect, a timeout or an I/O error. These count as success, so success
/// does not prove that the device restarts: wait for it with a time limit, as
/// [`open_accessory`](crate::open_accessory) does.
///
/// # Blocking and cancellation
///
/// Blocks for at most eight control requests, each bounded by `io`. There is no
/// other cancellation.
///
/// # Thread safety
///
/// Keeps no state. Do not negotiate with one device from two threads.
///
/// # Errors
///
/// - [`AoaError::InvalidString`]: a string of `identity` cannot be sent.
/// - [`AoaError::Unsupported`]: the device stalled the version request or
///   reported version 0. No string or start request was sent.
/// - [`AoaError::ShortReply`]: the version reply is not 2 bytes.
/// - [`AoaError::PermissionDenied`]: the platform denied a request.
/// - [`AoaError::Transport`]: any other failure before the start request, or a
///   stalled start request.
///
/// # Examples
///
/// ```
/// use aa_adapter_usb::{AccessoryIdentity, AoaError, ControlIo, start_accessory};
///
/// fn switch(device: &impl ControlIo) -> Result<u16, AoaError> {
///     start_accessory(device, &AccessoryIdentity::default())
/// }
/// ```
///
/// Satisfies: F-01, DS-04
pub fn start_accessory(
    io: &impl ControlIo,
    identity: &AccessoryIdentity<'_>,
) -> Result<u16, AoaError> {
    let strings = [
        identity.manufacturer,
        identity.model,
        identity.description,
        identity.version,
        identity.uri,
        identity.serial,
    ];
    // Checked first, so a bad identity never leaves the phone half configured.
    for (index, text) in (0..).zip(strings) {
        if text.len() >= MAX_STRING_LEN || text.contains('\0') {
            return Err(AoaError::InvalidString { index });
        }
    }

    let version = protocol_version(io)?;
    for (index, text) in (0..).zip(strings) {
        let data = [text.as_bytes(), b"\0"].concat();
        io.control_out(SEND_STRING, index, &data)?;
    }
    match io.control_out(START, 0, &[]) {
        // A stall: the phone is still there and refused the request.
        Err(TransportError::Io(cause)) if cause.kind() == io::ErrorKind::Unsupported => {
            return Err(TransportError::Io(cause).into());
        }
        // Unverified, inferred from the restart that this request causes: the
        // phone may leave the bus before the request completes. The host then
        // reports a disconnect, a timeout or a bus fault. A real failure ends
        // in the caller's wait for the phone to come back.
        Ok(()) | Err(TransportError::Closed | TransportError::Timeout | TransportError::Io(_)) => {}
        Err(error) => return Err(error.into()),
    }
    Ok(version)
}

/// Reads the AOA protocol version of the device, which is at least 1.
///
/// # Errors
///
/// [`AoaError::Unsupported`], [`AoaError::ShortReply`],
/// [`AoaError::PermissionDenied`] or [`AoaError::Transport`], as for
/// [`start_accessory`].
fn protocol_version(io: &impl ControlIo) -> Result<u16, AoaError> {
    let mut reply = [0; VERSION_LEN];
    let len = io
        .control_in(GET_PROTOCOL, 0, &mut reply)
        .map_err(|error| match error {
            TransportError::Io(cause) if cause.kind() == io::ErrorKind::Unsupported => {
                AoaError::Unsupported
            }
            other => other.into(),
        })?;
    if len != VERSION_LEN {
        return Err(AoaError::ShortReply { len });
    }
    match u16::from_le_bytes(reply) {
        0 => Err(AoaError::Unsupported),
        version => Ok(version),
    }
}
