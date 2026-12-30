//! Byte arrays: runs of bytes that say how they are coded and how long
//! they are.  A chunk is made of several, and some kinds hold others.

use crate::bits::MsbReader;
use crate::table::with_top_bit;
use crate::{huffman, tans, OodleError};

const BAD_HEADER: OodleError = OodleError::Malformed("a byte array's header is cut short");
const TOO_LONG: OodleError = OodleError::Malformed("a byte array is longer than its place allows");
const BAD_RUNS: OodleError = OodleError::Malformed("a run-length array does not come out even");
const BAD_PIECES: OodleError = OodleError::Malformed("a composite array does not come out even");

/// How deep arrays may sit inside one another.  The closed library's
/// output goes three deep.
const MAX_DEPTH: u8 = 12;

/// The most bytes any one array unpacks to.
const MAX_ARRAY: usize = 0x4_0000;

/// What a chunk's arrays may still unpack to, all of them and all they
/// hold together.  A few bytes can ask for a great many: this is what
/// keeps a small chunk from costing a large amount of work.
pub(crate) struct Budget {
    left: usize,
}

impl Budget {
    /// Room for a chunk of `chunk_out` bytes: several times what the
    /// closed library's output needs.
    pub(crate) fn for_chunk(chunk_out: usize) -> Self {
        Budget {
            left: chunk_out.saturating_mul(4).saturating_add(4096),
        }
    }

    fn spend(&mut self, bytes: usize) -> Result<(), OodleError> {
        self.left = self.left.checked_sub(bytes).ok_or(OodleError::Malformed(
            "a chunk's byte arrays unpack to far more than the chunk",
        ))?;
        Ok(())
    }
}

/// What an array's header says.
pub(crate) struct Header {
    kind: u8,
    /// Bytes the array unpacks to.
    pub(crate) out_size: usize,
    /// Bytes of body after the header.
    body_len: usize,
    header_len: usize,
}

pub(crate) fn read_header(input: &[u8]) -> Result<Header, OodleError> {
    let (first, second) = match input {
        [first, second, ..] => (*first, *second),
        _ => return Err(BAD_HEADER),
    };
    let kind = first >> 4 & 7;
    let short = first & 0x80 != 0;
    let wide = |n: usize| -> Result<u64, OodleError> {
        let bytes = input.get(..n).ok_or(BAD_HEADER)?;
        Ok(bytes
            .iter()
            .fold(0u64, |v, b| v.wrapping_shl(8) | u64::from(*b)))
    };
    let size = |v: u64| usize::try_from(v).map_err(|_| BAD_HEADER);
    match (kind, short) {
        (0, true) => {
            let len = usize::from(u16::from_be_bytes([first, second]) & 0x0fff);
            Ok(Header {
                kind,
                out_size: len,
                body_len: len,
                header_len: 2,
            })
        }
        (0, false) => {
            let len = size(wide(3)?)?;
            if len >= MAX_ARRAY {
                return Err(TOO_LONG);
            }
            Ok(Header {
                kind,
                out_size: len,
                body_len: len,
                header_len: 3,
            })
        }
        (1..=5, true) => {
            let v = wide(3)?;
            let body_len = size(v & 0x3ff)?;
            let more = size(v >> 10 & 0x3ff)?;
            Ok(Header {
                kind,
                out_size: body_len.saturating_add(more).saturating_add(1),
                body_len,
                header_len: 3,
            })
        }
        (1..=5, false) => {
            let v = wide(5)?;
            let body_len = size(v & 0x3_ffff)?;
            let out_size = size(v >> 18 & 0x3_ffff)?.saturating_add(1);
            if body_len >= out_size {
                return Err(OodleError::Malformed(
                    "a coded byte array is no shorter than its bytes",
                ));
            }
            Ok(Header {
                kind,
                out_size,
                body_len,
                header_len: 5,
            })
        }
        _ => Err(OodleError::Malformed("a byte array of an unknown kind")),
    }
}

