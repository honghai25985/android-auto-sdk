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

/// Returns the bin that `description` describes, with its open end as a pad
/// named `sink` or `src`. Allocates.
///
/// # Errors
///
/// A message that names the description, if `GStreamer` cannot build it or its
/// open ends are not `ends`.
pub(crate) fn part(description: &str, ends: Ends) -> Result<gst::Bin, String> {
    let fail = |reason: String| format!("pipeline \"{description}\": {reason}");
    let bin = gst::parse::bin_from_description_full(
        description,
        true,
        None,
        gst::ParseFlags::FATAL_ERRORS,
    )
    .map_err(|error| fail(error.to_string()))?
    .downcast::<gst::Bin>()
    .map_err(|_| fail("not a bin".to_owned()))?;
    let open = (
        bin.static_pad("sink").is_some(),
        bin.static_pad("src").is_some(),
    );
    match (ends, open) {
        (Ends::Sink, (true, false)) | (Ends::Source, (false, true)) => Ok(bin),
        (Ends::Sink, _) => Err(fail("it must take data and end in a sink".to_owned())),
        (Ends::Source, _) => Err(fail("it must start with a source".to_owned())),
    }
}
