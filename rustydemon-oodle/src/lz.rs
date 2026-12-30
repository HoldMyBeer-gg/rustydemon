//! A chunk of literals and matches.
//!
//! The chunk holds four byte arrays (literals, commands, the codes of
//! match distances and the codes of lengths), then a tail of bits that
//! finishes the distances and the longest lengths.  Each command copies a
//! few literals and then a match from earlier in the output.

use crate::array::{read_array, Budget};
use crate::bits::MsbReader;
use crate::table::with_top_bit;
use crate::OodleError;

const SHORT: OodleError = OodleError::Malformed("a chunk is too short for what it holds");
const BAD_TAIL: OodleError = OodleError::Malformed("a chunk's bit tail does not come out even");
const BAD_COMMANDS: OodleError =
    OodleError::Malformed("a chunk's commands do not fit its literals and lengths");
const BAD_DISTANCE: OodleError =
    OodleError::Malformed("a match reaches back before the start of the output");
const OVERRUN: OodleError = OodleError::Malformed("a chunk unpacks to more than its length");

/// Bytes at the start of a stream that are kept as they are.
const STREAM_START: usize = 8;
/// The fewest bytes a chunk of this kind takes.
const MIN_BODY: usize = 13;
/// The most lengths too long for a byte that a chunk may have.
const MAX_LONG_LENGTHS: u32 = 512;
/// The distance every recent match is taken to have had when a chunk
/// begins.
const FIRST_DISTANCE: usize = 8;

/// How a chunk's literals are kept.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Literals {
    /// As the difference from the byte one match distance back.
    Delta,
    /// As they are.
    Plain,
}

/// Unpacks a chunk of `chunk_out` bytes onto the end of `out`, which
/// holds everything the stream has unpacked to so far.
pub(crate) fn read_chunk(
    body: &[u8],
    literals: Literals,
    chunk_out: usize,
    out: &mut Vec<u8>,
) -> Result<(), OodleError> {
    if body.len() < MIN_BODY || chunk_out < MIN_BODY {
        return Err(SHORT);
    }
    let chunk_end = out.len().checked_add(chunk_out).ok_or(OVERRUN)?;
    let mut budget = Budget::for_chunk(chunk_out);
    let mut rest = body;
    if out.is_empty() {
        let (start, after) = rest.split_at_checked(STREAM_START).ok_or(SHORT)?;
        out.extend_from_slice(start);
        rest = after;
    }

    if rest.first().is_some_and(|b| b & 0x80 != 0) {
        return Err(OodleError::Unsupported(
            "a chunk with a flag byte before its literals",
        ));
    }
    let (literal_bytes, rest) = read_array(rest, chunk_out, &mut budget, 0)?;
    let (commands, rest) = read_array(rest, chunk_out, &mut budget, 0)?;

    if rest.len() < 3 {
        return Err(SHORT);
    }
    // A first byte with its top bit set is not an array's: it says the
    // distances use the newer codes, and by what they are scaled.
    let (scale, rest) = match rest {
        [first, after @ ..] if first & 0x80 != 0 => (u64::from(first.saturating_sub(127)), after),
        _ => (0, rest),
    };
    let (distance_codes, rest) = read_array(rest, commands.len(), &mut budget, 0)?;
    let (low_parts, rest) = if scale > 1 {
        let (low_parts, rest) = read_array(rest, distance_codes.len(), &mut budget, 0)?;
        if low_parts.len() != distance_codes.len() {
            return Err(BAD_TAIL);
        }
        (low_parts, rest)
    } else {
        (Vec::new(), rest)
    };
    let (length_codes, tail) = read_array(rest, chunk_out / 4, &mut budget, 0)?;

    let mut front = MsbReader::forward(tail);
    let mut back = MsbReader::backward(tail);
    let exp = back.unary(18)?;
    let long_count = with_top_bit(exp, back.bits(exp)?).saturating_sub(1);
    if long_count > MAX_LONG_LENGTHS {
        return Err(BAD_TAIL);
    }

    let mut distances: Vec<u64> = Vec::with_capacity(distance_codes.len());
    let mut low_parts = low_parts.iter();
    let mut from_front = true;
    for code in &distance_codes {
        let r = if from_front { &mut front } else { &mut back };
        from_front = !from_front;
        let code = u32::from(*code);
        let distance = if scale == 0 {
            older_distance(r, code)?
        } else {
            let base = newer_distance(r, code)?;
            match low_parts.next() {
                Some(low) => scale.saturating_mul(base).saturating_add(u64::from(*low)),
                None => base,
            }
        };
        distances.push(distance);
    }

    let mut long_lengths: Vec<u32> = Vec::new();
    let mut from_front = true;
    for _ in 0..long_count {
        let r = if from_front { &mut front } else { &mut back };
        from_front = !from_front;
        let exp = r.unary(12)?.saturating_add(6);
        long_lengths.push(with_top_bit(exp, r.bits(exp)?).saturating_sub(64));
    }
    if front.bytes_used().saturating_add(back.bytes_used()) != tail.len() {
        return Err(BAD_TAIL);
    }

    let mut long_lengths = long_lengths.into_iter();
    let mut lengths: Vec<usize> = Vec::with_capacity(length_codes.len());
    for code in &length_codes {
        let length = match *code {
            255 => long_lengths.next().ok_or(BAD_TAIL)?.saturating_add(258),
            short => u32::from(short).saturating_add(3),
        };
        lengths.push(usize::try_from(length).map_err(|_| BAD_TAIL)?);
    }
    if long_lengths.next().is_some() {
        return Err(BAD_TAIL);
    }

    run_commands(
        &commands,
        literals,
        &literal_bytes,
        &distances,
        &lengths,
        chunk_end,
        out,
    )
}

