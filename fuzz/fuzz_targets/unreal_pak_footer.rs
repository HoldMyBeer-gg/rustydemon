#![no_main]
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    // The first eight bytes stand for the length of the file the tail
    // came from, so both are the fuzzer's to choose.
    let Some((len, tail)) = data.split_first_chunk::<8>() else {
        return;
    };
    if let Ok(footer) = rustydemon_unreal::Footer::parse(tail, u64::from_le_bytes(*len)) {
        let end = footer.index_offset.checked_add(footer.index_size);
        assert!(end.is_some_and(|end| end <= u64::from_le_bytes(*len)));
    }
});
