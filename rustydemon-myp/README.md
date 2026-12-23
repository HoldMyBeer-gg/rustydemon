# rustydemon-myp

Reads MYP archives, the `.tor` files under `Assets/` in an install of
Star Wars: The Old Republic.

An archive stores no file names, only a hash of each path. Ask for a file
by the path the game would use:

```no_run
use rustydemon_myp::{hash_path, MypArchive};

let mut archive = MypArchive::open("Assets/swtor_main_art_dynamic_head_1.tor")?;
let hash = hash_path("/resources/art/shaders/materials/default.mat");
if let Some(entry) = archive.find(hash) {
    let bytes = archive.read(&entry)?;
    println!("{} bytes", bytes.len());
}
# Ok::<(), rustydemon_myp::MypError>(())
```

Part of [Rusty Demon](https://github.com/HoldMyBeer-gg/rustydemon).
