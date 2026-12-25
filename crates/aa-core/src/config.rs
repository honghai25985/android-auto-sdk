//! What the head unit tells the phone about itself.
//!
//! Responsibilities: the identity strings and the services the caller offers.
//!
//! Does not own: encoding them (see the engine) or implementing a service.
//!
//! Dependencies: the standard library only.
//!
//! Constraints: plain data, no I/O.

/// Default of the identity texts that name the product.
const DEFAULT_NAME: &str = "aa-lib";
/// Default of the identity texts that name a model.
const DEFAULT_MODEL: &str = "head unit";
/// Default model year: the year the project started.
const DEFAULT_MODEL_YEAR: &str = "2026";
/// Default vehicle identifier and software build, which carry no information.
const DEFAULT_NUMBER: &str = "1";

/// A service that the caller implements and offers to the phone.
///
/// Plain data: `Copy`, `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use aa_core::Service;
///
/// assert_eq!(Service::new(3).id, 3);
/// ```
///
/// Satisfies: F-06, DS-09
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// Service descriptors add fields; that must not be a breaking change.
#[non_exhaustive]
pub struct Service {
    /// Number of the service and of its channel, not 0.
    pub id: u8,
}

impl Service {
    /// Returns the service with number `id`. An `id` of 0, the control
    /// channel, is not advertised.
    ///
    /// Satisfies: F-06
    #[must_use]
    pub fn new(id: u8) -> Self {
        Self { id }
    }
}

/// Identity and services of the head unit. An empty text is left out of what
/// the phone receives.
///
/// Plain data: owns its strings; `Send` and `Sync`. Start from
/// [`HeadUnit::default`] and change its fields.
///
/// # Examples
///
/// ```
/// use aa_core::HeadUnit;
///
/// let mut head_unit = HeadUnit::default();
/// head_unit.display_name = "My car".to_owned();
/// assert!(head_unit.services.is_empty());
/// ```
///
/// Satisfies: F-06, DS-09
#[derive(Clone, Debug, PartialEq, Eq)]
// Later messages need more identity; that must not be a breaking change.
#[non_exhaustive]
pub struct HeadUnit {
    /// Maker of the vehicle.
    pub manufacturer: String,
    /// Model of the vehicle.
    pub model: String,
    /// Model year of the vehicle.
    pub model_year: String,
    /// Identifier of the vehicle.
    pub vehicle_id: String,
    /// Maker of the head unit.
    pub make: String,
    /// Model of the head unit.
    pub head_unit_model: String,
    /// Build of the head unit software.
    pub software_build: String,
    /// Version of the head unit software.
    pub software_version: String,
    /// Name the phone may show.
    pub display_name: String,
    /// Whether the driver sits on the right.
    pub right_hand_drive: bool,
    /// The services to offer; repeated IDs count once.
    pub services: Vec<Service>,
}

impl Default for HeadUnit {
    /// Returns a generic identity without services.
    fn default() -> Self {
        Self {
            manufacturer: DEFAULT_NAME.to_owned(),
            model: DEFAULT_MODEL.to_owned(),
            model_year: DEFAULT_MODEL_YEAR.to_owned(),
            vehicle_id: DEFAULT_NUMBER.to_owned(),
            make: DEFAULT_NAME.to_owned(),
            head_unit_model: DEFAULT_MODEL.to_owned(),
            software_build: DEFAULT_NUMBER.to_owned(),
            software_version: env!("CARGO_PKG_VERSION").to_owned(),
            display_name: DEFAULT_NAME.to_owned(),
            right_hand_drive: false,
            services: Vec::new(),
        }
    }
}
