//! Tests of AOA negotiation against a recording mock.
//!
//! Responsibilities: request order, data and error mapping.
//!
//! Does not own: tests of a real USB stack or phone.
//!
//! Dependencies: `aa-adapter-usb`, `aa-platform`.
//!
//! Constraints: uses no USB device.

use std::cell::RefCell;
use std::io;

use aa_adapter_usb::{AccessoryIdentity, AoaError, ControlIo, start_accessory};
use aa_platform::TransportError;

/// One recorded request.
#[derive(Debug, PartialEq)]
enum Call {
    /// Request number and index of a device-to-host request.
    In(u8, u16),
    /// Request number, index and data of a host-to-device request.
    Out(u8, u16, Vec<u8>),
}

/// A request number and index that fail, and the error they fail with.
type Failure = (u8, u16, fn() -> TransportError);

/// Records every request and answers the version request from a script.
struct Mock {
    /// Version reply; `None` stalls the request.
    reply: Option<&'static [u8]>,
    /// The request that fails, if any.
    fail: Option<Failure>,
    /// Requests seen so far.
    calls: RefCell<Vec<Call>>,
}

impl Mock {
    /// A device that answers the version request with `reply`.
    fn new(reply: Option<&'static [u8]>) -> Self {
        Self {
            reply,
            fail: None,
            calls: RefCell::default(),
        }
    }
}

impl Mock {
    /// The scripted failure of this request, if any.
    fn check(&self, request: u8, index: u16) -> Result<(), TransportError> {
        match self.fail {
            Some((r, i, error)) if (r, i) == (request, index) => Err(error()),
            _ => Ok(()),
        }
    }
}

/// What a [`ControlIo`] reports for a stalled request.
fn stall() -> TransportError {
    TransportError::Io(io::ErrorKind::Unsupported.into())
}

impl ControlIo for Mock {
    /// Records the request and copies the scripted reply into `buf`, which must
    /// be at least as long as the reply (panics otherwise). Returns its length in
    /// bytes.
    ///
    /// # Errors
    ///
    /// The scripted failure, or a stall if there is no reply.
    fn control_in(&self, request: u8, index: u16, buf: &mut [u8]) -> Result<usize, TransportError> {
        self.calls.borrow_mut().push(Call::In(request, index));
        self.check(request, index)?;
        let Some(reply) = self.reply else {
            return Err(stall());
        };
        buf[..reply.len()].copy_from_slice(reply);
        Ok(reply.len())
    }

    /// Records the request with a copy of `data`.
    ///
    /// # Errors
    ///
    /// The scripted failure of this request.
    fn control_out(&self, request: u8, index: u16, data: &[u8]) -> Result<(), TransportError> {
        self.calls
            .borrow_mut()
            .push(Call::Out(request, index, data.to_vec()));
        self.check(request, index)
    }
}

/// The requests arrive in the order and form that AOA defines.
///
/// Test case: TC-035
/// Verifies: F-01
#[test]
fn sends_requests_in_order() {
    let device = Mock::new(Some(&[2, 0]));
    let version = start_accessory(&device, &AccessoryIdentity::default());
    assert!(matches!(version, Ok(2)), "{version:?}");

    let strings = [
        "Android",
        "Android Auto",
        "Android Auto receiver SDK",
        env!("CARGO_PKG_VERSION"),
        "https://github.com/honghai25985/android-auto-sdk",
        "0001",
    ];
    let mut expected = vec![Call::In(51, 0)];
    for (index, text) in (0..).zip(strings) {
        expected.push(Call::Out(52, index, [text.as_bytes(), b"\0"].concat()));
    }
    expected.push(Call::Out(53, 0, Vec::new()));
    assert_eq!(device.calls.into_inner(), expected);
}

/// Version 0 means no AOA support, and nothing else is sent.
///
/// Test case: TC-036
/// Verifies: F-01
#[test]
fn version_zero_is_unsupported() {
    let device = Mock::new(Some(&[0, 0]));
    let result = start_accessory(&device, &AccessoryIdentity::default());
    assert!(matches!(result, Err(AoaError::Unsupported)), "{result:?}");
    assert_eq!(device.calls.into_inner(), [Call::In(51, 0)]);
}

/// A stalled version request means no AOA support, and nothing else is sent.
///
/// Test case: TC-037
/// Verifies: F-01
#[test]
fn stall_is_unsupported() {
    let device = Mock::new(None);
    let result = start_accessory(&device, &AccessoryIdentity::default());
    assert!(matches!(result, Err(AoaError::Unsupported)), "{result:?}");
    assert_eq!(device.calls.into_inner(), [Call::In(51, 0)]);
}

