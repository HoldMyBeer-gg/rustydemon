# rustydemon-frostbite

Reads Frostbite 3 game data, as shipped by Dragon Age: Inquisition under
`Data/`, with the game's patch under `Update/` laid over it. Of several
patch folders the highest version is read, which is how a mod manager's
merged patch takes effect. Extra content packs under `Update/` are not
read yet.

```no_run
use rustydemon_frostbite::Archive;

let archive = Archive::open("Dragon Age Inquisition")?;
println!("{} assets", archive.ebx_count());
let bytes = archive.read_ebx("da3/animation/humanoid/elf/adultmale/em_skeleton")?;
println!("{} bytes", bytes.len());
# Ok::<(), rustydemon_frostbite::FrostbiteError>(())
```

Part of [Rusty Demon](https://github.com/HoldMyBeer-gg/rustydemon).
