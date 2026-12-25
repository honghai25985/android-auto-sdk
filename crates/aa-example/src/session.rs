//! The `run` command: projection sessions with a phone, over USB or TCP.
//!
//! Responsibilities: loading the credentials, connecting, showing the video,
//! playing the audio, sending recorded sound, touches and keys, printing what happens and stopping on a line of input or a
//! closed window.
//!
//! Does not own: the session and reconnection (see `aa-runtime`), TLS, the
//! transports or the window (see `aa-adapter-gstreamer`).
//!
//! Dependencies: `aa-runtime`, `aa-core`, `aa-tls`, `aa-platform`,
//! `aa-adapter-tcp`, `aa-adapter-usb`, and `aa-adapter-gstreamer` with the
//! `gstreamer` feature.
//!
//! Constraints: prints no key text, message bytes or phone identity. Without a
//! window the phone is offered no service.

use std::fs;
use std::io;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use aa_adapter_gstreamer::WINDOW_KEYS;
use aa_adapter_usb::{AccessoryIdentity, NusbBus, UsbId, open_accessory, recover_accessory};
use aa_core::{
    AudioStream, Engine, Event, FrameRate, HeadUnit, Limits, Resolution, Service, TlsError,
    VideoConfig,
};
#[cfg(feature = "gstreamer")]
use aa_platform::{AudioError, AudioOutput};
use aa_platform::{
    AudioInput, KeySample, KeySource, TouchSource, Transport, VideoError, VideoOutput,
};
use aa_runtime::{Attempt, Host, Options, Report, run};
use aa_tls::TlsClient;

#[cfg(feature = "gstreamer")]
use crate::sound::Outputs;
use crate::sound::Sound;

/// Longest wait for a TCP connection. Project default.
const TCP_TIMEOUT: Duration = Duration::from_secs(5);
/// Longest wait for the phone to come back in accessory mode. Project default,
/// not measured.
pub(crate) const USB_TIMEOUT: Duration = Duration::from_secs(10);
/// Channel of the sensor service. The numbers are this application's choice.
const SENSOR_CHANNEL: u8 = 1;
/// Channel of the video service.
const VIDEO_CHANNEL: u8 = 2;
/// Channel of the touch service.
const TOUCH_CHANNEL: u8 = 3;
/// Channel of the media audio output.
const MEDIA_CHANNEL: u8 = 4;
/// Channel of the speech audio output.
const SPEECH_CHANNEL: u8 = 5;
/// Channel of the system audio output.
const SYSTEM_CHANNEL: u8 = 6;
/// Channel of the microphone.
const MICROPHONE_CHANNEL: u8 = 7;
/// Size of the video and of the touchscreen: the smallest the phone offers, so
/// that software decoding keeps up.
const RESOLUTION: Resolution = Resolution::R800x480;
/// Pixel density given to the phone, in dots per inch. Source: openauto's
/// default in `src/autoapp/Configuration/Configuration.cpp` at `aa90412`.
/// Unverified.
const DENSITY_DPI: u16 = 140;
/// Sessions in a row that the window may fail to keep up with before the
/// program stops, because another one would end the same way. Project default,
/// not measured.
const MAX_SESSIONS_BEHIND: u8 = 3;
/// Video that the window takes for this long without a failure has kept up, so
/// the sessions before it are not counted. Project default, not measured.
const KEPT_UP: Duration = Duration::from_secs(60);
/// Most recorded pieces sent in one turn of the session, so that a microphone
/// that always has more cannot hold it up. Far above what arrives between two
/// turns. Project default.
const MAX_RECORDED_A_TURN: u32 = 100;

/// A window: where the video goes and touches and keys come from.
pub(crate) trait Screen: VideoOutput + TouchSource + KeySource {}

impl<T: VideoOutput + TouchSource + KeySource> Screen for T {}

/// Where the phone is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Link {
    /// The USB ID of the phone before it enters accessory mode.
    Usb(UsbId),
    /// The address that the phone, or a stand-in for it, listens on.
    Tcp(SocketAddr),
}

