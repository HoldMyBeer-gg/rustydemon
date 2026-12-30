//! The index of a pak: where it mounts, and every file in it.
//!
//! ```text
//! index, encrypted when the footer says so
//!   string  mount point, such as "../../../Game/Content/"
//!   u32     files in the archive
//!   u64     seed of the path hashes
//!   u32     1 when a path hash index follows: u64 offset, u64 size, [20] SHA-1
//!   u32     1 when a directory index follows: u64 offset, u64 size, [20] SHA-1
//!   u32     size of the encoded entries, then that many bytes
//!   u32     entries written out in full (none in the archives seen)
//!
//! directory index, at its own offset, encrypted like the index
//!   u32  directories
//!     string  directory, "/" for the mount point itself, else "Art/Hero/"
//!     u32     files in it
//!       string  file name
//!       i32     offset of its entry in the encoded entries
//!
//! encoded entry
//!   u32  bits  0-5   block size / 2048, or 63 for a u32 that follows
//!        bits  6-21  number of blocks
//!        bit   22    encrypted
//!        bits 23-28  compression method, 0 for none
//!        bit   29    stored size is a u32, else a u64
//!        bit   30    size is a u32
//!        bit   31    offset is a u32
//!   offset, size, then stored size when compressed
//!   u32 * blocks  stored size of each block, left out when there is one
//!                 block and it is not encrypted
//! ```

use crate::{bytes::Bytes, PakError};

/// A place in the pak file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub offset: u64,
    pub size: u64,
}

/// The first part of the index.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IndexHeader {
    pub mount_point: String,
    pub file_count: u32,
    /// Where the directory index is.  An archive without one lists no
    /// names and is not read.
    pub directory: Region,
    pub encoded: Vec<u8>,
}

/// Where a file's bytes are and how they are stored.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Offset of the file's record in the pak.  Its data follows the record.
    pub offset: u64,
    /// Bytes the file takes in the pak.  For an encrypted compressed file
    /// this counts the padding of each block.
    pub stored_size: u64,
    /// Bytes of the file once unpacked.
    pub size: u64,
    /// 0 for stored as it is, else the number of a method in the footer.
    pub method: u32,
    pub encrypted: bool,
    /// Unpacked size of every block but the last.
    pub block_size: u32,
    /// Stored size of each block.  Empty for a file that is not compressed.
    pub blocks: Vec<u32>,
}

/// A file in the pak.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct File {
    /// Path under the game's folder, with `/` between its parts.
    pub path: String,
    pub entry: Entry,
}

fn bad(what: impl Into<String>) -> PakError {
    PakError::Malformed(what.into())
}

/// A flag in the index is a u32 that is 0 or 1.
fn flag(b: &mut Bytes) -> Result<bool, PakError> {
    match b.u32()? {
        0 => Ok(false),
        1 => Ok(true),
        other => Err(bad(format!("a flag of {other} is neither 0 nor 1"))),
    }
}

impl IndexHeader {
    /// Read the decrypted index.
    pub fn parse(plain: &[u8]) -> Result<Self, PakError> {
        let mut b = Bytes::new(plain);
        let mount_point = b.string()?;
        let file_count = b.u32()?;
        b.u64()?; // seed of the path hashes
        if flag(&mut b)? {
            b.take(36)?; // the path hash index: offset, size, SHA-1
        }
        if !flag(&mut b)? {
            return Err(PakError::Unsupported(
                "a pak with no directory index".into(),
            ));
        }
        let directory = Region {
            offset: b.u64()?,
            size: b.u64()?,
        };
        b.take(20)?;
        let size = b.count(1)?;
        let encoded = b.take(size)?.to_vec();
        if b.u32()? != 0 {
            return Err(PakError::Unsupported(
                "a pak with entries written in full".into(),
            ));
        }
        Ok(IndexHeader {
            mount_point,
            file_count,
            directory,
            encoded,
        })
    }