/// Reads the array `input` opens with, which may unpack to `most` bytes
/// and no more.  Returns its bytes and the input after it.
pub(crate) fn read_array<'a>(
    input: &'a [u8],
    most: usize,
    budget: &mut Budget,
    depth: u8,
) -> Result<(Vec<u8>, &'a [u8]), OodleError> {
    let header = read_header(input)?;
    if header.out_size > most {
        return Err(TOO_LONG);
    }
    budget.spend(header.out_size)?;
    let (body, rest) = input
        .get(header.header_len..)
        .and_then(|after| after.split_at_checked(header.body_len))
        .ok_or(OodleError::Malformed("a byte array runs past its chunk"))?;
    let out_size = header.out_size;
    let bytes = match header.kind {
        0 => body.to_vec(),
        1 => tans::decode(body, out_size)?,
        2 => huffman::decode(body, out_size, false)?,
        3 => read_runs(body, out_size, budget, depth)?,
        4 => huffman::decode(body, out_size, true)?,
        _ => read_composite(body, out_size, budget, depth)?,
    };
    if bytes.len() != out_size {
        return Err(TOO_LONG);
    }
    Ok((bytes, rest))
}

fn deeper(depth: u8) -> Result<u8, OodleError> {
    if depth >= MAX_DEPTH {
        return Err(OodleError::Malformed("byte arrays nested too deep"));
    }
    Ok(depth.saturating_add(1))
}

/// A run-length array: bytes to copy and one byte to repeat, told by
/// commands read from the back of the buffer while the bytes to copy are
/// read from its front.
fn read_runs(
    body: &[u8],
    out_size: usize,
    budget: &mut Budget,
    depth: u8,
) -> Result<Vec<u8>, OodleError> {
    let unpacked;
    let buffer: &[u8] = match body {
        [] => return Err(BAD_RUNS),
        [only] => return Ok(vec![*only; out_size]),
        [0, rest @ ..] => rest,
        _ => {
            let (mut inner, rest) = read_array(body, MAX_ARRAY, budget, deeper(depth)?)?;
            inner.extend_from_slice(rest);
            unpacked = inner;
            &unpacked
        }
    };

    let mut out: Vec<u8> = Vec::with_capacity(out_size);
    let mut data = buffer;
    let mut fill = 0u8;
    while let [rest @ .., command] = data {
        data = rest;
        let c = u32::from(*command);
        let (copy, repeat) = if c == 0 || c >= 0x30 {
            (15u32.saturating_sub(c & 15), c >> 4)
        } else if c == 1 {
            let [next, rest @ ..] = data else {
                return Err(BAD_RUNS);
            };
            fill = *next;
            data = rest;
            (0, 0)
        } else {
            let [rest @ .., low] = data else {
                return Err(BAD_RUNS);
            };
            data = rest;
            let wide = c << 8 | u32::from(*low);
            if c >= 0x10 {
                let d = wide.saturating_sub(0x1000);
                (d & 63, d >> 6)
            } else if c >= 0x09 {
                (0, wide.saturating_sub(0x8ff).saturating_mul(128))
            } else {
                (wide.saturating_sub(511).saturating_mul(64), 0)
            }
        };
        let copy = usize::try_from(copy).map_err(|_| BAD_RUNS)?;
        let repeat = usize::try_from(repeat).map_err(|_| BAD_RUNS)?;
        let (copied, rest) = data.split_at_checked(copy).ok_or(BAD_RUNS)?;
        data = rest;
        let room = out_size.saturating_sub(out.len());
        if copy.saturating_add(repeat) > room {
            return Err(BAD_RUNS);
        }
        out.extend_from_slice(copied);
        out.resize(out.len().saturating_add(repeat), fill);
    }
    if out.len() != out_size {
        return Err(BAD_RUNS);
    }
    Ok(out)
}

