#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = rustydemon_lib::blte::decode(data, &rustydemon_lib::Md5Hash([0; 16]), false);
});
