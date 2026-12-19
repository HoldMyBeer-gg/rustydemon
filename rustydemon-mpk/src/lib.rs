//! Reader for the MPK archives of NetEase's Messiah engine, as shipped by
//! Diablo Immortal under `Package/MPK/`.
//!
//! ## Layout
//!
//! Each package is an index file `<Name>.mpkinfo` plus data files
//! `<Name>.mpk`, `<Name>1.mpk`, `<Name>2.mpk`, ...  Diablo Immortal ships
//! two packages: `Engine` and `Resources`.
//!
//! ```text
//! .mpkinfo
//!   u32 version (1)
//!   u32 entry count
//!   entry * count:
//!     u16 name length, name (UTF-8, '/' separated)
//!     u32 offset into the data file
//!     u32 stored size
//!     u32 field: data file number << 1 | flag
//!   [16] MD5 of every byte before it
//! ```
//!
//! A stored payload is either `ZZZ4` + u32 decompressed size + one LZ4
//! block, or the file's bytes as they are.  The meaning of the flag bit is
//! not known yet; it is kept on [`MpkEntry::flag`].

// Every number here comes from a file: no index or sum goes unchecked.
#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)
)]

use std::{
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use md5::{Digest, Md5};

#[cfg(test)]
mod tests;

/// Errors from reading an MPK package.
#[derive(Debug, thiserror::Error)]
pub enum MpkError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("MPK index is truncated or malformed: {0}")]
    Malformed(String),
    #[error("MPK index checksum does not match")]
    Checksum,
    #[error("no .mpkinfo files in {0}")]
    NotAnArchive(PathBuf),
    #[error("LZ4 payload did not decompress: {0}")]
    Decompress(String),
    /// A data archive the index points at could not be opened, as with a
    /// partial copy of the game or a network mount that dropped.
    #[error("could not open {}: {source}", path.display())]
    DataFile {
        path: PathBuf,
        source: std::io::Error,
    },
}

/// One file in a package index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MpkEntry {
    /// Path inside the package, e.g. `Package/Char/npc/a_drink.anim`.
    pub path: String,
    pub offset: u32,
    /// Size as stored (compressed when the payload is ZZZ4).
    pub size: u32,
    /// Data file number: 0 is `<Name>.mpk`, n is `<Name>n.mpk`.
    pub archive: u32,
    /// Low bit of the archive field. Meaning not known yet.
    pub flag: bool,
}

const MAGIC_ZZZ4: &[u8; 4] = b"ZZZ4";
const MAGIC_CCCC: &[u8; 4] = b"CCCC";

/// Parse an `.mpkinfo` index, checking its trailing MD5.
pub fn parse_index(data: &[u8]) -> Result<Vec<MpkEntry>, MpkError> {
    // An 8 byte header, then the entries, then a 16 byte checksum.
    let Some((body, digest)) = data
        .split_last_chunk::<16>()
        .filter(|(body, _)| body.len() >= 8)
    else {
        return Err(MpkError::Malformed(
            "shorter than header and checksum".into(),
        ));
    };
    if Md5::digest(body).as_slice() != digest.as_slice() {
        return Err(MpkError::Checksum);
    }

    let mut r = Cursor { data: body, pos: 0 };
    let _version = r.u32()?;
    let count = r.u32()? as usize;
    // Every entry takes at least 14 bytes, so a count beyond that is junk.
    if count > body.len() / 14 {
        return Err(MpkError::Malformed(format!(
            "entry count {count} too large"
        )));
    }
    let mut entries = Vec::with_capacity(count);
    for _ in 0..count {
        let len = r.u16()? as usize;
        let name = r.take(len)?;
        let path = String::from_utf8(name.to_vec())
            .map_err(|_| MpkError::Malformed("entry name is not UTF-8".into()))?;
        let offset = r.u32()?;
        let size = r.u32()?;
        let field = r.u32()?;
        entries.push(MpkEntry {
            path,
            offset,
            size,
            archive: field >> 1,
            flag: field & 1 == 1,
        });
    }
    Ok(entries)
}

