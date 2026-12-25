//! Tests of the `GStreamer` audio output and input without a sound device.
//!
//! Responsibilities: samples reaching the sink, their timing, the volume and
//! refusals, and recording between start and stop.
//!
//! Does not own: what a real device plays.
//!
//! Dependencies: `GStreamer` with its base plugins.
//!
//! Constraints: no sound device and no network.

#![cfg(feature = "gstreamer")]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use aa_adapter_gstreamer::{GstAudioInput, GstAudioOutput};
use aa_platform::{AudioInput, AudioOutput};
use gstreamer::prelude::*;

/// Longest wait for the pipeline, far above what it needs.
const PATIENCE: Duration = Duration::from_secs(10);

/// Pushed samples reach the sink as whole frames, and the volume is set on the
/// way.
///
/// Test case: TC-242
/// Verifies: F-11, Q-01
#[test]
fn samples_reach_the_sink() {
    let mut output = GstAudioOutput::new("fakesink", 48_000, 2).expect("output");
    let sink = output.pipeline().by_name("speaker").expect("sink");
    let received = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&received);
    sink.static_pad("sink").expect("pad").add_probe(
        gstreamer::PadProbeType::BUFFER,
        move |_, info| {
            if let Some(buffer) = info.buffer() {
                count.fetch_add(buffer.size(), Ordering::Relaxed);
            }
            gstreamer::PadProbeReturn::Ok
        },
    );
    // Half a frame at the end, which must not be played.
    output.push(&[0; 4002]).expect("push");
    let start = Instant::now();
    while received.load(Ordering::Relaxed) < 4000 {
        assert!(start.elapsed() < PATIENCE, "no samples arrived");
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(received.load(Ordering::Relaxed), 4000);
    output.set_volume(0.25);
    let volume = output.pipeline().by_name("volume").expect("volume");
    assert!((volume.property::<f64>("volume") - 0.25).abs() < f64::EPSILON);
}

/// Samples that arrive in a burst are timed one after another, those after a
/// pause are timed at the present, and no more than a second waits.
///
/// Test case: TC-246
/// Verifies: F-11, Q-02
#[test]
fn samples_are_timed_for_the_device() {
    let mut output = GstAudioOutput::new("fakesink", 16_000, 1).expect("output");
    let sink = output.pipeline().by_name("speaker").expect("sink");
    let times = Arc::new(Mutex::new(Vec::new()));
    let seen = Arc::clone(&times);
    sink.static_pad("sink").expect("pad").add_probe(
        gstreamer::PadProbeType::BUFFER,
        move |_, info| {
            if let Some(time) = info.buffer().and_then(|buffer| buffer.pts()) {
                seen.lock().expect("lock").push(time.mseconds());
            }
            gstreamer::PadProbeReturn::Ok
        },
    );
    let wait_for = |count| {
        let start = Instant::now();
        while times.lock().expect("lock").len() < count {
            assert!(start.elapsed() < PATIENCE, "no samples arrived");
            thread::sleep(Duration::from_millis(10));
        }
    };
    // Three seconds in one burst, 100 ms at a time: about one is taken.
    for _ in 0..30 {
        output.push(&[0; 3200]).expect("push");
    }
    wait_for(10);
    // Once the second has passed, the next piece is timed at the present.
    thread::sleep(Duration::from_millis(1500));
    let taken = times.lock().expect("lock").clone();
    output.push(&[0; 3200]).expect("push");
    wait_for(taken.len() + 1);
    assert!((10..=12).contains(&taken.len()), "{taken:?}");
    assert!(
        taken.windows(2).all(|pair| pair[1] - pair[0] == 100),
        "{taken:?}"
    );
    let resumed = *times.lock().expect("lock").last().expect("a time");
    assert!(resumed >= 1500, "{resumed} after {taken:?}");
}

/// A sink that does not exist is refused.
///
/// Test case: TC-243
/// Verifies: F-11, Q-01
#[test]
fn unknown_sink_is_refused() {
    assert!(GstAudioOutput::new("nosuchsink", 16_000, 1).is_err());
    assert!(GstAudioOutput::new("fakesink ! fakesink", 16_000, 1).is_err());
}