/// What `run` was asked to do.
#[derive(Debug, PartialEq)]
pub(crate) struct Settings {
    /// File with the certificate chain, PEM.
    pub certificate: PathBuf,
    /// File with its private key, PEM.
    pub key: PathBuf,
    /// Where the phone is.
    pub link: Link,
    /// What shows, plays and records.
    pub pipelines: Pipelines,
}

/// What the command line says about showing, playing and recording. Each is
/// `None` for the default.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Pipelines {
    /// Video sink element, behind the software decoder.
    pub sink: Option<String>,
    /// Decoder and sink of the video, instead of `sink`.
    pub video: Option<String>,
    /// Where each audio stream is played.
    pub audio_out: Option<String>,
    /// What records the microphone.
    pub audio_in: Option<String>,
}

/// The application as the runner sees it.
struct App {
    /// TLS with the credentials.
    tls: TlsClient,
    /// Where the phone is.
    link: Link,
    /// The window, if the application was built to have one.
    screen: Option<Box<dyn Screen>>,
    /// The speakers, if the application was built to have them and they work.
    sound: Option<Sound>,
    /// The microphone, if the application was built to have one.
    microphone: Option<Box<dyn AudioInput>>,
    /// Ends the program when true.
    stop: Arc<AtomicBool>,
    /// Whether the window lost the stream, so that the session has to end.
    behind: bool,
    /// Sessions in a row that ended that way.
    sessions_behind: u8,
    /// When the video of the current session started, if it has.
    video_since: Option<Instant>,
    /// Why the window ended.
    failure: Option<String>,
}

impl App {
    /// Returns the application before its first session.
    fn new(tls: TlsClient, link: Link, screen: Option<Box<dyn Screen>>) -> Self {
        Self {
            tls,
            link,
            screen,
            sound: None,
            microphone: None,
            stop: Arc::new(AtomicBool::new(false)),
            behind: false,
            sessions_behind: 0,
            video_since: None,
            failure: None,
        }
    }

    /// Passes the video of `event` to the window, and notes when a stream
    /// started.
    fn show(&mut self, event: &Event) {
        let Some(screen) = &mut self.screen else {
            return;
        };
        let shown = match event {
            // A new stream starts with its own configuration.
            Event::VideoStarted { .. } => {
                self.video_since = Some(Instant::now());
                screen.restart()
            }
            Event::VideoData {
                data, timestamp_us, ..
            } if !self.behind => screen.push(data, *timestamp_us),
            _ => Ok(()),
        };
        match shown {
            Ok(()) => {}
            Err(error) => self.fail(&error),
        }
    }

    /// Starts and stops the microphone as `event` says. It is never left
    /// recording without a session.
    fn record(&mut self, event: &Event) {
        match event {
            Event::MicrophoneOpened { .. } => {
                if let Some(microphone) = &mut self.microphone
                    && let Err(error) = microphone.start()
                {
                    eprintln!("no microphone: {error}");
                }
            }
            Event::MicrophoneClosed { .. } | Event::Closed(_) => self.stop_recording(),
            _ => {}
        }
    }

    /// Stops the microphone.
    fn stop_recording(&mut self) {
        if let Some(microphone) = &mut self.microphone {
            microphone.stop();
        }
    }

    /// Sends what the microphone recorded, at most [`MAX_RECORDED_A_TURN`]
    /// pieces.
    fn send_recorded(&mut self, engine: &mut Engine, now: Instant) {
        let Some(microphone) = &mut self.microphone else {
            return;
        };
        for _ in 0..MAX_RECORDED_A_TURN {
            match microphone.poll() {
                // Sound for a session that is ending has nowhere to go.
                Ok(Some(samples)) => {
                    // shortcut(#51): the time is when the sound is sent, not when it was
                    // recorded.
                    let _ = engine.send_microphone(&samples, now);
                }
                Ok(None) => return,
                // shortcut(#50): the phone is not told that recording failed.
                Err(error) => {
                    eprintln!("no microphone: {error}");
                    return microphone.stop();
                }
            }
        }
    }

    /// Passes `event` to the speakers.
    fn play(&mut self, event: &Event) {
        if let Some(sound) = &mut self.sound {
            sound.handle(event);
        }
    }