/// Turn a stored payload into the file's bytes.
pub fn decode_payload(stored: &[u8]) -> Result<Vec<u8>, MpkError> {
    // The resource registry wraps its ZZZ4 payload in a `CCCC` tag, and a
    // few stray bytes follow the last LZ4 sequence there, so decode it with
    // a reader that stops at the stated size.
    if let Some((size, packed)) = stored.strip_prefix(MAGIC_CCCC).and_then(zzz4) {
        reachable(size, packed.len())?;
        return lz4_block_until(packed, size);
    }
    let Some((size, packed)) = zzz4(stored) else {
        return Ok(stored.to_vec());
    };
    reachable(size, packed.len())?;
    let out = lz4_flex::block::decompress(packed, size)
        .map_err(|e| MpkError::Decompress(e.to_string()))?;
    if out.len() != size {
        return Err(MpkError::Decompress(format!(
            "expected {size} bytes, got {}",
            out.len()
        )));
    }
    Ok(out)
}

/// The stated size and the packed bytes of a `ZZZ4` payload, or `None` when
/// `stored` is not one.
fn zzz4(stored: &[u8]) -> Option<(usize, &[u8])> {
    let (size, packed) = stored.strip_prefix(MAGIC_ZZZ4)?.split_first_chunk::<4>()?;
    Some((u32::from_le_bytes(*size) as usize, packed))
}

/// LZ4 turns one byte into 255 at most.
const LZ4_MAX_GROWTH: usize = 255;

/// Refuse a stated size that `packed` bytes of LZ4 could never decode to.
/// The size is what the output buffer is made from.
fn reachable(size: usize, packed: usize) -> Result<(), MpkError> {
    if size > packed.saturating_mul(LZ4_MAX_GROWTH) {
        return Err(MpkError::Decompress(format!(
            "{packed} bytes cannot hold the {size} stated"
        )));
    }
    Ok(())
}

/// Decode an LZ4 block until `size` bytes are out, ignoring anything after.
fn lz4_block_until(src: &[u8], size: usize) -> Result<Vec<u8>, MpkError> {
    let short = || MpkError::Decompress("LZ4 block ends early".into());
    let mut out = Vec::with_capacity(size);
    // What is left to read: each step takes its bytes off the front.
    let mut src = src;
    let byte = |src: &mut &[u8]| -> Result<u8, MpkError> {
        let (&b, rest) = src.split_first().ok_or_else(short)?;
        *src = rest;
        Ok(b)
    };
    let read_len = |src: &mut &[u8], mut n: usize| -> Result<usize, MpkError> {
        loop {
            let b = byte(src)?;
            n = n.saturating_add(b as usize);
            if b != 255 {
                return Ok(n);
            }
        }
    };
    while out.len() < size {
        let token = byte(&mut src)?;
        let mut lit = (token >> 4) as usize;
        if lit == 15 {
            lit = read_len(&mut src, lit)?;
        }
        let (literals, rest) = src.split_at_checked(lit).ok_or_else(short)?;
        out.extend_from_slice(literals);
        src = rest;
        if out.len() >= size {
            break;
        }
        let (&[lo, hi], rest) = src.split_first_chunk::<2>().ok_or_else(short)?;
        src = rest;
        let offset = usize::from(lo) | usize::from(hi) << 8;
        let mut len = (token & 15) as usize;
        if len == 15 {
            len = read_len(&mut src, len)?;
        }
        let len = len.saturating_add(4);
        let start = out
            .len()
            .checked_sub(offset)
            .filter(|_| offset != 0)
            .ok_or_else(|| MpkError::Decompress(format!("bad LZ4 offset {offset}")))?;
        // No further than the stated size: the rest would be cut off.
        let len = len.min(size.saturating_sub(out.len()));
        // A match may run into the bytes it is itself writing.
        for at in start..start.saturating_add(len) {
            let b = *out.get(at).ok_or_else(short)?;
            out.push(b);
        }
    }
    out.truncate(size);
    Ok(out)
}

