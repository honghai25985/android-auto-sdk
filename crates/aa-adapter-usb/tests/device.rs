//! Tests of discovery and re-enumeration against a scripted bus.
//!
//! Responsibilities: which device is opened, when a start request is sent, the
//! which device is reset, the time limit and the errors.
//!
//! Does not own: tests of `NusbBus` or a real phone.
//!
//! Dependencies: `aa-adapter-usb`, `aa-platform`.
//!
//! Constraints: no USB device is touched; the tests sleep for real.

use std::cell::{Cell, RefCell};
use std::time::{Duration, Instant};

use aa_adapter_usb::{
    AccessoryIdentity, AoaError, Bus, UsbId, is_accessory, open_accessory, recover_accessory,
};
use aa_platform::{Transport, TransportError, TransportReader, TransportWriter};

/// The phone the user names. Test value.
const PHONE: UsbId = UsbId {
    vendor: 0x1234,
    product: 0x5678,
};

/// A phone in accessory mode.
const ACCESSORY: UsbId = UsbId {
    vendor: 0x18D1,
    product: 0x2D00,
};

/// Time limit of calls that are expected to succeed; long enough for a loaded
/// host.
const TIMEOUT: Duration = Duration::from_secs(10);

/// Time limit of calls that are expected to expire.
const SHORT: Duration = Duration::from_millis(300);

/// Most time a call with the [`SHORT`] limit may take: slack for a loaded host.
const SHORT_BOUND: Duration = Duration::from_secs(5);

/// One recorded change to the bus.
#[derive(Debug, PartialEq)]
enum Call {
    /// The device was asked to enter accessory mode.
    Start(UsbId),
    /// The device was opened.
    Open(UsbId),
    /// The device was reset.
    Reset(UsbId),
}

/// A bus whose device list follows a script.
struct FakeBus {
    /// Devices of each listing; the last entry repeats.
    listings: Vec<Vec<UsbId>>,
    /// Listings so far.
    listed: Cell<usize>,
    /// Error of every start request, if any.
    start_error: Option<fn() -> TransportError>,
    /// Error of every reset, if any.
    reset_error: Option<fn() -> TransportError>,
    /// Number of `open` calls that are denied before one succeeds.
    denied_opens: Cell<usize>,
    /// Start and open calls so far.
    calls: RefCell<Vec<Call>>,
}

impl FakeBus {
    /// A bus without failures that lists `listings`.
    fn new(listings: Vec<Vec<UsbId>>) -> Self {
        Self {
            listings,
            listed: Cell::new(0),
            start_error: None,
            reset_error: None,
            denied_opens: Cell::new(0),
            calls: RefCell::default(),
        }
    }

    /// Opens an accessory for [`PHONE`] with the default identity.
    fn connect(&self, timeout: Duration) -> Result<(), AoaError> {
        open_accessory(self, PHONE, &AccessoryIdentity::default(), timeout).map(drop)
    }
}

impl Bus for FakeBus {
    /// Returns the next listing of the script and counts the call.
    ///
    /// # Errors
    ///
    /// None.
    ///
    /// # Panics
    ///
    /// If the script has no listing.
    fn devices(&self) -> Result<Vec<UsbId>, AoaError> {
        let index = self.listed.get();
        self.listed.set(index + 1);
        Ok(self.listings[index.min(self.listings.len() - 1)].clone())
    }

    /// Records the request.
    ///
    /// # Errors
    ///
    /// The scripted `start_error`, converted to [`AoaError`].
    fn start(&self, id: UsbId, _: &AccessoryIdentity<'_>) -> Result<(), AoaError> {
        self.calls.borrow_mut().push(Call::Start(id));
        self.start_error.map_or(Ok(()), |error| Err(error().into()))
    }

    /// Records the call.
    ///
    /// # Errors
    ///
    /// None.
    fn reset(&self, id: UsbId) -> Result<(), AoaError> {
        self.calls.borrow_mut().push(Call::Reset(id));
        match self.reset_error {
            Some(error) => Err(error().into()),
            None => Ok(()),
        }
    }

    /// Records the call and returns a [`DeadLink`].
    ///
    /// # Errors
    ///
    /// [`AoaError::PermissionDenied`] while `denied_opens` is above zero; each
    /// such call lowers it by one.
    fn open(&self, id: UsbId) -> Result<Transport, AoaError> {
        self.calls.borrow_mut().push(Call::Open(id));
        if let Some(left) = self.denied_opens.get().checked_sub(1) {
            self.denied_opens.set(left);
            return Err(TransportError::PermissionDenied.into());
        }
        Ok(Transport {
            reader: Box::new(DeadLink),
            writer: Box::new(DeadLink),
        })
    }
}

/// A link that is never used.
struct DeadLink;