    /// Ends the session if only the stream failed, so that the next one starts
    /// a new stream, and the program if the window ended or has failed in
    /// [`MAX_SESSIONS_BEHIND`] sessions in a row.
    fn fail(&mut self, error: &VideoError) {
        if !matches!(error, VideoError::Full | VideoError::Stream(_)) {
            self.end(error.to_string());
            return;
        }
        if self.behind {
            return;
        }
        self.behind = true;
        self.sessions_behind = self.sessions_behind.saturating_add(1);
        if self.sessions_behind < MAX_SESSIONS_BEHIND {
            eprintln!("{error}; starting a new session");
        } else {
            self.end(format!(
                "{error}, in {MAX_SESSIONS_BEHIND} sessions in a row; this machine may be \
                 too slow for the video, or the stream is damaged"
            ));
        }
    }

    /// Stops the program because of `reason`, keeping the first one.
    fn end(&mut self, reason: String) {
        self.failure.get_or_insert(reason);
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Acts on a failure that the window reports by itself.
    fn check_window(&mut self) {
        let checked = self.screen.as_mut().map(|screen| screen.check());
        if let Some(Err(error)) = checked {
            self.fail(&error);
        }
    }
}

impl Host for App {
    type Error = String;

    /// Connects over TCP, or switches the phone to accessory mode and opens
    /// it, resetting it first at the start and after a session that failed or that
    /// the application ended. A reset that fails is printed,
    /// and the phone is opened all the same.
    ///
    /// # Errors
    ///
    /// The adapter's reason, as text.
    fn connect(&mut self, attempt: Attempt) -> Result<Transport, String> {
        match self.link {
            Link::Tcp(address) => {
                aa_adapter_tcp::connect(address, TCP_TIMEOUT).map_err(|e| e.to_string())
            }
            Link::Usb(phone) => {
                if attempt == Attempt::Recover
                    && let Err(error) = recover_accessory(&NusbBus, USB_TIMEOUT)
                {
                    eprintln!("cannot reset the phone: {error}");
                }
                open_accessory(&NusbBus, phone, &AccessoryIdentity::default(), USB_TIMEOUT)
                    .map_err(|e| e.to_string())
            }
        }
    }

    /// Returns an engine with a new TLS connection, which offers video, touch,
    /// sensors, audio and a microphone if there is a window and no service
    /// otherwise. A recording microphone is stopped.
    /// The sound outputs are opened again.
    ///
    /// # Errors
    ///
    /// As [`TlsClient::connect`].
    fn engine(&mut self, now: Instant) -> Result<Engine, TlsError> {
        let tls = self.tls.connect()?;
        let mut head_unit = HeadUnit::default();
        if self.screen.is_some() {
            let video = VideoConfig::new(RESOLUTION, FrameRate::Fps30, DENSITY_DPI);
            let (width, height) = RESOLUTION.size();
            head_unit.services = vec![
                Service::sensors(SENSOR_CHANNEL),
                Service::video(VIDEO_CHANNEL, video),
                Service::touch(TOUCH_CHANNEL, width, height).with_keys(WINDOW_KEYS),
                Service::audio(MEDIA_CHANNEL, AudioStream::Media),
                Service::audio(SPEECH_CHANNEL, AudioStream::Speech),
                Service::audio(SYSTEM_CHANNEL, AudioStream::System),
                Service::microphone(MICROPHONE_CHANNEL),
            ];
        }
        self.behind = false;
        self.video_since = None;
        if let Some(screen) = &mut self.screen {
            screen.reset_touch();
            screen.reset_keys();
        }
        if let Some(sound) = &mut self.sound {
            sound.reset();
        }
        // A lost link ends a session without an event.
        self.stop_recording();
        Ok(Engine::new(Limits::default(), head_unit, tls, now))
    }

    /// Sends the touches on the window, ends a session whose video the window
    /// could not take, stops the program if the window has ended, and starts
    /// the failed-session count again after [`KEPT_UP`] of video. It also sends
    /// what the microphone recorded.
    fn drive(&mut self, engine: &mut Engine, now: Instant) {
        if self.behind {
            engine.shutdown(now);
        }
        self.check_window();
        self.send_recorded(engine, now);
        let kept_up = |since| now.saturating_duration_since(since) >= KEPT_UP;
        if !self.behind && self.video_since.is_some_and(kept_up) {
            self.sessions_behind = 0;
        }
        let Some(screen) = &mut self.screen else {
            return;
        };
        while let Some(touch) = screen.poll_touch() {
            // A touch before the phone listens or after the session is lost
            // has nowhere to go.
            let _ = engine.send_touch(touch.action, touch.action_index, &touch.pointers, now);
        }
        while let Some(sample) = screen.poll_key() {
            // As for touches.
            let _ = match sample {
                KeySample::Key { key, down } => engine.send_key(key, down, now),
                KeySample::Rotary(steps) => engine.send_rotary(steps, now),
                _ => Ok(()),
            };
        }
    }

