#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = rustydemon_lib::root::d4_texture::TextureBaseIndex::parse(data);
});
