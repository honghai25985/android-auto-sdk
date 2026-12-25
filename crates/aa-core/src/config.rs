//! What the head unit tells the phone about itself.
//!
//! Responsibilities: the identity strings, the services the caller offers and
//! what each service tells the phone about itself.
//!
//! Does not own: encoding them or running the services (see the engine).
//!
//! Dependencies: the standard library and the sensor kinds of `vehicle`.
//!
//! Constraints: plain data, no I/O.

use crate::SensorKind;

/// Default of the identity texts that name the product.
const DEFAULT_NAME: &str = "aa-lib";
/// Default of the identity texts that name a model.
const DEFAULT_MODEL: &str = "head unit";
/// Default model year: the year the project started.
const DEFAULT_MODEL_YEAR: &str = "2026";
/// Default vehicle identifier and software build, which carry no information.
const DEFAULT_NUMBER: &str = "1";

/// A service that the head unit offers to the phone. Its `kind` says whether
/// the engine or the caller runs its protocol.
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
    /// What the service does.
    pub kind: ServiceKind,
    /// Vehicle sensors of a sensor service.
    pub(crate) vehicle_sensors: &'static [SensorKind],
}

impl Service {
    /// Returns the service with number `id` whose protocol the caller runs:
    /// its messages reach the caller unchanged. An `id` of 0, the control
    /// channel, is not advertised.
    ///
    /// Satisfies: F-06
    #[must_use]
    pub fn new(id: u8) -> Self {
        Self {
            id,
            kind: ServiceKind::Opaque,
            vehicle_sensors: &[],
        }
    }

    /// Returns a video output of `config` with number `id`. The engine runs
    /// its protocol.
    ///
    /// Satisfies: F-08, F-06
    #[must_use]
    pub fn video(id: u8, config: VideoConfig) -> Self {
        Self {
            id,
            kind: ServiceKind::Video(config),
            vehicle_sensors: &[],
        }
    }
}

impl Service {
    /// Returns a touchscreen of `width` by `height` pixels, both above 0, with
    /// number `id`. Give it the size of the video, so that the phone maps a
    /// touch to what it shows. The engine runs its protocol.
    ///
    /// Satisfies: F-09, F-06
    #[must_use]
    pub fn touch(id: u8, width: u16, height: u16) -> Self {
        Self {
            id,
            kind: ServiceKind::Touch(TouchConfig {
                width,
                height,
                keys: &[],
            }),
            vehicle_sensors: &[],
        }
    }

    /// Returns this input service with `keys`, the buttons and the knob of the
    /// head unit, which the engine then offers to the phone. Send them with
    /// [`Engine::send_key`](crate::Engine::send_key) and
    /// [`Engine::send_rotary`](crate::Engine::send_rotary). A service of
    /// another kind is returned unchanged. The list is `'static` so that a
    /// [`Service`] stays `Copy`; a head unit knows its buttons when it is built.
    ///
    /// Satisfies: F-14, F-06
    #[must_use]
    pub fn with_keys(mut self, keys: &'static [Key]) -> Self {
        if let ServiceKind::Touch(config) = &mut self.kind {
            config.keys = keys;
        }
        self
    }

    /// Returns the sensor service with number `id`, which gives the phone the
    /// driving status and night mode. The engine runs its protocol; set the
    /// values with [`Engine::set_driving_restricted`](crate::Engine::set_driving_restricted)
    /// and [`Engine::set_night_mode`](crate::Engine::set_night_mode).
    ///
    /// Satisfies: F-10, F-06
    #[must_use]
    pub fn sensors(id: u8) -> Self {
        Self {
            id,
            kind: ServiceKind::Sensors,
            vehicle_sensors: &[],
        }
    }

    /// Returns this sensor service with the sensors that the vehicle can
    /// supply, besides driving status and night mode. Set their values with
    /// [`Engine::set_sensor`](crate::Engine::set_sensor). A service of another
    /// kind is returned unchanged.
    ///
    /// Satisfies: F-15, F-06
    #[must_use]
    pub fn with_vehicle_sensors(mut self, sensors: &'static [SensorKind]) -> Self {
        if self.kind == ServiceKind::Sensors {
            self.vehicle_sensors = sensors;
        }
        self
    }

    /// Returns the audio output of `stream` with number `id`.
    ///
    /// Satisfies: F-06
    #[must_use]
    pub fn audio(id: u8, stream: AudioStream) -> Self {
        Self {
            id,
            kind: ServiceKind::Audio(stream),
            vehicle_sensors: &[],
        }
    }

    /// Returns the microphone with number `id`.
    ///
    /// Satisfies: F-06
    #[must_use]
    pub fn microphone(id: u8) -> Self {
        Self {
            id,
            kind: ServiceKind::Microphone,
            vehicle_sensors: &[],
        }
    }
}

/// The input service: the size of the touchscreen, in pixels, and the keys.
///
/// Plain data: `Copy`, `Send` and `Sync`.
///
/// Satisfies: F-09, F-14
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct TouchConfig {
    /// Width, in pixels.
    pub width: u16,
    /// Height, in pixels.
    pub height: u16,
    /// Buttons and knob of the head unit, none by default.
    pub keys: &'static [Key],
}

