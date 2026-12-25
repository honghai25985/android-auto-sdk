//! `aa-adapter-usb`: the USB adapter for Android Auto.
//!
//! Responsibilities: finding the phone, Android Open Accessory (AOA)
//! negotiation, which asks it to enter accessory mode, and the transport
//! interface of `aa-platform` over USB bulk transfers. [`open_accessory`] does
//! all of this, and [`recover_accessory`] resets a phone left in accessory
//! mode, such as after a failed session or an earlier run.
//!
//! Does not own: protocol parsing or reconnection policy.
//!
//! The items that are public only as test seams ([`ControlIo`], [`Bus`],
//! [`BulkIn`], [`ChunkReader`] and [`start_accessory`]) are exempt from
//! semantic versioning.
//!
//! Dependencies: `aa-platform` and `nusb`.
//!
//! Constraints: blocking calls; no async runtime; no `unsafe`.

#![forbid(unsafe_code)]

mod aoa;
mod bulk;
mod device;

pub use aoa::{AccessoryIdentity, AoaError, ControlIo, start_accessory};
pub use bulk::{BulkIn, ChunkReader};
pub use device::{
    Bus, NusbBus, ParseUsbIdError, UsbId, is_accessory, open_accessory, recover_accessory,
};
