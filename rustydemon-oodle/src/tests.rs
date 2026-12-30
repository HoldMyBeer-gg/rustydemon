use super::*;

/// A stream of stored blocks holding `raw`.
fn stored(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    for (i, block) in raw.chunks(BLOCK_LEN).enumerate() {
        out.push(if i == 0 { 0xcc } else { 0x4c });
        out.push(0x06);
        out.extend_from_slice(block);
    }
    out
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 7 + i / 251) as u8).collect()
}

#[test]
fn nothing_unpacks_to_nothing() {
    assert_eq!(decompress(&[], 0), Ok(Vec::new()));
}

#[test]
fn input_with_no_output_asked_for_is_refused() {
    assert!(matches!(
        decompress(&[0xcc, 0x06], 0),
        Err(OodleError::Malformed(_))
    ));
}

#[test]
fn a_stored_block_comes_back_as_it_is() {
    assert_eq!(decompress(&[0xcc, 0x06, 0x41], 1), Ok(vec![0x41]));
    let raw = pattern(1000);
    assert_eq!(decompress(&stored(&raw), raw.len()), Ok(raw));
}

#[test]
fn stored_blocks_follow_one_another() {
    for len in [BLOCK_LEN - 1, BLOCK_LEN, BLOCK_LEN + 1, BLOCK_LEN * 2 + 5] {
        let raw = pattern(len);
        let packed = stored(&raw);
        assert_eq!(packed.len(), len + 2 * len.div_ceil(BLOCK_LEN));
        assert_eq!(decompress(&packed, len), Ok(raw), "{len} bytes");
    }
}

#[test]
fn bytes_after_the_last_block_are_refused() {
    let mut packed = stored(&[1, 2, 3]);
    packed.push(0);
    assert!(matches!(
        decompress(&packed, 3),
        Err(OodleError::Malformed(_))
    ));
}

#[test]
fn empty_input_with_output_owed_is_truncated() {
    assert_eq!(decompress(&[], 1), Err(OodleError::Truncated));
}

#[test]
fn half_a_header_is_truncated() {
    assert_eq!(decompress(&[0xcc], 1), Err(OodleError::Truncated));
}

#[test]
fn every_cut_of_a_stored_stream_is_an_error() {
    let raw = pattern(BLOCK_LEN + 300);
    let packed = stored(&raw);
    for cut in (0..packed.len()).filter(|c| *c < 600 || *c > BLOCK_LEN - 300) {
        assert_eq!(
            decompress(&packed[..cut], raw.len()),
            Err(OodleError::Truncated),
            "cut at {cut}"
        );
    }
}

#[test]
fn a_longer_output_than_the_stream_holds_is_truncated() {
    let packed = stored(&[9; 10]);
    assert_eq!(decompress(&packed, 11), Err(OodleError::Truncated));
    assert_eq!(
        decompress(&packed, BLOCK_LEN + 1),
        Err(OodleError::Truncated)
    );
}

#[test]
fn an_output_length_no_memory_could_hold_is_an_error_not_an_allocation() {
    for len in [
        usize::MAX,
        usize::MAX - 1,
        usize::MAX / 2,
        isize::MAX as usize,
    ] {
        assert!(decompress(&stored(&[9; 10]), len).is_err());
        assert!(decompress(&[], len).is_err());
    }
}

#[test]
fn an_unknown_header_is_malformed() {
    for header in [
        [0x00, 0x00],
        [0xcc, 0x00],
        [0xcc, 0xff],
        [0xff, 0x06],
        [0xc0, 0x06],
    ] {
        let input = [header[0], header[1], 1, 2, 3, 4];
        assert!(
            matches!(decompress(&input, 4), Err(OodleError::Malformed(_))),
            "{header:02x?}"
        );
    }
}

#[test]
fn no_two_byte_header_panics() {
    let mut input = vec![0u8; 64];
    for a in 0..=255u8 {
        for b in 0..=255u8 {
            input[0] = a;
            input[1] = b;
            let _ = decompress(&input, 62);
            let _ = decompress(&input[..2], 62);
            let _ = decompress(&input, BLOCK_LEN * 3);
        }
    }
}

/// What the closed library makes of 0x100000 zero bytes: four blocks of
/// six bytes each.
const ZEROS: [u8; 24] = [
    0x8c, 0x06, 0x07, 0xff, 0xff, 0x00, 0x0c, 0x06, 0x07, 0xff, 0xff, 0x00, 0x0c, 0x06, 0x07, 0xff,
    0xff, 0x00, 0x0c, 0x06, 0x07, 0xff, 0xff, 0x00,
];

#[test]
fn compressed_zeros_unpack() {
    assert_eq!(decompress(&ZEROS, 0x10_0000), Ok(vec![0u8; 0x10_0000]));
}

