//! Static container storage backend.
//!
//! Used by games that encode the physical storage location of each file
//! directly inside the encoding key, rather than storing it in separate
//! `*.idx` index files.  This matches TACTLib's `StaticContainerHandler` and
//! is the format used by Steam builds of Diablo IV and Overwatch.
//!
//! ## Key-layout format
//!
//! The build config provides `key-layout-index-bits = N` plus one or more
//! `key-layout-K = chunkBits archiveBits offsetBits flags` entries.  For each
//! 16-byte EKey, the top 8 bytes are read as a big-endian u64 and sliced into
//! bit fields from the top down:
//!
//! ```text
//!   [ N index bits | chunkBits | archiveBits | offsetBits | padding ]
//! ```
//!
//! The 4th value (`flags`) is specific to the D4 Steam format and is the
//! physical-offset alignment: TACTLib's Overwatch handler ignores it.  Three
//! values are known:
//!
//! | flags | Meaning                                          |
//! |-------|--------------------------------------------------|
//! | 0     | Byte offset into a `-meta.dat` file              |
//! | 4096  | 4 KiB-aligned offset into a `-payload.dat` file  |
//! | 1     | Byte offset into a flat `CC-AAAAAAAA.data` file  |
//!
//! Layout 1 (offsetBits = 0) describes a whole loose file: child content
//! stored as `{chunk}/{archive}-child.dat` or `-payload.dat`.

