//! Discovery of the phone and the switch to accessory mode.
//!
//! Responsibilities: USB IDs, finding the phone, waiting for it to re-enumerate
//! (reconnect with a new USB ID) as an accessory, and opening it with `nusb`.
//!
//! Does not own: the AOA requests (see `aoa`), the byte stream (see `bulk`) or
//! reconnection after the link ends.
//!
//! Dependencies: `nusb` for USB, `aa-platform` for the transport types.
//!
//! Constraints: blocking calls; tried with one phone only, without bulk data.
//! Only the device that the caller names receives vendor requests.
//!
//! Protocol source (AOA):
//! <https://source.android.com/docs/core/interaction/accessories/aoa>.

use std::fmt;
use std::io;
use std::str::FromStr;
use std::thread;
use std::time::{Duration, Instant};

use aa_platform::{Transport, TransportError};
use nusb::transfer::{ControlIn, ControlOut, ControlType, Recipient, TransferError};
use nusb::{DeviceInfo, MaybeFuture};

use crate::aoa::{AccessoryIdentity, AoaError, ControlIo, start_accessory};
use crate::bulk::{open_endpoints, remaining};

/// Vendor ID of a device in accessory mode (AOA).
const ACCESSORY_VENDOR: u16 = 0x18D1;
/// Product IDs of an accessory without and with the Android Debug Bridge (ADB)
/// interface (AOA).
const ACCESSORY_PRODUCTS: [u16; 2] = [0x2D00, 0x2D01];
/// Interface that carries accessory data; the ADB interface follows it (AOA).
const ACCESSORY_INTERFACE: u8 = 0;
/// Pause between two looks at the bus. Project default: short for a person,
/// long enough to keep the load low.
const POLL_INTERVAL: Duration = Duration::from_millis(100);
/// Longest wait to see a dropped accessory leave the list. Project default:
/// long enough for the operating system to notice.
const SETTLE_TIME: Duration = Duration::from_secs(1);
/// Time limit of one control request. Same value as the Linux kernel's
/// `USB_CTRL_GET_TIMEOUT` (`include/linux/usb.h`).
const CONTROL_TIMEOUT: Duration = Duration::from_secs(5);
/// Hexadecimal digits of each half of a USB ID, as `lsusb` prints it.
const ID_DIGITS: usize = 4;

/// Vendor and product ID of a USB device.
///
/// Reads and prints as `vvvv:pppp`, in hexadecimal, like `lsusb`. Devices of
/// the same model share one ID.
///
/// # Thread safety
///
/// `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use aa_adapter_usb::UsbId;
///
/// let id: UsbId = "18d1:2d00".parse()?;
/// assert_eq!(id, UsbId { vendor: 0x18D1, product: 0x2D00 });
/// assert_eq!(id.to_string(), "18d1:2d00");
/// # Ok::<(), aa_adapter_usb::ParseUsbIdError>(())
/// ```
///
/// Satisfies: F-01, DS-04
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsbId {
    /// Vendor ID.
    pub vendor: u16,
    /// Product ID.
    pub product: u16,
}

impl fmt::Display for UsbId {
    /// Writes `vvvv:pppp` in lowercase. Blocks only if the formatter's sink
    /// blocks.
    ///
    /// # Errors
    ///
    /// Returns the error of the formatter's sink.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04x}:{:04x}", self.vendor, self.product)
    }
}

impl FromStr for UsbId {
    type Err = ParseUsbIdError;

    /// Reads `vvvv:pppp`: four hexadecimal digits each, in either case. Never
    /// blocks.
    ///
    /// # Errors
    ///
    /// [`ParseUsbIdError`] for any other text.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (vendor, product) = text.split_once(':').ok_or(ParseUsbIdError)?;
        Ok(Self {
            vendor: parse_half(vendor)?,
            product: parse_half(product)?,
        })
    }
}

/// Reads one half of a USB ID.
///
/// # Errors
///
/// [`ParseUsbIdError`] unless `text` is exactly four hexadecimal digits.
fn parse_half(text: &str) -> Result<u16, ParseUsbIdError> {
    // `from_str_radix` alone would accept a sign and fewer digits.
    if text.len() != ID_DIGITS || !text.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(ParseUsbIdError);
    }
    u16::from_str_radix(text, 16).map_err(|_| ParseUsbIdError)
}

