//! The video window: decodes H.264 into a `GStreamer` video sink and reads the
//! pointer events that the sink sends back.
//!
//! Responsibilities: the pipeline, its bound, its errors and its events.
//!
//! Does not own: what an event means for the phone (see `tracker`).
//!
//! Dependencies: `gstreamer`, `gstreamer-app`, `gstreamer-video`,
//! `aa-platform`, the `part` and `tracker` modules.
//!
//! Constraints: no call blocks on the video. `GStreamer` runs its own threads;
//! events cross to the caller's thread through a bounded queue.

use std::collections::VecDeque;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::Instant;

use aa_platform::{KeySample, KeySource, TouchSample, TouchSource, VideoError, VideoOutput};
use gstreamer as gst;
use gstreamer::prelude::*;
use gstreamer_app::AppSrc;
use gstreamer_video::video_event::NavigationEvent;

use crate::part::{Ends, failure, part};
use crate::{KeyTracker, PointerEvent, TouchTracker};

/// Most bytes of video that wait to be decoded (4 MiB, the largest message of
/// the core by default). Project default.
const MAX_WAITING_BYTES: u64 = 4 * 1024 * 1024;
/// Most window events that wait to be read; more are dropped, and the fingers
/// lifted. Far above what arrives between two turns of a session loop.
const MAX_WAITING_EVENTS: usize = 256;
/// Number of the mouse button that touches: the first.
const FIRST_BUTTON: i32 = 1;

/// A window that shows the phone's video and takes touches and keys on it.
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
/// Satisfies: F-08, F-09, F-14, DS-11
pub struct GstDisplay {
    /// Decodes and shows.
    pipeline: gst::Pipeline,
    /// Where the stream enters.
    source: AppSrc,
    /// Window events from `GStreamer`'s threads.
    events: Receiver<PointerEvent>,
    /// Set when an event was dropped, which may have been a release.
    lost: Arc<AtomicBool>,
    /// The sinks, whose errors end the window.
    sinks: Vec<gst::Element>,
    /// The fingers that are down.
    tracker: TouchTracker,
    /// Touches made from events and not yet taken.
    touches: VecDeque<TouchSample>,
    /// Presses (`true`) and releases of named window keys.
    pressed: Receiver<(String, bool)>,
    /// Set when a press or release was dropped.
    keys_lost: Arc<AtomicBool>,
    /// The keys that are held.
    keys: KeyTracker,
    /// Key events made and not yet taken.
    samples: VecDeque<KeySample>,
    /// Why the pipeline failed, once it has.
    failure: Option<String>,
}

