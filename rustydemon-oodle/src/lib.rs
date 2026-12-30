//! Decoder for Oodle Kraken compressed data.
//!
//! Written from a prose description of the format and checked against the
//! output of the closed library.  It shares no code with any other decoder.
//!
//! ## Layout
//!
//! A stream is a run of blocks, each unpacking to 0x40000 bytes except the
//! last, which unpacks to what is left.  The stream does not say how long
//! its output is: the caller does.
//!
//! ```text
//! block
//!   u8  flags
//!         0x80  first block of a stream
//!         0x40  stored: the bytes follow as they are
//!         0x0c  in every block seen
//!   u8  6, for Kraken
//! ```
//!
//! Bytes after the last block are left alone: a container may pad a stream
//! to a length of its own.

// Every number here comes from a file: no index or sum goes unchecked.
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)
)]

#[cfg(test)]
mod tests;

/// Errors from decoding a Kraken stream.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum OodleError {
    #[error("Kraken stream ends before its output is complete")]
    Truncated,
    #[error("Kraken stream is malformed: {0}")]
    Malformed(&'static str),
    #[error("Kraken stream uses a feature this decoder does not read: {0}")]
    Unsupported(&'static str),
    #[error("no memory for {0} bytes of output")]
    OutOfMemory(usize),
}

/// The most bytes one block unpacks to.
pub const BLOCK_LEN: usize = 0x4_0000;

const FLAG_STORED: u8 = 0x40;
/// The flag bits a block may carry besides the fixed ones.
const FLAG_FIRST_OR_STORED: u8 = 0xc0;
const FLAGS_FIXED: u8 = 0x0c;
const KRAKEN: u8 = 6;
const HEADER_LEN: usize = 2;

/// Unpacks `input` to exactly `expected_len` bytes.
///
/// `expected_len` is taken on trust only as far as the input bears it
/// out: the output grows a block at a time, as blocks are read.
pub fn decompress(input: &[u8], expected_len: usize) -> Result<Vec<u8>, OodleError> {
    let mut out: Vec<u8> = Vec::new();
    let mut rest = input;
    while out.len() < expected_len {
        let block_len = expected_len.saturating_sub(out.len()).min(BLOCK_LEN);
        let (header, body) = rest
            .split_at_checked(HEADER_LEN)
            .ok_or(OodleError::Truncated)?;
        let (flags, kind) = match header {
            [flags, kind] => (*flags, *kind),
            _ => return Err(OodleError::Truncated),
        };
        if flags & !FLAG_FIRST_OR_STORED != FLAGS_FIXED {
            return Err(OodleError::Malformed("unknown block flags"));
        }
        if kind != KRAKEN {
            return Err(OodleError::Malformed("not a Kraken block"));
        }
        if flags & FLAG_STORED == 0 {
            return Err(OodleError::Unsupported("compressed blocks"));
        }
        let (bytes, after) = body
            .split_at_checked(block_len)
            .ok_or(OodleError::Truncated)?;
        out.try_reserve(block_len)
            .map_err(|_| OodleError::OutOfMemory(block_len))?;
        out.extend_from_slice(bytes);
        rest = after;
    }
    Ok(out)
}
