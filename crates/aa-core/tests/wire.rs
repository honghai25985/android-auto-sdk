//! Tests of the public API of `aa_core::wire`: frame layout and its bounds.
//!
//! Responsibilities: known byte layouts, split input and rejected input.
//!
//! Does not own: fuzzing or the meaning of messages.
//!
//! Dependencies: `aa-core` only.
//!
//! Constraints: no I/O.

use aa_core::CoreError;
use aa_core::wire::{FLAG_FIRST, Frame, FrameDecoder, MAX_FRAME_PAYLOAD, encode_frame};

/// A whole plaintext version request: channel 0, message ID 1, version 6.1.
const VERSION_REQUEST: [u8; 10] = [0, 0x03, 0, 6, 0, 1, 0, 6, 0, 1];

/// Returns a decoder holding `bytes`, with a limit of 1 MiB.
///
/// # Panics
///
/// Panics if `bytes` is longer than the limit.
fn decoder_with(bytes: &[u8]) -> FrameDecoder {
    let mut decoder = FrameDecoder::new(1 << 20);
    decoder.push(bytes).expect("input fits");
    decoder
}

/// Returns the encoding of `frame`, or the error of `encode_frame`.
fn encoded(frame: &Frame) -> Result<Vec<u8>, CoreError> {
    let mut out = Vec::new();
    encode_frame(frame, &mut out).map(|()| out)
}

/// Returns an empty frame on channel 0 with `flags`.
fn empty_frame(flags: u8) -> Frame {
    Frame {
        channel: 0,
        flags,
        total_len: None,
        payload: Vec::new(),
    }
}

/// A known frame decodes to its fields and encodes back to the same bytes.
///
/// Test case: TC-062
/// Verifies: F-03
#[test]
fn version_request_round_trips() {
    let frame = decoder_with(&VERSION_REQUEST)
        .next_frame()
        .unwrap()
        .unwrap();
    let expected = Frame {
        channel: 0,
        flags: 0x03,
        total_len: None,
        payload: VERSION_REQUEST[4..].to_vec(),
    };
    assert_eq!(frame, expected);
    assert_eq!(encoded(&frame).unwrap(), VERSION_REQUEST);
}

/// Only a first fragment that is not the last one carries a total length.
///
/// Test case: TC-063
/// Verifies: F-03
#[test]
fn first_fragment_carries_total_length() {
    let wire = [5, 0x09, 0, 2, 0, 0, 0, 5, 0xAA, 0xBB];
    let frame = decoder_with(&wire).next_frame().unwrap().unwrap();
    assert_eq!(frame.total_len, Some(5));
    assert_eq!(frame.payload, [0xAA, 0xBB]);
    assert_eq!(encoded(&frame).unwrap(), wire);
}

/// A frame that arrives byte by byte is returned only when complete.
///
/// Test case: TC-064
/// Verifies: F-03
#[test]
fn split_reads_wait_for_the_whole_frame() {
    let mut decoder = FrameDecoder::new(64);
    let (last, head) = VERSION_REQUEST.split_last().unwrap();
    for byte in head {
        decoder.push(&[*byte]).unwrap();
        assert_eq!(decoder.next_frame(), Ok(None));
    }
    decoder.push(&[*last]).unwrap();
    assert!(decoder.next_frame().unwrap().is_some());
    assert_eq!(decoder.next_frame(), Ok(None));
}

/// A frame that can never fit is rejected from its header alone.
///
/// Test case: TC-065
/// Verifies: Q-01
#[test]
fn oversized_frame_is_rejected_at_the_header() {
    let mut decoder = FrameDecoder::new(16);
    decoder.push(&[0, 0x03, 0xFF, 0xFF]).unwrap();
    assert_eq!(
        decoder.next_frame(),
        Err(CoreError::FrameTooLarge {
            len: 65539,
            limit: 16
        })
    );
}