    /// Prints events to standard output and failures to standard error, shows
    /// or restarts the video of an event, plays its audio, and between sessions stops the
    /// program if the window has ended. It also starts and stops the
    /// microphone.
    fn report(&mut self, report: Report<'_>) {
        // `drive` does not run between sessions.
        if matches!(report, Report::Waiting(_)) {
            self.check_window();
        }
        match report {
            // Video and audio arrive many times a second, so they are not
            // printed.
            Report::Event(event @ Event::VideoData { .. }) => self.show(event),
            Report::Event(event @ Event::AudioData { .. }) => self.play(event),
            // `Event` prints no message bytes.
            Report::Event(event) => {
                println!("{event:?}");
                self.show(event);
                self.play(event);
                self.record(event);
            }
            Report::ConnectFailed(reason) => eprintln!("cannot connect: {reason}"),
            Report::LinkLost(error) => {
                self.stop_recording();
                eprintln!("link lost: {error}");
            }
            Report::Waiting(pause) => println!("connecting again in {pause:?}"),
            _ => {}
        }
    }
}

/// Runs sessions until a line arrives on standard input or the window closes.
/// Without either, such as on a closed input, the process has to be killed.
///
/// # Errors
///
/// A message for the user if a credential file cannot be read or used or the
/// window cannot open, before any connection, or if the runner gives up or the
/// window ends.
///
/// Satisfies: F-05, F-07
pub(crate) fn run_command(settings: &Settings) -> Result<(), String> {
    let certificate = read(&settings.certificate)?;
    let key = read(&settings.key)?;
    let tls = TlsClient::new(&certificate, &key).map_err(|error| error.to_string())?;
    let screen = open_screen(&settings.pipelines)?;
    let mut app = App::new(tls, settings.link, screen);
    if app.screen.is_some() {
        app.sound = open_sound(settings.pipelines.audio_out.as_deref());
        app.microphone = open_microphone(settings.pipelines.audio_in.as_deref());
    }
    let stop = Arc::clone(&app.stop);
    stop_on_input(Arc::clone(&stop));
    println!("press Enter to stop");
    run(&mut app, Options::default(), &stop).map_err(|error| error.to_string())?;
    app.failure.map_or(Ok(()), Err)
}

/// Opens a window: with the video pipeline of `pipelines`, or else in its video
/// sink, `xvimagesink` if none is named.
///
/// # Errors
///
/// A message for the user if `GStreamer` cannot open it.
#[cfg(feature = "gstreamer")]
fn open_screen(pipelines: &Pipelines) -> Result<Option<Box<dyn Screen>>, String> {
    use aa_adapter_gstreamer::GstDisplay;

    let (width, height) = RESOLUTION.size();
    let sink = pipelines.sink.as_deref().unwrap_or("xvimagesink");
    let display = match &pipelines.video {
        Some(video) => GstDisplay::with_pipeline(video, width, height),
        None => GstDisplay::new(sink, width, height),
    };
    let display = display.map_err(|error| error.to_string())?;
    Ok(Some(Box::new(display)))
}

/// Returns no window: this build cannot open one.
///
/// # Errors
///
/// A message for the user if `pipelines` names any.
#[cfg(not(feature = "gstreamer"))]
fn open_screen(pipelines: &Pipelines) -> Result<Option<Box<dyn Screen>>, String> {
    if *pipelines == Pipelines::default() {
        return Ok(None);
    }
    Err("this build has no window or sound; build with --features gstreamer".to_owned())
}

/// Opens the speakers that `pipeline` describes, `autoaudiosink` if none, or
/// says why there is no sound and returns `None`.
#[cfg(feature = "gstreamer")]
fn open_sound(pipeline: Option<&str>) -> Option<Sound> {
    let pipeline = pipeline.unwrap_or("autoaudiosink").to_owned();
    let open = move |stream: AudioStream| {
        aa_adapter_gstreamer::GstAudioOutput::new(
            &pipeline,
            stream.sample_rate_hz(),
            stream.channels(),
        )
        .map(|output| Box::new(output) as Box<dyn AudioOutput>)
    };
    let outputs = move || -> Result<Outputs, AudioError> {
        Ok([
            open(AudioStream::Media)?,
            open(AudioStream::Speech)?,
            open(AudioStream::System)?,
        ])
    };
    Sound::new(outputs)
        .map_err(|error| eprintln!("no sound: {error}"))
        .ok()
}

/// Returns the microphone that `pipeline` describes, `autoaudiosrc` if none,
/// which is not opened yet, or says why there is none.
#[cfg(feature = "gstreamer")]
fn open_microphone(pipeline: Option<&str>) -> Option<Box<dyn AudioInput>> {
    aa_adapter_gstreamer::GstAudioInput::new(pipeline.unwrap_or("autoaudiosrc"))
        .map(|input| Box::new(input) as Box<dyn AudioInput>)
        .map_err(|error| eprintln!("no microphone: {error}"))
        .ok()
}

/// Returns no microphone: this build has no window either.
#[cfg(not(feature = "gstreamer"))]
fn open_microphone(_pipeline: Option<&str>) -> Option<Box<dyn AudioInput>> {
    None
}

/// Returns no speakers: this build has no window either.
#[cfg(not(feature = "gstreamer"))]
fn open_sound(_pipeline: Option<&str>) -> Option<Sound> {
    None
}

/// Returns the content of `path`.
///
/// # Errors
///
/// A message that names the file and why it cannot be read.
fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|error| format!("cannot read {}: {error}", path.display()))
}

