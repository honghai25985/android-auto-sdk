//! Tests of the video service.
//!
//! Responsibilities: its descriptor, the channel messages and their bounds.
//!
//! Does not own: the stand-ins (see `common`).
//!
//! Dependencies: `aa-core` only.
//!
//! Constraints: no I/O.

mod common;

use aa_core::{CloseReason, Event, FrameRate, HeadUnit, Limits, Resolution, Service, VideoConfig};
use common::{
    DISCOVERY_REQUEST, HANDSHAKE_DONE, VERSION_OK, engine_at, events, frame, now, running, sent,
};

/// Channel of the video service in these tests.
const VIDEO: u8 = 2;
/// Version response 5.0 with status 0: a phone that wants acknowledgements.
const VERSION_5: [u8; 12] = [0, 0x03, 0, 8, 0, 2, 0, 5, 0, 0, 0, 0];

/// Returns the video service of these tests.
fn video() -> Service {
    Service::video(
        VIDEO,
        VideoConfig::new(Resolution::R800x480, FrameRate::Fps30, 140),
    )
}

/// The service discovery response describes the video sink.
///
/// Test case: TC-170
/// Verifies: F-08, F-06
#[test]
fn video_service_is_described() {
    let mut head_unit = HeadUnit::default();
    head_unit.services = vec![video()];
    let mut engine = engine_at(Limits::default(), head_unit, now());
    engine.receive(&VERSION_OK, now());
    engine.receive(&HANDSHAKE_DONE, now());
    sent(&mut engine);
    engine.receive(&DISCOVERY_REQUEST, now());
    let response = sent(&mut engine).concat();
    let entry = [
        0x0a, 0x15, 0x08, 0x02, 0x1a, 0x11, 0x08, 0x03, 0x22, 0x0d, 0x08, 0x01, 0x10, 0x02, 0x18,
        0x00, 0x20, 0x00, 0x28, 0x8c, 0x01, 0x50, 0x03,
    ];
    assert!(
        response.windows(entry.len()).any(|window| window == entry),
        "{response:?}"
    );
}

/// A setup request is answered with the configuration and projected focus.
///
/// Test case: TC-171
/// Verifies: F-08
#[test]
fn video_setup_is_answered() {
    let mut engine = running(Limits::default(), vec![video()]);
    engine.receive(&frame(VIDEO, 0x8000, &[0x08, 0x03]), now());
    assert_eq!(
        sent(&mut engine),
        [
            frame(VIDEO, 0x8003, &[0x08, 0x02, 0x10, 0x01, 0x18, 0x00]),
            frame(VIDEO, 0x8008, &[0x08, 0x01, 0x10, 0x00]),
        ]
    );
    assert_eq!(events(&mut engine), []);
}

/// A setup request for a codec that was not offered ends the session.
///
/// Test case: TC-172
/// Verifies: F-08, Q-01
#[test]
fn video_setup_of_another_codec_closes() {
    let mut engine = running(Limits::default(), vec![video()]);
    engine.receive(&frame(VIDEO, 0x8000, &[0x08, 0x07]), now());
    assert_eq!(
        events(&mut engine),
        [Event::Closed(CloseReason::UnexpectedMessage {
            channel: VIDEO,
            id: 0x8000
        })]
    );
}

/// Start, codec configuration, data with its timestamp and stop are reported,
/// and a phone on protocol 6 gets no acknowledgement.
///
/// Test case: TC-173
/// Verifies: F-08
#[test]
fn video_data_is_delivered_with_its_timestamp() {
    let mut engine = running(Limits::default(), vec![video()]);
    engine.receive(&frame(VIDEO, 0x8001, &[0x08, 0x05, 0x10, 0x00]), now());
    engine.receive(&frame(VIDEO, 1, b"sps"), now());
    engine.receive(&frame(VIDEO, 0, b"\0\0\0\0\0\0\x01\x02nal"), now());
    engine.receive(&frame(VIDEO, 0x8002, &[]), now());
    assert_eq!(
        events(&mut engine),
        [
            Event::VideoStarted { channel: VIDEO },
            Event::VideoData {
                channel: VIDEO,
                timestamp_us: None,
                data: b"sps".to_vec()
            },
            Event::VideoData {
                channel: VIDEO,
                timestamp_us: Some(258),
                data: b"nal".to_vec()
            },
            Event::VideoStopped { channel: VIDEO },
        ]
    );
    assert_eq!(sent(&mut engine), Vec::<Vec<u8>>::new());
}

