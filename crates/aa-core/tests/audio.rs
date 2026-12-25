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

use std::time::Duration;

use aa_core::{AudioFocus, AudioStream, CloseReason, Event, HeadUnit, Limits, SendError, Service};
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

/// Start, data with its timestamp and stop are reported with the stream, and
/// only a phone below protocol 5 gets an acknowledgement.
///
/// Test case: TC-233
/// Verifies: F-11, Q-02
#[test]
fn audio_is_delivered_with_its_stream() {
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
        sent(&mut engine);
        events(&mut engine);
        engine.receive(&frame(AUDIO, 0x8001, &[0x08, 0x05, 0x10, 0x00]), now());
        engine.receive(&frame(AUDIO, 0, b"\0\0\0\0\0\0\x01\x02pcm"), now());
        engine.receive(&frame(AUDIO, 0x8002, &[]), now());
        assert_eq!(
            events(&mut engine),
            [
                Event::AudioStarted {
                    channel: AUDIO,
                    stream: AudioStream::Media
                },
                Event::AudioData {
                    channel: AUDIO,
                    stream: AudioStream::Media,
                    timestamp_us: Some(258),
                    data: b"pcm".to_vec()
                },
                Event::AudioStopped {
                    channel: AUDIO,
                    stream: AudioStream::Media
                },
            ],
            "protocol {major}"
        );
        let expected: Vec<Vec<u8>> = acknowledged
            .then(|| frame(AUDIO, 0x8004, &[0x08, 0x05, 0x10, 0x01]))
            .into_iter()
            .collect();
        assert_eq!(sent(&mut engine), expected, "protocol {major}");
    }
}

/// Each stream names the format of its samples.
///
/// Test case: TC-240
/// Verifies: F-11
#[test]
fn streams_name_their_format() {
    for (stream, rate, channels) in [
        (AudioStream::Media, 48_000, 2),
        (AudioStream::Speech, 16_000, 1),
        (AudioStream::System, 16_000, 1),
    ] {
        assert_eq!(
            (stream.sample_rate_hz(), stream.channels()),
            (rate, channels)
        );
    }
}

/// Opening the microphone is answered, announces the stream once and tells the
/// caller; closing it, by request or by a stop, tells the caller too.
///
/// Test case: TC-248
/// Verifies: F-12
#[test]
fn microphone_opens_and_closes() {
    let mut engine = running(Limits::default(), vec![Service::microphone(MICROPHONE)]);
    let response = frame(MICROPHONE, 0x8006, &[0x08, 0x00, 0x10, 0x01]);
    let start = frame(MICROPHONE, 0x8001, &[0x08, 0x01, 0x10, 0x00]);
    let opened = Event::MicrophoneOpened {
        channel: MICROPHONE,
    };
    let closed = Event::MicrophoneClosed {
        channel: MICROPHONE,
    };
    let open = frame(MICROPHONE, 0x8005, &[0x08, 0x01]);
    for close in [
        frame(MICROPHONE, 0x8005, &[0x08, 0x00]),
        frame(MICROPHONE, 0x8002, &[]),
    ] {
        engine.receive(&open, now());
        assert_eq!(sent(&mut engine), [response.clone(), start.clone()]);
        assert_eq!(
            events(&mut engine).as_slice(),
            std::slice::from_ref(&opened)
        );
        // A repeated request is answered and nothing else happens.
        engine.receive(&open, now());
        assert_eq!(
            sent(&mut engine).as_slice(),
            std::slice::from_ref(&response)
        );
        assert_eq!(events(&mut engine), []);
        engine.receive(&close, now());
        sent(&mut engine);
        assert_eq!(
            events(&mut engine).as_slice(),
            std::slice::from_ref(&closed)
        );
    }
}