/// Sets `stop` once a line arrives on standard input. The thread ends with the
/// process.
fn stop_on_input(stop: Arc<AtomicBool>) {
    thread::spawn(move || {
        let mut line = String::new();
        if matches!(io::stdin().read_line(&mut line), Ok(read) if read > 0) {
            stop.store(true, Ordering::Relaxed);
        }
    });
}

#[cfg(test)]
mod tests {
    //! Tests of the application against the fake phone, with a stand-in for
    //! the window; no device, network or display.

    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::rc::Rc;

    use aa_core::{CloseReason, Event, Key, TouchAction, TouchPointer};
    use aa_fake_phone::{FakePhone, Script};
    use aa_platform::{AudioError, TouchSample, TransportError};
    use rcgen::generate_simple_self_signed;

    use super::*;

    /// What the stand-in window saw and will give.
    #[derive(Default)]
    struct Window {
        /// Video pushed to it.
        shown: Vec<Vec<u8>>,
        /// Times it was restarted.
        restarts: u32,
        /// Touches that wait.
        touches: VecDeque<TouchSample>,
        /// What the next push returns.
        refuse: Option<VideoError>,
        /// What checking returns.
        broken: Option<VideoError>,
        /// Times the touches were reset.
        resets: u32,
        /// Key events that wait.
        keys: VecDeque<KeySample>,
    }

    /// A stand-in for the window that the test can still read.
    struct FakeScreen(Rc<RefCell<Window>>);

    impl VideoOutput for FakeScreen {
        /// Counts the restart.
        ///
        /// # Errors
        ///
        /// None.
        fn restart(&mut self) -> Result<(), VideoError> {
            self.0.borrow_mut().restarts += 1;
            Ok(())
        }

        /// Keeps `data`, unless told to refuse.
        ///
        /// # Errors
        ///
        /// The error the test set.
        fn push(&mut self, data: &[u8], _: Option<u64>) -> Result<(), VideoError> {
            let mut window = self.0.borrow_mut();
            if let Some(error) = window.refuse.clone() {
                return Err(error);
            }
            window.shown.push(data.to_vec());
            Ok(())
        }

        /// Returns the failure the test set.
        ///
        /// # Errors
        ///
        /// That failure.
        fn check(&mut self) -> Result<(), VideoError> {
            self.0.borrow().broken.clone().map_or(Ok(()), Err)
        }
    }

