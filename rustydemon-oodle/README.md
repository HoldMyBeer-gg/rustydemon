# rustydemon-oodle

Decodes data compressed with Oodle Kraken, the compression many Unreal
Engine games use for their `.pak` files.

```no_run
let block = std::fs::read("block.bin")?;
let bytes = rustydemon_oodle::decompress(&block, 65536)?;
# Ok::<(), Box<dyn std::error::Error>>(())
```

The caller says how many bytes the data unpacks to: a Kraken stream does
not record it, and the container around it does.

Written from a prose description of the format and checked against the
output of the closed library. It shares no code with any other decoder
and has no unsafe code.

Part of [Rusty Demon](https://github.com/HoldMyBeer-gg/rustydemon).
