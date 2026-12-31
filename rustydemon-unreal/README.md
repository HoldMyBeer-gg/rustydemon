# rustydemon-unreal

Reads the `.pak` archives of Unreal Engine 4 games.

It opens a pak, decrypts its index, lists every file with a path that stays
under the game's folder, and reads a file's bytes, decrypted and unpacked.
Files compressed with Oodle Kraken or zlib are unpacked; a file that uses
another method is listed and gives an error naming the method when read.

Two layouts are known: the engine's own for 4.26, and the one Torchlight:
Infinite uses, which has its own magic number and one more byte in the
footer and in front of each file. Torchlight: Infinite opens with no key
given. For another game with an encrypted index, pass its key.

```no_run
use rustydemon_unreal::{Key, Pak};

let key = Key::from_hex("0x0000000000000000000000000000000000000000000000000000000000000000")?;
let mut pak = Pak::open("Game/Content/Paks/pakchunk0-WindowsNoEditor.pak", Some(key))?;
for file in pak.files() {
    println!("{} ({} bytes)", file.path, file.entry.size);
}
let first = pak.files().first().map(|f| f.entry.clone());
if let Some(entry) = first {
    let bytes = pak.read(&entry)?;
    println!("{} bytes read", bytes.len());
}
# Ok::<(), rustydemon_unreal::PakError>(())
```

`Package` reads the header file of a cooked asset, the `.uasset` half:
its names, the objects it brings in from other packages, and the objects
it holds, each with its class and where its bytes sit in the `.uexp` half.

`Texture` reads a `Texture2D` object out of that second half: its size,
its pixel format by name, and where each mip's bytes are. The bytes are
left as they are stored, block compressed or not, for the caller to decode.

`Install` opens every pak under a game's folder as one, so a file is asked
for by its path alone. Where a patch holds a newer copy of a file, the
patch's copy is the one read.

The `unpak` example lists a pak or writes one file out of it:

```text
cargo run --release -p rustydemon-unreal --example unpak -- pakchunk0-WindowsNoEditor.pak
```