    impl TouchSource for FakeScreen {
        /// Returns the next waiting touch.
        fn poll_touch(&mut self) -> Option<TouchSample> {
            self.0.borrow_mut().touches.pop_front()
        }

        /// Drops the waiting touches and counts.
        fn reset_touch(&mut self) {
            let mut window = self.0.borrow_mut();
            window.touches.clear();
            window.resets += 1;
        }
    }

    impl KeySource for FakeScreen {
        /// Returns the next waiting key event.
        fn poll_key(&mut self) -> Option<KeySample> {
            self.0.borrow_mut().keys.pop_front()
        }

        /// Drops the waiting key events.
        fn reset_keys(&mut self) {
            self.0.borrow_mut().keys.clear();
        }
    }

    /// Returns an application with a stand-in window, its engine, and a phone
    /// that accepts its certificate, with the video and touch channels open.
    fn running() -> (App, Engine, FakePhone, Rc<RefCell<Window>>) {
        let own = generate_simple_self_signed(vec!["head unit".to_owned()]).expect("generate");
        let tls = TlsClient::new(
            own.cert.pem().as_bytes(),
            own.signing_key.serialize_pem().as_bytes(),
        )
        .expect("credentials");
        let window = Rc::new(RefCell::new(Window::default()));
        let mut app = App::new(
            tls,
            Link::Tcp(([127, 0, 0, 1], 9).into()),
            Some(Box::new(FakeScreen(Rc::clone(&window)))),
        );
        let mut engine = app.engine(Instant::now()).expect("engine");
        let mut phone = FakePhone::new(own.cert.der().to_vec(), Script::Normal).expect("phone");
        pump(&mut app, &mut engine, &mut phone);
        for channel in [VIDEO_CHANNEL, TOUCH_CHANNEL] {
            phone.open_channel(channel).expect("open");
        }
        pump(&mut app, &mut engine, &mut phone);
        phone.received();
        (app, engine, phone, window)
    }

    /// Does what the runner does until both sides are quiet, and returns the
    /// events.
    fn pump(app: &mut App, engine: &mut Engine, phone: &mut FakePhone) -> Vec<Event> {
        let mut events = Vec::new();
        let mut moved = true;
        while moved {
            moved = false;
            app.drive(engine, Instant::now());
            while let Some(event) = engine.poll_event() {
                app.report(Report::Event(&event));
                events.push(event);
            }
            while let Some(frame) = engine.poll_transmit() {
                moved = true;
                phone.receive(&frame).expect("the phone accepts the frame");
            }
            while let Some(frame) = phone.poll_transmit() {
                moved = true;
                engine.receive(&frame, Instant::now());
            }
        }
        events
    }

    /// Video of the phone reaches the window, and a touch on it reaches the
    /// phone.
    ///
    /// Test case: TC-210
    /// Verifies: F-08, F-09
    #[test]
    fn video_is_shown_and_touch_is_sent() {
        let (mut app, mut engine, mut phone, window) = running();
        phone
            .send(VIDEO_CHANNEL, 0x8001, &[0x08, 0x01, 0x10, 0x00])
            .expect("start");
        phone.send(VIDEO_CHANNEL, 1, b"sps").expect("data");
        pump(&mut app, &mut engine, &mut phone);
        assert_eq!(window.borrow().shown, [b"sps".to_vec()]);
        assert_eq!(window.borrow().restarts, 1);
        let tap = TouchSample::new(TouchAction::Down, 0, vec![TouchPointer::new(0, 1, 2)]);
        window.borrow_mut().touches.push_back(tap);
        pump(&mut app, &mut engine, &mut phone);
        assert!(matches!(
            phone.received().as_slice(),
            [(TOUCH_CHANNEL, 0x8001, _)]
        ));
    }

    /// A key and a turn of the knob of the window reach the phone.
    ///
    /// Test case: TC-277
    /// Verifies: F-14
    #[test]
    fn keys_reach_the_phone() {
        let (mut app, mut engine, mut phone, window) = running();
        window.borrow_mut().keys.extend([
            KeySample::Key {
                key: Key::Home,
                down: true,
            },
            KeySample::Rotary(1),
        ]);
        pump(&mut app, &mut engine, &mut phone);
        assert!(matches!(
            phone.received().as_slice(),
            [(TOUCH_CHANNEL, 0x8001, _), (TOUCH_CHANNEL, 0x8001, _)]
        ));
    }

