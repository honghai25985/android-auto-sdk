//! Tests of the phone that projects: it opens the video and touch channels,
//! sends its picture and reports the touches, keys and knob turns it
//! receives.
//!
//! Responsibilities: a projection between the core and the fake phone.
//!
//! Does not own: showing the video (see `aa-adapter-gstreamer`).
//!
//! Dependencies: `aa-fake-phone`, `aa-core`, `aa-tls`, `rcgen`;
//! `data/checkers.h264`, one 800 by 480 picture made with `videotestsrc` and
//! `x264enc`.
//!
//! Constraints: loopback only; certificates are generated at run time.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use aa_core::{
    Engine, Event, FrameRate, HeadUnit, Key, Limits, Resolution, Service, TouchAction,
    TouchPointer, VideoConfig,
};
use aa_fake_phone::{FakeError, FakePhone, Script, serve};
use aa_tls::TlsClient;
use rcgen::generate_simple_self_signed;

/// The picture that the phone projects.
const PICTURE: &[u8] = include_bytes!("../data/checkers.h264");

/// Moves frames both ways until both sides are quiet, and returns the events.
fn pump(engine: &mut Engine, phone: &mut FakePhone) -> Vec<Event> {
    let mut moved = true;
    while moved {
        moved = false;
        while let Some(frame) = engine.poll_transmit() {
            moved = true;
            phone.receive(&frame).expect("the phone accepts the frame");
        }
        while let Some(frame) = phone.poll_transmit() {
            moved = true;
            engine.receive(&frame, Instant::now());
        }
    }
    std::iter::from_fn(|| engine.poll_event()).collect()
}

/// A projecting phone opens its channels, starts its video, sends the picture
/// each time it is asked to and reports a touch, a key and a turn of the knob.
///
/// Test case: TC-220
/// Verifies: I-05, F-08, F-09, F-14
#[test]
fn phone_projects_and_reports_touches() {
    let own = generate_simple_self_signed(vec!["head unit".to_owned()]).expect("generate");
    let client = TlsClient::new(
        own.cert.pem().as_bytes(),
        own.signing_key.serialize_pem().as_bytes(),
    )
    .expect("credentials");
    let mut head_unit = HeadUnit::default();
    let video = VideoConfig::new(Resolution::R800x480, FrameRate::Fps30, 140);
    let input = Service::touch(3, 800, 480).with_keys(&[Key::Home, Key::Rotary]);
    head_unit.services = vec![Service::video(2, video), input];
    let tls = client.connect().expect("connect");
    let mut engine = Engine::new(Limits::default(), head_unit, tls, Instant::now());

    let touches = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&touches);
    let mut phone = FakePhone::new(own.cert.der().to_vec(), Script::Normal).expect("phone");
    phone
        .project(PICTURE, move |touch| seen.lock().expect("lock").push(touch))
        .expect("project");
    assert!(!phone.projecting());

    let events = pump(&mut engine, &mut phone);
    assert!(phone.projecting(), "{events:?}");
    assert!(
        events
            .iter()
            .any(|e| matches!(e, Event::VideoStarted { .. }))
    );

    for _ in 0..2 {
        phone.play().expect("play");
        let pictures: Vec<usize> = pump(&mut engine, &mut phone)
            .iter()
            .filter_map(|event| match event {
                Event::VideoData { data, .. } => Some(data.len()),
                _ => None,
            })
            .collect();
        assert_eq!(pictures, [PICTURE.len()]);
    }

    let pointer = TouchPointer::new(0, 4, 2);
    engine
        .send_touch(TouchAction::Down, 0, &[pointer], Instant::now())
        .expect("touch");
    pump(&mut engine, &mut phone);
    engine
        .send_key(Key::Home, true, Instant::now())
        .expect("key");
    engine.send_rotary(-1, Instant::now()).expect("turn");
    pump(&mut engine, &mut phone);
    assert_eq!(
        *touches.lock().expect("lock"),
        ["down 0 at 4,2", "key 3 down", "turn -1"]
    );
}

/// A stream without access unit delimiters cannot be split into pictures.
///
/// Test case: TC-221
/// Verifies: I-05
#[test]
fn a_stream_without_pictures_is_refused() {
    let mut phone = FakePhone::new(Vec::new(), Script::Normal).expect("phone");
    assert!(matches!(
        phone.project(&[0, 0, 0, 1, 0x65], drop),
        Err(FakeError::Video)
    ));
}

/// A connection that is quiet for one read, then asks for the version and
/// closes.
struct Pausing {
    /// Reads so far.
    reads: u32,
    /// What the phone sent.
    sent: Vec<u8>,
}

impl Read for Pausing {
    /// Times out, gives the version request, then ends.
    ///
    /// # Errors
    ///
    /// The time out of the first read.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        /// Version request 6.1.
        const VERSION_REQUEST: [u8; 10] = [0, 3, 0, 6, 0, 1, 0, 6, 0, 1];
        self.reads += 1;
        match self.reads {
            1 => Err(io::ErrorKind::WouldBlock.into()),
            2 => {
                buf[..VERSION_REQUEST.len()].copy_from_slice(&VERSION_REQUEST);
                Ok(VERSION_REQUEST.len())
            }
            _ => Ok(0),
        }
    }
}

