//! Tests of the `GStreamer` pipeline without a window.
//!
//! Responsibilities: decoding a stream into a sink, the events that come back
//! from it, restarting and refusing.
//!
//! Does not own: the touch tracking (see `tracker.rs`) or a real window.
//!
//! Dependencies: `GStreamer` with its base, bad and libav plugins;
//! `data/black.h264`, three black 800 by 480 frames made with `videotestsrc`
//! and `x264enc`. The ignored test also needs `v4l2h264dec` and the hardware
//! decoder of a Raspberry Pi 4B.
//!
//! Constraints: no display and no network.

#![cfg(feature = "gstreamer")]

use std::thread;
use std::time::{Duration, Instant};

use aa_adapter_gstreamer::GstDisplay;
use aa_core::Key;
use aa_core::{TouchAction, TouchPointer};
use aa_platform::{KeySample, KeySource, TouchSample, TouchSource, VideoError, VideoOutput};
use gstreamer::prelude::*;
use gstreamer_video::video_event::NavigationEvent;

/// Three black frames.
const STREAM: &[u8] = include_bytes!("data/black.h264");
/// Longest wait for the pipeline, far above what it needs.
const PATIENCE: Duration = Duration::from_secs(10);

/// Waits until `done` returns true.
///
/// # Panics
///
/// Panics after [`PATIENCE`].
fn wait_until(mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < PATIENCE, "the pipeline did not get there");
        thread::sleep(Duration::from_millis(10));
    }
}

/// The stream is decoded to the sink, and a press on the sink comes back as a
/// touch, also after a restart.
///
/// Test case: TC-206
/// Verifies: F-08, F-09
#[test]
fn stream_is_shown_and_a_press_comes_back() {
    let mut display = GstDisplay::new("fakesink", 800, 480).expect("display");
    for _ in 0..2 {
        display.restart().expect("restart");
        display.push(STREAM, Some(1)).expect("push");
        let sink = display.pipeline().by_name("screen").expect("sink");
        let pad = sink.static_pad("sink").expect("pad");
        wait_until(|| pad.current_caps().is_some());
        let caps = pad.current_caps().expect("caps");
        let size = caps.structure(0).expect("structure");
        assert_eq!(size.get::<i32>("width"), Ok(800));
        assert_eq!(size.get::<i32>("height"), Ok(480));
        // False only says that no element claims the event.
        let _ = pad.push_event(NavigationEvent::new_mouse_button_press(1, 4.0, 2.0).build());
        let mut touch = None;
        wait_until(|| {
            touch = display.poll_touch();
            touch.is_some()
        });
        let pointer = TouchPointer::new(0, 4, 2);
        assert_eq!(
            touch,
            Some(TouchSample::new(TouchAction::Down, 0, vec![pointer]))
        );
        // The second pass presses again, so the finger has to leave.
        display.reset_touch();
    }
}

/// An element that does not exist is reported, and nothing else is run in its
/// place.
///
/// Test case: TC-207
/// Verifies: F-08, Q-01
#[test]
fn unknown_sink_is_refused() {
    for sink in ["no-such-sink", "fakesink ! fakesink"] {
        let refused = GstDisplay::new(sink, 800, 480).map(drop);
        assert!(
            matches!(&refused, Err(VideoError::Closed(reason)) if reason.contains(sink)),
            "{refused:?}"
        );
    }
}

/// An error of the pipeline, such as a closed window, is found without any
/// video, and stays.
///
/// Test case: TC-208
/// Verifies: F-07, F-08
#[test]
fn error_is_found_without_video() {
    let mut display = GstDisplay::new("fakesink", 800, 480).expect("display");
    assert_eq!(display.check(), Ok(()));
    let sink = display.pipeline().by_name("screen").expect("sink");
    gstreamer::element_error!(sink, gstreamer::ResourceError::NotFound, ["window closed"]);
    for _ in 0..2 {
        assert!(matches!(display.check(), Err(VideoError::Closed(_))));
    }
}

