//! A cursor over bytes that cannot read past the end.

use crate::MdxError;

#[derive(Clone)]
pub struct Reader<'a> {
    rest: &'a [u8],
    /// What is being read, for error messages.
    what: &'static str,
}

impl<'a> Reader<'a> {
    pub fn new(rest: &'a [u8], what: &'static str) -> Self {
        Reader { rest, what }
    }

    pub fn is_empty(&self) -> bool {
        self.rest.is_empty()
    }

    pub fn rest(&self) -> &'a [u8] {
        self.rest
    }

    pub fn take(&mut self, len: usize) -> Result<&'a [u8], MdxError> {
        let (taken, rest) = self
            .rest
            .split_at_checked(len)
            .ok_or(MdxError::Truncated(self.what))?;
        self.rest = rest;
        Ok(taken)
    }

    /// `count` entries of `size` bytes each.
    pub fn entries(&mut self, count: usize, size: usize) -> Result<&'a [u8], MdxError> {
        self.take(
            count
                .checked_mul(size)
                .ok_or(MdxError::Truncated(self.what))?,
        )
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N], MdxError> {
        let (taken, rest) = self
            .rest
            .split_first_chunk::<N>()
            .ok_or(MdxError::Truncated(self.what))?;
        self.rest = rest;
        Ok(*taken)
    }

    pub fn u32(&mut self) -> Result<u32, MdxError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    pub fn f32(&mut self) -> Result<f32, MdxError> {
        Ok(f32::from_bits(self.u32()?))
    }

    /// Text in a fixed number of bytes, ended early by a zero.
    pub fn text(&mut self, len: usize) -> Result<String, MdxError> {
        let bytes = self.take(len)?;
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(len);
        Ok(String::from_utf8_lossy(bytes.get(..end).unwrap_or(bytes)).into_owned())
    }

    /// A block that starts with its own size, which counts itself.
    pub fn sized(&mut self, what: &'static str) -> Result<Reader<'a>, MdxError> {
        let size = self.u32()? as usize;
        let len = size
            .checked_sub(4)
            .ok_or_else(|| MdxError::Invalid(format!("{what} gives its size as {size} bytes")))?;
        Ok(Reader::new(self.take(len)?, what))
    }

    /// The number after a tag that has to come next.
    pub fn tagged(&mut self, tag: &'static [u8; 4]) -> Result<usize, MdxError> {
        let found = self.array::<4>()?;
        if &found != tag {
            return Err(MdxError::Invalid(format!(
                "{}: expected {}, found {}",
                self.what,
                tag.escape_ascii(),
                found.escape_ascii()
            )));
        }
        Ok(self.u32()? as usize)
    }
}
