//! Pieces the Huffman and tANS tables share.

use crate::bits::MsbReader;
use crate::OodleError;

const BAD: OodleError = OodleError::Malformed("a list of symbols does not fit in a byte's values");

/// The longest run of zeros read where a table sets no smaller limit.
pub(crate) const UNARY_MOST: u32 = 255;

/// 0, 1, 2, 3, 4 stand for 0, -1, 1, -2, 2.
pub(crate) fn unzigzag(v: u32) -> i32 {
    let half = i32::try_from(v / 2).unwrap_or(i32::MAX);
    if v.is_multiple_of(2) {
        half
    } else {
        half.saturating_neg().saturating_sub(1)
    }
}

/// `2^exp + low`, for a field of `exp` bits already read into `low`.
pub(crate) fn with_top_bit(exp: u32, low: u32) -> u32 {
    1u32.checked_shl(exp).unwrap_or(0).saturating_add(low)
}

/// A number below `size` in the fewest bits: the first few values take
/// one bit less than the rest.  `size` is 2 or more.
fn truncated_binary(r: &mut MsbReader, size: u32) -> Result<u32, OodleError> {
    let top = size.saturating_sub(1).max(1);
    let width = 32u32.saturating_sub(top.leading_zeros());
    let short_values = with_top_bit(width, 0).saturating_sub(size);
    let s = r.bits(width.saturating_sub(1))?;
    if s < short_values {
        return Ok(s);
    }
    let b = r.bits(1)?;
    Ok(s.saturating_mul(2)
        .saturating_add(b)
        .saturating_sub(short_values))
}

/// The unary values a newer table opens with: one for each of its
/// `symbols`, then as many more as describe which byte values those are.
/// Returns them all, the first `symbols` of them the table's own.
pub(crate) fn unary_values(r: &mut MsbReader, symbols: usize) -> Result<Vec<u32>, OodleError> {
    let extra = if symbols < 256 {
        let n = u32::try_from(symbols).map_err(|_| BAD)?;
        truncated_binary(r, n.min(257u32.saturating_sub(n)).saturating_mul(2))?
    } else {
        0
    };
    let total = symbols.saturating_add(usize::try_from(extra).map_err(|_| BAD)?);
    let mut values = Vec::with_capacity(total);
    for _ in 0..total {
        values.push(r.unary(UNARY_MOST)?);
    }
    Ok(values)
}

/// Which byte values a table's `symbols` are, in increasing order.  They
/// come as runs with gaps between, sized by the numbers in `extra`.
pub(crate) fn symbol_ranges(
    r: &mut MsbReader,
    symbols: usize,
    extra: &[u32],
) -> Result<Vec<u8>, OodleError> {
    let mut out: Vec<u8> = Vec::with_capacity(symbols);
    let mut sizes = extra.iter().copied();
    let gap_size = |r: &mut MsbReader, x: Option<u32>| -> Result<u32, OodleError> {
        let x = x.filter(|x| *x < 8).ok_or(BAD)?;
        let exp = x.saturating_add(1);
        Ok(with_top_bit(exp, r.bits(exp)?).saturating_sub(1))
    };

    let mut sym = 0u32;
    if extra.len() % 2 == 1 {
        sym = gap_size(r, sizes.next())?;
    }
    for _ in 0..extra.len() / 2 {
        let x = sizes.next().filter(|x| *x <= 8).ok_or(BAD)?;
        let run = with_top_bit(x, r.bits(x)?);
        let gap = gap_size(r, sizes.next())?;
        let end = sym.saturating_add(run);
        push_run(&mut out, sym, end)?;
        sym = end.saturating_add(gap);
    }
    let left = symbols
        .checked_sub(out.len())
        .filter(|n| *n >= 1)
        .ok_or(BAD)?;
    let end = sym.saturating_add(u32::try_from(left).map_err(|_| BAD)?);
    push_run(&mut out, sym, end)?;
    if out.len() != symbols {
        return Err(BAD);
    }
    Ok(out)
}

/// Adds the byte values from `start` up to but not including `end`.
fn push_run(out: &mut Vec<u8>, start: u32, end: u32) -> Result<(), OodleError> {
    if end > 256 || start >= end {
        return Err(BAD);
    }
    for value in start..end {
        out.push(u8::try_from(value).map_err(|_| BAD)?);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unzigzag_alternates_sign() {
        let got: Vec<i32> = (0..7).map(unzigzag).collect();
        assert_eq!(got, [0, -1, 1, -2, 2, -3, 3]);
        let _ = unzigzag(u32::MAX);
    }

    #[test]
    fn truncated_binary_of_five_values() {
        // Five values: 0, 1 and 2 take two bits, 3 and 4 take three.
        let mut r = MsbReader::forward(&[0b00_01_10_11, 0b0111_0000]);
        let got: Vec<u32> = (0..5)
            .map(|_| truncated_binary(&mut r, 5).unwrap())
            .collect();
        assert_eq!(got, [0, 1, 2, 3, 4]);
    }

    #[test]
    fn truncated_binary_of_two_values_is_one_bit() {
        let mut r = MsbReader::forward(&[0b1000_0000]);
        assert_eq!(truncated_binary(&mut r, 2), Ok(1));
        assert_eq!(truncated_binary(&mut r, 2), Ok(0));
    }

    #[test]
    fn with_no_extra_values_the_symbols_start_at_zero() {
        let mut r = MsbReader::forward(&[]);
        assert_eq!(symbol_ranges(&mut r, 3, &[]), Ok(vec![0, 1, 2]));
    }

    #[test]
    fn an_odd_extra_value_is_a_gap_before_the_first_symbol() {
        // x = 2: three bits 0b101, gap = 8 + 5 - 1 = 12.
        let mut r = MsbReader::forward(&[0b1010_0000]);
        assert_eq!(symbol_ranges(&mut r, 2, &[2]), Ok(vec![12, 13]));
    }

    #[test]
    fn a_pair_of_extra_values_is_a_run_then_a_gap() {
        // Run: x = 1, bit 1, so 3 symbols.  Gap: x = 0, bit 0, so 1.
        let mut r = MsbReader::forward(&[0b1000_0000]);
        assert_eq!(symbol_ranges(&mut r, 5, &[1, 0]), Ok(vec![0, 1, 2, 4, 5]));
    }

    #[test]
    fn symbols_past_the_last_byte_value_are_refused() {
        let mut r = MsbReader::forward(&[]);
        assert!(symbol_ranges(&mut r, 257, &[]).is_err());
        // A gap of 255 leaves room for one symbol and no more.
        let mut r = MsbReader::forward(&[0x00, 0x00]);
        assert_eq!(symbol_ranges(&mut r, 1, &[7]), Ok(vec![255]));
        let mut r = MsbReader::forward(&[0x00, 0x00]);
        assert!(symbol_ranges(&mut r, 2, &[7]).is_err());
    }

    #[test]
    fn runs_that_leave_no_symbol_for_the_last_one_are_refused() {
        let mut r = MsbReader::forward(&[0b1000_0000]);
        assert!(symbol_ranges(&mut r, 3, &[1, 0]).is_err());
        let mut r = MsbReader::forward(&[0xff, 0xff, 0xff]);
        assert!(symbol_ranges(&mut r, 3, &[9, 0]).is_err());
        let mut r = MsbReader::forward(&[0xff, 0xff, 0xff]);
        assert!(symbol_ranges(&mut r, 3, &[0, 8]).is_err());
    }
}
