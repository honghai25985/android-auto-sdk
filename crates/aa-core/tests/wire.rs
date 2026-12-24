//! Tests of the public API of `aa_core::wire`: frame layout and its bounds.
//!
//! Responsibilities: known byte layouts, split input, reassembly, fragmentation
//! and rejected input.
//!
//! Does not own: fuzzing or the meaning of messages.
//!
//! Dependencies: `aa-core` only.
//!
//! Constraints: no I/O.

use aa_core::wire::{
    Assembler, FLAG_CONTROL, FLAG_ENCRYPTED, FLAG_FIRST, FLAG_LAST, Frame, FrameDecoder,
    MAX_FRAME_PAYLOAD, Message, encode_frame, fragments,
};
use aa_core::{CoreError, Limits};

/// Flags of a message that fits in one frame.
const WHOLE: u8 = FLAG_FIRST | FLAG_LAST;

/// A whole plaintext version request: channel 0, message ID 1, version 6.1.
/// Source: LIVI at `85a9bd2` (`native/crates/livi-aa/src/consts.rs` and
/// `livi-aa-proto/proto/control.proto`); unverified by this project.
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
        flags: WHOLE,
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

    let mut long = empty_frame(WHOLE);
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
    let mut misplaced = empty_frame(WHOLE);
    misplaced.total_len = Some(1);
    assert_eq!(
        encoded(&misplaced),
        Err(CoreError::BadFlags { flags: WHOLE })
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

/// A full fragment can be sent; receiving takes any length the header states.
///
/// Test case: TC-070
/// Verifies: F-03
#[test]
fn payload_limits_differ_by_direction() {
    let mut largest = empty_frame(WHOLE | FLAG_CONTROL | FLAG_ENCRYPTED);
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
    encode_frame(&empty_frame(WHOLE), &mut out).unwrap();
    assert_eq!(out, [0xEE, 0, 0x03, 0, 0]);
    assert!(encode_frame(&empty_frame(FLAG_FIRST), &mut out).is_err());
    assert_eq!(out, [0xEE, 0, 0x03, 0, 0]);
}

/// Returns a frame as the assembler receives it, with a plaintext payload.
fn part(channel: u8, flags: u8, total_len: Option<u32>, payload: &[u8]) -> Frame {
    Frame {
        channel,
        flags,
        total_len,
        payload: payload.to_vec(),
    }
}

/// Fragments of one channel join across frames of another.
///
/// Test case: TC-072
/// Verifies: F-03
#[test]
fn interleaved_channels_reassemble() {
    let mut assembler = Assembler::new(1024);
    let first = part(5, FLAG_FIRST | FLAG_ENCRYPTED, Some(5), &[0xAA, 0xBB]);
    assert_eq!(assembler.push(first), Ok(None));
    let other = assembler.push(part(0, WHOLE, None, &[0, 1, 7]));
    assert_eq!(other.unwrap().unwrap().body, [7]);
    assert_eq!(
        assembler.push(part(5, FLAG_ENCRYPTED, None, &[0xCC])),
        Ok(None)
    );
    let expected = Message {
        channel: 5,
        flags: FLAG_ENCRYPTED,
        id: 0xAABB,
        body: vec![0xCC, 0xDD, 0xEE],
    };
    assert_eq!(
        assembler.push(part(5, FLAG_LAST | FLAG_ENCRYPTED, None, &[0xDD, 0xEE])),
        Ok(Some(expected))
    );
}

/// The announced total is only a hint.
///
/// Test case: TC-073
/// Verifies: F-03
#[test]
fn wrong_total_length_is_tolerated() {
    let mut assembler = Assembler::new(1024);
    assert_eq!(
        assembler.push(part(1, FLAG_FIRST, Some(999), &[0, 1])),
        Ok(None)
    );
    let message = assembler
        .push(part(1, FLAG_LAST, None, &[2]))
        .unwrap()
        .unwrap();
    assert_eq!((message.id, message.body), (1, vec![2]));
}

/// The limit covers the announced total, each message and all partial ones.
///
/// Test case: TC-074
/// Verifies: Q-02
#[test]
fn limits_cover_total_announcement_and_sum() {
    let too_large = Err(CoreError::MessageTooLarge { limit: 8 });

    let announced = part(1, FLAG_FIRST, Some(9), &[0]);
    assert_eq!(Assembler::new(8).push(announced), too_large);
    let whole = part(1, WHOLE, None, &[0; 9]);
    assert_eq!(Assembler::new(8).push(whole), too_large);

    let mut assembler = Assembler::new(8);
    assert_eq!(
        assembler.push(part(1, FLAG_FIRST, Some(8), &[0; 5])),
        Ok(None)
    );
    assert_eq!(
        assembler.push(part(2, FLAG_FIRST, Some(8), &[0; 4])),
        too_large
    );

    // A finished message frees its share.
    let mut assembler = Assembler::new(8);
    for channel in 0..4 {
        let first = part(channel, FLAG_FIRST, Some(8), &[0; 5]);
        assert_eq!(assembler.push(first), Ok(None));
        let last = part(channel, FLAG_LAST, None, &[0; 3]);
        assert!(assembler.push(last).unwrap().is_some());
    }
}

/// Fragments out of order, or with changed flags, are errors. A plaintext
/// fragment must not enter an encrypted message.
///
/// Test case: TC-075
/// Verifies: Q-01
#[test]
fn out_of_order_fragments_are_errors() {
    let unexpected = Err(CoreError::UnexpectedFragment { channel: 3 });
    for orphan in [0, FLAG_LAST] {
        let frame = part(3, orphan, None, &[1]);
        assert_eq!(Assembler::new(64).push(frame), unexpected);
    }
    // After an encrypted first fragment: a second first fragment, a whole
    // message, a dropped encrypted bit and an added control bit.
    for next in [
        FLAG_FIRST | FLAG_ENCRYPTED,
        WHOLE | FLAG_ENCRYPTED,
        FLAG_LAST,
        FLAG_LAST | FLAG_CONTROL | FLAG_ENCRYPTED,
    ] {
        let mut assembler = Assembler::new(64);
        assert_eq!(
            assembler.push(part(3, FLAG_FIRST | FLAG_ENCRYPTED, Some(4), &[0, 1])),
            Ok(None)
        );
        let total_len = (next == FLAG_FIRST | FLAG_ENCRYPTED).then_some(4);
        assert_eq!(
            assembler.push(part(3, next, total_len, &[0, 1])),
            unexpected
        );
    }
}

/// A message holds at least its two-byte ID.
///
/// Test case: TC-076
/// Verifies: Q-01
#[test]
fn message_without_id_is_an_error() {
    let frame = part(2, WHOLE, None, &[0]);
    assert_eq!(
        Assembler::new(64).push(frame),
        Err(CoreError::ShortMessage { channel: 2 })
    );
}

/// A message is split into frames of at most 16 KiB.
///
/// Test case: TC-077
/// Verifies: F-03
#[test]
fn fragments_split_at_16_kib() {
    for len in [0, MAX_FRAME_PAYLOAD] {
        let message = vec![0; len];
        let all: Vec<_> = fragments(&message).collect();
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].flags, all[0].total_len), (WHOLE, None));
        assert_eq!(all[0].chunk.len(), len);
    }
    let message: Vec<u8> = (0..=u8::MAX).cycle().take(32769).collect();
    let all: Vec<_> = fragments(&message).collect();
    let shape: Vec<_> = all
        .iter()
        .map(|f| (f.flags, f.total_len, f.chunk.len()))
        .collect();
    assert_eq!(
        shape,
        [
            (FLAG_FIRST, Some(32769), 16384),
            (0, None, 16384),
            (FLAG_LAST, None, 1)
        ]
    );
    let joined: Vec<u8> = all.iter().flat_map(|f| f.chunk).copied().collect();
    assert_eq!(joined, message);
}

