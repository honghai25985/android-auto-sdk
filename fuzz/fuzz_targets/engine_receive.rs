//! Fuzz target: arbitrary bytes, messages, times and caller actions into
//! `Engine`.
//!
//! Checks that nothing panics the session state machine, that the events and
//! frames waiting to be read stay within their limits, and that nothing is
//! queued after the session closed.
//!
//! Responsibilities: generating the limits and the steps, a session start that
//! the fuzzer could not invent, and a stand-in for TLS that lets the input
//! reach every state.
//!
//! Does not own: TLS itself.
//!
//! Dependencies: `aa-core`, `libfuzzer-sys` (nightly toolchain).
//!
//! Constraints: needs a nightly toolchain and `cargo-fuzz`.

#![no_main]
#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

use aa_core::wire::{FLAG_CONTROL, FLAG_ENCRYPTED, FLAG_FIRST, FLAG_LAST, Frame, encode_frame};
use aa_core::{Engine, Event, HeadUnit, Limits, Service, Tls, TlsError};
use libfuzzer_sys::fuzz_target;

/// First byte of an input that the stand-in rejects, leaving an alert.
const BAD_RECORD: u8 = 0xFF;
/// Services offered, so that channels can be opened.
const SERVICES: [u8; 3] = [1, 2, 3];
/// A whole session start: version response, handshake, discovery request and
/// the opening of channel 1.
const SESSION_START: [&[u8]; 4] = [
    &[0, 3, 0, 8, 0, 2, 0, 6, 0, 1, 0, 0],
    &[0, 3, 0, 3, 0, 3, 1],
    &[0, 0x0B, 0, 2, 0, 5],
    &[1, 0x0F, 0, 6, 0, 7, 8, 0, 0x10, 1],
];
/// Kinds of step: pass bytes, pass a message, let time pass, send a message,
/// say goodbye, take the clock back, read the queues.
const STEP_KINDS: u8 = 7;
/// Bit of the kind that makes a passed message a control message.
const CONTROL_KIND: u8 = 0x80;

/// Copies bytes both ways and ends the handshake on the first input.
#[derive(Default)]
struct CopyTls {
    /// Whether any input has arrived.
    done: bool,
    /// Bytes that wait to be taken.
    output: Vec<u8>,
}

impl Tls for CopyTls {
    fn read_tls(&mut self, input: &[u8], plaintext: &mut Vec<u8>) -> Result<(), TlsError> {
        if input.first() == Some(&BAD_RECORD) {
            self.output.push(BAD_RECORD);
            return Err(TlsError {
                reason: String::new(),
            });
        }
        if self.done {
            plaintext.extend_from_slice(input);
        }
        self.done = true;
        Ok(())
    }

    fn write_plaintext(&mut self, plaintext: &[u8]) -> Result<(), TlsError> {
        self.output.extend_from_slice(plaintext);
        Ok(())
    }

    fn take_output(&mut self, out: &mut Vec<u8>) {
        out.append(&mut self.output);
    }

    fn is_handshaking(&self) -> bool {
        !self.done
    }
}

/// One thing that happens: the kind, a number (the milliseconds that pass, or
/// the channel and ID of a message) and bytes.
type Step = (u8, u16, Vec<u8>);

/// Returns one encrypted frame with the whole message, or nothing if `body`
/// does not fit one.
fn message(kind: u8, number: u16, body: &[u8]) -> Vec<u8> {
    let [channel, id] = number.to_be_bytes();
    let control = if kind & CONTROL_KIND == 0 {
        0
    } else {
        FLAG_CONTROL
    };
    let mut payload = vec![0, id];
    payload.extend_from_slice(body);
    let frame = Frame {
        channel,
        flags: FLAG_FIRST | FLAG_LAST | FLAG_ENCRYPTED | control,
        total_len: None,
        payload,
    };
    let mut wire = Vec::new();
    // A body that is too long leaves nothing to pass on.
    let _ = encode_frame(&frame, &mut wire);
    wire
}

/// What has been seen of one engine.
struct Watch {
    /// The limits the engine must hold.
    limits: Limits,
    /// Whether the last event was read.
    closed: bool,
}

impl Watch {
    /// Reads both queues and checks them against the limits.
    fn drain(&mut self, engine: &mut Engine) {
        let sent: usize = std::iter::from_fn(|| engine.poll_transmit())
            .map(|frame| frame.len())
            .sum();
        assert!(sent <= self.limits.max_pending_transmit_bytes, "send limit");
        assert!(!self.closed || sent == 0, "frame queued after close");

        let (mut count, mut bytes) = (0, 0);
        while let Some(event) = engine.poll_event() {
            assert!(!self.closed, "event after close");
            self.closed = matches!(event, Event::Closed(_));
            count += usize::from(!self.closed);
            if let Event::Message { body, .. } = event {
                bytes += body.len();
            }
        }
        assert!(count <= self.limits.max_pending_events, "event limit");
        assert!(
            bytes <= self.limits.max_pending_event_bytes,
            "event byte limit"
        );
    }
}

/// Lets `step` happen to the engine at `now`, which the step may move.
fn apply(engine: &mut Engine, watch: &mut Watch, now: &mut Instant, (kind, number, bytes): Step) {
    match (kind & !CONTROL_KIND) % STEP_KINDS {
        0 => engine.receive(&bytes, *now),
        1 => engine.receive(&message(kind, number, &bytes), *now),
        2 => {
            *now += Duration::from_millis(number.into());
            engine.tick(*now);
        }
        // Refused sends are part of what is fuzzed.
        3 => {
            let [channel, id] = number.to_be_bytes();
            let _ = engine.send_message(channel, id.into(), &bytes);
        }
        4 => engine.shutdown(*now),
        // A caller's clock may go back; the engine must cope.
        5 => {
            let earlier = now.checked_sub(Duration::from_millis(number.into()));
            *now = earlier.unwrap_or(*now);
            engine.tick(*now);
        }
        _ => watch.drain(engine),
    }
}

// The limits are generated too, and kept to 16 bits: libFuzzer inputs are a few
// kilobytes, so a large limit such as the default would never be reached. A
// generated number of zero stands for the default, so that sessions can also
// run without meeting a limit.
fuzz_target!(|input: (u16, u16, u16, u16, bool, Vec<Step>)| {
    let (inbound, events, event_bytes, transmit, started, steps) = input;
    let mut limits = Limits::default();
    let pick = |generated: u16, default: usize| match generated {
        0 => default,
        _ => usize::from(generated),
    };
    limits.max_inbound_bytes = pick(inbound, limits.max_inbound_bytes);
    limits.max_pending_events = pick(events, limits.max_pending_events);
    limits.max_pending_event_bytes = pick(event_bytes, limits.max_pending_event_bytes);
    limits.max_pending_transmit_bytes = pick(transmit, limits.max_pending_transmit_bytes);
    let mut head_unit = HeadUnit::default();
    head_unit.services = SERVICES.map(Service::new).to_vec();
    let mut now = Instant::now();
    let tls = Box::new(CopyTls::default());
    let mut engine = Engine::new(limits, head_unit, tls, now);
    let mut watch = Watch {
        limits,
        closed: false,
    };

    if started {
        for bytes in SESSION_START {
            engine.receive(bytes, now);
        }
    }
    for step in steps {
        apply(&mut engine, &mut watch, &mut now, step);
    }
    watch.drain(&mut engine);
});