impl TransportReader for DeadLink {
    /// Reads nothing.
    ///
    /// # Errors
    ///
    /// Always [`TransportError::Closed`].
    fn read(&mut self, _: &mut [u8], _: Duration) -> Result<usize, TransportError> {
        Err(TransportError::Closed)
    }
}

impl TransportWriter for DeadLink {
    /// Sends nothing.
    ///
    /// # Errors
    ///
    /// Always [`TransportError::Closed`].
    fn write_all(&mut self, _: &[u8], _: Duration) -> Result<(), TransportError> {
        Err(TransportError::Closed)
    }
}

/// After a restart of the application the phone is still in accessory mode, so
/// it is opened without a start request.
///
/// Test case: TC-043
/// Verifies: F-01
#[test]
fn already_in_accessory_mode_opens_without_start() {
    let bus = FakeBus::new(vec![vec![ACCESSORY]]);
    bus.connect(TIMEOUT).unwrap();
    assert_eq!(bus.calls.into_inner(), [Call::Open(ACCESSORY)]);
}

/// The phone disappears and comes back as an accessory. Only the named device
/// gets a start request.
///
/// Test case: TC-044
/// Verifies: F-01
#[test]
fn waits_for_reenumeration() {
    let other = UsbId {
        vendor: 0xABCD,
        product: 1,
    };
    let bus = FakeBus::new(vec![
        vec![other, PHONE],
        vec![other],
        vec![other, ACCESSORY],
    ]);
    bus.connect(TIMEOUT).unwrap();
    assert_eq!(bus.listed.get(), 3);
    assert_eq!(
        bus.calls.into_inner(),
        [Call::Start(PHONE), Call::Open(ACCESSORY)]
    );
}

/// A phone that never comes back ends in an error, not a hang.
///
/// Test case: TC-045
/// Verifies: F-01
#[test]
fn never_reenumerates_times_out() {
    let bus = FakeBus::new(vec![vec![PHONE]]);
    let start = Instant::now();
    let result = bus.connect(SHORT);
    let elapsed = start.elapsed();
    assert!(
        matches!(result, Err(AoaError::ReenumerationTimeout)),
        "{result:?}"
    );
    assert!(elapsed >= SHORT && elapsed < SHORT_BOUND, "{elapsed:?}");
}

/// Without the named phone nothing is sent to any device.
///
/// Test case: TC-046
/// Verifies: F-01
#[test]
fn missing_phone_is_no_device() {
    let other = UsbId {
        product: 1,
        ..PHONE
    };
    let bus = FakeBus::new(vec![vec![other]]);
    let result = bus.connect(TIMEOUT);
    assert!(matches!(result, Err(AoaError::NoDevice)), "{result:?}");
    assert_eq!(bus.calls.into_inner(), []);
}

/// Missing access rights name udev, whether the phone or the accessory is
/// denied.
///
/// Test case: TC-047
/// Verifies: F-01
#[test]
fn permission_error_names_udev() {
    let start_denied = FakeBus {
        start_error: Some(|| TransportError::PermissionDenied),
        ..FakeBus::new(vec![vec![PHONE]])
    };
    let open_denied = || FakeBus {
        // More denials than any run can use up: access never arrives.
        denied_opens: Cell::new(usize::MAX),
        ..FakeBus::new(vec![vec![PHONE], vec![ACCESSORY]])
    };
    let already_accessory = FakeBus {
        listings: vec![vec![ACCESSORY]],
        ..open_denied()
    };
    for bus in [start_denied, open_denied(), already_accessory] {
        let error = bus.connect(SHORT).unwrap_err();
        assert!(matches!(error, AoaError::PermissionDenied), "{error:?}");
        assert!(error.to_string().contains("udev"), "{error}");
    }
}

/// An accessory that has just appeared may not be accessible yet, so opening
/// it is tried again.
///
/// Test case: TC-048
/// Verifies: F-01
#[test]
fn accessory_not_ready_is_retried() {
    let bus = FakeBus {
        denied_opens: Cell::new(1),
        ..FakeBus::new(vec![vec![PHONE], vec![ACCESSORY]])
    };
    bus.connect(TIMEOUT).unwrap();
    assert_eq!(
        bus.calls.into_inner(),
        [
            Call::Start(PHONE),
            Call::Open(ACCESSORY),
            Call::Open(ACCESSORY)
        ]
    );
}

/// Only the accessory products that carry the data interface count; other
/// Google devices and the audio-only products do not.
///
/// Test case: TC-049
/// Verifies: F-01
#[test]
fn accessory_ids() {
    let id = |vendor, product| UsbId { vendor, product };
    assert!(is_accessory(id(0x18D1, 0x2D00)));
    assert!(is_accessory(id(0x18D1, 0x2D01)));
    for other in [id(0x18D1, 0x2D02), id(0x18D1, 0x4EE1), id(0x1234, 0x2D00)] {
        assert!(!is_accessory(other), "{other}");
    }
}

