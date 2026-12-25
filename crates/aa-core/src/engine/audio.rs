//! The audio outputs, the microphone and the answers to focus requests.
//!
//! Responsibilities: their descriptors and channel messages, and the audio and
//! navigation focus answers on the control channel.
//!
//! Does not own: playing (the caller gets the audio) or recording (the caller
//! records), opening channels or encryption (see the engine).
//!
//! Dependencies: the engine, its `services` submodule, the message bodies and
//! the service settings.
//!
//! Constraints: no I/O. Bodies come from the phone and are untrusted.
//!
//! Protocol sources, unverified with a real phone: LIVI at `85a9bd2`
//! (`native/crates/livi-aa-proto/proto`, `livi-aa-stack` and
//! `livi-aa/src/av.rs`) and openauto at `aa90412` (`ServiceFactory.cpp`,
//! `AudioService.cpp`, `AudioInputService.cpp` and `AndroidAutoEntity.cpp`).
//! Based on LIVI by Lasse Heitgres (<https://github.com/f-io/LIVI>).

use std::time::Instant;

use prost::Message as _;

use super::services::{
    ACK, CODEC_CONFIG, CONFIG, CONFIG_READY, DATA, MAX_UNACKED, SETUP, START, STOP, decode,
};
use super::{AudioFocus, CloseReason, Engine, Event, SendError};
use crate::AudioStream;
use crate::config::MICROPHONE_RATE_HZ;
use crate::messages::{
    AudioFocusNotification, AudioFocusRequest, AudioFormat, MediaConfig, MediaSetup, MediaSink,
    MediaSource, MediaStart, MicrophoneRequest, MicrophoneResponse, NavigationFocus,
};

/// The phone asks to open or close the microphone.
const MICROPHONE_REQUEST: u16 = 0x8005;
/// Answer to [`MICROPHONE_REQUEST`].
const MICROPHONE_RESPONSE: u16 = 0x8006;
/// Answer to a navigation focus request, on the control channel.
const NAVIGATION_FOCUS_NOTIFICATION: u16 = 14;
/// Answer to an audio focus request, on the control channel.
const AUDIO_FOCUS_NOTIFICATION: u16 = 19;
/// Codec value of uncompressed audio (PCM).
const CODEC_PCM: i32 = 1;
/// Stream type of spoken guidance.
const STREAM_SPEECH: i32 = 1;
/// Stream type of system sounds.
const STREAM_SYSTEM: i32 = 2;
/// Stream type of music and other media.
const STREAM_MEDIA: i32 = 3;
/// Bits of one sample, of every stream.
const SAMPLE_BITS: u32 = 16;
/// Phones from this major protocol version on send audio without waiting for
/// acknowledgements (LIVI; unverified).
const FIRST_ACKLESS_AUDIO_MAJOR: u16 = 5;
/// Status of a microphone request that succeeded.
const SUCCESS: i32 = 0;
/// Session of the microphone. There is one at a time.
const MICROPHONE_SESSION: i32 = 1;

/// Audio focus requests: for good, for a while, for a while over lowered
/// sound, and giving it back.
const REQUEST_GAIN: i32 = 1;
/// See [`REQUEST_GAIN`].
const REQUEST_TRANSIENT: i32 = 2;
/// See [`REQUEST_GAIN`].
const REQUEST_DUCKING: i32 = 3;
/// Audio focus state: held for good.
const FOCUS_GAIN: i32 = 1;
/// Audio focus state: held for a while.
const FOCUS_GAIN_TRANSIENT: i32 = 2;
/// Audio focus state: not held.
const FOCUS_LOSS: i32 = 3;
/// Navigation focus: the phone's navigation is the one that guides.
const NAVIGATION_PROJECTED: u32 = 2;

/// Returns the descriptor of an audio output of `stream`.
///
/// Satisfies: F-06, DS-10
pub(super) fn audio_sink(stream: AudioStream) -> MediaSink {
    let stream_type = match stream {
        AudioStream::Media => STREAM_MEDIA,
        AudioStream::Speech => STREAM_SPEECH,
        AudioStream::System => STREAM_SYSTEM,
    };
    MediaSink {
        codec: Some(CODEC_PCM),
        stream_type: Some(stream_type),
        audio: vec![format(stream.sample_rate_hz(), stream.channels())],
        video: Vec::new(),
    }
}

/// Returns the descriptor of the microphone.
///
/// Satisfies: F-06, DS-10
pub(super) fn microphone() -> MediaSource {
    MediaSource {
        codec: Some(CODEC_PCM),
        audio: Some(format(MICROPHONE_RATE_HZ, 1)),
    }
}

/// Returns the format of uncompressed audio at `rate` with `channels`.
fn format(rate: u32, channels: u32) -> AudioFormat {
    AudioFormat {
        sampling_rate_hz: rate,
        bits_per_sample: SAMPLE_BITS,
        channel_count: channels,
    }
}

impl Engine {
    /// Handles a message of the audio output of `stream` on `channel`.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    ///
    /// Satisfies: F-11, Q-01, Q-02, DS-10
    pub(super) fn on_audio(
        &mut self,
        channel: u8,
        stream: AudioStream,
        id: u16,
        body: Vec<u8>,
    ) -> Result<(), CloseReason> {
        match id {
            SETUP => return self.accept_audio(channel, &body),
            START => {
                let start: MediaStart = decode(id, &body)?;
                let streams = &mut self.services.streams;
                if streams.insert(channel, start.session_id).is_none() {
                    self.report(Event::AudioStarted { channel, stream });
                }
            }
            STOP if self.services.streams.remove(&channel).is_some() => {
                self.report(Event::AudioStopped { channel, stream });
            }
            DATA | CODEC_CONFIG => {
                let media = self.take_media(channel, id, body, FIRST_ACKLESS_AUDIO_MAJOR)?;
                if let Some((timestamp_us, data)) = media {
                    self.report(Event::AudioData {
                        channel,
                        stream,
                        timestamp_us,
                        data,
                    });
                }
            }
            _ => self.ignore(channel, id, body.len()),
        }
        Ok(())
    }

