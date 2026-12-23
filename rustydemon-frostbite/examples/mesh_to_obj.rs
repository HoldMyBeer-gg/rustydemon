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
        let name = obj_name(&s.name);
        writeln!(obj, "o {name}")?;
        writeln!(obj, "usemtl {name}")?;
        for p in &positions {
            writeln!(obj, "v {} {} {}", p[0], p[1], p[2])?;
        }
        for uv in &uvs {
            writeln!(obj, "vt {} {}", uv[0], 1.0 - uv[1])?;
        }
        for tri in lod.indices(s, data)?.as_chunks::<3>().0 {
            let [a, b, c] = face(*tri, base, positions.len())
                .map_err(|bad| format!("section {name} points at vertex {bad}"))?;
            writeln!(obj, "f {a}/{a} {b}/{b} {c}/{c}")?;
        }
        println!(
            "{:<28} {:>6} vertices {:>6} triangles",
            s.name,
            positions.len(),
            s.triangles
        );
        base += positions.len();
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

/// A section's name as one word on a line of the file.
fn obj_name(name: &str) -> String {
    // A line break in a name would start a line of the file's own.
    name.chars()
        .map(|c| if c.is_control() { '_' } else { c })
        .collect()
}

/// A triangle's corners as the file numbers them: from one, counted over
/// every section written so far.  `Err` is a corner that is not one of
/// the section's `vertices`.
fn face(tri: [u32; 3], base: usize, vertices: usize) -> Result<[usize; 3], u32> {
    if let Some(&bad) = tri.iter().find(|&&i| i as usize >= vertices) {
        return Err(bad);
    }
    Ok(tri.map(|i| i as usize + base))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corners_count_from_one_over_the_sections_before() {
        assert_eq!(face([0, 1, 2], 1, 3), Ok([1, 2, 3]));
        assert_eq!(face([2, 0, 1], 11, 3), Ok([13, 11, 12]));
    }

    #[test]
    fn a_corner_that_is_not_a_vertex_of_the_section_is_refused() {
        assert_eq!(face([0, 3, 1], 1, 3), Err(3));
        assert_eq!(face([0, 1, u32::MAX], 1, 3), Err(u32::MAX));
        assert_eq!(face([0, 0, 0], 1, 0), Err(0));
    }

    #[test]
    fn a_name_cannot_start_a_line_of_its_own() {
        assert_eq!(obj_name("body"), "body");
        assert_eq!(obj_name("body\nf 1 2 3"), "body_f 1 2 3");
        assert_eq!(obj_name("a\r\0\x7fb"), "a___b");
    }
}