/// Recorded sound is sent with its time only while the microphone is open, and
/// the phone's acknowledgements are taken quietly.
///
/// Test case: TC-249
/// Verifies: F-12, Q-01
#[test]
fn microphone_sound_is_sent_while_open() {
    let started = now();
    let mut head_unit = HeadUnit::default();
    head_unit.services = vec![Service::microphone(MICROPHONE)];
    let mut engine = engine_at(Limits::default(), head_unit, started);
    let later = started + Duration::from_micros(258);
    assert_eq!(
        engine.send_microphone(b"ab", later),
        Err(SendError::ChannelNotOpen)
    );
    engine.receive(&VERSION_OK, now());
    engine.receive(&HANDSHAKE_DONE, now());
    engine.receive(&DISCOVERY_REQUEST, now());
    let mut channel = frame(MICROPHONE, 7, &[0x08, 0x00, 0x10, MICROPHONE]);
    channel[1] = 0x0F;
    engine.receive(&channel, now());
    engine.receive(&frame(MICROPHONE, 0x8005, &[0x08, 0x01]), now());
    sent(&mut engine);
    events(&mut engine);
    assert_eq!(engine.send_microphone(b"ab", later), Ok(()));
    assert_eq!(
        sent(&mut engine),
        [frame(MICROPHONE, 0, b"\0\0\0\0\0\0\x01\x02ab")]
    );
    engine.receive(&frame(MICROPHONE, 0x8004, &[0x08, 0x01, 0x10, 0x01]), now());
    assert_eq!(events(&mut engine), []);
    engine.receive(&frame(MICROPHONE, 0x8005, &[0x08, 0x00]), now());
    assert_eq!(
        engine.send_microphone(b"ab", later),
        Err(SendError::ChannelNotOpen)
    );
}

/// Audio focus is granted as asked and released, and navigation focus is
/// given to the phone; the caller learns of each audio focus change.
///
/// Test case: TC-235
/// Verifies: F-06, F-11
#[test]
fn focus_requests_are_answered() {
    let mut engine = running(Limits::default(), vec![media()]);
    for (request, state, focus) in [
        (1, 1, AudioFocus::Gain),
        (2, 2, AudioFocus::Transient),
        (3, 2, AudioFocus::MayDuck),
        (4, 3, AudioFocus::Released),
        (9, 3, AudioFocus::Released),
    ] {
        engine.receive(&frame(0, 18, &[0x08, request]), now());
        assert_eq!(
            sent(&mut engine),
            [frame(0, 19, &[0x08, state])],
            "request {request}"
        );
        assert_eq!(events(&mut engine), [Event::AudioFocusChanged { focus }]);
    }
    engine.receive(&frame(0, 13, &[0x08, 0x01]), now());
    assert_eq!(sent(&mut engine), [frame(0, 14, &[0x08, 0x02])]);
    assert_eq!(events(&mut engine), []);
}

/// A second microphone that closes does not close the one that is open.
///
/// Test case: TC-254
/// Verifies: F-12
#[test]
fn another_microphone_does_not_close_the_open_one() {
    let services = vec![Service::microphone(MICROPHONE), Service::microphone(AUDIO)];
    let mut engine = running(Limits::default(), services);
    engine.receive(&frame(MICROPHONE, 0x8005, &[0x08, 0x01]), now());
    events(&mut engine);
    engine.receive(&frame(AUDIO, 0x8005, &[0x08, 0x00]), now());
    engine.receive(&frame(AUDIO, 0x8002, &[]), now());
    assert_eq!(events(&mut engine), []);
    assert_eq!(engine.send_microphone(b"ab", now()), Ok(()));
}

/// A closed channel ends its stream or its microphone, and can be opened
/// again.
///
/// Test case: TC-291
/// Verifies: F-03
#[test]
fn a_closed_channel_ends_its_media_and_opens_again() {
    let services = vec![media(), Service::microphone(MICROPHONE)];
    let mut engine = running(Limits::default(), services);
    engine.receive(&frame(AUDIO, 0x8001, &[0x08, 0x01, 0x10, 0x00]), now());
    engine.receive(&frame(MICROPHONE, 0x8005, &[0x08, 0x01]), now());
    events(&mut engine);
    sent(&mut engine);

    for channel in [AUDIO, MICROPHONE] {
        // Message 9 with the control flag.
        let mut close = frame(channel, 9, &[]);
        close[1] = 0x0F;
        engine.receive(&close, now());
    }
    assert_eq!(
        events(&mut engine),
        [
            Event::AudioStopped {
                channel: AUDIO,
                stream: AudioStream::Media
            },
            Event::MicrophoneClosed {
                channel: MICROPHONE
            },
        ]
    );
    assert_eq!(sent(&mut engine), Vec::<Vec<u8>>::new());
    assert_eq!(
        engine.send_microphone(b"ab", now()),
        Err(SendError::ChannelNotOpen)
    );

    let mut open = frame(AUDIO, 7, &[0x08, 0x00, 0x10, AUDIO]);
    open[1] = 0x0F;
    engine.receive(&open, now());
    assert_eq!(
        events(&mut engine),
        [Event::ChannelOpened { channel: AUDIO }]
    );
}
