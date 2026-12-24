use std::io::Cursor;

use super::*;

/// "peench peench " eight times over, as `zstd -19` wrote it.
const ZSTD: [u8; 28] = [
    0x28, 0xb5, 0x2f, 0xfd, 0x04, 0x68, 0x7d, 0x00, 0x00, 0x40, 0x70, 0x65, 0x65, 0x6e, 0x63, 0x68,
    0x20, 0x70, 0x01, 0x00, 0x45, 0x69, 0xe1, 0x02, 0x11, 0xe9, 0x3e, 0x10,
];
/// The same text through zlib, as older archives store it.
const ZLIB: [u8; 18] = [
    0x78, 0xda, 0x2b, 0x48, 0x4d, 0xcd, 0x4b, 0xce, 0x50, 0x28, 0xa0, 0x17, 0x05, 0x00, 0x26, 0xcf,
    0x29, 0x31,
];

pub(crate) fn text() -> Vec<u8> {
    b"peench peench ".repeat(8)
}

/// One file to put in a made-up archive.
pub(crate) struct Made {
    hash: u64,
    stored: Vec<u8>,
    size: u32,
    compression: u16,
}

pub(crate) fn made(hash: u64, stored: &[u8], size: usize, compression: u16) -> Made {
    Made {
        hash,
        stored: stored.to_vec(),
        size: size as u32,
        compression,
    }
}

fn header(table_offset: u64, count: u32) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"MYP\0");
    out.extend_from_slice(&6u32.to_le_bytes());
    out.extend_from_slice(&0xfd23_ec43u32.to_le_bytes());
    out.extend_from_slice(&table_offset.to_le_bytes());
    out.extend_from_slice(&1000u32.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.resize(0x28, 0);
    out
}

fn entry(offset: u64, header_size: u32, stored: u32, size: u32, hash: u64, comp: u16) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&offset.to_le_bytes());
    out.extend_from_slice(&header_size.to_le_bytes());
    out.extend_from_slice(&stored.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&hash.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&comp.to_le_bytes());
    assert_eq!(out.len(), 34);
    out
}

fn table(entries: &[Vec<u8>], next: u64) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&(entries.len() as u32).to_le_bytes());
    out.extend_from_slice(&next.to_le_bytes());
    for e in entries {
        out.extend_from_slice(e);
    }
    out
}

/// An archive of the given files, each behind a four byte header of its
/// own, with `per_table` entries to a table.
pub(crate) fn archive(files: &[Made], per_table: usize) -> Vec<u8> {
    let mut out = header(0, files.len() as u32);
    let mut rows = Vec::new();
    for f in files {
        let offset = out.len() as u64;
        out.extend_from_slice(&[2, 0, 4, 0]);
        out.extend_from_slice(&f.stored);
        rows.push(entry(
            offset,
            4,
            f.stored.len() as u32,
            f.size,
            f.hash,
            f.compression,
        ));
    }
    let first = out.len() as u64;
    out[12..20].copy_from_slice(&first.to_le_bytes());
    let chunks: Vec<&[Vec<u8>]> = rows.chunks(per_table.max(1)).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        let size = 12 + 34 * chunk.len();
        let next = if i + 1 < chunks.len() {
            (out.len() + size) as u64
        } else {
            0
        };
        out.extend_from_slice(&table(chunk, next));
    }
    out
}

pub(crate) fn three_files() -> Vec<u8> {
    archive(
        &[
            made(0x11, &ZSTD, text().len(), 1),
            made(0x22, &ZLIB, text().len(), 1),
            made(0x33, b"as it is", 8, 0),
        ],
        1000,
    )
}

fn open(bytes: Vec<u8>) -> Result<MypArchive<Cursor<Vec<u8>>>, MypError> {
    MypArchive::new(Cursor::new(bytes))
}

// ── Names ───────────────────────────────────────────────────────────────────

/// Hashes the game's own archives hold, for paths known to be in them.
#[test]
fn a_path_hashes_to_what_the_game_stores() {
    assert_eq!(
        hash_path("/resources/art/shaders/materials/default.mat"),
        0xf2f7_c3d4_b471_9635
    );
    assert_eq!(
        hash_path("/resources/art/dynamic/hair/model/hair_bfn_lana_a01.gr2"),
        0x147b_7932_8400_8594
    );
}

