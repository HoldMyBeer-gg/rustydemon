//! The footer at the end of a pak.

use crate::{bytes::Bytes, PakError};

/// A game's own layout of the pak footer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialect {
    /// Unreal Engine 4.26 as Epic ships it.
    Stock,
    /// Torchlight: Infinite: its own magic, and one more byte after the
    /// version.
    TorchlightInfinite,
}

/// The footer of a pak.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Footer {
    pub dialect: Dialect,
    pub key_id: [u8; 16],
    pub index_encrypted: bool,
    pub version: u32,
    pub index_offset: u64,
    pub index_size: u64,
    pub index_sha1: [u8; 20],
    /// Compression methods by number, the first being method 1.
    pub methods: Vec<String>,
}

/// Bytes before the extra ones: key id, encrypted flag, magic, version.
const HEAD: usize = 25;
/// Bytes after the extra ones: offset, size, SHA-1, method names.
const REST: usize = 196;
const NAME_LEN: usize = 32;
const NAMES: usize = 5;

impl Dialect {
    const ALL: [Dialect; 2] = [Dialect::Stock, Dialect::TorchlightInfinite];

    const fn magic(self) -> u32 {
        match self {
            Dialect::Stock => 0x5A6F_12E1,
            Dialect::TorchlightInfinite => 0x6B2A_56B8,
        }
    }

    /// Bytes between the version and the index offset.
    const fn extra(self) -> usize {
        match self {
            Dialect::Stock => 0,
            Dialect::TorchlightInfinite => 1,
        }
    }

    /// The one version of the layout this reader knows for the dialect.
    const fn version(self) -> u32 {
        match self {
            Dialect::Stock => 11,
            Dialect::TorchlightInfinite => 12,
        }
    }

    /// The size of the longest footer of any dialect.
    pub(crate) const LONGEST_FOOTER: u64 = 222;

    /// How many bytes the record in front of a file's data takes.
    ///
    /// The record repeats the entry: offset, two sizes, method, SHA-1,
    /// the blocks of a compressed file, a flag byte and the block size.
    pub fn record_size(self, entry: &crate::Entry) -> u64 {
        let extra = match self {
            Dialect::Stock => 0,
            Dialect::TorchlightInfinite => 1,
        };
        let blocks = match entry.method {
            0 => 0,
            _ => u64::try_from(entry.blocks.len())
                .unwrap_or(u64::MAX)
                .saturating_mul(16)
                .saturating_add(4),
        };
        53u64.saturating_add(extra).saturating_add(blocks)
    }

    /// How many bytes the footer takes at the end of the file.
    pub const fn footer_size(self) -> usize {
        HEAD.saturating_add(self.extra()).saturating_add(REST)
    }
}

/// A method name is a short word: letters, digits, `_` and `-`.
fn method_name(raw: &[u8]) -> Result<Option<String>, PakError> {
    let end = raw
        .iter()
        .position(|&b| b == 0)
        .ok_or_else(|| PakError::Malformed("compression method name has no end".into()))?;
    let (name, padding) = raw.split_at(end);
    if padding.iter().any(|&b| b != 0) {
        return Err(PakError::Malformed(
            "compression method name has bytes after its end".into(),
        ));
    }
    if name.is_empty() {
        return Ok(None);
    }
    if !name
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
    {
        return Err(PakError::Malformed(
            "compression method name is not plain text".into(),
        ));
    }
    Ok(Some(String::from_utf8_lossy(name).into_owned()))
}

impl Footer {
    /// Read the footer from `tail`, the last bytes of a pak that is
    /// `file_len` bytes long.  `tail` may hold more than the footer.
    pub fn parse(tail: &[u8], file_len: u64) -> Result<Self, PakError> {
        for dialect in Dialect::ALL {
            let size = dialect.footer_size();
            let Some(start) = tail.len().checked_sub(size) else {
                continue;
            };
            let Some(footer) = tail.get(start..) else {
                continue;
            };
            let Some(magic) = footer.get(17..21) else {
                continue;
            };
            if magic == dialect.magic().to_le_bytes() {
                return Self::read(dialect, footer, file_len);
            }
        }
        Err(PakError::NotAPak)
    }

