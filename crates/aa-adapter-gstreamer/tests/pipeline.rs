//! Tests of the `GStreamer` pipeline without a window.
//!
//! Responsibilities: decoding a stream into a sink, the events that come back
//! from it, restarting and refusing.
//!
//! Does not own: the touch tracking (see `tracker.rs`) or a real window.
//!
//! Dependencies: `GStreamer` with its base, bad and libav plugins;
//! `data/black.h264`, three black 800 by 480 frames made with `videotestsrc`
//! and `x264enc`.
//!
//! Constraints: no display and no network.

#![cfg(feature = "gstreamer")]

use std::thread;
use std::time::{Duration, Instant};

use aa_adapter_gstreamer::GstDisplay;
use aa_core::{TouchAction, TouchPointer};
use aa_platform::{TouchSample, TouchSource, VideoError, VideoOutput};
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
