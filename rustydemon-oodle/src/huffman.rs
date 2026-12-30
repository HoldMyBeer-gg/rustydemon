//! Byte arrays coded with a Huffman code of up to 11 bits.
//!
//! The body opens with the code's lengths, then holds the code words in
//! three streams read in turn, or in two such groups of three.

use crate::bits::{LsbReader, MsbReader};
use crate::table::{symbol_ranges, unary_values, unzigzag, with_top_bit};
use crate::OodleError;

const BAD_TABLE: OodleError = OodleError::Malformed("a Huffman table is not a whole code");
const BAD_STREAMS: OodleError = OodleError::Malformed("Huffman streams do not fit their array");

/// The longest code word.
const MAX_LEN: u32 = 11;
/// One slot for every value of a longest code word.
const SLOTS: u32 = 1 << MAX_LEN;

/// A symbol and the length of its code word, in the order a table
/// lists them.
type Lengths = Vec<(u8, u8)>;

/// Unpacks a body to `out_size` bytes.
pub(crate) fn decode(
    body: &[u8],
    out_size: usize,
    two_groups: bool,
) -> Result<Vec<u8>, OodleError> {
    let mut r = MsbReader::forward(body);
    let lengths = read_lengths(&mut r)?;
    if let [(only, _)] = lengths.as_slice() {
        return Ok(vec![*only; out_size]);
    }
    let lookup = build_lookup(lengths)?;
    let area = body.get(r.bytes_used()..).ok_or(BAD_STREAMS)?;

    let mut out = Vec::with_capacity(out_size);
    if two_groups {
        if area.len() < 6 {
            return Err(BAD_STREAMS);
        }
        let ([a, b, c], groups) = area.split_first_chunk().ok_or(BAD_STREAMS)?;
        let first_len = usize::from(*a) | usize::from(*b) << 8 | usize::from(*c) << 16;
        let (first, second) = groups.split_at_checked(first_len).ok_or(BAD_STREAMS)?;
        let half = out_size.saturating_add(1) / 2;
        read_group(first, half, &lookup, &mut out)?;
        read_group(second, out_size.saturating_sub(half), &lookup, &mut out)?;
    } else {
        if area.len() < 3 {
            return Err(BAD_STREAMS);
        }
        read_group(area, out_size, &lookup, &mut out)?;
    }
    Ok(out)
}

/// Reads `count` symbols from a group of three streams.
fn read_group(
    group: &[u8],
    count: usize,
    lookup: &[u16],
    out: &mut Vec<u8>,
) -> Result<(), OodleError> {
    let ([a, b], streams) = group.split_first_chunk().ok_or(BAD_STREAMS)?;
    let first_len = usize::from(u16::from_le_bytes([*a, *b]));
    let (first, shared) = streams.split_at_checked(first_len).ok_or(BAD_STREAMS)?;
    let mut readers = [
        LsbReader::forward(first),
        LsbReader::backward(shared),
        LsbReader::forward(shared),
    ];
    let mut turn = readers.iter_mut();
    for _ in 0..count {
        let r = match turn.next() {
            Some(r) => r,
            None => {
                turn = readers.iter_mut();
                turn.next().ok_or(BAD_STREAMS)?
            }
        };
        let slot = usize::try_from(r.peek(MAX_LEN)).map_err(|_| BAD_STREAMS)?;
        let entry = lookup.get(slot).copied().ok_or(BAD_STREAMS)?;
        let [symbol, len] = entry.to_le_bytes();
        r.consume(u32::from(len))?;
        out.push(symbol);
    }
    let [zero, one, two] = &readers;
    if zero.bytes_used() != first.len()
        || one.bytes_used().saturating_add(two.bytes_used()) != shared.len()
    {
        return Err(BAD_STREAMS);
    }
    Ok(())
}

