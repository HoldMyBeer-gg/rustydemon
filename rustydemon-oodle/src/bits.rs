//! Bit readers over a run of bytes.
//!
//! A reader takes bytes from the front of its region going up, or from
//! the back going down, and hands out the bits of each byte from the top
//! or from the bottom.  Two readers often share a region, one from each
//! end: each counts the bytes it has used, and the caller checks that the
//! two counts add up to the region.

use crate::OodleError;

const PAST_END: OodleError = OodleError::Malformed("a bit field runs past its region");

/// The low `n` bits set, for `n` up to 32.
fn mask(n: u32) -> u64 {
    1u64.wrapping_shl(n).wrapping_sub(1)
}

/// The next byte of `data` for a reader that has taken `taken` bytes.
fn byte_at(data: &[u8], taken: usize, back: bool) -> Option<u8> {
    let index = if back {
        data.len().checked_sub(taken)?.checked_sub(1)?
    } else {
        taken
    };
    data.get(index).copied()
}

/// Reads fields whose first bit is their most significant, from bytes
/// taken top bit first.
pub(crate) struct MsbReader<'a> {
    data: &'a [u8],
    back: bool,
    /// Bytes moved into `acc`.
    taken: usize,
    /// The unread bits are the low `count` of these.
    acc: u64,
    count: u32,
}

impl<'a> MsbReader<'a> {
    pub(crate) fn forward(data: &'a [u8]) -> Self {
        MsbReader {
            data,
            back: false,
            taken: 0,
            acc: 0,
            count: 0,
        }
    }

    pub(crate) fn backward(data: &'a [u8]) -> Self {
        MsbReader {
            data,
            back: true,
            taken: 0,
            acc: 0,
            count: 0,
        }
    }

    /// A field of `n` bits, `n` no more than 32.
    pub(crate) fn bits(&mut self, n: u32) -> Result<u32, OodleError> {
        debug_assert!(n <= 32);
        while self.count < n {
            let byte = byte_at(self.data, self.taken, self.back).ok_or(PAST_END)?;
            self.acc = self.acc.wrapping_shl(8) | u64::from(byte);
            self.count = self.count.wrapping_add(8);
            self.taken = self.taken.wrapping_add(1);
        }
        self.count = self.count.wrapping_sub(n);
        let field = self.acc.wrapping_shr(self.count) & mask(n);
        u32::try_from(field).map_err(|_| PAST_END)
    }

    pub(crate) fn bit(&mut self) -> Result<bool, OodleError> {
        Ok(self.bits(1)? != 0)
    }

    /// The number of zero bits before the next one bit, which is read
    /// too.  More than `most` zeros is an error.
    pub(crate) fn unary(&mut self, most: u32) -> Result<u32, OodleError> {
        let mut zeros = 0u32;
        while !self.bit()? {
            if zeros >= most {
                return Err(OodleError::Malformed("a unary count is too long"));
            }
            zeros = zeros.wrapping_add(1);
        }
        Ok(zeros)
    }

    /// Bytes this reader has read any bit of.
    pub(crate) fn bytes_used(&self) -> usize {
        let whole_unread = usize::try_from(self.count / 8).unwrap_or(0);
        self.taken.saturating_sub(whole_unread)
    }
}

/// Reads fields whose first bit is their least significant, from bytes
/// taken bottom bit first.
pub(crate) struct LsbReader<'a> {
    data: &'a [u8],
    back: bool,
    taken: usize,
    /// The unread bits are the low `count` of these, the next one lowest.
    acc: u64,
    count: u32,
}

impl<'a> LsbReader<'a> {
    pub(crate) fn forward(data: &'a [u8]) -> Self {
        LsbReader {
            data,
            back: false,
            taken: 0,
            acc: 0,
            count: 0,
        }
    }

    pub(crate) fn backward(data: &'a [u8]) -> Self {
        LsbReader {
            data,
            back: true,
            taken: 0,
            acc: 0,
            count: 0,
        }
    }

