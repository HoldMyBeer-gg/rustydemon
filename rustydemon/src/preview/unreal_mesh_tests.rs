//! Tests for the Unreal mesh preview, on packages built by hand.

use std::collections::HashMap;

use rustydemon_unreal::{
    material::fixture::material_blending,
    mesh::fixture::{skeletal_mesh, triangle, LodSpec},
    package::fixture::{package, ImportSpec},
    texture::fixture::{inline, texture},
};

use super::unreal_mesh::*;
use super::PreviewPlugin;

/// The two halves of a package holding one object, named by the name at
/// `named`, of the class the first import is.
pub(super) fn halves(
    names: &[&str],
    imports: &[ImportSpec],
    named: i32,
    data: &[u8],
) -> (Vec<u8>, Vec<u8>) {
    let size = data.len() as i64;
    let at = package(names, imports, &[(-1, (named, 0), size, 0)]).len() as i64;
    let header = package(names, imports, &[(-1, (named, 0), size, at)]);
    let mut second = data.to_vec();
    second.extend([0xC1, 0x83, 0x2A, 0x9E]);
    (header, second)
}

const MESH_NAMES: &[&str] = &[
    "None",
    "Root",
    "Spine",
    "Skin",
    "SkeletalMesh",
    "/Script/Engine",
    "Class",
    "/Script/CoreUObject",
    "SK_Thing",
    "MaterialInstanceConstant",
    "MI_Skin",
    "/Game/Art/MI_Skin",
    "Package",
];

/// A mesh of `lods` whose one material is `/Game/Art/MI_Skin`.
fn a_mesh(lods: &[LodSpec]) -> (Vec<u8>, Vec<u8>) {
    let imports = [(7, 6, 0, 4), (5, 9, -3, 10), (7, 12, 0, 11)];
    let data = skeletal_mesh(0, &[(-2, 3)], &[(1, -1), (2, 0)], lods);
    halves(MESH_NAMES, &imports, 8, &data)
}

/// A material named `MI_Skin`.  Its imports: -2 is the texture
/// `/Game/Art/T_Red` and -4 the material `/Game/Art/MI_Parent`.
fn a_material(parent: Option<i32>, textures: &[(&str, i32)]) -> (Vec<u8>, Vec<u8>) {
    a_material_blending(parent, textures, None)
}

/// The same, naming a blend mode and whether it overrides its parent's.
fn a_material_blending(
    parent: Option<i32>,
    textures: &[(&str, i32)],
    blend: Option<(&str, bool)>,
) -> (Vec<u8>, Vec<u8>) {
    let (mut names, data) = material_blending(parent, textures, blend);
    let n = names.len() as i32;
    names.extend(
        [
            "/Script/Engine",
            "Class",
            "/Script/CoreUObject",
            "MaterialInstanceConstant",
            "MI_Skin",
            "T_Red",
            "/Game/Art/T_Red",
            "Package",
            "Texture2D",
            "MI_Parent",
            "/Game/Art/MI_Parent",
        ]
        .map(String::from),
    );
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let imports = [
        (n + 2, n + 1, 0, n + 3),
        (n, n + 8, -3, n + 5),
        (n + 2, n + 7, 0, n + 6),
        (n, n + 3, -5, n + 9),
        (n + 2, n + 7, 0, n + 10),
    ];
    halves(&names, &imports, n + 4, &data)
}

/// A 4 by 4 texture, all red, half see-through.
fn a_texture() -> (Vec<u8>, Vec<u8>) {
    let names = &[
        "None",
        "PF_B8G8R8A8",
        "Texture2D",
        "/Script/Engine",
        "Class",
        "/Script/CoreUObject",
        "T_Red",
    ];
    let pixels: Vec<u8> = [0, 0, 255, 128].repeat(16);
    let data = texture(0, (1, "PF_B8G8R8A8"), (4, 4), &[inline(4, 4, &pixels)]);
    halves(names, &[(5, 4, 0, 2)], 6, &data)
}

