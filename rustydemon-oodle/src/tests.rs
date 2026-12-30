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
fn no_output_asked_for_reads_no_input() {
    assert_eq!(decompress(&[0xff, 0xff, 0xff], 0), Ok(Vec::new()));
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
fn bytes_after_the_last_block_are_left_alone() {
    let mut packed = stored(&[1, 2, 3]);
    packed.extend_from_slice(&[0; 13]);
    assert_eq!(decompress(&packed, 3), Ok(vec![1, 2, 3]));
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
#[ignore = "compressed blocks are not read yet"]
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
