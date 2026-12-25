//! The touch and sensor services: what goes from the head unit to the phone.
//!
//! Responsibilities: their descriptors, their channel messages, touch, key and
//! knob input, driving status and night mode.
//!
//! Does not own: opening channels, encryption or the session (see the engine),
//! or reading input devices.
//!
//! Dependencies: the engine, its `services` submodule, the message bodies and
//! the service settings.
//!
//! Constraints: no I/O. Bodies come from the phone and are untrusted.
//!
//! Protocol sources, unverified with a real phone: LIVI at `85a9bd2`
//! (`native/crates/livi-aa-proto/proto/input.proto` and `sensor.proto`, and
//! `livi-aa-stack`), openauto's `SensorService.cpp` and `InputService.cpp`, and
//! aasdk at `046b3b3` (`aasdk_proto/DrivingStatusEnum.proto`).
//! Based on LIVI by Lasse Heitgres (<https://github.com/f-io/LIVI>).

use std::time::Instant;

use prost::Message as _;

use super::services::decode;
use super::{CloseReason, Engine, SendError, State as Step};
use crate::messages::{
    DrivingStatus, InputReport, InputSource, KeyEvent, KeyEvents, NightMode, Pointer,
    RelativeEvent, RelativeEvents, Sensor, SensorBatch, SensorRequest, SensorSource,
    StatusResponse, Touch, Touchscreen,
};
use crate::{Key, ServiceKind, TouchConfig};

/// Input of the user (head unit to phone).
const INPUT_REPORT: u16 = 0x8001;
/// The phone asks for keys.
const KEY_BINDING_REQUEST: u16 = 0x8002;
/// Answer to [`KEY_BINDING_REQUEST`].
const KEY_BINDING_RESPONSE: u16 = 0x8003;
/// The phone subscribes to a sensor.
const SENSOR_REQUEST: u16 = 0x8001;
/// Answer to [`SENSOR_REQUEST`].
const SENSOR_RESPONSE: u16 = 0x8002;
/// New sensor values.
const SENSOR_BATCH: u16 = 0x8003;
/// Sensor type of night mode.
const NIGHT_MODE: i32 = 10;
/// Sensor type of the driving status.
const DRIVING_STATUS: i32 = 13;
/// Status of a request that succeeded.
const SUCCESS: i32 = 0;
/// Driving status without any restriction.
const UNRESTRICTED: i32 = 0;
/// Driving status with every restriction: no video, keyboard, voice or
/// settings, and short messages only (aasdk `046b3b3`, `DrivingStatusEnum.proto`;
/// unverified).
const FULLY_RESTRICTED: i32 = 31;
/// Most fingers in one touch. Project bound: a driver has ten.
const MAX_POINTERS: usize = 10;

/// What happened to the touchscreen.
///
/// Satisfies: F-09, DS-10
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// A cancelled touch may be added; that must not be a breaking change.
#[non_exhaustive]
pub enum TouchAction {
    /// The first finger touched.
    Down,
    /// The last finger left.
    Up,
    /// Fingers moved.
    Move,
    /// A further finger touched.
    PointerDown,
    /// A finger left and others stay.
    PointerUp,
}

/// One finger on the touchscreen.
///
/// Plain data: `Copy`, `Send` and `Sync`.
///
/// Satisfies: F-09, DS-10
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TouchPointer {
    /// Number that stays with the finger while it touches.
    pub id: u32,
    /// Pixels from the left of the advertised touchscreen.
    pub x: u16,
    /// Pixels from its top.
    pub y: u16,
}

impl TouchPointer {
    /// Returns the finger `id` at `x`, `y`, in pixels of the touchscreen.
    ///
    /// Satisfies: F-09
    #[must_use]
    pub fn new(id: u32, x: u16, y: u16) -> Self {
        Self { id, x, y }
    }
}

/// What the engine remembers for these services.
#[derive(Default)]
pub(super) struct State {
    /// Whether the caller says it is night.
    night: bool,
    /// Channel on which the phone subscribed to night mode.
    night_channel: Option<u8>,
    /// Whether the caller says that driving restricts the driver.
    restricted: bool,
    /// Channel on which the phone subscribed to the driving status.
    driving_channel: Option<u8>,
}

/// Returns the descriptor of a touchscreen of `config`.
pub(super) fn input_source(config: TouchConfig) -> InputSource {
    InputSource {
        keys: config.keys.iter().map(|&key| key as i32).collect(),
        touchscreens: vec![Touchscreen {
            width: i32::from(config.width),
            height: i32::from(config.height),
        }],
    }
}

/// Returns the descriptor of the sensor service.
pub(super) fn sensor_source() -> SensorSource {
    SensorSource {
        sensors: [DRIVING_STATUS, NIGHT_MODE]
            .map(|kind| Sensor { kind })
            .to_vec(),
    }
}