    /// Handles a message of the microphone on `channel`.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    ///
    /// Satisfies: F-12, Q-01, DS-10
    pub(super) fn on_microphone(
        &mut self,
        channel: u8,
        id: u16,
        body: &[u8],
    ) -> Result<(), CloseReason> {
        match id {
            SETUP => return self.accept_audio(channel, body),
            MICROPHONE_REQUEST => {
                let request: MicrophoneRequest = decode(id, body)?;
                return self.on_microphone_request(channel, request.open);
            }
            STOP => self.close_microphone(channel),
            // The phone counts what it got; nothing waits for that.
            ACK => {}
            _ => self.ignore(channel, id, body.len()),
        }
        Ok(())
    }

    /// Answers a request to open or close the microphone on `channel`, and
    /// announces the stream and tells the caller when it opens.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn on_microphone_request(&mut self, channel: u8, open: bool) -> Result<(), CloseReason> {
        let response = MicrophoneResponse {
            status: SUCCESS,
            session_id: Some(MICROPHONE_SESSION),
        };
        self.send_service(channel, MICROPHONE_RESPONSE, &response.encode_to_vec())?;
        if !open {
            self.close_microphone(channel);
        } else if self.services.microphone.is_none() {
            let start = MediaStart {
                session_id: MICROPHONE_SESSION,
                configuration_index: Some(0),
            };
            self.send_service(channel, START, &start.encode_to_vec())?;
            self.services.microphone = Some(channel);
            self.report(Event::MicrophoneOpened { channel });
        }
        Ok(())
    }

    /// Tells the caller that the microphone of `channel` is closed, if it was
    /// open.
    pub(super) fn close_microphone(&mut self, channel: u8) {
        if self.services.microphone == Some(channel) {
            self.services.microphone = None;
            self.report(Event::MicrophoneClosed { channel });
        }
    }

    /// Queues `samples` of recorded sound, taken at `now`: signed 16-bit
    /// little-endian, mono, at [`crate::MICROPHONE_RATE_HZ`].
    /// Call only between [`Event::MicrophoneOpened`] and
    /// [`Event::MicrophoneClosed`]. May allocate; never blocks.
    ///
    /// # Errors
    ///
    /// [`SendError::ChannelNotOpen`] while the microphone is not open, and
    /// [`SendError::Closed`] as [`send_message`](Self::send_message).
    ///
    /// Satisfies: F-12, Q-02, DS-10
    pub fn send_microphone(&mut self, samples: &[u8], now: Instant) -> Result<(), SendError> {
        let channel = self.services.microphone.ok_or(SendError::ChannelNotOpen)?;
        let since_start = now.saturating_duration_since(self.started).as_micros();
        let timestamp_us = u64::try_from(since_start).unwrap_or(u64::MAX);
        let mut body = timestamp_us.to_be_bytes().to_vec();
        body.extend_from_slice(samples);
        self.send_message(channel, DATA, &body)
    }

    /// Answers the setup of an audio channel.
    ///
    /// # Errors
    ///
    /// The reason to close the session, also for a codec that was not offered.
    fn accept_audio(&mut self, channel: u8, body: &[u8]) -> Result<(), CloseReason> {
        let setup: MediaSetup = decode(SETUP, body)?;
        if setup.codec != CODEC_PCM {
            return Err(CloseReason::UnexpectedMessage { channel, id: SETUP });
        }
        let config = MediaConfig {
            status: CONFIG_READY,
            max_unacked: Some(MAX_UNACKED),
            indices: vec![0],
        };
        self.send_service(channel, CONFIG, &config.encode_to_vec())
    }

    /// Grants or releases the audio focus that the phone asks for in `body`,
    /// message `id`.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    ///
    /// Satisfies: F-06, F-11, DS-10
    pub(super) fn on_audio_focus(&mut self, id: u16, body: &[u8]) -> Result<(), CloseReason> {
        let request: AudioFocusRequest = decode(id, body)?;
        let (state, focus) = match request.request_type {
            REQUEST_GAIN => (FOCUS_GAIN, AudioFocus::Gain),
            REQUEST_TRANSIENT => (FOCUS_GAIN_TRANSIENT, AudioFocus::Transient),
            REQUEST_DUCKING => (FOCUS_GAIN_TRANSIENT, AudioFocus::MayDuck),
            _ => (FOCUS_LOSS, AudioFocus::Released),
        };
        let notification = AudioFocusNotification { focus_state: state };
        self.send_encrypted(AUDIO_FOCUS_NOTIFICATION, &notification.encode_to_vec())?;
        self.report(Event::AudioFocusChanged { focus });
        Ok(())
    }

    /// Gives the navigation focus to the phone.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    ///
    /// Satisfies: F-06, DS-10
    pub(super) fn on_navigation_focus(&mut self) -> Result<(), CloseReason> {
        let focus = NavigationFocus {
            focus_type: Some(NAVIGATION_PROJECTED),
        };
        self.send_encrypted(NAVIGATION_FOCUS_NOTIFICATION, &focus.encode_to_vec())
    }
}
