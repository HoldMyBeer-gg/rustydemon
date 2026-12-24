//! Reader for MYP archives, the `.tor` files under `Assets/` in an install
//! of Star Wars: The Old Republic.
//!
//! ## Layout
//!
//! ```text
//! header
//!   [4]  "MYP\0"
//!   u32  version (6 in the 64-bit client)
//!   u32  byte order mark, 0xfd23ec43
//!   u64  offset of the first file table
//!   u32  slots in a table (1000)
//!   u32  files in the archive
//!
//! file table, one after another through `next`
//!   u32  slots in this table
//!   u64  offset of the next table, 0 for none
//!   slot * count, 34 bytes each, all zero when not in use:
//!     u64  offset of the file
//!     u32  size of the file's own header, to skip
//!     u32  size as stored
//!     u32  size unpacked
//!     u64  hash of the file's path
//!     u32  checksum
//!     u16  0 stored as it is, otherwise compressed
//! ```
//!
//! An archive keeps no names.  A file is found by hashing the path the
//! game would ask for, lower case, with Bob Jenkins' `hashlittle2`: see
//! [`hash_path`].
//!
//! A compressed payload is a zstd frame in the current client and a zlib
//! stream in older archives.  Which one is told from its first bytes.
//!
//! The game's zstd frames carry no checksum and the table's own is not
//! understood yet, so a payload damaged in a way that still unpacks to the
//! right length is handed back as it is.

// Every number here comes from a file: no index or sum goes unchecked.
#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)
)]

use std::{
    collections::HashSet,
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

// Lays out bytes of its own making and reads no file.
#[cfg(any(test, feature = "fixture"))]
#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
pub mod fixture;
mod install;
mod names;
#[cfg(test)]
mod tests;

pub use install::{is_install, Install, InstallFile, MAX_ARCHIVES};
pub use names::{
    manifest_materials, manifest_path, manifest_paths, material_path, material_paths,
    material_texture, slot_of, MANIFEST_SLOTS, MAX_MATERIALS_PER_ASSET, MAX_NAMES,
    MAX_NAMES_PER_FILE, MAX_NAME_LEN,
};

/// Errors from reading a MYP archive.
#[derive(Debug, thiserror::Error)]
pub enum MypError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("not a MYP archive")]
    NotAnArchive,
    #[error("{} is not an install: no archives under Assets", .0.display())]
    NotAnInstall(std::path::PathBuf),
    #[error("MYP archive is truncated or malformed: {0}")]
    Malformed(String),
    #[error("file of {0} bytes is larger than this reader will unpack")]
    TooLarge(u64),
    #[error("payload did not decompress: {0}")]
    Decompress(String),
}

/// The most slots one table may claim.  The game writes 1000.
pub const MAX_TABLE_ENTRIES: u32 = 65_536;
/// The most tables an archive may chain together.
pub const MAX_TABLES: usize = 4_096;
/// The most files an archive may list.  The largest of the game's holds
/// tens of thousands.
pub const MAX_FILES: usize = 4_000_000;
/// The largest file, stored or unpacked, this reader will hand back.
pub const MAX_FILE_SIZE: u32 = 1 << 30;

const MAGIC: &[u8; 4] = b"MYP\0";
const HEADER_LEN: usize = 28;
const TABLE_HEAD_LEN: usize = 12;
const ENTRY_LEN: usize = 34;
const ZSTD_MAGIC: [u8; 4] = [0x28, 0xb5, 0x2f, 0xfd];

/// The start of an archive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub version: u32,
    /// Where the first file table is.
    pub table_offset: u64,
    /// How many slots the archive gives each table.
    pub table_capacity: u32,
    /// How many files the archive says it holds.
    pub file_count: u32,
}