    /// Read the decrypted directory index into the files it names.
    pub fn files(&self, directory: &[u8]) -> Result<Vec<File>, PakError> {
        let mount = mount_prefix(&self.mount_point)?;
        let mut b = Bytes::new(directory);
        let mut files = Vec::new();
        // A directory is at least a string length and a count.
        for _ in 0..b.count(8)? {
            let dir = directory_part(&b.string()?)?;
            // A file is at least a string length and an offset.
            for _ in 0..b.count(8)? {
                let name = b.string()?;
                let offset = b.i32()?;
                if offset == i32::MIN {
                    continue; // removed from the archive
                }
                let offset = usize::try_from(offset)
                    .map_err(|_| bad(format!("{name} has no entry: offset {offset}")))?;
                segment(&name)?;
                files.push(File {
                    path: [mount.as_str(), dir.as_str(), name.as_str()].concat(),
                    entry: Entry::decode(&self.encoded, offset)?,
                });
            }
        }
        if u32::try_from(files.len()).ok() != Some(self.file_count) {
            return Err(bad(format!(
                "index says {} files, its directories list {}",
                self.file_count,
                files.len()
            )));
        }
        Ok(files)
    }
}

impl Entry {
    /// Read the encoded entry at `offset` in `encoded`.
    pub fn decode(encoded: &[u8], offset: usize) -> Result<Self, PakError> {
        let mut b = Bytes::new(
            encoded
                .get(offset..)
                .ok_or_else(|| bad("entry offset is past the entries"))?,
        );
        let bits = b.u32()?;
        let block_size = match bits & 0x3f {
            0x3f => b.u32()?,
            packed => packed << 11,
        };
        let block_count = (bits >> 6) & 0xffff;
        let encrypted = bits >> 22 & 1 == 1;
        let method = (bits >> 23) & 0x3f;
        let mut sized = |small: bool| -> Result<u64, PakError> {
            if small {
                b.u32().map(u64::from)
            } else {
                b.u64()
            }
        };
        let offset = sized(bits >> 31 & 1 == 1)?;
        let size = sized(bits >> 30 & 1 == 1)?;
        let stored_size = if method == 0 {
            size
        } else {
            sized(bits >> 29 & 1 == 1)?
        };

        let mut blocks = Vec::new();
        if method == 0 {
            if block_count != 0 {
                return Err(bad("a file that is not compressed has blocks"));
            }
        } else {
            // The blocks must be the ones the size calls for.
            let wanted = match block_size {
                0 if size == 0 => 0,
                0 => return Err(bad("a compressed file has a block size of nothing")),
                each => size.div_ceil(u64::from(each)),
            };
            if u64::from(block_count) != wanted {
                return Err(bad(format!(
                    "{block_count} blocks for {size} bytes in blocks of {block_size}"
                )));
            }
            if block_count == 1 && !encrypted {
                blocks.push(u32::try_from(stored_size).map_err(|_| bad("a block is too large"))?);
            } else {
                for _ in 0..block_count {
                    blocks.push(b.u32()?);
                }
            }
            // A compressor that cannot shrink a block stores it with a little
            // more, never with much more.
            let most = u64::from(block_size)
                .saturating_add(u64::from(block_size) / 4)
                .saturating_add(1024);
            let mut total = 0u64;
            for block in &blocks {
                if u64::from(*block) > most {
                    return Err(bad(format!(
                        "a block of {block} bytes for {block_size} of data"
                    )));
                }
                // On disk an encrypted block is padded to the cipher's block.
                let on_disk = match encrypted {
                    true => u64::from(*block).next_multiple_of(16),
                    false => u64::from(*block),
                };
                total = total.saturating_add(on_disk);
            }
            if total != stored_size {
                return Err(bad(format!(
                    "blocks add up to {total} bytes, the entry says {stored_size}"
                )));
            }
        }
        Ok(Entry {
            offset,
            stored_size,
            size,
            method,
            encrypted,
            block_size,
            blocks,
        })
    }
}

/// One part of a path: a plain name, nothing that climbs, roots or splits.
fn segment(name: &str) -> Result<(), PakError> {
    let plain = !name.is_empty()
        && name != "."
        && name != ".."
        && !name
            .chars()
            .any(|c| matches!(c, '/' | '\\' | ':') || c.is_control());
    if plain {
        Ok(())
    } else {
        Err(bad(format!("{name:?} is not a name a file can have")))
    }
}

/// Check a run of directories that ends in `/`.
fn directories(path: &str) -> Result<(), PakError> {
    let inner = path
        .strip_suffix('/')
        .ok_or_else(|| bad(format!("directory {path:?} does not end in /")))?;
    inner.split('/').try_for_each(segment)
}

/// The mount point as a path under the game's folder: the `../` steps the
/// engine puts in front are dropped, and nothing else may climb.
fn mount_prefix(mount: &str) -> Result<String, PakError> {
    let mut rest = mount;
    while let Some(stripped) = rest.strip_prefix("../") {
        rest = stripped;
    }
    if rest.is_empty() || rest == "/" {
        return Ok(String::new());
    }
    directories(rest)?;
    Ok(rest.to_owned())
}