fn build(name: &str, header: &[u8], others: &[(&str, &[u8])]) -> super::PreviewOutput {
    let files: HashMap<&str, &[u8]> = others.iter().copied().collect();
    build_with(name, header, &|path: &str| {
        files.get(path).map(|b| b.to_vec())
    })
}

const PATH: &str = "Game/Content/Art/SK_Thing.uasset";
const SECOND: &str = "Game/Content/Art/SK_Thing.uexp";
const MATERIAL: &str = "Game/Content/Art/MI_Skin.uasset";
const MATERIAL_2: &str = "Game/Content/Art/MI_Skin.uexp";
const PARENT: &str = "Game/Content/Art/MI_Parent.uasset";
const PARENT_2: &str = "Game/Content/Art/MI_Parent.uexp";
const TEXTURE: &str = "Game/Content/Art/T_Red.uasset";
const TEXTURE_2: &str = "Game/Content/Art/T_Red.uexp";

#[test]
fn a_package_holding_a_skeletal_mesh_is_claimed() {
    let (header, _) = a_mesh(&[triangle()]);
    assert!(UnrealMeshPreview.can_preview(PATH, &header));
    assert!(!UnrealMeshPreview.can_preview(SECOND, &header));
    let (texture, _) = a_texture();
    assert!(!UnrealMeshPreview.can_preview(PATH, &texture));
    assert!(!UnrealMeshPreview.can_preview(PATH, b"not a package"));
    assert!(!UnrealMeshPreview.can_preview(PATH, &[]));
}

#[test]
fn the_most_detailed_level_is_drawn() {
    let far = LodSpec {
        indices: vec![2, 1, 0],
        ..triangle()
    };
    let (header, second) = a_mesh(&[triangle(), far]);
    let out = build(PATH, &header, &[(SECOND, &second)]);
    let mesh = out.mesh3d.expect("a mesh");
    // The game's Y runs the other way.
    assert_eq!(
        mesh.positions,
        [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, -2.0, 0.5]]
    );
    assert_eq!(mesh.uvs, triangle().uvs);
    assert_eq!(mesh.indices, [0, 1, 2]);
    assert_eq!(mesh.bbox_min, [0.0, -2.0, 0.0]);
    assert_eq!(mesh.bbox_max, [1.0, 0.0, 0.5]);
    assert_eq!(mesh.batches.len(), 1);
    let batch = mesh.batches[0];
    assert_eq!(
        (batch.start_index, batch.index_count, batch.material_id),
        (0, 3, 0)
    );
    let text = out.text.unwrap();
    assert!(text.contains("2 bones"), "{text}");
    assert!(text.contains("3 vertices"), "{text}");
    assert!(text.contains("1 triangle"), "{text}");
    assert!(text.contains("2 levels of detail"), "{text}");
    let labels: Vec<_> = out.extra_exports.iter().map(|e| e.label).collect();
    assert_eq!(
        labels,
        [
            "Export As OBJ",
            "Export As glTF (rigged)",
            "Export As web page"
        ]
    );
}

#[test]
fn a_material_that_cannot_be_found_is_said_and_left_unpainted() {
    let (header, second) = a_mesh(&[triangle()]);
    let out = build(PATH, &header, &[(SECOND, &second)]);
    let mesh = out.mesh3d.expect("a mesh");
    assert_eq!(mesh.materials.len(), 1);
    assert!(mesh.materials[0].rgba.is_none());
    let text = out.text.unwrap();
    assert!(text.contains("Skin"), "{text}");
    assert!(text.contains(MATERIAL), "{text}");
    assert!(text.contains("not painted"), "{text}");
}

