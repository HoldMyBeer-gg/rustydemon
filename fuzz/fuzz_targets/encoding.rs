#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = rustydemon_lib::encoding::EncodingHandler::from_reader(std::io::Cursor::new(data));
});
