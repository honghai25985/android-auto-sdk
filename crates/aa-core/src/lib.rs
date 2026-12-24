//! `aa-core`: the protocol core of the Android Auto receiver SDK.
//!
//! Responsibilities: protocol logic that is independent of OS, `SoC`,
//! transport and GUI. So far: an [`Engine`] that buffers inbound bytes within
//! [`Limits`] and does not parse them yet, and framing and reassembly in [`wire`].
//!
//! Does not own: I/O, transports, decoding, rendering or hardware policy.
//!
//! Dependencies: the standard library only.
//!
//! Constraints: no `unsafe` code.

#![forbid(unsafe_code)]

mod engine;

pub mod wire;

pub use engine::{CoreError, Engine, Limits};