/// A distance in the older code: the high half of the code says how many
/// bits follow, the low half is the bottom of the distance.
fn older_distance(r: &mut MsbReader, code: u32) -> Result<u64, OodleError> {
    if code < 0xf0 {
        let exp = (code >> 4).saturating_add(4);
        let high = u64::from(with_top_bit(exp, r.bits(exp)?));
        Ok((high << 4)
            .saturating_add(u64::from(code & 15))
            .saturating_sub(248))
    } else {
        let exp = code.saturating_sub(0xf0).saturating_add(4);
        let high = u64::from(with_top_bit(exp, r.bits(exp)?));
        let low = u64::from(r.bits(12)?);
        Ok((high << 12).saturating_add(low).saturating_add(8_322_816))
    }
}

/// A distance in the newer code, before any scale: the high bits of the
/// code say how many bits follow.
fn newer_distance(r: &mut MsbReader, code: u32) -> Result<u64, OodleError> {
    let exp = code >> 3;
    if exp > 26 {
        return Err(BAD_TAIL);
    }
    let top = u64::from((code & 7).saturating_add(8));
    let value = top
        .wrapping_shl(exp)
        .saturating_add(u64::from(r.bits(exp)?));
    Ok(value.saturating_sub(8))
}

fn run_commands(
    commands: &[u8],
    mode: Literals,
    literal_bytes: &[u8],
    distances: &[u64],
    lengths: &[usize],
    chunk_end: usize,
    out: &mut Vec<u8>,
) -> Result<(), OodleError> {
    let mut literal_bytes = literal_bytes;
    let mut distances = distances.iter();
    let mut lengths = lengths.iter();
    let mut recent = [FIRST_DISTANCE; 3];

    for command in commands {
        let literal_count = match command & 3 {
            3 => *lengths.next().ok_or(BAD_COMMANDS)?,
            few => usize::from(few),
        };
        let (run, after) = literal_bytes
            .split_at_checked(literal_count)
            .ok_or(BAD_COMMANDS)?;
        literal_bytes = after;
        let [r0, r1, r2] = recent;
        put_literals(run, mode, r0, chunk_end, out)?;

        recent = match command >> 6 {
            0 => [r0, r1, r2],
            1 => [r1, r0, r2],
            2 => [r2, r0, r1],
            _ => {
                let distance = *distances.next().ok_or(BAD_COMMANDS)?;
                [usize::try_from(distance).map_err(|_| BAD_DISTANCE)?, r0, r1]
            }
        };
        let match_len = match command >> 2 & 15 {
            15 => lengths.next().ok_or(BAD_COMMANDS)?.saturating_add(14),
            short => usize::from(short).saturating_add(2),
        };
        let [distance, ..] = recent;
        put_match(distance, match_len, chunk_end, out)?;
    }

    if distances.next().is_some() || lengths.next().is_some() {
        return Err(BAD_COMMANDS);
    }
    let [r0, ..] = recent;
    put_literals(literal_bytes, mode, r0, chunk_end, out)?;
    if out.len() != chunk_end {
        return Err(BAD_COMMANDS);
    }
    Ok(())
}