/// A button or the knob of the head unit. Its number is the key code of the
/// protocol, which is Android's (LIVI at `85a9bd2`, `media.proto`; aasdk at
/// `046b3b3`, `ButtonCodeEnum.proto`). A phone has acted on home, select, an
/// arrow and the knob; the others are unverified.
///
/// Plain data: `Copy`, `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use aa_core::{Key, Service};
///
/// let input = Service::touch(3, 800, 480).with_keys(&[Key::Home, Key::Back]);
/// # assert_eq!(input.id, 3);
/// ```
///
/// Satisfies: F-14
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Key {
    /// Home screen.
    Home = 3,
    /// Back.
    Back = 4,
    /// Move up.
    Up = 19,
    /// Move down.
    Down = 20,
    /// Move left.
    Left = 21,
    /// Move right.
    Right = 22,
    /// Choose what has the focus.
    Select = 23,
    /// Play or pause the media.
    PlayPause = 85,
    /// Next track.
    Next = 87,
    /// Previous track.
    Previous = 88,
    /// The knob, which is turned rather than pressed.
    Rotary = 65536,
}

/// What a [`Service`] does, and so who runs its protocol.
///
/// Plain data: `Copy`, `Send` and `Sync`.
///
/// Satisfies: F-06, F-08
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ServiceKind {
    /// The caller runs it; it has no descriptor.
    Opaque,
    /// Video output.
    Video(VideoConfig),
    /// Touch input.
    Touch(TouchConfig),
    /// Driving status and night mode.
    Sensors,
    /// An audio output, whose audio the caller plays.
    Audio(AudioStream),
    /// A microphone, which the caller records when the phone opens it.
    Microphone,
}

/// What an audio output plays.
///
/// Plain data: `Copy`, `Send` and `Sync`.
///
/// Satisfies: F-06
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum AudioStream {
    /// Music and other media.
    Media,
    /// Spoken guidance.
    Speech,
    /// System sounds.
    System,
}

/// Samples a second of media. The audio formats come from LIVI at `85a9bd2`
/// (`livi-aa-stack/src/discovery.rs`) and openauto at `aa90412`
/// (`ServiceFactory.cpp`); unverified.
const MEDIA_RATE_HZ: u32 = 48_000;
/// Samples a second of speech and system sounds.
const VOICE_RATE_HZ: u32 = 16_000;

/// Samples a second of the microphone's sound, which is mono and signed 16-bit
/// little-endian (unverified). The rate comes from the sources named for the
/// audio formats above.
///
/// Satisfies: F-12
pub const MICROPHONE_RATE_HZ: u32 = 16_000;

impl AudioStream {
    /// Returns the samples a second of this stream. Samples are signed 16-bit,
    /// little-endian (unverified).
    ///
    /// Satisfies: F-11
    ///
    /// # Examples
    ///
    /// ```
    /// assert_eq!(aa_core::AudioStream::Media.sample_rate_hz(), 48_000);
    /// ```
    #[must_use]
    pub const fn sample_rate_hz(self) -> u32 {
        match self {
            Self::Media => MEDIA_RATE_HZ,
            Self::Speech | Self::System => VOICE_RATE_HZ,
        }
    }

    /// Returns the channels of this stream: 2, interleaved, for media and 1
    /// otherwise.
    ///
    /// Satisfies: F-11
    ///
    /// # Examples
    ///
    /// ```
    /// assert_eq!(aa_core::AudioStream::Speech.channels(), 1);
    /// ```
    #[must_use]
    pub const fn channels(self) -> u32 {
        match self {
            Self::Media => 2,
            Self::Speech | Self::System => 1,
        }
    }
}

/// Size of the video the phone is asked for.
///
/// Satisfies: F-08
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Resolution {
    /// 800 by 480 pixels.
    R800x480,
    /// 1280 by 720 pixels.
    R1280x720,
    /// 1920 by 1080 pixels.
    R1920x1080,
}

impl Resolution {
    /// Returns width and height, in pixels.
    ///
    /// Satisfies: F-08, F-09
    #[must_use]
    pub fn size(self) -> (u16, u16) {
        match self {
            Self::R800x480 => (800, 480),
            Self::R1280x720 => (1280, 720),
            Self::R1920x1080 => (1920, 1080),
        }
    }
}

/// Frames per second of the video the phone is asked for.
///
/// Satisfies: F-08
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FrameRate {
    /// 30 frames per second.
    Fps30,
    /// 60 frames per second.
    Fps60,
}

/// The video that a head unit asks for. The codec is H.264 baseline.
///
/// Plain data: `Copy`, `Send` and `Sync`.
///
/// # Examples
///
/// ```
/// use aa_core::{FrameRate, Resolution, VideoConfig};
///
/// let video = VideoConfig::new(Resolution::R800x480, FrameRate::Fps30, 140);
/// assert_eq!(video.resolution.size(), (800, 480));
/// ```
///
/// Satisfies: F-08, DS-10
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct VideoConfig {
    /// Size of the video.
    pub resolution: Resolution,
    /// Frames per second.
    pub frame_rate: FrameRate,
    /// Pixel density of the display, in dots per inch; the phone sizes its
    /// user interface by it.
    pub density_dpi: u16,
}

impl VideoConfig {
    /// Returns a video of `resolution` at `frame_rate` for a display of
    /// `density_dpi` dots per inch.
    ///
    /// Satisfies: F-08
    #[must_use]
    pub fn new(resolution: Resolution, frame_rate: FrameRate, density_dpi: u16) -> Self {
        Self {
            resolution,
            frame_rate,
            density_dpi,
        }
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
