//! Tests of the vehicle sensors.
//!
//! Responsibilities: their descriptors, subscriptions and values.
//!
//! Does not own: night mode and driving status (see `input`) or the stand-ins
//! (see `common`).
//!
//! Dependencies: `aa-core` only.
//!
//! Constraints: no I/O.

mod common;

use aa_core::{Gear, HeadUnit, Limits, Location, SendError, SensorKind, SensorValue, Service};
use common::{DISCOVERY_REQUEST, HANDSHAKE_DONE, VERSION_OK, engine_at, frame, now, running, sent};

/// Channel of the sensor service in these tests.
const SENSORS: u8 = 1;
/// The vehicle sensors of these tests.
const KINDS: [SensorKind; 6] = [
    SensorKind::Location,
    SensorKind::Speed,
    SensorKind::Odometer,
    SensorKind::Fuel,
    SensorKind::ParkingBrake,
    SensorKind::Gear,
];

/// Returns a sensor service with every vehicle sensor.
fn service() -> Vec<Service> {
    vec![Service::sensors(SENSORS).with_vehicle_sensors(&KINDS)]
}

/// Returns the subscription to the sensor of type `kind`.
fn request(kind: u8) -> Vec<u8> {
    frame(SENSORS, 0x8001, &[0x08, kind, 0x10, 0x00])
}

/// The discovery response lists the vehicle sensors after the two that every
/// head unit has.
///
/// Test case: TC-280
/// Verifies: F-15, F-06
#[test]
fn vehicle_sensors_are_described() {
    let mut head_unit = HeadUnit::default();
    head_unit.services = vec![Service::sensors(SENSORS).with_vehicle_sensors(&[SensorKind::Speed])];
    let mut engine = engine_at(Limits::default(), head_unit, now());
    engine.receive(&VERSION_OK, now());
    engine.receive(&HANDSHAKE_DONE, now());
    sent(&mut engine);
    engine.receive(&DISCOVERY_REQUEST, now());
    let response = sent(&mut engine).concat();
    let entry = [
        0x0a, 0x10, 0x08, 0x01, 0x12, 0x0c, 0x0a, 0x02, 0x08, 0x0d, 0x0a, 0x02, 0x08, 0x0a, 0x0a,
        0x02, 0x08, 0x03,
    ];
    assert!(
        response.windows(entry.len()).any(|window| window == entry),
        "{response:?}"
    );
}

/// A subscription is answered with the current value, and each new value
/// follows. A value set before the subscription is kept.
///
/// Test case: TC-281
/// Verifies: F-15
#[test]
fn values_follow_a_subscription() {
    let mut engine = running(Limits::default(), service());
    engine
        .set_sensor(SensorValue::Speed { mm_per_s: 1000 })
        .expect("offered");
    assert!(sent(&mut engine).is_empty());

    engine.receive(&request(3), now());
    assert_eq!(
        sent(&mut engine),
        [
            frame(SENSORS, 0x8002, &[0x08, 0x00]),
            frame(SENSORS, 0x8003, &[0x1a, 0x03, 0x08, 0xe8, 0x07]),
        ]
    );
    engine
        .set_sensor(SensorValue::Speed { mm_per_s: 1000 })
        .expect("offered");
    assert!(sent(&mut engine).is_empty(), "unchanged");

    // A subscription without a value yet is only answered.
    engine.receive(&request(7), now());
    assert_eq!(sent(&mut engine), [frame(SENSORS, 0x8002, &[0x08, 0x00])]);

    let cases: [(u8, SensorValue, &[u8]); 5] = [
        (
            7,
            SensorValue::ParkingBrake(true),
            &[0x3a, 0x02, 0x08, 0x01],
        ),
        (8, SensorValue::Gear(Gear::Park), &[0x42, 0x02, 0x08, 0x65]),
        (
            5,
            SensorValue::Odometer { hectometres: 12345 },
            &[0x2a, 0x03, 0x08, 0xb9, 0x60],
        ),
        (
            6,
            SensorValue::Fuel {
                level_percent: Some(50),
                range_km: Some(300),
            },
            &[0x32, 0x05, 0x08, 0x32, 0x10, 0xac, 0x02],
        ),
        (
            1,
            SensorValue::Location(Location::new(1, -1)),
            &[
                0x0a, 0x0d, 0x10, 0x01, 0x18, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
                0x01,
            ],
        ),
    ];
    for (kind, value, batch) in cases {
        engine.receive(&request(kind), now());
        sent(&mut engine);
        engine.set_sensor(value).expect("offered");
        assert_eq!(
            sent(&mut engine),
            [frame(SENSORS, 0x8003, batch)],
            "{value:?}"
        );
    }
}

