//! Decodes every pair in a folder of answers made with the closed library.
//!
//! The folder is not in the repository.  Point `OODLE_KRAKEN_PAIRS` at one
//! laid out as `raw/<name>.bin` beside `<set>/<name>.L<level>.kraken`, and
//! this checks that each `.kraken` file unpacks to its `.bin`.  Without the
//! variable the test passes having checked nothing.

use std::fs;
use std::path::PathBuf;

#[test]
fn every_pair_in_the_answer_key_unpacks() {
    let Some(root) = std::env::var_os("OODLE_KRAKEN_PAIRS").map(PathBuf::from) else {
        return;
    };
    let mut packed: Vec<PathBuf> = Vec::new();
    for set in fs::read_dir(&root).expect("answer key folder") {
        let set = set.expect("folder entry").path();
        if !set.is_dir() || set.file_name().is_some_and(|n| n == "raw") {
            continue;
        }
        for file in fs::read_dir(&set).expect("set folder") {
            let file = file.expect("folder entry").path();
            if file.extension().is_some_and(|e| e == "kraken") {
                packed.push(file);
            }
        }
    }
    packed.sort();
    assert!(
        !packed.is_empty(),
        "no .kraken files under {}",
        root.display()
    );

    let mut failures = Vec::new();
    for file in &packed {
        let stem = file.file_stem().expect("file stem").to_string_lossy();
        let name = stem.rsplit_once(".L").expect("a level in the name").0;
        let raw = fs::read(root.join("raw").join(format!("{name}.bin"))).expect("raw file");
        let input = fs::read(file).expect("packed file");
        match rustydemon_oodle::decompress(&input, raw.len()) {
            Ok(out) if out == raw => {}
            Ok(_) => failures.push(format!("{}: wrong bytes", file.display())),
            Err(e) => failures.push(format!("{}: {e}", file.display())),
        }
    }
    let shown: Vec<&String> = failures.iter().take(20).collect();
    assert!(
        failures.is_empty(),
        "{} of {} pairs failed, the first of them: {shown:#?}",
        failures.len(),
        packed.len()
    );
}