/// One file in an archive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MypEntry {
    pub offset: u64,
    /// Bytes at `offset` that belong to the archive, before the payload.
    pub header_size: u32,
    /// Size of the payload as it sits in the archive.
    pub stored_size: u32,
    /// Size of the file once unpacked.
    pub size: u32,
    /// [`hash_path`] of the file's path.
    pub hash: u64,
    /// A checksum the game keeps.  What it is taken over is not known yet,
    /// so it is carried and not checked.
    pub crc: u32,
    /// 0 when the payload is the file, otherwise compressed.
    pub compression: u16,
}

/// One file table: the files it lists and where the next table is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub entries: Vec<MypEntry>,
    /// Offset of the table after this one, 0 for none.
    pub next: u64,
}

// ── Reading numbers ─────────────────────────────────────────────────────────

fn bytes_at<const N: usize>(data: &[u8], at: usize) -> Option<[u8; N]> {
    let end = at.checked_add(N)?;
    data.get(at..end)?.try_into().ok()
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    bytes_at(data, at).map(u16::from_le_bytes)
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    bytes_at(data, at).map(u32::from_le_bytes)
}

fn u64_at(data: &[u8], at: usize) -> Option<u64> {
    bytes_at(data, at).map(u64::from_le_bytes)
}

fn short(what: &str) -> MypError {
    MypError::Malformed(format!("{what} is cut short"))
}

// ── Names ───────────────────────────────────────────────────────────────────

/// The hash an archive files a path under.  The game asks for paths in
/// lower case with forward slashes, as in
/// `/resources/art/shaders/materials/default.mat`; case is folded here.
pub fn hash_path(path: &str) -> u64 {
    let lower: Vec<u8> = path.bytes().map(|b| b.to_ascii_lowercase()).collect();
    let (c, b) = hashlittle2(&lower);
    (u64::from(b) << 32) | u64::from(c)
}

/// Up to four bytes as a little-endian word, short ones padded with zeros.
fn word(bytes: &[u8]) -> u32 {
    let mut w = [0u8; 4];
    for (to, from) in w.iter_mut().zip(bytes) {
        *to = *from;
    }
    u32::from_le_bytes(w)
}

/// Bob Jenkins' `hashlittle2` from lookup3, both seeds zero.  Returns the
/// primary and the secondary hash.
fn hashlittle2(key: &[u8]) -> (u32, u32) {
    // lookup3 takes the length modulo 2^32.
    let len = key.len() as u32;
    let mut a = 0xdead_beef_u32.wrapping_add(len);
    let mut b = a;
    let mut c = a;

    let mut rest = key;
    while rest.len() > 12 {
        let (block, after) = rest.split_at(12);
        let mut words = block.chunks(4).map(word);
        a = a.wrapping_add(words.next().unwrap_or(0));
        b = b.wrapping_add(words.next().unwrap_or(0));
        c = c.wrapping_add(words.next().unwrap_or(0));

        a = a.wrapping_sub(c) ^ c.rotate_left(4);
        c = c.wrapping_add(b);
        b = b.wrapping_sub(a) ^ a.rotate_left(6);
        a = a.wrapping_add(c);
        c = c.wrapping_sub(b) ^ b.rotate_left(8);
        b = b.wrapping_add(a);
        a = a.wrapping_sub(c) ^ c.rotate_left(16);
        c = c.wrapping_add(b);
        b = b.wrapping_sub(a) ^ a.rotate_left(19);
        a = a.wrapping_add(c);
        c = c.wrapping_sub(b) ^ b.rotate_left(4);
        b = b.wrapping_add(a);

        rest = after;
    }
    if rest.is_empty() {
        return (c, b);
    }

    let mut words = rest.chunks(4).map(word);
    a = a.wrapping_add(words.next().unwrap_or(0));
    b = b.wrapping_add(words.next().unwrap_or(0));
    c = c.wrapping_add(words.next().unwrap_or(0));

    c = (c ^ b).wrapping_sub(b.rotate_left(14));
    a = (a ^ c).wrapping_sub(c.rotate_left(11));
    b = (b ^ a).wrapping_sub(a.rotate_left(25));
    c = (c ^ b).wrapping_sub(b.rotate_left(16));
    a = (a ^ c).wrapping_sub(c.rotate_left(4));
    b = (b ^ a).wrapping_sub(a.rotate_left(14));
    c = (c ^ b).wrapping_sub(b.rotate_left(24));
    (c, b)
}

