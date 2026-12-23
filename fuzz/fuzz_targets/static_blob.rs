#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    rustydemon_lib::fuzz::static_blob(data);
});
