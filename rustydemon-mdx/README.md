# rustydemon-mdx

Reads the MDX models of Warcraft III, from the original game to Reforged:
meshes, materials, texture names and animation names.

```no_run
let data = std::fs::read("footman.mdx")?;
let model = rustydemon_mdx::parse(&data)?;
for geoset in &model.geosets {
    println!("{} vertices", geoset.positions.len());
}
# Ok::<(), Box<dyn std::error::Error>>(())
```

Skeletons, animation keys and particle emitters are not read.

Part of [Rusty Demon](https://github.com/HoldMyBeer-gg/rustydemon).
