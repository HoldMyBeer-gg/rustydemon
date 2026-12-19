#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = rustydemon_messiah::repository::Repository::parse(data);
    let _ = rustydemon_messiah::material::Material::parse(data);
});