/// An array made of other arrays: either joined end to end, or cut into
/// pieces and dealt out by a list.
fn read_composite(
    body: &[u8],
    out_size: usize,
    budget: &mut Budget,
    depth: u8,
) -> Result<Vec<u8>, OodleError> {
    let depth = deeper(depth)?;
    if body.len() < 6 {
        return Err(BAD_PIECES);
    }
    let [first, rest @ ..] = body else {
        return Err(BAD_PIECES);
    };
    let mut rest = rest;
    if first & 0x7f < 2 {
        return Err(BAD_PIECES);
    }
    if first & 0x80 == 0 {
        let mut out: Vec<u8> = Vec::with_capacity(out_size);
        for _ in 0..first & 0x7f {
            let room = out_size.saturating_sub(out.len());
            let (part, after) = read_array(rest, room, budget, depth)?;
            out.extend_from_slice(&part);
            rest = after;
        }
        if !rest.is_empty() || out.len() != out_size {
            return Err(BAD_PIECES);
        }
        return Ok(out);
    }

    let source_count = usize::from(first & 0x3f);
    if source_count == 0 {
        let (out, after) = read_array(rest, out_size, budget, depth)?;
        if !after.is_empty() {
            return Err(BAD_PIECES);
        }
        return Ok(out);
    }
    let mut sources: Vec<Vec<u8>> = Vec::with_capacity(source_count);
    let mut total = 0usize;
    for _ in 0..source_count {
        let room = out_size.saturating_sub(total);
        let (source, after) = read_array(rest, room, budget, depth)?;
        total = total.saturating_add(source.len());
        sources.push(source);
        rest = after;
    }

    let [q_low, q_high, after @ ..] = rest else {
        return Err(BAD_PIECES);
    };
    let q = u16::from_le_bytes([*q_low, *q_high]);
    rest = after;
    let packed = q & 0x8000 != 0;
    let piece_count = read_header(rest)?.out_size;
    if piece_count > total {
        return Err(BAD_PIECES);
    }
    // Which source each piece comes from, and how many bits its length
    // takes beyond the top one.
    let (from, widths) = if packed {
        let (list, after) = read_array(rest, piece_count, budget, depth)?;
        rest = after;
        let from: Vec<u8> = list.iter().map(|b| b & 15).collect();
        let widths: Vec<u8> = list.iter().map(|b| b >> 4).collect();
        (from, widths)
    } else {
        let (from, after) = read_array(rest, piece_count, budget, depth)?;
        let width_count = piece_count
            .checked_sub(1)
            .filter(|n| *n >= 1)
            .ok_or(BAD_PIECES)?;
        let (widths, after) = read_array(after, width_count, budget, depth)?;
        rest = after;
        if widths.len() != width_count || widths.iter().any(|w| *w > 16) {
            return Err(BAD_PIECES);
        }
        (from, widths)
    };
    if from.len() != piece_count || from.last() != Some(&0) {
        return Err(BAD_PIECES);
    }
    if rest.len() != usize::from(q & 0x3fff) {
        return Err(BAD_PIECES);
    }

    let mut front = MsbReader::forward(rest);
    let mut back = MsbReader::backward(rest);
    let mut lengths: Vec<u32> = Vec::with_capacity(widths.len());
    let mut from_front = true;
    for width in &widths {
        let r = if from_front { &mut front } else { &mut back };
        let width = u32::from(*width);
        lengths.push(with_top_bit(width, r.bits(width)?));
        from_front = !from_front;
    }

    let mut lengths = lengths.into_iter();
    let mut unread: Vec<&[u8]> = sources.iter().map(Vec::as_slice).collect();
    let mut out: Vec<u8> = Vec::with_capacity(out_size);
    let mut pieces = from.iter();
    for source in pieces.by_ref() {
        if *source == 0 {
            // The end of the array has a length of its own in the packed
            // list, one that says nothing.
            if packed {
                lengths.next().ok_or(BAD_PIECES)?;
            }
            break;
        }
        let len = usize::try_from(lengths.next().ok_or(BAD_PIECES)?).map_err(|_| BAD_PIECES)?;
        let unread = usize::from(*source)
            .checked_sub(1)
            .and_then(|index| unread.get_mut(index))
            .ok_or(BAD_PIECES)?;
        let (piece, after) = unread.split_at_checked(len).ok_or(BAD_PIECES)?;
        if len > out_size.saturating_sub(out.len()) {
            return Err(BAD_PIECES);
        }
        out.extend_from_slice(piece);
        *unread = after;
    }
    let all_used = pieces.next().is_none()
        && lengths.next().is_none()
        && unread.iter().all(|source| source.is_empty());
    if !all_used || out.len() != out_size {
        return Err(BAD_PIECES);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn array(input: &[u8], most: usize) -> Result<(Vec<u8>, usize), OodleError> {
        let mut budget = Budget::for_chunk(0x2_0000);
        read_array(input, most, &mut budget, 0).map(|(bytes, rest)| (bytes, rest.len()))
    }

    /// A long header for a coded array.
    fn coded(kind: u8, out_size: usize, body: &[u8]) -> Vec<u8> {
        let v = u64::from(kind) << 36 | ((out_size as u64) - 1) << 18 | body.len() as u64;
        let mut out = v.to_be_bytes()[3..].to_vec();
        out.extend_from_slice(body);
        out
    }

    fn stored(bytes: &[u8]) -> Vec<u8> {
        let mut out = (bytes.len() as u32).to_be_bytes()[1..].to_vec();
        out.extend_from_slice(bytes);
        out
    }

    #[test]
    fn a_stored_array_with_a_long_header() {
        assert_eq!(array(&[0, 0, 3, 7, 8, 9, 0xaa], 3), Ok((vec![7, 8, 9], 1)));
        assert_eq!(array(&[0, 0, 0], 0), Ok((vec![], 0)));
    }

    #[test]
    fn a_stored_array_with_a_short_header() {
        assert_eq!(array(&[0x80, 2, 5, 6], 2), Ok((vec![5, 6], 0)));
    }

    #[test]
    fn an_array_longer_than_its_place_is_refused_before_it_is_read() {
        assert_eq!(array(&[0, 0, 3, 7, 8, 9], 2), Err(TOO_LONG));
        assert_eq!(array(&coded(3, 0x4_0000, &[9]), 0x3_ffff), Err(TOO_LONG));
    }

    #[test]
    fn a_short_coded_header_adds_its_two_sizes() {
        // Body of 1 byte, 9 more bytes of output than that, and one.
        let header = (0x80u32 | 3 << 4) << 16 | 9 << 10 | 1;
        let mut input = header.to_be_bytes()[1..].to_vec();
        input.push(0x33);
        assert_eq!(array(&input, 11), Ok((vec![0x33; 11], 0)));
    }

    #[test]
    fn a_coded_array_no_shorter_than_its_output_is_refused() {
        assert!(array(&coded(3, 2, &[0, 0]), 100).is_err());
    }

    #[test]
    fn headers_cut_short_and_unknown_kinds_are_refused() {
        for input in [
            &[][..],
            &[0],
            &[0, 0],
            &[0x30, 0, 0, 0],
            &[0x60, 0, 0, 0, 0],
            &[0x70, 0],
        ] {
            assert!(array(input, 100).is_err(), "{input:02x?}");
        }
        assert_eq!(
            array(&[0, 0, 5, 1, 2], 100).map(|_| ()),
            Err(OodleError::Malformed("a byte array runs past its chunk"))
        );
    }

    #[test]
    fn runs_of_one_byte() {
        assert_eq!(
            array(&coded(3, 300, &[0x41]), 300),
            Ok((vec![0x41; 300], 0))
        );
    }

    #[test]
    fn runs_copy_from_the_front_on_commands_from_the_back() {
        // Read from the back: 0x01 sets the fill byte to 'x'; 0xfd
        // copies two bytes and repeats the fill fifteen times; 0x00
        // copies fifteen.
        let mut body = vec![0u8];
        body.push(b'x');
        body.extend_from_slice(b"ab");
        body.extend_from_slice(b"0123456789ABCDE");
        body.extend_from_slice(&[0x00, 0xfd, 0x01]);
        let mut expected = b"ab".to_vec();
        expected.extend_from_slice(&[b'x'; 15]);
        expected.extend_from_slice(b"0123456789ABCDE");
        assert_eq!(array(&coded(3, 32, &body), 32), Ok((expected, 0)));
    }

    #[test]
    fn runs_with_two_byte_commands() {
        // 0x1000 + (5 << 6 | 3): copy three, repeat five zeros.
        let word = 0x1000u16 + (5 << 6 | 3);
        let mut body = vec![0u8];
        body.extend_from_slice(b"xyz");
        body.extend_from_slice(&word.to_le_bytes());
        assert_eq!(
            array(&coded(3, 8, &body), 8),
            Ok((b"xyz\0\0\0\0\0".to_vec(), 0))
        );
        // 0x8ff + 2: repeat 256 zeros.
        let body = [0, 0x01, 0x09];
        assert_eq!(array(&coded(3, 256, &body), 256), Ok((vec![0; 256], 0)));
        // 511 + 1: copy 64.
        let mut body = vec![0u8];
        body.extend_from_slice(&[7; 64]);
        body.extend_from_slice(&512u16.to_le_bytes());
        assert_eq!(array(&coded(3, 100, &body), 100).map(|_| ()), Err(BAD_RUNS));
        // The same, and before it (so read after it) three commands
        // that copy nothing and repeat the fill 15, 13 and 15 times.
        let mut body = vec![0u8];
        body.extend_from_slice(&[7; 64]);
        body.extend_from_slice(&[0xff, 0xdf, 0xff]);
        body.extend_from_slice(&512u16.to_le_bytes());
        let mut expected = vec![7u8; 64];
        expected.extend_from_slice(&[0; 43]);
        assert_eq!(array(&coded(3, 107, &body), 107), Ok((expected, 0)));
    }

    #[test]
    fn runs_whose_commands_sit_in_an_array_of_their_own() {
        let mut body = vec![0x80, 2, b'q', 0x01];
        body.extend_from_slice(&[0xff]);
        // 0xff: copy none, repeat the fill fifteen times.  Then 0x01
        // from the inner array sets the fill, too late to matter.
        assert_eq!(array(&coded(3, 15, &body), 15), Ok((vec![0; 15], 0)));
    }

    #[test]
    fn runs_that_ask_for_more_than_they_have_are_refused() {
        for body in [
            &[0u8, 0x01][..],
            &[0, 0x10],
            &[0, 1, 2, 0x00],
            &[0, 0xf0, 0xf0, 0xf0],
            &[0, 0xff, 0x0f],
        ] {
            assert!(array(&coded(3, 20, body), 20).is_err(), "{body:02x?}");
        }
    }

    #[test]
    fn a_composite_joins_arrays_end_to_end() {
        let mut body = vec![2u8];
        body.extend(coded(3, 20, b"a"));
        body.extend(coded(3, 22, b"b"));
        let mut expected = vec![b'a'; 20];
        expected.extend_from_slice(&[b'b'; 22]);
        assert_eq!(array(&coded(5, 42, &body), 42), Ok((expected, 0)));
        assert!(array(&coded(5, 43, &body), 43).is_err());
        assert!(array(&coded(5, 41, &body), 41).is_err());
        body.push(0);
        assert!(array(&coded(5, 42, &body), 42).is_err());
    }

    /// A composite of two sources, thirty bytes each, with the piece
    /// list and the bits of the lengths given.
    fn dealt(pieces: &[u8], length_bits: &[u8]) -> Vec<u8> {
        let mut body = vec![0x80 | 2];
        body.extend(coded(3, 30, b"a"));
        body.extend(coded(3, 30, b"1"));
        body.extend_from_slice(&(0x8000u16 | length_bits.len() as u16).to_le_bytes());
        body.extend(stored(pieces));
        body.extend_from_slice(length_bits);
        coded(5, 60, &body)
    }

    #[test]
    fn a_composite_deals_pieces_from_its_sources() {
        // Twenty from the first source, thirty from the second, ten from
        // the first, then the end.  A length is a top bit and the bits
        // after it: 20 is 1 and 0100, 30 is 1 and 1110, 10 is 1 and 010.
        // The lengths take their bits from the front and the back of the
        // last two bytes in turn.
        let input = dealt(&[0x41, 0x42, 0x31, 0x00], &[0b0100_0100, 0b1110_0000]);
        let mut expected = vec![b'a'; 20];
        expected.extend_from_slice(&[b'1'; 30]);
        expected.extend_from_slice(&[b'a'; 10]);
        assert_eq!(array(&input, 60), Ok((expected, 0)));
    }

    #[test]
    fn a_composite_that_leaves_a_source_unread_is_refused() {
        let input = dealt(&[0x41, 0x42, 0x00], &[0b0100_0000, 0b1110_0000]);
        assert_eq!(array(&input, 60), Err(BAD_PIECES));
    }

    #[test]
    fn a_composite_with_a_piece_from_no_source_or_past_its_end_is_refused() {
        let no_source = dealt(&[0x41, 0x43, 0x31, 0x00], &[0b0100_0100, 0b1110_0000]);
        assert_eq!(array(&no_source, 60), Err(BAD_PIECES));
        let past_end = dealt(&[0x51, 0x42, 0x00], &[0b0100_0000, 0b1110_0000]);
        assert_eq!(array(&past_end, 60), Err(BAD_PIECES));
        let no_end = dealt(&[0x41, 0x42, 0x31], &[0b0100_0100, 0b1110_0000]);
        assert_eq!(array(&no_end, 60), Err(BAD_PIECES));
    }

    #[test]
    fn a_composite_with_sources_and_length_sizes_in_lists_of_their_own() {
        // The same pieces as above.  The end has no length, so there is
        // one size fewer than there are pieces.
        let mut body = vec![0x80 | 2];
        body.extend(coded(3, 30, b"a"));
        body.extend(coded(3, 30, b"1"));
        body.extend_from_slice(&2u16.to_le_bytes());
        body.extend(stored(&[1, 2, 1, 0]));
        body.extend(stored(&[4, 4, 3]));
        body.extend_from_slice(&[0b0100_0100, 0b1110_0000]);
        let mut expected = vec![b'a'; 20];
        expected.extend_from_slice(&[b'1'; 30]);
        expected.extend_from_slice(&[b'a'; 10]);
        assert_eq!(array(&coded(5, 60, &body), 60), Ok((expected, 0)));

        // A size too large for a length, and a list of sizes too short.
        for sizes in [&[4u8, 17, 3][..], &[4, 4]] {
            let mut body = vec![0x80 | 2];
            body.extend(coded(3, 30, b"a"));
            body.extend(coded(3, 30, b"1"));
            body.extend_from_slice(&2u16.to_le_bytes());
            body.extend(stored(&[1, 2, 1, 0]));
            body.extend(stored(sizes));
            body.extend_from_slice(&[0b0100_0100, 0b1110_0000]);
            assert!(array(&coded(5, 60, &body), 60).is_err(), "{sizes:?}");
        }
    }

    #[test]
    fn a_composite_of_no_sources_is_the_one_array_it_holds() {
        let mut body = vec![0x80 | 0x40];
        body.extend(coded(3, 60, b"a"));
        assert_eq!(array(&coded(5, 60, &body), 60), Ok((vec![b'a'; 60], 0)));
        body.push(0);
        assert!(array(&coded(5, 60, &body), 60).is_err());
    }

    /// A run of 0x1000 bytes wrapped in `levels` composites.
    fn nested(levels: usize) -> Vec<u8> {
        let mut inner = coded(3, 0x1000, b"z");
        for _ in 0..levels {
            let mut outer = vec![2u8];
            outer.extend(&inner);
            outer.extend_from_slice(&[0x80, 0]);
            inner = coded(5, 0x1000, &outer);
        }
        inner
    }

    #[test]
    fn arrays_inside_arrays_stop_at_a_depth() {
        assert_eq!(array(&nested(5), 0x1000), Ok((vec![b'z'; 0x1000], 0)));
        assert!(array(&nested(40), 0x1000).is_err());
    }

    #[test]
    fn a_chunk_has_only_so_much_to_unpack() {
        // Each array is a handful of bytes and unpacks to the most an
        // array may.
        let big = coded(3, 0x4_0000, &[9]);
        let mut budget = Budget::for_chunk(0x2_0000);
        assert!(read_array(&big, 0x4_0000, &mut budget, 0).is_ok());
        assert!(read_array(&big, 0x4_0000, &mut budget, 0).is_ok());
        assert!(read_array(&big, 0x4_0000, &mut budget, 0).is_err());
    }
}
