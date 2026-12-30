#![no_main]
use libfuzzer_sys::fuzz_target;

// The first three bytes say how long the output should be, up to 16 MiB;
// the rest is the stream.
fuzz_target!(|data: &[u8]| {
    let Some((len, stream)) = data.split_at_checked(3) else {
        return;
    };
    let expected = usize::from(len[0]) | usize::from(len[1]) << 8 | usize::from(len[2]) << 16;
    if let Ok(out) = rustydemon_oodle::decompress(stream, expected) {
        assert_eq!(out.len(), expected);
    }
});