/// A phone below protocol 6 gets one acknowledgement for each media message.
///
/// Test case: TC-174
/// Verifies: F-08
#[test]
fn old_phone_gets_video_acknowledged() {
    let mut head_unit = HeadUnit::default();
    head_unit.services = vec![video()];
    let mut engine = engine_at(Limits::default(), head_unit, now());
    engine.receive(&VERSION_5, now());
    engine.receive(&HANDSHAKE_DONE, now());
    engine.receive(&DISCOVERY_REQUEST, now());
    let mut open = frame(VIDEO, 7, &[0x08, 0x00, 0x10, VIDEO]);
    open[1] = 0x0F;
    engine.receive(&open, now());
    engine.receive(&frame(VIDEO, 0x8001, &[0x08, 0x05, 0x10, 0x00]), now());
    sent(&mut engine);
    engine.receive(&frame(VIDEO, 1, b"sps"), now());
    assert_eq!(
        sent(&mut engine),
        [frame(VIDEO, 0x8004, &[0x08, 0x05, 0x10, 0x01])]
    );
}

/// Data outside a started stream is not delivered.
///
/// Test case: TC-175
/// Verifies: F-08, Q-01
#[test]
fn video_data_before_start_is_not_delivered() {
    let mut engine = running(Limits::default(), vec![video()]);
    engine.receive(&frame(VIDEO, 1, b"sps"), now());
    assert_eq!(
        events(&mut engine),
        [Event::Unhandled {
            channel: VIDEO,
            id: 1,
            len: 3
        }]
    );
}

/// A data message too short for its timestamp ends the session.
///
/// Test case: TC-176
/// Verifies: Q-01
#[test]
fn short_video_data_closes() {
    let mut engine = running(Limits::default(), vec![video()]);
    engine.receive(&frame(VIDEO, 0x8001, &[0x08, 0x05, 0x10, 0x00]), now());
    engine.receive(&frame(VIDEO, 0, b"1234567"), now());
    assert!(matches!(
        events(&mut engine).pop(),
        Some(Event::Closed(CloseReason::Protocol(_)))
    ));
}

/// A focus request is answered with projected focus and reports what the
/// phone asked for.
///
/// Test case: TC-177
/// Verifies: F-08
#[test]
fn video_focus_request_is_answered() {
    let mut engine = running(Limits::default(), vec![video()]);
    for (mode, native) in [(1, false), (2, true), (3, true), (4, false)] {
        engine.receive(&frame(VIDEO, 0x8007, &[0x10, mode]), now());
        assert_eq!(
            sent(&mut engine),
            [frame(VIDEO, 0x8008, &[0x08, 0x01, 0x10, 0x00])]
        );
        assert_eq!(
            events(&mut engine),
            [Event::VideoFocusRequested {
                channel: VIDEO,
                native
            }]
        );
    }
}