/// The text is not a USB ID of the form `vvvv:pppp`.
///
/// # Thread safety
///
/// `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use aa_adapter_usb::{ParseUsbIdError, UsbId};
///
/// assert_eq!("phone".parse::<UsbId>(), Err(ParseUsbIdError));
/// ```
///
/// Satisfies: F-01, DS-04
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParseUsbIdError;

impl fmt::Display for ParseUsbIdError {
    /// Writes the expected form. Blocks only if the formatter's sink blocks.
    ///
    /// # Errors
    ///
    /// Returns the error of the formatter's sink.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("USB ID must be vvvv:pppp with hexadecimal digits")
    }
}

impl std::error::Error for ParseUsbIdError {}

/// Whether `id` belongs to a phone in accessory mode that carries accessory
/// data. The audio-only accessory products do not. Never blocks.
///
/// # Examples
///
/// ```
/// use aa_adapter_usb::{UsbId, is_accessory};
///
/// assert!(is_accessory(UsbId { vendor: 0x18D1, product: 0x2D01 }));
/// ```
///
/// Satisfies: F-01, DS-04
#[must_use]
pub fn is_accessory(id: UsbId) -> bool {
    id.vendor == ACCESSORY_VENDOR && ACCESSORY_PRODUCTS.contains(&id.product)
}

/// The USB devices of the host.
///
/// The seam between the connection logic of [`open_accessory`] and the USB
/// stack.
///
/// # Thread safety
///
/// Calls take `&self`. Neither `Send` nor `Sync` is required.
///
/// # Errors
///
/// Every method returns [`AoaError::PermissionDenied`] if the platform denies
/// access, and [`AoaError::Transport`] for other USB failures. Converting a
/// [`TransportError`] with `into` does this mapping.
///
/// # Examples
///
/// ```
/// use aa_adapter_usb::{AoaError, Bus, UsbId};
///
/// fn is_connected(bus: &impl Bus, id: UsbId) -> Result<bool, AoaError> {
///     Ok(bus.devices()?.contains(&id))
/// }
/// ```
///
/// Satisfies: F-01, DS-04
pub trait Bus {
    /// Lists the IDs of the connected devices. The caller owns the list.
    ///
    /// Must send nothing to any device. Must not wait for a device.
    ///
    /// # Errors
    ///
    /// See the trait.
    fn devices(&self) -> Result<Vec<UsbId>, AoaError>;

