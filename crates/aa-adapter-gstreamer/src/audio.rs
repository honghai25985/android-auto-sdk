//! `GStreamer` pipelines that play and record uncompressed audio.
//!
//! Responsibilities: queueing samples for a sound device, within a bound, its
//! volume, and recording from one.
//!
//! Does not own: which streams there are or how loud each should be.
//!
//! Dependencies: `aa-core`, `aa-platform`, `GStreamer` 1.22 or later with its base
//! plugins, the `part` module.
//!
//! Constraints: [`GstAudioOutput::push`] and
//! [`GstAudioInput`]'s `poll` do not block; `GStreamer` plays on
//! threads of its own.

use aa_core::MICROPHONE_RATE_HZ;
use aa_platform::{AudioError, AudioInput, AudioOutput};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::{AppSink, AppSrc};

use crate::part::{Ends, failure, part};

/// Bytes of one sample: signed 16 bits.
const SAMPLE_BYTES: u64 = 2;
/// Most recorded pieces that wait; older ones are dropped. At 10 ms a piece,
/// the usual size of a `GStreamer` source, about a second. Project default.
const MAX_RECORDED: u32 = 100;
/// How far ahead of the present a sound that follows a pause is timed, so that
/// it does not reach the device late. Project default.
const LEAD: gst::ClockTime = gst::ClockTime::from_mseconds(60);
/// Most sound that may wait to be played.
// shortcut(#47): what a burst leaves waiting is not caught up.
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
    /// `channels` interleaved channels into `sink`: an element such as
    /// `autoaudiosink`, or a `gst-launch-1.0` description that takes raw audio
    /// and ends in a sink, such as `audioconvert ! alsasink device=default`.
    /// It may name any element, so it must come from whoever runs the program,
    /// never from the phone. `rate` and `channels` must be above 0. Allocates and
    /// starts `GStreamer` threads.
    ///
    /// # Errors
    ///
    /// [`AudioError`] if `GStreamer` cannot start, `sink` cannot be used, or
    /// the sound device cannot be opened.
    ///
    /// Satisfies: F-11, Q-01
    pub fn new(sink: &str, rate: u32, channels: u32) -> Result<Self, AudioError> {
        gst::init().map_err(failed)?;
        // No `queue`: the source has its own thread. The sink keeps its default
        // synchronisation; each buffer says when it is to be played (see
        // `push`).
        let description = format!(
            "appsrc name=source is-live=true format=time \
             caps=audio/x-raw,format=S16LE,layout=interleaved,rate={rate},channels={channels} \
             ! audioconvert ! audioresample ! volume name=volume"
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
        // A sink named alone keeps the name `speaker`, for a caller to find.
        let speaker = match gst::ElementFactory::find(sink) {
            Some(_) => part(&format!("{sink} name=speaker"), Ends::Sink),
            None => part(sink, Ends::Sink),
        }
        .map_err(failed)?;
        pipeline.add(&speaker).map_err(failed)?;
        volume
            .link(&speaker)
            .map_err(|error| failed(failure(sink, error)))?;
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
        if fell_back(&output.pipeline, "autoaudiosink", "fakesink") {
            return Err(failed(format!("{sink} found no sound device")));
        }
        Ok(output)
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
        take_error(&self.pipeline)?;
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

/// Records signed 16-bit little-endian mono samples at
/// [`MICROPHONE_RATE_HZ`].
///
/// # Thread safety
///
/// `Send` and `Sync`; recording needs `&mut self`.
///
/// # Examples
///
/// ```no_run
/// use aa_adapter_gstreamer::GstAudioInput;
/// use aa_platform::AudioInput;
///
/// let mut input = GstAudioInput::new("autoaudiosrc")?;
/// input.start()?;
/// let samples = input.poll()?;
/// # Ok::<(), aa_platform::AudioError>(())
/// ```
///
/// Satisfies: F-12
// shortcut(#49): no echo cancellation, so it also records the speakers.
pub struct GstAudioInput {
    /// The pipeline, stopped while nothing is recorded.
    pipeline: gst::Pipeline,
    /// Where samples come out.
    sink: AppSink,
    /// What the caller said to record from.
    source: String,
    /// Whether it records.
    recording: bool,
}

impl GstAudioInput {
    /// Returns a stopped pipeline that records from `source`: an element such
    /// as `autoaudiosrc`, or a `gst-launch-1.0` description that starts with a
    /// source and gives raw audio, such as `pulsesrc ! audioconvert`. It may
    /// name any element, so it must come from whoever runs the program, never
    /// from the phone. No device is opened. Allocates.
    ///
    /// # Errors
    ///
    /// [`AudioError`] if `GStreamer` cannot start or `source` cannot be used.
    ///
    /// Satisfies: F-12, Q-01
    pub fn new(source: &str) -> Result<Self, AudioError> {
        gst::init().map_err(failed)?;
        // `sync=true`: a source that is not live, such as `audiotestsrc`,
        // would otherwise record as fast as it can.
        let description = format!(
            "audioconvert name=convert ! audioresample \
             ! audio/x-raw,format=S16LE,layout=interleaved,rate={MICROPHONE_RATE_HZ},channels=1 \
             ! appsink name=recorded sync=true drop=true max-buffers={MAX_RECORDED}"
        );
        let pipeline = gst::parse::launch(&description)
            .map_err(failed)?
            .downcast::<gst::Pipeline>()
            .map_err(|_| failed("not a pipeline"))?;
        let sink = pipeline
            .by_name("recorded")
            .and_then(|element| element.downcast::<AppSink>().ok())
            .ok_or_else(|| failed("the sink is missing"))?;
        let microphone = part(source, Ends::Source).map_err(failed)?;
        let convert = pipeline
            .by_name("convert")
            .ok_or_else(|| failed("the converter is missing"))?;
        pipeline.add(&microphone).map_err(failed)?;
        microphone
            .link(&convert)
            .map_err(|error| failed(failure(source, error)))?;
        Ok(Self {
            pipeline,
            sink,
            source: source.to_owned(),
            recording: false,
        })
    }
}

impl GstAudioInput {
    /// Returns the pipeline, for a caller that embeds or watches it. Changing
    /// its elements or state may stop the recording.
    ///
    /// Satisfies: F-12
    #[must_use]
    pub fn pipeline(&self) -> &gst::Pipeline {
        &self.pipeline
    }
}

impl AudioInput for GstAudioInput {
    /// Opens the device and records.
    ///
    /// # Errors
    ///
    /// [`AudioError`] if there is no device or it cannot be opened.
    ///
    /// Satisfies: F-12
    fn start(&mut self) -> Result<(), AudioError> {
        // An error of an earlier attempt must not end this one.
        if let Some(bus) = self.pipeline.bus() {
            while bus.pop().is_some() {}
        }
        if let Err(error) = self.pipeline.set_state(gst::State::Playing) {
            self.stop();
            return Err(failed(error));
        }
        // As for the output: with no device, `autoaudiosrc` records from a
        // `fakesrc`.
        if fell_back(&self.pipeline, "autoaudiosrc", "fakesrc") {
            self.stop();
            return Err(failed(format!("{} found no microphone", self.source)));
        }
        self.recording = true;
        Ok(())
    }

    /// Stops recording, drops what waits and closes the device.
    ///
    /// Satisfies: F-12
    fn stop(&mut self) {
        self.recording = false;
        // Nothing can be done about a pipeline that does not stop.
        let _ = self.pipeline.set_state(gst::State::Null);
    }

    /// Returns the oldest recorded samples that wait, or `None`.
    ///
    /// # Errors
    ///
    /// [`AudioError`] once the pipeline has failed.
    ///
    /// Satisfies: F-12, Q-02
    fn poll(&mut self) -> Result<Option<Vec<u8>>, AudioError> {
        if !self.recording {
            return Ok(None);
        }
        take_error(&self.pipeline)?;
        let Some(sample) = self.sink.try_pull_sample(gst::ClockTime::ZERO) else {
            return Ok(None);
        };
        let samples = sample
            .buffer()
            .and_then(|buffer| buffer.map_readable().ok().map(|map| map.to_vec()));
        Ok(samples)
    }
}

impl Drop for GstAudioInput {
    /// Stops the pipeline and closes the device.
    fn drop(&mut self) {
        self.stop();
    }
}

/// Whether an element of the factory `auto` in `pipeline` holds one of the
/// factory `fake`, its stand-in when there is no device.
fn fell_back(pipeline: &gst::Pipeline, auto: &str, fake: &str) -> bool {
    let made_by = |element: &gst::Element, name: &str| {
        element
            .factory()
            .is_some_and(|factory| factory.name() == name)
    };
    pipeline
        .iterate_recurse()
        .into_iter()
        .flatten()
        .filter(|element| made_by(element, auto))
        .filter_map(|element| element.downcast::<gst::Bin>().ok())
        .any(|bin| {
            bin.iterate_recurse()
                .into_iter()
                .flatten()
                .any(|inner| made_by(&inner, fake))
        })
}

/// Returns the next error that `pipeline` reported.
///
/// # Errors
///
/// That error.
fn take_error(pipeline: &gst::Pipeline) -> Result<(), AudioError> {
    let error = pipeline
        .bus()
        .and_then(|bus| bus.pop_filtered(&[gst::MessageType::Error]));
    match error.as_ref().map(|message| message.view()) {
        Some(gst::MessageView::Error(error)) => Err(failed(error.error())),
        _ => Ok(()),
    }
}

/// Returns the error for `reason`.
fn failed(reason: impl std::fmt::Display) -> AudioError {
    AudioError(format!("{reason}"))
}