/// A directory of the index: `/` is the mount point itself.
fn directory_part(directory: &str) -> Result<String, PakError> {
    if directory == "/" {
        return Ok(String::new());
    }
    directories(directory)?;
    Ok(directory.to_owned())
}

/// Join a mount point, a directory and a file name into a path that stays
/// under the game's folder.
pub fn safe_path(mount: &str, directory: &str, name: &str) -> Result<String, PakError> {
    segment(name)?;
    Ok([
        mount_prefix(mount)?.as_str(),
        directory_part(directory)?.as_str(),
        name,
    ]
    .concat())
}

/// Builders of made-up index data, for tests.
#[cfg(any(test, feature = "fixture"))]
#[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
pub mod fixture {
    use super::Entry;

    pub fn string(s: &str) -> Vec<u8> {
        if s.is_empty() {
            return vec![0; 4];
        }
        let mut b = (s.len() as i32 + 1).to_le_bytes().to_vec();
        b.extend(s.as_bytes());
        b.push(0);
        b
    }

    /// An entry in the encoded form, sizes in the smallest form that fits.
    pub fn encode(e: &Entry) -> Vec<u8> {
        let small = |v: u64| u32::try_from(v).ok();
        let packed_block =
            (e.block_size % 2048 == 0 && e.block_size / 2048 < 63).then_some(e.block_size / 2048);
        let mut bits = packed_block.unwrap_or(63)
            | (e.blocks.len() as u32) << 6
            | u32::from(e.encrypted) << 22
            | e.method << 23;
        bits |= u32::from(small(e.stored_size).is_some()) << 29;
        bits |= u32::from(small(e.size).is_some()) << 30;
        bits |= u32::from(small(e.offset).is_some()) << 31;
        let mut b = bits.to_le_bytes().to_vec();
        if packed_block.is_none() {
            b.extend(e.block_size.to_le_bytes());
        }
        let mut put = |v: u64| match small(v) {
            Some(v) => b.extend(v.to_le_bytes()),
            None => b.extend(v.to_le_bytes()),
        };
        put(e.offset);
        put(e.size);
        if e.method != 0 {
            put(e.stored_size);
        }
        if e.blocks.len() > 1 || (e.encrypted && !e.blocks.is_empty()) {
            for block in &e.blocks {
                b.extend(block.to_le_bytes());
            }
        }
        b
    }

    /// The index up to and including the encoded entries.
    pub fn header(
        mount: &str,
        files: u32,
        directory: Option<(u64, u64)>,
        encoded: &[u8],
    ) -> Vec<u8> {
        let mut b = string(mount);
        b.extend(files.to_le_bytes());
        b.extend(0u64.to_le_bytes());
        b.extend(0u32.to_le_bytes());
        match directory {
            Some((offset, size)) => {
                b.extend(1u32.to_le_bytes());
                b.extend(offset.to_le_bytes());
                b.extend(size.to_le_bytes());
                b.extend([0; 20]);
            }
            None => b.extend(0u32.to_le_bytes()),
        }
        b.extend((encoded.len() as u32).to_le_bytes());
        b.extend(encoded);
        b.extend(0u32.to_le_bytes());
        b
    }

    /// A directory index: each directory with its files and their offsets
    /// into the encoded entries.
    pub fn directory(dirs: &[(&str, &[(&str, i32)])]) -> Vec<u8> {
        let mut b = (dirs.len() as u32).to_le_bytes().to_vec();
        for (dir, files) in dirs {
            b.extend(string(dir));
            b.extend((files.len() as u32).to_le_bytes());
            for (name, offset) in *files {
                b.extend(string(name));
                b.extend(offset.to_le_bytes());
            }
        }
        b
    }
}

#[cfg(test)]
mod tests {
    use super::{fixture::*, *};

    fn stored(offset: u64, size: u64) -> Entry {
        Entry {
            offset,
            stored_size: size,
            size,
            method: 0,
            encrypted: false,
            block_size: 0,
            blocks: vec![],
        }
    }

    fn packed(offset: u64, size: u64, blocks: &[u32]) -> Entry {
        Entry {
            offset,
            stored_size: blocks.iter().map(|b| u64::from(*b)).sum(),
            size,
            method: 1,
            encrypted: false,
            block_size: 262_144,
            blocks: blocks.to_vec(),
        }
    }