#[test]
fn the_hash_holds_at_every_block_edge() {
    assert_eq!(hash_path(""), 0xdead_beef_dead_beef);
    assert_eq!(hash_path("a"), 0x5826_47ac_58d6_8708);
    assert_eq!(hash_path("abcdefghijkl"), 0x75b5_0ec0_4012_f87b);
    assert_eq!(hash_path("abcdefghijklm"), 0x0f04_ab68_9281_28f9);
}

#[test]
fn a_path_is_hashed_without_regard_to_case() {
    assert_eq!(
        hash_path("/Resources/Art/Shaders/Materials/Default.MAT"),
        hash_path("/resources/art/shaders/materials/default.mat")
    );
}

// ── Header ──────────────────────────────────────────────────────────────────

#[test]
fn a_header_gives_the_first_table_and_the_file_count() {
    let h = parse_header(&header(0x1f4a_26fa, 11_887)).expect("a header");
    assert_eq!(
        h,
        Header {
            version: 6,
            table_offset: 0x1f4a_26fa,
            table_capacity: 1000,
            file_count: 11_887,
        }
    );
}

#[test]
fn an_empty_or_short_header_is_refused() {
    assert!(parse_header(&[]).is_err());
    let whole = header(0x200, 1);
    for len in 0..28 {
        assert!(parse_header(&whole[..len]).is_err(), "{len} bytes");
    }
}

#[test]
fn another_kind_of_file_is_not_an_archive() {
    let mut bytes = header(0x200, 1);
    bytes[..4].copy_from_slice(b"GAWB");
    assert!(matches!(parse_header(&bytes), Err(MypError::NotAnArchive)));
}

// ── Tables ──────────────────────────────────────────────────────────────────

#[test]
fn a_table_lists_its_files_and_the_table_after_it() {
    let bytes = table(
        &[
            entry(0x200, 36, 6545, 219_957, 0xb9f0_3971_a2f0_52d1, 1),
            entry(0x1bb5, 36, 16_036, 29_464, 0xf1ad_3404_d2ed_fa0a, 0),
        ],
        0x1f4a_abd6,
    );
    let t = parse_table(&bytes).expect("a table");
    assert_eq!(t.next, 0x1f4a_abd6);
    assert_eq!(t.entries.len(), 2);
    assert_eq!(
        t.entries[0],
        MypEntry {
            offset: 0x200,
            header_size: 36,
            stored_size: 6545,
            size: 219_957,
            hash: 0xb9f0_3971_a2f0_52d1,
            crc: 0,
            compression: 1,
        }
    );
    assert_eq!(t.entries[1].compression, 0);
}

/// A table is a fixed number of slots; the ones not in use are all zero.
#[test]
fn an_empty_slot_is_not_a_file() {
    let bytes = table(&[entry(0, 0, 0, 0, 0, 0), entry(0x200, 4, 8, 8, 7, 0)], 0);
    let t = parse_table(&bytes).expect("a table");
    assert_eq!(t.entries.len(), 1);
    assert_eq!(t.entries[0].hash, 7);
}

#[test]
fn an_empty_or_short_table_is_refused() {
    assert!(parse_table(&[]).is_err());
    let rows = vec![entry(0x200, 4, 8, 8, 7, 0); 3];
    let whole = table(&rows, 0);
    for len in 0..whole.len() {
        assert!(parse_table(&whole[..len]).is_err(), "{len} bytes");
    }
}

/// The count is the file's word for it: nothing is set aside on its say.
#[test]
fn a_table_claiming_more_files_than_it_holds_is_refused() {
    let mut bytes = table(&[entry(0x200, 4, 8, 8, 7, 0)], 0);
    bytes[..4].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(parse_table(&bytes).is_err());
    bytes[..4].copy_from_slice(&(MAX_TABLE_ENTRIES + 1).to_le_bytes());
    bytes.resize(12 + 34 * (MAX_TABLE_ENTRIES as usize + 1), 0);
    assert!(parse_table(&bytes).is_err());
}

