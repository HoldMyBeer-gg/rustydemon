#![no_main]
use libfuzzer_sys::fuzz_target;
use rustydemon_unreal::Animation;

fuzz_target!(|data: &[u8]| {
    // Names a real animation's data refers to, so the reader gets past
    // the properties and into the tracks.
    let names: Vec<String> = [
        "None",
        "SequenceLength",
        "FloatProperty",
        "StructProperty",
        "BoolProperty",
        "ArrayProperty",
    ]
    .map(String::from)
    .to_vec();
    if let Ok(animation) = Animation::parse(&names, data) {
        // What is read holds together: a frame for every key.
        for track in &animation.tracks {
            if let Some(keys) = &track.translation {
                assert_eq!(keys.frames.len(), keys.values.len());
            }
            if let Some(keys) = &track.rotation {
                assert_eq!(keys.frames.len(), keys.values.len());
            }
        }
    }
});