/// Returns the report of a touch at `timestamp_us`, whose values are already
/// checked: `action_index` is below the number of `pointers`.
fn input_report(
    action: TouchAction,
    action_index: usize,
    pointers: &[TouchPointer],
    timestamp_us: u64,
) -> InputReport {
    let pointer = |p: &TouchPointer| Pointer {
        x: u32::from(p.x),
        y: u32::from(p.y),
        id: p.id,
    };
    // Values of `TouchAction` in LIVI's `input.proto`, which follow Android's
    // motion events; 3 and 4 (cancel, outside) are not offered there.
    let action = match action {
        TouchAction::Down => 0,
        TouchAction::Up => 1,
        TouchAction::Move => 2,
        TouchAction::PointerDown => 5,
        TouchAction::PointerUp => 6,
    };
    InputReport {
        timestamp_us,
        touch: Some(Touch {
            pointers: pointers.iter().map(pointer).collect(),
            action_index: u32::try_from(action_index).ok(),
            action: Some(action),
        }),
        keys: None,
        turns: None,
    }
}

impl Engine {
    /// Queues a touch that happened at `now`: `pointers` are all fingers on
    /// the screen and `action_index` the one that `action` is about. May
    /// allocate; never blocks.
    ///
    /// # Errors
    ///
    /// [`SendError::ChannelNotOpen`] before the phone opened a touch channel,
    /// [`SendError::InvalidTouch`] for no or more than 10 pointers, an index
    /// past them or a position outside the touchscreen, and
    /// [`SendError::Closed`] as [`send_message`](Self::send_message).
    ///
    /// Satisfies: F-09, Q-01, DS-10
    pub fn send_touch(
        &mut self,
        action: TouchAction,
        action_index: usize,
        pointers: &[TouchPointer],
        now: Instant,
    ) -> Result<(), SendError> {
        if matches!(self.state, Step::Closing | Step::Closed) {
            return Err(SendError::Closed);
        }
        let (channel, screen) = self.touchscreen().ok_or(SendError::ChannelNotOpen)?;
        let fits = |p: &TouchPointer| p.x < screen.width && p.y < screen.height;
        if pointers.len() > MAX_POINTERS
            || action_index >= pointers.len()
            || !pointers.iter().all(fits)
        {
            return Err(SendError::InvalidTouch);
        }
        let timestamp_us = self.since_start(now);
        let report = input_report(action, action_index, pointers, timestamp_us);
        self.send_message(channel, INPUT_REPORT, &report.encode_to_vec())
    }

    /// Queues the press (`down`) or release of `key` that happened at `now`.
    /// Send both, or the phone takes the key as held. May allocate; never
    /// blocks.
    ///
    /// # Errors
    ///
    /// [`SendError::ChannelNotOpen`] before the phone opened the input channel,
    /// [`SendError::KeyNotOffered`] for a key that the service does not offer
    /// and for [`Key::Rotary`], and [`SendError::Closed`] as
    /// [`send_message`](Self::send_message).
    ///
    /// Satisfies: F-14, Q-01, DS-10
    pub fn send_key(&mut self, key: Key, down: bool, now: Instant) -> Result<(), SendError> {
        let report = InputReport {
            keys: Some(KeyEvents {
                events: vec![KeyEvent {
                    code: key as u32,
                    down,
                    meta_state: 0,
                }],
            }),
            ..InputReport::default()
        };
        self.send_input(key != Key::Rotary, key, report, now)
    }

    /// Queues a turn of the knob by `steps`, positive clockwise, that happened
    /// at `now`. May allocate; never blocks.
    ///
    /// # Errors
    ///
    /// As [`send_key`](Self::send_key), with [`Key::Rotary`] the key that the
    /// service has to offer.
    ///
    /// Satisfies: F-14, DS-10
    pub fn send_rotary(&mut self, steps: i32, now: Instant) -> Result<(), SendError> {
        let report = InputReport {
            turns: Some(RelativeEvents {
                events: vec![RelativeEvent {
                    code: Key::Rotary as u32,
                    delta: steps,
                }],
            }),
            ..InputReport::default()
        };
        self.send_input(true, Key::Rotary, report, now)
    }

    /// Queues `report` about `key`, stamped with the time of `now`, if the
    /// input service offers the key and `sendable` is true.
    ///
    /// # Errors
    ///
    /// As [`send_key`](Self::send_key).
    fn send_input(
        &mut self,
        sendable: bool,
        key: Key,
        mut report: InputReport,
        now: Instant,
    ) -> Result<(), SendError> {
        if matches!(self.state, Step::Closing | Step::Closed) {
            return Err(SendError::Closed);
        }
        let (channel, config) = self.touchscreen().ok_or(SendError::ChannelNotOpen)?;
        if !sendable || !config.keys.contains(&key) {
            return Err(SendError::KeyNotOffered);
        }
        report.timestamp_us = self.since_start(now);
        self.send_message(channel, INPUT_REPORT, &report.encode_to_vec())
    }