    fn read(dialect: Dialect, footer: &[u8], file_len: u64) -> Result<Self, PakError> {
        let mut b = Bytes::new(footer);
        let key_id = b.array()?;
        let index_encrypted = match b.take(1)? {
            [0] => false,
            [1] => true,
            _ => {
                return Err(PakError::Malformed(
                    "encrypted flag is neither 0 nor 1".into(),
                ))
            }
        };
        b.u32()?; // the magic, matched already
        let version = b.u32()?;
        if version != dialect.version() {
            return Err(PakError::UnsupportedVersion(version));
        }
        b.take(dialect.extra())?;
        let index_offset = b.u64()?;
        let index_size = b.u64()?;
        let index_sha1 = b.array()?;

        // The index lies whole between the start of the file and the footer.
        let footer_len = u64::try_from(footer.len())
            .map_err(|_| PakError::Malformed("footer is too large".into()))?;
        let room = file_len
            .checked_sub(footer_len)
            .ok_or_else(|| PakError::Malformed("file is shorter than its footer".into()))?;
        let end = index_offset
            .checked_add(index_size)
            .ok_or_else(|| PakError::Malformed("index offset and size overflow".into()))?;
        if index_size == 0 || end > room {
            return Err(PakError::Malformed(format!(
                "index of {index_size} bytes at {index_offset} does not fit before the footer"
            )));
        }

        let mut methods = Vec::new();
        let mut ended = false;
        for _ in 0..NAMES {
            match method_name(b.take(NAME_LEN)?)? {
                Some(_) if ended => {
                    return Err(PakError::Malformed(
                        "compression method after an empty slot".into(),
                    ))
                }
                Some(name) => methods.push(name),
                None => ended = true,
            }
        }

        Ok(Footer {
            dialect,
            key_id,
            index_encrypted,
            version,
            index_offset,
            index_size,
            index_sha1,
            methods,
        })
    }
}

/// Builders of made-up footers, for tests.
#[cfg(any(test, feature = "fixture"))]
#[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
pub mod fixture {
    use super::{Dialect, NAMES, NAME_LEN};