// Not yet moved to checked indexing and arithmetic.
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use std::{
    fs,
    io::{BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use flate2::bufread::ZlibDecoder;

use crate::{blte, config::CascConfig, error::CascError, types::Md5Hash};

/// `flags` value of a layout whose archives are `CC-AAAAAAAA.data` files
/// (chunk and archive in hex) sitting directly in the container folder,
/// addressed by byte offset.  Steam's Diablo II: Resurrected uses it.
const FLAT_DATA_FILES: u32 = 1;

// ── Key layout ────────────────────────────────────────────────────────────────

/// One parsed `key-layout-N = chunkBits archiveBits offsetBits flags` entry.
#[derive(Clone, Copy, Debug)]
pub struct KeyLayout {
    pub chunk_bits: u8,
    pub archive_bits: u8,
    pub offset_bits: u8,
    /// Offset alignment: `0` = byte offset (meta.dat), `4096` = 4 KiB blocks (payload.dat).
    pub flags: u32,
}

/// Storage location extracted from an EKey.
#[derive(Clone, Copy, Debug)]
pub struct StorageLocation {
    pub layout_index: u8,
    pub chunk: u32,
    pub archive: u64,
    /// Byte offset into the target file (already scaled by the layout's `flags`).
    pub byte_offset: u64,
    pub layout: KeyLayout,
}

// ── Static container ──────────────────────────────────────────────────────────

/// Reads files from a static-container storage directory.
pub struct StaticContainer {
    /// Directory containing `000/`, `001/`, … sub-directories.
    container_dir: PathBuf,
    /// Number of top bits of the EKey's high u64 used to pick a layout.
    index_bits: u8,
    /// Layout table, indexed by `layout_index` (may contain gaps).
    layouts: Vec<Option<KeyLayout>>,
}

/// Bits of an encoding key's top eight bytes that a layout may spend: the top
/// byte is padding.
const KEY_BITS: u64 = 56;

impl StaticContainer {
    /// Parse key-layouts from the build config and prepare a static container
    /// rooted at `container_dir`.
    pub fn from_config(container_dir: PathBuf, config: &CascConfig) -> Result<Self, CascError> {
        let index_bits = config.key_layout_index_bits().ok_or_else(|| {
            CascError::Config("static container: key-layout-index-bits missing".into())
        })?;

        let layouts = Self::layouts(index_bits, config.key_layouts())?;

        Ok(Self {
            container_dir,
            index_bits,
            layouts,
        })
    }

    /// Check each `key-layout-N` against the 56 bits a key has to spend, and
    /// file it under its index.
    fn layouts(
        index_bits: u8,
        stated: Vec<(u8, Vec<u32>)>,
    ) -> Result<Vec<Option<KeyLayout>>, CascError> {
        if index_bits > 8 {
            return Err(CascError::Config(format!(
                "static container: key-layout-index-bits {index_bits} > 8"
            )));
        }

        let slots = 1usize << index_bits;
        let mut layouts: Vec<Option<KeyLayout>> = vec![None; slots];

        for (idx, vals) in stated {
            if (idx as usize) >= slots {
                return Err(CascError::Config(format!(
                    "static container: key-layout-{idx} out of range for index-bits {index_bits}"
                )));
            }
            let &[chunk, archive, offset, ..] = vals.as_slice() else {
                return Err(CascError::Config(format!(
                    "static container: key-layout-{idx} needs three widths"
                )));
            };
            // Summed before narrowing, so a width of 300 cannot pass as 44.
            let total =
                u64::from(index_bits) + u64::from(chunk) + u64::from(archive) + u64::from(offset);
            if total > KEY_BITS {
                return Err(CascError::Config(format!(
                    "static container: key-layout-{idx} uses {total} bits (> {KEY_BITS})"
                )));
            }
            let narrow =
                |v: u32| u8::try_from(v).map_err(|_| CascError::Overflow("key-layout width"));
            layouts[idx as usize] = Some(KeyLayout {
                chunk_bits: narrow(chunk)?,
                archive_bits: narrow(archive)?,
                offset_bits: narrow(offset)?,
                flags: vals.get(3).copied().unwrap_or(0),
            });
        }
        Ok(layouts)
    }

    /// Root directory of this container (containing `000/`, `001/`, …).
    pub fn container_dir(&self) -> &Path {
        &self.container_dir
    }

    /// Parse the storage-location bit fields out of an EKey.
    pub fn extract_location(&self, ekey: &Md5Hash) -> Result<StorageLocation, CascError> {
        // Top 8 bytes of the ekey as a big-endian u64.  Matching TACTLib's
        // `StaticContainerHandler.ExtractStorageLocation`, the very top byte
        // (bits 56..63) is unused padding: the layout-index field starts at
        // bit `56 - index_bits`, giving a 56-bit location budget.
        let hi = u64::from_be_bytes(ekey.0[8..16].try_into().unwrap());

        let wide = || CascError::Config("static container: key-layout wider than the key".into());
        let layout_idx_off = (KEY_BITS as u32)
            .checked_sub(self.index_bits as u32)
            .ok_or_else(wide)?;
        let layout_index = extract_bits(hi, layout_idx_off as u8, self.index_bits) as u8;

        let layout = self
            .layouts
            .get(layout_index as usize)
            .and_then(|l| l.as_ref())
            .copied()
            .ok_or_else(|| {
                CascError::Config(format!(
                    "static container: no key-layout defined for index {layout_index}"
                ))
            })?;

        let chunk_off = layout_idx_off
            .checked_sub(layout.chunk_bits as u32)
            .ok_or_else(wide)?;
        let chunk = extract_bits(hi, chunk_off as u8, layout.chunk_bits) as u32;

        let archive_off = chunk_off
            .checked_sub(layout.archive_bits as u32)
            .ok_or_else(wide)?;
        let archive = extract_bits(hi, archive_off as u8, layout.archive_bits);

        let offset_off = archive_off
            .checked_sub(layout.offset_bits as u32)
            .ok_or_else(wide)?;
        let raw_offset = extract_bits(hi, offset_off as u8, layout.offset_bits);

        // D4 Steam: flags encodes the block size for offset scaling.
        // 0 means byte offsets; 4096 means 4 KiB-aligned offsets.
        let byte_offset = if layout.flags == 0 {
            raw_offset
        } else {
            raw_offset
                .checked_mul(layout.flags as u64)
                .ok_or(CascError::Overflow("static container: scaled offset"))?
        };

        Ok(StorageLocation {
            layout_index,
            chunk,
            archive,
            byte_offset,
            layout,
        })
    }

    /// Resolve a storage location to one or more candidate file paths on disk.
    ///
    /// Layouts with `flags == 0` and non-zero `offset_bits` point into
    /// `-meta.dat` files.  Layouts with `flags == 4096` point into
    /// `-payload.dat` files.  Layout 1 (offset_bits == 0) is a whole loose
    /// file whose suffix is unknown without probing. We try both
    /// `-child.dat` and `-payload.dat`.
    pub fn candidate_paths(&self, loc: &StorageLocation) -> Vec<PathBuf> {
        if loc.layout.flags == FLAT_DATA_FILES {
            return vec![self
                .container_dir
                .join(format!("{:02x}-{:08x}.data", loc.chunk, loc.archive))];
        }

        let chunk_dir = format!("{:03}", loc.chunk);
        let base = self.container_dir.join(&chunk_dir);

        if loc.layout.offset_bits == 0 {
            // Loose whole-file: archive acts as a file id; try known suffixes.
            let a = loc.archive;
            vec![
                base.join(format!("{a:x}-child.dat")),
                base.join(format!("{a:x}-payload.dat")),
                base.join(format!("0x{a:04x}-child.dat")),
                base.join(format!("0x{a:04x}-payload.dat")),
            ]
        } else if loc.layout.flags == 0 {
            // Byte-offset into a meta.dat file.
            vec![base.join(format!("0x{:04x}-meta.dat", loc.archive))]
        } else {
            // Block-aligned offset into a payload.dat file.
            vec![base.join(format!("0x{:04x}-payload.dat", loc.archive))]
        }
    }

    /// Open the data file for `loc`, returning the first candidate that exists.
    fn open_data_file(&self, loc: &StorageLocation) -> Result<fs::File, CascError> {
        let candidates = self.candidate_paths(loc);
        for path in &candidates {
            match fs::File::open(path) {
                Ok(f) => return Ok(f),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(CascError::Io(e)),
            }
        }
        Err(CascError::IndexNotFound(format!(
            "static container: no file on disk for chunk={} archive=0x{:x} (tried {})",
            loc.chunk,
            loc.archive,
            candidates.len()
        )))
    }

    /// Decode and return the logical bytes of a file at `ekey`'s storage
    /// location.
    ///
    /// The blob format is autodetected by peeking at the first two bytes:
    ///
    /// - **`BLTE`**: standard CASC wrapper, decoded with [`crate::blte::decode`].
    /// - **`0x78 ..`**: a raw zlib stream (used for TVFS VFS roots in D4,
    ///   where `vfs-*-espec = z`).  Streamed through [`ZlibDecoder`] until
    ///   the stream ends naturally, so we don't need the compressed size.
    /// - Anything else: returned as-is (caller decides what to do with it).
    ///
    /// Layout 1 files (`offset_bits == 0`) are whole loose files: the entire
    /// on-disk file is read, then the same format autodetection is applied.
    pub fn open_by_ekey(&self, ekey: &Md5Hash) -> Result<Vec<u8>, CascError> {
        let loc = self.extract_location(ekey)?;
        let mut file = self.open_data_file(&loc)?;

        if loc.layout.offset_bits == 0 {
            // Whole loose file: read everything, then decode.
            let mut buf = Vec::new();
            file.read_to_end(&mut buf)?;
            return decode_blob(&buf, ekey);
        }

        file.seek(SeekFrom::Start(loc.byte_offset))?;

        // Peek the first two bytes to pick BLTE vs zlib without rewinding
        // (the file handle is owned, so we can seek back).
        let mut head = [0u8; 2];
        file.read_exact(&mut head)?;
        file.seek(SeekFrom::Start(loc.byte_offset))?;

        match head {
            // BLTE magic, little-endian first two bytes: 'B','L'.
            [b'B', b'L'] => {
                let raw = read_blte_stream(&mut file)?;
                blte::decode(&raw, ekey, false)
            }
            // Zlib header: deflate stream, no BLTE wrapper.  Stream the
            // whole thing through the decoder; it stops at the end marker
            // so we don't need the compressed size up front.
            [0x78, _] => {
                let dec = ZlibDecoder::new(BufReader::new(&mut file));
                let mut out = Vec::new();
                blte::read_within(dec, &mut out, blte::MAX_BLTE_BYTES)
                    .map_err(|e| CascError::Blte(format!("static zlib decode: {e}")))?;
                Ok(out)
            }
            _ => Err(CascError::Blte(format!(
                "static container: unrecognised blob header {head:02X?} at \
                 chunk={} archive=0x{:x} offset={}",
                loc.chunk, loc.archive, loc.byte_offset
            ))),
        }
    }

    /// Read the raw (still-encoded) BLTE bytes at an EKey's location.
    ///
    /// Only valid for BLTE-wrapped files.  Used by callers that need the
    /// original bytes for hash validation or re-export.
    pub fn read_raw(&self, ekey: &Md5Hash) -> Result<Vec<u8>, CascError> {
        let loc = self.extract_location(ekey)?;
        let mut file = self.open_data_file(&loc)?;

        if loc.layout.offset_bits == 0 {
            let mut buf = Vec::new();
            file.read_to_end(&mut buf)?;
            return Ok(buf);
        }

        file.seek(SeekFrom::Start(loc.byte_offset))?;
        read_blte_stream(&mut file)
    }
}

/// Decode a loose-file blob using the same format autodetection as
/// [`StaticContainer::open_by_ekey`].
pub(crate) fn decode_blob(buf: &[u8], ekey: &Md5Hash) -> Result<Vec<u8>, CascError> {
    decode_blob_within(buf, ekey, blte::MAX_BLTE_BYTES)
}

/// [`decode_blob`], refusing a zlib blob that inflates past `limit` bytes.
fn decode_blob_within(buf: &[u8], ekey: &Md5Hash, limit: usize) -> Result<Vec<u8>, CascError> {
    if buf.len() >= 2 {
        match &buf[..2] {
            b"BL" => return blte::decode(buf, ekey, false),
            &[0x78, _] => {
                let mut out = Vec::new();
                blte::read_within(ZlibDecoder::new(buf), &mut out, limit)
                    .map_err(|e| CascError::Blte(format!("static zlib decode: {e}")))?;
                return Ok(out);
            }
            _ => {}
        }
    }
    // Unknown format: return the bytes untouched so the caller can inspect.
    Ok(buf.to_vec())
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Extract `count` bits from `value`, where bit position `start` is the
/// least-significant bit of the extracted field.  (Equivalent to
/// `(value >> start) & ((1 << count) - 1)`, with `count == 0` → 0.)
#[inline]
fn extract_bits(value: u64, start: u8, count: u8) -> u64 {
    if count == 0 {
        return 0;
    }
    let mask: u64 = if count >= 64 {
        u64::MAX
    } else {
        (1u64 << count) - 1
    };
    (value >> start) & mask
}

/// Read one BLTE-framed blob from the current file position.
///
/// The BLTE header is parsed just enough to determine the total on-disk size,
/// then the entire blob (header + block payloads) is read into a `Vec<u8>` so
/// it can be handed to [`crate::blte::decode`].
fn read_blte_stream(file: &mut fs::File) -> Result<Vec<u8>, CascError> {
    // Every size below comes from the stream itself, so each is held
    // against what is left of the file before memory is set aside for it.
    let left = file
        .metadata()?
        .len()
        .saturating_sub(file.stream_position()?);

    // First 8 bytes: magic + header-size.
    let mut head = [0u8; 8];
    file.read_exact(&mut head)?;

    let magic = u32::from_le_bytes(head[0..4].try_into().unwrap());
    if magic != 0x4554_4C42 {
        return Err(CascError::Blte(format!(
            "static container: expected BLTE magic, got {magic:#010X}"
        )));
    }

    let header_size = u32::from_be_bytes(head[4..8].try_into().unwrap()) as usize;
    if header_size == 0 {
        return Err(CascError::Blte(
            "static container: headerless BLTE blocks are not supported".into(),
        ));
    }
    if header_size < 12 {
        return Err(CascError::Blte(format!(
            "static container: BLTE header size {header_size} too small"
        )));
    }

    if header_size as u64 > left {
        return Err(CascError::Blte(format!(
            "static container: BLTE header of {header_size} bytes in {left} bytes of file"
        )));
    }

    // Read the rest of the header into a buffer that will eventually hold
    // the full on-disk blob.
    let mut buf = vec![0u8; header_size];
    buf[..8].copy_from_slice(&head);
    file.read_exact(&mut buf[8..])?;

    if buf[8] != 0x0F {
        return Err(CascError::Blte(format!(
            "static container: BLTE frame flag {:#04X} != 0x0F",
            buf[8]
        )));
    }

    let num_blocks = ((buf[9] as usize) << 16) | ((buf[10] as usize) << 8) | (buf[11] as usize);
    let expected = 12 + num_blocks * 24;
    if expected != header_size {
        return Err(CascError::Blte(format!(
            "static container: BLTE header size {header_size} != expected {expected}"
        )));
    }

    let mut total_payload: usize = 0;
    for i in 0..num_blocks {
        let off = 12 + i * 24;
        let comp = u32::from_be_bytes(buf[off..off + 4].try_into().unwrap()) as usize;
        total_payload = total_payload
            .checked_add(comp)
            .ok_or(CascError::Overflow("BLTE total payload size"))?;
    }

    let header_len = buf.len();
    if (total_payload as u64) > left - header_len as u64 {
        return Err(CascError::Blte(format!(
            "static container: BLTE blocks of {total_payload} bytes in {} bytes of file",
            left - header_len as u64
        )));
    }
    buf.resize(header_len + total_payload, 0);
    file.read_exact(&mut buf[header_len..])?;

    Ok(buf)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_bits_basic() {
        // 0xF000_0000_0000_0000, pull top 4 bits.
        assert_eq!(extract_bits(0xF000_0000_0000_0000, 60, 4), 0xF);
        // 0x0000_0000_0000_00FF, pull low 8 bits.
        assert_eq!(extract_bits(0x0000_0000_0000_00FF, 0, 8), 0xFF);
        assert_eq!(extract_bits(0xDEAD_BEEF_CAFE_BABE, 16, 16), 0xCAFE);
        assert_eq!(extract_bits(0x1234_5678_9ABC_DEF0, 0, 0), 0);
    }

    /// The layout Steam's Diablo II: Resurrected ships: `8 8 40 1`.
    fn d2r(dir: &Path) -> StaticContainer {
        StaticContainer {
            container_dir: dir.to_path_buf(),
            index_bits: 0,
            layouts: vec![Some(KeyLayout {
                chunk_bits: 8,
                archive_bits: 8,
                offset_bits: 40,
                flags: 1,
            })],
        }
    }

    fn ekey(hex: &str) -> Md5Hash {
        let mut out = [0u8; 16];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap();
        }
        Md5Hash(out)
    }

    #[test]
    fn a_layout_wider_than_the_56_bit_budget_is_refused() {
        // 8 + 20 + 20 + 16 is 64: it fits a u64 but not the 56 bits a key has.
        assert!(StaticContainer::layouts(8, vec![(0, vec![20, 20, 16, 0])]).is_err());
        // 300 used to be cut to 44 by `as u8` and then pass.
        assert!(StaticContainer::layouts(0, vec![(0, vec![300, 0, 0, 0])]).is_err());
        assert!(StaticContainer::layouts(0, vec![(0, vec![8, 8, 40, 1])]).is_ok());
        assert!(StaticContainer::layouts(4, vec![(0, vec![8, 8, 36, 1])]).is_ok());
    }

    #[test]
    fn a_layout_wider_than_the_key_is_an_error_not_a_panic() {
        let c = StaticContainer {
            container_dir: PathBuf::new(),
            index_bits: 8,
            layouts: vec![
                Some(KeyLayout {
                    chunk_bits: 20,
                    archive_bits: 20,
                    offset_bits: 16,
                    flags: 0,
                });
                256
            ],
        };
        assert!(c
            .extract_location(&ekey("0000000000000000ffffffffffffffff"))
            .is_err());
    }

    #[test]
    fn a_flags_one_layout_names_flat_data_files() {
        let c = d2r(Path::new("/games/d2r/data"));
        // vfs-root of a real install: archive 0x11, byte offset 0x4fc713.
        let loc = c
            .extract_location(&ekey("a5ebfef2622d96d913001100004fc713"))
            .unwrap();
        assert_eq!(
            (loc.chunk, loc.archive, loc.byte_offset),
            (0, 0x11, 0x4f_c713)
        );
        assert_eq!(
            c.candidate_paths(&loc),
            vec![PathBuf::from("/games/d2r/data/00-00000011.data")]
        );
    }

    #[test]
    fn a_blob_is_read_from_a_flat_data_file() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("rd-static-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(b"deckard cain").unwrap();
        let mut bytes = vec![0u8; 5];
        bytes.extend(z.finish().unwrap());
        fs::write(dir.join("00-00000011.data"), bytes).unwrap();

        let got = d2r(&dir).open_by_ekey(&ekey("00000000000000001300110000000005"));
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got.unwrap(), b"deckard cain");
    }
}

#[cfg(test)]
mod inflate_limit_tests {
    use super::*;

    #[test]
    fn a_zlib_blob_that_inflates_past_the_limit_is_an_error() {
        use std::io::Write;
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(&vec![0u8; 1_000_000]).unwrap();
        let blob = z.finish().unwrap();
        let ekey = Md5Hash::default();

        assert!(decode_blob_within(&blob, &ekey, 1000).is_err());
        assert_eq!(
            decode_blob_within(&blob, &ekey, 1_000_000).unwrap().len(),
            1_000_000
        );
    }
}

#[cfg(test)]
mod blte_stream_tests {
    use super::*;

    fn stream(name: &str, bytes: &[u8]) -> Result<Vec<u8>, CascError> {
        let path =
            std::env::temp_dir().join(format!("rd-blte-stream-{name}-{}", std::process::id()));
        fs::write(&path, bytes).unwrap();
        let got = read_blte_stream(&mut fs::File::open(&path).unwrap());
        fs::remove_file(&path).unwrap();
        got
    }

    fn header(blocks: &[u32]) -> Vec<u8> {
        let mut h = b"BLTE".to_vec();
        h.extend((12 + blocks.len() as u32 * 24).to_be_bytes());
        h.push(0x0F);
        h.extend(&(blocks.len() as u32).to_be_bytes()[1..]);
        for comp in blocks {
            h.extend(comp.to_be_bytes());
            h.extend([0u8; 20]);
        }
        h
    }

    #[test]
    fn blocks_larger_than_the_file_are_refused_before_they_are_read() {
        let got = stream("blocks", &header(&[0x1000_0000, 0x1000_0000]));
        assert!(matches!(got, Err(CascError::Blte(_))), "{got:?}");
    }

    #[test]
    fn a_header_larger_than_the_file_is_refused_before_it_is_read() {
        let mut bytes = b"BLTE".to_vec();
        bytes.extend(0x7FFF_FFFFu32.to_be_bytes());
        let got = stream("header", &bytes);
        assert!(matches!(got, Err(CascError::Blte(_))), "{got:?}");
    }

    #[test]
    fn a_stream_that_fits_is_read_whole() {
        let mut bytes = header(&[3]);
        bytes.extend(b"abc");
        let len = bytes.len();
        bytes.extend(b"the next blob");
        assert_eq!(stream("fits", &bytes).unwrap().len(), len);
    }
}
