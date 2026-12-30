# rustydemon-unreal

Reads the `.pak` archives of Unreal Engine 4 games.

It opens a pak, decrypts its index, lists every file with a path that stays
under the game's folder, and reads the files that are stored as they are.
Compressed files are listed but not unpacked yet.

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
