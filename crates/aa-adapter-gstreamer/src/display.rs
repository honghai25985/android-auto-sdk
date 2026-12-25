//! The video window: decodes H.264 into a `GStreamer` video sink and reads the
//! pointer events that the sink sends back.
//!
//! Responsibilities: the pipeline, its bound, its errors and its events.
//!
//! Does not own: what an event means for the phone (see `tracker`).
//!
//! Dependencies: `gstreamer`, `gstreamer-app`, `gstreamer-video`,
//! `aa-platform`, the `tracker` module.
//!
//! Constraints: no call blocks on the video. `GStreamer` runs its own threads;
//! events cross to the caller's thread through a bounded queue.

use std::collections::VecDeque;
use std::fmt;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use aa_platform::{TouchSample, TouchSource, VideoError, VideoOutput};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::AppSrc;
use gstreamer_video::video_event::NavigationEvent;

use crate::{PointerEvent, TouchTracker};

/// Most bytes of video that wait to be decoded (4 MiB, the largest message of
/// the core by default). Project default.
const MAX_WAITING_BYTES: u64 = 4 * 1024 * 1024;
/// Most window events that wait to be read; more are dropped. Far above what
/// arrives between two turns of a session loop.
const MAX_WAITING_EVENTS: usize = 256;
/// Number of the mouse button that touches: the first.
const FIRST_BUTTON: i32 = 1;

/// A window that shows the phone's video and takes touches on it.
///
/// Owns its pipeline and stops it when dropped. `Send`, not `Sync`.
///
/// # Examples
///
/// ```no_run
/// use aa_adapter_gstreamer::GstDisplay;
/// use aa_platform::{TouchSource, VideoOutput};
///
/// let mut display = GstDisplay::new("xvimagesink", 800, 480)?;
/// display.push(&[0, 0, 0, 1], None)?;
/// while let Some(touch) = display.poll_touch() {
///     println!("{touch:?}");
/// }
/// # Ok::<(), aa_platform::VideoError>(())
/// ```
///
/// Satisfies: F-08, F-09, DS-11
pub struct GstDisplay {
    /// Decodes and shows.
    pipeline: gst::Pipeline,
    /// Where the stream enters.
    source: AppSrc,
    /// Window events from `GStreamer`'s threads.
    events: Receiver<PointerEvent>,
    /// The fingers that are down.
    tracker: TouchTracker,
    /// Touches made from events and not yet taken.
    touches: VecDeque<TouchSample>,
    /// Why the pipeline failed, once it has.
    failure: Option<String>,
}

impl GstDisplay {
    /// Returns a running pipeline that shows video of `width` by `height`
    /// pixels in the video sink element named `sink`, such as `xvimagesink`.
    /// The window appears with the first picture. Allocates and starts
    /// `GStreamer` threads.
    ///
    /// # Errors
    ///
    /// [`VideoError::Closed`] with the reason if `GStreamer` cannot start, there
    /// is no element `sink`, or the pipeline cannot be built.
    ///
    /// Satisfies: F-08, F-09, Q-01, DS-11
    pub fn new(sink: &str, width: u16, height: u16) -> Result<Self, VideoError> {
        gst::init().map_err(closed)?;
        // Only an element name: the text becomes part of a pipeline below.
        if gst::ElementFactory::find(sink).is_none() {
            return Err(closed(format!("there is no video sink {sink}")));
        }
        let description = format!(
            "appsrc name=source is-live=true format=time do-timestamp=true \
             caps=video/x-h264,stream-format=byte-stream \
             ! h264parse ! decodebin name=decoder \
             videoconvert name=convert ! {sink} name=screen"
        );
        let pipeline = gst::parse::launch(&description)
            .map_err(closed)?
            .downcast::<gst::Pipeline>()
            .map_err(|_| closed("not a pipeline"))?;
        let screen = pipeline
            .by_name("screen")
            .ok_or_else(|| closed("the sink is missing"))?;
        // Show each picture at once: a late one is worse than an uneven pace.
        if screen.has_property("sync") {
            screen.set_property("sync", false);
        }
        link_decoder(&pipeline)?;
        let source = pipeline
            .by_name("source")
            .and_then(|element| element.downcast::<AppSrc>().ok())
            .ok_or_else(|| closed("the source is missing"))?;
        let (sender, events) = sync_channel(MAX_WAITING_EVENTS);
        forward_events(&source, sender)?;
        let display = Self {
            pipeline,
            source,
            events,
            tracker: TouchTracker::new(width, height),
            touches: VecDeque::new(),
            failure: None,
        };
        display.set_state(gst::State::Playing)?;
        Ok(display)
    }

    /// Returns the pipeline, for a caller that embeds or watches it. Changing
    /// its elements or state may stop the video.
    ///
    /// Satisfies: F-08
    #[must_use]
    pub fn pipeline(&self) -> &gst::Pipeline {
        &self.pipeline
    }

    /// Moves the pipeline to `state`.
    ///
    /// # Errors
    ///
    /// [`VideoError::Closed`] if an element refuses.
    fn set_state(&self, state: gst::State) -> Result<(), VideoError> {
        self.pipeline.set_state(state).map(drop).map_err(closed)
    }
}

impl VideoOutput for GstDisplay {
    /// Stops and starts the pipeline, so that the next data is a new stream.
    /// The window stays, and so do the fingers on it.
    ///
    /// # Errors
    ///
    /// [`VideoError::Closed`] if the pipeline failed or does not start.
    ///
    /// Satisfies: F-08, DS-11
    fn restart(&mut self) -> Result<(), VideoError> {
        self.check()?;
        // Not `Null`, in which a sink gives its window up.
        self.set_state(gst::State::Ready)?;
        self.set_state(gst::State::Playing)
    }