    fn malformed<T: std::fmt::Debug>(r: Result<T, PakError>) -> bool {
        matches!(r, Err(PakError::Malformed(_)))
    }

    // ── entries ──────────────────────────────────────────────────────────

    #[test]
    fn decodes_what_was_encoded() {
        let cases = [
            stored(0, 0),
            stored(54, 810),
            stored(u64::from(u32::MAX) + 1, u64::from(u32::MAX) + 2),
            packed(4096, 6131, &[3163]),
            packed(
                198_817_792,
                1_392_640,
                &[76_353, 75_066, 79_822, 71_846, 83_652, 30_506],
            ),
            Entry {
                encrypted: true,
                ..packed(8, 100, &[64])
            },
            Entry {
                encrypted: true,
                ..stored(8, 810)
            },
            Entry {
                block_size: 65_536,
                ..packed(8, 70_000, &[100, 200])
            },
            Entry {
                block_size: 1000,
                ..packed(8, 1500, &[100, 200])
            },
            Entry {
                method: 5,
                ..packed(8, 100, &[64])
            },
        ];
        for case in cases {
            let mut bytes = vec![0xEE; 7];
            bytes.extend(encode(&case));
            assert_eq!(Entry::decode(&bytes, 7).unwrap(), case);
        }
    }

    #[test]
    fn an_entry_cut_anywhere_is_refused() {
        let whole = encode(&packed(8, 600_000, &[10, 20, 30]));
        for len in 0..whole.len() {
            assert!(
                malformed(Entry::decode(whole.get(..len).unwrap(), 0)),
                "cut at {len}"
            );
        }
    }

    #[test]
    fn an_entry_offset_past_the_end_is_refused() {
        let bytes = encode(&stored(8, 8));
        assert!(malformed(Entry::decode(&bytes, bytes.len())));
        assert!(malformed(Entry::decode(&bytes, usize::MAX)));
    }

    #[test]
    fn blocks_that_do_not_add_up_to_the_stored_size_are_refused() {
        let mut e = packed(8, 600_000, &[10, 20, 30]);
        e.stored_size = 61;
        assert!(malformed(Entry::decode(&encode(&e), 0)));
    }

    /// An encrypted file's blocks are each padded to 16 bytes on disk, and
    /// its stored size counts the padding.  Seen in Torchlight: Infinite.
    #[test]
    fn an_encrypted_files_stored_size_counts_the_padding_of_each_block() {
        let one = Entry {
            encrypted: true,
            stored_size: 1120,
            ..packed(8, 2218, &[1113])
        };
        assert_eq!(Entry::decode(&encode(&one), 0).unwrap(), one);
        let three = Entry {
            encrypted: true,
            stored_size: 16 + 32 + 48,
            ..packed(8, 600_000, &[1, 17, 48])
        };
        assert_eq!(Entry::decode(&encode(&three), 0).unwrap(), three);
        // Without the padding it does not add up.
        let bare = Entry {
            encrypted: true,
            ..packed(8, 2218, &[1113])
        };
        assert!(malformed(Entry::decode(&encode(&bare), 0)));
        // A file that is not encrypted has none.
        let plain = Entry {
            stored_size: 1120,
            ..packed(8, 2218, &[1113, 0])
        };
        assert!(malformed(Entry::decode(&encode(&plain), 0)));
    }

    #[test]
    fn a_number_of_blocks_that_does_not_match_the_size_is_refused() {
        // 600,000 bytes in blocks of 262,144 is three blocks, not two.
        assert!(malformed(Entry::decode(
            &encode(&packed(8, 600_000, &[10, 20])),
            0
        )));
        // A file with bytes in it has at least one block.
        assert!(malformed(Entry::decode(&encode(&packed(8, 100, &[])), 0)));
        // A block size of nothing cannot hold a file.
        let e = Entry {
            block_size: 0,
            ..packed(8, 100, &[64])
        };
        assert!(malformed(Entry::decode(&encode(&e), 0)));
    }

    #[test]
    fn a_stored_file_has_no_blocks() {
        let e = Entry {
            blocks: vec![5, 5],
            block_size: 2048,
            ..stored(8, 10)
        };
        assert!(malformed(Entry::decode(&encode(&e), 0)));
    }