#[test]
fn an_empty_slot_is_said_to_be_empty() {
    let imports = [(7, 6, 0, 4), (5, 9, -3, 10), (7, 12, 0, 11)];
    let data = skeletal_mesh(0, &[(-2, 3), (0, 2)], &[(1, -1), (2, 0)], &[triangle()]);
    let (header, second) = halves(MESH_NAMES, &imports, 8, &data);
    let out = build(PATH, &header, &[(SECOND, &second)]);
    let text = out.text.unwrap();
    assert!(text.contains("  Spine\n    no material is set\n"), "{text}");
    let mesh = out.mesh3d.expect("a mesh");
    assert_eq!(mesh.materials.len(), 2);
    assert!(mesh.materials[1].rgba.is_none());
}

#[test]
fn a_material_kept_outside_the_games_art_is_said() {
    let mut names = MESH_NAMES.to_vec();
    names[11] = "/SomePlugin/MI_Skin";
    let imports = [(7, 6, 0, 4), (5, 9, -3, 10), (7, 12, 0, 11)];
    let data = skeletal_mesh(0, &[(-2, 3)], &[(1, -1), (2, 0)], &[triangle()]);
    let (header, second) = halves(&names, &imports, 8, &data);
    let out = build(PATH, &header, &[(SECOND, &second)]);
    let text = out.text.unwrap();
    assert!(
        text.contains(
            "not painted: it is in /SomePlugin/MI_Skin, which is not with the game's art"
        ),
        "{text}"
    );
}

#[test]
fn a_material_is_painted_with_its_colour_texture() {
    let (header, second) = a_mesh(&[triangle()]);
    let (material, material_2) = a_material(None, &[("Mask", 0), ("NPR_ColoEmisMaskTex", -2)]);
    let (texture, texture_2) = a_texture();
    let out = build(
        PATH,
        &header,
        &[
            (SECOND, &second),
            (MATERIAL, &material),
            (MATERIAL_2, &material_2),
            (TEXTURE, &texture),
            (TEXTURE_2, &texture_2),
        ],
    );
    let mesh = out.mesh3d.expect("a mesh");
    let painted = &mesh.materials[0];
    assert_eq!((painted.width, painted.height), (4, 4));
    // The alpha of a colour texture is a mask, not how see-through it is.
    let rgba = painted.rgba.as_ref().expect("pixels");
    assert!(rgba.chunks(4).all(|p| p == [255, 0, 0, 255]));
    let text = out.text.unwrap();
    assert!(text.contains(TEXTURE), "{text}");
    assert!(text.contains("NPR_ColoEmisMaskTex"), "{text}");
    let labels: Vec<_> = out.extra_exports.iter().map(|e| e.label).collect();
    assert_eq!(
        labels,
        [
            "Export As OBJ",
            "Export As OBJ + MTL",
            "Export As glTF (rigged)",
            "Export As web page"
        ]
    );
}

/// The mesh drawn with a material of this blend mode, and a parent of
/// that one.
fn blended(
    own: Option<(&str, bool)>,
    parents: Option<(&str, bool)>,
) -> std::sync::Arc<super::Mesh3dCpu> {
    blended_out(own, parents).mesh3d.expect("a mesh")
}

/// All that is shown for that mesh.
fn blended_out(own: Option<(&str, bool)>, parents: Option<(&str, bool)>) -> super::PreviewOutput {
    let (header, second) = a_mesh(&[triangle()]);
    let (material, material_2) = a_material_blending(Some(-4), &[("BaseColor", -2)], own);
    let (parent, parent_2) = a_material_blending(None, &[], parents);
    let (texture, texture_2) = a_texture();
    build(
        PATH,
        &header,
        &[
            (SECOND, &second),
            (MATERIAL, &material),
            (MATERIAL_2, &material_2),
            (PARENT, &parent),
            (PARENT_2, &parent_2),
            (TEXTURE, &texture),
            (TEXTURE_2, &texture_2),
        ],
    )
}