    /// A window that falls behind ends the session, so that the phone starts
    /// the stream again; a closed window stops the program with the reason.
    ///
    /// Test case: TC-211
    /// Verifies: F-07, Q-02
    #[test]
    fn a_failing_window_ends_the_session_or_the_program() {
        for (error, stops) in [
            (VideoError::Full, false),
            (VideoError::Stream("bad data".to_owned()), false),
            (VideoError::Closed("gone".to_owned()), true),
        ] {
            let (mut app, mut engine, mut phone, window) = running();
            window.borrow_mut().refuse = Some(error);
            phone
                .send(VIDEO_CHANNEL, 0x8001, &[0x08, 0x01, 0x10, 0x00])
                .expect("start");
            phone.send(VIDEO_CHANNEL, 1, b"sps").expect("data");
            let mut events = pump(&mut app, &mut engine, &mut phone);
            // The runner's next turn, in which the application acts.
            events.extend(pump(&mut app, &mut engine, &mut phone));
            assert_eq!(app.stop.load(Ordering::Relaxed), stops);
            assert_eq!(app.failure.is_some(), stops);
            if !stops {
                assert_eq!(
                    events.last(),
                    Some(&Event::Closed(CloseReason::LocalShutdown))
                );
            }
        }
    }

    /// A window that is closed while no video arrives stops the program, also
    /// between sessions, with the first reason.
    ///
    /// Test case: TC-212
    /// Verifies: F-07
    #[test]
    fn a_closed_window_is_noticed_without_video() {
        let closed = VideoError::Closed("first".to_owned());
        for between_sessions in [false, true] {
            let (mut app, mut engine, mut phone, window) = running();
            window.borrow_mut().broken = Some(closed.clone());
            if between_sessions {
                app.report(Report::Waiting(Duration::ZERO));
            } else {
                pump(&mut app, &mut engine, &mut phone);
            }
            window.borrow_mut().broken = Some(VideoError::Closed("later".to_owned()));
            app.report(Report::Waiting(Duration::ZERO));
            assert!(app.stop.load(Ordering::Relaxed));
            assert_eq!(app.failure, Some(closed.to_string()));
        }
    }

    /// A window that falls behind in session after session stops the program,
    /// also with a session without video in between.
    ///
    /// Test case: TC-237
    /// Verifies: F-07, Q-02
    #[test]
    fn a_window_that_keeps_falling_behind_stops_the_program() {
        let (mut app, _, _, _) = running();
        for _ in 1..MAX_SESSIONS_BEHIND {
            app.engine(Instant::now()).expect("engine");
            app.fail(&VideoError::Full);
            // Reported again before the session has ended.
            app.fail(&VideoError::Full);
            // A session that shows no video.
            let mut engine = app.engine(Instant::now()).expect("engine");
            app.drive(&mut engine, Instant::now() + KEPT_UP);
        }
        assert!(!app.stop.load(Ordering::Relaxed));
        app.engine(Instant::now()).expect("engine");
        app.fail(&VideoError::Full);
        assert!(app.stop.load(Ordering::Relaxed));
        let failure = app.failure.expect("a reason");
        assert!(failure.contains("sessions in a row"), "{failure}");
    }

    /// A window that showed video for a while before falling behind starts the
    /// count again.
    ///
    /// Test case: TC-238
    /// Verifies: F-07
    #[test]
    fn a_window_that_falls_behind_now_and_then_is_kept() {
        let (mut app, _, _, _) = running();
        for _ in 0..=MAX_SESSIONS_BEHIND {
            let mut engine = app.engine(Instant::now()).expect("engine");
            app.report(Report::Event(&Event::VideoStarted {
                channel: VIDEO_CHANNEL,
            }));
            app.drive(&mut engine, Instant::now() + KEPT_UP);
            app.fail(&VideoError::Full);
        }
        assert!(!app.stop.load(Ordering::Relaxed));
    }

