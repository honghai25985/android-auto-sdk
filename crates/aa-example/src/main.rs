//! `aa-example`: the example application of the SDK.
//!
//! Responsibilities: the command line, and the `probe` command, which switches
//! a phone to accessory mode and opens it.
//!
//! Does not own: USB access (see `aa-adapter-usb`) or a projection session,
//! which does not exist yet.
//!
//! Dependencies: `aa-adapter-usb`.
//!
//! Constraints: sends USB requests only to the device given on the command
//! line.

#![forbid(unsafe_code)]

use std::env;
use std::process::ExitCode;
use std::time::Duration;

use aa_adapter_usb::{
    AccessoryIdentity, AoaError, Bus, NusbBus, UsbId, is_accessory, open_accessory,
};

/// Shown when the command line is not understood.
const USAGE: &str = "usage: aa-example probe --device vvvv:pppp";
/// Exit status for a wrong command line, as is common for Unix tools.
const EXIT_USAGE: u8 = 2;
/// Longest wait for the phone to come back in accessory mode. Project default,
/// not measured.
const PROBE_TIMEOUT: Duration = Duration::from_secs(10);

/// Runs the command given on the command line.
///
/// Exit status: 0 on success, 1 if the phone could not be opened, 2 for a wrong
/// command line. Errors go to standard error.
fn main() -> ExitCode {
    // Not `env::args`, which panics on an argument that is not Unicode. A lossy
    // copy cannot parse as a USB ID, so such an argument is still rejected.
    let args: Vec<String> = env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let phone = match parse_args(&args) {
        Ok(phone) => phone,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    match probe(&NusbBus, phone) {
        Ok(accessory) => {
            println!("accessory open: {accessory}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Returns the device named by `args`, the arguments after the program name.
///
/// # Errors
///
/// A message for the user if `args` is not a valid `probe` command.
fn parse_args(args: &[String]) -> Result<UsbId, String> {
    match args {
        [command, option, id] if command == "probe" && option == "--device" => {
            id.parse().map_err(|error| format!("{error}\n{USAGE}"))
        }
        _ => Err(USAGE.to_owned()),
    }
}

/// Opens `phone` as an accessory, closes it again and returns the ID it has in
/// accessory mode.
///
/// Blocks for the USB requests plus at most [`PROBE_TIMEOUT`].
///
/// # Errors
///
/// As [`open_accessory`].
///
/// Satisfies: F-01
fn probe(bus: &impl Bus, phone: UsbId) -> Result<UsbId, AoaError> {
    let _link = open_accessory(bus, phone, &AccessoryIdentity::default(), PROBE_TIMEOUT)?;
    // The link does not carry the ID, so look it up while the device is open.
    bus.devices()?
        .into_iter()
        .find(|id| is_accessory(*id))
        .ok_or(AoaError::NoDevice)
}

#[cfg(test)]
mod tests {
    //! Unit tests of the command line; they touch no device.

    use super::*;

    /// Parses `line`, split at spaces.
    fn parse(line: &str) -> Result<UsbId, String> {
        let args: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        parse_args(&args)
    }

    /// Only a complete `probe` command names a device; anything else prints the
    /// usage and touches no device.
    ///
    /// Test case: TC-060
    /// Verifies: F-01
    #[test]
    fn only_a_complete_probe_command_is_accepted() {
        let phone = UsbId {
            vendor: 0x1234,
            product: 0xABCD,
        };
        assert_eq!(parse("probe --device 1234:abcd"), Ok(phone));
        for bad in [
            "",
            "probe",
            "probe --device",
            "probe --device phone",
            "probe --device 1234:abcd extra",
            "scan --device 1234:abcd",
        ] {
            assert!(parse(bad).unwrap_err().contains(USAGE), "{bad:?}");
        }
    }
}
