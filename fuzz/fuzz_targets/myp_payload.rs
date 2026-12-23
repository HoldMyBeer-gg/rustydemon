#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = rustydemon_myp::unpack(data, 1 << 20, 1);
    let _ = rustydemon_myp::hash_path(&String::from_utf8_lossy(data));
});
