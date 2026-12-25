//! The audio outputs, the microphone and the answers to focus requests.
//!
//! Responsibilities: their descriptors and channel messages, and the audio and
//! navigation focus answers on the control channel.
//!
//! Does not own: playing or recording (audio is taken and dropped, and nothing
//! is recorded), opening channels or encryption (see the engine).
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

use prost::Message as _;

use super::services::{
    ACK, CODEC_CONFIG, CONFIG, CONFIG_READY, DATA, MAX_UNACKED, SETUP, START, STOP, decode,
};
use super::{CloseReason, Engine};
use crate::AudioStream;
use crate::messages::{
    AudioFocusNotification, AudioFocusRequest, AudioFormat, MediaAck, MediaConfig, MediaSetup,
    MediaSink, MediaSource, MediaStart, MicrophoneRequest, MicrophoneResponse, NavigationFocus,
};

/// The phone asks to open or close the microphone.
const MICROPHONE_REQUEST: u16 = 0x8005;
/// Answer to [`MICROPHONE_REQUEST`].
const MICROPHONE_RESPONSE: u16 = 0x8006;
/// Answer to a navigation focus request, on the control channel.
const NAVIGATION_FOCUS_NOTIFICATION: u16 = 14;
/// Answer to an audio focus request, on the control channel.
const AUDIO_FOCUS_NOTIFICATION: u16 = 19;
/// The channel of the control messages.
const CONTROL: u8 = 0;

/// Codec value of uncompressed audio (PCM).
const CODEC_PCM: i32 = 1;
/// Stream type of spoken guidance.
const STREAM_SPEECH: i32 = 1;
/// Stream type of system sounds.
const STREAM_SYSTEM: i32 = 2;
/// Stream type of music and other media.
const STREAM_MEDIA: i32 = 3;
/// Samples a second of media.
const MEDIA_RATE_HZ: u32 = 48_000;
/// Samples a second of speech, system sounds and the microphone.
const VOICE_RATE_HZ: u32 = 16_000;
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
    let (stream_type, rate, channels) = match stream {
        AudioStream::Media => (STREAM_MEDIA, MEDIA_RATE_HZ, 2),
        AudioStream::Speech => (STREAM_SPEECH, VOICE_RATE_HZ, 1),
        AudioStream::System => (STREAM_SYSTEM, VOICE_RATE_HZ, 1),
    };
    MediaSink {
        codec: Some(CODEC_PCM),
        stream_type: Some(stream_type),
        audio: vec![format(rate, channels)],
        video: Vec::new(),
    }
}

/// Returns the descriptor of the microphone.
///
/// Satisfies: F-06, DS-10
pub(super) fn microphone() -> MediaSource {
    MediaSource {
        codec: Some(CODEC_PCM),
        audio: Some(format(VOICE_RATE_HZ, 1)),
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
    /// Handles a message of an audio output on `channel`. The audio is
    /// dropped.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    ///
    /// Satisfies: F-06, Q-01, Q-02, DS-10
    pub(super) fn on_audio(
        &mut self,
        channel: u8,
        id: u16,
        body: &[u8],
    ) -> Result<(), CloseReason> {
        match id {
            SETUP => return self.accept_audio(channel, body),
            START => {
                let start: MediaStart = decode(id, body)?;
                self.services.streams.insert(channel, start.session_id);
            }
            STOP => {
                self.services.streams.remove(&channel);
            }
            DATA | CODEC_CONFIG => {
                let Some(&session_id) = self.services.streams.get(&channel) else {
                    self.ignore(channel, id, body.len());
                    return Ok(());
                };
                if self.services.phone_major < FIRST_ACKLESS_AUDIO_MAJOR {
                    let ack = MediaAck {
                        session_id,
                        count: Some(1),
                    };
                    self.send_service(channel, ACK, &ack.encode_to_vec())?;
                }
            }
            _ => self.ignore(channel, id, body.len()),
        }
        Ok(())
    }

    /// Handles a message of the microphone on `channel`. A request is answered
    /// with success and no sound follows.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    ///
    /// Satisfies: F-06, Q-01, DS-10
    pub(super) fn on_microphone(
        &mut self,
        channel: u8,
        id: u16,
        body: &[u8],
    ) -> Result<(), CloseReason> {
        match id {
            SETUP => self.accept_audio(channel, body),
            MICROPHONE_REQUEST => {
                let _: MicrophoneRequest = decode(id, body)?;
                let response = MicrophoneResponse {
                    status: SUCCESS,
                    session_id: Some(MICROPHONE_SESSION),
                };
                self.send_service(channel, MICROPHONE_RESPONSE, &response.encode_to_vec())
            }
            _ => {
                self.ignore(channel, id, body.len());
                Ok(())
            }
        }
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
    /// Satisfies: F-06, DS-10
    pub(super) fn on_audio_focus(&mut self, id: u16, body: &[u8]) -> Result<(), CloseReason> {
        let request: AudioFocusRequest = decode(id, body)?;
        let state = match request.request_type {
            REQUEST_GAIN => FOCUS_GAIN,
            REQUEST_TRANSIENT | REQUEST_DUCKING => FOCUS_GAIN_TRANSIENT,
            _ => FOCUS_LOSS,
        };
        let notification = AudioFocusNotification { focus_state: state };
        self.send_service(
            CONTROL,
            AUDIO_FOCUS_NOTIFICATION,
            &notification.encode_to_vec(),
        )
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
        self.send_service(
            CONTROL,
            NAVIGATION_FOCUS_NOTIFICATION,
            &focus.encode_to_vec(),
        )
    }
}