    /// A stand-in microphone that shows whether it records, and then has one
    /// piece of sound.
    struct FakeMicrophone {
        /// Whether it records.
        recording: Rc<RefCell<bool>>,
        /// Whether the piece of this recording was taken.
        given: bool,
    }

    impl AudioInput for FakeMicrophone {
        /// Records.
        ///
        /// # Errors
        ///
        /// None.
        fn start(&mut self) -> Result<(), AudioError> {
            *self.recording.borrow_mut() = true;
            self.given = false;
            Ok(())
        }

        /// Stops.
        fn stop(&mut self) {
            *self.recording.borrow_mut() = false;
        }

        /// Returns the piece of sound once while recording.
        ///
        /// # Errors
        ///
        /// None.
        fn poll(&mut self) -> Result<Option<Vec<u8>>, AudioError> {
            let give = *self.recording.borrow() && !self.given;
            self.given |= give;
            Ok(give.then(|| b"pcm".to_vec()))
        }
    }

    /// The microphone records only while the phone has it open, its sound
    /// reaches the phone, and a lost link stops it.
    ///
    /// Test case: TC-252
    /// Verifies: F-12
    #[test]
    fn the_microphone_records_only_while_open() {
        let (mut app, mut engine, mut phone, _) = running();
        let recording = Rc::new(RefCell::new(false));
        app.microphone = Some(Box::new(FakeMicrophone {
            recording: Rc::clone(&recording),
            given: false,
        }));
        phone.open_channel(MICROPHONE_CHANNEL).expect("open");
        pump(&mut app, &mut engine, &mut phone);
        phone.received();
        let request = |phone: &mut FakePhone, open| {
            phone
                .send(MICROPHONE_CHANNEL, 0x8005, &[0x08, open])
                .expect("request");
        };
        request(&mut phone, 1);
        pump(&mut app, &mut engine, &mut phone);
        assert!(*recording.borrow());
        // The runner's next turn, in which the sound is sent.
        pump(&mut app, &mut engine, &mut phone);
        let received = phone.received();
        assert!(
            received.iter().any(|(channel, id, body)| {
                (*channel, *id) == (MICROPHONE_CHANNEL, 0) && body.ends_with(b"pcm")
            }),
            "{received:?}"
        );
        request(&mut phone, 0);
        pump(&mut app, &mut engine, &mut phone);
        assert!(!*recording.borrow());
        request(&mut phone, 1);
        pump(&mut app, &mut engine, &mut phone);
        app.report(Report::LinkLost(&TransportError::Closed));
        assert!(!*recording.borrow());
    }

    /// A microphone that always has more does not hold up the session.
    ///
    /// Test case: TC-262
    /// Verifies: F-12, Q-02
    #[test]
    fn an_endless_microphone_does_not_hold_the_session() {
        /// A stand-in microphone that always has another piece.
        struct Endless(Rc<RefCell<u32>>);
        impl AudioInput for Endless {
            /// Records.
            ///
            /// # Errors
            ///
            /// None.
            fn start(&mut self) -> Result<(), AudioError> {
                Ok(())
            }

            /// Stops.
            fn stop(&mut self) {}

            /// Returns sound, and fails after far more pieces than one turn
            /// may take.
            ///
            /// # Errors
            ///
            /// After 10,000 pieces.
            fn poll(&mut self) -> Result<Option<Vec<u8>>, AudioError> {
                *self.0.borrow_mut() += 1;
                if *self.0.borrow() > 10_000 {
                    return Err(AudioError("never ended".to_owned()));
                }
                Ok(Some(b"pcm".to_vec()))
            }
        }
        let (mut app, mut engine, ..) = running();
        let polls = Rc::new(RefCell::new(0));
        app.microphone = Some(Box::new(Endless(Rc::clone(&polls))));
        app.drive(&mut engine, Instant::now());
        assert_eq!(*polls.borrow(), MAX_RECORDED_A_TURN);
    }

    /// Each session starts with no finger down.
    ///
    /// Test case: TC-213
    /// Verifies: F-07, F-09
    #[test]
    fn a_new_session_resets_the_touches() {
        let (mut app, _, _, window) = running();
        assert_eq!(window.borrow().resets, 1);
        app.engine(Instant::now()).expect("engine");
        assert_eq!(window.borrow().resets, 2);
    }
}
