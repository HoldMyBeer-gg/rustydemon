//! A pak opened for reading: its footer and the files it lists.

use std::io::{Read, Seek, SeekFrom};

use crate::{index::Region, Dialect, Entry, File, Footer, IndexHeader, Key, PakError};

/// The largest file this reader will hand back.
pub const MAX_FILE: u64 = 1 << 30;

/// The largest index or directory index this reader will load.
pub const MAX_INDEX: u64 = 256 << 20;

/// An open pak.
pub struct Pak<R> {
    reader: R,
    footer: Footer,
    key: Option<Key>,
    /// Bytes of the file in front of the footer.
    room: u64,
    mount_point: String,
    files: Vec<File>,
}

impl<R> std::fmt::Debug for Pak<R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pak")
            .field("footer", &self.footer)
            .field("mount_point", &self.mount_point)
            .field("files", &self.files.len())
            .finish_non_exhaustive()
    }
}

impl Pak<std::io::BufReader<std::fs::File>> {
    /// Open the pak at `path`.  See [`Pak::new`] for the key.
    pub fn open(path: impl AsRef<std::path::Path>, key: Option<Key>) -> Result<Self, PakError> {
        Pak::new(std::io::BufReader::new(std::fs::File::open(path)?), key)
    }
}

impl<R: Read + Seek> Pak<R> {
    /// Read the footer and the index of a pak.
    ///
    /// `key` decrypts an encrypted index.  With `None`, a game whose key
    /// is public knowledge is opened with that key.
    pub fn new(mut reader: R, key: Option<Key>) -> Result<Self, PakError> {
        let len = reader.seek(SeekFrom::End(0))?;
        let tail_len = len.min(Dialect::LONGEST_FOOTER);
        reader.seek(SeekFrom::Start(len.saturating_sub(tail_len)))?;
        let mut tail = Vec::new();
        reader.by_ref().take(tail_len).read_to_end(&mut tail)?;
        let footer = Footer::parse(&tail, len)?;
        // Footer::parse has checked the file is at least this long.
        let footer_len = u64::try_from(footer.dialect.footer_size()).unwrap_or(u64::MAX);
        let room = len.saturating_sub(footer_len);

        let key = key.or(Key::known(footer.dialect));
        let open = |mut bytes: Vec<u8>| -> Result<Vec<u8>, PakError> {
            if footer.index_encrypted {
                key.as_ref()
                    .ok_or(PakError::KeyNeeded)?
                    .decrypt(&mut bytes)?;
            }
            Ok(bytes)
        };

        let index = Region {
            offset: footer.index_offset,
            size: footer.index_size,
        };
        let plain = open(read_region(&mut reader, index, room, MAX_INDEX)?)?;
        let header = IndexHeader::parse(&plain).map_err(|e| match e {
            // The wrong key turns the index into noise.
            PakError::Malformed(_) if footer.index_encrypted => PakError::WrongKey,
            other => other,
        })?;
        let directory = open(read_region(&mut reader, header.directory, room, MAX_INDEX)?)?;
        let files = header.files(&directory)?;

        for file in &files {
            let e = &file.entry;
            let inside = e
                .offset
                .checked_add(e.stored_size)
                .is_some_and(|end| end <= room);
            if !inside {
                return Err(PakError::Malformed(format!(
                    "{} is {} bytes at {}, past the end of the pak",
                    file.path, e.stored_size, e.offset
                )));
            }
            if usize::try_from(e.method).map_or(true, |m| m > footer.methods.len()) {
                return Err(PakError::Malformed(format!(
                    "{} uses compression method {}, the pak names {}",
                    file.path,
                    e.method,
                    footer.methods.len()
                )));
            }
        }

        Ok(Pak {
            reader,
            footer,
            key,
            room,
            mount_point: header.mount_point,
            files,
        })
    }

    pub fn footer(&self) -> &Footer {
        &self.footer
    }

    pub fn dialect(&self) -> Dialect {
        self.footer.dialect
    }