// ── Unpacking ───────────────────────────────────────────────────────────────

#[test]
fn a_zstd_payload_unpacks() {
    assert_eq!(unpack(&ZSTD, text().len() as u32, 1).expect("text"), text());
}

#[test]
fn a_zlib_payload_unpacks() {
    assert_eq!(unpack(&ZLIB, text().len() as u32, 1).expect("text"), text());
}

#[test]
fn a_stored_payload_is_the_file() {
    assert_eq!(unpack(b"as it is", 8, 0).expect("bytes"), b"as it is");
    assert!(unpack(b"as it is", 9, 0).is_err(), "size does not match");
    assert!(unpack(b"as it is", 7, 0).is_err(), "size does not match");
}

/// A payload that unpacks to more than the table said is cut off and
/// refused, so a small file cannot fill memory.
#[test]
fn a_payload_larger_than_it_claims_is_refused() {
    assert!(unpack(&ZSTD, 10, 1).is_err());
    assert!(unpack(&ZLIB, 10, 1).is_err());
    assert!(unpack(&ZSTD, 0, 1).is_err());
}

#[test]
fn a_payload_smaller_than_it_claims_is_refused() {
    assert!(unpack(&ZSTD, text().len() as u32 + 1, 1).is_err());
    assert!(unpack(&ZLIB, text().len() as u32 + 1, 1).is_err());
}

#[test]
fn a_file_too_large_to_unpack_is_refused_before_any_work() {
    assert!(matches!(
        unpack(&ZSTD, MAX_FILE_SIZE + 1, 1),
        Err(MypError::TooLarge(_))
    ));
    assert!(matches!(
        unpack(&ZSTD, u32::MAX, 1),
        Err(MypError::TooLarge(_))
    ));
}

#[test]
fn a_broken_payload_is_an_error() {
    assert!(unpack(&[], 4, 1).is_err());
    assert!(unpack(b"not compressed at all", 4, 1).is_err());
    for len in 0..ZSTD.len() {
        assert!(
            unpack(&ZSTD[..len], text().len() as u32, 1).is_err(),
            "{len}"
        );
    }
    for len in 0..ZLIB.len() {
        assert!(
            unpack(&ZLIB[..len], text().len() as u32, 1).is_err(),
            "{len}"
        );
    }
    let mut bad = ZSTD;
    bad[2] ^= 0xff;
    assert!(unpack(&bad, text().len() as u32, 1).is_err());
    let mut bad = ZLIB;
    bad[5] ^= 0xff;
    assert!(unpack(&bad, text().len() as u32, 1).is_err());
}

// ── Whole archives ──────────────────────────────────────────────────────────

#[test]
fn an_archive_gives_a_file_by_the_hash_of_its_path() {
    let mut a = open(three_files()).expect("an archive");
    assert_eq!(a.entries().len(), 3);
    for hash in [0x11, 0x22] {
        let e = a.find(hash).expect("listed");
        assert_eq!(a.read(&e).expect("text"), text());
    }
    let e = a.find(0x33).expect("listed");
    assert_eq!(a.read(&e).expect("bytes"), b"as it is");
    assert!(a.find(0x44).is_none());
}

#[test]
fn files_listed_in_a_later_table_are_found() {
    let files: Vec<Made> = (1..=7u64).map(|h| made(h, b"as it is", 8, 0)).collect();
    let mut a = open(archive(&files, 3)).expect("an archive");
    assert_eq!(a.entries().len(), 7);
    let e = a.find(7).expect("in the third table");
    assert_eq!(a.read(&e).expect("bytes"), b"as it is");
}

#[test]
fn an_empty_or_cut_off_archive_is_refused() {
    assert!(open(Vec::new()).is_err());
    let whole = three_files();
    for len in [1, 4, 27, 0x28, 0x30, whole.len() - 40, whole.len() - 1] {
        assert!(open(whole[..len].to_vec()).is_err(), "{len} bytes");
    }
}