/// A chunk that does not fit is rejected whole.
///
/// Test case: TC-066
/// Verifies: Q-02
#[test]
fn full_buffer_rejects_the_whole_chunk() {
    let mut decoder = FrameDecoder::new(4);
    decoder.push(&[0, 0x03, 0]).unwrap();
    assert_eq!(
        decoder.push(&[0, 0]),
        Err(CoreError::InboundFull {
            limit: 4,
            rejected: 2
        })
    );
    decoder.push(&[0]).unwrap();
    assert!(decoder.next_frame().unwrap().is_some());
}

/// Unknown flag bits, a long payload and a misplaced total length are errors.
///
/// Test case: TC-067
/// Verifies: Q-01
#[test]
fn bad_input_to_encoder_and_decoder() {
    let unknown = CoreError::BadFlags { flags: 0x13 };
    assert_eq!(decoder_with(&[0, 0x13, 0, 0]).next_frame(), Err(unknown));
    assert_eq!(encoded(&empty_frame(0x13)), Err(unknown));

    let mut long = empty_frame(0x03);
    long.payload = vec![0; MAX_FRAME_PAYLOAD + 1];
    assert_eq!(
        encoded(&long),
        Err(CoreError::PayloadTooLong {
            len: MAX_FRAME_PAYLOAD + 1
        })
    );

    assert_eq!(
        encoded(&empty_frame(FLAG_FIRST)),
        Err(CoreError::BadFlags { flags: FLAG_FIRST })
    );
    let mut misplaced = empty_frame(0x03);
    misplaced.total_len = Some(1);
    assert_eq!(
        encoded(&misplaced),
        Err(CoreError::BadFlags { flags: 0x03 })
    );
}

/// Many frames pushed at once all decode in order.
///
/// Test case: TC-068
/// Verifies: F-03
#[test]
fn many_small_frames_decode_in_order() {
    const COUNT: usize = 100_000;
    let wire: Vec<u8> = (0..COUNT)
        .flat_map(|i| [u8::try_from(i % 256).unwrap(), 0x03, 0, 0])
        .collect();
    let mut decoder = decoder_with(&wire);
    for i in 0..COUNT {
        let frame = decoder.next_frame().unwrap().unwrap();
        assert_eq!(usize::from(frame.channel), i % 256);
    }
    assert_eq!(decoder.next_frame(), Ok(None));
}

/// Decoded bytes free their room, so a long stream passes a small buffer.
///
/// Test case: TC-069
/// Verifies: Q-02
#[test]
fn decoded_bytes_free_the_buffer() {
    let mut decoder = FrameDecoder::new(6);
    for _ in 0..3 {
        // A whole frame and the start of the next one.
        decoder.push(&[0, 0x03, 0, 0, 1, 0x03]).unwrap();
        assert!(decoder.next_frame().unwrap().is_some());
        decoder.push(&[0, 0]).unwrap();
        assert!(decoder.next_frame().unwrap().is_some());
    }
}

/// Sending stops at 16 KiB; receiving takes any length the header can state.
///
/// Test case: TC-070
/// Verifies: F-03
#[test]
fn payload_limits_differ_by_direction() {
    let mut largest = empty_frame(0x0F);
    largest.payload = vec![7; MAX_FRAME_PAYLOAD];
    let wire = encoded(&largest).unwrap();
    assert_eq!(decoder_with(&wire).next_frame(), Ok(Some(largest)));

    let mut received = vec![0, 0x03, 0xFF, 0xFF];
    received.resize(4 + 0xFFFF, 7);
    let frame = decoder_with(&received).next_frame().unwrap().unwrap();
    assert_eq!(frame.payload.len(), 0xFFFF);
}

/// The encoder appends to its output and leaves it alone on error.
///
/// Test case: TC-071
/// Verifies: Q-01
#[test]
fn encoder_appends_or_leaves_output_unchanged() {
    let mut out = vec![0xEE];
    encode_frame(&empty_frame(0x03), &mut out).unwrap();
    assert_eq!(out, [0xEE, 0, 0x03, 0, 0]);
    assert!(encode_frame(&empty_frame(FLAG_FIRST), &mut out).is_err());
    assert_eq!(out, [0xEE, 0, 0x03, 0, 0]);
}
