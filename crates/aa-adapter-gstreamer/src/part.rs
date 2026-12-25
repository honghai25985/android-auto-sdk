//! The part of a pipeline that the caller describes.
//!
//! Responsibilities: turning a `gst-launch-1.0` description into a bin with the
//! ends that its place needs.
//!
//! Does not own: the fixed parts around it (see `display` and `audio`).
//!
//! Dependencies: `gstreamer`.
//!
//! Constraints: a description may name any element and set any property, so it
//! must come from whoever runs the program, never from the phone.

use gstreamer as gst;
use gstreamer::prelude::*;

/// Which ends a described part must leave open.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Ends {
    /// Takes data: the end of a playing or showing pipeline.
    Sink,
    /// Gives data: the start of a recording pipeline.
    Source,
}

/// Name of the element put in front of or behind a description, to have a pad
/// to join it by.
const JOINT: &str = "aa-joint";

/// Returns the bin that `description` describes, with its open end as a pad
/// named `sink` or `src`. Allocates.
///
/// # Errors
///
/// A message that names the description, if `GStreamer` cannot build it or it
/// does not fit `ends`.
pub(crate) fn part(description: &str, ends: Ends) -> Result<gst::Bin, String> {
    let fail = |reason: String| failure(description, reason);
    // Not the automatic ghost pads of `GStreamer`: they also take the pads that
    // wait for an element such as `decodebin` to make its own.
    let (joined, pad) = match ends {
        Ends::Sink => (format!("identity name={JOINT} ! {description}"), "sink"),
        Ends::Source => (format!("{description} ! identity name={JOINT}"), "src"),
    };
    let bin =
        gst::parse::bin_from_description_full(&joined, false, None, gst::ParseFlags::FATAL_ERRORS)
            .map_err(|error| fail(error.to_string()))?
            .downcast::<gst::Bin>()
            .map_err(|_| fail("not a bin".to_owned()))?;
    let (ends_right, needs) = match ends {
        Ends::Sink => (
            bin.iterate_sinks().into_iter().next().is_some(),
            "it must take data and end in a sink",
        ),
        Ends::Source => (
            bin.iterate_sources().into_iter().next().is_some(),
            "it must start with a source",
        ),
    };
    if !ends_right {
        return Err(fail(needs.to_owned()));
    }
    let ghost = bin
        .by_name(JOINT)
        .and_then(|joint| joint.static_pad(pad))
        .and_then(|target| gst::GhostPad::builder_with_target(&target).ok())
        .map(|builder| builder.name(pad).build())
        .ok_or_else(|| fail("it cannot be joined".to_owned()))?;
    bin.add_pad(&ghost)
        .map_err(|error| fail(error.to_string()))?;
    Ok(bin)
}

/// Returns the message that `description` cannot be used because of `reason`.
pub(crate) fn failure(description: &str, reason: impl std::fmt::Display) -> String {
    format!("pipeline \"{description}\": {reason}")
}
