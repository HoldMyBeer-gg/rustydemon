#![no_main]
use std::io::Cursor;

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = rustydemon_myp::parse_header(data);
    let _ = rustydemon_myp::parse_table(data);
    if let Ok(mut archive) = rustydemon_myp::MypArchive::new(Cursor::new(data)) {
        let some: Vec<_> = archive.entries().iter().take(8).copied().collect();
        for entry in some {
            let _ = archive.read(&entry);
        }
    }
});