#[test]
fn a_see_through_material_keeps_its_alpha() {
    use super::Blend;
    let alphas = |mesh: &super::Mesh3dCpu| -> Vec<u8> {
        let rgba = mesh.materials[0].rgba.as_ref().expect("pixels");
        rgba.chunks(4).map(|p| p[3]).collect()
    };
    let mesh = blended(Some(("BLEND_Translucent", true)), None);
    assert_eq!(mesh.batches[0].blend, Blend::Alpha);
    assert!(alphas(&mesh).iter().all(|a| *a == 128));
    let mesh = blended(Some(("BLEND_Masked", true)), None);
    assert_eq!(mesh.batches[0].blend, Blend::AlphaKey);
    assert!(alphas(&mesh).iter().all(|a| *a == 128));
    // Solid, said or not, and a mode named without overriding.
    for own in [
        None,
        Some(("BLEND_Opaque", true)),
        Some(("BLEND_Translucent", false)),
    ] {
        let mesh = blended(own, None);
        assert_eq!(mesh.batches[0].blend, Blend::Opaque, "{own:?}");
        assert!(alphas(&mesh).iter().all(|a| *a == 255), "{own:?}");
    }
}

#[test]
fn the_rigged_export_says_which_materials_are_see_through() {
    let exported = |own| {
        let out = blended_out(own, None);
        let export = out
            .extra_exports
            .iter()
            .find(|e| e.label == "Export As glTF (rigged)")
            .expect("the export");
        let glb = (export.build)(&[], std::path::Path::new("out")).unwrap();
        String::from_utf8_lossy(&glb).into_owned()
    };
    assert!(exported(Some(("BLEND_Translucent", true))).contains("\"alphaMode\":\"BLEND\""));
    assert!(exported(Some(("BLEND_Masked", true))).contains("\"alphaMode\":\"MASK\""));
    assert!(!exported(None).contains("alphaMode"));
}

#[test]
fn a_material_that_does_not_say_blends_as_its_parent_does() {
    use super::Blend;
    let mesh = blended(None, Some(("BLEND_Translucent", true)));
    assert_eq!(mesh.batches[0].blend, Blend::Alpha);
    // Its own word comes first.
    let mesh = blended(
        Some(("BLEND_Opaque", true)),
        Some(("BLEND_Translucent", true)),
    );
    assert_eq!(mesh.batches[0].blend, Blend::Opaque);
}

#[test]
fn a_material_with_no_colour_of_its_own_takes_its_parents() {
    let (header, second) = a_mesh(&[triangle()]);
    let (material, material_2) = a_material(Some(-4), &[("Mask", -2)]);
    let (parent, parent_2) = a_material(None, &[("BaseColor", -2)]);
    let (texture, texture_2) = a_texture();
    let out = build(
        PATH,
        &header,
        &[
            (SECOND, &second),
            (MATERIAL, &material),
            (MATERIAL_2, &material_2),
            (PARENT, &parent),
            (PARENT_2, &parent_2),
            (TEXTURE, &texture),
            (TEXTURE_2, &texture_2),
        ],
    );
    assert!(out.mesh3d.expect("a mesh").materials[0].rgba.is_some());
}

#[test]
fn materials_that_are_each_others_parents_end() {
    let (header, second) = a_mesh(&[triangle()]);
    let (material, material_2) = a_material(Some(-4), &[]);
    // The parent's parent is itself.
    let out = build(
        PATH,
        &header,
        &[
            (SECOND, &second),
            (MATERIAL, &material),
            (MATERIAL_2, &material_2),
            (PARENT, &material),
            (PARENT_2, &material_2),
        ],
    );
    let text = out.text.unwrap();
    assert!(text.contains("not painted"), "{text}");
    assert!(out.mesh3d.expect("a mesh").materials[0].rgba.is_none());
}

