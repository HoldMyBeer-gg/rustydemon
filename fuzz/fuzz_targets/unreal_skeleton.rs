#![no_main]
use libfuzzer_sys::fuzz_target;
use rustydemon_unreal::Skeleton;

fuzz_target!(|data: &[u8]| {
    // A few names, so a bone's name is sometimes one the package has.
    let names: Vec<String> = ["None", "Root", "Spine", "Hand"].map(String::from).to_vec();
    let _ = Skeleton::parse(&names, data);
});
