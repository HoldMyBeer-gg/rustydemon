//! Texture resources.
//!
//! A texture is a small resource naming a chunk, and the chunk holds the
//! pixels of every mip, largest first.
//!
//! ```text
//! Texture resource (Dragon Age: Inquisition)
//!   0  u32 * 2   mip offsets
//!   8  u32       kind (two-dimensional, cube, volume)
//!  12  i32       pixel format
//!  16  u16       flags
//!  18  u16       width
//!  20  u16       height
//!  22  u16       depth
//!  24  u16       slices
//!  26  u8        mip count
//!  27  u8        first mip
//!  28  [16]      chunk id
//!  44  u32 * 15  size of each mip in bytes
//! 104  u32       chunk size
//! 108  u32       name hash
//! 112  [16]      texture group name, zero padded
//! ```

use crate::{malformed, FrostbiteError};

#[cfg(test)]
#[path = "texture_tests.rs"]
mod tests;

const HEADER_LEN: usize = 128;

/// Pixel formats that are block-compressed, as the four letter code a DDS
/// file names them by.
const FOURCC: &[(i32, &str)] = &[
    (0x00, "DXT1"),
    (0x01, "DXT1"),
    (0x02, "DXT3"),
    (0x03, "DXT5"),
    (0x04, "ATI1"),
    (0x05, "ATI2"),
    (0x13, "ATI2"),
    (0x14, "DXT1"),
    (0x15, "DXT5"),
];

/// Plain pixels of four bytes: red, green, blue, alpha.  The byte order
/// is read off the skin tone ramps, which are skin coloured this way
/// round and blue the other.
const RGBA8: i32 = 0x0B;

/// The fixed part of a texture resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextureHeader {
    pub kind: u32,
    pub format: i32,
    pub flags: u16,
    pub width: u16,
    pub height: u16,
    pub depth: u16,
    pub slices: u16,
    pub mips: u8,
    pub first_mip: u8,
    /// The chunk holding the pixels.
    pub chunk: [u8; 16],
    pub mip_sizes: [u32; 15],
    pub chunk_size: u32,
    pub name_hash: u32,
    pub group: String,
}

impl TextureHeader {
    pub fn parse(res: &[u8]) -> Result<Self, FrostbiteError> {
        if res.len() < HEADER_LEN {
            return malformed(format!(
                "texture resource is {} bytes, shorter than its header",
                res.len()
            ));
        }
        let u16_at = |at: usize| u16::from_le_bytes([res[at], res[at + 1]]);
        let u32_at = |at: usize| u32::from_le_bytes(res[at..at + 4].try_into().unwrap());
        let group = &res[112..128];
        let group_len = group.iter().position(|&b| b == 0).unwrap_or(group.len());
        Ok(TextureHeader {
            kind: u32_at(8),
            format: u32_at(12) as i32,
            flags: u16_at(16),
            width: u16_at(18),
            height: u16_at(20),
            depth: u16_at(22),
            slices: u16_at(24),
            mips: res[26],
            first_mip: res[27],
            chunk: res[28..44].try_into().unwrap(),
            mip_sizes: std::array::from_fn(|i| u32_at(44 + i * 4)),
            chunk_size: u32_at(104),
            name_hash: u32_at(108),
            group: group[..group_len].iter().map(|&b| char::from(b)).collect(),
        })
    }

    /// The four letter code of the pixel format, when it is one this
    /// crate can hand on.
    pub fn format_name(&self) -> Option<&'static str> {
        FOURCC
            .iter()
            .find(|(f, _)| *f == self.format)
            .map(|(_, name)| *name)
    }

    /// The texture as a DDS file: a header, then the chunk as it is.
    pub fn to_dds(&self, chunk: &[u8]) -> Result<Vec<u8>, FrostbiteError> {
        let plain = self.format == RGBA8;
        let fourcc = match self.format_name() {
            Some(name) => name.as_bytes(),
            None if plain => &[0; 4],
            None => {
                return malformed(format!(
                    "pixel format 0x{:02x} is not read yet",
                    self.format
                ))
            }
        };
        if chunk.len() < self.mip_sizes[0] as usize {
            return malformed(format!(
                "the largest mip is {} bytes, the chunk has {}",
                self.mip_sizes[0],
                chunk.len()
            ));
        }
        // Caps, height, width, pixel format, mip count; then the size of
        // the largest mip for blocks, the length of a row for plain pixels.
        const FLAGS: u32 = 0x1 | 0x2 | 0x4 | 0x1000 | 0x2_0000;
        // Texture, with mips, as a complex surface.
        const CAPS: u32 = 0x1000 | 0x40_0000 | 0x8;
        let (flags, size) = if plain {
            (FLAGS | 0x8, u32::from(self.width) * 4)
        } else {
            (FLAGS | 0x8_0000, self.mip_sizes[0])
        };
        let mut out = Vec::with_capacity(HEADER_LEN + chunk.len());
        out.extend(b"DDS ");
        for v in [
            124,
            flags,
            u32::from(self.height),
            u32::from(self.width),
            size,
            0,
            u32::from(self.mips),
        ] {
            out.extend(v.to_le_bytes());
        }
        out.extend([0u8; 44]);
        out.extend(32u32.to_le_bytes());
        if plain {
            // Plain pixels with alpha, 32 bits each, and where each
            // channel sits: red in the first byte, alpha in the last.
            for v in [0x41, 0, 32, 0xFF, 0xFF00, 0xFF_0000, 0xFF00_0000] {
                out.extend(u32::to_le_bytes(v));
            }
        } else {
            out.extend(0x4u32.to_le_bytes());
            out.extend(fourcc);
            out.extend([0u8; 20]);
        }
        out.extend(CAPS.to_le_bytes());
        out.extend([0u8; 16]);
        debug_assert_eq!(out.len(), HEADER_LEN);
        out.extend(chunk);
        Ok(out)
    }
}