/// Without a usable sink, `autoaudiosink` would play into nothing; that is
/// refused.
///
/// Test case: TC-247
/// Verifies: F-11
#[test]
fn a_missing_sound_device_is_reported() {
    gstreamer::init().expect("init");
    // Hides every real audio sink from this process; the other tests name
    // their sink.
    let sinks = gstreamer::ElementFactory::factories_with_type(
        gstreamer::ElementFactoryType::AUDIOVIDEO_SINKS,
        gstreamer::Rank::MARGINAL,
    );
    for sink in sinks {
        if sink.name() != "autoaudiosink" {
            sink.set_rank(gstreamer::Rank::NONE);
        }
    }
    assert!(GstAudioOutput::new("autoaudiosink", 16_000, 1).is_err());
    // Also beside a `fakesink` that the caller asked for.
    let split = "tee name=t ! queue ! autoaudiosink t. ! queue ! fakesink";
    assert!(GstAudioOutput::new(split, 16_000, 1).is_err());
}

/// Returns the next recorded samples of `input`.
///
/// # Panics
///
/// Panics after [`PATIENCE`].
fn next_samples(input: &mut GstAudioInput) -> Vec<u8> {
    let start = Instant::now();
    loop {
        if let Some(samples) = input.poll().expect("poll") {
            return samples;
        }
        assert!(start.elapsed() < PATIENCE, "nothing was recorded");
        thread::sleep(Duration::from_millis(10));
    }
}

/// Samples come only between start and stop, also a second time.
///
/// Test case: TC-250
/// Verifies: F-12, Q-02
#[test]
fn samples_are_recorded_between_start_and_stop() {
    let mut input = GstAudioInput::new("audiotestsrc").expect("input");
    assert_eq!(input.poll(), Ok(None));
    for _ in 0..2 {
        input.start().expect("start");
        let samples = next_samples(&mut input);
        // Whole 16-bit samples.
        assert!(!samples.is_empty() && samples.len().is_multiple_of(2));
        input.stop();
        assert_eq!(input.poll(), Ok(None));
    }
}

/// A source that does not exist is refused.
///
/// Test case: TC-251
/// Verifies: F-12, Q-01
#[test]
fn unknown_source_is_refused() {
    assert!(GstAudioInput::new("nosuchsrc").is_err());
    assert!(GstAudioInput::new("audiotestsrc ! no-such-element").is_err());
}

/// An error that was left over does not end the next recording.
///
/// Test case: TC-253
/// Verifies: F-12
#[test]
fn an_old_error_does_not_end_a_new_recording() {
    let mut input = GstAudioInput::new("audiotestsrc").expect("input");
    let old = gstreamer::message::Error::new(gstreamer::CoreError::Failed, "busy");
    input.pipeline().post_message(old).expect("post");
    input.start().expect("start");
    assert!(!next_samples(&mut input).is_empty());
}

/// Audio is played into and recorded from described pipelines.
///
/// Test case: TC-258
/// Verifies: F-11, F-12
#[test]
fn described_audio_pipelines_play_and_record() {
    let mut output =
        GstAudioOutput::new("audioconvert ! fakesink name=mine", 16_000, 1).expect("output");
    output.push(&[0; 320]).expect("push");
    assert!(output.pipeline().by_name("mine").is_some());
    let mut input = GstAudioInput::new("audiotestsrc is-live=true ! audioconvert").expect("input");
    input.start().expect("start");
    assert!(!next_samples(&mut input).is_empty());
}

/// A description with the wrong ends is refused.
///
/// Test case: TC-259
/// Verifies: F-11, F-12, Q-01
#[test]
fn audio_pipeline_with_wrong_ends_is_refused() {
    for output in ["audioconvert", "audiotestsrc ! fakesink", ""] {
        assert!(
            GstAudioOutput::new(output, 16_000, 1).is_err(),
            "{output:?}"
        );
    }
    for input in ["audioconvert", "audiotestsrc ! fakesink", "fakesink", ""] {
        assert!(GstAudioInput::new(input).is_err(), "{input:?}");
    }
}

/// A source that is not live is read no faster than sound is made, so that the
/// samples that wait come to an end.
///
/// Test case: TC-261
/// Verifies: F-12, Q-02
#[test]
fn a_source_that_is_not_live_is_read_in_real_time() {
    let mut input = GstAudioInput::new("audiotestsrc").expect("input");
    let start = Instant::now();
    input.start().expect("start");
    let mut bytes = 0;
    while start.elapsed() < Duration::from_millis(500) {
        if let Some(samples) = input.poll().expect("poll") {
            bytes += samples.len();
        }
    }
    // 500 ms of 16-bit mono at 16 kHz are 16,000 bytes; twice that at most.
    assert!((1..32_000).contains(&bytes), "{bytes}");
}
