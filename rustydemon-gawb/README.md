# rustydemon-gawb

Reads the models of Star Wars: The Old Republic. The game names them
`.gr2`, but they are not Granny files: they open with `GAWB` and are
BioWare's own format.

```no_run
let bytes = std::fs::read("head_human_bfn_lana_a02.gr2")?;
let model = rustydemon_gawb::parse(&bytes)?;
for mesh in &model.meshes {
    println!("{}: {} vertices", mesh.name, mesh.positions.len());
}
# Ok::<(), Box<dyn std::error::Error>>(())
```

Part of [Rusty Demon](https://github.com/HoldMyBeer-gg/rustydemon).