    /// The mount point as the archive writes it, `../` steps and all.
    pub fn mount_point(&self) -> &str {
        &self.mount_point
    }

    pub fn files(&self) -> &[File] {
        &self.files
    }

    /// Take the list of files out, leaving the pak with none.  Reading a
    /// file by its entry still works.
    pub(crate) fn take_files(&mut self) -> Vec<File> {
        std::mem::take(&mut self.files)
    }

    /// Read a file's bytes, decrypted and unpacked.
    ///
    /// Files compressed with Oodle Kraken or zlib are unpacked.  Any other
    /// method gives [`PakError::Unsupported`], naming it.
    pub fn read(&mut self, entry: &Entry) -> Result<Vec<u8>, PakError> {
        if entry.size > MAX_FILE {
            return Err(PakError::TooLarge(entry.size));
        }
        let size = usize::try_from(entry.size).map_err(|_| PakError::TooLarge(entry.size))?;
        let codec = match entry.method {
            0 => None,
            method => Some(self.codec(method)?),
        };
        let key = match entry.encrypted {
            true => Some(self.key.clone().ok_or(PakError::KeyNeeded)?),
            false => None,
        };
        let overflow = || PakError::Malformed("a file's offset and size overflow".into());
        let mut at = entry
            .offset
            .checked_add(self.footer.dialect.record_size(entry))
            .ok_or_else(overflow)?;

        // What is on disk: the file whole, or its blocks one after another.
        // Encrypted data is padded to the cipher's block.
        let whole = [entry.size];
        let blocks: Vec<u64> = entry.blocks.iter().map(|b| u64::from(*b)).collect();
        let pieces: &[u64] = if codec.is_some() { &blocks } else { &whole };

        let mut out = Vec::new();
        for piece in pieces {
            let on_disk = match key {
                Some(_) => piece
                    .checked_next_multiple_of(CIPHER_BLOCK)
                    .ok_or_else(overflow)?,
                None => *piece,
            };
            let region = Region {
                offset: at,
                size: on_disk,
            };
            let mut bytes = read_region(
                &mut self.reader,
                region,
                self.room,
                MAX_FILE.saturating_add(CIPHER_BLOCK),
            )?;
            at = at.checked_add(on_disk).ok_or_else(overflow)?;
            if let Some(key) = &key {
                key.decrypt(&mut bytes)?;
            }
            bytes.truncate(usize::try_from(*piece).map_err(|_| PakError::TooLarge(*piece))?);

            let Some(codec) = codec else {
                out = bytes;
                continue;
            };
            // Every block unpacks to the block size but the last, which
            // holds what is left.
            let left = size.saturating_sub(out.len());
            let want = left.min(usize::try_from(entry.block_size).unwrap_or(usize::MAX));
            if want == 0 {
                return Err(PakError::Malformed(
                    "a file has more blocks than its size calls for".into(),
                ));
            }
            let unpacked = codec.unpack(&bytes, want)?;
            if unpacked.len() != want {
                return Err(PakError::Decompress(format!(
                    "a block unpacked to {} bytes, not {want}",
                    unpacked.len()
                )));
            }
            out.extend_from_slice(&unpacked);
        }
        if out.len() != size {
            return Err(PakError::Malformed(format!(
                "a file of {size} bytes unpacked to {}",
                out.len()
            )));
        }
        Ok(out)
    }

    /// The codec the footer names for a method number.
    fn codec(&self, method: u32) -> Result<Codec, PakError> {
        let name = usize::try_from(method)
            .ok()
            .and_then(|m| m.checked_sub(1))
            .and_then(|m| self.footer.methods.get(m))
            .ok_or_else(|| {
                PakError::Malformed(format!("compression method {method} is not named"))
            })?;
        if name.eq_ignore_ascii_case("Oodle") {
            Ok(Codec::Oodle)
        } else if name.eq_ignore_ascii_case("Zlib") {
            Ok(Codec::Zlib)
        } else {
            Err(PakError::Unsupported(format!(
                "files compressed with {name}"
            )))
        }
    }
}

