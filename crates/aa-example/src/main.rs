//! `aa-example`: the example application of the SDK.
//!
//! Responsibilities: the command line, and the `probe` command, which switches
//! a phone to accessory mode and opens it. The `run` command is in `session`.
//!
//! Does not own: USB access (see `aa-adapter-usb`) or the session (see
//! `aa-runtime`).
//!
//! Dependencies: `aa-adapter-usb`, the `session` module.
//!
//! Constraints: sends USB requests only to the device given on the command
//! line, or to a phone that is already in accessory mode.

#![forbid(unsafe_code)]

/// Writes a line to standard output, like `println!`, but drops it when nobody
/// reads any more: a panic would end a session without a goodbye.
macro_rules! say {
    ($($line:tt)*) => {{
        use std::io::Write as _;
        // Nothing can be done about a lost reader.
        let _ = writeln!(std::io::stdout(), $($line)*);
    }};
}

/// Like [`say!`], for standard error: `eprintln!` panics in the same way.
macro_rules! complain {
    ($($line:tt)*) => {{
        use std::io::Write as _;
        // Nothing can be done about a lost reader.
        let _ = writeln!(std::io::stderr(), $($line)*);
    }};
}

mod session;
mod sound;

use std::env;
use std::process::ExitCode;

use aa_adapter_usb::{
    AccessoryIdentity, AoaError, Bus, NusbBus, UsbId, is_accessory, open_accessory,
};

use session::{Link, Pipelines, Settings, USB_TIMEOUT, run_command};

/// Shown when the command line is not understood.
const USAGE: &str = "usage: aa-example probe --device vvvv:pppp
       aa-example run --cert <file> --key <file> (--device vvvv:pppp | --tcp ip:port)
                  [--sink <element> | --video <pipeline>]
                  [--audio-out <pipeline>] [--audio-in <pipeline>]";
/// Exit status for a wrong command line, as is common for Unix tools.
const EXIT_USAGE: u8 = 2;

/// What the command line asks for.
#[derive(Debug, PartialEq)]
enum Request {
    /// Check that a phone enters accessory mode.
    Probe(UsbId),
    /// Hold sessions with a phone.
    Run(Settings),
}