#[test]
fn a_missing_or_broken_second_file_is_said() {
    let (header, second) = a_mesh(&[triangle()]);
    let out = build(PATH, &header, &[]);
    assert!(out.mesh3d.is_none());
    assert!(out.text.unwrap().contains(SECOND));
    for len in 0..second.len() - 10 {
        let out = build(PATH, &header, &[(SECOND, &second[..len])]);
        assert!(out.mesh3d.is_none(), "{len}");
        assert!(out.text.unwrap().contains("Could not read it"), "{len}");
    }
}

#[test]
fn broken_materials_and_textures_do_not_panic() {
    let (header, second) = a_mesh(&[triangle()]);
    let (material, material_2) = a_material(None, &[("BaseColor", -2)]);
    let (texture, texture_2) = a_texture();
    for (len_m, len_t) in (0..material_2.len())
        .map(|l| (l, texture_2.len()))
        .chain((0..texture_2.len()).map(|l| (material_2.len(), l)))
    {
        let out = build(
            PATH,
            &header,
            &[
                (SECOND, &second),
                (MATERIAL, &material),
                (MATERIAL_2, &material_2[..len_m]),
                (TEXTURE, &texture),
                (TEXTURE_2, &texture_2[..len_t]),
            ],
        );
        assert!(out.mesh3d.is_some());
    }
}

#[test]
fn a_mesh_with_no_level_of_detail_is_said() {
    let (header, second) = a_mesh(&[]);
    let out = build(PATH, &header, &[(SECOND, &second)]);
    assert!(out.mesh3d.is_none());
    assert!(out.text.unwrap().contains("no level of detail"));
}

/// The mesh of the fixture, read back.
fn read_back(lods: &[LodSpec]) -> rustydemon_unreal::SkeletalMesh {
    let names: Vec<String> = MESH_NAMES.iter().map(|s| s.to_string()).collect();
    let data = skeletal_mesh(0, &[(-2, 3)], &[(1, -1), (2, 0)], lods);
    rustydemon_unreal::SkeletalMesh::parse(&names, &data).unwrap()
}

#[test]
fn a_rotation_is_mirrored_with_the_axis() {
    assert_eq!(mirrored([0.1, 0.2, 0.3, 0.9]), [-0.1, 0.2, -0.3, 0.9]);
    // No zero turns negative.
    let same = mirrored([0.0, 0.0, 0.0, 1.0]);
    assert_eq!(
        same.map(f32::to_bits),
        [0.0f32, 0.0, 0.0, 1.0].map(f32::to_bits)
    );
}

