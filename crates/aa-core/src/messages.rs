//! The protobuf bodies of the control, video, audio, input and sensor
//! messages.
//!
//! Responsibilities: the fields of each body that the session reads or writes.
//!
//! Does not own: message IDs and their order (see the engine).
//!
//! Dependencies: `prost`.
//!
//! Constraints: written by hand, so that no build needs `protoc`. Bodies come
//! from the phone and are untrusted.
//!
//! Protocol sources, unverified with a real phone: LIVI at `85a9bd2`
//! (`control.proto`, `service_discovery.proto`, `media.proto`, `video.proto`,
//! `input.proto` and `sensor.proto` in `native/crates/livi-aa-proto/proto`),
//! openauto's `VideoService.cpp`, `SensorService.cpp` and `InputService.cpp`,
//! aasdk at `046b3b3` and, for audio and focus, openauto at `aa90412`
//! (`ServiceFactory.cpp`, `AudioService.cpp`, `AudioInputService.cpp` and
//! `AndroidAutoEntity.cpp`). Based on LIVI by Lasse Heitgres
//! (<https://github.com/f-io/LIVI>).

/// Answer to the phone's service discovery request.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct ServiceDiscoveryResponse {
    /// The services the phone may open.
    #[prost(message, repeated, tag = "1")]
    pub(crate) services: Vec<ServiceEntry>,
    /// Maker of the vehicle.
    #[prost(string, optional, tag = "2")]
    pub(crate) manufacturer: Option<String>,
    /// Model of the vehicle.
    #[prost(string, optional, tag = "3")]
    pub(crate) model: Option<String>,
    /// Model year of the vehicle.
    #[prost(string, optional, tag = "4")]
    pub(crate) model_year: Option<String>,
    /// Identifier of the vehicle.
    #[prost(string, optional, tag = "5")]
    pub(crate) vehicle_id: Option<String>,
    /// 0 for a left, 1 for a right driver seat.
    #[prost(int32, optional, tag = "6")]
    pub(crate) driver_position: Option<i32>,
    /// Maker of the head unit.
    #[prost(string, optional, tag = "7")]
    pub(crate) head_unit_make: Option<String>,
    /// Model of the head unit.
    #[prost(string, optional, tag = "8")]
    pub(crate) head_unit_model: Option<String>,
    /// Build of the head unit software.
    #[prost(string, optional, tag = "9")]
    pub(crate) software_build: Option<String>,
    /// Version of the head unit software.
    #[prost(string, optional, tag = "10")]
    pub(crate) software_version: Option<String>,
    /// Name the phone may show.
    #[prost(string, optional, tag = "14")]
    pub(crate) display_name: Option<String>,
}

/// One advertised service, with the descriptor of its kind.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct ServiceEntry {
    /// Service ID, also the channel it is opened on.
    #[prost(int32, required, tag = "1")]
    pub(crate) id: i32,
    /// Set for the sensor service.
    #[prost(message, optional, tag = "2")]
    pub(crate) sensor_source: Option<SensorSource>,
    /// Set for a touchscreen.
    #[prost(message, optional, tag = "4")]
    pub(crate) input_source: Option<InputSource>,
    /// Set for a video or audio output.
    #[prost(message, optional, tag = "3")]
    pub(crate) media_sink: Option<MediaSink>,
    /// Set for a microphone.
    #[prost(message, optional, tag = "5")]
    pub(crate) media_source: Option<MediaSource>,
}

/// Descriptor of a video or audio output.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct MediaSink {
    /// Codec of the stream.
    #[prost(int32, optional, tag = "1")]
    pub(crate) codec: Option<i32>,
    /// What an audio output plays: 1 speech, 2 system sounds, 3 media.
    #[prost(int32, optional, tag = "2")]
    pub(crate) stream_type: Option<i32>,
    /// The formats of an audio output.
    #[prost(message, repeated, tag = "3")]
    pub(crate) audio: Vec<AudioFormat>,
    /// The videos the head unit can show.
    #[prost(message, repeated, tag = "4")]
    pub(crate) video: Vec<VideoEntry>,
}

