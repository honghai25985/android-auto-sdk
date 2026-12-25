//! Tests of the fake phone as a program.
//!
//! Responsibilities: that it serves connections with the chosen script and
//! refuses a wrong command line and an unusable video file.
//!
//! Does not own: the phone's behavior (see the other tests).
//!
//! Dependencies: the `aa-fake-phone` program, `rcgen`.
//!
//! Constraints: loopback only; the certificate is generated at run time. It
//! and the video file are written to the temporary directory and removed, and a
//! started program is killed, also when a test fails.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use rcgen::generate_simple_self_signed;

/// Longest wait for the program; long enough for a loaded host.
const TIMEOUT: Duration = Duration::from_secs(20);
/// Version request 6.1.
const VERSION_REQUEST: [u8; 10] = [0, 3, 0, 6, 0, 1, 0, 6, 0, 1];
/// Version response 6.1 with status "incompatible".
const VERSION_REFUSED: [u8; 12] = [0, 3, 0, 8, 0, 2, 0, 6, 0, 1, 0xFF, 0xFF];

/// A started program, killed on drop, so that a failed test leaves none.
struct Running(Child);

impl Drop for Running {
    /// Kills the program; it may have ended already.
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A temporary file, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    /// Writes `content` to the file `name` of this process.
    fn new(name: &str, content: &[u8]) -> Self {
        let path = std::env::temp_dir().join(format!("{}-{name}", std::process::id()));
        fs::write(&path, content).expect("temporary file");
        Self(path)
    }

    /// Returns the path as text.
    fn path(&self) -> &str {
        self.0.to_str().expect("path")
    }
}

impl Drop for Scratch {
    /// Removes the file; a failure only leaves it behind.
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// The program serves one connection after another with its script, and a
/// wrong command line ends it with status 2.
///
/// Test case: TC-167
/// Verifies: I-05
#[test]
fn serves_connections_with_the_chosen_script() {
    let program = env!("CARGO_BIN_EXE_aa-fake-phone");
    let own = generate_simple_self_signed(vec!["head unit".to_owned()]).expect("generate");
    let cert = Scratch::new("aa-fake-phone.pem", own.cert.pem().as_bytes());

    let child = Command::new(program)
        .args(["--accept", cert.path()])
        .args([
            "--listen",
            "127.0.0.1:0",
            "--script",
            "incompatible-version",
        ])
        .stdout(Stdio::piped())
        .spawn()
        .expect("start");
    let mut running = Running(child);
    // Kept open, because the program prints a line for each connection.
    let mut output = BufReader::new(running.0.stdout.take().expect("output"));
    let mut first = String::new();
    output.read_line(&mut first).expect("line");
    let address = first.trim().strip_prefix("listening on ").expect("address");
    for _ in 0..2 {
        let mut link = TcpStream::connect(address).expect("connect");
        link.set_read_timeout(Some(TIMEOUT)).expect("timeout");
        link.write_all(&VERSION_REQUEST).expect("write");
        let mut answer = [0; VERSION_REFUSED.len()];
        link.read_exact(&mut answer).expect("read");
        assert_eq!(answer, VERSION_REFUSED);
    }
    drop(running);
    drop(output);

    let wrong = Command::new(program)
        .args(["--script", "normal"])
        .output()
        .expect("run");
    assert_eq!(wrong.status.code(), Some(2));
}

/// A video file that cannot be split into pictures ends the program before it
/// listens.
///
/// Test case: TC-226
/// Verifies: I-05
#[test]
fn unusable_video_is_refused_at_start() {
    let own = generate_simple_self_signed(vec!["head unit".to_owned()]).expect("generate");
    let cert = Scratch::new("aa-fake-phone-video.pem", own.cert.pem().as_bytes());
    let video = Scratch::new("aa-fake-phone-video.h264", b"not a video");

    let refused = Command::new(env!("CARGO_BIN_EXE_aa-fake-phone"))
        .args(["--accept", cert.path()])
        .args(["--listen", "127.0.0.1:0"])
        .args(["--video", video.path()])
        .output()
        .expect("run");

    assert_eq!(refused.status.code(), Some(1));
    assert!(refused.stdout.is_empty(), "it listened");
    let error = String::from_utf8_lossy(&refused.stderr);
    assert!(error.contains("delimiter"), "{error}");
}