/// A truncated version reply is rejected.
///
/// Test case: TC-038
/// Verifies: F-01
#[test]
fn one_byte_reply_is_short_reply() {
    let device = Mock::new(Some(&[2]));
    let result = start_accessory(&device, &AccessoryIdentity::default());
    assert!(
        matches!(result, Err(AoaError::ShortReply { len: 1 })),
        "{result:?}"
    );
    assert_eq!(device.calls.into_inner(), [Call::In(51, 0)]);
}

/// A string that does not fit in 256 bytes with its NUL, or that contains a
/// NUL, fails before the device is touched.
///
/// Test case: TC-039
/// Verifies: F-01
#[test]
fn string_too_long_or_with_nul_is_rejected_before_any_request() {
    let fits = "a".repeat(255);
    let device = Mock::new(Some(&[2, 0]));
    let identity = AccessoryIdentity {
        serial: &fits,
        ..AccessoryIdentity::default()
    };
    let version = start_accessory(&device, &identity);
    assert!(matches!(version, Ok(2)), "{version:?}");

    for bad in ["a".repeat(256), "a\0b".to_owned()] {
        let device = Mock::new(Some(&[2, 0]));
        let identity = AccessoryIdentity {
            serial: &bad,
            ..AccessoryIdentity::default()
        };
        let result = start_accessory(&device, &identity);
        assert!(
            matches!(result, Err(AoaError::InvalidString { index: 5 })),
            "{result:?}"
        );
        assert_eq!(device.calls.into_inner(), []);
    }
}

/// A failed request ends the sequence.
///
/// Test case: TC-040
/// Verifies: F-01
#[test]
fn transport_error_mid_sequence_stops() {
    let device = Mock {
        fail: Some((52, 2, || TransportError::Closed)),
        ..Mock::new(Some(&[2, 0]))
    };
    let result = start_accessory(&device, &AccessoryIdentity::default());
    assert!(
        matches!(result, Err(AoaError::Transport(TransportError::Closed))),
        "{result:?}"
    );
    // The version request and strings 0 to 2.
    assert_eq!(device.calls.into_inner().len(), 4);
}

/// A denied request keeps its own error, which carries the udev hint.
///
/// Test case: TC-041
/// Verifies: F-01
#[test]
fn denied_request_is_permission_denied() {
    // `sent`: requests made up to and including the denied one.
    for (request, index, sent) in [(51, 0, 1), (52, 0, 2), (53, 0, 8)] {
        let device = Mock {
            fail: Some((request, index, || TransportError::PermissionDenied)),
            ..Mock::new(Some(&[2, 0]))
        };
        let result = start_accessory(&device, &AccessoryIdentity::default());
        assert!(
            matches!(result, Err(AoaError::PermissionDenied)),
            "request {request}: {result:?}"
        );
        assert_eq!(device.calls.into_inner().len(), sent);
    }
}

/// Only the version request reads a stall as missing AOA support.
///
/// Test case: TC-042
/// Verifies: F-01
#[test]
fn stall_after_the_version_request_is_a_transport_error() {
    let device = Mock {
        fail: Some((52, 0, stall)),
        ..Mock::new(Some(&[2, 0]))
    };
    let result = start_accessory(&device, &AccessoryIdentity::default());
    assert!(
        matches!(&result, Err(AoaError::Transport(TransportError::Io(cause)))
            if cause.kind() == io::ErrorKind::Unsupported),
        "{result:?}"
    );
    assert_eq!(device.calls.into_inner().len(), 2);
}

/// A phone that leaves the bus during the start request can show up as a
/// disconnect, a timeout or a bus fault. All count as success there, and as a
/// failure before it. A refusal of the start request stays an error.
///
/// Test case: TC-056
/// Verifies: F-01
#[test]
fn disconnect_on_the_start_request_is_accepted() {
    let run = |request, error| {
        let device = Mock {
            fail: Some((request, 0, error)),
            ..Mock::new(Some(&[2, 0]))
        };
        start_accessory(&device, &AccessoryIdentity::default())
    };
    let lost: [fn() -> TransportError; 3] = [
        || TransportError::Closed,
        || TransportError::Timeout,
        || TransportError::Io(io::ErrorKind::Other.into()),
    ];
    for error in lost {
        let result = run(53, error);
        assert!(matches!(result, Ok(2)), "{:?}: {result:?}", error());
        for request in [51, 52] {
            let result = run(request, error);
            assert!(
                matches!(result, Err(AoaError::Transport(_))),
                "request {request}: {result:?}"
            );
        }
    }

    let result = run(53, stall);
    assert!(
        matches!(&result, Err(AoaError::Transport(TransportError::Io(cause)))
            if cause.kind() == io::ErrorKind::Unsupported),
        "{result:?}"
    );
    let result = run(53, || TransportError::PermissionDenied);
    assert!(
        matches!(result, Err(AoaError::PermissionDenied)),
        "{result:?}"
    );
}