/// One video the head unit can show.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct VideoEntry {
    /// 1 for 800x480, 2 for 1280x720, 3 for 1920x1080.
    #[prost(int32, optional, tag = "1")]
    pub(crate) resolution: Option<i32>,
    /// 1 for 60, 2 for 30 frames per second.
    #[prost(int32, optional, tag = "2")]
    pub(crate) frame_rate: Option<i32>,
    /// Pixels of the width that the head unit leaves unused. openauto's
    /// message requires both margins.
    #[prost(int32, optional, tag = "3")]
    pub(crate) margin_width: Option<i32>,
    /// Pixels of the height that the head unit leaves unused.
    #[prost(int32, optional, tag = "4")]
    pub(crate) margin_height: Option<i32>,
    /// Pixel density, in dots per inch.
    #[prost(uint32, optional, tag = "5")]
    pub(crate) density_dpi: Option<u32>,
    /// Codec of the stream.
    #[prost(int32, optional, tag = "10")]
    pub(crate) codec: Option<i32>,
}

/// The phone asks to set up a media channel.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct MediaSetup {
    /// Codec it wants to send.
    #[prost(int32, required, tag = "1")]
    pub(crate) codec: i32,
}

/// Answer to a media setup.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct MediaConfig {
    /// 2 for ready.
    #[prost(int32, required, tag = "1")]
    pub(crate) status: i32,
    /// Messages the phone may send before an acknowledgement.
    #[prost(uint32, optional, tag = "2")]
    pub(crate) max_unacked: Option<u32>,
    /// Which of the advertised videos may be sent.
    #[prost(uint32, repeated, packed = "false", tag = "3")]
    pub(crate) indices: Vec<u32>,
}

/// The phone starts a media stream.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct MediaStart {
    /// Number that acknowledgements name.
    #[prost(int32, required, tag = "1")]
    pub(crate) session_id: i32,
    /// Which of the offered formats it uses. LIVI requires it.
    #[prost(uint32, optional, tag = "2")]
    pub(crate) configuration_index: Option<u32>,
}

/// Answer to media messages, for a phone that waits for it.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct MediaAck {
    /// Session of the stream.
    #[prost(int32, required, tag = "1")]
    pub(crate) session_id: i32,
    /// Number of messages acknowledged.
    #[prost(uint32, optional, tag = "2")]
    pub(crate) count: Option<u32>,
}

/// The phone asks who shows its screen.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct VideoFocusRequest {
    /// 1 projected, 2 and 3 the head unit's own screen, 4 projected without
    /// input focus.
    #[prost(int32, optional, tag = "2")]
    pub(crate) mode: Option<i32>,
}

/// Tells the phone who shows its screen.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct VideoFocusNotification {
    /// 1 projected, 2 the head unit's own screen.
    #[prost(int32, optional, tag = "1")]
    pub(crate) mode: Option<i32>,
    /// Whether the phone did not ask.
    #[prost(bool, optional, tag = "2")]
    pub(crate) unsolicited: Option<bool>,
}

/// Descriptor of the sensor service.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct SensorSource {
    /// The sensors the phone may subscribe to.
    #[prost(message, repeated, tag = "1")]
    pub(crate) sensors: Vec<Sensor>,
}

/// One offered sensor.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct Sensor {
    /// Sensor type: a `SensorKind`, 10 for night mode or 13 for driving
    /// status.
    #[prost(int32, required, tag = "1")]
    pub(crate) kind: i32,
}

/// Descriptor of an input device.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct InputSource {
    /// Codes of its keys.
    #[prost(int32, repeated, tag = "1")]
    pub(crate) keys: Vec<i32>,
    /// Its touchscreens.
    #[prost(message, repeated, tag = "2")]
    pub(crate) touchscreens: Vec<Touchscreen>,
}

/// Size of a touchscreen.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct Touchscreen {
    /// Width, in pixels.
    #[prost(int32, required, tag = "1")]
    pub(crate) width: i32,
    /// Height, in pixels.
    #[prost(int32, required, tag = "2")]
    pub(crate) height: i32,
}

