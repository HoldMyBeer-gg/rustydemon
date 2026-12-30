//! Decodes the pairs in `testdata`: our own inputs as a closed Oodle
//! library compressed them.  See the README there.

use std::fs;
use std::path::PathBuf;

/// Each packed file with the bytes it unpacks to.
fn pairs() -> Vec<(String, Vec<u8>, Vec<u8>)> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata");
    let mut pairs = Vec::new();
    for entry in fs::read_dir(&folder).expect("testdata folder") {
        let path = entry.expect("folder entry").path();
        if path.extension().is_none_or(|e| e != "kraken") {
            continue;
        }
        let name = path
            .file_name()
            .expect("file name")
            .to_string_lossy()
            .into_owned();
        let input = name.split('.').next().expect("an input's name");
        let raw = fs::read(folder.join(format!("{input}.bin"))).expect("raw file");
        pairs.push((name, fs::read(&path).expect("packed file"), raw));
    }
    pairs.sort();
    assert_eq!(pairs.len(), 14, "a pair is missing from testdata");
    pairs
}

#[test]
fn every_pair_unpacks() {
    for (name, packed, raw) in pairs() {
        assert_eq!(
            rustydemon_oodle::decompress(&packed, raw.len()).as_deref(),
            Ok(raw.as_slice()),
            "{name}"
        );
    }
}

#[test]
fn every_cut_of_a_pair_is_an_error() {
    for (name, packed, raw) in pairs() {
        // Every cut of the small ones, and a spread of the large.
        let step = packed.len() / 400 + 1;
        for cut in (0..packed.len()).step_by(step) {
            assert!(
                rustydemon_oodle::decompress(&packed[..cut], raw.len()).is_err(),
                "{name} cut at {cut}"
            );
        }
    }
}

#[test]
fn a_wrong_length_for_a_pair_is_an_error() {
    for (name, packed, raw) in pairs() {
        // A block that is one byte repeated does not say how many times:
        // it is as long as it is asked to be, up to a block.
        let is_fill = packed.len() == 6;
        let near = [raw.len() - 1, raw.len() + 1, raw.len() * 2];
        let far = [0, raw.len() + 0x4_0000, usize::MAX];
        for len in near.into_iter().filter(|_| !is_fill).chain(far) {
            assert!(
                rustydemon_oodle::decompress(&packed, len).is_err(),
                "{name} as {len} bytes"
            );
        }
    }
}

#[test]
fn no_changed_byte_of_a_pair_panics() {
    for (_, packed, raw) in pairs() {
        // Every byte of the small ones, and a spread of the large.
        let step = packed.len() / 400 + 1;
        let mut changed = packed.clone();
        for at in (0..packed.len()).step_by(step) {
            for flip in [0x01, 0x08, 0x80, 0xff] {
                changed[at] ^= flip;
                if let Ok(out) = rustydemon_oodle::decompress(&changed, raw.len()) {
                    assert_eq!(out.len(), raw.len());
                }
                changed[at] ^= flip;
            }
        }
    }
}
