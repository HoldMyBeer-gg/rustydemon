#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = rustydemon_myp::manifest_paths(data);
    let _ = rustydemon_myp::material_paths(data);
});
