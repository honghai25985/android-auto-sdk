//! Tests of the touch and sensor services.
//!
//! Responsibilities: their descriptors, the channel messages and what the
//! caller may send.
//!
//! Does not own: the stand-ins (see `common`).
//!
//! Dependencies: `aa-core` only.
//!
//! Constraints: no I/O.

mod common;

use std::time::Duration;

use aa_core::{Event, HeadUnit, Key, Limits, SendError, Service, TouchAction, TouchPointer};
use common::{
    DISCOVERY_REQUEST, HANDSHAKE_DONE, VERSION_OK, engine_at, events, frame, now, running, sent,
};

/// Channel of the touch service in these tests.
const TOUCH: u8 = 3;
/// Channel of the sensor service in these tests.
const SENSORS: u8 = 1;
/// Request of the phone for driving status (sensor type 13).
const DRIVING_STATUS: [u8; 4] = [0x08, 0x0d, 0x10, 0x00];
/// Request of the phone for night mode (sensor type 10).
const NIGHT_MODE: [u8; 4] = [0x08, 0x0a, 0x10, 0x00];

/// Returns both services of these tests.
fn services() -> Vec<Service> {
    vec![Service::sensors(SENSORS), Service::touch(TOUCH, 800, 480)]
}

/// Returns a pointer at `x`, `y`.
fn pointer(x: u16, y: u16) -> TouchPointer {
    TouchPointer::new(0, x, y)
}

/// The service discovery response describes the touchscreen and the sensors.
///
/// Test case: TC-180
/// Verifies: F-09, F-10, F-06
#[test]
fn touch_and_sensors_are_described() {
    let mut head_unit = HeadUnit::default();
    head_unit.services = services();
    let mut engine = engine_at(Limits::default(), head_unit, now());
    engine.receive(&VERSION_OK, now());
    engine.receive(&HANDSHAKE_DONE, now());
    sent(&mut engine);
    engine.receive(&DISCOVERY_REQUEST, now());
    let response = sent(&mut engine).concat();
    let sensors = [
        0x0a, 0x0c, 0x08, 0x01, 0x12, 0x08, 0x0a, 0x02, 0x08, 0x0d, 0x0a, 0x02, 0x08, 0x0a,
    ];
    let touch = [
        0x0a, 0x0c, 0x08, 0x03, 0x22, 0x08, 0x12, 0x06, 0x08, 0xa0, 0x06, 0x10, 0xe0, 0x03,
    ];
    for entry in [sensors, touch] {
        assert!(
            response.windows(entry.len()).any(|window| window == entry),
            "{response:?}"
        );
    }
}

/// A touch leaves as an input report with the time since the session started.
///
/// Test case: TC-181
/// Verifies: F-09
#[test]
fn touch_is_sent_with_its_time() {
    let mut engine = running(Limits::default(), services());
    // `running` started the engine just now, so the time is at least 1 ms.
    let later = now() + Duration::from_millis(1);
    engine
        .send_touch(TouchAction::Down, 0, &[pointer(10, 20)], later)
        .expect("touch");
    let frames = sent(&mut engine);
    assert_eq!(frames.len(), 1);
    // Header, the stand-in's `E`, message ID 0x8001, then the timestamp.
    assert_eq!(frames[0][..2], [TOUCH, 0x0B]);
    assert_eq!(frames[0][5..7], [0x80, 0x01]);
    assert_eq!(frames[0][7], 0x08);
    let event = [
        0x1a, 0x0c, 0x0a, 0x06, 0x08, 0x0a, 0x10, 0x14, 0x18, 0x00, 0x10, 0x00, 0x18, 0x00,
    ];
    assert!(frames[0].ends_with(&event), "{:?}", frames[0]);
}

/// A touch outside the advertised size, without pointers, with too many or
/// with an action index past them is refused and nothing is sent.
///
/// Test case: TC-182
/// Verifies: F-09, Q-01
#[test]
fn invalid_touch_is_refused() {
    let mut engine = running(Limits::default(), services());
    let many = [pointer(1, 1); 11];
    for (index, pointers) in [
        (0, [pointer(800, 0)].as_slice()),
        (0, &[pointer(0, 480)]),
        (0, &[]),
        (1, &[pointer(1, 1)]),
        (0, &many),
    ] {
        assert_eq!(
            engine.send_touch(TouchAction::Move, index, pointers, now()),
            Err(SendError::InvalidTouch)
        );
    }
    assert_eq!(sent(&mut engine), Vec::<Vec<u8>>::new());
    assert_eq!(events(&mut engine), []);
}

