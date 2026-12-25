//! End-to-end tests of a whole session: the core with real TLS against the
//! fake phone, from the version request to the goodbye.
//!
//! Responsibilities: discovery, a channel, messages both ways, ping, goodbye,
//! a silent phone, video and touch, the alert after a TLS failure, and what the
//! phone refuses.
//!
//! Does not own: the session start on its own (see `session.rs`), a transport
//! or a real phone.
//!
//! Dependencies: `aa-fake-phone`, `aa-core`, `aa-tls`, `rcgen`.
//!
//! Constraints: no I/O; certificates are generated at run time; time is passed
//! in.

use std::time::{Duration, Instant};

use aa_core::{
    CloseReason, CoreError, Engine, Event, FrameRate, HeadUnit, Limits, Resolution, Service,
    TouchAction, TouchPointer, VideoConfig,
};
use aa_fake_phone::{FakeError, FakePhone, Script};
use aa_tls::TlsClient;
use rcgen::generate_simple_self_signed;

/// Returns an engine with the service 3 that started at `start`, and a phone
/// that accepts its certificate.
fn pair(script: Script, start: Instant) -> (Engine, FakePhone) {
    pair_with(script, start, vec![Service::new(3)])
}

/// Returns an engine with `services` that started at `start`, and a phone that
/// accepts its certificate.
fn pair_with(script: Script, start: Instant, services: Vec<Service>) -> (Engine, FakePhone) {
    let own = generate_simple_self_signed(vec!["head unit".to_owned()]).expect("generate");
    let client = TlsClient::new(
        own.cert.pem().as_bytes(),
        own.signing_key.serialize_pem().as_bytes(),
    )
    .expect("credentials");
    let mut head_unit = HeadUnit::default();
    head_unit.services = services;
    let tls = client.connect().expect("connect");
    let engine = Engine::new(Limits::default(), head_unit, tls, start);
    let phone = FakePhone::new(own.cert.der().to_vec(), script).expect("phone");
    (engine, phone)
}

/// Moves frames both ways at `now` until both sides are quiet, and returns the
/// events of the engine.
fn pump(engine: &mut Engine, phone: &mut FakePhone, now: Instant) -> Vec<Event> {
    let mut moved = true;
    while moved {
        moved = false;
        while let Some(frame) = engine.poll_transmit() {
            moved = true;
            phone.receive(&frame).expect("the phone accepts the frame");
        }
        while let Some(frame) = phone.poll_transmit() {
            moved = true;
            engine.receive(&frame, now);
        }
    }
    std::iter::from_fn(|| engine.poll_event()).collect()
}

/// Returns the time `ms` milliseconds after `start`.
fn after(start: Instant, ms: u64) -> Instant {
    start + Duration::from_millis(ms)
}

/// A session runs from the version request to the goodbye, of either side.
///
/// Test case: TC-139
/// Verifies: I-05
#[test]
fn whole_session_runs() {
    let start = Instant::now();
    let (mut engine, mut phone) = pair(Script::Normal, start);
    let events = pump(&mut engine, &mut phone, start);
    assert_eq!(
        events.last(),
        Some(&Event::ServicesAdvertised),
        "{events:?}"
    );
    // The discovery response on channel 0 lists the service first.
    let discovery = phone.received();
    assert!(
        matches!(discovery.as_slice(), [(0, 6, body)] if body.starts_with(&[0x0A, 2, 8, 3])),
        "{discovery:?}"
    );

    // The head unit answers a ping of the phone.
    phone.send(0, 11, &[8, 42]).expect("ping");
    assert_eq!(pump(&mut engine, &mut phone, start), []);
    assert_eq!(phone.received(), [(0, 12, vec![8, 42])]);

    phone.open_channel(3).expect("open");
    assert_eq!(
        pump(&mut engine, &mut phone, start),
        [Event::ChannelOpened { channel: 3 }]
    );
    assert_eq!(phone.received(), [(3, 8, vec![8, 0])]);

    phone.send(3, 0x8001, &[1, 2, 3]).expect("send");
    assert_eq!(
        pump(&mut engine, &mut phone, start),
        [Event::Message {
            channel: 3,
            id: 0x8001,
            body: vec![1, 2, 3]
        }]
    );
    // More than one frame.
    let large = vec![0x5A; 40_000];
    engine.send_message(3, 0x8002, &large).expect("send");
    assert_eq!(pump(&mut engine, &mut phone, start), []);
    assert_eq!(phone.received(), [(3, 0x8002, large)]);

    // The answer to the ping keeps the session alive past the first timeout.
    engine.tick(after(start, 1500));
    assert_eq!(pump(&mut engine, &mut phone, after(start, 1500)), []);
    assert!(matches!(phone.received().as_slice(), [(0, 11, _)]));
    engine.tick(after(start, 6000));
    assert_eq!(pump(&mut engine, &mut phone, after(start, 6000)), []);
    phone.received();

    engine.shutdown(after(start, 6000));
    assert_eq!(
        pump(&mut engine, &mut phone, after(start, 6000)),
        [Event::Closed(CloseReason::LocalShutdown)]
    );
    assert!(matches!(phone.received().as_slice(), [(0, 15, _)]));

    let (mut engine, mut phone) = pair(Script::Goodbye, start);
    let events = pump(&mut engine, &mut phone, start);
    assert_eq!(
        events.last(),
        Some(&Event::Closed(CloseReason::PhoneGoodbye { reason: 1 })),
        "{events:?}"
    );
    // The phone got the answer.
    assert_eq!(phone.received().last(), Some(&(0, 16, Vec::new())));
}

