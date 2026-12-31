//! Bytes read front to back, never past their end.

use crate::PakError;

/// The longest string this reader takes from a file, in bytes.
pub const MAX_STRING: usize = 1024;

pub struct Bytes<'a>(&'a [u8]);

fn short() -> PakError {
    PakError::Malformed("data is cut short".into())
}

impl<'a> Bytes<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Bytes(data)
    }

    pub fn left(&self) -> usize {
        self.0.len()
    }

    /// What is left, without reading it.
    pub fn peek(&self) -> &'a [u8] {
        self.0
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], PakError> {
        let (head, rest) = self.0.split_at_checked(n).ok_or_else(short)?;
        self.0 = rest;
        Ok(head)
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], PakError> {
        self.take(N)?.try_into().map_err(|_| short())
    }

    pub fn u16(&mut self) -> Result<u16, PakError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    pub fn f32(&mut self) -> Result<f32, PakError> {
        Ok(f32::from_le_bytes(self.array()?))
    }

    pub fn u32(&mut self) -> Result<u32, PakError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub fn i32(&mut self) -> Result<i32, PakError> {
        Ok(i32::from_le_bytes(self.array()?))
    }

    pub fn u64(&mut self) -> Result<u64, PakError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    /// A count of things that each take at least `each` bytes, so a count
    /// larger than what is left to read is refused before anything is
    /// allocated for it.
    pub fn count(&mut self, each: usize) -> Result<usize, PakError> {
        let n = usize::try_from(self.u32()?).map_err(|_| short())?;
        match n.checked_mul(each.max(1)) {
            Some(bytes) if bytes <= self.left() => Ok(n),
            _ => Err(PakError::Malformed(format!(
                "a count of {n} is more than the data left"
            ))),
        }
    }

    /// An Unreal string: a length, then that many bytes of text ending in
    /// a zero, or for a negative length that many UTF-16 units.
    pub fn string(&mut self) -> Result<String, PakError> {
        let len = self.i32()?;
        let units = usize::try_from(len.unsigned_abs()).map_err(|_| short())?;
        let wide = len < 0;
        let bytes = if wide {
            units.checked_mul(2).ok_or_else(short)?
        } else {
            units
        };
        if bytes > MAX_STRING {
            return Err(PakError::Malformed(format!(
                "a string of {bytes} bytes is too long"
            )));
        }
        let raw = self.take(bytes)?;
        let text = if wide {
            let (pairs, _) = raw.as_chunks::<2>();
            let units: Vec<u16> = pairs.iter().map(|p| u16::from_le_bytes(*p)).collect();
            String::from_utf16(&units)
                .map_err(|_| PakError::Malformed("a string is not text".into()))?
        } else {
            String::from_utf8(raw.to_vec())
                .map_err(|_| PakError::Malformed("a string is not text".into()))?
        };
        match text.strip_suffix('\0') {
            Some(text) if !text.contains('\0') => Ok(text.to_owned()),
            None if text.is_empty() => Ok(text),
            _ => Err(PakError::Malformed(
                "a string does not end where it says".into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Vec<u8> {
        let mut b = (s.len() as i32 + 1).to_le_bytes().to_vec();
        b.extend(s.as_bytes());
        b.push(0);
        b
    }

    #[test]
    fn reads_a_string_and_stops_after_it() {
        let mut data = text("Art/Hero/");
        data.extend([7, 0, 0, 0]);
        let mut b = Bytes::new(&data);
        assert_eq!(b.string().unwrap(), "Art/Hero/");
        assert_eq!(b.u32().unwrap(), 7);
        assert_eq!(b.left(), 0);
    }

    #[test]
    fn reads_a_wide_string() {
        let mut data = (-3i32).to_le_bytes().to_vec();
        for unit in [0x732B_u16, 0x5973, 0] {
            data.extend(unit.to_le_bytes());
        }
        assert_eq!(Bytes::new(&data).string().unwrap(), "\u{732B}\u{5973}");
    }

    #[test]
    fn a_length_of_zero_is_an_empty_string() {
        assert_eq!(Bytes::new(&[0; 4]).string().unwrap(), "");
    }

    #[test]
    fn refuses_strings_that_lie() {
        let cases: [&[u8]; 9] = [
            &[],
            &[1, 0, 0],
            &[5, 0, 0, 0, b'a', 0],                   // longer than the data
            &[2, 0, 0, 0, b'a', b'b'],                // no zero at the end
            &[3, 0, 0, 0, b'a', 0, 0],                // a zero inside
            &[2, 0, 0, 0, 0xFF, 0],                   // not UTF-8
            &[0xFF, 0xFF, 0xFF, 0x7F],                // i32::MAX
            &[0, 0, 0, 0x80],                         // i32::MIN
            &[0xFE, 0xFF, 0xFF, 0xFF, 0, 0xD8, 0, 0], // a lone surrogate
        ];
        for case in cases {
            assert!(Bytes::new(case).string().is_err(), "{case:?} was read");
        }
    }

    #[test]
    fn refuses_a_string_over_the_cap() {
        let long = "a".repeat(MAX_STRING);
        assert!(Bytes::new(&text(&long)).string().is_err());
        let fits = "a".repeat(MAX_STRING - 1);
        assert_eq!(Bytes::new(&text(&fits)).string().unwrap(), fits);
    }

    #[test]
    fn a_count_must_fit_in_what_is_left() {
        let mut data = 3u32.to_le_bytes().to_vec();
        data.extend([0; 24]);
        assert_eq!(Bytes::new(&data).count(8).unwrap(), 3);
        assert!(Bytes::new(&data).count(9).is_err());
        let huge = u32::MAX.to_le_bytes();
        assert!(Bytes::new(&huge).count(1).is_err());
        assert!(Bytes::new(&huge).count(usize::MAX).is_err());
    }
}
