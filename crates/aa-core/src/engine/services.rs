//! The dispatch to the services that the engine runs, their descriptors and
//! the video service.
//!
//! Responsibilities: the descriptors of all services, the video channel, and
//! ending what a service was doing when its channel closes.
//!
//! Does not own: opening channels, encryption or the session (see the engine),
//! input and sensors (see `controls`), audio (see `audio`), or decoding the
//! media.
//!
//! Dependencies: the engine, its `controls` and `audio` submodules, the message bodies and
//! the service settings.
//!
//! Constraints: no I/O. Bodies come from the phone and are untrusted.
//!
//! Protocol sources, unverified with a real phone: LIVI at `85a9bd2`
//! (`native/crates/livi-aa-proto/proto/media.proto` and `video.proto`, and the
//! order of messages in `livi-aa-stack`) and openauto's `VideoService.cpp`.
//! Based on LIVI by Lasse Heitgres (<https://github.com/f-io/LIVI>).

use std::collections::{BTreeMap, BTreeSet};

use prost::Message as _;

use super::{CloseReason, Engine, Event, State as Step, audio, controls};
use crate::messages::{
    MediaAck, MediaConfig, MediaSetup, MediaSink, MediaStart, ServiceEntry, VideoEntry,
    VideoFocusNotification, VideoFocusRequest,
};
use crate::transmit::Header;
use crate::{CoreError, FrameRate, Resolution, Service, ServiceKind, VideoConfig};

/// Media data that starts with its timestamp.
pub(super) const DATA: u16 = 0;
/// Media data without a timestamp: the codec configuration.
pub(super) const CODEC_CONFIG: u16 = 1;
/// Request to set up a media channel.
pub(super) const SETUP: u16 = 0x8000;
/// Start of a media stream.
pub(super) const START: u16 = 0x8001;
/// End of a media stream.
pub(super) const STOP: u16 = 0x8002;
/// Answer to [`SETUP`].
pub(super) const CONFIG: u16 = 0x8003;
/// Acknowledgement of media data.
pub(super) const ACK: u16 = 0x8004;
/// Request of the phone for video focus.
const FOCUS_REQUEST: u16 = 0x8007;
/// Who has video focus.
const FOCUS_NOTIFICATION: u16 = 0x8008;

/// Codec value of H.264 baseline.
const CODEC_H264: i32 = 3;
/// Configuration status: ready.
pub(super) const CONFIG_READY: i32 = 2;
/// Focus mode: the phone's screen is shown.
const FOCUS_PROJECTED: i32 = 1;
/// Focus mode: the head unit shows its own screen (LIVI).
const FOCUS_TAKEN: i32 = 2;
/// Focus modes that ask for the head unit's own screen, for good or for a
/// while. Mode 4, projected without input focus, is not one (LIVI).
const FOCUS_NATIVE: [i32; 2] = [2, 3];
/// Messages the phone may send ahead of an acknowledgement. Source: openauto
/// and LIVI both state 1.
pub(super) const MAX_UNACKED: u32 = 1;
/// Phones from this major protocol version on send without waiting for
/// acknowledgements (LIVI). A 6.2 phone sent video without them (TC-915 to
/// TC-922 record).
const FIRST_ACKLESS_MAJOR: u16 = 6;
/// Length of the timestamp in front of media data, in bytes.
const TIMESTAMP_BYTES: usize = 8;

/// What the engine remembers for its services.
#[derive(Default)]
pub(super) struct State {
    /// Major version of the phone.
    pub(super) phone_major: u16,
    /// Session ID of each channel whose stream runs.
    pub(super) streams: BTreeMap<u8, i32>,
    /// Video channels that the phone has set up, which are told who has the
    /// screen.
    video_channels: BTreeSet<u8>,
    /// Whether the head unit has the screen for its own use; the phone's
    /// screen is shown otherwise.
    native: bool,
    /// Channel of the microphone while the phone has it open.
    pub(super) microphone: Option<u8>,
    /// What the sensor and input services remember.
    pub(super) controls: super::controls::State,
}

/// Returns the advertised entry of `service`.
///
/// Satisfies: F-06, F-08, F-09, F-10, DS-10
pub(super) fn entry(service: Service) -> ServiceEntry {
    let mut entry = ServiceEntry {
        id: i32::from(service.id),
        ..ServiceEntry::default()
    };
    match service.kind {
        ServiceKind::Video(config) => entry.media_sink = Some(video_sink(config)),
        ServiceKind::Touch(config) => entry.input_source = Some(controls::input_source(config)),
        ServiceKind::Sensors => {
            entry.sensor_source = Some(controls::sensor_source(service.vehicle_sensors));
        }
        ServiceKind::Audio(stream) => entry.media_sink = Some(audio::audio_sink(stream)),
        ServiceKind::Microphone => entry.media_source = Some(audio::microphone()),
        ServiceKind::Opaque => {}
    }
    entry
}