#[test]
fn a_table_past_the_end_of_the_file_is_refused() {
    for offset in [0x10_0000u64, u64::MAX, u64::MAX - 11, i64::MAX as u64] {
        let mut bytes = three_files();
        bytes[12..20].copy_from_slice(&offset.to_le_bytes());
        assert!(open(bytes).is_err(), "{offset:#x}");
    }
}

/// Tables point at one another; a file can make them point in a circle.
#[test]
fn tables_that_lead_back_to_themselves_are_refused() {
    let mut bytes = three_files();
    let first = u64::from_le_bytes(bytes[12..20].try_into().unwrap());
    let at = first as usize + 4;
    bytes[at..at + 8].copy_from_slice(&first.to_le_bytes());
    assert!(open(bytes).is_err());
}

#[test]
fn a_file_placed_past_the_end_of_the_archive_is_refused() {
    let cases: [(u64, u32, u32); 5] = [
        (0x10_0000, 4, 8),
        (u64::MAX, 4, 8),
        (u64::MAX - 5, 4, 8),
        (0x28, u32::MAX, 8),
        (0x28, 4, u32::MAX),
    ];
    for (offset, header_size, stored) in cases {
        let mut bytes = header(0x28, 1);
        bytes.extend_from_slice(&table(&[entry(offset, header_size, stored, 8, 7, 0)], 0));
        bytes.extend_from_slice(&[0; 64]);
        assert!(
            open(bytes).is_err(),
            "{offset:#x} {header_size:#x} {stored:#x}"
        );
    }
}

#[test]
fn a_file_that_claims_a_huge_size_is_refused_when_read() {
    let mut a = open(archive(&[made(7, &ZSTD, u32::MAX as usize, 1)], 1000)).expect("listed");
    let e = a.find(7).expect("listed");
    assert!(matches!(a.read(&e), Err(MypError::TooLarge(_))));
}

/// An entry handed in from elsewhere is checked like one from the table.
#[test]
fn reading_an_entry_the_archive_does_not_hold_is_an_error() {
    let mut a = open(three_files()).expect("an archive");
    let outside = MypEntry {
        offset: u64::MAX - 2,
        header_size: 4,
        stored_size: 8,
        size: 8,
        hash: 9,
        crc: 0,
        compression: 0,
    };
    assert!(a.read(&outside).is_err());
}

#[test]
fn a_missing_file_or_another_kind_of_file_does_not_open() {
    let dir = std::env::temp_dir().join(format!("rustydemon-myp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    assert!(matches!(
        MypArchive::open(dir.join("absent.tor")),
        Err(MypError::Io(_))
    ));
    let other = dir.join("other.tor");
    std::fs::write(&other, b"GAWB and then some more bytes to be a file").unwrap();
    assert!(matches!(
        MypArchive::open(&other),
        Err(MypError::NotAnArchive)
    ));
    let real = dir.join("real.tor");
    std::fs::write(&real, three_files()).unwrap();
    let mut a = MypArchive::open(&real).expect("an archive");
    let e = a.find(0x11).expect("listed");
    assert_eq!(a.read(&e).expect("text"), text());
    std::fs::remove_dir_all(&dir).unwrap();
}

/// With `SWTOR_ASSETS` set to an install's `Assets` folder, read a file the
/// game is known to hold.  Skipped otherwise: the project ships no game
/// files.
#[test]
#[ignore = "needs an install: set SWTOR_ASSETS"]
fn a_real_install_gives_up_a_known_file() {
    let Ok(dir) = std::env::var("SWTOR_ASSETS") else {
        return;
    };
    let path = Path::new(&dir).join("swtor_main_art_dynamic_head_1.tor");
    let mut a = MypArchive::open(path).expect("the head archive");
    assert!(a.entries().len() > 10_000);
    let e = a
        .find(hash_path(
            "/resources/art/dynamic/hair/model/hair_bfn_lana_a01.gr2",
        ))
        .expect("the model is listed");
    let bytes = a.read(&e).expect("it unpacks");
    assert_eq!(&bytes[..4], b"GAWB");
    assert_eq!(bytes.len(), 94_520);
    let entries = a.entries().to_vec();
    for e in entries.iter().take(500) {
        assert_eq!(a.read(e).expect("it unpacks").len(), e.size as usize);
    }
}