/// A finger that is down when the touches are reset is forgotten, with what it
/// did.
///
/// Test case: TC-209
/// Verifies: F-07, F-09
#[test]
fn reset_forgets_fingers() {
    let mut display = GstDisplay::new("fakesink", 800, 480).expect("display");
    let sink = display.pipeline().by_name("screen").expect("sink");
    let pad = sink.static_pad("sink").expect("pad");
    display.push(STREAM, Some(1)).expect("push");
    wait_until(|| pad.current_caps().is_some());
    let _ = pad.push_event(NavigationEvent::new_mouse_button_press(1, 4.0, 2.0).build());
    display.reset_touch();
    let _ = pad.push_event(NavigationEvent::new_mouse_button_release(1, 4.0, 2.0).build());
    assert_eq!(display.poll_touch(), None);
}

/// One picture reaches the sink without waiting for the next one, so that a
/// screen that stops changing is shown as it is.
///
/// Test case: TC-214
/// Verifies: F-08, Q-02
#[test]
fn one_picture_is_shown_at_once() {
    assert_one_picture_is_shown(GstDisplay::new("fakesink", 800, 480).expect("display"));
}

/// The hardware decoder of a Raspberry Pi 4B shows one picture without
/// waiting for the next, too. Run it on the board with `-- --ignored`; the run
/// is recorded as manual test TC-912, because a skipped test cannot be traced.
#[test]
#[ignore = "needs v4l2h264dec, which a Raspberry Pi 4B has"]
fn one_picture_is_shown_at_once_by_the_pi_decoder() {
    let description = "v4l2h264dec ! videoconvert ! fakesink name=screen";
    assert_one_picture_is_shown(GstDisplay::with_pipeline(description, 800, 480).expect("display"));
}

/// Pushes the configuration and one picture to `display`, whose sink is named
/// `screen`, and waits for the picture there.
///
/// # Panics
///
/// Panics if it does not arrive within [`PATIENCE`].
fn assert_one_picture_is_shown(mut display: GstDisplay) {
    let sink = display.pipeline().by_name("screen").expect("sink");
    let pad = sink.static_pad("sink").expect("pad");
    let (sender, shown) = std::sync::mpsc::channel();
    pad.add_probe(gstreamer::PadProbeType::BUFFER, move |_, _| {
        let _ = sender.send(());
        gstreamer::PadProbeReturn::Ok
    })
    .expect("probe");
    // The stream as the phone sends it: the configuration, then one picture.
    let starts: Vec<usize> = (0..STREAM.len() - 3)
        .filter(|&at| STREAM[at..].starts_with(&[0, 0, 1]))
        .collect();
    // Types 1 to 5 of a NAL unit hold picture data.
    let first = starts
        .iter()
        .position(|&at| (1..=5).contains(&(STREAM[at + 3] & 0x1f)))
        .expect("picture");
    let start = |index: usize| starts[index] - usize::from(STREAM[starts[index] - 1] == 0);
    display
        .push(&STREAM[..start(first)], None)
        .expect("configuration");
    display
        .push(&STREAM[start(first)..start(first + 1)], Some(1))
        .expect("picture");
    assert_eq!(shown.recv_timeout(PATIENCE), Ok(()));
}

/// An error of the decoder ends the stream, not the window: a restart shows
/// video again.
///
/// Test case: TC-215
/// Verifies: F-07, F-08
#[test]
fn a_bad_stream_can_be_started_again() {
    let mut display = GstDisplay::new("fakesink", 800, 480).expect("display");
    let decoder = display.pipeline().by_name("decoder").expect("decoder");
    gstreamer::element_error!(decoder, gstreamer::StreamError::Decode, ["bad data"]);
    assert!(matches!(display.check(), Err(VideoError::Stream(_))));
    assert_eq!(display.restart(), Ok(()));
    assert_eq!(display.check(), Ok(()));
}

/// A finger whose release is lost because too many events waited is lifted.
///
/// Test case: TC-216
/// Verifies: F-09, Q-02
#[test]
fn a_lost_release_lifts_the_finger() {
    let mut display = GstDisplay::new("fakesink", 800, 480).expect("display");
    let sink = display.pipeline().by_name("screen").expect("sink");
    let pad = sink.static_pad("sink").expect("pad");
    display.push(STREAM, Some(1)).expect("push");
    wait_until(|| pad.current_caps().is_some());
    let _ = pad.push_event(NavigationEvent::new_mouse_button_press(1, 4.0, 2.0).build());
    for _ in 0..1000 {
        let _ = pad.push_event(NavigationEvent::new_mouse_move(5.0, 2.0).build());
    }
    let _ = pad.push_event(NavigationEvent::new_mouse_button_release(1, 5.0, 2.0).build());
    let touches: Vec<TouchSample> = std::iter::from_fn(|| display.poll_touch()).collect();
    assert_eq!(
        touches.last().map(|touch| touch.action),
        Some(TouchAction::Up)
    );
}

