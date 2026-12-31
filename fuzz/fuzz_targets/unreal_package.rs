#![no_main]
use libfuzzer_sys::fuzz_target;
use rustydemon_unreal::Package;

fuzz_target!(|data: &[u8]| {
    // The same bytes stand in for the second file: only the bounds matter.
    if let Ok(package) = Package::parse(data) {
        for export in &package.exports {
            let _ = package.class_of(export);
            let _ = package.data(export, data);
        }
    }
});
