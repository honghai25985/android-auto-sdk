//! Fuzz target: arbitrary chunks into `Engine::receive`.
//!
//! Checks that no input panics the session state machine and that nothing is
//! queued after it closed.
//!
//! Responsibilities: generating the limit and the chunks, and a stand-in for
//! TLS that lets the input reach every state.
//!
//! Does not own: TLS itself.
//!
//! Dependencies: `aa-core`, `libfuzzer-sys` (nightly toolchain).
//!
//! Constraints: needs a nightly toolchain and `cargo-fuzz`.

#![no_main]
#![forbid(unsafe_code)]

use std::time::Instant;

use aa_core::{Engine, Event, HeadUnit, Limits, Tls, TlsError};
use libfuzzer_sys::fuzz_target;

/// Copies input to plaintext and ends the handshake on the first input.
#[derive(Default)]
struct CopyTls {
    /// Whether any input has arrived.
    done: bool,
}

impl Tls for CopyTls {
    fn read_tls(&mut self, input: &[u8], plaintext: &mut Vec<u8>) -> Result<(), TlsError> {
        if self.done {
            plaintext.extend_from_slice(input);
        }
        self.done = true;
        Ok(())
    }

    fn write_plaintext(&mut self, _: &[u8]) -> Result<(), TlsError> {
        Ok(())
    }

    fn take_output(&mut self, _out: &mut Vec<u8>) {}

    fn is_handshaking(&self) -> bool {
        !self.done
    }
}

// The limit is generated too, and kept to 16 bits: libFuzzer inputs are a few
// kilobytes, so a large limit such as the default would never be reached.
fuzz_target!(|input: (u16, Vec<Vec<u8>>)| {
    let (limit, chunks) = input;
    let limits = Limits::default().with_max_inbound_bytes(usize::from(limit));
    let start = Instant::now();
    let tls = Box::new(CopyTls::default());
    let mut engine = Engine::new(limits, HeadUnit::default(), tls, start);
    let mut closed = false;

    for chunk in chunks {
        engine.receive(&chunk, start);
        let transmitted = std::iter::from_fn(|| engine.poll_transmit()).count();
        for event in std::iter::from_fn(|| engine.poll_event()) {
            assert!(!closed, "event after close");
            closed = matches!(event, Event::Closed(_));
        }
        assert!(!closed || transmitted == 0, "frame queued after close");
    }
});