/// AES pads to this many bytes.
const CIPHER_BLOCK: u64 = 16;

/// A way a pak compresses a block.
#[derive(Clone, Copy)]
enum Codec {
    Oodle,
    Zlib,
}

impl Codec {
    /// Unpack one block that should come to `want` bytes.
    fn unpack(self, packed: &[u8], want: usize) -> Result<Vec<u8>, PakError> {
        match self {
            Codec::Oodle => rustydemon_oodle::decompress(packed, want)
                .map_err(|e| PakError::Decompress(e.to_string())),
            Codec::Zlib => {
                // One byte past what is wanted shows a block that is too long
                // without unpacking the rest of it.
                let limit = u64::try_from(want).unwrap_or(u64::MAX).saturating_add(1);
                let mut out = Vec::new();
                flate2::read::ZlibDecoder::new(packed)
                    .take(limit)
                    .read_to_end(&mut out)
                    .map_err(|e| PakError::Decompress(e.to_string()))?;
                Ok(out)
            }
        }
    }
}

/// Read `region` of a file whose first `room` bytes are free for it.
fn read_region<R: Read + Seek>(
    reader: &mut R,
    region: Region,
    room: u64,
    most: u64,
) -> Result<Vec<u8>, PakError> {
    let inside = region
        .offset
        .checked_add(region.size)
        .is_some_and(|end| end <= room);
    if !inside {
        return Err(PakError::Malformed(format!(
            "{} bytes at {} do not fit in the pak",
            region.size, region.offset
        )));
    }
    if region.size > most {
        return Err(PakError::TooLarge(region.size));
    }
    let size = usize::try_from(region.size).map_err(|_| PakError::TooLarge(region.size))?;
    reader.seek(SeekFrom::Start(region.offset))?;
    let mut bytes = vec![0; size];
    reader.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// Builders of made-up paks, for tests.
#[cfg(any(test, feature = "fixture"))]
#[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
pub mod fixture {
    use crate::{footer, index::fixture as index, Dialect, Entry, Key};

    /// Bytes of nothing at the front of a made-up pak, where entries point.
    pub const DATA: u64 = 4096;

    /// One directory and the files in it.
    pub type Dir<'a> = (&'a str, &'a [(&'a str, Entry)]);

    fn sealed(mut plain: Vec<u8>, key: Option<&Key>) -> Vec<u8> {
        if let Some(key) = key {
            plain.resize(plain.len().next_multiple_of(16), 0);
            key.encrypt(&mut plain).expect("whole blocks");
        }
        plain
    }

    /// A whole pak: empty data, a directory index, an index and a footer.
    /// With a key the two indexes are encrypted.
    pub fn pak(
        dialect: Dialect,
        key: Option<&Key>,
        mount: &str,
        methods: &[&str],
        dirs: &[Dir],
    ) -> Vec<u8> {
        let mut encoded = Vec::new();
        let mut count = 0u32;
        let listed: Vec<(&str, Vec<(&str, i32)>)> = dirs
            .iter()
            .map(|(dir, files)| {
                let files = files
                    .iter()
                    .map(|(name, entry)| {
                        let at = encoded.len() as i32;
                        encoded.extend(index::encode(entry));
                        count += 1;
                        (*name, at)
                    })
                    .collect();
                (*dir, files)
            })
            .collect();
        let borrowed: Vec<(&str, &[(&str, i32)])> =
            listed.iter().map(|(d, f)| (*d, f.as_slice())).collect();
        let directory = sealed(index::directory(&borrowed), key);
        let head = sealed(
            index::header(mount, count, Some((DATA, directory.len() as u64)), &encoded),
            key,
        );
        let mut out = vec![0u8; DATA as usize];
        let index_offset = DATA + directory.len() as u64;
        out.extend(&directory);
        out.extend(&head);
        out.extend(footer::fixture::footer(
            dialect,
            key.is_some(),
            index_offset,
            head.len() as u64,
            methods,
        ));
        out
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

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

    fn packed(offset: u64, method: u32) -> Entry {
        Entry {
            offset,
            stored_size: 64,
            size: 100,
            method,
            encrypted: false,
            block_size: 2048,
            blocks: vec![64],
        }
    }

    fn other_key() -> Key {
        Key::new([7; 32])
    }

    /// Two files in two directories.
    fn small(dialect: Dialect, key: Option<&Key>) -> Vec<u8> {
        pak(
            dialect,
            key,
            "../../../Game/Content/",
            &["Oodle"],
            &[
                ("/", &[("a.bin", stored(0, 100))]),
                ("Art/", &[("b.uexp", packed(200, 1))]),
            ],
        )
    }

    fn open(bytes: Vec<u8>, key: Option<Key>) -> Result<Pak<Cursor<Vec<u8>>>, PakError> {
        Pak::new(Cursor::new(bytes), key)
    }

    fn paths(p: &Pak<Cursor<Vec<u8>>>) -> Vec<&str> {
        p.files().iter().map(|f| f.path.as_str()).collect()
    }

    #[test]
    fn lists_a_plain_stock_pak() {
        let p = open(small(Dialect::Stock, None), None).unwrap();
        assert_eq!(p.dialect(), Dialect::Stock);
        assert_eq!(p.mount_point(), "../../../Game/Content/");
        assert_eq!(paths(&p), ["Game/Content/a.bin", "Game/Content/Art/b.uexp"]);
        assert_eq!(p.files()[1].entry, packed(200, 1));
        assert_eq!(p.footer().methods, ["Oodle"]);
    }

    #[test]
    fn lists_an_encrypted_pak_with_the_key_given() {
        let key = other_key();
        let p = open(small(Dialect::Stock, Some(&key)), Some(key)).unwrap();
        assert_eq!(paths(&p), ["Game/Content/a.bin", "Game/Content/Art/b.uexp"]);
    }

    #[test]
    fn opens_torchlight_infinite_with_no_key_given() {
        let known = Key::known(Dialect::TorchlightInfinite).unwrap();
        let p = open(small(Dialect::TorchlightInfinite, Some(&known)), None).unwrap();
        assert_eq!(p.dialect(), Dialect::TorchlightInfinite);
        assert_eq!(p.files().len(), 2);
    }

    #[test]
    fn a_key_given_is_used_over_the_known_one() {
        let key = other_key();
        let p = open(small(Dialect::TorchlightInfinite, Some(&key)), Some(key));
        assert_eq!(p.unwrap().files().len(), 2);
    }

    #[test]
    fn an_encrypted_pak_with_no_key_says_a_key_is_needed() {
        let r = open(small(Dialect::Stock, Some(&other_key())), None);
        assert!(matches!(r, Err(PakError::KeyNeeded)));
    }

    #[test]
    fn the_wrong_key_is_named_as_that() {
        let r = open(
            small(Dialect::Stock, Some(&other_key())),
            Some(Key::new([8; 32])),
        );
        assert!(matches!(r, Err(PakError::WrongKey)));
        let known = Key::known(Dialect::TorchlightInfinite).unwrap();
        let r = open(
            small(Dialect::TorchlightInfinite, Some(&other_key())),
            Some(known),
        );
        assert!(matches!(r, Err(PakError::WrongKey)));
    }

    #[test]
    fn nothing_is_not_a_pak() {
        assert!(matches!(open(Vec::new(), None), Err(PakError::NotAPak)));
        assert!(matches!(
            open(vec![0; 10_000], None),
            Err(PakError::NotAPak)
        ));
    }

    #[test]
    fn a_pak_cut_short_anywhere_is_refused() {
        for (dialect, key) in [(Dialect::Stock, None), (Dialect::Stock, Some(other_key()))] {
            let whole = small(dialect, key.as_ref());
            // Every cut inside the indexes and the footer, and a few before.
            for len in (0..whole.len()).filter(|l| *l > DATA as usize - 4 || l % 500 == 0) {
                let cut = whole.get(..len).unwrap().to_vec();
                assert!(
                    open(cut, key.clone()).is_err(),
                    "cut at {len} of {} was read",
                    whole.len()
                );
            }
        }
    }

    #[test]
    fn no_changed_byte_makes_it_panic() {
        let whole = small(Dialect::Stock, None);
        for at in DATA as usize..whole.len() {
            for value in [0x00, 0x7F, 0x80, 0xFF] {
                let mut bytes = whole.clone();
                bytes[at] = value;
                let _ = open(bytes, None);
            }
        }
    }

    #[test]
    fn a_file_that_ends_past_the_pak_is_refused() {
        for entry in [
            stored(1 << 40, 100),
            stored(0, 1 << 40),
            stored(u64::MAX, 2),
            stored(u64::MAX - 1, u64::MAX),
        ] {
            let bytes = pak(
                Dialect::Stock,
                None,
                "../../../Game/",
                &[],
                &[("/", &[("a", entry)])],
            );
            assert!(matches!(open(bytes, None), Err(PakError::Malformed(_))));
        }
    }

    #[test]
    fn a_method_the_footer_does_not_name_is_refused() {
        let bytes = pak(
            Dialect::Stock,
            None,
            "../../../Game/",
            &["Zlib"],
            &[("/", &[("a", packed(0, 2))])],
        );
        assert!(matches!(open(bytes, None), Err(PakError::Malformed(_))));
        let bytes = pak(
            Dialect::Stock,
            None,
            "../../../Game/",
            &[],
            &[("/", &[("a", packed(0, 1))])],
        );
        assert!(matches!(open(bytes, None), Err(PakError::Malformed(_))));
    }

    #[test]
    fn an_empty_pak_lists_nothing() {
        let p = open(pak(Dialect::Stock, None, "../../../Game/", &[], &[]), None).unwrap();
        assert!(p.files().is_empty());
    }

    #[test]
    fn a_region_is_read_only_inside_its_room_and_under_the_cap() {
        let mut data = Cursor::new((0..100u8).collect::<Vec<_>>());
        let at = |offset, size| Region { offset, size };
        assert_eq!(
            read_region(&mut data, at(10, 5), 100, 50).unwrap(),
            [10, 11, 12, 13, 14]
        );
        assert_eq!(read_region(&mut data, at(95, 5), 100, 50).unwrap().len(), 5);
        assert!(matches!(
            read_region(&mut data, at(96, 5), 100, 50),
            Err(PakError::Malformed(_))
        ));
        assert!(matches!(
            read_region(&mut data, at(10, 5), 14, 50),
            Err(PakError::Malformed(_))
        ));
        assert!(matches!(
            read_region(&mut data, at(u64::MAX, 2), 100, 50),
            Err(PakError::Malformed(_))
        ));
        assert!(matches!(
            read_region(&mut data, at(0, 51), 100, 50),
            Err(PakError::TooLarge(51))
        ));
        // Room the file does not have.
        assert!(read_region(&mut data, at(90, 20), 1000, 50).is_err());
    }

    /// A pak of one file, with `data` written where the entry points.
    fn holding(dialect: Dialect, key: Option<&Key>, entry: Entry, data: &[u8]) -> Vec<u8> {
        let mut bytes = pak(
            dialect,
            key,
            "../../../Game/",
            &["Oodle"],
            &[("/", &[("a", entry.clone())])],
        );
        let at = entry.offset as usize + dialect.record_size(&entry) as usize;
        bytes[at..at + data.len()].copy_from_slice(data);
        bytes
    }

    #[test]
    fn reads_a_stored_file() {
        for dialect in [Dialect::Stock, Dialect::TorchlightInfinite] {
            let key = Key::known(dialect);
            let entry = stored(100, 5);
            let mut p = open(
                holding(dialect, key.as_ref(), entry.clone(), b"hello"),
                None,
            )
            .unwrap();
            assert_eq!(p.read(&entry).unwrap(), b"hello", "{dialect:?}");
        }
    }

    #[test]
    fn the_record_in_front_of_a_file_is_one_byte_longer_in_torchlight_infinite() {
        let e = stored(0, 5);
        assert_eq!(Dialect::Stock.record_size(&e), 53);
        assert_eq!(Dialect::TorchlightInfinite.record_size(&e), 54);
        let three = Entry {
            size: 5000,
            blocks: vec![1, 2, 3],
            stored_size: 6,
            ..packed(0, 1)
        };
        assert_eq!(Dialect::Stock.record_size(&three), 53 + 4 + 3 * 16);
    }

    #[test]
    fn reads_an_encrypted_stored_file() {
        let key = other_key();
        let plain = b"twenty bytes of text";
        let mut padded = plain.to_vec();
        padded.resize(32, 0xAA);
        key.encrypt(&mut padded).unwrap();
        let entry = Entry {
            encrypted: true,
            ..stored(100, 20)
        };
        let bytes = holding(Dialect::Stock, Some(&key), entry.clone(), &padded);
        let mut p = open(bytes, Some(key)).unwrap();
        assert_eq!(p.read(&entry).unwrap(), plain);
    }

    #[test]
    fn an_encrypted_file_in_a_pak_opened_with_no_key_says_a_key_is_needed() {
        let entry = Entry {
            encrypted: true,
            ..stored(100, 20)
        };
        let mut p = open(holding(Dialect::Stock, None, entry.clone(), &[0; 32]), None).unwrap();
        assert!(matches!(p.read(&entry), Err(PakError::KeyNeeded)));
    }

    #[test]
    fn an_empty_file_reads_as_nothing() {
        let entry = stored(100, 0);
        let mut p = open(holding(Dialect::Stock, None, entry.clone(), &[]), None).unwrap();
        assert!(p.read(&entry).unwrap().is_empty());
    }

    const TEXT: &[u8] = include_bytes!("../testdata/text_257.bin");
    const TEXT_PACKED: &[u8] = include_bytes!("../testdata/text_257.v6.L3.kraken");
    const RECORDS: &[u8] = include_bytes!("../testdata/records_3000.bin");
    const RECORDS_PACKED: &[u8] = include_bytes!("../testdata/records_3000.v6.L7.kraken");

    /// An entry for `blocks` of packed data that unpack to `size` bytes.
    fn blocks_of(size: usize, block_size: u32, blocks: &[&[u8]]) -> (Entry, Vec<u8>) {
        let entry = Entry {
            offset: 100,
            stored_size: blocks.iter().map(|b| b.len() as u64).sum(),
            size: size as u64,
            method: 1,
            encrypted: false,
            block_size,
            blocks: blocks.iter().map(|b| b.len() as u32).collect(),
        };
        (entry, blocks.concat())
    }

    #[test]
    fn reads_a_file_of_one_oodle_block() {
        for dialect in [Dialect::Stock, Dialect::TorchlightInfinite] {
            let (entry, data) = blocks_of(257, 257, &[TEXT_PACKED]);
            let mut p = open(holding(dialect, None, entry.clone(), &data), None).unwrap();
            assert_eq!(p.read(&entry).unwrap(), TEXT, "{dialect:?}");
        }
    }

    #[test]
    fn reads_a_file_of_several_oodle_blocks() {
        let (entry, data) = blocks_of(6257, 3000, &[RECORDS_PACKED, RECORDS_PACKED, TEXT_PACKED]);
        let mut p = open(holding(Dialect::Stock, None, entry.clone(), &data), None).unwrap();
        assert_eq!(p.read(&entry).unwrap(), [RECORDS, RECORDS, TEXT].concat());
    }

    #[test]
    fn the_method_name_is_matched_whatever_its_case() {
        let (entry, data) = blocks_of(257, 257, &[TEXT_PACKED]);
        let mut bytes = pak(
            Dialect::Stock,
            None,
            "../../../Game/",
            &["oodle"],
            &[("/", &[("a", entry.clone())])],
        );
        let at = 100 + Dialect::Stock.record_size(&entry) as usize;
        bytes[at..at + data.len()].copy_from_slice(&data);
        assert_eq!(open(bytes, None).unwrap().read(&entry).unwrap(), TEXT);
    }

    #[test]
    fn reads_encrypted_oodle_blocks() {
        let key = other_key();
        let mut entry = blocks_of(3257, 3000, &[RECORDS_PACKED, TEXT_PACKED]).0;
        entry.encrypted = true;
        let mut data = Vec::new();
        for block in [RECORDS_PACKED, TEXT_PACKED] {
            let mut padded = block.to_vec();
            padded.resize(block.len().next_multiple_of(16), 0x55);
            key.encrypt(&mut padded).unwrap();
            data.extend(padded);
        }
        entry.stored_size = data.len() as u64;
        let mut p = open(
            holding(Dialect::Stock, Some(&key), entry.clone(), &data),
            Some(key),
        )
        .unwrap();
        assert_eq!(p.read(&entry).unwrap(), [RECORDS, TEXT].concat());
    }

    #[test]
    fn reads_zlib_blocks() {
        use std::io::Write;
        let pack = |raw: &[u8]| {
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            z.write_all(raw).unwrap();
            z.finish().unwrap()
        };
        let (a, b) = (pack(&RECORDS[..2048]), pack(&RECORDS[2048..]));
        let (entry, data) = blocks_of(3000, 2048, &[&a, &b]);
        let mut bytes = pak(
            Dialect::Stock,
            None,
            "../../../Game/",
            &["Zlib"],
            &[("/", &[("a", entry.clone())])],
        );
        let at = 100 + Dialect::Stock.record_size(&entry) as usize;
        bytes[at..at + data.len()].copy_from_slice(&data);
        assert_eq!(open(bytes, None).unwrap().read(&entry).unwrap(), RECORDS);
    }

    #[test]
    fn a_method_this_reader_lacks_is_named() {
        let (entry, data) = blocks_of(257, 257, &[TEXT_PACKED]);
        let mut bytes = pak(
            Dialect::Stock,
            None,
            "../../../Game/",
            &["LZ4"],
            &[("/", &[("a", entry.clone())])],
        );
        let at = 100 + Dialect::Stock.record_size(&entry) as usize;
        bytes[at..at + data.len()].copy_from_slice(&data);
        match open(bytes, None).unwrap().read(&entry) {
            Err(PakError::Unsupported(what)) => assert!(what.contains("LZ4"), "{what}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_block_that_unpacks_to_the_wrong_length_is_refused() {
        // The entry says 300 bytes; the block holds 257.
        let (entry, data) = blocks_of(300, 300, &[TEXT_PACKED]);
        let mut p = open(holding(Dialect::Stock, None, entry.clone(), &data), None).unwrap();
        assert!(matches!(p.read(&entry), Err(PakError::Decompress(_))));
        // And 200, where it holds more.
        let (entry, data) = blocks_of(200, 200, &[TEXT_PACKED]);
        let mut p = open(holding(Dialect::Stock, None, entry.clone(), &data), None).unwrap();
        assert!(matches!(p.read(&entry), Err(PakError::Decompress(_))));
    }

    #[test]
    fn no_changed_byte_in_a_block_makes_it_panic() {
        let (entry, data) = blocks_of(3257, 3000, &[RECORDS_PACKED, TEXT_PACKED]);
        let whole = holding(Dialect::Stock, None, entry.clone(), &data);
        let at = 100 + Dialect::Stock.record_size(&entry) as usize;
        for i in (0..data.len()).step_by(3) {
            let mut bytes = whole.clone();
            bytes[at + i] ^= 0x41;
            if let Ok(out) = open(bytes, None).unwrap().read(&entry) {
                assert_eq!(out.len(), 3257);
            }
        }
    }

    #[test]
    fn an_entry_whose_blocks_do_not_fit_its_size_is_refused() {
        let mut p = open(
            holding(Dialect::Stock, None, stored(100, 5), b"hello"),
            None,
        )
        .unwrap();
        let base = blocks_of(257, 257, &[TEXT_PACKED]).0;
        for entry in [
            Entry {
                block_size: 0,
                ..base.clone()
            },
            Entry {
                blocks: vec![],
                ..base.clone()
            },
            Entry {
                blocks: vec![188, 188],
                ..base.clone()
            },
            Entry {
                blocks: vec![u32::MAX],
                ..base.clone()
            },
            Entry {
                size: MAX_FILE + 1,
                ..base.clone()
            },
            Entry {
                offset: u64::MAX - 60,
                ..base.clone()
            },
            Entry {
                size: 1 << 29,
                block_size: 1,
                blocks: vec![1; 4],
                ..base.clone()
            },
        ] {
            assert!(p.read(&entry).is_err(), "{entry:?} was read");
        }
    }

    #[test]
    fn an_entry_that_is_not_the_paks_own_is_checked_all_the_same() {
        let mut p = open(
            holding(Dialect::Stock, None, stored(100, 5), b"hello"),
            None,
        )
        .unwrap();
        let len = p.reader.get_ref().len() as u64;
        for entry in [
            stored(len, 1),
            stored(len - 60, 10),
            stored(u64::MAX, 1),
            stored(u64::MAX - 53, 1),
            stored(0, u64::MAX),
            Entry {
                encrypted: true,
                ..stored(len - 60, 1)
            },
            packed(0, 9),
        ] {
            assert!(p.read(&entry).is_err(), "{entry:?} was read");
        }
    }

    #[test]
    fn a_file_over_the_cap_is_refused_before_it_is_read() {
        let mut p = open(
            holding(Dialect::Stock, None, stored(100, 5), b"hello"),
            None,
        )
        .unwrap();
        let r = p.read(&stored(100, MAX_FILE + 1));
        assert!(matches!(
            r,
            Err(PakError::TooLarge(_)) | Err(PakError::Malformed(_))
        ));
    }

    /// Opens every pak in the folder `UNREAL_PAKS` names and lists it.
    /// Does nothing when it is not set.  Files that are not Unreal paks
    /// (a browser's language packs end in .pak too) are passed over.
    #[test]
    fn real_paks_list_their_files() {
        let Some(dir) = std::env::var_os("UNREAL_PAKS") else {
            return;
        };
        let (mut opened, mut files, mut packages, mut unpacked) = (0, 0, 0, 0);
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "pak") {
                continue;
            }
            match Pak::open(&path, None) {
                Ok(mut p) => {
                    opened += 1;
                    files += p.files().len();
                    // The second half of a cooked package ends with the
                    // engine's tag.  These are compressed.
                    let half = p
                        .files()
                        .iter()
                        .find(|f| f.path.ends_with(".uexp") && f.entry.method != 0);
                    if let Some(entry) = half.map(|f| f.entry.clone()) {
                        let bytes = p
                            .read(&entry)
                            .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                        assert!(
                            bytes.ends_with(&[0xC1, 0x83, 0x2A, 0x9E]),
                            "{}",
                            path.display()
                        );
                        unpacked += 1;
                    }
                    // A cooked package starts with the engine's tag.
                    let package = p
                        .files()
                        .iter()
                        .find(|f| f.path.ends_with(".uasset") && f.entry.method == 0);
                    if let Some(entry) = package.map(|f| f.entry.clone()) {
                        let bytes = p.read(&entry).unwrap();
                        assert_eq!(
                            bytes.get(..4),
                            Some(&[0xC1, 0x83, 0x2A, 0x9E][..]),
                            "{}",
                            path.display()
                        );
                        packages += 1;
                    }
                }
                Err(PakError::NotAPak) => {}
                Err(e) => panic!("{}: {e}", path.display()),
            }
        }
        println!("{opened} paks, {files} files, a package read from {packages}, one unpacked from {unpacked}");
        assert!(opened > 0 && files > 0 && packages > 0 && unpacked > 0);
    }
}