/// Input of the user.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct InputReport {
    /// Time of the input, in microseconds.
    #[prost(uint64, required, tag = "1")]
    pub(crate) timestamp_us: u64,
    /// A touch on the screen.
    #[prost(message, optional, tag = "3")]
    pub(crate) touch: Option<Touch>,
    /// Keys that were pressed or released.
    #[prost(message, optional, tag = "4")]
    pub(crate) keys: Option<KeyEvents>,
    /// Turns of the knob.
    #[prost(message, optional, tag = "6")]
    pub(crate) turns: Option<RelativeEvents>,
}

/// Keys of one report.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct KeyEvents {
    /// In the order they happened.
    #[prost(message, repeated, tag = "1")]
    pub(crate) events: Vec<KeyEvent>,
}

/// A key that was pressed or released.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct KeyEvent {
    /// Key code.
    #[prost(uint32, required, tag = "1")]
    pub(crate) code: u32,
    /// Whether it is now down.
    #[prost(bool, required, tag = "2")]
    pub(crate) down: bool,
    /// Modifier keys held, none here.
    #[prost(uint32, required, tag = "3")]
    pub(crate) meta_state: u32,
}

/// Turns of one report.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct RelativeEvents {
    /// In the order they happened.
    #[prost(message, repeated, tag = "1")]
    pub(crate) events: Vec<RelativeEvent>,
}

/// A turn of a knob.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct RelativeEvent {
    /// Key code of the knob.
    #[prost(uint32, required, tag = "1")]
    pub(crate) code: u32,
    /// Steps: positive is clockwise.
    #[prost(int32, required, tag = "2")]
    pub(crate) delta: i32,
}

/// State of the touchscreen after one change.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct Touch {
    /// Every finger on the screen.
    #[prost(message, repeated, tag = "1")]
    pub(crate) pointers: Vec<Pointer>,
    /// Which of them changed.
    #[prost(uint32, optional, tag = "2")]
    pub(crate) action_index: Option<u32>,
    /// What it did.
    #[prost(int32, optional, tag = "3")]
    pub(crate) action: Option<i32>,
}

/// One finger.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct Pointer {
    /// Pixels from the left.
    #[prost(uint32, required, tag = "1")]
    pub(crate) x: u32,
    /// Pixels from the top.
    #[prost(uint32, required, tag = "2")]
    pub(crate) y: u32,
    /// Number that stays with the finger while it touches.
    #[prost(uint32, required, tag = "3")]
    pub(crate) id: u32,
}

/// Status that answers a request of the input or sensor service.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct StatusResponse {
    /// 0 for success.
    #[prost(int32, required, tag = "1")]
    pub(crate) status: i32,
}

/// The phone subscribes to a sensor.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct SensorRequest {
    /// Which sensor.
    #[prost(int32, required, tag = "1")]
    pub(crate) kind: i32,
}

/// New values of sensors.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct SensorBatch {
    /// Positions.
    #[prost(message, repeated, tag = "1")]
    pub(crate) locations: Vec<CarLocation>,
    /// Speeds.
    #[prost(message, repeated, tag = "3")]
    pub(crate) speeds: Vec<VehicleSpeed>,
    /// Odometer readings.
    #[prost(message, repeated, tag = "5")]
    pub(crate) odometers: Vec<Odometer>,
    /// Fuel levels.
    #[prost(message, repeated, tag = "6")]
    pub(crate) fuel_levels: Vec<FuelLevel>,
    /// Parking brake states.
    #[prost(message, repeated, tag = "7")]
    pub(crate) parking_brakes: Vec<ParkingBrake>,
    /// Selected gears.
    #[prost(message, repeated, tag = "8")]
    pub(crate) gears: Vec<CurrentGear>,
    /// Night mode.
    #[prost(message, repeated, tag = "10")]
    pub(crate) night_mode: Vec<NightMode>,
    /// Driving status.
    #[prost(message, repeated, tag = "13")]
    pub(crate) driving_status: Vec<DrivingStatus>,
}

