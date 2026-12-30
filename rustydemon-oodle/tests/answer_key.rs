//! Decodes folders of answers made with the closed library.
//!
//! The folders are not in the repository.  Without the variables below
//! these tests pass having checked nothing.

use std::fs;
use std::path::{Path, PathBuf};

fn files_ending(folder: &Path, extension: &str) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = fs::read_dir(folder)
        .expect("folder of answers")
        .map(|entry| entry.expect("folder entry").path())
        .filter(|path| path.extension().is_some_and(|e| e == extension))
        .collect();
    found.sort();
    found
}

/// Unpacks each packed file and compares it with the raw file `raw_of`
/// names for it.  A file that opens with another codec's block is passed
/// over: old versions of the library pick one for some inputs.
fn check(packed: &[PathBuf], raw_of: impl Fn(&Path) -> PathBuf) {
    assert!(!packed.is_empty(), "no packed files found");
    let mut failures = Vec::new();
    let mut checked = 0usize;
    for file in packed {
        let input = fs::read(file).expect("packed file");
        if input.get(1).is_some_and(|codec| codec & 0x7f != 6) {
            continue;
        }
        let raw = fs::read(raw_of(file)).expect("raw file");
        checked += 1;
        match rustydemon_oodle::decompress(&input, raw.len()) {
            Ok(out) if out == raw => {}
            Ok(out) => {
                let at = out.iter().zip(&raw).position(|(a, b)| a != b);
                failures.push(format!("{}: wrong bytes from {at:?}", file.display()));
            }
            Err(e) => failures.push(format!("{}: {e}", file.display())),
        }
    }
    let shown: Vec<&String> = failures.iter().take(30).collect();
    assert!(
        failures.is_empty(),
        "{} of {checked} pairs failed, the first of them: {shown:#?}",
        failures.len(),
    );
    println!("{checked} pairs unpacked");
}

/// `OODLE_KRAKEN_PAIRS` names a folder laid out as `raw/<name>.bin`
/// beside `<set>/<name>.L<level>.kraken`.
#[test]
fn every_pair_in_the_answer_key_unpacks() {
    let Some(root) = std::env::var_os("OODLE_KRAKEN_PAIRS").map(PathBuf::from) else {
        return;
    };
    let mut packed = Vec::new();
    for set in fs::read_dir(&root).expect("answer key folder") {
        let set = set.expect("folder entry").path();
        if set.is_dir() && set.file_name().is_some_and(|n| n != "raw") {
            packed.extend(files_ending(&set, "kraken"));
        }
    }
    check(&packed, |file| {
        let stem = file.file_stem().expect("file stem").to_string_lossy();
        let name = stem.rsplit_once(".L").expect("a level in the name").0;
        root.join("raw").join(format!("{name}.bin"))
    });
}

/// `OODLE_KRAKEN_BLOCKS` names a folder of `<name>.kraken` files, each
/// beside the `<name>.raw` it unpacks to.
#[test]
fn every_block_from_a_game_unpacks() {
    let Some(root) = std::env::var_os("OODLE_KRAKEN_BLOCKS").map(PathBuf::from) else {
        return;
    };
    check(&files_ending(&root, "kraken"), |file| {
        file.with_extension("raw")
    });
}

/// Every cut of a small packed file is an error, and no changed byte
/// makes the decoder do worse than return one.  Uses the folders above.
#[test]
fn no_cut_or_changed_byte_of_an_answer_panics() {
    let mut packed = Vec::new();
    if let Some(root) = std::env::var_os("OODLE_KRAKEN_BLOCKS").map(PathBuf::from) {
        packed.extend(files_ending(&root, "kraken"));
    }
    if let Some(root) = std::env::var_os("OODLE_KRAKEN_PAIRS").map(PathBuf::from) {
        packed.extend(files_ending(&root.join("v9"), "kraken"));
        packed.extend(files_ending(&root.join("v5"), "kraken"));
    }
    for file in packed {
        let input = fs::read(&file).expect("packed file");
        if input.len() > 3000 || input.get(1).is_some_and(|codec| codec & 0x7f != 6) {
            continue;
        }
        // The length the file unpacks to is not known here without its
        // pair, so find it: the one length the whole file unpacks to.
        let Some(len) = [
            1usize << 21,
            1 << 18,
            1 << 17,
            70_000,
            5_000,
            2_218,
            1_501,
            1_000,
        ]
        .into_iter()
        .chain(0..300)
        .find(|len| rustydemon_oodle::decompress(&input, *len).is_ok()) else {
            continue;
        };
        for cut in 0..input.len() {
            assert!(
                rustydemon_oodle::decompress(&input[..cut], len).is_err(),
                "{} cut at {cut}",
                file.display()
            );
        }
        let mut changed = input.clone();
        for at in 0..input.len() {
            for flip in [0x01, 0x10, 0x80, 0xff] {
                changed[at] ^= flip;
                if let Ok(out) = rustydemon_oodle::decompress(&changed, len) {
                    assert_eq!(out.len(), len);
                }
                changed[at] ^= flip;
            }
        }
    }
}
