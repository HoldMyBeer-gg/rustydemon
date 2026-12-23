#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(file) = rustydemon_gr2::GrannyFile::from_bytes(data) {
        let _ = file.texture_filenames();
        let _ = file.summary();
    }
});