    #[test]
    fn a_block_larger_than_a_block_can_be_is_refused() {
        // A stored block is never much larger than the data it holds.
        let e = packed(8, 100, &[u32::MAX]);
        assert!(malformed(Entry::decode(&encode(&e), 0)));
    }

    // ── paths ────────────────────────────────────────────────────────────

    #[test]
    fn joins_a_path_under_the_game_folder() {
        assert_eq!(
            safe_path("../../../UE_game/Content/", "Art/Hero/", "T_Body.uasset").unwrap(),
            "UE_game/Content/Art/Hero/T_Body.uasset"
        );
        assert_eq!(
            safe_path("../../../", "/", "Game.uproject").unwrap(),
            "Game.uproject"
        );
        assert_eq!(
            safe_path("../../../Engine/", "/", "x.bin").unwrap(),
            "Engine/x.bin"
        );
        assert_eq!(safe_path("", "A/", "b").unwrap(), "A/b");
        assert_eq!(safe_path("/", "/", "b").unwrap(), "b");
    }

    #[test]
    fn refuses_paths_that_leave_the_folder() {
        let cases = [
            ("../../../Game/", "../", "x"),
            ("../../../Game/", "A/../../", "x"),
            ("../../../Game/", "A/", ".."),
            ("../../../Game/", "A/", "../x"),
            ("../../../Game/../", "A/", "x"),
            ("../../../Game/", "/etc/", "passwd"),
            ("/etc/", "/", "passwd"),
            ("C:/Windows/", "/", "x"),
            ("../../../Game/", "C:/", "x"),
            ("../../../Game/", "A/", "C:x"),
            ("../../../Game/", "A\\..\\..\\", "x"),
            ("../../../Game/", "A/", "..\\x"),
            ("\\\\server\\share\\", "/", "x"),
            ("../../../Game/", "A//", "x"),
            ("../../../Game/", "./", "x"),
            ("../../../Game/", "A/", "."),
            ("../../../Game/", "A/", ""),
            ("../../../Game/", "A/", "b/c"),
            ("../../../Game/", "A", "x"),
            ("../../../Game", "A/", "x"),
            ("../../../Game/", "A/", "x\0y"),
            ("../../../Game/", "A/", "x\ny"),
            ("../../../Game/", "A\u{7f}/", "x"),
        ];
        for (mount, dir, name) in cases {
            assert!(
                malformed(safe_path(mount, dir, name)),
                "{mount:?} {dir:?} {name:?} was joined"
            );
        }
    }

    // ── index ────────────────────────────────────────────────────────────

    #[test]
    fn reads_the_index_header() {
        let h =
            IndexHeader::parse(&header("../../../Game/", 2, Some((4096, 64)), &[1, 2, 3])).unwrap();
        assert_eq!(h.mount_point, "../../../Game/");
        assert_eq!(h.file_count, 2);
        assert_eq!(
            h.directory,
            Region {
                offset: 4096,
                size: 64
            }
        );
        assert_eq!(h.encoded, [1, 2, 3]);
    }

    #[test]
    fn padding_after_the_index_is_fine() {
        let mut bytes = header("../../../Game/", 0, Some((4096, 64)), &[]);
        bytes.extend([0; 15]);
        assert!(IndexHeader::parse(&bytes).is_ok());
    }

    #[test]
    fn an_index_cut_anywhere_is_refused() {
        let whole = header("../../../Game/", 2, Some((4096, 64)), &[1, 2, 3]);
        for len in 0..whole.len() {
            assert!(
                IndexHeader::parse(whole.get(..len).unwrap()).is_err(),
                "cut at {len}"
            );
        }
    }

    #[test]
    fn an_index_with_no_directory_is_not_supported() {
        let r = IndexHeader::parse(&header("../../../Game/", 2, None, &[]));
        assert!(matches!(r, Err(PakError::Unsupported(_))));
    }

    #[test]
    fn entries_written_in_full_are_not_supported() {
        let mut bytes = header("../../../Game/", 2, Some((4096, 64)), &[]);
        let at = bytes.len() - 4;
        bytes[at] = 1;
        assert!(matches!(
            IndexHeader::parse(&bytes),
            Err(PakError::Unsupported(_))
        ));
    }