    /// Queues a copy of `data` for the decoder. The time is not used: each
    /// picture is shown when it is ready.
    ///
    /// # Errors
    ///
    /// [`VideoError::Full`] if more than 4 MiB already wait, and
    /// [`VideoError::Closed`] if the pipeline failed.
    ///
    /// Satisfies: F-08, Q-02, DS-11
    fn push(&mut self, data: &[u8], _timestamp_us: Option<u64>) -> Result<(), VideoError> {
        self.check()?;
        if self.source.current_level_bytes() > MAX_WAITING_BYTES {
            return Err(VideoError::Full);
        }
        let buffer = gst::Buffer::from_mut_slice(data.to_vec());
        self.source.push_buffer(buffer).map(drop).map_err(closed)
    }

    /// Returns the first error that the pipeline reported, such as a closed
    /// window.
    ///
    /// # Errors
    ///
    /// [`VideoError::Closed`] with it.
    ///
    /// Satisfies: F-07, F-08, DS-11
    fn check(&mut self) -> Result<(), VideoError> {
        if self.failure.is_none() {
            let message = self
                .pipeline
                .bus()
                .and_then(|bus| bus.pop_filtered(&[gst::MessageType::Error]));
            if let Some(gst::MessageView::Error(error)) = message.as_ref().map(|m| m.view()) {
                self.failure = Some(error.error().to_string());
            }
        }
        self.failure
            .as_ref()
            .map_or(Ok(()), |reason| Err(closed(reason)))
    }
}

impl TouchSource for GstDisplay {
    /// Returns the oldest touch that waits, or `None`.
    ///
    /// Satisfies: F-09, DS-11
    fn poll_touch(&mut self) -> Option<TouchSample> {
        while let Ok(event) = self.events.try_recv() {
            self.touches.extend(self.tracker.handle(event));
        }
        self.touches.pop_front()
    }

    /// Drops the fingers, the events and the touches that wait.
    ///
    /// Satisfies: F-07, F-09, DS-11
    fn reset_touch(&mut self) {
        while self.events.try_recv().is_ok() {}
        self.tracker.handle(PointerEvent::Cancel);
        self.touches.clear();
    }
}

impl Drop for GstDisplay {
    /// Stops the pipeline and closes its window.
    fn drop(&mut self) {
        // Nothing can act on a failure here.
        let _ = self.set_state(gst::State::Null);
    }
}

/// Returns the error of an output that cannot go on because of `reason`.
fn closed(reason: impl fmt::Display) -> VideoError {
    VideoError::Closed(reason.to_string())
}

/// Links the output of the decoder of `pipeline` to its converter, each time
/// the decoder makes one: it makes a new one after a restart, which a link
/// written in the pipeline description would not follow.
///
/// # Errors
///
/// [`VideoError::Closed`] if an element is missing.
fn link_decoder(pipeline: &gst::Pipeline) -> Result<(), VideoError> {
    let element = |name: &str| {
        pipeline
            .by_name(name)
            .ok_or_else(|| closed(format!("the element {name} is missing")))
    };
    let input = element("convert")?
        .static_pad("sink")
        .ok_or_else(|| closed("the converter has no input"))?;
    element("decoder")?.connect_pad_added(move |_, output| {
        // A failure stops the stream, which the bus then reports.
        if !input.is_linked() {
            let _ = output.link(&input);
        }
    });
    Ok(())
}

/// Sends the pointer events that travel up to `source` to `sender`. They are
/// dropped while the queue is full.
///
/// # Errors
///
/// [`VideoError::Closed`] if `source` cannot be watched.
fn forward_events(source: &AppSrc, sender: SyncSender<PointerEvent>) -> Result<(), VideoError> {
    let pad = source
        .static_pad("src")
        .ok_or_else(|| closed("the source has no output"))?;
    pad.add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| {
        let event = info
            .event()
            .and_then(|event| NavigationEvent::parse(event).ok())
            .and_then(|event| pointer_event(&event));
        if let Some(event) = event {
            // See above; the caller must not hold GStreamer's thread up.
            let _ = sender.try_send(event);
        }
        gst::PadProbeReturn::Ok
    })
    .map(drop)
    .ok_or_else(|| closed("the source cannot be watched"))
}

/// Returns what `event` says about a pointer, if it is about one.
fn pointer_event(event: &NavigationEvent) -> Option<PointerEvent> {
    Some(match *event {
        NavigationEvent::MouseButtonPress {
            button: FIRST_BUTTON,
            x,
            y,
            ..
        } => PointerEvent::MousePress { x, y },
        NavigationEvent::MouseButtonRelease {
            button: FIRST_BUTTON,
            x,
            y,
            ..
        } => PointerEvent::MouseRelease { x, y },
        NavigationEvent::MouseMove { x, y, .. } => PointerEvent::MouseMove { x, y },
        NavigationEvent::TouchDown {
            identifier, x, y, ..
        } => PointerEvent::Down {
            id: identifier,
            x,
            y,
        },
        NavigationEvent::TouchMotion {
            identifier, x, y, ..
        } => PointerEvent::Move {
            id: identifier,
            x,
            y,
        },
        NavigationEvent::TouchUp {
            identifier, x, y, ..
        } => PointerEvent::Up {
            id: identifier,
            x,
            y,
        },
        NavigationEvent::TouchCancel { .. } => PointerEvent::Cancel,
        _ => return None,
    })
}
