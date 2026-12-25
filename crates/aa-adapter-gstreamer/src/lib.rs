//! `aa-adapter-gstreamer`: shows the phone's video in a window, reads the
//! touches on it, plays its audio and records for it, through `GStreamer`.
//!
//! Responsibilities: the video output, audio output and input, and touch source of
//! [`aa_platform`], and turning window events into touches.
//!
//! Does not own: the protocol (see `aa-core`) or the session.
//!
//! Dependencies: `aa-core`, `aa-platform`, and `GStreamer` 1.22 or later with
//! the `gstreamer` feature.
//!
//! Constraints: without the feature the crate holds only [`TouchTracker`] and
//! needs no system library.

#![forbid(unsafe_code)]

#[cfg(feature = "gstreamer")]
mod audio;
#[cfg(feature = "gstreamer")]
mod display;
#[cfg(feature = "gstreamer")]
mod part;
mod tracker;

#[cfg(feature = "gstreamer")]
pub use audio::{GstAudioInput, GstAudioOutput};
#[cfg(feature = "gstreamer")]
pub use display::GstDisplay;
pub use tracker::{PointerEvent, TouchTracker};
