//! The OBJ + MTL export: what the two text files say about materials.

use super::{encode_obj_with_materials, Blend, Mesh3dCpu, MeshBatch, MeshMaterial};

fn folder(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rustydemon-obj-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// One triangle per blend given, each with its own one-pixel texture.
fn mesh(blends: &[Blend]) -> Mesh3dCpu {
    let n = blends.len() as u32;
    Mesh3dCpu {
        positions: vec![[0.0; 3]; 3],
        uvs: vec![[0.0; 2]; 3],
        indices: (0..n).flat_map(|_| [0, 1, 2]).collect(),
        bbox_min: [0.0; 3],
        bbox_max: [0.0; 3],
        batches: (0..n)
            .map(|i| MeshBatch {
                start_index: i * 3,
                index_count: 3,
                material_id: i,
                blend: blends[i as usize],
            })
            .collect(),
        materials: (0..n)
            .map(|_| MeshMaterial {
                rgba: Some(vec![1, 2, 3, 4]),
                width: 1,
                height: 1,
            })
            .collect(),
    }
}

fn export(tag: &str, blends: &[Blend]) -> (String, String) {
    let dir = folder(tag);
    let obj = encode_obj_with_materials(&mesh(blends), &dir.join("head.obj")).unwrap();
    let mtl = std::fs::read_to_string(dir.join("head.mtl")).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    (String::from_utf8(obj).unwrap(), mtl)
}

#[test]
fn materials_are_named_after_the_file_so_two_exports_can_share_a_scene() {
    let (obj, mtl) = export("names", &[Blend::Opaque, Blend::Opaque]);
    assert!(mtl.contains("newmtl head_0\n"), "{mtl}");
    assert!(mtl.contains("newmtl head_1\n"), "{mtl}");
    assert!(obj.contains("usemtl head_0\n"), "{obj}");
    assert!(obj.contains("usemtl head_1\n"), "{obj}");
    assert!(!mtl.contains("material_"), "{mtl}");
}

#[test]
fn a_material_drawn_through_its_alpha_names_the_texture_as_its_alpha_map() {
    let (_, mtl) = export("alpha", &[Blend::Opaque, Blend::AlphaKey, Blend::Alpha]);
    let block = |i: usize| {
        let from = mtl.find(&format!("newmtl head_{i}")).unwrap();
        let rest = &mtl[from + 1..];
        &mtl[from..from + 1 + rest.find("newmtl").unwrap_or(rest.len())]
    };
    assert!(!block(0).contains("map_d"), "{mtl}");
    assert!(block(1).contains("map_d head_tex1.png\n"), "{mtl}");
    assert!(block(2).contains("map_d head_tex2.png\n"), "{mtl}");
}

#[test]
fn a_glow_keeps_its_alpha_out_of_the_material() {
    let (_, mtl) = export("glow", &[Blend::Add, Blend::Mod]);
    assert!(!mtl.contains("map_d"), "{mtl}");
}