    /// Sets whether it is night, and tells the phone if it subscribed and the
    /// value changed. May allocate; never blocks. A failure to send ends the
    /// session.
    ///
    /// Satisfies: F-10, DS-10
    pub fn set_night_mode(&mut self, night: bool) {
        let controls = &mut self.services.controls;
        if controls.night != night {
            controls.night = night;
            let channel = controls.night_channel;
            self.send_change(channel, NIGHT_MODE);
        }
    }

    /// Sets whether the driver is restricted, as while the vehicle moves: the
    /// phone is then asked to show no video and take no keyboard or voice
    /// input. A new engine is unrestricted, so a caller that knows the vehicle
    /// state must set it on every engine, also after a reconnection. Tells the
    /// phone if it subscribed and the value changed. May allocate; never
    /// blocks. A failure to send ends the session.
    ///
    /// Satisfies: F-10, DS-10
    pub fn set_driving_restricted(&mut self, restricted: bool) {
        let controls = &mut self.services.controls;
        if controls.restricted != restricted {
            controls.restricted = restricted;
            let channel = controls.driving_channel;
            self.send_change(channel, DRIVING_STATUS);
        }
    }

    /// Sends the new value of the sensor `kind` on the `channel` that
    /// subscribed to it, if any, unless the session is ending.
    fn send_change(&mut self, channel: Option<u8>, kind: i32) {
        if matches!(self.state, Step::Closing | Step::Closed) {
            return;
        }
        if let Some(channel) = channel
            && let Err(reason) = self.send_sensor(channel, kind)
        {
            self.close(reason);
        }
    }

    /// Returns the open touch channel and its size.
    fn touchscreen(&self) -> Option<(u8, TouchConfig)> {
        // The first entry of an ID is the advertised one.
        self.open_channels
            .iter()
            .find_map(|&id| match self.service_kind(id) {
                Some(ServiceKind::Touch(config)) => Some((id, config)),
                _ => None,
            })
    }

    /// Microseconds from the start of the engine to `now`, the time of an
    /// input report.
    fn since_start(&self, now: Instant) -> u64 {
        let elapsed = now.saturating_duration_since(self.started).as_micros();
        u64::try_from(elapsed).unwrap_or(u64::MAX)
    }

    /// Handles a message of the phone on the touch `channel`, of `len` bytes.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    pub(super) fn on_input(&mut self, channel: u8, id: u16, len: usize) -> Result<(), CloseReason> {
        if id != KEY_BINDING_REQUEST {
            self.ignore(channel, id, len);
            return Ok(());
        }
        // Every offered key is sent whether the phone asks for it or not.
        let response = StatusResponse { status: SUCCESS };
        self.send_service(channel, KEY_BINDING_RESPONSE, &response.encode_to_vec())
    }

    /// Handles a message of the phone on the sensor `channel`.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    ///
    /// Satisfies: F-10, Q-01, DS-10
    pub(super) fn on_sensor(
        &mut self,
        channel: u8,
        id: u16,
        body: &[u8],
    ) -> Result<(), CloseReason> {
        let kind = match id {
            SENSOR_REQUEST => Some(decode::<SensorRequest>(id, body)?.kind),
            _ => None,
        };
        let Some(kind @ (NIGHT_MODE | DRIVING_STATUS)) = kind else {
            self.ignore(channel, id, body.len());
            return Ok(());
        };
        let controls = &mut self.services.controls;
        if kind == NIGHT_MODE {
            controls.night_channel = Some(channel);
        } else {
            controls.driving_channel = Some(channel);
        }
        let response = StatusResponse { status: SUCCESS };
        self.send_service(channel, SENSOR_RESPONSE, &response.encode_to_vec())?;
        self.send_sensor(channel, kind)
    }

    /// Sends the current value of the offered sensor `kind`.
    ///
    /// # Errors
    ///
    /// The reason to close the session.
    fn send_sensor(&mut self, channel: u8, kind: i32) -> Result<(), CloseReason> {
        let mut batch = SensorBatch::default();
        if kind == NIGHT_MODE {
            batch.night_mode.push(NightMode {
                night: Some(self.services.controls.night),
            });
        } else {
            let restrictions = if self.services.controls.restricted {
                FULLY_RESTRICTED
            } else {
                UNRESTRICTED
            };
            batch.driving_status.push(DrivingStatus { restrictions });
        }
        self.send_service(channel, SENSOR_BATCH, &batch.encode_to_vec())
    }
}