fn put_literals(
    run: &[u8],
    mode: Literals,
    distance: usize,
    chunk_end: usize,
    out: &mut Vec<u8>,
) -> Result<(), OodleError> {
    if run.len() > chunk_end.saturating_sub(out.len()) {
        return Err(OVERRUN);
    }
    match mode {
        Literals::Plain => out.extend_from_slice(run),
        Literals::Delta => {
            if run.is_empty() {
                return Ok(());
            }
            let mut behind = out
                .len()
                .checked_sub(distance)
                .filter(|_| distance >= 1)
                .ok_or(BAD_DISTANCE)?;
            for literal in run {
                let earlier = out.get(behind).copied().ok_or(BAD_DISTANCE)?;
                out.push(literal.wrapping_add(earlier));
                behind = behind.saturating_add(1);
            }
        }
    }
    Ok(())
}

/// Copies `len` bytes from `distance` back.  A match longer than its
/// distance repeats what it has just written.
fn put_match(
    distance: usize,
    len: usize,
    chunk_end: usize,
    out: &mut Vec<u8>,
) -> Result<(), OodleError> {
    if len > chunk_end.saturating_sub(out.len()) {
        return Err(OVERRUN);
    }
    if distance == 0 || distance > out.len() {
        return Err(BAD_DISTANCE);
    }
    let mut left = len;
    while left > 0 {
        let from = out.len().saturating_sub(distance);
        let step = left.min(distance);
        out.extend_from_within(from..from.saturating_add(step));
        left = left.saturating_sub(step);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(
        commands: &[u8],
        mode: Literals,
        literal_bytes: &[u8],
        distances: &[u64],
        lengths: &[usize],
        start: &[u8],
        chunk_out: usize,
    ) -> Result<Vec<u8>, OodleError> {
        let mut out = start.to_vec();
        let end = start.len() + chunk_out;
        run_commands(
            commands,
            mode,
            literal_bytes,
            distances,
            lengths,
            end,
            &mut out,
        )?;
        Ok(out)
    }

    const START: &[u8] = b"abcdefgh";

    #[test]
    fn a_command_copies_literals_then_a_match() {
        // Two literals, then a match of 3 from the distance in the list.
        let command = 3 << 6 | 1 << 2 | 2;
        let out = run(&[command], Literals::Plain, b"XY", &[10], &[], START, 5);
        assert_eq!(out.as_deref(), Ok(&b"abcdefghXYabc"[..]));
    }

    #[test]
    fn a_match_longer_than_its_distance_repeats_itself() {
        let command = 3 << 6 | 5 << 2;
        let out = run(&[command], Literals::Plain, b"", &[2], &[], START, 7);
        assert_eq!(out.as_deref(), Ok(&b"abcdefghghghghg"[..]));
    }

    #[test]
    fn the_first_recent_distance_is_eight() {
        let command = 2 << 2;
        let out = run(&[command], Literals::Plain, b"", &[], &[], START, 4);
        assert_eq!(out.as_deref(), Ok(&b"abcdefghabcd"[..]));
    }

    #[test]
    fn a_recent_distance_moves_to_the_front_when_used() {
        // Distances 3 then 5 from the list leave 5, 3, 8.  Using the
        // third gives 8, 5, 3; using the third again gives 3, 8, 5.
        let new = 3 << 6;
        let third = 2 << 6;
        let out = run(
            &[new, new, third, third],
            Literals::Plain,
            b"",
            &[3, 5],
            &[],
            START,
            8,
        );
        assert_eq!(out.as_deref(), Ok(&b"abcdefghfgfgefge"[..]));
    }

    #[test]
    fn long_runs_take_their_lengths_from_the_list_literals_first() {
        // Four literals from the list, then a match of 14 + 3.
        let command = 3 << 6 | 15 << 2 | 3;
        let out = run(
            &[command],
            Literals::Plain,
            b"WXYZ",
            &[1],
            &[4, 3],
            START,
            21,
        );
        let mut expected = b"abcdefghWXYZ".to_vec();
        expected.extend_from_slice(&[b'Z'; 17]);
        assert_eq!(out, Ok(expected));
    }

    #[test]
    fn delta_literals_add_the_byte_one_distance_back() {
        // Against a distance of 8: 'a' + 1, 'b' + 0.  Then a match of 2
        // from 1 back, and a trailing literal against that distance.
        let command = 3 << 6 | 2;
        let out = run(&[command], Literals::Delta, &[1, 0, 2], &[1], &[], START, 5);
        assert_eq!(out.as_deref(), Ok(&b"abcdefghbbbbd"[..]));
    }

    #[test]
    fn trailing_literals_fill_the_chunk() {
        let out = run(&[], Literals::Plain, b"tail", &[], &[], START, 4);
        assert_eq!(out.as_deref(), Ok(&b"abcdefghtail"[..]));
        assert!(run(&[], Literals::Plain, b"tail", &[], &[], START, 5).is_err());
        assert!(run(&[], Literals::Plain, b"tail", &[], &[], START, 3).is_err());
    }

    #[test]
    fn a_match_from_before_the_output_is_refused() {
        let command = 3 << 6;
        for distance in [0, 9, u64::from(u32::MAX), u64::MAX] {
            let out = run(&[command], Literals::Plain, b"", &[distance], &[], START, 2);
            assert_eq!(out, Err(BAD_DISTANCE), "{distance}");
        }
    }

    #[test]
    fn a_match_or_literals_past_the_chunk_are_refused() {
        let out = run(&[15 << 2], Literals::Plain, b"", &[], &[100], START, 50);
        assert_eq!(out, Err(OVERRUN));
        let out = run(&[3], Literals::Plain, &[0; 60], &[], &[60], START, 50);
        assert_eq!(out, Err(OVERRUN));
    }

    #[test]
    fn lists_that_run_dry_or_are_left_over_are_refused() {
        let new = 3 << 6;
        assert_eq!(
            run(&[new], Literals::Plain, b"", &[], &[], START, 2),
            Err(BAD_COMMANDS)
        );
        assert_eq!(
            run(&[3], Literals::Plain, b"abc", &[], &[], START, 5),
            Err(BAD_COMMANDS)
        );
        assert_eq!(
            run(&[2], Literals::Plain, b"a", &[], &[], START, 4),
            Err(BAD_COMMANDS)
        );
        assert_eq!(
            run(&[0], Literals::Plain, b"", &[8], &[], START, 2),
            Err(BAD_COMMANDS)
        );
        assert_eq!(
            run(&[0], Literals::Plain, b"", &[], &[3], START, 2),
            Err(BAD_COMMANDS)
        );
    }

    #[test]
    fn distances_in_the_older_code() {
        // Code 0 with four zero bits is the shortest: 8.
        let mut r = MsbReader::forward(&[0x00]);
        assert_eq!(older_distance(&mut r, 0x00), Ok(8));
        // Code 0x13: five bits, here 1: ((32 + 1) << 4) + 3 - 248.
        let mut r = MsbReader::forward(&[0b0000_1000]);
        assert_eq!(older_distance(&mut r, 0x13), Ok(283));
        // Code 0xf0: four bits, then twelve.
        let mut r = MsbReader::forward(&[0b0001_0000, 0b0000_0010]);
        assert_eq!(older_distance(&mut r, 0xf0), Ok(8_322_816 + (17 << 12) + 2));
        let mut r = MsbReader::forward(&[0xff; 8]);
        let _ = older_distance(&mut r, 0xff);
    }

    #[test]
    fn distances_in_the_newer_code() {
        let mut r = MsbReader::forward(&[]);
        assert_eq!(newer_distance(&mut r, 0x03), Ok(3));
        // Three bits follow, here 0b101: ((8 + 2) << 3) + 5 - 8.
        let mut r = MsbReader::forward(&[0b1010_0000]);
        assert_eq!(newer_distance(&mut r, 3 << 3 | 2), Ok(77));
        let mut r = MsbReader::forward(&[0xff; 8]);
        assert!(newer_distance(&mut r, 27 << 3).is_err());
        let mut r = MsbReader::forward(&[0xff; 8]);
        assert_eq!(
            newer_distance(&mut r, 26 << 3 | 7),
            Ok((15 << 26) + (1 << 26) - 1 - 8)
        );
    }

    #[test]
    fn a_chunk_too_short_to_be_one_is_refused() {
        let mut out = Vec::new();
        assert_eq!(
            read_chunk(&[0; 12], Literals::Plain, 100, &mut out),
            Err(SHORT)
        );
        assert_eq!(
            read_chunk(&[0; 13], Literals::Plain, 12, &mut out),
            Err(SHORT)
        );
        assert!(out.is_empty());
    }

    #[test]
    fn a_flag_byte_before_the_literals_is_not_read() {
        let mut out = Vec::new();
        let mut body = vec![0u8; 8];
        body.extend_from_slice(&[0x80; 8]);
        assert!(matches!(
            read_chunk(&body, Literals::Plain, 100, &mut out),
            Err(OodleError::Unsupported(_))
        ));
    }
}
