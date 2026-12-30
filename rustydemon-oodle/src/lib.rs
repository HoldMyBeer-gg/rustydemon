//! Decoder for Oodle Kraken compressed data.
//!
//! Written from a prose description of the format and checked against the
//! output of the closed library.  It shares no code with any other decoder.
//!
//! ## Layout
//!
//! A stream is a run of blocks, each unpacking to 0x40000 bytes except the
//! last, which unpacks to what is left.  The stream does not say how long
//! its output is: the caller does.  A block is stored as it is, or is one
//! byte repeated, or holds one or two chunks of 0x20000 bytes.  A chunk is
//! a byte array, or literals and matches whose parts are byte arrays; a
//! match may reach back to any earlier byte of the stream.
//!
//! The input must end where the last block does.  A container that pads
//! its streams hands over the stream without the padding.

// Every number here comes from a file: no index or sum goes unchecked.
#![forbid(unsafe_code)]
#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)
)]

mod array;
mod bits;
mod huffman;
mod lz;
mod table;
mod tans;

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
    #[error("Oodle codec {0} is not read, only Kraken")]
    UnsupportedCodec(u8),
    #[error("no memory for {0} bytes of output")]
    OutOfMemory(usize),
}

/// The most bytes one block unpacks to.
pub const BLOCK_LEN: usize = 0x4_0000;

/// The most bytes one chunk of a block unpacks to.
const CHUNK_LEN: usize = 0x2_0000;

const KRAKEN: u8 = 6;
/// The other members of the family, which share the block header.
const OTHER_CODECS: [u8; 4] = [5, 10, 11, 12];

/// Unpacks `input` to exactly `expected_len` bytes.
///
/// `expected_len` is taken on trust only as far as the input bears it
/// out: the output grows a block at a time, as blocks are read.
pub fn decompress(input: &[u8], expected_len: usize) -> Result<Vec<u8>, OodleError> {
    let mut out: Vec<u8> = Vec::new();
    let mut rest = input;
    while out.len() < expected_len {
        let block_len = expected_len.saturating_sub(out.len()).min(BLOCK_LEN);
        out.try_reserve(block_len)
            .map_err(|_| OodleError::OutOfMemory(block_len))?;
        rest = read_block(rest, block_len, &mut out)?;
    }
    if !rest.is_empty() {
        return Err(OodleError::Malformed("bytes after the last block"));
    }
    Ok(out)
}

/// Reads the block `input` opens with onto the end of `out` and returns
/// the input after it.
fn read_block<'a>(
    input: &'a [u8],
    block_len: usize,
    out: &mut Vec<u8>,
) -> Result<&'a [u8], OodleError> {
    let [flags, codec, rest @ ..] = input else {
        return Err(OodleError::Truncated);
    };
    if flags & 0x3f != 0x0c {
        return Err(OodleError::Malformed("unknown block flags"));
    }
    match codec & 0x7f {
        KRAKEN => {}
        other if OTHER_CODECS.contains(&other) => {
            return Err(OodleError::UnsupportedCodec(other));
        }
        _ => return Err(OodleError::Malformed("not an Oodle block")),
    }
    let has_checksum = codec & 0x80 != 0;
    if flags & 0x40 != 0 {
        let (bytes, rest) = rest
            .split_at_checked(block_len)
            .ok_or(OodleError::Truncated)?;
        out.extend_from_slice(bytes);
        return Ok(rest);
    }

    let ([a, b, c], rest) = rest.split_first_chunk().ok_or(OodleError::Truncated)?;
    let word = u32::from(*a) << 16 | u32::from(*b) << 8 | u32::from(*c);
    let size = word & 0x3_ffff;
    if size == 0x3_ffff {
        // No payload: the block is one byte, repeated.
        if word >> 18 != 1 {
            return Err(OodleError::Unsupported(
                "a block that is neither bytes nor a fill",
            ));
        }
        let [fill, rest @ ..] = rest else {
            return Err(OodleError::Truncated);
        };
        out.resize(out.len().saturating_add(block_len), *fill);
        return Ok(rest);
    }
    if word >> 20 != 0 {
        return Err(OodleError::Malformed("unknown bits in a block's size"));
    }
    // The checksum of the payload is not checked: how it is made is not
    // known.
    let rest = if has_checksum {
        rest.get(3..).ok_or(OodleError::Truncated)?
    } else {
        rest
    };
    let payload_len = usize::try_from(size)
        .map_err(|_| OodleError::Malformed("a block's size"))?
        .saturating_add(1);
    if payload_len > block_len {
        return Err(OodleError::Malformed("a block longer packed than unpacked"));
    }
    let (payload, rest) = rest
        .split_at_checked(payload_len)
        .ok_or(OodleError::Truncated)?;
    if payload_len == block_len {
        out.extend_from_slice(payload);
        return Ok(rest);
    }

    let block_end = out.len().saturating_add(block_len);
    let mut payload = payload;
    while out.len() < block_end {
        let chunk_out = block_end.saturating_sub(out.len()).min(CHUNK_LEN);
        payload = read_chunk(payload, chunk_out, out)?;
    }
    if !payload.is_empty() {
        return Err(OodleError::Malformed("bytes after a block's last chunk"));
    }
    Ok(rest)
}

/// Reads the chunk `payload` opens with onto the end of `out` and
/// returns the payload after it.
fn read_chunk<'a>(
    payload: &'a [u8],
    chunk_out: usize,
    out: &mut Vec<u8>,
) -> Result<&'a [u8], OodleError> {
    const SHORT: OodleError = OodleError::Malformed("a chunk runs past its block");
    let [a, b, c, _, ..] = payload else {
        return Err(SHORT);
    };
    let word = usize::from(*a) << 16 | usize::from(*b) << 8 | usize::from(*c);
    if word & 0x80_0000 == 0 {
        // No matches: the chunk is one byte array.
        let mut budget = array::Budget::for_chunk(chunk_out);
        let (bytes, rest) = array::read_array(payload, chunk_out, &mut budget, 0)?;
        if bytes.len() != chunk_out {
            return Err(OodleError::Malformed("a chunk unpacks to the wrong length"));
        }
        out.extend_from_slice(&bytes);
        return Ok(rest);
    }
    let body_len = word & 0x7_ffff;
    let mode = word >> 19 & 15;
    let (body, rest) = payload
        .get(3..)
        .and_then(|after| after.split_at_checked(body_len))
        .ok_or(SHORT)?;
    if body_len > chunk_out {
        return Err(OodleError::Malformed("a chunk longer packed than unpacked"));
    }
    if body_len == chunk_out {
        if mode != 0 {
            return Err(OodleError::Malformed("a stored chunk with a literal mode"));
        }
        out.extend_from_slice(body);
        return Ok(rest);
    }
    let literals = match mode {
        0 => lz::Literals::Delta,
        1 => lz::Literals::Plain,
        _ => return Err(OodleError::Unsupported("a chunk's literal mode")),
    };
    lz::read_chunk(body, literals, chunk_out, out)?;
    Ok(rest)
}
