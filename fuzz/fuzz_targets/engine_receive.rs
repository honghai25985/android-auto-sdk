//! Fuzz target: arbitrary chunks into `Engine::receive`.
//!
//! Checks that the buffer never exceeds its limit and that each chunk is
//! appended whole or not at all.
//!
//! Responsibilities: generating the limit and the chunks.
//!
//! Does not own: parsing checks; the engine does not parse yet.
//!
//! Dependencies: `aa-core`, `libfuzzer-sys` (nightly toolchain).
//!
//! Constraints: needs a nightly toolchain and `cargo-fuzz`.

#![no_main]
#![forbid(unsafe_code)]

use aa_core::{Engine, Limits};
use libfuzzer_sys::fuzz_target;

// The limit is generated too, and kept to 16 bits: libFuzzer inputs are a few
// kilobytes, so a large limit such as the default would never be reached.
fuzz_target!(|input: (u16, Vec<Vec<u8>>)| {
    let (limit, chunks) = input;
    let limit = usize::from(limit);
    let mut engine = Engine::new(Limits {
        max_inbound_bytes: limit,
    });

    for chunk in chunks {
        let before = engine.buffered();
        let expected = match engine.receive(&chunk) {
            Ok(()) => before + chunk.len(),
            Err(_) => before,
        };
        assert_eq!(engine.buffered(), expected);
        assert!(engine.buffered() <= limit);
    }
});