/// The default message limit is 4 MiB, and the builder replaces it.
///
/// Test case: TC-078
/// Verifies: Q-02
#[test]
fn message_limit_is_configurable() {
    assert_eq!(Limits::default().max_message_bytes, 4 * 1024 * 1024);
    let limits = Limits::default().with_max_message_bytes(7);
    assert_eq!(limits.max_message_bytes, 7);
}

/// Encryption makes a full fragment longer than 16 KiB; it must still be
/// sendable.
///
/// Test case: TC-079
/// Verifies: F-03
#[test]
fn encrypted_frame_may_pass_the_plaintext_cap() {
    let mut frame = empty_frame(WHOLE | FLAG_ENCRYPTED);
    frame.payload = vec![7; MAX_FRAME_PAYLOAD + 64];
    let wire = encoded(&frame).unwrap();
    assert_eq!(decoder_with(&wire).next_frame(), Ok(Some(frame.clone())));

    frame.payload = vec![7; 0x1_0000];
    assert_eq!(
        encoded(&frame),
        Err(CoreError::PayloadTooLong { len: 0x1_0000 })
    );
}

/// A whole message is not held, so partial messages do not count against it.
///
/// Test case: TC-080
/// Verifies: Q-02
#[test]
fn whole_message_ignores_partial_ones() {
    let mut assembler = Assembler::new(8);
    assert_eq!(
        assembler.push(part(1, FLAG_FIRST, Some(8), &[0; 5])),
        Ok(None)
    );
    let whole = assembler.push(part(2, WHOLE, None, &[0; 6]));
    assert!(whole.unwrap().is_some());
}

/// The constants hold the wire values, so that other tests can name them.
///
/// Test case: TC-081
/// Verifies: F-03
#[test]
fn flag_constants_have_their_wire_values() {
    assert_eq!(
        [FLAG_FIRST, FLAG_LAST, FLAG_CONTROL, FLAG_ENCRYPTED],
        [0x01, 0x02, 0x04, 0x08]
    );
}