impl GstDisplay {
    /// Returns a running pipeline that shows video of `width` by `height`
    /// pixels in the video sink element named `sink`, such as `xvimagesink`.
    /// The window appears with the first picture. The stream is decoded in
    /// software by `avdec_h264`, named `decoder`; the sink is named `screen`.
    /// Allocates and starts `GStreamer` threads.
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
        Self::with_pipeline(
            &format!("avdec_h264 name=decoder ! videoconvert ! {sink} name=screen"),
            width,
            height,
        )
    }

    /// As [`new`](Self::new), with the decoder and the sink as `description`
    /// says, in the syntax of `gst-launch-1.0`, such as
    /// `v4l2h264dec ! videoconvert ! waylandsink`. It takes H.264 with start
    /// codes, one picture a buffer, and must end in a sink. Every sink in it,
    /// outside a `( )` group, is set to show pictures at once. Touches arrive only if a sink reports
    /// pointer or touch events.
    ///
    /// The description may name any element, so it must come from whoever runs
    /// the program, never from the phone.
    ///
    /// # Errors
    ///
    /// [`VideoError::Closed`] with the reason if `GStreamer` cannot start or
    /// the description cannot be used.
    ///
    /// Satisfies: F-08, F-09, Q-01, DS-11
    pub fn with_pipeline(description: &str, width: u16, height: u16) -> Result<Self, VideoError> {
        gst::init().map_err(closed)?;
        let (pipeline, source, sinks) = build_pipeline(description)?;
        let (sender, events) = sync_channel(MAX_WAITING_EVENTS);
        let lost = Arc::new(AtomicBool::new(false));
        let (key_sender, pressed) = sync_channel(MAX_WAITING_EVENTS);
        let keys_lost = Arc::new(AtomicBool::new(false));
        forward_events(
            &source,
            Events {
                pointers: sender,
                pointers_lost: Arc::clone(&lost),
                keys: key_sender,
                keys_lost: Arc::clone(&keys_lost),
            },
        )?;
        let display = Self {
            pipeline,
            source,
            events,
            lost,
            sinks,
            tracker: TouchTracker::new(width, height),
            touches: VecDeque::new(),
            pressed,
            keys_lost,
            keys: KeyTracker::default(),
            samples: VecDeque::new(),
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
    /// [`VideoError::Closed`] if the window ended or the pipeline does not
    /// start.
    ///
    /// Satisfies: F-08, DS-11
    fn restart(&mut self) -> Result<(), VideoError> {
        // A failed stream is what a restart is for.
        if let Err(error @ VideoError::Closed(_)) = self.check() {
            return Err(error);
        }
        // Not `Null`, in which a sink gives its window up.
        self.set_state(gst::State::Ready)?;
        self.set_state(gst::State::Playing)
    }

    /// Queues a copy of `data` for the decoder. The time is not used: each
    /// picture is shown when it is ready.
    ///
    /// # Errors
    ///
    /// [`VideoError::Full`] if more than 4 MiB already wait,
    /// [`VideoError::Stream`] if the stream failed and
    /// [`VideoError::Closed`] if the window ended.
    ///
    /// Satisfies: F-08, Q-02, DS-11
    fn push(&mut self, data: &[u8], _timestamp_us: Option<u64>) -> Result<(), VideoError> {
        self.check()?;
        if self.source.current_level_bytes() > MAX_WAITING_BYTES {
            return Err(VideoError::Full);
        }
        let buffer = gst::Buffer::from_mut_slice(data.to_vec());
        self.source
            .push_buffer(buffer)
            .map(drop)
            .map_err(|error| VideoError::Stream(error.to_string()))
    }

    /// Takes the errors that the pipeline reported. One of the sink, such as a
    /// closed window, stays; one of another element ends only the stream.
    ///
    /// # Errors
    ///
    /// [`VideoError::Closed`] for the first, [`VideoError::Stream`] for the
    /// second.
    ///
    /// Satisfies: F-07, F-08, DS-11
    fn check(&mut self) -> Result<(), VideoError> {
        let mut stream = None;
        while let Some(message) = self
            .pipeline
            .bus()
            .and_then(|bus| bus.pop_filtered(&[gst::MessageType::Error]))
        {
            let gst::MessageView::Error(error) = message.view() else {
                continue;
            };
            let reason = error.error().to_string();
            let of_sink = message.src().is_some_and(|source| {
                self.sinks.iter().any(|sink| {
                    source == sink.upcast_ref::<gst::Object>() || source.has_as_ancestor(sink)
                })
            });
            if of_sink {
                self.failure.get_or_insert(reason);
            } else {
                stream.get_or_insert(reason);
            }
        }
        if let Some(reason) = &self.failure {
            return Err(closed(reason));
        }
        stream.map_or(Ok(()), |reason| Err(VideoError::Stream(reason)))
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
        if self.lost.swap(false, Ordering::Relaxed) {
            self.touches
                .extend(self.tracker.handle(PointerEvent::Cancel));
        }
        self.touches.pop_front()
    }

    /// Drops the fingers, the events and the touches that wait.
    ///
    /// Satisfies: F-07, F-09, DS-11
    fn reset_touch(&mut self) {
        while self.events.try_recv().is_ok() {}
        self.lost.store(false, Ordering::Relaxed);
        self.tracker.handle(PointerEvent::Cancel);
        self.touches.clear();
    }
}

impl KeySource for GstDisplay {
    /// Returns the oldest key event that waits, or `None`.
    ///
    /// Satisfies: F-14, DS-11
    fn poll_key(&mut self) -> Option<KeySample> {
        let now = Instant::now();
        while let Ok((name, down)) = self.pressed.try_recv() {
            self.samples.extend(self.keys.handle(&name, down, now));
        }
        // After the queue, so that the press of a repeat is seen first.
        self.samples.extend(self.keys.due(now));
        if self.keys_lost.swap(false, Ordering::Relaxed) {
            self.samples.extend(self.keys.release_all());
        }
        self.samples.pop_front()
    }

    /// Drops the held keys and the events that wait.
    ///
    /// Satisfies: F-07, F-14, DS-11
    fn reset_keys(&mut self) {
        while self.pressed.try_recv().is_ok() {}
        self.keys_lost.store(false, Ordering::Relaxed);
        self.keys = KeyTracker::default();
        self.samples.clear();
    }
}

impl Drop for GstDisplay {
    /// Stops the pipeline and closes its window.
    fn drop(&mut self) {
        // Nothing can act on a failure here.
        let _ = self.set_state(gst::State::Null);
    }
}

/// Returns a stopped pipeline that feeds the video part `description`, where
/// the stream enters it, and the sinks of that part.
///
/// # Errors
///
/// [`VideoError::Closed`] if it cannot be built.
fn build_pipeline(
    description: &str,
) -> Result<(gst::Pipeline, AppSrc, Vec<gst::Element>), VideoError> {
    // `alignment=au`: each piece of the stream is a whole picture, so it is
    // shown without waiting for the next one. One phone sends one picture per
    // message (TC-922). `new` decodes in software: a hardware decoder,
    // such as `vah264dec` 1.24, holds each picture until the next arrives.
    let pipeline = gst::parse::launch(
        "appsrc name=source is-live=true format=time do-timestamp=true \
         caps=video/x-h264,stream-format=byte-stream,alignment=au \
         ! h264parse name=parser",
    )
    .map_err(closed)?
    .downcast::<gst::Pipeline>()
    .map_err(|_| closed("not a pipeline"))?;
    // Found before the caller's elements, which may have these names, are in.
    let source = pipeline
        .by_name("source")
        .and_then(|element| element.downcast::<AppSrc>().ok())
        .ok_or_else(|| closed("the source is missing"))?;
    let parser = pipeline
        .by_name("parser")
        .ok_or_else(|| closed("the parser is missing"))?;
    let shows = part(description, Ends::Sink).map_err(closed)?;
    pipeline.add(&shows).map_err(closed)?;
    parser
        .link(&shows)
        .map_err(|error| closed(failure(description, error)))?;
    let sinks: Vec<gst::Element> = shows.iterate_sinks().into_iter().flatten().collect();
    // Show each picture at once: a late one is worse than an uneven pace.
    for sink in sinks.iter().filter(|sink| sink.has_property("sync")) {
        sink.set_property("sync", false);
    }
    Ok((pipeline, source, sinks))
}

/// Returns the error of an output that cannot go on because of `reason`.
fn closed(reason: impl fmt::Display) -> VideoError {
    VideoError::Closed(reason.to_string())
}

/// Where the window events go. Each queue has a flag that is set when one of
/// its events was dropped because it was full.
struct Events {
    /// Pointer events.
    pointers: SyncSender<PointerEvent>,
    /// Set for a dropped pointer event.
    pointers_lost: Arc<AtomicBool>,
    /// Presses (`true`) and releases of named keys.
    keys: SyncSender<(String, bool)>,
    /// Set for a dropped key event.
    keys_lost: Arc<AtomicBool>,
}

impl Events {
    /// Queues what `event` says about a pointer or a key, without waiting:
    /// `GStreamer`'s thread must not be held up.
    fn send(&self, event: &NavigationEvent) {
        if let Some(pointer) = pointer_event(event)
            && self.pointers.try_send(pointer).is_err()
        {
            self.pointers_lost.store(true, Ordering::Relaxed);
        }
        let key = match event {
            NavigationEvent::KeyPress { key, .. } => (key, true),
            NavigationEvent::KeyRelease { key, .. } => (key, false),
            _ => return,
        };
        if self.keys.try_send((key.0.clone(), key.1)).is_err() {
            self.keys_lost.store(true, Ordering::Relaxed);
        }
    }
}

/// Sends the pointer and key events that travel up to `source` to `events`.
///
/// # Errors
///
/// [`VideoError::Closed`] if `source` cannot be watched.
fn forward_events(source: &AppSrc, events: Events) -> Result<(), VideoError> {
    let pad = source
        .static_pad("src")
        .ok_or_else(|| closed("the source has no output"))?;
    pad.add_probe(gst::PadProbeType::EVENT_UPSTREAM, move |_, info| {
        let event = info
            .event()
            .and_then(|event| NavigationEvent::parse(event).ok());
        if let Some(event) = event {
            events.send(&event);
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