/// A table from the next 11 bits of a stream, taken bottom bit first, to
/// the symbol whose code word they start with: the symbol in the low
/// byte and the word's length in the high one.
fn build_lookup(mut lengths: Lengths) -> Result<Vec<u16>, OodleError> {
    // Shortest first, and within a length the order the table gave.
    lengths.sort_by_key(|(_, len)| *len);
    let mut lookup = vec![0u16; SLOTS as usize];
    let mut slot = 0u32;
    for (symbol, len) in lengths {
        let len32 = u32::from(len);
        if len32 == 0 || len32 > MAX_LEN {
            return Err(BAD_TABLE);
        }
        let span = with_top_bit(MAX_LEN.saturating_sub(len32), 0);
        let end = slot.saturating_add(span);
        if end > SLOTS {
            return Err(BAD_TABLE);
        }
        let entry = u16::from_le_bytes([symbol, len]);
        for word in slot..end {
            // A code word is read top bit first from a stream that hands
            // its bits out bottom first: turn the word around.
            let turned = word
                .reverse_bits()
                .wrapping_shr(32u32.saturating_sub(MAX_LEN));
            let index = usize::try_from(turned).map_err(|_| BAD_TABLE)?;
            *lookup.get_mut(index).ok_or(BAD_TABLE)? = entry;
        }
        slot = end;
    }
    if slot != SLOTS {
        return Err(BAD_TABLE);
    }
    Ok(lookup)
}

fn checked_len(len: i32) -> Result<u8, OodleError> {
    u8::try_from(len)
        .ok()
        .filter(|len| (1..=MAX_LEN).contains(&u32::from(*len)))
        .ok_or(BAD_TABLE)
}

fn read_lengths(r: &mut MsbReader) -> Result<Lengths, OodleError> {
    if !r.bit()? {
        if r.bit()? {
            read_dense(r)
        } else {
            read_sparse(r)
        }
    } else if !r.bit()? {
        read_newer(r)
    } else {
        Err(BAD_TABLE)
    }
}

/// A count of 1 or more: runs of symbols and the gaps between them.
fn read_count(r: &mut MsbReader) -> Result<u32, OodleError> {
    let exp = r.unary(7)?.saturating_add(1);
    Ok(with_top_bit(exp, r.bits(exp)?).saturating_sub(1))
}

/// The older table that walks every byte value: runs of symbols, each
/// length told as a difference from a running guess.
fn read_dense(r: &mut MsbReader) -> Result<Lengths, OodleError> {
    let k = r.bits(2)?;
    let starts_with_symbols = r.bit()?;
    let most_zeros = 20u32.wrapping_shr(k);
    let mut lengths = Lengths::new();
    let mut sym = 0u32;
    let mut guess = 32i32;
    let mut first = true;
    loop {
        if !(first && starts_with_symbols) {
            sym = sym.saturating_add(read_count(r)?);
            if sym >= 256 {
                break;
            }
        }
        first = false;
        let run = read_count(r)?;
        let end = sym.saturating_add(run);
        if end > 256 {
            return Err(BAD_TABLE);
        }
        for value in sym..end {
            let z = r.unary(most_zeros)?;
            let v = z.wrapping_shl(k).saturating_add(r.bits(k)?);
            let len = unzigzag(v).saturating_add(guess.saturating_add(2) / 4);
            let len8 = checked_len(len)?;
            guess = len.saturating_add(guess.saturating_mul(3).saturating_add(2) / 4);
            lengths.push((u8::try_from(value).map_err(|_| BAD_TABLE)?, len8));
        }
        sym = end;
        if sym == 256 {
            break;
        }
    }
    if sym != 256 || lengths.len() < 2 {
        return Err(BAD_TABLE);
    }
    Ok(lengths)
}

/// The older table that names each symbol it has.
fn read_sparse(r: &mut MsbReader) -> Result<Lengths, OodleError> {
    let n = r.bits(8)?;
    if n == 0 {
        return Err(BAD_TABLE);
    }
    if n == 1 {
        let only = u8::try_from(r.bits(8)?).map_err(|_| BAD_TABLE)?;
        return Ok(vec![(only, 1)]);
    }
    let width = r.bits(3)?;
    if width > 4 {
        return Err(BAD_TABLE);
    }
    let mut lengths = Lengths::new();
    for _ in 0..n {
        let symbol = u8::try_from(r.bits(8)?).map_err(|_| BAD_TABLE)?;
        let len = i32::try_from(r.bits(width)?.saturating_add(1)).map_err(|_| BAD_TABLE)?;
        lengths.push((symbol, checked_len(len)?));
    }
    Ok(lengths)
}

