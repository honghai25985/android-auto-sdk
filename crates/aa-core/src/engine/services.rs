//! The services whose protocol the engine runs.
//!
//! Responsibilities: their descriptors and their channel messages.
//!
//! Does not own: opening channels, encryption or the session (see the engine),
//! or decoding the media.
//!
//! Dependencies: the engine, the message bodies and the service settings.
//!
//! Constraints: no I/O. Bodies come from the phone and are untrusted.
//!
//! Protocol sources, unverified with a real phone: LIVI at `85a9bd2`
//! (`native/crates/livi-aa-proto/proto/media.proto` and `video.proto`, and the
//! order of messages in `livi-aa-stack`) and openauto's `VideoService.cpp`.
//! Based on LIVI by Lasse Heitgres (<https://github.com/f-io/LIVI>).

use std::collections::BTreeMap;

use prost::Message as _;

use super::{CloseReason, Engine, Event};
use crate::messages::{
    MediaAck, MediaConfig, MediaSetup, MediaSink, MediaStart, ServiceEntry, VideoEntry,
    VideoFocusNotification, VideoFocusRequest,
};
use crate::{CoreError, FrameRate, Resolution, Service, ServiceKind, VideoConfig};

/// Media data that starts with its timestamp.
const DATA: u16 = 0;
/// Media data without a timestamp: the codec configuration.
const CODEC_CONFIG: u16 = 1;
/// Request to set up a media channel.
const SETUP: u16 = 0x8000;
/// Start of a media stream.
const START: u16 = 0x8001;
/// End of a media stream.
const STOP: u16 = 0x8002;
/// Answer to [`SETUP`].
const CONFIG: u16 = 0x8003;
/// Acknowledgement of media data.
const ACK: u16 = 0x8004;
/// Request of the phone for video focus.
const FOCUS_REQUEST: u16 = 0x8007;
/// Who has video focus.
const FOCUS_NOTIFICATION: u16 = 0x8008;

/// Codec value of H.264 baseline.
const CODEC_H264: i32 = 3;
/// Configuration status: ready.
const CONFIG_READY: i32 = 2;
/// Focus mode: the phone's screen is shown.
const FOCUS_PROJECTED: i32 = 1;
/// Focus modes that ask for the head unit's own screen, for good or for a
/// while. Mode 4, projected without input focus, is not one (LIVI).
const FOCUS_NATIVE: [i32; 2] = [2, 3];
/// Messages the phone may send ahead of an acknowledgement. Source: openauto
/// and LIVI both state 1.
const MAX_UNACKED: u32 = 1;
/// Phones from this major protocol version on send without waiting for
/// acknowledgements (LIVI; unverified).
const FIRST_ACKLESS_MAJOR: u16 = 6;
/// Length of the timestamp in front of media data, in bytes.
const TIMESTAMP_BYTES: usize = 8;

/// What the engine remembers for its services.
#[derive(Default)]
pub(super) struct State {
    /// Major version of the phone.
    pub(super) phone_major: u16,
    /// Session ID of each channel whose stream runs.
    streams: BTreeMap<u8, i32>,
}

/// Returns the advertised entry of `service`.
///
/// Satisfies: F-06, F-08, DS-10
pub(super) fn entry(service: Service) -> ServiceEntry {
    let media_sink = match service.kind {
        ServiceKind::Video(config) => Some(video_sink(config)),
        ServiceKind::Opaque => None,
    };
    ServiceEntry {
        id: i32::from(service.id),
        media_sink,
    }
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
        video: vec![VideoEntry {
            resolution: Some(resolution),
            frame_rate: Some(frame_rate),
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
fn decode<M: prost::Message + Default>(id: u16, body: &[u8]) -> Result<M, CloseReason> {
    M::decode(body).map_err(|_| malformed(id))
}

/// Returns the reason to close the session for an unreadable message `id`.
fn malformed(id: u16) -> CloseReason {
    CloseReason::Protocol(CoreError::MalformedMessage { id })
}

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
        // The first entry of an ID is the advertised one.
        let kind = self
            .head_unit
            .services
            .iter()
            .find(|service| service.id == channel)
            .map(|service| service.kind);
        match kind {
            Some(ServiceKind::Video(_)) => self.on_video(channel, id, body),
            Some(ServiceKind::Opaque) | None => {
                self.report(Event::Message { channel, id, body });
                Ok(())
            }
        }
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

    /// Accepts the setup of the video channel and gives the phone the screen.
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
        self.send_focus(channel, false)
    }

    /// Passes media data to the caller and acknowledges it if the phone waits
    /// for that.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn on_media(&mut self, channel: u8, id: u16, mut data: Vec<u8>) -> Result<(), CloseReason> {
        let Some(&session_id) = self.services.streams.get(&channel) else {
            self.ignore(channel, id, data.len());
            return Ok(());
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
        if self.services.phone_major < FIRST_ACKLESS_MAJOR {
            let ack = MediaAck {
                session_id,
                count: Some(1),
            };
            self.send_service(channel, ACK, &ack.encode_to_vec())?;
        }
        self.report(Event::VideoData {
            channel,
            timestamp_us,
            data,
        });
        Ok(())
    }

    /// Tells the phone that its screen is shown.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn send_focus(&mut self, channel: u8, unsolicited: bool) -> Result<(), CloseReason> {
        let focus = VideoFocusNotification {
            mode: Some(FOCUS_PROJECTED),
            unsolicited: Some(unsolicited),
        };
        self.send_service(channel, FOCUS_NOTIFICATION, &focus.encode_to_vec())
    }

    /// Queues a message of the service of `channel`.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn send_service(&mut self, channel: u8, id: u16, body: &[u8]) -> Result<(), CloseReason> {
        let tls = self.tls.as_mut();
        self.transmit.push_encrypted(tls, channel, 0, id, body)
    }
}