/// Runs the command given on the command line.
///
/// Exit status: 0 on success, 1 if the command failed, 2 for a wrong command
/// line. Errors go to standard error.
fn main() -> ExitCode {
    // Not `env::args`, which panics on an argument that is not Unicode. A lossy
    // copy cannot parse as a USB ID or address, so such an argument is rejected
    // there; as a file name it is not found.
    let args: Vec<String> = env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let request = match parse_args(&args) {
        Ok(request) => request,
        Err(message) => {
            complain!("{message}");
            return ExitCode::from(EXIT_USAGE);
        }
    };
    let result = match request {
        Request::Probe(phone) => probe(&NusbBus, phone)
            .map(|accessory| say!("accessory open: {accessory}"))
            .map_err(|error| error.to_string()),
        Request::Run(settings) => run_command(&settings),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            complain!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Returns what `args`, the arguments after the program name, ask for.
///
/// # Errors
///
/// A message for the user if `args` is not a valid command.
fn parse_args(args: &[String]) -> Result<Request, String> {
    let usage = || USAGE.to_owned();
    let id = |text: &str| text.parse().map_err(|error| format!("{error}\n{USAGE}"));
    match args {
        [command, option, phone] if command == "probe" && option == "--device" => {
            id(phone).map(Request::Probe)
        }
        [
            command,
            cert,
            certificate,
            key,
            key_file,
            link,
            target,
            rest @ ..,
        ] if command == "run" && cert == "--cert" && key == "--key" => {
            let pipelines = parse_pipelines(rest).ok_or_else(usage)?;
            let link = match link.as_str() {
                "--device" => Link::Usb(id(target)?),
                "--tcp" => Link::Tcp(target.parse().map_err(|_| usage())?),
                _ => return Err(usage()),
            };
            Ok(Request::Run(Settings {
                certificate: certificate.into(),
                key: key_file.into(),
                link,
                pipelines,
            }))
        }
        _ => Err(usage()),
    }
}

/// Returns the pipelines that the options at the end of `run` name, or `None`
/// if an option is unknown, repeated or has no value, or if both `--sink` and
/// `--video` are given.
fn parse_pipelines(options: &[String]) -> Option<Pipelines> {
    let mut pipelines = Pipelines::default();
    for option in options.chunks(2) {
        let [name, value] = option else {
            return None;
        };
        let slot = match name.as_str() {
            "--sink" => &mut pipelines.sink,
            "--video" => &mut pipelines.video,
            "--audio-out" => &mut pipelines.audio_out,
            "--audio-in" => &mut pipelines.audio_in,
            _ => return None,
        };
        if slot.replace(value.clone()).is_some() {
            return None;
        }
    }
    let two_windows = pipelines.sink.is_some() && pipelines.video.is_some();
    (!two_windows).then_some(pipelines)
}

/// Opens `phone` as an accessory, closes it again and returns the ID it has in
/// accessory mode.
///
/// Blocks for the USB requests plus at most [`USB_TIMEOUT`].
///
/// # Errors
///
/// As [`open_accessory`].
///
/// Satisfies: F-01
fn probe(bus: &impl Bus, phone: UsbId) -> Result<UsbId, AoaError> {
    let _link = open_accessory(bus, phone, &AccessoryIdentity::default(), USB_TIMEOUT)?;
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
    fn parse(line: &str) -> Result<Request, String> {
        let args: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
        parse_args(&args)
    }

    /// Only a complete command is accepted; anything else prints the usage and
    /// touches no device.
    ///
    /// Test case: TC-060
    /// Verifies: F-01
    #[test]
    fn only_a_complete_command_is_accepted() {
        let phone = UsbId {
            vendor: 0x1234,
            product: 0xABCD,
        };
        assert_eq!(parse("probe --device 1234:abcd"), Ok(Request::Probe(phone)));
        let run = |link| {
            Ok(Request::Run(Settings {
                certificate: "c.pem".into(),
                key: "k.pem".into(),
                link,
                pipelines: Pipelines::default(),
            }))
        };
        assert_eq!(
            parse("run --cert c.pem --key k.pem --device 1234:abcd"),
            run(Link::Usb(phone))
        );
        assert_eq!(
            parse("run --cert c.pem --key k.pem --tcp 127.0.0.1:5277"),
            run(Link::Tcp(([127, 0, 0, 1], 5277).into()))
        );
        let named = parse("run --cert c.pem --key k.pem --device 1234:abcd --sink ximagesink");
        assert!(
            matches!(&named, Ok(Request::Run(settings)) if settings.pipelines.sink.as_deref() == Some("ximagesink")),
            "{named:?}"
        );
        for bad in [
            "",
            "probe",
            "probe --device",
            "probe --device phone",
            "probe --device 1234:abcd extra",
            "scan --device 1234:abcd",
            "run --cert c.pem --key k.pem",
            "run --cert c.pem --key k.pem --tcp localhost",
            "run --cert c.pem --key k.pem --serial 1",
            "run --cert c.pem --key k.pem --tcp 127.0.0.1:5277 --sink",
            "run --cert c.pem --key k.pem --tcp 127.0.0.1:5277 --window ximagesink",
            "run --key k.pem --cert c.pem --tcp 127.0.0.1:5277",
        ] {
            assert!(parse(bad).unwrap_err().contains(USAGE), "{bad:?}");
        }
    }

    /// Each pipeline option takes its description, in any order, once, and
    /// `--video` excludes `--sink`.
    ///
    /// Test case: TC-260
    /// Verifies: F-08, F-11, F-12
    #[test]
    fn pipelines_are_taken_from_the_command_line() {
        let line = "run --cert c.pem --key k.pem --tcp 127.0.0.1:5277";
        let run = |options: &[&str]| {
            let args: Vec<String> = line
                .split(' ')
                .chain(options.iter().copied())
                .map(str::to_owned)
                .collect();
            parse_args(&args)
        };
        let all = run(&[
            "--audio-in",
            "a ! b",
            "--video",
            "c ! d",
            "--audio-out",
            "e",
        ]);
        let expected = Pipelines {
            sink: None,
            video: Some("c ! d".to_owned()),
            audio_out: Some("e".to_owned()),
            audio_in: Some("a ! b".to_owned()),
        };
        assert!(
            matches!(&all, Ok(Request::Run(settings)) if settings.pipelines == expected),
            "{all:?}"
        );
        for bad in [
            &["--video"][..],
            &["--video", "a", "--video", "b"],
            &["--video", "a", "--sink", "b"],
            &["--speaker", "a"],
        ] {
            assert!(run(bad).unwrap_err().contains(USAGE), "{bad:?}");
        }
    }
}
