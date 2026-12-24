//! Fuzz target: arbitrary chunks into the frame decoder and the assembler.
//!
//! Checks that decoding never panics and that no delivered message passes the
//! limit.
//!
//! Responsibilities: generating the limit and the chunks.
//!
//! Does not own: the meaning of messages.
//!
//! Dependencies: `aa-core`, `libfuzzer-sys` (nightly toolchain).
//!
//! Constraints: needs a nightly toolchain and `cargo-fuzz`.

#![no_main]
#![forbid(unsafe_code)]

use aa_core::wire::{Assembler, FrameDecoder};
use libfuzzer_sys::fuzz_target;

// One generated 16-bit limit serves both, so that libFuzzer can reach it.
fuzz_target!(|input: (u16, Vec<Vec<u8>>)| {
    let (limit, chunks) = input;
    let limit = usize::from(limit);
    let mut decoder = FrameDecoder::new(limit);
    let mut assembler = Assembler::new(limit);

    for chunk in chunks {
        // A full buffer rejects the chunk and leaves the decoder usable.
        let _ = decoder.push(&chunk);
        loop {
            let frame = match decoder.next_frame() {
                Ok(Some(frame)) => frame,
                Ok(None) => break,
                Err(_) => return,
            };
            match assembler.push(frame) {
                // The message ID takes two of the limited bytes.
                Ok(Some(message)) => assert!(message.body.len() + 2 <= limit),
                Ok(None) => {}
                Err(_) => return,
            }
        }
    }
});
