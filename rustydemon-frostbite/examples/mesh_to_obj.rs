//! Write a mesh's most detailed level as a Wavefront OBJ file, with its
//! texture coordinates and a material name for each part.
//!
//! ```text
//! cargo run --release -p rustydemon-frostbite --example mesh_to_obj -- <game folder> <mesh name> <out.obj>
//! ```

use std::fmt::Write;

use rustydemon_frostbite::{mesh::MeshSet, Archive};

const MESH_SET: u32 = 0x49B1_56D4;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [root, name, out] = args.as_slice() else {
        return Err("give the game folder, a mesh name and an output path".into());
    };
    let archive = Archive::open(root)?;
    let res = archive.read_res(name, MESH_SET)?;
    let meta = &archive.res(name, MESH_SET).ok_or("not listed")?.meta;
    let mesh = MeshSet::parse(&res, meta)?;
    let lod = mesh.lods.first().ok_or("no levels of detail")?;
    let chunk;
    let data = match (&lod.chunk, &lod.inline) {
        (Some(id), _) => {
            chunk = archive.read_chunk(id)?;
            &chunk[..]
        }
        (None, Some(range)) => &res[range.clone()],
        (None, None) => return Err("the level of detail has no data".into()),
    };
    let mut obj = String::new();
    if let Some(stem) = std::path::Path::new(out).file_stem() {
        writeln!(obj, "mtllib {}.mtl", stem.to_string_lossy())?;
    }
    let mut base = 1;
    for s in lod.sections.iter().filter(|s| !s.name.is_empty()) {
        let positions = s.positions(data)?;
        // every vertex gets a texture coordinate, so the two counts stay in step
        let uvs = s
            .uvs(data)?
            .filter(|uvs| uvs.len() == positions.len())
            .unwrap_or_else(|| vec![[0.0; 2]; positions.len()]);
        writeln!(obj, "o {}", s.name)?;
        writeln!(obj, "usemtl {}", s.name)?;
        for p in &positions {
            writeln!(obj, "v {} {} {}", p[0], p[1], p[2])?;
        }
        for uv in &uvs {
            writeln!(obj, "vt {} {}", uv[0], 1.0 - uv[1])?;
        }
        for tri in lod.indices(s, data)?.as_chunks::<3>().0 {
            let [a, b, c] = [tri[0] + base, tri[1] + base, tri[2] + base];
            writeln!(obj, "f {a}/{a} {b}/{b} {c}/{c}")?;
        }
        println!(
            "{:<28} {:>6} vertices {:>6} triangles",
            s.name,
            positions.len(),
            s.triangles
        );
        base += positions.len() as u32;
    }
    std::fs::write(out, obj)?;
    println!(
        "{} ({:?}), {} levels of detail",
        mesh.name,
        mesh.kind,
        mesh.lods.len()
    );
    Ok(())
}