/// A position.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct CarLocation {
    /// Latitude in units of 10⁻⁷ degree.
    #[prost(int32, required, tag = "2")]
    pub(crate) latitude_e7: i32,
    /// Longitude in units of 10⁻⁷ degree.
    #[prost(int32, required, tag = "3")]
    pub(crate) longitude_e7: i32,
    /// Accuracy in millimetres.
    #[prost(uint32, optional, tag = "4")]
    pub(crate) accuracy_mm: Option<u32>,
    /// Altitude in centimetres.
    #[prost(int32, optional, tag = "5")]
    pub(crate) altitude_cm: Option<i32>,
    /// Speed in millimetres per second.
    #[prost(int32, optional, tag = "6")]
    pub(crate) speed_mm_per_s: Option<i32>,
    /// Direction in units of 10⁻⁶ degree.
    #[prost(int32, optional, tag = "7")]
    pub(crate) bearing_e6: Option<i32>,
}

/// Speed of the vehicle.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct VehicleSpeed {
    /// Millimetres per second.
    #[prost(int32, required, tag = "1")]
    pub(crate) mm_per_s: i32,
}

/// Distance driven.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct Odometer {
    /// Units of 100 metres.
    #[prost(int32, required, tag = "1")]
    pub(crate) hectometres: i32,
}

/// What is left to drive on.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct FuelLevel {
    /// Level in percent.
    #[prost(int32, optional, tag = "1")]
    pub(crate) level_percent: Option<i32>,
    /// Range in kilometres.
    #[prost(int32, optional, tag = "2")]
    pub(crate) range_km: Option<i32>,
}

/// State of the parking brake.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct ParkingBrake {
    /// True when engaged.
    #[prost(bool, required, tag = "1")]
    pub(crate) engaged: bool,
}

/// The selected gear.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct CurrentGear {
    /// Number of the gear.
    #[prost(int32, required, tag = "1")]
    pub(crate) gear: i32,
}

/// Whether it is night.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct NightMode {
    /// True at night.
    #[prost(bool, optional, tag = "1")]
    pub(crate) night: Option<bool>,
}

/// What the driver may not do.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct DrivingStatus {
    /// Bits of the restrictions; 0 for none.
    #[prost(int32, required, tag = "1")]
    pub(crate) restrictions: i32,
}

/// The phone asks to open a channel.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct ChannelOpenRequest {
    /// Priority of the channel.
    #[allow(dead_code, reason = "the engine does not schedule by priority")]
    #[prost(sint32, required, tag = "1")]
    pub(crate) priority: i32,
    /// Service to open.
    #[prost(int32, required, tag = "2")]
    pub(crate) service_id: i32,
}

/// Answer to a channel open request.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct ChannelOpenResponse {
    /// 0 for success.
    #[prost(int32, required, tag = "1")]
    pub(crate) status: i32,
}

/// A liveness probe.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct PingRequest {
    /// Time of the sender, in nanoseconds.
    #[prost(int64, required, tag = "1")]
    pub(crate) timestamp_ns: i64,
}

/// Answer to a liveness probe.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct PingResponse {
    /// The timestamp of the request.
    #[prost(int64, required, tag = "1")]
    pub(crate) timestamp_ns: i64,
}

/// A side asks to end the session.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct ByeByeRequest {
    /// Why; 1 is a selection of the user.
    #[prost(int32, required, tag = "1")]
    pub(crate) reason: i32,
}

/// Answer to a goodbye; it has no fields.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct ByeByeResponse {}

/// Settings that follow the status in a version response.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct VersionOptions {
    /// Settings of the connection.
    #[prost(message, optional, tag = "1")]
    pub(crate) connection: Option<ConnectionSettings>,
}

/// Settings of the connection.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct ConnectionSettings {
    /// How the phone wants to be pinged.
    #[prost(message, optional, tag = "1")]
    pub(crate) ping: Option<PingSettings>,
}