impl Write for Pausing {
    /// Keeps `buf`.
    ///
    /// # Errors
    ///
    /// None.
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.sent.extend_from_slice(buf);
        Ok(buf.len())
    }

    /// Does nothing.
    ///
    /// # Errors
    ///
    /// None.
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A head unit that pauses before the video has started keeps its connection.
///
/// Test case: TC-222
/// Verifies: I-05
#[test]
fn a_pause_before_the_video_is_waited_out() {
    let mut phone = FakePhone::new(Vec::new(), Script::Normal).expect("phone");
    phone.project(PICTURE, drop).expect("project");
    let mut link = Pausing {
        reads: 0,
        sent: Vec::new(),
    };
    assert_eq!(serve(&mut phone, &mut link), Ok(()));
    assert!(!link.sent.is_empty(), "no version response");
}

/// Over a connection, the phone sends its picture again and again by itself.
///
/// Test case: TC-223
/// Verifies: I-05, F-08
#[test]
fn served_phone_keeps_sending_pictures() {
    /// Longest wait, far above what a loaded host needs.
    const PATIENCE: Duration = Duration::from_secs(20);
    let own = generate_simple_self_signed(vec!["head unit".to_owned()]).expect("generate");
    let client = TlsClient::new(
        own.cert.pem().as_bytes(),
        own.signing_key.serialize_pem().as_bytes(),
    )
    .expect("credentials");
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).expect("bind");
    let address = listener.local_addr().expect("address");
    let accepted = own.cert.der().to_vec();
    let phone = thread::spawn(move || {
        let (mut stream, _) = listener.accept().expect("accept");
        stream
            .set_read_timeout(Some(Duration::from_millis(10)))
            .expect("timeout");
        let mut phone = FakePhone::new(accepted, Script::Normal).expect("phone");
        phone.project(PICTURE, drop).expect("project");
        serve(&mut phone, &mut stream)
    });

    let mut link = TcpStream::connect(address).expect("connect");
    link.set_read_timeout(Some(Duration::from_millis(10)))
        .expect("timeout");
    let mut head_unit = HeadUnit::default();
    let video = VideoConfig::new(Resolution::R800x480, FrameRate::Fps30, 140);
    head_unit.services = vec![Service::video(2, video), Service::touch(3, 800, 480)];
    let tls = client.connect().expect("connect");
    let mut engine = Engine::new(Limits::default(), head_unit, tls, Instant::now());
    let mut pictures = 0;
    let mut buf = [0; 4096];
    let start = Instant::now();
    while pictures < 3 {
        assert!(start.elapsed() < PATIENCE, "{pictures} pictures");
        while let Some(frame) = engine.poll_transmit() {
            link.write_all(&frame).expect("write");
        }
        if let Ok(len) = link.read(&mut buf) {
            engine.receive(&buf[..len], Instant::now());
        }
        pictures += std::iter::from_fn(|| engine.poll_event())
            .filter(|event| matches!(event, Event::VideoData { .. }))
            .count();
    }
    drop(link);
    // The connection ends with pictures on the way, which is not a failure.
    assert_eq!(phone.join().expect("phone"), Ok(()));
}

/// Returns an engine with video and touch, and a phone of `script` that
/// accepts its certificate and projects `stream`.
fn projecting_pair(script: Script, stream: &[u8]) -> (Engine, FakePhone) {
    let own = generate_simple_self_signed(vec!["head unit".to_owned()]).expect("generate");
    let client = TlsClient::new(
        own.cert.pem().as_bytes(),
        own.signing_key.serialize_pem().as_bytes(),
    )
    .expect("credentials");
    let mut head_unit = HeadUnit::default();
    let video = VideoConfig::new(Resolution::R800x480, FrameRate::Fps30, 140);
    head_unit.services = vec![Service::video(2, video), Service::touch(3, 800, 480)];
    let tls = client.connect().expect("connect");
    let engine = Engine::new(Limits::default(), head_unit, tls, Instant::now());
    let mut phone = FakePhone::new(own.cert.der().to_vec(), script).expect("phone");
    phone.project(stream, drop).expect("project");
    (engine, phone)
}

/// A picture larger than a frame or a TLS record arrives whole.
///
/// Test case: TC-224
/// Verifies: I-05, F-08
#[test]
fn a_large_picture_arrives_whole() {
    let mut large = vec![0, 0, 0, 1, 9, 0x10, 0, 0, 1, 0x65];
    large.resize(200_000, 0x55);
    let (mut engine, mut phone) = projecting_pair(Script::Normal, &large);
    pump(&mut engine, &mut phone);
    phone.play().expect("play");
    let events = pump(&mut engine, &mut phone);
    assert!(
        events
            .iter()
            .any(|event| matches!(event, Event::VideoData { data, .. } if *data == large)),
        "{} events",
        events.len()
    );
}

/// A phone that is to stay silent does not project.
///
/// Test case: TC-225
/// Verifies: I-05
#[test]
fn a_silent_phone_does_not_project() {
    let (mut engine, mut phone) = projecting_pair(Script::Silent, PICTURE);
    let events = pump(&mut engine, &mut phone);
    assert!(!phone.projecting());
    assert!(
        !events
            .iter()
            .any(|event| matches!(event, Event::ChannelOpened { .. })),
        "{events:?}"
    );
}
