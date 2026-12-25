//! Tests of the `run` command, as a program, against the fake phone.
//!
//! Responsibilities: a session over TCP that a line of input stops, and the
//! refusal of unreadable credentials before any connection, and that lost
//! readers of its output do not end the program.
//!
//! Does not own: the runner (see `aa-runtime`) or USB.
//!
//! Dependencies: the `aa-example` program, `aa-fake-phone`, `rcgen`.
//!
//! Constraints: loopback only and no display; the certificate and key are
//! generated at run time, written to the temporary directory and removed.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use aa_fake_phone::{FakePhone, Script, serve};
use rcgen::generate_simple_self_signed;

/// Options that keep a program with a window off the display.
const NO_WINDOW: &[&str] = if cfg!(feature = "gstreamer") {
    &["--sink", "fakesink"]
} else {
    &[]
};
/// Longest wait of the phone for the program; long enough for a loaded host.
const TIMEOUT: Duration = Duration::from_secs(20);

/// A directory that is removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    /// Makes an empty directory for the test `name`.
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("aa-example-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).expect("directory");
        Self(path)
    }
}

impl Drop for Scratch {
    /// Removes the directory; a failure only leaves it behind.
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Starts the program with `args`.
fn start(args: &[&str]) -> Child {
    Command::new(env!("CARGO_BIN_EXE_aa-example"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start")
}

/// The program authenticates, reports the services and stops on a line of
/// input.
///
/// Test case: TC-165
/// Verifies: F-05, F-07
#[test]
fn runs_a_session_until_enter() {
    let dir = Scratch::new("session");
    let own = generate_simple_self_signed(vec!["head unit".to_owned()]).expect("generate");
    let cert = dir.0.join("cert.pem");
    let key = dir.0.join("key.pem");
    fs::write(&cert, own.cert.pem()).expect("certificate");
    fs::write(&key, own.signing_key.serialize_pem()).expect("key");

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
    let address = listener.local_addr().expect("address").to_string();
    let accepted = own.cert.der().to_vec();
    let phone = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        stream.set_read_timeout(Some(TIMEOUT)).expect("timeout");
        let mut phone = FakePhone::new(accepted, Script::Normal).expect("phone");
        serve(&mut phone, &mut stream)
    });

    let args = [
        "run",
        "--cert",
        cert.to_str().expect("path"),
        "--key",
        key.to_str().expect("path"),
        "--tcp",
        &address,
    ];
    let mut program = start(&[&args, NO_WINDOW].concat());
    let mut lines = BufReader::new(program.stdout.take().expect("output")).lines();
    // A program that waits to connect again has failed; stop reading then, as
    // it would print such lines for ever.
    let found = lines
        .by_ref()
        .map(|line| line.expect("line"))
        .find(|line| line.contains("ServicesAdvertised") || line.starts_with("connecting again"));
    if !found.is_some_and(|line| line.contains("ServicesAdvertised")) {
        program.kill().expect("kill");
        panic!("no session");
    }
    program
        .stdin
        .take()
        .expect("input")
        .write_all(b"\n")
        .expect("enter");
    let rest: Vec<String> = lines.map(|line| line.expect("line")).collect();
    assert!(program.wait().expect("end").success(), "{rest:?}");
    assert!(
        rest.iter().any(|line| line.contains("LocalShutdown")),
        "{rest:?}"
    );
    assert_eq!(phone.join().expect("phone"), Ok(()));
}

/// Unreadable or unusable credentials end the program before it connects, and
/// no key text is printed.
///
/// Test case: TC-166
/// Verifies: F-05, Q-04
#[test]
fn bad_credentials_connect_to_nothing() {
    let dir = Scratch::new("credentials");
    let own = generate_simple_self_signed(vec!["head unit".to_owned()]).expect("generate");
    let good = dir.0.join("cert.pem");
    fs::write(&good, own.cert.pem()).expect("certificate");
    let good = good.to_str().expect("path");
    let secret = dir.0.join("key.pem");
    fs::write(&secret, "SECRET-TEXT").expect("key");
    let secret = secret.to_str().expect("path");
    let missing = dir.0.join("missing.pem");
    let missing = missing.to_str().expect("path");

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
    listener.set_nonblocking(true).expect("non-blocking");
    let address = listener.local_addr().expect("address").to_string();
    for (cert, key, expected) in [
        (missing, secret, "missing.pem"),
        (secret, secret, "certificate"),
        (good, missing, "missing.pem"),
        (good, secret, "key"),
    ] {
        let mut program = start(&["run", "--cert", cert, "--key", key, "--tcp", &address]);
        let mut error = String::new();
        program
            .stderr
            .take()
            .expect("errors")
            .read_to_string(&mut error)
            .expect("read");
        assert_eq!(program.wait().expect("end").code(), Some(1), "{error}");
        assert!(error.contains(expected), "{error}");
        assert!(!error.contains("SECRET-TEXT"), "{error}");
    }
    assert!(listener.accept().is_err(), "the program connected");
}

/// Losing the reader of standard output and error does not end the program, which still
/// stops on a line of input.
///
/// Test case: TC-290
/// Verifies: F-07
#[test]
fn a_closed_output_does_not_end_the_program() {
    let dir = Scratch::new("closed-output");
    let own = generate_simple_self_signed(vec!["head unit".to_owned()]).expect("generate");
    let cert = dir.0.join("cert.pem");
    let key = dir.0.join("key.pem");
    fs::write(&cert, own.cert.pem()).expect("certificate");
    fs::write(&key, own.signing_key.serialize_pem()).expect("key");
    let (reader, writer) = std::io::pipe().expect("pipe");
    drop(reader);

    let mut program = Command::new(env!("CARGO_BIN_EXE_aa-example"))
        .args(["run", "--cert", cert.to_str().expect("path")])
        .args(["--key", key.to_str().expect("path")])
        // Nothing listens there; no phone is needed.
        .args(["--tcp", "127.0.0.1:1"])
        .args(NO_WINDOW)
        .stdin(Stdio::piped())
        .stdout(writer.try_clone().expect("pipe"))
        .stderr(writer)
        .spawn()
        .expect("start");
    program
        .stdin
        .take()
        .expect("input")
        .write_all(b"\n")
        .expect("write");
    let started = Instant::now();
    let status = loop {
        if let Some(status) = program.try_wait().expect("wait") {
            break status;
        }
        if started.elapsed() > TIMEOUT {
            let _ = program.kill();
            panic!("the program did not stop");
        }
        thread::sleep(Duration::from_millis(10));
    };
    assert!(status.success(), "{status}");
}