#[test]
fn the_rig_has_the_bones_and_each_section_as_a_part() {
    let mesh = read_back(&[triangle()]);
    let model = rigged(&mesh, vec![("00_Skin".into(), vec![1, 2, 3])], &[]);
    assert_eq!(model.parts[0].blend, super::Blend::Opaque);
    let see_through = rigged(&mesh, Vec::new(), &[super::Blend::Alpha]);
    assert_eq!(see_through.parts[0].blend, super::Blend::Alpha);
    assert!(model.z_up);
    assert_eq!(model.bones.len(), 2);
    assert_eq!(model.bones[0].name, "Root");
    assert_eq!(model.bones[1].name, "Spine");
    assert_eq!(model.bones[1].parent, Some(0));
    // Y runs the other way, as it does for the vertices, and the game's
    // centimetres are the file's metres.
    assert_eq!(model.bones[1].translation, [0.01, -0.02, 0.03]);
    assert_eq!(model.bones[1].rotation, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(model.bones[1].scale, [1.0; 3]);
    assert_eq!(model.parts.len(), 1);
    let part = &model.parts[0];
    assert_eq!(part.material.as_deref(), Some("00_Skin"));
    assert_eq!(
        part.positions,
        [[0.0, 0.0, 0.0], [0.01, 0.0, 0.0], [0.0, -0.02, 0.005]]
    );
    assert_eq!(part.uvs, triangle().uvs);
    assert_eq!(part.indices, [0, 1, 2]);
    // The one bone of the section's map is bone 1 of the mesh.
    let whole = [(1u16, 1.0f32), (0, 0.0), (0, 0.0), (0, 0.0)];
    assert_eq!(part.skin, [whole; 3]);
    assert_eq!(model.textures.len(), 1);
}

#[test]
fn a_part_holds_only_its_own_vertices() {
    use rustydemon_unreal::mesh::fixture::SectionSpec;
    let one = triangle();
    let section = |first_index, first_vertex, bone| SectionSpec {
        material: 0,
        first_index,
        triangles: 1,
        first_vertex,
        vertices: 3,
        bone_map: vec![bone],
    };
    let two = LodSpec {
        sections: vec![section(0, 0, 0), section(3, 3, 1)],
        indices: vec![0, 1, 2, 5, 4, 3],
        positions: [one.positions.clone(), vec![[9.0, 9.0, 9.0]; 3]].concat(),
        normals: [one.normals.clone(), one.normals.clone()].concat(),
        uvs: [one.uvs.clone(), one.uvs.clone()].concat(),
        weights: vec![([0, 0, 0, 0], [255, 0, 0, 0]); 6],
        ..one
    };
    let model = rigged(&read_back(&[two]), Vec::new(), &[]);
    assert_eq!(model.parts.len(), 2);
    assert_eq!(model.parts[1].positions, [[0.09, -0.09, 0.09]; 3]);
    assert_eq!(model.parts[1].indices, [0, 1, 2]);
    assert_eq!(model.parts[0].skin[0][0], (0, 1.0));
    assert_eq!(model.parts[1].skin[0][0], (1, 1.0));
}

#[test]
fn the_four_heaviest_of_eight_bones_are_kept() {
    use rustydemon_unreal::mesh::fixture::SectionSpec;
    let spec = LodSpec {
        sections: vec![SectionSpec {
            bone_map: vec![1, 0],
            ..triangle().sections[0].clone()
        }],
        // Places 0 and 1 are in the map; 7 is past its end.
        weights: vec![([0, 1, 7, 0], [10, 60, 90, 0]); 3],
        more_weights: Some(vec![([1, 0, 1, 0], [40, 30, 20, 5]); 3]),
        ..triangle()
    };
    let model = rigged(&read_back(&[spec]), Vec::new(), &[]);
    let skin = model.parts[0].skin[0];
    // 60 on place 1 (bone 0), 40 on place 1, 30 on place 0 (bone 1), 20
    // on place 1; the 90 names no bone and is left out.
    let weights: Vec<(u16, u8)> = skin
        .iter()
        .map(|(b, w)| (*b, (w * 255.0).round() as u8))
        .collect();
    assert_eq!(weights, [(0, 60), (0, 40), (1, 30), (0, 20)]);
}

#[test]
fn a_mesh_can_be_exported_rigged() {
    let (header, second) = a_mesh(&[triangle()]);
    let out = build(PATH, &header, &[(SECOND, &second)]);
    let labels: Vec<_> = out.extra_exports.iter().map(|e| e.label).collect();
    assert_eq!(
        labels,
        [
            "Export As OBJ",
            "Export As glTF (rigged)",
            "Export As web page"
        ]
    );
    let glb = (out.extra_exports[1].build)(&header, std::path::Path::new("out")).unwrap();
    assert!(glb.starts_with(b"glTF"));
    let text = String::from_utf8_lossy(&glb);
    assert!(text.contains("Spine"), "the bones are named");
}

/// Draws the mesh `UNREAL_MESH` names, of the install the folder
/// `UNREAL_INSTALL` names, and prints what the panel would say.  Writes
/// it to the files `UNREAL_OBJ` and `UNREAL_GLB` name.  Does nothing
/// when the first two are not set.
#[test]
fn a_real_mesh_is_drawn() {
    let (Some(root), Ok(path)) = (
        std::env::var_os("UNREAL_INSTALL"),
        std::env::var("UNREAL_MESH"),
    ) else {
        return;
    };
    let install = rustydemon_unreal::Install::open(std::path::Path::new(&root)).unwrap();
    let by_name = |p: &str| install.read_path(p).and_then(Result::ok);
    let header = by_name(&path).expect("the mesh");
    let out = build_with(&path, &header, &by_name);
    println!("{}", out.text.unwrap_or_default());
    let mesh = out.mesh3d.expect("a mesh");
    println!(
        "{} vertices, {} indices, {} batches, {} of {} materials painted",
        mesh.positions.len(),
        mesh.indices.len(),
        mesh.batches.len(),
        mesh.materials.iter().filter(|m| m.rgba.is_some()).count(),
        mesh.materials.len()
    );
    if let Ok(to) = std::env::var("UNREAL_GLB") {
        let export = out
            .extra_exports
            .iter()
            .find(|e| e.label == "Export As glTF (rigged)")
            .unwrap();
        let glb = (export.build)(&header, std::path::Path::new(&to)).unwrap();
        std::fs::write(&to, glb).unwrap();
    }
    if let Ok(to) = std::env::var("UNREAL_OBJ") {
        let obj = super::encode_obj_with_materials(&mesh, std::path::Path::new(&to)).unwrap();
        std::fs::write(&to, obj).unwrap();
    }
}

/// Tallies how the materials of the meshes of the install the folder
/// `UNREAL_INSTALL` names come out: one mesh in every `UNREAL_MESH_STEP`
/// (default 20) whose path holds `UNREAL_MESH_UNDER`.  Does nothing when
/// the folder is not set.
#[test]
fn real_meshes_are_painted() {
    use std::collections::BTreeMap;
    let Some(root) = std::env::var_os("UNREAL_INSTALL") else {
        return;
    };
    let under = std::env::var("UNREAL_MESH_UNDER").unwrap_or_default();
    let step = std::env::var("UNREAL_MESH_STEP")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(20);
    let install = rustydemon_unreal::Install::open(std::path::Path::new(&root)).unwrap();
    let by_name = |p: &str| install.read_path(p).and_then(Result::ok);
    let files = install.files();
    let candidates = files.iter().filter(|f| {
        let name = f.file.path.rsplit('/').next().unwrap_or("");
        name.starts_with("SK_") && name.ends_with(".uasset") && f.file.path.contains(&under)
    });
    let (mut meshes, mut whole, mut painted, mut slots) = (0, 0, 0, 0);
    let mut why: BTreeMap<String, (usize, String)> = BTreeMap::new();
    for f in candidates.step_by(step) {
        let Some(header) = by_name(&f.file.path) else {
            continue;
        };
        if !UnrealMeshPreview.can_preview(&f.file.path, &header) {
            continue;
        }
        let out = build_with(&f.file.path, &header, &by_name);
        let Some(mesh) = out.mesh3d else {
            continue;
        };
        meshes += 1;
        let done = mesh.materials.iter().filter(|m| m.rgba.is_some()).count();
        painted += done;
        slots += mesh.materials.len();
        whole += usize::from(done == mesh.materials.len());
        for line in out.text.unwrap_or_default().lines() {
            if let Some(reason) = line.trim().strip_prefix("not painted: ") {
                // The reason without the file it names.
                let kind = reason.rsplit(": ").next().unwrap_or(reason);
                let kind = match kind.split_once(".uasset ") {
                    Some((_, rest)) => rest,
                    None => kind,
                };
                let slot = why
                    .entry(kind.to_owned())
                    .or_insert((0, f.file.path.clone()));
                slot.0 += 1;
            }
        }
    }
    println!("{meshes} meshes, {whole} wholly painted; {painted} of {slots} materials painted");
    for (reason, (n, first)) in &why {
        println!("{n:6}  {reason}  (first: {first})");
    }
}