/// The newer table: every length as a difference from a running sum,
/// then the byte values as runs and gaps.
fn read_newer(r: &mut MsbReader) -> Result<Lengths, OodleError> {
    let k = r.bits(2)?;
    let n = usize::try_from(r.bits(8)?.saturating_add(1)).map_err(|_| BAD_TABLE)?;
    let unary = unary_values(r, n)?;
    let (own, extra) = unary.split_at_checked(n).ok_or(BAD_TABLE)?;
    let mut lens = Vec::with_capacity(n);
    let mut sum = 30i32;
    for u in own {
        let v = u.wrapping_shl(k).saturating_add(r.bits(k)?);
        let d = unzigzag(v);
        let len = d.saturating_add(sum / 4).saturating_add(1);
        lens.push(checked_len(len)?);
        sum = sum.saturating_add(d);
        if sum < 0 {
            return Err(BAD_TABLE);
        }
    }
    let symbols = symbol_ranges(r, n, extra)?;
    Ok(symbols.into_iter().zip(lens).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Packs fields given as (value, bits), first bit the most significant.
    pub(crate) fn msb_bits(fields: &[(u32, u32)]) -> Vec<u8> {
        let mut bits: Vec<bool> = Vec::new();
        for (value, n) in fields {
            for i in (0..*n).rev() {
                bits.push(value >> i & 1 == 1);
            }
        }
        bits.chunks(8)
            .map(|c| {
                c.iter()
                    .enumerate()
                    .fold(0u8, |b, (i, on)| b | (u8::from(*on) << (7 - i)))
            })
            .collect()
    }

    /// A sparse table of the symbols and lengths given.
    fn sparse_table(symbols: &[(u8, u32)]) -> Vec<u8> {
        let mut fields = vec![(0, 1), (0, 1), (symbols.len() as u32, 8), (4, 3)];
        for (symbol, len) in symbols {
            fields.push((u32::from(*symbol), 8));
            fields.push((len - 1, 4));
        }
        msb_bits(&fields)
    }

    /// One group holding `words` as (code, length), dealt to the three
    /// streams in turn.
    fn group(words: &[(u32, u32)]) -> Vec<u8> {
        let mut streams: [Vec<bool>; 3] = Default::default();
        for (i, (code, len)) in words.iter().enumerate() {
            for bit in (0..*len).rev() {
                streams[i % 3].push(code >> bit & 1 == 1);
            }
        }
        let pack = |bits: &Vec<bool>| -> Vec<u8> {
            bits.chunks(8)
                .map(|c| {
                    c.iter()
                        .enumerate()
                        .fold(0u8, |b, (i, on)| b | (u8::from(*on) << i))
                })
                .collect()
        };
        let [zero, one, two] = streams.each_ref().map(pack);
        let mut out = (zero.len() as u16).to_le_bytes().to_vec();
        out.extend(zero);
        out.extend(two);
        out.extend(one.iter().rev());
        out
    }

    // a = 0, b = 10, c = 110, d = 111.
    const ABCD: [(u8, u32); 4] = [(b'a', 1), (b'b', 2), (b'c', 3), (b'd', 3)];

    fn word(symbol: u8) -> (u32, u32) {
        match symbol {
            b'a' => (0b0, 1),
            b'b' => (0b10, 2),
            b'c' => (0b110, 3),
            _ => (0b111, 3),
        }
    }

    fn body(text: &[u8]) -> Vec<u8> {
        let mut body = sparse_table(&ABCD);
        body.extend(group(&text.iter().map(|s| word(*s)).collect::<Vec<_>>()));
        body
    }

    #[test]
    fn three_streams_are_read_in_turn() {
        let text = b"abacabadabacabaddcbaabcd";
        assert_eq!(decode(&body(text), text.len(), false), Ok(text.to_vec()));
    }

    #[test]
    fn two_groups_split_the_output_in_half() {
        let text = b"abacabadabacabaddcbaabcdc";
        let (first, second) = text.split_at(13);
        let one = group(&first.iter().map(|s| word(*s)).collect::<Vec<_>>());
        let two = group(&second.iter().map(|s| word(*s)).collect::<Vec<_>>());
        let mut body = sparse_table(&ABCD);
        body.extend_from_slice(&(one.len() as u32).to_le_bytes()[..3]);
        body.extend(one);
        body.extend(two);
        assert_eq!(decode(&body, text.len(), true), Ok(text.to_vec()));
    }

    #[test]
    fn symbols_of_one_length_keep_the_order_the_table_gave() {
        // Listed d before c: d takes 110 and c takes 111.
        let mut body = sparse_table(&[(b'a', 1), (b'b', 2), (b'd', 3), (b'c', 3)]);
        body.extend(group(&[(0b110, 3), (0b111, 3), (0b0, 1), (0b10, 2)]));
        assert_eq!(decode(&body, 4, false), Ok(b"dcab".to_vec()));
    }

    #[test]
    fn a_table_of_one_symbol_fills_the_array() {
        let body = msb_bits(&[(0, 1), (0, 1), (1, 8), (0x5a, 8)]);
        assert_eq!(decode(&body, 7, false), Ok(vec![0x5a; 7]));
    }

    #[test]
    fn a_code_with_room_left_or_too_full_is_refused() {
        let short = sparse_table(&[(b'a', 1), (b'b', 2), (b'c', 3)]);
        let over = sparse_table(&[(b'a', 1), (b'b', 1), (b'c', 1)]);
        for table in [short, over] {
            let mut body = table;
            body.extend(group(&[(0, 1), (0, 1), (0, 1)]));
            assert_eq!(decode(&body, 3, false), Err(BAD_TABLE));
        }
    }

    #[test]
    fn every_cut_and_a_spare_byte_is_an_error() {
        let text = b"abacabadabacabaddcbaabcd";
        let whole = body(text);
        for cut in 0..whole.len() {
            assert!(
                decode(&whole[..cut], text.len(), false).is_err(),
                "cut at {cut}"
            );
        }
        let mut longer = whole.clone();
        longer.push(0);
        assert!(decode(&longer, text.len(), false).is_err());
    }

    #[test]
    fn a_first_stream_longer_than_its_group_is_refused() {
        let mut body = sparse_table(&ABCD);
        body.extend_from_slice(&[0xff, 0xff, 0, 0, 0]);
        assert_eq!(decode(&body, 5, false), Err(BAD_STREAMS));
    }

    #[test]
    fn a_dense_table_gives_every_listed_symbol_a_length() {
        // k = 0, starting with symbols: a run of 2 at 0, then a gap of
        // 254 to the end.  Both lengths 1: the guess starts at 8, so each
        // is told as a difference.
        let mut fields = vec![(0, 1), (1, 1), (0, 2), (1, 1)];
        // Run of 2: unary 0, then one bit: 2 + 1 - 1.
        fields.extend([(1, 1), (1, 1)]);
        // Length 1 from a guess of (32 + 2) / 4 = 8: -7, zigzag 13.
        fields.extend([(0, 13), (1, 1)]);
        // The guess is now 1 + (96 + 2) / 4 = 25, giving 6: -5, zigzag 9.
        fields.extend([(0, 9), (1, 1)]);
        // Gap of 254: unary 6, then seven bits: 128 + 127 - 1.
        fields.extend([(0, 6), (1, 1), (127, 7)]);
        let mut r_bytes = msb_bits(&fields);
        r_bytes.push(0);
        let mut r = MsbReader::forward(&r_bytes);
        assert_eq!(read_lengths(&mut r), Ok(vec![(0, 1), (1, 1)]));
    }

    #[test]
    fn a_newer_table_of_two_symbols() {
        // k = 0, n = 2.  Two present of 256 possible: the extra count
        // comes in a number below 4, here 1.  Unary values: two lengths
        // and one gap size.
        let mut fields = vec![(1, 1), (0, 1), (0, 2), (1, 8), (1, 2)];
        // Length 1 from a sum of 30: 1 = d + 7 + 1, d = -7, zigzag 13.
        fields.extend([(0, 13), (1, 1)]);
        // The sum is 23: 1 = d + 5 + 1, d = -5, zigzag 9.
        fields.extend([(0, 9), (1, 1)]);
        // The gap's size: x = 0.
        fields.extend([(1, 1)]);
        // The gap: one bit, 1, so 2 + 1 - 1 = 2.
        fields.extend([(1, 1)]);
        let bytes = msb_bits(&fields);
        let mut r = MsbReader::forward(&bytes);
        assert_eq!(read_lengths(&mut r), Ok(vec![(2, 1), (3, 1)]));
    }

    #[test]
    fn no_table_of_any_three_bytes_panics() {
        for a in 0..=255u8 {
            for b in (0..=255u8).step_by(5) {
                for c in [0x00, 0x55, 0xff] {
                    let _ = decode(&[a, b, c, 0, 0, 0, 0, 0, 0, 0, 0, 0], 40, false);
                    let _ = decode(&[a, b, c, 0xff, 0xff, 0xff, 0xff, 0xff], 40, true);
                }
            }
        }
    }
}