#[test]
fn every_cut_of_a_compressed_stream_is_an_error() {
    for cut in 0..ZEROS.len() {
        assert!(
            decompress(&ZEROS[..cut], 0x10_0000).is_err(),
            "cut at {cut}"
        );
    }
}

#[test]
fn another_codec_of_the_family_is_named_in_the_error() {
    for codec in [5u8, 10, 11, 12] {
        let input = [0x8c, codec, 0, 0, 3, 1, 2, 3, 4];
        assert_eq!(
            decompress(&input, 100),
            Err(OodleError::UnsupportedCodec(codec))
        );
    }
}

fn be24(v: usize) -> [u8; 3] {
    let b = (v as u32).to_be_bytes();
    [b[1], b[2], b[3]]
}

/// A byte array stored as it is, with the long header.
fn stored_array(bytes: &[u8]) -> Vec<u8> {
    let mut out = be24(bytes.len()).to_vec();
    out.extend_from_slice(bytes);
    out
}

/// A byte array of `len` copies of one byte, as a run-length array.
fn run_array(byte: u8, len: usize) -> Vec<u8> {
    let v = 3u64 << 36 | ((len as u64) - 1) << 18 | 1;
    let mut out = v.to_be_bytes()[3..].to_vec();
    out.push(byte);
    out
}

/// A block holding `payload`, with the flag byte given.
fn block(flags: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![flags, 0x06];
    out.extend_from_slice(&be24(payload.len() - 1));
    out.extend_from_slice(payload);
    out
}

/// A chunk of literals and matches around `body`, literals kept plain.
fn lz_chunk(body: &[u8]) -> Vec<u8> {
    let mut out = be24(0x80_0000 | 1 << 19 | body.len()).to_vec();
    out.extend_from_slice(body);
    out
}

/// A chunk body whose one command is a match of 100 bytes: no
/// literals, the command, the distance part given, the length, and the
/// bit tail given.
fn one_match(command: u8, distance_part: &[u8], tail: &[u8]) -> Vec<u8> {
    let mut body = stored_array(&[]);
    body.extend(stored_array(&[command]));
    body.extend_from_slice(distance_part);
    // 100 is 14 more than the list's value, which is 3 more than its code.
    body.extend(stored_array(&[83]));
    body.extend_from_slice(tail);
    body
}

/// The first eight bytes of a stream, then a match of 100 bytes from
/// eight back.
fn repeating_stream() -> Vec<u8> {
    let mut body = b"abcdefgh".to_vec();
    // The most recent distance, 8 when a chunk begins.  The tail is one
    // bit, read from the back: no long lengths.
    body.extend(one_match(15 << 2, &stored_array(&[]), &[0x80]));
    block(0x8c, &lz_chunk(&body))
}

#[test]
fn a_chunk_of_one_match_repeats_the_stream_start() {
    let expected: Vec<u8> = b"abcdefgh".iter().copied().cycle().take(108).collect();
    assert_eq!(decompress(&repeating_stream(), 108), Ok(expected));
}

#[test]
fn every_cut_and_wrong_length_of_a_chunk_of_matches_is_an_error() {
    let packed = repeating_stream();
    for cut in 0..packed.len() {
        assert!(decompress(&packed[..cut], 108).is_err(), "cut at {cut}");
    }
    for len in [0, 1, 8, 107, 109, BLOCK_LEN, BLOCK_LEN + 108] {
        assert!(decompress(&packed, len).is_err(), "{len} bytes");
    }
}

#[test]
fn no_changed_byte_of_a_chunk_of_matches_panics() {
    let packed = repeating_stream();
    let mut changed = packed.clone();
    for at in 0..packed.len() {
        for value in 0..=255u8 {
            changed[at] = value;
            if let Ok(out) = decompress(&changed, 108) {
                assert_eq!(out.len(), 108);
            }
        }
        changed[at] = packed[at];
    }
}

#[test]
fn a_match_reaches_back_into_an_earlier_block() {
    let raw = pattern(BLOCK_LEN);
    let mut packed = stored(&raw);
    // A distance of 0x40000 in the newer code: fifteen bits follow the
    // code, read from the front of the tail.
    let distance_part = [&[0x80][..], &stored_array(&[15 << 3])].concat();
    let body = one_match(3 << 6 | 15 << 2, &distance_part, &[0x00, 0x10, 0x80]);
    packed.extend(block(0x0c, &lz_chunk(&body)));
    let mut expected = raw.clone();
    expected.extend_from_slice(&raw[..100]);
    assert_eq!(decompress(&packed, BLOCK_LEN + 100), Ok(expected));
}

#[test]
fn a_match_from_before_the_stream_is_refused() {
    // The same block as above with nothing before it but the stream's
    // first eight bytes.
    let distance_part = [&[0x80][..], &stored_array(&[15 << 3])].concat();
    let mut body = b"abcdefgh".to_vec();
    body.extend(one_match(
        3 << 6 | 15 << 2,
        &distance_part,
        &[0x00, 0x10, 0x80],
    ));
    let packed = block(0x8c, &lz_chunk(&body));
    assert!(matches!(
        decompress(&packed, 108),
        Err(OodleError::Malformed(_))
    ));
}

