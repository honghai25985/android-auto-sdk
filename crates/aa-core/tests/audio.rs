//! Tests of the audio and microphone services and of the focus answers.
//!
//! Responsibilities: their descriptors, channel messages and control answers.
//!
//! Does not own: the stand-ins (see `common`).
//!
//! Dependencies: `aa-core` only.
//!
//! Constraints: no I/O.

mod common;

use aa_core::{AudioStream, CloseReason, Event, HeadUnit, Limits, Service};
use common::{
    DISCOVERY_REQUEST, HANDSHAKE_DONE, VERSION_OK, engine_at, events, frame, now, running, sent,
};

/// Channel of the audio output in these tests.
const AUDIO: u8 = 4;
/// Channel of the microphone in these tests.
const MICROPHONE: u8 = 7;

/// Returns the media audio output of these tests.
fn media() -> Service {
    Service::audio(AUDIO, AudioStream::Media)
}

/// The service discovery response describes the audio outputs with their
/// formats, and the microphone.
///
/// Test case: TC-230
/// Verifies: F-06
#[test]
fn audio_services_are_described() {
    let mut head_unit = HeadUnit::default();
    head_unit.services = vec![
        media(),
        Service::audio(5, AudioStream::Speech),
        Service::audio(6, AudioStream::System),
        Service::microphone(MICROPHONE),
    ];
    let mut engine = engine_at(Limits::default(), head_unit, now());
    engine.receive(&VERSION_OK, now());
    engine.receive(&HANDSHAKE_DONE, now());
    sent(&mut engine);
    engine.receive(&DISCOVERY_REQUEST, now());
    let response = sent(&mut engine).concat();
    // 48000 Hz stereo, stream type 3.
    let media: &[u8] = &[
        0x0a, 0x12, 0x08, 0x04, 0x1a, 0x0e, 0x08, 0x01, 0x10, 0x03, 0x1a, 0x08, 0x08, 0x80, 0xf7,
        0x02, 0x10, 0x10, 0x18, 0x02,
    ];
    // 16000 Hz mono, stream type 1 for speech and 2 for system sounds.
    let speech: &[u8] = &[
        0x0a, 0x11, 0x08, 0x05, 0x1a, 0x0d, 0x08, 0x01, 0x10, 0x01, 0x1a, 0x07, 0x08, 0x80, 0x7d,
        0x10, 0x10, 0x18, 0x01,
    ];
    let system: &[u8] = &[
        0x0a, 0x11, 0x08, 0x06, 0x1a, 0x0d, 0x08, 0x01, 0x10, 0x02, 0x1a, 0x07, 0x08, 0x80, 0x7d,
        0x10, 0x10, 0x18, 0x01,
    ];
    let microphone: &[u8] = &[
        0x0a, 0x0f, 0x08, 0x07, 0x2a, 0x0b, 0x08, 0x01, 0x12, 0x07, 0x08, 0x80, 0x7d, 0x10, 0x10,
        0x18, 0x01,
    ];
    for entry in [media, speech, system, microphone] {
        assert!(
            response.windows(entry.len()).any(|window| window == entry),
            "{entry:?} in {response:?}"
        );
    }
}

/// The setup of an audio output and of the microphone is answered.
///
/// Test case: TC-231
/// Verifies: F-06
#[test]
fn audio_setup_is_answered() {
    let services = vec![media(), Service::microphone(MICROPHONE)];
    let mut engine = running(Limits::default(), services);
    for channel in [AUDIO, MICROPHONE] {
        engine.receive(&frame(channel, 0x8000, &[0x08, 0x01]), now());
        assert_eq!(
            sent(&mut engine),
            [frame(
                channel,
                0x8003,
                &[0x08, 0x02, 0x10, 0x01, 0x18, 0x00]
            )]
        );
    }
    assert_eq!(events(&mut engine), []);
}

/// A setup for a codec that was not offered ends the session.
///
/// Test case: TC-232
/// Verifies: F-06, Q-01
#[test]
fn audio_setup_of_another_codec_closes() {
    let mut engine = running(Limits::default(), vec![media()]);
    engine.receive(&frame(AUDIO, 0x8000, &[0x08, 0x02]), now());
    assert_eq!(
        events(&mut engine),
        [Event::Closed(CloseReason::UnexpectedMessage {
            channel: AUDIO,
            id: 0x8000
        })]
    );
}

/// Audio is taken and dropped: no events, and no acknowledgement for a phone
/// of protocol 5 or later.
///
/// Test case: TC-233
/// Verifies: F-06, Q-02
#[test]
fn audio_is_dropped_without_events() {
    for (major, acknowledged) in [(4, true), (5, false), (6, false)] {
        let mut head_unit = HeadUnit::default();
        head_unit.services = vec![media()];
        let mut engine = engine_at(Limits::default(), head_unit, now());
        engine.receive(&[0, 0x03, 0, 8, 0, 2, 0, major, 0, 0, 0, 0], now());
        engine.receive(&HANDSHAKE_DONE, now());
        engine.receive(&DISCOVERY_REQUEST, now());
        let mut open = frame(AUDIO, 7, &[0x08, 0x00, 0x10, AUDIO]);
        open[1] = 0x0F;
        engine.receive(&open, now());
        engine.receive(&frame(AUDIO, 0x8001, &[0x08, 0x05, 0x10, 0x00]), now());
        sent(&mut engine);
        events(&mut engine);
        engine.receive(&frame(AUDIO, 0, b"\0\0\0\0\0\0\0\x01pcm"), now());
        engine.receive(&frame(AUDIO, 0x8002, &[]), now());
        assert_eq!(events(&mut engine), [], "protocol {major}");
        let expected: Vec<Vec<u8>> = acknowledged
            .then(|| frame(AUDIO, 0x8004, &[0x08, 0x05, 0x10, 0x01]))
            .into_iter()
            .collect();
        assert_eq!(sent(&mut engine), expected, "protocol {major}");
    }
}

/// The microphone request is answered, and nothing is recorded.
///
/// Test case: TC-234
/// Verifies: F-06
#[test]
fn microphone_request_is_answered() {
    let mut engine = running(Limits::default(), vec![Service::microphone(MICROPHONE)]);
    engine.receive(&frame(MICROPHONE, 0x8005, &[0x08, 0x01]), now());
    assert_eq!(
        sent(&mut engine),
        [frame(MICROPHONE, 0x8006, &[0x08, 0x00, 0x10, 0x01])]
    );
    assert_eq!(events(&mut engine), []);
}

/// Audio focus is granted as asked and released, and navigation focus is
/// given to the phone.
///
/// Test case: TC-235
/// Verifies: F-06
#[test]
fn focus_requests_are_answered() {
    let mut engine = running(Limits::default(), vec![media()]);
    for (request, state) in [(1, 1), (2, 2), (3, 2), (4, 3), (9, 3)] {
        engine.receive(&frame(0, 18, &[0x08, request]), now());
        assert_eq!(
            sent(&mut engine),
            [frame(0, 19, &[0x08, state])],
            "request {request}"
        );
    }
    engine.receive(&frame(0, 13, &[0x08, 0x01]), now());
    assert_eq!(sent(&mut engine), [frame(0, 14, &[0x08, 0x02])]);
    assert_eq!(events(&mut engine), []);
}