/// A phone that stops answering is given up.
///
/// Test case: TC-140
/// Verifies: F-07
#[test]
fn silent_phone_times_out() {
    let start = Instant::now();
    let (mut engine, mut phone) = pair(Script::Silent, start);
    pump(&mut engine, &mut phone, start);
    for ms in [1500, 3000, 4500] {
        engine.tick(after(start, ms));
        assert_eq!(pump(&mut engine, &mut phone, after(start, ms)), [], "{ms}");
    }
    engine.tick(after(start, 5000));
    assert_eq!(
        pump(&mut engine, &mut phone, after(start, 5000)),
        [Event::Closed(CloseReason::Timeout)]
    );
}

/// The phone checks the channel, the encryption and the version it is sent.
///
/// Test case: TC-141
/// Verifies: I-05
#[test]
fn phone_refuses_wrong_frames() {
    let refusal = |frame: &[u8]| {
        let (_, mut phone) = pair(Script::Normal, Instant::now());
        phone.receive(frame)
    };
    // A version request on channel 1.
    assert_eq!(
        refusal(&[1, 3, 0, 6, 0, 1, 0, 6, 0, 1]),
        Err(FakeError::UnexpectedMessage(1))
    );
    // An encrypted frame before authentication.
    assert_eq!(
        refusal(&[0, 0x0B, 0, 6, 0, 1, 0, 6, 0, 1]),
        Err(FakeError::Protocol(CoreError::UnexpectedEncrypted {
            channel: 0
        }))
    );
    // Version 7.1 instead of 6.1.
    assert_eq!(
        refusal(&[0, 3, 0, 6, 0, 1, 0, 7, 0, 1]),
        Err(FakeError::Protocol(CoreError::MalformedMessage { id: 1 }))
    );
    // A plaintext ping after authentication.
    let start = Instant::now();
    let (mut engine, mut phone) = pair(Script::Normal, start);
    pump(&mut engine, &mut phone, start);
    assert_eq!(
        phone.receive(&[0, 3, 0, 4, 0, 11, 8, 1]),
        Err(FakeError::Protocol(CoreError::UnexpectedPlaintext {
            channel: 0
        }))
    );
}

/// Video arrives and a touch goes back, over real TLS.
///
/// Test case: TC-191
/// Verifies: F-08, F-09, I-05
#[test]
fn video_and_touch_cross_a_whole_session() {
    let start = Instant::now();
    let video = VideoConfig::new(Resolution::R800x480, FrameRate::Fps30, 140);
    let services = vec![Service::video(2, video), Service::touch(3, 800, 480)];
    let (mut engine, mut phone) = pair_with(Script::Normal, start, services);
    pump(&mut engine, &mut phone, start);
    phone.open_channel(2).expect("open video");
    phone.open_channel(3).expect("open touch");
    pump(&mut engine, &mut phone, start);
    phone.received();

    phone.send(2, 0x8000, &[0x08, 0x03]).expect("setup");
    phone
        .send(2, 0x8001, &[0x08, 0x01, 0x10, 0x00])
        .expect("start");
    phone
        .send(2, 0, &[0, 0, 0, 0, 0, 0, 0, 9, 0xAB])
        .expect("data");
    assert_eq!(
        pump(&mut engine, &mut phone, start),
        [
            Event::VideoStarted { channel: 2 },
            Event::VideoData {
                channel: 2,
                timestamp_us: Some(9),
                data: vec![0xAB]
            },
        ]
    );
    assert!(matches!(
        phone.received().as_slice(),
        [(2, 0x8003, _), (2, 0x8008, _)]
    ));

    engine
        .send_touch(TouchAction::Down, 0, &[TouchPointer::new(0, 1, 2)], start)
        .expect("touch");
    pump(&mut engine, &mut phone, start);
    assert!(matches!(phone.received().as_slice(), [(3, 0x8001, _)]));
}

/// A TLS failure after authentication keeps the frames that wait and adds the
/// alert, and the phone can read both, in that order.
///
/// Test case: TC-286
/// Verifies: F-05, F-07
#[test]
fn alert_follows_the_frames_that_wait() {
    let start = Instant::now();
    let (mut engine, mut phone) = pair(Script::Normal, start);
    pump(&mut engine, &mut phone, start);
    phone.open_channel(3).expect("open");
    pump(&mut engine, &mut phone, start);
    phone.received();

    engine.send_message(3, 0x8001, b"queued").expect("send");
    phone.send(3, 0x8001, b"spoiled").expect("send");
    let mut spoiled = phone.poll_transmit().expect("a frame");
    *spoiled.last_mut().expect("not empty") ^= 1;
    engine.receive(&spoiled, start);
    let events: Vec<Event> = std::iter::from_fn(|| engine.poll_event()).collect();
    assert!(
        matches!(events.last(), Some(Event::Closed(CloseReason::Tls(_)))),
        "{events:?}"
    );

    let message = engine.poll_transmit().expect("the queued message");
    phone.receive(&message).expect("readable");
    assert_eq!(phone.received(), [(3, 0x8001, b"queued".to_vec())]);
    let alert = engine.poll_transmit().expect("the alert");
    let refused = phone.receive(&alert).map_err(|error| error.to_string());
    assert!(
        refused
            .as_ref()
            .is_err_and(|reason| reason.contains("alert")),
        "{refused:?}"
    );
    assert_eq!(engine.poll_transmit(), None);
}
