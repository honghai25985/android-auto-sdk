//! The fake phone as a program, to try the head unit without a phone.
//!
//! Responsibilities: the command line, reading the video file, listening,
//! serving one connection at a time and printing the input it receives.
//!
//! Does not own: the phone's behavior (see the library).
//!
//! Dependencies: the `aa-fake-phone` library, `rustls` to read PEM.
//!
//! Constraints: for tests only. It accepts one head unit certificate and needs
//! no key of the head unit.

#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use aa_fake_phone::{FakePhone, Script, serve};
use rustls::pki_types::CertificateDer;
use rustls::pki_types::pem::PemObject;

/// Shown when the command line is not understood.
const USAGE: &str = "usage: aa-fake-phone --accept <head unit certificate.pem> --listen ip:port \
[--script normal|incompatible-version|silent|goodbye|disconnect|bad-frame] [--video <file.h264>]";
/// Exit status for a wrong command line, as is common for Unix tools.
const EXIT_USAGE: u8 = 2;
/// Longest silence of a head unit, or wait for it to take data, before the
/// phone takes the next connection. A head unit pings every 1.5 s, so this is long past a live one.
const PEER_TIMEOUT: Duration = Duration::from_secs(30);
/// Wait for input of a projecting phone: short enough for 30 pictures a second.
const PLAY_TIMEOUT: Duration = Duration::from_millis(10);
/// Pause after a failed `accept`, so that a lasting failure does not spin.
const ACCEPT_PAUSE: Duration = Duration::from_secs(1);

/// Writes a line to standard output, like `println!`, but drops it when nobody
/// reads any more, so that the phone keeps serving.
macro_rules! say {
    ($($line:tt)*) => {{
        use std::io::Write as _;
        // Nothing can be done about a lost reader.
        let _ = writeln!(std::io::stdout(), $($line)*);
    }};
}

/// What the command line asks for.
struct Request {
    /// File with the accepted head unit certificate, PEM.
    certificate: String,
    /// Where to listen.
    address: SocketAddr,
    /// What the phone does.
    script: Script,
    /// File with the stream to project.
    video: Option<String>,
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
    let mut video = None;
    for pair in args.chunks(2) {
        let [option, value] = pair else { return None };
        match option.as_str() {
            "--accept" => certificate = Some(value.clone()),
            "--video" => video = Some(value.clone()),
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
        video,
    })
}

/// Listens and serves one connection after another, printing how each ended.
///
/// # Errors
///
/// A message if the certificate or the video file cannot be read, the video
/// has no access unit delimiter or the address cannot be used.
fn listen(request: &Request) -> Result<(), String> {
    let accepted = CertificateDer::from_pem_file(&request.certificate)
        .map_err(|error| format!("cannot read {}: {error}", request.certificate))?;
    let video = match &request.video {
        Some(file) => Some(fs::read(file).map_err(|error| format!("cannot read {file}: {error}"))?),
        None => None,
    };
    // Refuse an unusable file now, not at each connection.
    if let Some(video) = &video {
        FakePhone::new(accepted.to_vec(), request.script)
            .and_then(|mut phone| phone.project(video, drop))
            .map_err(|error| error.to_string())?;
    }
    let listener = TcpListener::bind(request.address).map_err(|error| error.to_string())?;
    let address = listener.local_addr().map_err(|error| error.to_string())?;
    say!("listening on {address}");
    for stream in listener.incoming() {
        if stream.is_err() {
            // Such as no free file handle, which lasts a while.
            thread::sleep(ACCEPT_PAUSE);
        }
        let ended = stream
            .map_err(|error| error.to_string())
            .and_then(|mut stream| speak(&mut stream, &accepted, request.script, video.as_deref()));
        match ended {
            Ok(()) => say!("connection ended"),
            Err(error) => say!("connection failed: {error}"),
        }
    }
    Ok(())
}

/// Speaks for a new phone on `stream`, projecting `video` if given and
/// printing its input.
///
/// # Errors
///
/// A message if the phone cannot be made or the connection fails.
fn speak(
    stream: &mut TcpStream,
    accepted: &CertificateDer<'_>,
    script: Script,
    video: Option<&[u8]>,
) -> Result<(), String> {
    let timeout = video.map_or(PEER_TIMEOUT, |_| PLAY_TIMEOUT);
    stream
        .set_read_timeout(Some(timeout))
        .and_then(|()| stream.set_write_timeout(Some(PEER_TIMEOUT)))
        .map_err(|error| error.to_string())?;
    let mut phone = FakePhone::new(accepted.to_vec(), script).map_err(|error| error.to_string())?;
    if let Some(video) = video {
        phone
            .project(video, |touch| say!("input: {touch}"))
            .map_err(|error| error.to_string())?;
    }
    serve(&mut phone, stream).map_err(|error| error.to_string())
}