/// Returns the descriptor of a video output of `config`.
fn video_sink(config: VideoConfig) -> MediaSink {
    let resolution = match config.resolution {
        Resolution::R800x480 => 1,
        Resolution::R1280x720 => 2,
        Resolution::R1920x1080 => 3,
    };
    let frame_rate = match config.frame_rate {
        FrameRate::Fps60 => 1,
        FrameRate::Fps30 => 2,
    };
    MediaSink {
        codec: Some(CODEC_H264),
        stream_type: None,
        audio: Vec::new(),
        video: vec![VideoEntry {
            resolution: Some(resolution),
            frame_rate: Some(frame_rate),
            margin_width: Some(0),
            margin_height: Some(0),
            density_dpi: Some(u32::from(config.density_dpi)),
            codec: Some(CODEC_H264),
        }],
    }
}

/// Returns `body` read as `M`, the body of message `id`.
///
/// # Errors
///
/// The reason to close the session if it does not read.
pub(super) fn decode<M: prost::Message + Default>(id: u16, body: &[u8]) -> Result<M, CloseReason> {
    M::decode(body).map_err(|_| malformed(id))
}

/// Returns the reason to close the session for an unreadable message `id`.
fn malformed(id: u16) -> CloseReason {
    CloseReason::Protocol(CoreError::MalformedMessage { id })
}

/// The timestamp, if it has one, and the bytes of a data message.
pub(super) type Media = (Option<u64>, Vec<u8>);