// ── Header and tables ───────────────────────────────────────────────────────

/// Read the start of an archive.
pub fn parse_header(data: &[u8]) -> Result<Header, MypError> {
    match data.get(..MAGIC.len()) {
        Some(magic) if magic == MAGIC => {}
        Some(_) => return Err(MypError::NotAnArchive),
        None => return Err(short("the header")),
    }
    if data.len() < HEADER_LEN {
        return Err(short("the header"));
    }
    let header = || -> Option<Header> {
        Some(Header {
            version: u32_at(data, 4)?,
            table_offset: u64_at(data, 12)?,
            table_capacity: u32_at(data, 20)?,
            file_count: u32_at(data, 24)?,
        })
    };
    header().ok_or_else(|| short("the header"))
}

/// The slot count and next-table offset that open a table.
fn parse_table_head(data: &[u8]) -> Result<(u32, u64), MypError> {
    let count = u32_at(data, 0).ok_or_else(|| short("a file table"))?;
    let next = u64_at(data, 4).ok_or_else(|| short("a file table"))?;
    if count > MAX_TABLE_ENTRIES {
        return Err(MypError::Malformed(format!(
            "a file table claims {count} slots"
        )));
    }
    Ok((count, next))
}

/// How many bytes a table of `count` slots takes, head included.
fn table_len(count: u32) -> Option<usize> {
    usize::try_from(count)
        .ok()?
        .checked_mul(ENTRY_LEN)?
        .checked_add(TABLE_HEAD_LEN)
}

fn parse_entry(slot: &[u8]) -> Option<MypEntry> {
    Some(MypEntry {
        offset: u64_at(slot, 0)?,
        header_size: u32_at(slot, 8)?,
        stored_size: u32_at(slot, 12)?,
        size: u32_at(slot, 16)?,
        hash: u64_at(slot, 20)?,
        crc: u32_at(slot, 28)?,
        compression: u16_at(slot, 32)?,
    })
}

/// Read one file table.  `data` starts at the table and must hold all of
/// it.  Slots not in use, which are all zero, are left out.
pub fn parse_table(data: &[u8]) -> Result<Table, MypError> {
    let (count, next) = parse_table_head(data)?;
    let len = table_len(count).ok_or_else(|| short("a file table"))?;
    let slots = data
        .get(TABLE_HEAD_LEN..len)
        .ok_or_else(|| short("a file table"))?;
    let mut entries = Vec::new();
    let (rows, _) = slots.as_chunks::<ENTRY_LEN>();
    for slot in rows {
        let entry = parse_entry(slot).ok_or_else(|| short("a file table"))?;
        if entry.offset != 0 {
            entries.push(entry);
        }
    }
    Ok(Table { entries, next })
}

// ── Unpacking ───────────────────────────────────────────────────────────────

/// Read at most `size` bytes plus one from `from`, so a payload that
/// unpacks to more than it claims is caught without being unpacked whole.
fn read_capped(from: &mut dyn Read, size: u32, out: &mut Vec<u8>) -> Result<(), MypError> {
    let already = u64::try_from(out.len()).unwrap_or(u64::MAX);
    let room = u64::from(size).saturating_add(1).saturating_sub(already);
    from.take(room)
        .read_to_end(out)
        .map_err(|e| MypError::Decompress(e.to_string()))?;
    Ok(())
}

fn unzstd(stored: &[u8], size: u32) -> Result<Vec<u8>, MypError> {
    let mut out = Vec::new();
    let mut input = stored;
    // A payload may be several frames end to end.
    while !input.is_empty() {
        let before = input.len();
        let mut frame = ruzstd::decoding::StreamingDecoder::new(&mut input)
            .map_err(|e| MypError::Decompress(e.to_string()))?;
        read_capped(&mut frame, size, &mut out)?;
        drop(frame);
        if out.len() > usize::try_from(size).unwrap_or(usize::MAX) || input.len() == before {
            break;
        }
    }
    Ok(out)
}