    #[test]
    fn an_encoded_size_larger_than_the_index_is_refused() {
        let mut bytes = header("../../../Game/", 2, Some((4096, 64)), &[1, 2, 3]);
        let at = bytes.len() - 11;
        bytes[at..at + 4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(malformed(IndexHeader::parse(&bytes)));
    }

    #[test]
    fn a_flag_that_is_not_0_or_1_is_refused() {
        let good = header("../../../Game/", 2, Some((4096, 64)), &[]);
        let flags = 4 + 15 + 4 + 8; // after the mount point, the count and the seed
        for at in [flags, flags + 4] {
            let mut bytes = good.clone();
            bytes[at] = 2;
            assert!(malformed(IndexHeader::parse(&bytes)), "flag at {at}");
        }
    }

    // ── directory index ──────────────────────────────────────────────────

    /// An index of three files in two directories.
    fn three() -> (IndexHeader, Vec<u8>, [Entry; 3]) {
        let entries = [
            stored(54, 810),
            packed(4096, 6131, &[3163]),
            stored(9000, 1),
        ];
        let mut encoded = Vec::new();
        let mut at = Vec::new();
        for e in &entries {
            at.push(encoded.len() as i32);
            encoded.extend(encode(e));
        }
        let dir = directory(&[
            ("/", &[("Game.uproject", at[2])]),
            (
                "Art/Hero/",
                &[("T_Body.uasset", at[0]), ("T_Body.uexp", at[1])],
            ),
        ]);
        let h = IndexHeader::parse(&header(
            "../../../Game/",
            3,
            Some((4096, dir.len() as u64)),
            &encoded,
        ))
        .unwrap();
        (h, dir, entries)
    }

    #[test]
    fn lists_the_files_with_their_entries() {
        let (h, dir, entries) = three();
        let files = h.files(&dir).unwrap();
        let paths: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "Game/Game.uproject",
                "Game/Art/Hero/T_Body.uasset",
                "Game/Art/Hero/T_Body.uexp"
            ]
        );
        assert_eq!(files[0].entry, entries[2]);
        assert_eq!(files[1].entry, entries[0]);
        assert_eq!(files[2].entry, entries[1]);
    }

    #[test]
    fn a_directory_index_cut_anywhere_is_refused() {
        let (h, dir, _) = three();
        for len in 0..dir.len() {
            assert!(h.files(dir.get(..len).unwrap()).is_err(), "cut at {len}");
        }
    }

    #[test]
    fn padding_after_the_directory_index_is_fine() {
        let (h, mut dir, _) = three();
        dir.extend([0; 15]);
        assert_eq!(h.files(&dir).unwrap().len(), 3);
    }

    #[test]
    fn a_file_count_that_disagrees_with_the_header_is_refused() {
        let (mut h, dir, _) = three();
        h.file_count = 4;
        assert!(malformed(h.files(&dir)));
    }

    #[test]
    fn huge_counts_are_refused_before_anything_is_allocated() {
        let (h, _, _) = three();
        assert!(malformed(h.files(&u32::MAX.to_le_bytes())));
        let mut dir = 1u32.to_le_bytes().to_vec();
        dir.extend(string("/"));
        dir.extend(u32::MAX.to_le_bytes());
        assert!(malformed(h.files(&dir)));
    }

    #[test]
    fn an_entry_offset_outside_the_encoded_entries_is_refused() {
        let (h, _, _) = three();
        for bad in [i32::MAX, 10_000, -1, -2] {
            let dir = directory(&[("/", &[("a", 0), ("b", 0), ("c", bad)])]);
            assert!(malformed(h.files(&dir)), "offset {bad} was read");
        }
    }

    #[test]
    fn a_removed_file_is_left_out() {
        let (mut h, _, _) = three();
        h.file_count = 2;
        let dir = directory(&[("/", &[("a", 0), ("gone", i32::MIN), ("c", 0)])]);
        let files = h.files(&dir).unwrap();
        assert_eq!(files.len(), 2);
        assert!(files.iter().all(|f| f.path != "Game/gone"));
    }

    #[test]
    fn a_name_that_leaves_the_folder_is_refused() {
        let (h, _, _) = three();
        for (d, n) in [("../", "a"), ("/", "../a"), ("A/", "C:a"), ("/abs/", "a")] {
            let dir = directory(&[(d, &[(n, 0), ("b", 0), ("c", 0)])]);
            assert!(malformed(h.files(&dir)), "{d:?} {n:?} was listed");
        }
    }

    #[test]
    fn a_mount_point_that_leaves_the_folder_is_refused() {
        let (mut h, dir, _) = three();
        h.mount_point = "../../../Game/../../".into();
        assert!(malformed(h.files(&dir)));
    }
}