    /// A footer as a game would write it.
    pub fn footer(
        dialect: Dialect,
        encrypted: bool,
        offset: u64,
        size: u64,
        methods: &[&str],
    ) -> Vec<u8> {
        let mut b = vec![0; 16];
        b.push(u8::from(encrypted));
        b.extend(dialect.magic().to_le_bytes());
        b.extend(dialect.version().to_le_bytes());
        b.extend(vec![0; dialect.extra()]);
        b.extend(offset.to_le_bytes());
        b.extend(size.to_le_bytes());
        b.extend([0; 20]);
        for i in 0..NAMES {
            let mut name = methods
                .get(i)
                .map(|m| m.as_bytes().to_vec())
                .unwrap_or_default();
            name.resize(NAME_LEN, 0);
            b.extend(name);
        }
        b
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const STOCK_MAGIC: u32 = 0x5A6F_12E1;
    const TORCHLIGHT_MAGIC: u32 = 0x6B2A_56B8;

    /// A footer as a game would write it.
    struct Made {
        magic: u32,
        version: u32,
        extra: usize,
        encrypted: u8,
        offset: u64,
        size: u64,
        names: Vec<Vec<u8>>,
    }

    impl Made {
        fn stock() -> Self {
            Made {
                magic: STOCK_MAGIC,
                version: 11,
                extra: 0,
                encrypted: 0,
                offset: 1000,
                size: 500,
                names: vec![b"Zlib".to_vec()],
            }
        }

        fn torchlight() -> Self {
            Made {
                magic: TORCHLIGHT_MAGIC,
                version: 12,
                extra: 1,
                encrypted: 1,
                offset: 1000,
                size: 500,
                names: vec![b"Oodle".to_vec()],
            }
        }

        fn bytes(&self) -> Vec<u8> {
            let mut b = vec![0xAB; 16];
            b.push(self.encrypted);
            b.extend(self.magic.to_le_bytes());
            b.extend(self.version.to_le_bytes());
            b.extend(vec![0u8; self.extra]);
            b.extend(self.offset.to_le_bytes());
            b.extend(self.size.to_le_bytes());
            b.extend([0xCD; 20]);
            for i in 0..5 {
                let mut name = self.names.get(i).cloned().unwrap_or_default();
                name.resize(32, 0);
                b.extend(name);
            }
            b
        }
    }

    /// A file length that leaves room for the index and the footer.
    const LEN: u64 = 10_000;

    #[test]
    fn reads_a_stock_footer() {
        let f = Footer::parse(&Made::stock().bytes(), LEN).unwrap();
        assert_eq!(f.dialect, Dialect::Stock);
        assert_eq!(f.key_id, [0xAB; 16]);
        assert!(!f.index_encrypted);
        assert_eq!(f.version, 11);
        assert_eq!((f.index_offset, f.index_size), (1000, 500));
        assert_eq!(f.index_sha1, [0xCD; 20]);
        assert_eq!(f.methods, ["Zlib"]);
    }

    #[test]
    fn reads_a_torchlight_infinite_footer() {
        let f = Footer::parse(&Made::torchlight().bytes(), LEN).unwrap();
        assert_eq!(f.dialect, Dialect::TorchlightInfinite);
        assert!(f.index_encrypted);
        assert_eq!(f.version, 12);
        assert_eq!((f.index_offset, f.index_size), (1000, 500));
        assert_eq!(f.methods, ["Oodle"]);
    }

    #[test]
    fn the_two_layouts_differ_by_one_byte() {
        let longest = Dialect::ALL.iter().map(|d| d.footer_size()).max().unwrap();
        assert_eq!(Dialect::LONGEST_FOOTER, longest as u64);
        assert_eq!(Dialect::Stock.footer_size(), 221);
        assert_eq!(Dialect::TorchlightInfinite.footer_size(), 222);
    }

    #[test]
    fn finds_the_footer_at_the_end_of_a_longer_tail() {
        let mut tail = vec![0x11; 300];
        tail.extend(Made::torchlight().bytes());
        let f = Footer::parse(&tail, LEN).unwrap();
        assert_eq!(f.index_offset, 1000);
    }

    #[test]
    fn keeps_the_order_of_several_methods() {
        let mut m = Made::stock();
        m.names = vec![b"Zlib".to_vec(), b"Oodle".to_vec(), b"LZ4".to_vec()];
        let f = Footer::parse(&m.bytes(), LEN).unwrap();
        assert_eq!(f.methods, ["Zlib", "Oodle", "LZ4"]);
    }

    #[test]
    fn an_archive_with_no_compression_has_no_methods() {
        let mut m = Made::stock();
        m.names.clear();
        assert!(Footer::parse(&m.bytes(), LEN).unwrap().methods.is_empty());
    }

    #[test]
    fn empty_is_not_a_pak() {
        assert!(matches!(Footer::parse(&[], 0), Err(PakError::NotAPak)));
    }

    #[test]
    fn every_truncation_is_refused() {
        let whole = Made::torchlight().bytes();
        for cut in 1..whole.len() {
            let tail = whole.get(cut..).unwrap();
            assert!(Footer::parse(tail, LEN).is_err(), "cut of {cut} was read");
        }
    }

    #[test]
    fn a_wrong_magic_is_not_a_pak() {
        let mut m = Made::stock();
        m.magic = 0xDEAD_BEEF;
        assert!(matches!(
            Footer::parse(&m.bytes(), LEN),
            Err(PakError::NotAPak)
        ));
    }

    #[test]
    fn an_unknown_version_is_named() {
        let mut m = Made::stock();
        m.version = 99;
        assert!(matches!(
            Footer::parse(&m.bytes(), LEN),
            Err(PakError::UnsupportedVersion(99))
        ));
    }

    #[test]
    fn an_index_past_the_end_is_refused() {
        let mut m = Made::stock();
        m.offset = LEN;
        assert!(matches!(
            Footer::parse(&m.bytes(), LEN),
            Err(PakError::Malformed(_))
        ));
    }

    #[test]
    fn an_index_that_runs_into_the_footer_is_refused() {
        let mut m = Made::stock();
        m.offset = LEN - 221 - 499;
        assert!(matches!(
            Footer::parse(&m.bytes(), LEN),
            Err(PakError::Malformed(_))
        ));
    }

    #[test]
    fn an_index_right_up_to_the_footer_is_read() {
        let mut m = Made::stock();
        m.offset = LEN - 221 - 500;
        assert!(Footer::parse(&m.bytes(), LEN).is_ok());
    }

    #[test]
    fn sizes_that_overflow_are_refused() {
        let mut m = Made::torchlight();
        m.offset = u64::MAX - 10;
        m.size = 100;
        assert!(matches!(
            Footer::parse(&m.bytes(), LEN),
            Err(PakError::Malformed(_))
        ));
        m.offset = 0;
        m.size = u64::MAX;
        assert!(matches!(
            Footer::parse(&m.bytes(), LEN),
            Err(PakError::Malformed(_))
        ));
    }

    #[test]
    fn a_file_shorter_than_its_tail_is_refused() {
        assert!(Footer::parse(&Made::stock().bytes(), 100).is_err());
    }

    #[test]
    fn an_empty_index_is_refused() {
        let mut m = Made::stock();
        m.size = 0;
        assert!(matches!(
            Footer::parse(&m.bytes(), LEN),
            Err(PakError::Malformed(_))
        ));
    }

    #[test]
    fn a_method_name_that_is_not_plain_text_is_refused() {
        for bad in [
            b"../../x".to_vec(),
            vec![0xFF, 0xFE],
            b"Zl\nib".to_vec(),
            vec![b'A'; 32],
        ] {
            let mut m = Made::stock();
            m.names = vec![bad.clone()];
            assert!(
                matches!(Footer::parse(&m.bytes(), LEN), Err(PakError::Malformed(_))),
                "{bad:?} was taken as a method name"
            );
        }
    }

    #[test]
    fn a_name_after_a_gap_is_refused() {
        let mut m = Made::stock();
        m.names = vec![b"Zlib".to_vec(), Vec::new(), b"Oodle".to_vec()];
        assert!(matches!(
            Footer::parse(&m.bytes(), LEN),
            Err(PakError::Malformed(_))
        ));
    }

    #[test]
    fn an_encrypted_flag_other_than_0_or_1_is_refused() {
        let mut m = Made::stock();
        m.encrypted = 7;
        assert!(matches!(
            Footer::parse(&m.bytes(), LEN),
            Err(PakError::Malformed(_))
        ));
    }
    /// Checks the footer of every pak in the folder `UNREAL_PAKS` names.
    /// Does nothing when it is not set, as on a machine with no game.
    #[test]
    fn real_paks_have_a_footer() {
        let Some(dir) = std::env::var_os("UNREAL_PAKS") else {
            return;
        };
        let mut read = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "pak") {
                continue;
            }
            use std::io::{Read, Seek, SeekFrom};
            let mut file = std::fs::File::open(&path).unwrap();
            let len = file.metadata().unwrap().len();
            file.seek(SeekFrom::Start(len.saturating_sub(4096)))
                .unwrap();
            let mut tail = Vec::new();
            file.read_to_end(&mut tail).unwrap();
            let footer =
                Footer::parse(&tail, len).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert!(footer.methods.len() <= 5);
            read += 1;
        }
        assert!(read > 0, "no paks in UNREAL_PAKS");
    }
}
