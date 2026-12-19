# Fuzz targets

One target per file reader. Every file a game install hands over is treated
as hostile, and these are how that is checked: each target feeds a reader
whatever bytes libFuzzer comes up with and asks only that it returns, with
a value or an error, without a panic, a hang or runaway memory.

```bash
cargo install cargo-fuzz
rustup toolchain install nightly

cargo +nightly fuzz list            # the targets
cargo +nightly fuzz run blte_decode # run one until stopped
scripts/fuzz-all.sh 20              # run each for 20 seconds
```

On Windows, put the address sanitizer's runtime on `PATH` first. It ships
with Visual Studio's C++ tools, beside `cl.exe`.

A target starts from nothing, so it spends its first minutes finding a
file's magic. To go deeper sooner, copy real files of that kind into
`fuzz/corpus/<target>/`. That folder is not committed: the project ships
no game files.

When a target finds an input, it is written to `fuzz/artifacts/<target>/`.
Turn it into a unit test beside the reader, see that test fail, then fix
the reader.

Readers reached only through an open install have an entry in
`rustydemon-lib/src/fuzz.rs`, and the app's readers in
`rustydemon/src/fuzz.rs`.