/// Without an open touch channel there is nowhere to send a touch.
///
/// Test case: TC-183
/// Verifies: F-09
#[test]
fn touch_needs_an_open_channel() {
    let mut engine = running(Limits::default(), vec![Service::sensors(SENSORS)]);
    assert_eq!(
        engine.send_touch(TouchAction::Down, 0, &[pointer(1, 1)], now()),
        Err(SendError::ChannelNotOpen)
    );
}

/// A key binding request of the phone is accepted.
///
/// Test case: TC-184
/// Verifies: F-09
#[test]
fn key_binding_is_accepted() {
    let mut engine = running(Limits::default(), services());
    engine.receive(&frame(TOUCH, 0x8002, &[]), now());
    assert_eq!(sent(&mut engine), [frame(TOUCH, 0x8003, &[0x08, 0x00])]);
}

/// A subscription to driving status is answered and reports no restriction.
///
/// Test case: TC-185
/// Verifies: F-10
#[test]
fn driving_status_is_unrestricted() {
    let mut engine = running(Limits::default(), services());
    engine.receive(&frame(SENSORS, 0x8001, &DRIVING_STATUS), now());
    assert_eq!(
        sent(&mut engine),
        [
            frame(SENSORS, 0x8002, &[0x08, 0x00]),
            frame(SENSORS, 0x8003, &[0x6a, 0x02, 0x08, 0x00]),
        ]
    );
}

/// Night mode is sent on subscription and on each change after it, and not
/// before the phone subscribed.
///
/// Test case: TC-186
/// Verifies: F-10
#[test]
fn night_mode_follows_the_caller() {
    let mut engine = running(Limits::default(), services());
    engine.set_night_mode(true);
    assert_eq!(sent(&mut engine), Vec::<Vec<u8>>::new());
    engine.receive(&frame(SENSORS, 0x8001, &NIGHT_MODE), now());
    assert_eq!(
        sent(&mut engine),
        [
            frame(SENSORS, 0x8002, &[0x08, 0x00]),
            frame(SENSORS, 0x8003, &[0x52, 0x02, 0x08, 0x01]),
        ]
    );
    engine.set_night_mode(true);
    assert_eq!(sent(&mut engine), Vec::<Vec<u8>>::new());
    engine.set_night_mode(false);
    assert_eq!(
        sent(&mut engine),
        [frame(SENSORS, 0x8003, &[0x52, 0x02, 0x08, 0x00])]
    );
}

/// A subscription to a sensor that was not offered is not answered.
///
/// Test case: TC-187
/// Verifies: F-10, Q-01
#[test]
fn other_sensor_is_not_answered() {
    let mut engine = running(Limits::default(), services());
    engine.receive(&frame(SENSORS, 0x8001, &[0x08, 0x01, 0x10, 0x00]), now());
    assert_eq!(sent(&mut engine), Vec::<Vec<u8>>::new());
    assert_eq!(
        events(&mut engine),
        [Event::Unhandled {
            channel: SENSORS,
            id: 0x8001,
            len: 4
        }]
    );
}

/// The caller's driving restriction reaches a subscribed phone, at once and on
/// each change.
///
/// Test case: TC-188
/// Verifies: F-10
#[test]
fn driving_restriction_follows_the_caller() {
    let mut engine = running(Limits::default(), services());
    engine.set_driving_restricted(true);
    assert_eq!(sent(&mut engine), Vec::<Vec<u8>>::new());
    engine.receive(&frame(SENSORS, 0x8001, &DRIVING_STATUS), now());
    assert_eq!(
        sent(&mut engine)[1..],
        [frame(SENSORS, 0x8003, &[0x6a, 0x02, 0x08, 0x1f])]
    );
    engine.set_driving_restricted(true);
    assert_eq!(sent(&mut engine), Vec::<Vec<u8>>::new());
    engine.set_driving_restricted(false);
    assert_eq!(
        sent(&mut engine),
        [frame(SENSORS, 0x8003, &[0x6a, 0x02, 0x08, 0x00])]
    );
}