/// A described pipeline shows the stream and reports touches, and the errors of
/// its sink end the window.
///
/// Test case: TC-256
/// Verifies: F-08, F-09
#[test]
fn a_described_pipeline_shows_and_touches() {
    let description = "queue ! avdec_h264 ! videoconvert ! fakesink name=mine sync=true";
    let mut display = GstDisplay::with_pipeline(description, 800, 480).expect("display");
    display.push(STREAM, Some(1)).expect("push");
    let sink = display.pipeline().by_name("mine").expect("sink");
    // The window shows each picture at once, whatever the description says.
    assert!(!sink.property::<bool>("sync"));
    let pad = sink.static_pad("sink").expect("pad");
    wait_until(|| pad.current_caps().is_some());
    let _ = pad.push_event(NavigationEvent::new_mouse_button_press(1, 4.0, 2.0).build());
    wait_until(|| display.poll_touch().is_some());
    gstreamer::element_error!(sink, gstreamer::ResourceError::NotFound, ["window closed"]);
    assert!(matches!(display.check(), Err(VideoError::Closed(_))));
}

/// A description that cannot take the video, or names no element that exists,
/// is refused.
///
/// Test case: TC-257
/// Verifies: F-08, Q-01
#[test]
fn unusable_video_pipeline_is_refused() {
    for description in [
        "videoconvert",
        "videotestsrc ! fakesink",
        "avdec_h264 ! no-such-element",
        "",
    ] {
        let refused = GstDisplay::with_pipeline(description, 800, 480).map(drop);
        assert!(
            matches!(refused, Err(VideoError::Closed(_))),
            "{description:?}: {refused:?}"
        );
    }
}

/// Elements that make their pads while running, such as `decodebin`, can be
/// used, and so can the names that the adapter uses itself.
///
/// Test case: TC-263
/// Verifies: F-08
#[test]
fn a_pipeline_with_late_pads_and_common_names_shows_video() {
    for description in [
        "decodebin ! videoconvert ! fakesink name=mine",
        "avdec_h264 name=parser ! videoconvert name=source ! fakesink name=mine",
    ] {
        let mut display = GstDisplay::with_pipeline(description, 800, 480).expect(description);
        let sink = display.pipeline().by_name("mine").expect("sink");
        let pad = sink.static_pad("sink").expect("pad");
        display.push(STREAM, Some(1)).expect("push");
        wait_until(|| pad.current_caps().is_some());
        assert_eq!(display.check(), Ok(()), "{description}");
    }
}

/// A description that cannot be joined to the video is named in the error.
///
/// Test case: TC-264
/// Verifies: F-08, Q-01
#[test]
fn a_link_failure_names_the_pipeline() {
    let description = "audioconvert ! fakesink";
    let refused = GstDisplay::with_pipeline(description, 800, 480).map(drop);
    assert!(
        matches!(&refused, Err(VideoError::Closed(reason)) if reason.contains(description)),
        "{refused:?}"
    );
}

/// A key pressed on the window is reported, and one from before a reset is not.
///
/// Test case: TC-276
/// Verifies: F-14, F-07
#[test]
fn window_keys_are_reported() {
    let mut display = GstDisplay::new("fakesink", 800, 480).expect("display");
    let sink = display.pipeline().by_name("screen").expect("sink");
    let pad = sink.static_pad("sink").expect("pad");
    display.push(STREAM, Some(1)).expect("push");
    wait_until(|| pad.current_caps().is_some());
    let _ = pad.push_event(NavigationEvent::new_key_press("Home").build());
    display.reset_keys();
    assert_eq!(display.poll_key(), None);
    let _ = pad.push_event(NavigationEvent::new_key_press("Escape").build());
    let _ = pad.push_event(NavigationEvent::new_key_release("Escape").build());
    for down in [true, false] {
        let mut sample = None;
        // A release is held back for a moment.
        wait_until(|| {
            sample = display.poll_key();
            sample.is_some()
        });
        let key = Key::Back;
        assert_eq!(sample, Some(KeySample::Key { key, down }));
    }
}
