//! `aa-core`: the protocol core of the Android Auto receiver SDK.
//!
//! Responsibilities: protocol logic that is independent of OS, `SoC`,
//! transport and GUI. So far: an [`Engine`] that starts a session (version,
//! TLS handshake through [`Tls`], authentication complete) within [`Limits`],
//! and framing and reassembly in [`wire`].
//!
//! Does not own: I/O, transports, decoding, rendering or hardware policy.
//!
//! Dependencies: the standard library only.
//!
//! Constraints: no `unsafe` code.

#![forbid(unsafe_code)]

mod engine;
mod error;
mod limits;
mod tls;

pub mod wire;

pub use engine::{CloseReason, Engine, Event};
pub use error::CoreError;
pub use limits::Limits;
pub use tls::{Tls, TlsError};
