//! The vehicle sensors that a head unit can offer to the phone.
//!
//! Responsibilities: which sensors there are and what their values hold.
//!
//! Does not own: encoding or sending them (see the engine), or reading them
//! from a vehicle.
//!
//! Dependencies: the standard library only.
//!
//! Constraints: plain data, no I/O. The sensor types and the fields of their
//! values are those of LIVI at `85a9bd2`, `sensor.proto`; unverified.
//! Based on LIVI by Lasse Heitgres (<https://github.com/f-io/LIVI>). The
//! source states no ranges or sign rules; those below are unverified.

use std::fmt;

/// Highest latitude, 90 degrees, in units of 10⁻⁷ degree.
const MAX_LATITUDE_E7: u32 = 900_000_000;
/// Highest longitude, 180 degrees, in units of 10⁻⁷ degree.
const MAX_LONGITUDE_E7: u32 = 1_800_000_000;
/// A full tank or battery.
const MAX_PERCENT: u8 = 100;

/// A sensor of the vehicle. Its number is the sensor type of the protocol.
///
/// Plain data: `Copy`, `Send` and `Sync`.
///
/// Satisfies: F-15
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SensorKind {
    /// Position from a satellite receiver.
    Location = 1,
    /// Speed of the vehicle.
    Speed = 3,
    /// Distance driven.
    Odometer = 5,
    /// Fuel or charge that is left.
    Fuel = 6,
    /// Parking brake.
    ParkingBrake = 7,
    /// Selected gear.
    Gear = 8,
}

/// A position. Holds personal data, so printing it shows no field.
///
/// Plain data: `Copy`, `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use aa_core::Location;
///
/// // 48.8584 degrees north, 2.2945 degrees east.
/// let mut place = Location::new(488_584_000, 22_945_000);
/// place.accuracy_mm = Some(5_000);
/// assert_eq!(place.altitude_cm, None);
/// ```
///
/// Satisfies: F-15
#[derive(Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Location {
    /// Latitude in units of 10⁻⁷ degree, north positive, -90 to 90 degrees.
    pub latitude_e7: i32,
    /// Longitude in units of 10⁻⁷ degree, east positive, -180 to 180 degrees.
    pub longitude_e7: i32,
    /// Accuracy of the position, in millimetres.
    pub accuracy_mm: Option<u32>,
    /// Altitude, in centimetres.
    pub altitude_cm: Option<i32>,
    /// Speed over ground, in millimetres per second, 0 or more. That the phone
    /// reads this unit is unverified.
    pub speed_mm_per_s: Option<i32>,
    /// Direction of travel in units of 10⁻⁶ degree, clockwise from north, 0 to
    /// below 360 degrees.
    pub bearing_e6: Option<i32>,
}

impl fmt::Debug for Location {
    /// Writes the name of the type only: a position is personal data.
    ///
    /// # Errors
    ///
    /// Those of the formatter.
    ///
    /// Satisfies: Q-04
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Location(..)")
    }
}

impl Location {
    /// Returns the position without accuracy, altitude, speed or direction.
    ///
    /// Satisfies: F-15
    #[must_use]
    pub fn new(latitude_e7: i32, longitude_e7: i32) -> Self {
        Self {
            latitude_e7,
            longitude_e7,
            accuracy_mm: None,
            altitude_cm: None,
            speed_mm_per_s: None,
            bearing_e6: None,
        }
    }
}

/// A selected gear, with the numbers of the protocol.
///
/// Plain data: `Copy`, `Send` and `Sync`.
///
/// Satisfies: F-15
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Gear {
    /// Neutral.
    Neutral = 0,
    /// First gear.
    First = 1,
    /// Second gear.
    Second = 2,
    /// Third gear.
    Third = 3,
    /// Fourth gear.
    Fourth = 4,
    /// Fifth gear.
    Fifth = 5,
    /// Sixth gear.
    Sixth = 6,
    /// Seventh gear.
    Seventh = 7,
    /// Eighth gear.
    Eighth = 8,
    /// Ninth gear.
    Ninth = 9,
    /// Tenth gear.
    Tenth = 10,
    /// Drive of an automatic gearbox.
    Drive = 100,
    /// Park.
    Park = 101,
    /// Reverse.
    Reverse = 102,
}

/// The value of a sensor, for
/// [`Engine::set_sensor`](crate::Engine::set_sensor).
///
/// Plain data: `Copy`, `Send` and `Sync`.
///
/// Satisfies: F-15
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SensorValue {
    /// Where the vehicle is.
    Location(Location),
    /// How fast it moves.
    Speed {
        /// Millimetres per second, negative when reversing.
        mm_per_s: i32,
    },
    /// How far it has been driven.
    Odometer {
        /// Units of 100 metres.
        hectometres: i32,
    },
    /// What is left to drive on.
    Fuel {
        /// Tank or battery level, 0 to 100.
        level_percent: Option<u8>,
        /// Distance it lasts, in kilometres.
        range_km: Option<u32>,
    },
    /// Whether the parking brake is engaged.
    ParkingBrake(bool),
    /// The selected gear.
    Gear(Gear),
}

impl SensorValue {
    /// Says whether the position and the level are in their ranges.
    pub(crate) fn is_valid(&self) -> bool {
        match self {
            Self::Location(place) => {
                place.latitude_e7.unsigned_abs() <= MAX_LATITUDE_E7
                    && place.longitude_e7.unsigned_abs() <= MAX_LONGITUDE_E7
            }
            Self::Fuel { level_percent, .. } => {
                level_percent.is_none_or(|level| level <= MAX_PERCENT)
            }
            _ => true,
        }
    }

    /// Returns the sensor that has this value.
    ///
    /// Satisfies: F-15
    #[must_use]
    pub fn kind(&self) -> SensorKind {
        match self {
            Self::Location(_) => SensorKind::Location,
            Self::Speed { .. } => SensorKind::Speed,
            Self::Odometer { .. } => SensorKind::Odometer,
            Self::Fuel { .. } => SensorKind::Fuel,
            Self::ParkingBrake(_) => SensorKind::ParkingBrake,
            Self::Gear(_) => SensorKind::Gear,
        }
    }
}
