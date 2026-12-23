//! Messiah textures, stored as `Package/ab/<guid>.6`.
//!
//! ```text
//! [4]  02 02 02 01
//! u8   1, u8 format, u8 mip count, u8 flags
//! [4]  unknown
//! u16  width, u16 height
//! [16] unknown
//! u32  size of the rest
//! [4]  1, format, mip count, flags (again)
//! mip * count, smallest first:
//!   u32 entry size (counting itself), u16 width, u16 height,
//!   u16 unknown, u16 row pitch, u32 data size,
//!   then "NNNN" + data, or "ZZZ4" + u32 size + an LZ4 block
//! ```
//!
//! Every texture seen so far uses format 0x19, which is BC7.

use crate::MessiahError;

const MAGIC: [u8; 4] = [2, 2, 2, 1];

/// Format code for BC7 blocks.
pub const FORMAT_BC7: u8 = 0x19;

/// Bytes before the first mip.
const HEADER: usize = 40;

/// The fixed header and what follows it, when the magic is right.
fn split_header(data: &[u8]) -> Option<(&[u8; HEADER], &[u8])> {
    data.split_first_chunk::<HEADER>()
        .filter(|(header, _)| header.starts_with(&MAGIC))
}

pub fn looks_like_texture(data: &[u8]) -> bool {
    split_header(data).is_some()
}

#[derive(Clone, Debug)]
pub struct Mip {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Texture {
    pub format: u8,
    pub width: u32,
    pub height: u32,
    pub mips: Vec<Mip>,
}

/// The format every texture seen so far uses.
const BC7: u8 = 0x19;

impl Texture {
    pub fn parse(data: &[u8]) -> Result<Self, MessiahError> {
        let Some((header, mut rest)) = split_header(data) else {
            return Err(MessiahError::Malformed("not a texture".into()));
        };
        let format = header[5];
        let width = u32::from(u16::from_le_bytes([header[12], header[13]]));
        let height = u32::from(u16::from_le_bytes([header[14], header[15]]));
        let mut mips = Vec::new();
        // Where rest starts in the file.
        let mut p = HEADER;
        while !rest.is_empty() {
            let head = rest
                .first_chunk::<20>()
                .ok_or_else(|| MessiahError::Malformed(format!("mip header truncated at {p}")))?;
            let size = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
            let w = u32::from(u16::from_le_bytes([head[4], head[5]]));
            let h = u32::from(u16::from_le_bytes([head[6], head[7]]));
            let data_size = u32::from_le_bytes([head[12], head[13], head[14], head[15]]) as usize;
            let bad_size = || MessiahError::Malformed(format!("mip at {p} has bad size {size}"));
            if size < 20 {
                return Err(bad_size());
            }
            let (entry, after) = rest.split_at_checked(size).ok_or_else(bad_size)?;
            let body = entry.get(16..).ok_or_else(bad_size)?;
            let (tag, plain) = body.split_first_chunk::<4>().ok_or_else(bad_size)?;
            let pixels = match tag {
                b"NNNN" => plain.to_vec(),
                b"ZZZ4" => rustydemon_mpk::decode_payload(body)
                    .map_err(|e| MessiahError::Malformed(e.to_string()))?,
                tag => {
                    return Err(MessiahError::Malformed(format!(
                        "mip at {p} has tag {tag:?}"
                    )))
                }
            };
            // BC7 takes 16 bytes per 4 x 4 block: a mip with less is not
            // its size, and readers size their buffers from that.
            // Both sides fit in 16 bits, so this cannot reach the limit.
            let needed = u64::from(w.div_ceil(4))
                .saturating_mul(u64::from(h.div_ceil(4)))
                .saturating_mul(16);
            if format == BC7 && (pixels.len() as u64) < needed {
                return Err(MessiahError::Malformed(format!(
                    "BC7 mip {w}x{h} needs {needed} bytes and holds {}",
                    pixels.len()
                )));
            }
            if pixels.len() != data_size {
                return Err(MessiahError::Malformed(format!(
                    "mip {w}x{h} holds {} bytes, header says {data_size}",
                    pixels.len()
                )));
            }
            mips.push(Mip {
                width: w,
                height: h,
                data: pixels,
            });
            // The entry fitted in what was left, so this stays in the file.
            p = p.saturating_add(size);
            rest = after;
        }
        Ok(Texture {
            format,
            width,
            height,
            mips,
        })
    }

    pub fn largest_mip(&self) -> Option<&Mip> {
        self.mips
            .iter()
            .max_by_key(|m| u64::from(m.width).saturating_mul(u64::from(m.height)))
    }
}
