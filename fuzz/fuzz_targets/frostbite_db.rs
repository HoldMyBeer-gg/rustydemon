#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = rustydemon_frostbite::parse_db(data);
    if let Ok(body) = rustydemon_frostbite::toc_body(data) {
        let _ = rustydemon_frostbite::parse_db(&body);
    }
});
