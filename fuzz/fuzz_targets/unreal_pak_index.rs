#![no_main]
use std::io::Cursor;

use libfuzzer_sys::fuzz_target;
use rustydemon_unreal::{Entry, IndexHeader, Pak};

fuzz_target!(|data: &[u8]| {
    // The parts on their own, as an index that needed no key.
    let _ = Entry::decode(data, 0);
    if let Ok(header) = IndexHeader::parse(data) {
        let _ = header.files(data);
    }
    // And a whole pak, reading a few of the files it lists.
    if let Ok(mut pak) = Pak::new(Cursor::new(data), None) {
        let some: Vec<_> = pak.files().iter().take(8).map(|f| f.entry.clone()).collect();
        for entry in some {
            let _ = pak.read(&entry);
        }
    }
});