fn unzlib(stored: &[u8], size: u32) -> Result<Vec<u8>, MypError> {
    // Room is made a step at a time, never all at once on the table's word.
    const STEP: usize = 64 * 1024;
    let limit = usize::try_from(size)
        .unwrap_or(usize::MAX)
        .saturating_add(1);
    let mut stream = flate2::Decompress::new(true);
    let mut out = Vec::new();
    while out.len() < limit {
        if out.len() == out.capacity() {
            out.reserve(STEP.min(limit.saturating_sub(out.len())));
        }
        let taken = usize::try_from(stream.total_in()).unwrap_or(usize::MAX);
        let input = stored.get(taken..).unwrap_or(&[]);
        let before = (stream.total_in(), stream.total_out());
        let status = stream
            .decompress_vec(input, &mut out, flate2::FlushDecompress::None)
            .map_err(|e| MypError::Decompress(e.to_string()))?;
        if status == flate2::Status::StreamEnd {
            return Ok(out);
        }
        // Reading a stream to its end is the only proof it is whole: one
        // cut short gives what it has and then nothing more.
        if (stream.total_in(), stream.total_out()) == before && out.len() < out.capacity() {
            return Err(MypError::Decompress(
                "the zlib stream is cut short".to_string(),
            ));
        }
    }
    Ok(out)
}

/// Whether the bytes open a zlib stream: deflate, with a header that
/// passes its own check.
fn is_zlib(stored: &[u8]) -> bool {
    match (stored.first(), stored.get(1)) {
        (Some(&cmf), Some(&flg)) => {
            cmf & 0x0f == 8 && u16::from_be_bytes([cmf, flg]).checked_rem(31) == Some(0)
        }
        _ => false,
    }
}

/// Turn a payload as stored into the file.  `size` is what the table says
/// the file unpacks to; a payload that gives more or less is refused.
pub fn unpack(stored: &[u8], size: u32, compression: u16) -> Result<Vec<u8>, MypError> {
    if size > MAX_FILE_SIZE {
        return Err(MypError::TooLarge(u64::from(size)));
    }
    let out = if compression == 0 {
        stored.to_vec()
    } else if stored.starts_with(&ZSTD_MAGIC) {
        unzstd(stored, size)?
    } else if is_zlib(stored) {
        unzlib(stored, size)?
    } else {
        return Err(MypError::Decompress(
            "it is neither zstd nor zlib".to_string(),
        ));
    };
    if u64::try_from(out.len()).ok() != Some(u64::from(size)) {
        return Err(MypError::Malformed(format!(
            "a file said to be {size} bytes is not"
        )));
    }
    Ok(out)
}

// ── Whole archives ──────────────────────────────────────────────────────────

/// An open archive: its list of files, and the means to read one.
pub struct MypArchive<R> {
    reader: R,
    len: u64,
    header: Header,
    /// Sorted by hash.
    entries: Vec<MypEntry>,
}

impl MypArchive<File> {
    /// Open a `.tor` file and read its list of files.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, MypError> {
        Self::new(File::open(path)?)
    }
}

