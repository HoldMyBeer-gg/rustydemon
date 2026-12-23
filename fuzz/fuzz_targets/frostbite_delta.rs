#![no_main]
use libfuzzer_sys::fuzz_target;

// The first two bytes say how much of the rest is the base payload; what
// follows that is the change laid over it.
fuzz_target!(|data: &[u8]| {
    let Some((split, rest)) = data.split_first_chunk::<2>() else {
        return;
    };
    let at = usize::from(u16::from_le_bytes(*split)).min(rest.len());
    let (base, delta) = rest.split_at(at);
    let _ = rustydemon_frostbite::patch::apply_delta(base, delta);
});
