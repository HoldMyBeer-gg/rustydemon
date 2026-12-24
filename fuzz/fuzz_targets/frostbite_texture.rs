#![no_main]
use libfuzzer_sys::fuzz_target;
use rustydemon_frostbite::texture::TextureHeader;

// One input is both the resource and, past the header, its chunk of pixels.
fuzz_target!(|data: &[u8]| {
    if let Ok(header) = TextureHeader::parse(data) {
        let _ = header.format_name();
        let _ = header.to_dds(data.get(128..).unwrap_or(&[]));
    }
});