impl<R: Read + Seek> MypArchive<R> {
    /// Read the list of files from an archive.
    pub fn new(mut reader: R) -> Result<Self, MypError> {
        let len = reader.seek(SeekFrom::End(0))?;
        reader.seek(SeekFrom::Start(0))?;
        let mut start = Vec::new();
        (&mut reader)
            .take(HEADER_LEN as u64)
            .read_to_end(&mut start)?;
        let header = parse_header(&start)?;

        let mut entries: Vec<MypEntry> = Vec::new();
        let mut seen = HashSet::new();
        let mut at = header.table_offset;
        while at != 0 {
            if seen.len() >= MAX_TABLES {
                return Err(MypError::Malformed("too many file tables".to_string()));
            }
            if !seen.insert(at) {
                return Err(MypError::Malformed(
                    "its file tables lead back to themselves".to_string(),
                ));
            }
            let table = read_table(&mut reader, at, len)?;
            for entry in &table.entries {
                if !within(entry, len) {
                    return Err(MypError::Malformed(format!(
                        "a file at {:#x} lies outside the archive",
                        entry.offset
                    )));
                }
            }
            if entries.len().saturating_add(table.entries.len()) > MAX_FILES {
                return Err(MypError::Malformed("too many files".to_string()));
            }
            entries.extend(table.entries);
            at = table.next;
        }
        entries.sort_by_key(|e| e.hash);

        Ok(Self {
            reader,
            len,
            header,
            entries,
        })
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Every file in the archive, in order of hash.
    pub fn entries(&self) -> &[MypEntry] {
        &self.entries
    }

    /// The file filed under a hash from [`hash_path`].
    pub fn find(&self, hash: u64) -> Option<MypEntry> {
        let i = self.entries.binary_search_by_key(&hash, |e| e.hash).ok()?;
        self.entries.get(i).copied()
    }

    /// Read a file and unpack it.
    pub fn read(&mut self, entry: &MypEntry) -> Result<Vec<u8>, MypError> {
        if entry.size > MAX_FILE_SIZE {
            return Err(MypError::TooLarge(u64::from(entry.size)));
        }
        if entry.stored_size > MAX_FILE_SIZE {
            return Err(MypError::TooLarge(u64::from(entry.stored_size)));
        }
        let start = payload_start(entry)
            .filter(|_| within(entry, self.len))
            .ok_or_else(|| {
                MypError::Malformed(format!(
                    "a file at {:#x} lies outside the archive",
                    entry.offset
                ))
            })?;
        self.reader.seek(SeekFrom::Start(start))?;
        let mut stored = Vec::new();
        (&mut self.reader)
            .take(u64::from(entry.stored_size))
            .read_to_end(&mut stored)?;
        if u64::try_from(stored.len()).ok() != Some(u64::from(entry.stored_size)) {
            return Err(short("a file"));
        }
        unpack(&stored, entry.size, entry.compression)
    }
}

/// Where an entry's payload begins.
fn payload_start(entry: &MypEntry) -> Option<u64> {
    entry.offset.checked_add(u64::from(entry.header_size))
}

/// Whether an entry's header and payload lie inside a file of `len` bytes.
fn within(entry: &MypEntry, len: u64) -> bool {
    payload_start(entry)
        .and_then(|start| start.checked_add(u64::from(entry.stored_size)))
        .is_some_and(|end| end <= len)
}

/// Read the table at `at` in a file of `len` bytes.
fn read_table<R: Read + Seek>(reader: &mut R, at: u64, len: u64) -> Result<Table, MypError> {
    let outside = || MypError::Malformed(format!("a file table at {at:#x} lies outside it"));
    let head_end = at.checked_add(TABLE_HEAD_LEN as u64).ok_or_else(outside)?;
    if head_end > len {
        return Err(outside());
    }
    reader.seek(SeekFrom::Start(at))?;
    let mut bytes = Vec::new();
    reader
        .by_ref()
        .take(TABLE_HEAD_LEN as u64)
        .read_to_end(&mut bytes)?;
    let (count, _) = parse_table_head(&bytes)?;
    let size = table_len(count).ok_or_else(outside)?;
    let end = u64::try_from(size)
        .ok()
        .and_then(|size| at.checked_add(size))
        .ok_or_else(outside)?;
    if end > len {
        return Err(outside());
    }
    let rest = u64::try_from(size.saturating_sub(TABLE_HEAD_LEN)).map_err(|_| outside())?;
    reader.by_ref().take(rest).read_to_end(&mut bytes)?;
    parse_table(&bytes)
}