/// An ID is read as `lsusb` prints it, and nothing else is accepted.
///
/// Test case: TC-050
/// Verifies: F-01
#[test]
fn usb_id_text() {
    assert_eq!("18d1:2D00".parse(), Ok(ACCESSORY));
    assert_eq!(ACCESSORY.to_string(), "18d1:2d00");
    for bad in [
        "",
        "18d1",
        "18d1:",
        "18d1:2d0",
        "18d1:2d000",
        "+8d1:2d00",
        "18d1:2d00:1",
        "18g1:2d00",
    ] {
        assert!(bad.parse::<UsbId>().is_err(), "{bad:?}");
    }
}

/// After a restart of the application, or a reset, the accessory can be listed
/// before it can be opened, so opening it is tried again.
///
/// Test case: TC-157
/// Verifies: F-07
#[test]
fn listed_accessory_not_ready_is_retried() {
    let bus = FakeBus {
        denied_opens: Cell::new(1),
        ..FakeBus::new(vec![vec![ACCESSORY]])
    };
    bus.connect(TIMEOUT).unwrap();
    assert_eq!(
        bus.calls.into_inner(),
        [Call::Open(ACCESSORY), Call::Open(ACCESSORY)]
    );
}

/// Recovery resets an accessory and no other device.
///
/// Test case: TC-158
/// Verifies: F-07
#[test]
fn recovery_resets_only_an_accessory() {
    let bus = FakeBus::new(vec![vec![PHONE, ACCESSORY]]);
    recover_accessory(&bus, TIMEOUT).unwrap();
    assert_eq!(bus.calls.into_inner(), [Call::Reset(ACCESSORY)]);

    let none = FakeBus::new(vec![vec![PHONE]]);
    recover_accessory(&none, TIMEOUT).unwrap();
    assert_eq!(none.calls.into_inner(), []);
}

/// A reset device can be gone for a moment, so recovery waits until it is
/// listed again, and no longer than its limit.
///
/// Test case: TC-168
/// Verifies: F-07
#[test]
fn recovery_waits_for_the_accessory_to_return() {
    let bus = FakeBus::new(vec![vec![ACCESSORY], vec![], vec![ACCESSORY]]);
    recover_accessory(&bus, TIMEOUT).unwrap();
    assert_eq!(bus.listed.get(), 3);

    // A phone that does not come back is not waited for for ever.
    let lost = FakeBus::new(vec![vec![ACCESSORY], vec![]]);
    let start = Instant::now();
    recover_accessory(&lost, SHORT).unwrap();
    let elapsed = start.elapsed();
    assert!(elapsed >= SHORT && elapsed < SHORT_BOUND, "{elapsed:?}");
    assert_eq!(lost.calls.into_inner(), [Call::Reset(ACCESSORY)]);
}

/// A device that restarts because of the reset can be gone before the reset
/// call returns, which is what the reset is for.
///
/// Test case: TC-267
/// Verifies: F-07
#[test]
fn reset_that_drops_the_device_is_a_success() {
    let bus = FakeBus {
        reset_error: Some(|| TransportError::Closed),
        ..FakeBus::new(vec![vec![ACCESSORY], vec![], vec![ACCESSORY]])
    };
    recover_accessory(&bus, TIMEOUT).unwrap();
    assert_eq!(bus.listed.get(), 3);

    let refused = FakeBus {
        reset_error: Some(|| TransportError::PermissionDenied),
        ..FakeBus::new(vec![vec![ACCESSORY]])
    };
    let error = recover_accessory(&refused, TIMEOUT).unwrap_err();
    assert!(matches!(error, AoaError::PermissionDenied), "{error:?}");
}

/// A phone that comes back in its normal mode is there to be switched, so
/// recovery does not wait for an accessory.
///
/// Test case: TC-269
/// Verifies: F-07
#[test]
fn recovery_ends_when_the_phone_returns_in_its_normal_mode() {
    let bus = FakeBus::new(vec![vec![ACCESSORY], vec![], vec![PHONE]]);
    recover_accessory(&bus, TIMEOUT).unwrap();
    assert_eq!(bus.listed.get(), 3);
}

/// A device that left during the reset can still be listed for a moment, and
/// that entry must not be taken for its return.
///
/// Test case: TC-270
/// Verifies: F-07
#[test]
fn entry_of_a_dropped_device_is_not_its_return() {
    let bus = FakeBus {
        reset_error: Some(|| TransportError::Closed),
        ..FakeBus::new(vec![
            vec![ACCESSORY],
            vec![ACCESSORY],
            vec![],
            vec![ACCESSORY],
        ])
    };
    recover_accessory(&bus, TIMEOUT).unwrap();
    assert_eq!(bus.listed.get(), 4);
}
