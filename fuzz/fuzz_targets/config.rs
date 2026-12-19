#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = rustydemon_lib::config::KeyValueConfig::from_reader(data);
    let _ = rustydemon_lib::config::VerBarConfig::from_reader(data);
});