impl Engine {
    /// Handles a message for the service of the open `channel`.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    pub(super) fn on_service_message(
        &mut self,
        channel: u8,
        id: u16,
        body: Vec<u8>,
    ) -> Result<(), CloseReason> {
        match self.service_kind(channel) {
            Some(ServiceKind::Video(_)) => self.on_video(channel, id, body),
            Some(ServiceKind::Touch(_)) => self.on_input(channel, id, body.len()),
            Some(ServiceKind::Sensors) => self.on_sensor(channel, id, &body),
            Some(ServiceKind::Audio(stream)) => self.on_audio(channel, stream, id, body),
            Some(ServiceKind::Microphone) => self.on_microphone(channel, id, &body),
            Some(ServiceKind::Opaque) | None => {
                self.report(Event::Message { channel, id, body });
                Ok(())
            }
        }
    }

    /// Forgets what the service of the closed `channel` was doing and reports
    /// the stream or microphone that this ends. Returns `false` if the engine
    /// does not run the service.
    ///
    /// Satisfies: F-03, DS-10
    pub(super) fn end_service(&mut self, channel: u8) -> bool {
        let streaming = self.services.streams.remove(&channel).is_some();
        match self.service_kind(channel) {
            Some(ServiceKind::Video(_)) => {
                self.services.video_channels.remove(&channel);
                if streaming {
                    self.report(Event::VideoStopped { channel });
                }
            }
            Some(ServiceKind::Audio(stream)) => {
                if streaming {
                    self.report(Event::AudioStopped { channel, stream });
                }
            }
            Some(ServiceKind::Microphone) => self.close_microphone(channel),
            Some(ServiceKind::Touch(_) | ServiceKind::Sensors) => {
                self.services.controls.unsubscribe(channel);
            }
            Some(ServiceKind::Opaque) | None => return false,
        }
        true
    }

    /// Returns what the service of number `id` does. The first entry of a
    /// number is the advertised one.
    pub(super) fn service_kind(&self, id: u8) -> Option<ServiceKind> {
        let services = &self.head_unit.services;
        services
            .iter()
            .find(|service| service.id == id)
            .map(|service| service.kind)
    }

    /// Handles a message of the video service on `channel`.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    ///
    /// Satisfies: F-08, Q-01, DS-10
    fn on_video(&mut self, channel: u8, id: u16, body: Vec<u8>) -> Result<(), CloseReason> {
        match id {
            DATA | CODEC_CONFIG => return self.on_media(channel, id, body),
            SETUP => return self.on_setup(channel, &body),
            START => {
                let start: MediaStart = decode(id, &body)?;
                let streams = &mut self.services.streams;
                // A repeated start only renames the running stream.
                if streams.insert(channel, start.session_id).is_none() {
                    self.report(Event::VideoStarted { channel });
                }
            }
            STOP => {
                if self.services.streams.remove(&channel).is_some() {
                    self.report(Event::VideoStopped { channel });
                } else {
                    self.ignore(channel, id, body.len());
                }
            }
            FOCUS_REQUEST => {
                let request: VideoFocusRequest = decode(id, &body)?;
                let mode = request.mode.unwrap_or(FOCUS_PROJECTED);
                let native = FOCUS_NATIVE.contains(&mode);
                self.send_focus(channel, false)?;
                self.report(Event::VideoFocusRequested { channel, native });
            }
            _ => self.ignore(channel, id, body.len()),
        }
        Ok(())
    }

    /// Accepts the setup of the video channel and tells the phone who has the
    /// screen.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn on_setup(&mut self, channel: u8, body: &[u8]) -> Result<(), CloseReason> {
        let setup: MediaSetup = decode(SETUP, body)?;
        if setup.codec != CODEC_H264 {
            return Err(CloseReason::UnexpectedMessage { channel, id: SETUP });
        }
        let config = MediaConfig {
            status: CONFIG_READY,
            max_unacked: Some(MAX_UNACKED),
            indices: vec![0],
        };
        self.send_service(channel, CONFIG, &config.encode_to_vec())?;
        self.services.video_channels.insert(channel);
        // Unasked: one phone sent no video without it (TC-919). It is still
        // marked as asked for: openauto reports every focus so (unverified).
        self.send_focus(channel, false)
    }

    /// Passes video data to the caller.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn on_media(&mut self, channel: u8, id: u16, data: Vec<u8>) -> Result<(), CloseReason> {
        if let Some((timestamp_us, data)) =
            self.take_media(channel, id, data, FIRST_ACKLESS_MAJOR)?
        {
            self.report(Event::VideoData {
                channel,
                timestamp_us,
                data,
            });
        }
        Ok(())
    }

    /// Returns the timestamp and the media of a data message of a running
    /// stream, and acknowledges it to a phone below protocol major
    /// `first_ackless`. Returns `None`, and reports the message as ignored, if
    /// no stream runs on `channel`.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    pub(super) fn take_media(
        &mut self,
        channel: u8,
        id: u16,
        mut data: Vec<u8>,
        first_ackless: u16,
    ) -> Result<Option<Media>, CloseReason> {
        let Some(&session_id) = self.services.streams.get(&channel) else {
            self.ignore(channel, id, data.len());
            return Ok(None);
        };
        let timestamp_us = if id == DATA {
            let timestamp = data
                .first_chunk::<TIMESTAMP_BYTES>()
                .ok_or_else(|| malformed(id))?;
            let timestamp = u64::from_be_bytes(*timestamp);
            data.drain(..TIMESTAMP_BYTES);
            Some(timestamp)
        } else {
            None
        };
        if self.services.phone_major < first_ackless {
            let ack = MediaAck {
                session_id,
                count: Some(1),
            };
            self.send_service(channel, ACK, &ack.encode_to_vec())?;
        }
        Ok(Some((timestamp_us, data)))
    }

    /// Gives the phone the screen (`projected`) or takes it for the head
    /// unit's own use, and tells the phone if that changes anything. The phone
    /// is then expected to start or stop its video; an engine that was not told
    /// gives it the screen. Set it on every engine that needs otherwise, also
    /// after a reconnection. May allocate; never blocks. A failure to send ends
    /// the session.
    ///
    /// Satisfies: F-08, DS-10
    pub fn set_video_focus(&mut self, projected: bool) {
        if self.services.native != projected {
            return;
        }
        self.services.native = !projected;
        let channels: Vec<u8> = self.services.video_channels.iter().copied().collect();
        for channel in channels {
            if matches!(self.state, Step::Closing | Step::Closed) {
                return;
            }
            if let Err(reason) = self.send_focus(channel, true) {
                self.close(reason);
            }
        }
    }

    /// Tells the phone who has the screen. `unsolicited` says that it did not
    /// ask, and is true only for a change that the caller makes.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn send_focus(&mut self, channel: u8, unsolicited: bool) -> Result<(), CloseReason> {
        let mode = if self.services.native {
            FOCUS_TAKEN
        } else {
            FOCUS_PROJECTED
        };
        let focus = VideoFocusNotification {
            mode: Some(mode),
            unsolicited: Some(unsolicited),
        };
        self.send_service(channel, FOCUS_NOTIFICATION, &focus.encode_to_vec())
    }

    /// Queues a message of the service of `channel`.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    pub(super) fn send_service(
        &mut self,
        channel: u8,
        id: u16,
        body: &[u8],
    ) -> Result<(), CloseReason> {
        let tls = self.tls.as_mut();
        self.transmit.push_encrypted(
            tls,
            Header {
                channel,
                flags: 0,
                id,
            },
            body,
        )
    }
}