/// Ping times that the phone asks for.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct PingSettings {
    /// Silence after which the link is lost, in milliseconds.
    #[prost(uint32, optional, tag = "1")]
    pub(crate) timeout_ms: Option<u32>,
    /// Time between pings, in milliseconds.
    #[prost(uint32, optional, tag = "2")]
    pub(crate) interval_ms: Option<u32>,
}

/// A format of uncompressed audio.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct AudioFormat {
    /// Samples a second.
    #[prost(uint32, required, tag = "1")]
    pub(crate) sampling_rate_hz: u32,
    /// Bits of one sample.
    #[prost(uint32, required, tag = "2")]
    pub(crate) bits_per_sample: u32,
    /// 1 for mono, 2 for stereo.
    #[prost(uint32, required, tag = "3")]
    pub(crate) channel_count: u32,
}

/// Descriptor of a microphone.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct MediaSource {
    /// Codec of what it records.
    #[prost(int32, optional, tag = "1")]
    pub(crate) codec: Option<i32>,
    /// Format of what it records.
    #[prost(message, optional, tag = "2")]
    pub(crate) audio: Option<AudioFormat>,
}

/// The phone asks to open or close the microphone.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct MicrophoneRequest {
    /// Whether to open it.
    #[prost(bool, required, tag = "1")]
    pub(crate) open: bool,
}

/// Answer to a microphone request.
///
/// This form follows LIVI at `85a9bd2`; openauto's at `aa90412` differs.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct MicrophoneResponse {
    /// 0 for success.
    #[prost(int32, required, tag = "1")]
    pub(crate) status: i32,
    /// Session of what is recorded.
    #[prost(int32, optional, tag = "2")]
    pub(crate) session_id: Option<i32>,
}

/// The phone asks for or gives back the audio focus.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct AudioFocusRequest {
    /// 1 gain, 2 and 3 gain for a while, 4 release.
    #[prost(int32, required, tag = "1")]
    pub(crate) request_type: i32,
}

/// Who holds the audio focus.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct AudioFocusNotification {
    /// 1 held, 2 held for a while, 3 not held.
    #[prost(int32, required, tag = "1")]
    pub(crate) focus_state: i32,
}

/// Who guides the driver.
#[derive(Clone, PartialEq, prost::Message)]
pub(crate) struct NavigationFocus {
    /// 2 for the phone.
    #[prost(uint32, optional, tag = "1")]
    pub(crate) focus_type: Option<u32>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use prost::Message as _;

    /// Encoded bytes match the wire format.
    ///
    /// Test case: TC-114
    /// Verifies: Q-01
    #[test]
    fn messages_encode_to_their_wire_bytes() {
        let ping = PingRequest { timestamp_ns: 1000 };
        assert_eq!(ping.encode_to_vec(), [0x08, 0xe8, 0x07]);
        // A required field is written even when it is zero.
        let response = ChannelOpenResponse { status: 0 };
        assert_eq!(response.encode_to_vec(), [0x08, 0x00]);
    }

    /// Bodies of the phone are read by field number.
    ///
    /// Test case: TC-115
    /// Verifies: Q-01
    #[test]
    fn messages_decode_from_wire_bytes() {
        let open = ChannelOpenRequest::decode([0x08, 0x00, 0x10, 0x03].as_slice());
        assert_eq!(open.ok().map(|o| (o.priority, o.service_id)), Some((0, 3)));
        // Fields 3 and 4 of the settings are not declared: they show that
        // unknown fields are skipped.
        let options = [
            0x0a, 0x0d, 0x0a, 0x0b, 0x08, 0xc0, 0x3e, 0x10, 0xe8, 0x07, 0x18, 0xc8, 0x01, 0x20,
            0x05,
        ];
        let ping = VersionOptions::decode(options.as_slice())
            .ok()
            .and_then(|o| o.connection)
            .and_then(|c| c.ping)
            .expect("ping settings");
        assert_eq!(
            (ping.timeout_ms, ping.interval_ms),
            (Some(8000), Some(1000))
        );
    }
}
