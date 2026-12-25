//! A `GStreamer` pipeline that plays uncompressed audio.
//!
//! Responsibilities: queueing samples for a sound device, within a bound, and
//! its volume.
//!
//! Does not own: which streams there are or how loud each should be.
//!
//! Dependencies: `aa-platform`, `GStreamer` 1.22 or later with its base
//! plugins.
//!
//! Constraints: [`GstAudioOutput::push`] does not block; `GStreamer` plays on
//! threads of its own.

use aa_platform::{AudioError, AudioOutput};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::AppSrc;

/// Bytes of one sample: signed 16 bits.
const SAMPLE_BYTES: u64 = 2;
/// How far ahead of the present a sound that follows a pause is timed, so that
/// it does not reach the device late. Project default.
const LEAD: gst::ClockTime = gst::ClockTime::from_mseconds(60);
/// Most sound that may wait to be played.
const MAX_AHEAD: gst::ClockTime = gst::ClockTime::from_seconds(1);

/// Plays signed 16-bit little-endian samples of one format.
///
/// # Thread safety
///
/// `Send` and `Sync`; playing needs `&mut self`.
///
/// # Examples
///
/// ```no_run
/// use aa_adapter_gstreamer::GstAudioOutput;
/// use aa_platform::AudioOutput;
///
/// let mut output = GstAudioOutput::new("autoaudiosink", 16_000, 1)?;
/// output.push(&[0; 320])?;
/// # Ok::<(), aa_platform::AudioError>(())
/// ```
///
/// Satisfies: F-11
pub struct GstAudioOutput {
    /// The pipeline.
    pipeline: gst::Pipeline,
    /// Where samples go in.
    source: AppSrc,
    /// Sets how loud they are.
    volume: gst::Element,
    /// Bytes of one sample of every channel.
    frame_bytes: u64,
    /// Samples a second.
    rate: u64,
    /// When the sound that waits ends, on the pipeline's running clock.
    next: gst::ClockTime,
}

impl GstAudioOutput {
    /// Returns a running pipeline that plays `rate` samples a second on
    /// `channels` interleaved channels to the element named `sink`, such as
    /// `autoaudiosink`. `rate` and `channels` must be above 0. Allocates and
    /// starts `GStreamer` threads.
    ///
    /// # Errors
    ///
    /// [`AudioError`] if `GStreamer` cannot start, there is no element `sink`,
    /// or the sound device cannot be opened.
    ///
    /// Satisfies: F-11, Q-01
    pub fn new(sink: &str, rate: u32, channels: u32) -> Result<Self, AudioError> {
        gst::init().map_err(failed)?;
        // Only an element name: the text becomes part of a pipeline below.
        if gst::ElementFactory::find(sink).is_none() {
            return Err(failed(format!("there is no audio sink {sink}")));
        }
        // No `queue`: the source has its own thread. The sink keeps its default
        // synchronisation; each buffer says when it is to be played (see
        // `push`).
        let description = format!(
            "appsrc name=source is-live=true format=time \
             caps=audio/x-raw,format=S16LE,layout=interleaved,rate={rate},channels={channels} \
             ! audioconvert ! audioresample ! volume name=volume \
             ! {sink} name=speaker"
        );
        let pipeline = gst::parse::launch(&description)
            .map_err(failed)?
            .downcast::<gst::Pipeline>()
            .map_err(|_| failed("not a pipeline"))?;
        let element = |name: &str| {
            pipeline
                .by_name(name)
                .ok_or_else(|| failed(format!("{name} is missing")))
        };
        let source = element("source")?
            .downcast::<AppSrc>()
            .map_err(|_| failed("the source is missing"))?;
        let volume = element("volume")?;
        let frame_bytes = SAMPLE_BYTES * u64::from(channels);
        let output = Self {
            pipeline,
            source,
            volume,
            frame_bytes,
            rate: u64::from(rate),
            next: gst::ClockTime::ZERO,
        };
        output
            .pipeline
            .set_state(gst::State::Playing)
            .map_err(failed)?;
        // With no usable device, `autoaudiosink` plays into a `fakesink` and
        // only warns.
        if sink != "fakesink" && output.plays_into_nothing() {
            return Err(failed(format!("{sink} found no sound device")));
        }
        Ok(output)
    }

    /// Whether an element of the pipeline is a `fakesink`.
    fn plays_into_nothing(&self) -> bool {
        self.pipeline
            .iterate_recurse()
            .into_iter()
            .flatten()
            .filter_map(|element| element.factory())
            .any(|factory| factory.name() == "fakesink")
    }

    /// Returns the pipeline, for a caller that embeds or watches it. Changing
    /// its elements or state may stop the sound.
    ///
    /// Satisfies: F-11
    #[must_use]
    pub fn pipeline(&self) -> &gst::Pipeline {
        &self.pipeline
    }
}

impl AudioOutput for GstAudioOutput {
    /// Queues a copy of the whole frames of `samples`, to be played after what
    /// waits, or at once after a pause. They are dropped if more than one second
    /// already waits.
    ///
    /// # Errors
    ///
    /// [`AudioError`] once the pipeline has failed.
    ///
    /// Satisfies: F-11, Q-02
    fn push(&mut self, samples: &[u8]) -> Result<(), AudioError> {
        let error = self
            .pipeline
            .bus()
            .and_then(|bus| bus.pop_filtered(&[gst::MessageType::Error]));
        if let Some(message) = error
            && let gst::MessageView::Error(error) = message.view()
        {
            return Err(failed(error.error()));
        }
        let frame = usize::try_from(self.frame_bytes).map_err(failed)?;
        let whole = samples.len() - samples.len() % frame;
        // No clock until the pipeline runs: time from its start.
        let now = self
            .pipeline
            .current_running_time()
            .unwrap_or(gst::ClockTime::ZERO);
        let start = if self.next > now {
            self.next
        } else {
            now + LEAD
        };
        if whole == 0 || start > now + MAX_AHEAD {
            return Ok(());
        }
        let frames = u64::try_from(whole).map_err(failed)? / self.frame_bytes;
        let duration = gst::ClockTime::SECOND
            .mul_div_floor(frames, self.rate)
            .ok_or_else(|| failed("no sample rate"))?;
        let mut buffer = gst::Buffer::from_mut_slice(samples[..whole].to_vec());
        if let Some(buffer) = buffer.get_mut() {
            buffer.set_pts(start);
            buffer.set_duration(duration);
        }
        self.next = start + duration;
        self.source.push_buffer(buffer).map(drop).map_err(failed)
    }

    /// Sets how loud the samples are played, from 0 (silent) to 1 (as sent).
    ///
    /// Satisfies: F-11
    fn set_volume(&mut self, volume: f64) {
        self.volume.set_property("volume", volume.clamp(0.0, 1.0));
    }
}

impl Drop for GstAudioOutput {
    /// Stops the pipeline and closes the sound device.
    fn drop(&mut self) {
        // Nothing can be done about a pipeline that does not stop.
        let _ = self.pipeline.set_state(gst::State::Null);
    }
}

/// Returns the error for `reason`.
fn failed(reason: impl std::fmt::Display) -> AudioError {
    AudioError(format!("{reason}"))
}