    /// The next `n` bits without reading them, `n` no more than 32.  Past
    /// the end of the region they are zeros.
    pub(crate) fn peek(&mut self, n: u32) -> u32 {
        debug_assert!(n <= 32);
        while self.count < n {
            let Some(byte) = byte_at(self.data, self.taken, self.back) else {
                break;
            };
            self.acc |= u64::from(byte).wrapping_shl(self.count);
            self.count = self.count.wrapping_add(8);
            self.taken = self.taken.wrapping_add(1);
        }
        u32::try_from(self.acc & mask(n)).unwrap_or(0)
    }

    /// Reads `n` bits already peeked.  Reading past the region is an
    /// error.
    pub(crate) fn consume(&mut self, n: u32) -> Result<(), OodleError> {
        if n > self.count {
            return Err(PAST_END);
        }
        self.acc = self.acc.wrapping_shr(n);
        self.count = self.count.wrapping_sub(n);
        Ok(())
    }

    /// A field of `n` bits, `n` no more than 32.
    pub(crate) fn bits(&mut self, n: u32) -> Result<u32, OodleError> {
        let field = self.peek(n);
        self.consume(n)?;
        Ok(field)
    }

    /// Bytes this reader has read any bit of.
    pub(crate) fn bytes_used(&self) -> usize {
        let whole_unread = usize::try_from(self.count / 8).unwrap_or(0);
        self.taken.saturating_sub(whole_unread)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn msb_forward_reads_top_bits_first() {
        let mut r = MsbReader::forward(&[0b1010_0000, 0xff]);
        assert_eq!(r.bits(1), Ok(1));
        assert_eq!(r.bits(3), Ok(0b010));
        assert_eq!(r.bytes_used(), 1);
        assert_eq!(r.bits(8), Ok(0x0f));
        assert_eq!(r.bytes_used(), 2);
        assert_eq!(r.bits(4), Ok(0xf));
        assert!(r.bits(1).is_err());
    }

    #[test]
    fn msb_backward_starts_at_the_last_byte() {
        let mut r = MsbReader::backward(&[0x12, 0x34]);
        assert_eq!(r.bits(16), Ok(0x3412));
        assert_eq!(r.bytes_used(), 2);
    }

    #[test]
    fn lsb_forward_reads_bottom_bits_first() {
        let mut r = LsbReader::forward(&[0b0000_0101, 0x80]);
        assert_eq!(r.bits(1), Ok(1));
        assert_eq!(r.bits(2), Ok(0b10));
        assert_eq!(r.bits(13), Ok(0x1000));
        assert!(r.bits(1).is_err());
    }

    #[test]
    fn lsb_backward_starts_at_the_last_byte() {
        let mut r = LsbReader::backward(&[0x12, 0x34]);
        assert_eq!(r.bits(16), Ok(0x1234));
    }

    #[test]
    fn peeking_past_the_end_gives_zeros_and_reading_there_fails() {
        let mut r = LsbReader::forward(&[0xff]);
        assert_eq!(r.peek(11), 0xff);
        assert!(r.consume(9).is_err());
        assert_eq!(r.consume(8), Ok(()));
        assert_eq!(r.bytes_used(), 1);
    }

    #[test]
    fn unary_counts_zeros_up_to_its_limit() {
        let mut r = MsbReader::forward(&[0b0001_0000, 0x00]);
        assert_eq!(r.unary(7), Ok(3));
        assert!(r.unary(4).is_err());
        let mut r = MsbReader::forward(&[0x00, 0x00]);
        assert!(r.unary(255).is_err());
    }

    #[test]
    fn a_field_of_no_bits_reads_nothing() {
        let mut r = MsbReader::forward(&[]);
        assert_eq!(r.bits(0), Ok(0));
        assert_eq!(r.bytes_used(), 0);
        let mut r = LsbReader::backward(&[]);
        assert_eq!(r.bits(0), Ok(0));
    }
}
