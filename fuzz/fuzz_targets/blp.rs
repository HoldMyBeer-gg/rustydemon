#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(blp) = rustydemon_blp2::BlpFile::from_bytes(data.to_vec()) {
        for level in 0..blp.mipmap_count() as u32 {
            let _ = blp.get_pixels(level);
        }
    }
});