    /// Asks the first device with this ID to restart in accessory mode, as
    /// [`start_accessory`] does. Does not wait for the restart.
    ///
    /// Blocks for a bounded time; there is no cancellation.
    ///
    /// # Errors
    ///
    /// [`AoaError::NoDevice`] if there is no such device; otherwise see the
    /// trait and [`start_accessory`].
    fn start(&self, id: UsbId, identity: &AccessoryIdentity<'_>) -> Result<(), AoaError>;

    /// Opens the first device with this ID, which must be in accessory mode, and
    /// returns its data link. Sends no vendor request.
    ///
    /// The device stays claimed until both halves are dropped, and for a short
    /// time after that if a read is still pending, because the release is then
    /// asynchronous. Blocks for a bounded time; there is no cancellation.
    ///
    /// # Errors
    ///
    /// [`AoaError::NoDevice`] if there is no such device; otherwise see the
    /// trait.
    fn open(&self, id: UsbId) -> Result<Transport, AoaError>;

    /// Resets the first device with this ID, so that it starts its USB
    /// connection again. Sends no vendor request. Links to the device become
    /// unusable.
    ///
    /// Blocks for a bounded time; there is no cancellation.
    ///
    /// # Errors
    ///
    /// [`AoaError::NoDevice`] if there is no such device; otherwise see the
    /// trait.
    fn reset(&self, id: UsbId) -> Result<(), AoaError>;
}

/// Connects to `phone` as an accessory and returns the data link, which the
/// caller owns.
///
/// If a device is already in accessory mode, it is opened and no request is
/// sent. Otherwise `phone` is asked to switch. In both cases `timeout` limits
/// the wait until the accessory could be opened. No other device receives a
/// vendor request.
///
/// Accessory mode hides the original ID of a phone, so with several phones the
/// wrong one may be opened. Connect one phone at a time.
///
/// Dropping both halves of the link releases the phone. If a read has timed
/// out, its transfer is still pending and is cancelled in the background, so
/// the release can finish after the drop. Opening the phone again at once is
/// then tried until it is no longer busy.
///
/// # Blocking and cancellation
///
/// Blocks for the calls to `bus` plus at most `timeout`. There is no other
/// cancellation.
///
/// # Thread safety
///
/// Keeps no state. Do not connect to one phone from two threads.
///
/// # Errors
///
/// - [`AoaError::NoDevice`]: neither `phone` nor an accessory is connected.
/// - [`AoaError::ReenumerationTimeout`]: no accessory appeared in time, or
///   `timeout` passed before one could be tried.
/// - [`AoaError::PermissionDenied`]: the platform denied access; the message
///   names the udev rules.
/// - Any other error of [`Bus`]. If there was an accessory that could not be
///   opened in time, this is the error of the last attempt.
///
/// # Examples
///
/// ```
/// use aa_adapter_usb::{AccessoryIdentity, AoaError, NusbBus, UsbId, open_accessory};
/// use aa_platform::Transport;
/// use std::time::Duration;
///
/// fn connect(phone: UsbId) -> Result<Transport, AoaError> {
///     let identity = AccessoryIdentity::default();
///     open_accessory(&NusbBus, phone, &identity, Duration::from_secs(10))
/// }
/// ```
///
/// Satisfies: F-01, DS-04
pub fn open_accessory(
    bus: &impl Bus,
    phone: UsbId,
    identity: &AccessoryIdentity<'_>,
    timeout: Duration,
) -> Result<Transport, AoaError> {
    let devices = bus.devices()?;
    if find_accessory(&devices).is_none() {
        if !devices.contains(&phone) {
            return Err(AoaError::NoDevice);
        }
        bus.start(phone, identity)?;
    }

    let start = Instant::now();
    let mut failure = AoaError::ReenumerationTimeout;
    loop {
        if let Some(accessory) = find_accessory(&bus.devices()?) {
            match bus.open(accessory) {
                Ok(link) => return Ok(link),
                // The device can be listed before udev has set the access
                // rights of its node and before the kernel has configured it,
                // so an early failure is not final.
                Err(error) => failure = error,
            }
        }
        let Some(left) = remaining(start, timeout) else {
            return Err(failure);
        };
        thread::sleep(left.min(POLL_INTERVAL));
    }
}

/// Resets the phone that is in accessory mode, if there is one, to clear a
/// link whose session failed or that
/// an earlier run left open. Call it between dropping the old link and
/// [`open_accessory`].
///
/// A reset device can be gone for a moment. So this waits until one of these,
/// each a success:
///
/// - an accessory is listed after none was, or after one second, for a device
///   that left and returned unseen or never left;
/// - no accessory is listed and a device appears that was not there before,
///   which is taken to be the phone in its normal mode;
/// - `timeout` passes.
///
/// Input that was already on the way can still arrive on the new link.
///
/// # Blocking and cancellation
///
/// Blocks for the calls to `bus` plus at most `timeout`; there is no other
/// cancellation.
///
/// # Thread safety
///
/// Keeps no state. Do not use one phone from two threads.
///
/// # Errors
///
/// Those of [`Bus::devices`] and [`Bus::reset`], except that a reset that ends
/// because the device is gone is a success.
///
/// # Examples
///
/// ```no_run
/// use aa_adapter_usb::{NusbBus, recover_accessory};
/// use std::time::Duration;
///
/// recover_accessory(&NusbBus, Duration::from_secs(10))?;
/// # Ok::<(), aa_adapter_usb::AoaError>(())
/// ```
///
/// Satisfies: F-07, DS-04
pub fn recover_accessory(bus: &impl Bus, timeout: Duration) -> Result<(), AoaError> {
    let before = bus.devices()?;
    let Some(accessory) = find_accessory(&before) else {
        return Ok(());
    };
    match bus.reset(accessory) {
        // The device can leave the bus before the call returns, which is the
        // restart that was asked for.
        Ok(()) | Err(AoaError::Transport(TransportError::Closed) | AoaError::NoDevice) => {}
        Err(error) => return Err(error),
    }
    // The device can also leave a moment after the call, so its entry counts
    // as its return only once it was gone, or after a while.
    let mut left_bus = false;
    let start = Instant::now();
    loop {
        let devices = bus.devices()?;
        match find_accessory(&devices) {
            // A device that was not there is taken to be the phone, back in
            // its normal mode.
            None if devices.iter().any(|id| !before.contains(id)) => return Ok(()),
            None => left_bus = true,
            // Never seen gone, it may have left and returned between two looks.
            Some(_) if left_bus || start.elapsed() >= SETTLE_TIME => return Ok(()),
            Some(_) => {}
        }
        let Some(left) = remaining(start, timeout) else {
            return Ok(());
        };
        thread::sleep(left.min(POLL_INTERVAL));
    }
}

/// The first accessory in `devices`, if any.
fn find_accessory(devices: &[UsbId]) -> Option<UsbId> {
    devices.iter().copied().find(|id| is_accessory(*id))
}

/// The USB devices of this computer, through the `nusb` library.
///
/// Holds no resources. Linux is the only target so far. The user needs write
/// access to the device node of the phone, which udev rules grant.
///
/// # Thread safety
///
/// `Send` and `Sync`.
///
/// # Examples
///
/// ```no_run
/// use aa_adapter_usb::{Bus, NusbBus};
///
/// for id in NusbBus.devices()? {
///     println!("{id}");
/// }
/// # Ok::<(), aa_adapter_usb::AoaError>(())
/// ```
///
/// Satisfies: F-01, DS-04
#[derive(Clone, Copy, Debug)]
pub struct NusbBus;

impl Bus for NusbBus {
    /// See [`Bus::devices`]. Reads only what the operating system has cached.
    ///
    /// # Errors
    ///
    /// As specified by the trait.
    ///
    /// Satisfies: F-01, DS-04
    fn devices(&self) -> Result<Vec<UsbId>, AoaError> {
        Ok(list()?.map(|info| id_of(&info)).collect())
    }