/// Only the first service of a number counts, as in the discovery response, so
/// no touch leaves on the channel of another kind of service.
///
/// Test case: TC-189
/// Verifies: F-09, F-06
#[test]
fn touch_ignores_a_repeated_service_number() {
    let services = vec![Service::new(TOUCH), Service::touch(TOUCH, 800, 480)];
    let mut engine = running(Limits::default(), services);
    assert_eq!(
        engine.send_touch(TouchAction::Down, 0, &[pointer(1, 1)], now()),
        Err(SendError::ChannelNotOpen)
    );
}

/// The keys of these tests.
const KEYS: [Key; 3] = [Key::Home, Key::Back, Key::Rotary];

/// Returns an input service that offers `KEYS`.
fn with_keys() -> Vec<Service> {
    vec![Service::touch(TOUCH, 800, 480).with_keys(&KEYS)]
}

/// The discovery response lists the codes of the offered keys with the
/// touchscreen.
///
/// Test case: TC-271
/// Verifies: F-14, F-06
#[test]
fn offered_keys_are_described() {
    let mut head_unit = HeadUnit::default();
    head_unit.services = vec![Service::touch(TOUCH, 800, 480).with_keys(&[Key::Home, Key::Back])];
    let mut engine = engine_at(Limits::default(), head_unit, now());
    engine.receive(&VERSION_OK, now());
    engine.receive(&HANDSHAKE_DONE, now());
    sent(&mut engine);
    engine.receive(&DISCOVERY_REQUEST, now());
    let response = sent(&mut engine).concat();
    let entry = [
        0x0a, 0x10, 0x08, 0x03, 0x22, 0x0c, 0x0a, 0x02, 0x03, 0x04, 0x12, 0x06, 0x08, 0xa0, 0x06,
        0x10, 0xe0, 0x03,
    ];
    assert!(
        response.windows(entry.len()).any(|window| window == entry),
        "{response:?}"
    );
}

/// A key and a turn of the knob leave as input reports.
///
/// Test case: TC-272
/// Verifies: F-14
#[test]
fn key_and_rotation_are_sent() {
    let mut engine = running(Limits::default(), with_keys());
    let later = now() + Duration::from_millis(1);
    engine.send_key(Key::Home, true, later).expect("key");
    let frames = sent(&mut engine);
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0][5..7], [0x80, 0x01]);
    let key = [0x22, 0x08, 0x0a, 0x06, 0x08, 0x03, 0x10, 0x01, 0x18, 0x00];
    assert!(frames[0].ends_with(&key), "{:?}", frames[0]);

    engine.send_rotary(-1, later).expect("rotation");
    let turn = [
        0x32, 0x11, 0x0a, 0x0f, 0x08, 0x80, 0x80, 0x04, 0x10, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
        0xff, 0xff, 0xff, 0x01,
    ];
    let frames = sent(&mut engine);
    assert!(frames[0].ends_with(&turn), "{:?}", frames[0]);
}

/// Only offered keys may be sent, and only once the channel is open. The knob
/// is turned with [`Engine::send_rotary`], not pressed.
///
/// Test case: TC-273
/// Verifies: F-14, Q-01
#[test]
fn unoffered_key_is_refused() {
    let mut engine = running(Limits::default(), with_keys());
    for key in [Key::Up, Key::Rotary] {
        assert_eq!(
            engine.send_key(key, true, now()),
            Err(SendError::KeyNotOffered),
            "{key:?}"
        );
    }
    let mut touch_only = running(Limits::default(), services());
    assert_eq!(
        touch_only.send_rotary(1, now()),
        Err(SendError::KeyNotOffered)
    );
    assert!(sent(&mut engine).is_empty() && sent(&mut touch_only).is_empty());

    let mut closed = running(Limits::default(), vec![Service::sensors(SENSORS)]);
    assert_eq!(
        closed.send_key(Key::Home, true, now()),
        Err(SendError::ChannelNotOpen)
    );
}
