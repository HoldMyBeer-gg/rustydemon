#![no_main]
use libfuzzer_sys::fuzz_target;
use rustydemon_frostbite::{ebx, material, variation};

fuzz_target!(|data: &[u8]| {
    let _ = ebx::file_guid(data);
    let _ = ebx::import_files(data);
    if let Ok(file) = ebx::Ebx::parse(data) {
        let _ = material::vectors(&file);
        // A mesh a database could list: the file its first import names.
        let mesh = file.imports.first().map_or([0; 16], |import| import.file);
        let looks = variation::looks(&file, &mesh);
        let _ = variation::dressed(&looks);
    }
});
