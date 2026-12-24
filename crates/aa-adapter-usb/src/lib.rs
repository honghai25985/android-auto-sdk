//! `aa-adapter-usb`: the USB adapter for Android Auto.
//!
//! Responsibilities: Android Open Accessory (AOA) negotiation, which asks a
//! phone to enter accessory mode.
//!
//! Does not own: device discovery or bulk transfer (neither exists yet),
//! protocol parsing or reconnection policy.
//!
//! Dependencies: `aa-platform` and the standard library.
//!
//! Constraints: blocking calls; no async runtime; no `unsafe`.

#![forbid(unsafe_code)]

mod aoa;

pub use aoa::{AccessoryIdentity, AoaError, ControlIo, start_accessory};
