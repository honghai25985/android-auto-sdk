//! `aa-adapter-gstreamer`: shows the phone's video in a window, reads the
//! touches and keys on it, plays its audio and records for it, through `GStreamer`.
//!
//! Responsibilities: the video output, audio output and input, touch source and key
//! source of [`aa_platform`], and turning window events into touches and keys.
//!
//! Does not own: the protocol (see `aa-core`) or the session.
//!
//! Dependencies: `aa-core`, `aa-platform`, and `GStreamer` 1.22 or later with
//! the `gstreamer` feature.
//!
//! Constraints: without the feature the crate holds only [`TouchTracker`] and
//! [`KeyTracker`], and needs no system library.

#![forbid(unsafe_code)]

#[cfg(feature = "gstreamer")]
mod audio;
#[cfg(feature = "gstreamer")]
mod display;
mod keys;
#[cfg(feature = "gstreamer")]
mod part;
mod tracker;

#[cfg(feature = "gstreamer")]
pub use audio::{GstAudioInput, GstAudioOutput};
#[cfg(feature = "gstreamer")]
pub use display::GstDisplay;
pub use keys::{KeyTracker, WINDOW_KEYS};
pub use tracker::{PointerEvent, TouchTracker};