#[test]
fn a_chunk_may_be_one_byte_array() {
    let packed = block(0x8c, &run_array(b'q', 100));
    assert_eq!(decompress(&packed, 100), Ok(vec![b'q'; 100]));
    assert!(decompress(&packed, 99).is_err());
    assert!(decompress(&packed, 101).is_err());
}

#[test]
fn a_block_has_two_chunks_and_the_second_may_be_stored() {
    let tail = pattern(100);
    let mut payload = run_array(b'q', 0x2_0000);
    payload.extend_from_slice(&be24(0x80_0000 | tail.len()));
    payload.extend_from_slice(&tail);
    let mut expected = vec![b'q'; 0x2_0000];
    expected.extend_from_slice(&tail);
    assert_eq!(
        decompress(&block(0x8c, &payload), 0x2_0000 + 100),
        Ok(expected)
    );

    payload.push(0);
    assert!(decompress(&block(0x8c, &payload), 0x2_0000 + 100).is_err());
}

#[test]
fn a_payload_as_long_as_its_block_is_stored() {
    let raw = pattern(50);
    assert_eq!(decompress(&block(0x8c, &raw), 50), Ok(raw));
}

#[test]
fn a_checksum_before_the_payload_is_passed_over() {
    let payload = run_array(b'q', 100);
    let mut packed = vec![0x8c, 0x86];
    packed.extend_from_slice(&be24(payload.len() - 1));
    packed.extend_from_slice(&[0xaa, 0xbb, 0xcc]);
    packed.extend_from_slice(&payload);
    assert_eq!(decompress(&packed, 100), Ok(vec![b'q'; 100]));
}

#[test]
fn a_payload_longer_than_its_block_is_refused() {
    let packed = block(0x8c, &pattern(51));
    assert!(matches!(
        decompress(&packed, 50),
        Err(OodleError::Malformed(_))
    ));
}

#[test]
fn a_fill_block_of_any_length() {
    let packed = [0x8c, 0x06, 0x07, 0xff, 0xff, 0x5a];
    assert_eq!(decompress(&packed, 3), Ok(vec![0x5a; 3]));
    assert_eq!(decompress(&packed, BLOCK_LEN), Ok(vec![0x5a; BLOCK_LEN]));
    assert_eq!(decompress(&packed[..5], 3), Err(OodleError::Truncated));
    // The same word with another number where the 1 is.
    for high in [0x03, 0x0b, 0xff] {
        let packed = [0x8c, 0x06, high, 0xff, 0xff, 0x5a];
        assert!(decompress(&packed, 3).is_err());
    }
}

#[test]
fn a_few_bytes_cannot_ask_for_a_great_deal_of_memory() {
    // Fill blocks are six bytes for 0x40000: a length far past what
    // the input holds stops at the first block the input lacks.
    let mut packed = Vec::new();
    for _ in 0..4 {
        packed.extend_from_slice(&[0x0c, 0x06, 0x07, 0xff, 0xff, 0x00]);
    }
    assert_eq!(decompress(&packed, usize::MAX), Err(OodleError::Truncated));
}

/// The stream that repeats its first eight bytes, with the match's
/// distance told in the newer code at a scale of 2: twice the number in
/// the code, and a low part.
fn scaled_stream(code: u8, low_parts: &[u8]) -> Vec<u8> {
    let mut distance_part = vec![0x81];
    distance_part.extend(stored_array(&[code]));
    distance_part.extend(stored_array(low_parts));
    let mut body = b"abcdefgh".to_vec();
    body.extend(one_match(3 << 6 | 15 << 2, &distance_part, &[0x80]));
    block(0x8c, &lz_chunk(&body))
}

#[test]
fn a_scaled_distance_adds_its_low_part() {
    let expected: Vec<u8> = b"abcdefgh".iter().copied().cycle().take(108).collect();
    // Twice 4 and no more is 8.
    assert_eq!(decompress(&scaled_stream(4, &[0]), 108), Ok(expected));
    // Twice 3 and 1 more is 7: the stream repeats its last seven bytes.
    let mut expected = b"abcdefgh".to_vec();
    expected.extend(b"bcdefgh".iter().copied().cycle().take(100));
    assert_eq!(decompress(&scaled_stream(3, &[1]), 108), Ok(expected));
}

#[test]
fn a_scaled_distance_needs_one_low_part_for_each_code() {
    assert!(decompress(&scaled_stream(4, &[]), 108).is_err());
    assert!(decompress(&scaled_stream(4, &[0, 0]), 108).is_err());
    // Twice 4 and 1 more is 9, one further back than the stream goes.
    assert!(decompress(&scaled_stream(4, &[1]), 108).is_err());
}
