//! `aa-core`: the protocol core of the Android Auto receiver SDK.
//!
//! Responsibilities: protocol logic that is independent of OS, `SoC`,
//! transport and GUI. So far: an [`Engine`] that starts a session (version,
//! TLS handshake through [`Tls`], authentication complete, service discovery
//! of a [`HeadUnit`], its channels, ping and goodbye) within [`Limits`], runs
//! the video, touch, sensor, audio and microphone services (audio and
//! microphone sound pass through the caller), and does framing and reassembly in [`wire`].
//!
//! Does not own: I/O, transports, decoding, rendering or hardware policy.
//!
//! Dependencies: `prost`.
//!
//! Constraints: no `unsafe` code.

#![forbid(unsafe_code)]

mod config;
mod engine;
mod error;
mod limits;
mod liveness;
mod messages;
mod tls;
mod transmit;
mod vehicle;

pub mod wire;

pub use config::{
    AudioStream, FrameRate, HeadUnit, Key, MICROPHONE_RATE_HZ, Resolution, Service, ServiceKind,
    TouchConfig, VideoConfig,
};
pub use engine::{AudioFocus, CloseReason, Engine, Event, SendError, TouchAction, TouchPointer};
pub use error::CoreError;
pub use limits::Limits;
pub use tls::{Tls, TlsError};
pub use vehicle::{Gear, Location, SensorKind, SensorValue};