    /// See [`Bus::start`].
    ///
    /// # Errors
    ///
    /// As specified by the trait.
    ///
    /// Satisfies: F-01, DS-04
    fn start(&self, id: UsbId, identity: &AccessoryIdentity<'_>) -> Result<(), AoaError> {
        let device = find(id)?.open().wait().map_err(platform_error)?;
        start_accessory(&Control(device), identity).map(drop)
    }

    /// See [`Bus::open`].
    ///
    /// # Errors
    ///
    /// As specified by the trait.
    ///
    /// Satisfies: F-01, DS-04
    fn open(&self, id: UsbId) -> Result<Transport, AoaError> {
        let device = find(id)?.open().wait().map_err(platform_error)?;
        // AOA asks the host to select configuration 1. This relies on the
        // kernel having done so already, seen with one phone only (TC-900).
        let interface = device
            .claim_interface(ACCESSORY_INTERFACE)
            .wait()
            .map_err(platform_error)?;
        open_endpoints(&interface).map_err(platform_error)
    }

    /// See [`Bus::reset`].
    ///
    /// # Errors
    ///
    /// As specified by the trait.
    ///
    /// Satisfies: F-07, DS-04
    fn reset(&self, id: UsbId) -> Result<(), AoaError> {
        let device = find(id)?.open().wait().map_err(platform_error)?;
        // A reset cleared a killed session with one phone (TC-920).
        device.reset().wait().map_err(platform_error)
    }
}

/// Lists the connected devices from the operating system's records.
///
/// # Errors
///
/// As [`Bus::devices`].
fn list() -> Result<impl Iterator<Item = DeviceInfo>, AoaError> {
    nusb::list_devices().wait().map_err(platform_error)
}

/// Finds the first connected device with this ID.
///
/// # Errors
///
/// [`AoaError::NoDevice`] if there is none; otherwise as [`Bus::devices`].
fn find(id: UsbId) -> Result<DeviceInfo, AoaError> {
    list()?
        .find(|info| id_of(info) == id)
        .ok_or(AoaError::NoDevice)
}

/// The USB ID of a listed device.
fn id_of(info: &DeviceInfo) -> UsbId {
    UsbId {
        vendor: info.vendor_id(),
        product: info.product_id(),
    }
}

/// Maps an error of listing, opening or claiming a device.
fn platform_error(error: impl Into<io::Error>) -> AoaError {
    let error = error.into();
    match error.kind() {
        io::ErrorKind::PermissionDenied => TransportError::PermissionDenied,
        // `nusb` reports a device that is gone with this kind.
        io::ErrorKind::NotConnected => TransportError::Closed,
        _ => TransportError::Io(error),
    }
    .into()
}

/// Vendor control requests to an open device.
struct Control(nusb::Device);

impl ControlIo for Control {
    /// See [`ControlIo::control_in`]. Blocks for at most [`CONTROL_TIMEOUT`],
    /// plus the time to cancel the request.
    ///
    /// # Errors
    ///
    /// As specified by the trait.
    ///
    /// Satisfies: F-01, DS-04
    fn control_in(&self, request: u8, index: u16, buf: &mut [u8]) -> Result<usize, TransportError> {
        let setup = ControlIn {
            control_type: ControlType::Vendor,
            recipient: Recipient::Device,
            request,
            value: 0,
            index,
            // The length field has 16 bits; reading less than asked is allowed.
            length: u16::try_from(buf.len()).unwrap_or(u16::MAX),
        };
        let reply = self
            .0
            .control_in(setup, CONTROL_TIMEOUT)
            .wait()
            .map_err(control_error)?;
        buf[..reply.len()].copy_from_slice(&reply);
        Ok(reply.len())
    }