/// A sensor that the service does not offer is refused, and a subscription to
/// it is not answered.
///
/// Test case: TC-282
/// Verifies: F-15, Q-01
#[test]
fn unoffered_sensor_is_refused() {
    let mut engine = running(Limits::default(), vec![Service::sensors(SENSORS)]);
    assert_eq!(
        engine.set_sensor(SensorValue::ParkingBrake(true)),
        Err(SendError::SensorNotOffered)
    );
    engine.receive(&request(7), now());
    assert!(sent(&mut engine).is_empty());
}

/// A value outside its range is refused. A position is sent each time it is
/// set, also unchanged, and printing it shows no coordinates.
///
/// Test case: TC-283
/// Verifies: F-15, Q-01, Q-04
#[test]
fn positions_are_checked_repeated_and_not_printed() {
    let mut engine = running(Limits::default(), service());
    let full = SensorValue::Fuel {
        level_percent: Some(101),
        range_km: None,
    };
    for wrong in [
        full,
        SensorValue::Location(Location::new(900_000_001, 0)),
        SensorValue::Location(Location::new(0, -1_800_000_001)),
    ] {
        assert_eq!(engine.set_sensor(wrong), Err(SendError::InvalidSensor));
    }

    engine.receive(&request(1), now());
    sent(&mut engine);
    let place = SensorValue::Location(Location::new(488_584_000, 22_945_000));
    for _ in 0..2 {
        engine.set_sensor(place).expect("offered");
        assert_eq!(sent(&mut engine).len(), 1);
    }
    let printed = format!("{place:?}");
    assert!(
        !printed.contains("488584000") && !printed.contains("22945000"),
        "{printed}"
    );

    // Only the first service of a number is advertised.
    let mut second = running(
        Limits::default(),
        vec![Service::sensors(SENSORS), service()[0]],
    );
    assert_eq!(second.set_sensor(place), Err(SendError::SensorNotOffered));
}

/// A withdrawn value is not sent to a later subscription, and setting it again
/// is news.
///
/// Test case: TC-288
/// Verifies: F-15
#[test]
fn a_withdrawn_value_is_forgotten() {
    let mut engine = running(Limits::default(), service());
    let speed = SensorValue::Speed { mm_per_s: 1000 };
    engine.set_sensor(speed).expect("offered");
    engine.clear_sensor(SensorKind::Speed);
    engine.receive(&request(3), now());
    assert_eq!(sent(&mut engine), [frame(SENSORS, 0x8002, &[0x08, 0x00])]);

    engine.set_sensor(speed).expect("offered");
    engine.clear_sensor(SensorKind::Speed);
    engine.set_sensor(speed).expect("offered");
    assert_eq!(sent(&mut engine).len(), 2);
}

/// A closed sensor channel drops its subscriptions.
///
/// Test case: TC-295
/// Verifies: F-15
#[test]
fn a_closed_sensor_channel_drops_subscriptions() {
    let mut engine = running(Limits::default(), service());
    engine.receive(&request(3), now());
    sent(&mut engine);
    let mut close = frame(SENSORS, 9, &[]);
    // Message 9 with the control flag.
    close[1] = 0x0F;
    engine.receive(&close, now());
    engine
        .set_sensor(SensorValue::Speed { mm_per_s: 1000 })
        .expect("offered");
    assert_eq!(sent(&mut engine), Vec::<Vec<u8>>::new());
}
