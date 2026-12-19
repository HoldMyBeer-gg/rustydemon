#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    use rustydemon_lib::root::d3;
    let _ = d3::parse_root(data);
    let _ = d3::parse_subdir(data);
    let _ = d3::parse_core_toc(data);
    let _ = d3::parse_packages(data);
});