    /// See [`ControlIo::control_out`]. Blocks for at most [`CONTROL_TIMEOUT`],
    /// plus the time to cancel the request.
    ///
    /// # Errors
    ///
    /// As specified by the trait.
    ///
    /// Satisfies: F-01, DS-04
    fn control_out(&self, request: u8, index: u16, data: &[u8]) -> Result<(), TransportError> {
        let setup = ControlOut {
            control_type: ControlType::Vendor,
            recipient: Recipient::Device,
            request,
            value: 0,
            index,
            data,
        };
        self.0
            .control_out(setup, CONTROL_TIMEOUT)
            .wait()
            .map_err(control_error)
    }
}

/// Maps the error of a control request as [`ControlIo`] specifies.
fn control_error(error: TransferError) -> TransportError {
    match error {
        // `nusb` cancels a request whose time limit has passed.
        TransferError::Cancelled => TransportError::Timeout,
        TransferError::Disconnected => TransportError::Closed,
        TransferError::Stall => {
            TransportError::Io(io::Error::new(io::ErrorKind::Unsupported, error))
        }
        // `nusb` gives these other kinds than `Unsupported`. Access rights are
        // checked when the device is opened, not for each request.
        other => TransportError::Io(other.into()),
    }
}

#[cfg(test)]
mod tests {
    //! Unit tests of the error mappings, which need no device.

    use super::*;

    /// Only a stalled control request has the kind `Unsupported`, because
    /// negotiation reads that kind as missing AOA support.
    ///
    /// Test case: TC-058
    /// Verifies: F-01
    #[test]
    fn control_errors_follow_the_contract() {
        let kind = |error| match control_error(error) {
            TransportError::Io(cause) => Some(cause.kind()),
            _ => None,
        };
        assert_eq!(kind(TransferError::Stall), Some(io::ErrorKind::Unsupported));
        for other in [
            TransferError::Fault,
            TransferError::InvalidArgument,
            TransferError::Unknown(1),
        ] {
            let kind = kind(other);
            assert!(
                kind.is_some_and(|kind| kind != io::ErrorKind::Unsupported),
                "{other:?}: {kind:?}"
            );
        }
        assert!(matches!(
            control_error(TransferError::Cancelled),
            TransportError::Timeout
        ));
        assert!(matches!(
            control_error(TransferError::Disconnected),
            TransportError::Closed
        ));
    }

    /// A denied device node keeps its own error, and a device that is gone
    /// closes the link.
    ///
    /// Test case: TC-059
    /// Verifies: F-01
    #[test]
    fn platform_errors_keep_their_reason() {
        let map = |kind: io::ErrorKind| platform_error(kind);
        assert!(matches!(
            map(io::ErrorKind::PermissionDenied),
            AoaError::PermissionDenied
        ));
        assert!(matches!(
            map(io::ErrorKind::NotConnected),
            AoaError::Transport(TransportError::Closed)
        ));
        assert!(matches!(
            map(io::ErrorKind::ResourceBusy),
            AoaError::Transport(TransportError::Io(_))
        ));
    }
}