/// Every package found in one `MPK` directory, merged into one entry list.
#[derive(Debug)]
pub struct MpkArchive {
    entries: Vec<MpkEntry>,
    /// For each entry, the package stem it came from (index into `stems`).
    package_of: Vec<u16>,
    stems: Vec<String>,
    dir: PathBuf,
}

impl MpkArchive {
    /// Load every `*.mpkinfo` in `dir`.
    pub fn open(dir: impl AsRef<Path>) -> Result<Self, MpkError> {
        let dir = dir.as_ref().to_path_buf();
        let mut infos: Vec<PathBuf> = fs::read_dir(&dir)?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                p.extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("mpkinfo"))
            })
            .collect();
        if infos.is_empty() {
            return Err(MpkError::NotAnArchive(dir));
        }
        infos.sort();

        let mut entries = Vec::new();
        let mut package_of = Vec::new();
        let mut stems = Vec::new();
        for info in infos {
            let stem = info
                .file_stem()
                .and_then(|s| s.to_str())
                .ok_or_else(|| MpkError::Malformed(format!("bad file name {}", info.display())))?
                .to_owned();
            let parsed = parse_index(&fs::read(&info)?)?;
            let id = u16::try_from(stems.len())
                .map_err(|_| MpkError::Malformed("too many packages".into()))?;
            package_of.extend(std::iter::repeat_n(id, parsed.len()));
            entries.extend(parsed);
            stems.push(stem);
        }
        Ok(Self {
            entries,
            package_of,
            stems,
            dir,
        })
    }

    pub fn entries(&self) -> &[MpkEntry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Path of the data file holding entry `index`.
    pub fn data_file(&self, index: usize) -> Option<PathBuf> {
        let e = self.entries.get(index)?;
        let stem = self.stems.get(usize::from(*self.package_of.get(index)?))?;
        let name = if e.archive == 0 {
            format!("{stem}.mpk")
        } else {
            format!("{stem}{}.mpk", e.archive)
        };
        Some(self.dir.join(name))
    }

    /// Read and decode entry `index`.
    pub fn read(&self, index: usize) -> Result<Vec<u8>, MpkError> {
        let entry = self
            .entries
            .get(index)
            .ok_or_else(|| MpkError::Malformed(format!("no entry {index}")))?;
        let path = self.data_file(index).expect("entry exists");
        let mut file = fs::File::open(&path).map_err(|source| MpkError::DataFile {
            path: path.clone(),
            source,
        })?;
        // Two 32 bit numbers: the sum fits in 64 bits.
        let end = u64::from(entry.offset).saturating_add(u64::from(entry.size));
        if end > file.metadata()?.len() {
            return Err(MpkError::Malformed(format!(
                "{} runs past the end of {}",
                entry.path,
                path.display()
            )));
        }
        file.seek(SeekFrom::Start(u64::from(entry.offset)))?;
        let mut stored = vec![0; entry.size as usize];
        file.read_exact(&mut stored)?;
        decode_payload(&stored)
    }
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], MpkError> {
        let (end, s) = self
            .pos
            .checked_add(n)
            .and_then(|end| Some((end, self.data.get(self.pos..end)?)))
            .ok_or_else(|| MpkError::Malformed(format!("truncated at byte {}", self.pos)))?;
        self.pos = end;
        Ok(s)
    }

    fn u16(&mut self) -> Result<u16, MpkError> {
        Ok(u16::from_le_bytes(
            self.take(2)?.try_into().expect("2 bytes"),
        ))
    }

    fn u32(&mut self) -> Result<u32, MpkError> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().expect("4 bytes"),
        ))
    }
}
