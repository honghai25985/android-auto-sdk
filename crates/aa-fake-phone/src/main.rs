//! The fake phone as a program, to try the head unit without a phone.
//!
//! Responsibilities: the command line, listening and serving one connection at
//! a time.
//!
//! Does not own: the phone's behavior (see the library).
//!
//! Dependencies: the `aa-fake-phone` library, `rustls` to read PEM.
//!
//! Constraints: for tests only. It accepts one head unit certificate and needs
//! no key of the head unit.

#![forbid(unsafe_code)]

use std::env;
use std::net::{SocketAddr, TcpListener};
use std::process::ExitCode;
use std::time::Duration;

use aa_fake_phone::{FakePhone, Script, serve};
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;

/// Shown when the command line is not understood.
const USAGE: &str = "usage: aa-fake-phone --accept <head unit certificate.pem> --listen ip:port \
[--script normal|incompatible-version|silent|goodbye|disconnect|bad-frame]";
/// Exit status for a wrong command line, as is common for Unix tools.
const EXIT_USAGE: u8 = 2;
/// Longest silence of a head unit before the phone takes the next connection.
/// A head unit pings every 1.5 s, so this is long past a live one.
const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// What the command line asks for.
struct Request {
    /// File with the accepted head unit certificate, PEM.
    certificate: String,
    /// Where to listen.
    address: SocketAddr,
    /// What the phone does.
    script: Script,
}

/// Serves connections until the process is killed.
///
/// Exit status: 1 if it cannot start, 2 for a wrong command line. Errors go to
/// standard error.
fn main() -> ExitCode {
    let args: Vec<String> = env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect();
    let Some(request) = parse_args(&args) else {
        eprintln!("{USAGE}");
        return ExitCode::from(EXIT_USAGE);
    };
    match listen(&request) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Returns what `args` ask for, or `None` if they are not understood.
fn parse_args(args: &[String]) -> Option<Request> {
    let (mut certificate, mut address, mut script) = (None, None, Script::Normal);
    for pair in args.chunks(2) {
        let [option, value] = pair else { return None };
        match option.as_str() {
            "--accept" => certificate = Some(value.clone()),
            "--listen" => address = Some(value.parse().ok()?),
            "--script" => {
                script = match value.as_str() {
                    "normal" => Script::Normal,
                    "incompatible-version" => Script::IncompatibleVersion,
                    "silent" => Script::Silent,
                    "goodbye" => Script::Goodbye,
                    "disconnect" => Script::Disconnect,
                    "bad-frame" => Script::BadFrame,
                    _ => return None,
                }
            }
            _ => return None,
        }
    }
    Some(Request {
        certificate: certificate?,
        address: address?,
        script,
    })
}

/// Listens and serves one connection after another, printing how each ended.
///
/// # Errors
///
/// A message if the certificate cannot be read or the address cannot be used.
fn listen(request: &Request) -> Result<(), String> {
    let accepted = CertificateDer::from_pem_file(&request.certificate)
        .map_err(|error| format!("cannot read {}: {error}", request.certificate))?;
    let listener = TcpListener::bind(request.address).map_err(|error| error.to_string())?;
    let address = listener.local_addr().map_err(|error| error.to_string())?;
    println!("listening on {address}");
    for stream in listener.incoming() {
        let ended = stream
            .map_err(|error| error.to_string())
            .and_then(|mut stream| {
                stream
                    .set_read_timeout(Some(READ_TIMEOUT))
                    .map_err(|error| error.to_string())?;
                let mut phone = FakePhone::new(accepted.to_vec(), request.script)
                    .map_err(|error| error.to_string())?;
                serve(&mut phone, &mut stream).map_err(|error| error.to_string())
            });
        match ended {
            Ok(()) => println!("connection ended"),
            Err(error) => println!("connection failed: {error}"),
        }
    }
    Ok(())
}
