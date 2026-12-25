//! The `run` command: projection sessions with a phone, over USB or TCP.
//!
//! Responsibilities: loading the credentials, connecting, printing what
//! happens and stopping on a line of input.
//!
//! Does not own: the session and reconnection (see `aa-runtime`), TLS or the
//! transports.
//!
//! Dependencies: `aa-runtime`, `aa-core`, `aa-tls`, `aa-platform`,
//! `aa-adapter-tcp`, `aa-adapter-usb`.
//!
//! Constraints: prints no key text, message bytes or phone identity; there is
//! no service yet, so the phone is offered none.

use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use aa_adapter_usb::{AccessoryIdentity, NusbBus, UsbId, open_accessory, recover_accessory};
use aa_core::{Engine, HeadUnit, Limits, TlsError};
use aa_platform::Transport;
use aa_runtime::{Attempt, Host, Options, Report, run};
use aa_tls::TlsClient;

/// Longest wait for a TCP connection. Project default.
const TCP_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest wait for the phone to come back in accessory mode. Project default,
/// not measured.
pub(crate) const USB_TIMEOUT: Duration = Duration::from_secs(10);

/// Where the phone is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Link {
    /// The USB ID of the phone before it enters accessory mode.
    Usb(UsbId),
    /// The address that the phone, or a stand-in for it, listens on.
    Tcp(SocketAddr),
}

/// What `run` was asked to do.
#[derive(Debug, PartialEq)]
pub(crate) struct Settings {
    /// File with the certificate chain, PEM.
    pub certificate: PathBuf,
    /// File with its private key, PEM.
    pub key: PathBuf,
    /// Where the phone is.
    pub link: Link,
}

/// The application as the runner sees it.
struct App {
    /// TLS with the credentials.
    tls: TlsClient,
    /// Where the phone is.
    link: Link,
}

impl Host for App {
    type Error = String;

    /// Connects over TCP, or switches the phone to accessory mode and opens
    /// it, resetting it first after a failure. A reset that fails is printed,
    /// and the phone is opened all the same.
    ///
    /// # Errors
    ///
    /// The adapter's reason, as text.
    fn connect(&mut self, attempt: Attempt) -> Result<Transport, String> {
        match self.link {
            Link::Tcp(address) => {
                aa_adapter_tcp::connect(address, TCP_TIMEOUT).map_err(|e| e.to_string())
            }
            Link::Usb(phone) => {
                if attempt == Attempt::Recover
                    && let Err(error) = recover_accessory(&NusbBus, USB_TIMEOUT)
                {
                    eprintln!("cannot reset the phone: {error}");
                }
                open_accessory(&NusbBus, phone, &AccessoryIdentity::default(), USB_TIMEOUT)
                    .map_err(|e| e.to_string())
            }
        }
    }

    /// Returns an engine with a new TLS connection and no service.
    ///
    /// # Errors
    ///
    /// As [`TlsClient::connect`].
    fn engine(&mut self, now: Instant) -> Result<Engine, TlsError> {
        let tls = self.tls.connect()?;
        Ok(Engine::new(
            Limits::default(),
            HeadUnit::default(),
            tls,
            now,
        ))
    }

    /// Prints events to standard output and failures to standard error.
    fn report(&mut self, report: Report<'_>) {
        match report {
            // `Event` prints no message bytes.
            Report::Event(event) => println!("{event:?}"),
            Report::ConnectFailed(reason) => eprintln!("cannot connect: {reason}"),
            Report::LinkLost(error) => eprintln!("link lost: {error}"),
            Report::Waiting(pause) => println!("connecting again in {pause:?}"),
            _ => {}
        }
    }
}

/// Runs sessions until a line arrives on standard input. Without one, such as
/// on a closed input, the process has to be killed.
///
/// # Errors
///
/// A message for the user if a credential file cannot be read or used, before
/// any connection, or if the runner gives up.
///
/// Satisfies: F-05, F-07
pub(crate) fn run_command(settings: &Settings) -> Result<(), String> {
    let certificate = read(&settings.certificate)?;
    let key = read(&settings.key)?;
    let tls = TlsClient::new(&certificate, &key).map_err(|error| error.to_string())?;
    let mut app = App {
        tls,
        link: settings.link,
    };
    let stop = Arc::new(AtomicBool::new(false));
    stop_on_input(Arc::clone(&stop));
    println!("press Enter to stop");
    run(&mut app, Options::default(), &stop).map_err(|error| error.to_string())
}

/// Returns the content of `path`.
///
/// # Errors
///
/// A message that names the file and why it cannot be read.
fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))
}

/// Sets `stop` once a line arrives on standard input. The thread ends with the
/// process.
fn stop_on_input(stop: Arc<AtomicBool>) {
    thread::spawn(move || {
        let mut line = String::new();
        if matches!(io::stdin().read_line(&mut line), Ok(read) if read > 0) {
            stop.store(true, Ordering::Relaxed);
        }
    });
}