/// Video that waits to be read is bounded in bytes, and printing an event
/// shows no video.
///
/// Test case: TC-178
/// Verifies: Q-02, Q-04
#[test]
fn waiting_video_is_bounded_and_not_printed() {
    let limits = Limits::default().with_max_pending_event_bytes(4);
    let mut engine = running(limits, vec![video()]);
    engine.receive(&frame(VIDEO, 0x8001, &[0x08, 0x05, 0x10, 0x00]), now());
    engine.receive(&frame(VIDEO, 1, b"abcd"), now());
    let printed = format!("{:?}", events(&mut engine));
    assert!(printed.contains("len: 4"), "{printed}");
    assert!(!printed.contains("97"), "{printed}");
    // Polling freed the bytes; two messages without a poll do not fit.
    engine.receive(&frame(VIDEO, 1, b"abcd"), now());
    engine.receive(&frame(VIDEO, 1, b"e"), now());
    assert_eq!(
        events(&mut engine).pop(),
        Some(Event::Closed(CloseReason::Overflow))
    );
}

/// The caller sees one stop for one start, however often the phone repeats them.
///
/// Test case: TC-179
/// Verifies: F-08, Q-01
#[test]
fn video_start_and_stop_events_are_paired() {
    let mut engine = running(Limits::default(), vec![video()]);
    engine.receive(&frame(VIDEO, 0x8002, &[]), now());
    for _ in 0..2 {
        engine.receive(&frame(VIDEO, 0x8001, &[0x08, 0x05, 0x10, 0x00]), now());
    }
    for _ in 0..2 {
        engine.receive(&frame(VIDEO, 0x8002, &[]), now());
    }
    let ignored = Event::Unhandled {
        channel: VIDEO,
        id: 0x8002,
        len: 0,
    };
    assert_eq!(
        events(&mut engine),
        [
            ignored.clone(),
            Event::VideoStarted { channel: VIDEO },
            Event::VideoStopped { channel: VIDEO },
            ignored,
        ]
    );
}

/// The caller takes the screen back and gives it again. The phone is told each
/// change, and its requests are answered with who has the screen.
///
/// Test case: TC-279
/// Verifies: F-08
#[test]
fn caller_decides_who_has_the_screen() {
    let mut engine = running(Limits::default(), vec![video()]);
    // Nothing is told before the phone has set the video up.
    engine.set_video_focus(false);
    assert!(sent(&mut engine).is_empty());

    engine.receive(&frame(VIDEO, 0x8000, &[0x08, 0x03]), now());
    let native = frame(VIDEO, 0x8008, &[0x08, 0x02, 0x10, 0x00]);
    assert_eq!(sent(&mut engine)[1], native);

    engine.set_video_focus(true);
    assert_eq!(
        sent(&mut engine),
        [frame(VIDEO, 0x8008, &[0x08, 0x01, 0x10, 0x01])]
    );
    engine.set_video_focus(true);
    assert!(sent(&mut engine).is_empty());

    engine.set_video_focus(false);
    assert_eq!(
        sent(&mut engine),
        [frame(VIDEO, 0x8008, &[0x08, 0x02, 0x10, 0x01])]
    );
    // The phone asks for the screen; the caller decides.
    engine.receive(&frame(VIDEO, 0x8007, &[0x10, 1]), now());
    assert_eq!(sent(&mut engine), [native]);
    assert_eq!(
        events(&mut engine),
        [Event::VideoFocusRequested {
            channel: VIDEO,
            native: false
        }]
    );
}

/// A closed video channel stops its video and is no longer told who has the
/// screen.
///
/// Test case: TC-294
/// Verifies: F-08
#[test]
fn a_closed_video_channel_stops() {
    let mut engine = running(Limits::default(), vec![video()]);
    engine.receive(&frame(VIDEO, 0x8000, &[0x08, 0x03]), now());
    engine.receive(&frame(VIDEO, 0x8001, &[0x08, 0x01, 0x10, 0x00]), now());
    events(&mut engine);
    sent(&mut engine);
    let mut close = frame(VIDEO, 9, &[]);
    // Message 9 with the control flag.
    close[1] = 0x0F;
    engine.receive(&close, now());
    assert_eq!(
        events(&mut engine),
        [Event::VideoStopped { channel: VIDEO }]
    );
    engine.set_video_focus(false);
    assert_eq!(sent(&mut engine), Vec::<Vec<u8>>::new());
}
