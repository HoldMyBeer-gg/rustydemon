use rustydemon_gawb::{Kind, Mesh, Model, Piece};

use super::*;

fn piece(first_face: u32, face_count: u32, material: u32) -> Piece {
    Piece {
        first_face,
        face_count,
        material,
    }
}

/// A mesh of `faces` triangles, each on three vertices of its own.
fn mesh(name: &str, faces: u16, pieces: Vec<Piece>) -> Mesh {
    let vertices = usize::from(faces) * 3;
    Mesh {
        name: name.into(),
        positions: (0..vertices).map(|i| [i as f32, 2.0, 3.0]).collect(),
        uvs: vec![[0.5, 0.25]; vertices],
        indices: (0..u32::from(faces) * 3).collect(),
        pieces,
        ..Default::default()
    }
}

fn model(materials: &[&str], meshes: Vec<Mesh>) -> Model {
    Model {
        version: (5, 3),
        kind: Kind::Geometry,
        materials: materials.iter().map(|m| m.to_string()).collect(),
        meshes,
    }
}

fn batches(mesh: &Mesh3dCpu) -> Vec<(u32, u32, u32)> {
    mesh.batches
        .iter()
        .map(|b| (b.start_index, b.index_count, b.material_id))
        .collect()
}

// ── Telling the format ──────────────────────────────────────────────────────

/// Most files of the game are listed by hash, with no extension to go by.
#[test]
fn a_model_is_known_by_how_it_starts() {
    let plugin = GawbPreview;
    assert!(plugin.can_preview(
        "swtor_main_art_dynamic_head_1/0123456789abcdef",
        b"GAWB\x05\0\0\0"
    ));
    assert!(plugin.can_preview("hair_bfn_crab_a01.gr2", b"GAWB"));
    assert!(!plugin.can_preview("hair_bfn_crab_a01.gr2", b"\xb8\x67\xb0\xca"));
    assert!(!plugin.can_preview("hair.gr2", b""));
    assert!(!plugin.can_preview("hair.gr2", b"GAW"));
}

// ── The mesh the viewport draws ─────────────────────────────────────────────

#[test]
fn meshes_are_joined_and_each_piece_is_a_batch() {
    let m = model(
        &["skin", "eye"],
        vec![
            mesh("head", 2, vec![piece(0, 1, 0), piece(1, 1, 1)]),
            mesh("teeth", 1, vec![piece(0, 1, 1)]),
        ],
    );
    let cpu = cpu_mesh(&m).unwrap();
    assert_eq!(cpu.positions.len(), 9);
    assert_eq!(cpu.uvs.len(), 9);
    assert_eq!(cpu.indices, [0, 1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(batches(&cpu), [(0, 3, 0), (3, 3, 1), (6, 3, 1)]);
}

/// A mesh of more than 65,536 vertices names them with numbers two
/// bytes cannot hold.
#[test]
fn a_mesh_past_65536_vertices_keeps_every_triangle() {
    let faces = 21_846;
    let m = model(
        &["skin"],
        vec![
            mesh("teeth", 1, vec![piece(0, 1, 0)]),
            mesh("hall", faces, vec![piece(0, faces.into(), 0)]),
        ],
    );
    let cpu = cpu_mesh(&m).unwrap();
    assert_eq!(cpu.positions.len(), 3 + 65_538);
    assert_eq!(cpu.indices.len(), 3 + 65_538);
    assert_eq!(cpu.indices.last(), Some(&65_540));
    assert_eq!(batches(&cpu), [(0, 3, 0), (3, 65_538, 0)]);
}

/// The game's up is Y and a figure faces +Z; the viewport's up is Z.
#[test]
fn a_model_is_stood_up_for_the_viewport() {
    let m = model(&["skin"], vec![mesh("head", 1, vec![piece(0, 1, 0)])]);
    let cpu = cpu_mesh(&m).unwrap();
    assert_eq!(cpu.positions[1], [-1.0, 3.0, 2.0]);
    assert_eq!(cpu.bbox_min, [-2.0, 3.0, 2.0]);
    assert_eq!(cpu.bbox_max, [0.0, 3.0, 2.0]);
}

/// A model can carry a mesh of positions alone, to collide with.
#[test]
fn a_mesh_to_collide_with_is_not_drawn() {
    let mut collision = mesh("collision", 4, vec![piece(0, 4, 0)]);
    collision.uvs.clear();
    let m = model(
        &["skin"],
        vec![collision, mesh("head", 1, vec![piece(0, 1, 0)])],
    );
    let cpu = cpu_mesh(&m).unwrap();
    assert_eq!(cpu.positions.len(), 3);
    assert_eq!(batches(&cpu), [(0, 3, 0)]);
}

#[test]
fn a_model_of_positions_alone_is_drawn_plain() {
    let mut bare = mesh("bare", 1, vec![piece(0, 1, 0)]);
    bare.uvs.clear();
    let cpu = cpu_mesh(&model(&[], vec![bare])).unwrap();
    assert_eq!(cpu.positions.len(), 3);
    assert_eq!(cpu.uvs, vec![[0.0; 2]; 3]);
    assert_eq!(batches(&cpu), [(0, 3, u32::MAX)]);
}

#[test]
fn a_mesh_with_no_pieces_is_one_batch() {
    let cpu = cpu_mesh(&model(&["skin"], vec![mesh("head", 2, Vec::new())])).unwrap();
    assert_eq!(batches(&cpu), [(0, 6, u32::MAX)]);
}

// ── Whatever a file says ────────────────────────────────────────────────────

#[test]
fn a_piece_past_the_end_of_its_mesh_is_left_out() {
    let m = model(
        &["skin"],
        vec![mesh(
            "head",
            2,
            vec![
                piece(0, 1, 0),
                piece(1, 5, 0),
                piece(9, 1, 0),
                piece(u32::MAX, u32::MAX, 0),
                piece(1, u32::MAX, 0),
            ],
        )],
    );
    assert_eq!(batches(&cpu_mesh(&m).unwrap()), [(0, 3, 0)]);
}

#[test]
fn a_piece_naming_a_material_the_model_lacks_is_drawn_plain() {
    let m = model(&["skin"], vec![mesh("head", 1, vec![piece(0, 1, 7)])]);
    assert_eq!(batches(&cpu_mesh(&m).unwrap()), [(0, 3, u32::MAX)]);
}

#[test]
fn an_index_past_the_vertices_is_refused() {
    let mut bad = mesh("head", 1, vec![piece(0, 1, 0)]);
    bad.indices = vec![0, 1, 3];
    let said = cpu_mesh(&model(&["skin"], vec![bad])).err().unwrap();
    assert!(said.contains("vertex 3"), "{said}");
}

#[test]
fn a_model_with_nothing_to_draw_says_so() {
    assert!(cpu_mesh(&model(&[], Vec::new())).is_err());
    let empty = Mesh {
        name: "empty".into(),
        ..Default::default()
    };
    assert!(cpu_mesh(&model(&[], vec![empty])).is_err());
}

#[test]
fn a_file_that_does_not_read_is_reported_and_not_drawn() {
    let out = build_with("", b"GAWB then nothing a model has", &|_| None);
    assert!(out.mesh3d.is_none());
    let text = out.text.unwrap();
    assert!(text.contains("Could not read it"), "{text}");
}

// ── Textures ────────────────────────────────────────────────────────────────

/// A 2 by 1 texture, four bytes a pixel, with the given alpha.
fn dds(alpha: u8) -> Vec<u8> {
    let mut d = vec![0u8; 128];
    let mut put = |at: usize, v: u32| d[at..at + 4].copy_from_slice(&v.to_le_bytes());
    put(0, u32::from_le_bytes(*b"DDS "));
    put(4, 124);
    put(12, 1); // height
    put(16, 2); // width
    put(76, 32);
    put(80, 0x41); // colour, with alpha
    put(88, 32); // bits a pixel
    put(92, 0x00FF_0000);
    put(96, 0x0000_FF00);
    put(100, 0x0000_00FF);
    put(104, 0xFF00_0000);
    d.extend_from_slice(&[10, 20, 30, alpha, 40, 50, 60, alpha]);
    d
}

const MAT: &str = "<Material><input><semantic>DiffuseMap</semantic><type>texture</type>\
                   <value>art\\dynamic\\hair\\texture\\hair_crab_a01_d</value></input></Material>";

fn files(path: &str) -> Option<Vec<u8>> {
    match path {
        "/resources/art/shaders/materials/hair_crab_a01.mat" => Some(MAT.as_bytes().to_vec()),
        "/resources/art/dynamic/hair/texture/hair_crab_a01_d.dds" => Some(dds(0)),
        "/resources/art/shaders/materials/no_texture.mat" => Some(b"<Material />".to_vec()),
        "/resources/art/shaders/materials/bad_texture.mat" => {
            Some(MAT.replace("hair_crab_a01_d", "broken").into_bytes())
        }
        "/resources/art/dynamic/hair/texture/broken.dds" => Some(b"DDS ".to_vec()),
        "/resources/art/dynamic/hair/index.xml" => Some(INDEX.as_bytes().to_vec()),
        "/resources/art/shaders/materials/default.mat" => Some(
            MAT.replace(
                "dynamic\\hair\\texture\\hair_crab_a01_d",
                "defaultassets\\placeholder",
            )
            .into_bytes(),
        ),
        "/resources/art/defaultassets/placeholder.dds" => Some(dds(0)),
        _ => None,
    }
}

/// A material names its texture, and the texture's alpha is a mask the
/// shader reads, not how see-through the surface is.
#[test]
fn a_material_is_painted_with_its_diffuse_texture_made_solid() {
    let (materials, said) = paint(&["Hair_Crab_A01".to_owned()], &[], &files);
    assert_eq!(materials.len(), 1);
    assert_eq!((materials[0].width, materials[0].height), (2, 1));
    let rgba = materials[0].rgba.as_ref().unwrap();
    assert_eq!(rgba.len(), 8);
    assert_eq!((rgba[3], rgba[7]), (255, 255));
    assert!(said.contains("hair_crab_a01_d.dds"), "{said}");
}

#[test]
fn a_material_that_cannot_be_painted_says_why_and_keeps_its_place() {
    let names: Vec<String> = [
        "missing",
        "no_texture",
        "bad_texture",
        "../../x",
        "hair_crab_a01",
    ]
    .iter()
    .map(|n| n.to_string())
    .collect();
    let (materials, said) = paint(&names, &[], &files);
    assert_eq!(materials.len(), 5, "a batch finds its material by position");
    for m in &materials[..4] {
        assert!(m.rgba.is_none());
    }
    assert!(materials[4].rgba.is_some());
    for why in ["missing", "no_texture", "bad_texture"] {
        assert!(said.contains(why), "{why} not in {said}");
    }
}

// ── What the manifest says a model wears ────────────────────────────────────

const INDEX: &str = "<Assets><Asset>\
    <BaseFile>/art/dynamic/hair/model/hair_[bt]_crab_a01.gr2</BaseFile>\
    <Materials><Material id=\"1\" filename=\"/art/shaders/materials/hair_crab_a01.mat\" /></Materials>\
    <Bodytypes><Bodytype>bfn</Bodytype></Bodytypes></Asset></Assets>";
const HAIR: &str = "resources/art/dynamic/hair/model/hair_bfn_crab_a01.gr2";
const HAIR_MAT: &str = "/resources/art/shaders/materials/hair_crab_a01.mat";

#[test]
fn a_model_is_looked_up_in_the_manifest_of_its_kind_of_art() {
    assert_eq!(worn(HAIR, &files), [HAIR_MAT]);
    assert!(worn("resources/art/dynamic/hair/model/other.gr2", &files).is_empty());
    assert!(worn("resources/art/dynamic/boot/model/x.gr2", &files).is_empty());
}

/// A file listed by hash has no path to look up, and no manifest is read.
#[test]
fn a_model_with_no_path_is_not_looked_up() {
    let asked = std::cell::Cell::new(0usize);
    let count = |_: &str| {
        asked.set(asked.get() + 1);
        None
    };
    assert!(worn("swtor_main_art_dynamic_hair_1/0123456789abcdef", &count).is_empty());
    assert!(worn("", &count).is_empty());
    assert_eq!(asked.get(), 0);
}

/// Inside the file a material is often only called `default`, and the
/// material of that name is a stand-in.  The manifest has the real one.
#[test]
fn a_stand_in_material_is_painted_as_the_manifest_says() {
    let names = ["default".to_owned(), "defaultMirror".to_owned()];
    let (materials, said) = paint(&names, &[HAIR_MAT.to_owned()], &files);
    assert!(materials.iter().all(|m| m.rgba.is_some()));
    assert!(said.contains("hair_crab_a01_d.dds"), "{said}");
    assert!(!said.contains("placeholder"), "{said}");
}

#[test]
fn with_no_manifest_entry_a_stand_in_is_all_there_is() {
    let (materials, said) = paint(&["default".to_owned()], &[], &files);
    assert!(materials[0].rgba.is_some());
    assert!(said.contains("placeholder.dds"), "{said}");
}

#[test]
fn a_material_with_a_name_of_its_own_keeps_it() {
    let other = "/resources/art/shaders/materials/default.mat".to_owned();
    let (_, said) = paint(&["hair_crab_a01".to_owned()], &[other], &files);
    assert!(said.contains("hair_crab_a01_d.dds"), "{said}");
    assert!(!said.contains("placeholder"), "{said}");
}

/// A material can be cut for one sex; a body's own comes first.
#[test]
fn a_material_cut_for_the_models_sex_is_tried_first() {
    let cut: Vec<String> = ["a_f.mat", "a_m.mat", "a_u.mat", "plain.mat"]
        .iter()
        .map(|m| m.to_string())
        .collect();
    assert_eq!(
        in_order("art/dynamic/chest/model/chest_bmn_a.gr2", &cut),
        ["a_m.mat", "a_u.mat", "plain.mat", "a_f.mat"]
    );
    assert_eq!(
        in_order("art/dynamic/chest/model/chest_bfa_a.gr2", &cut),
        ["a_f.mat", "a_u.mat", "plain.mat", "a_m.mat"]
    );
    assert_eq!(in_order("0123456789abcdef", &cut), cut);
}

/// A model names any number of materials; each costs two reads.
#[test]
fn only_so_many_materials_are_looked_up() {
    let asked = std::cell::Cell::new(0usize);
    let count = |_: &str| {
        asked.set(asked.get() + 1);
        None
    };
    let names: Vec<String> = (0..10_000).map(|i| format!("m{i}")).collect();
    let (materials, _) = paint(&names, &[], &count);
    assert_eq!(materials.len(), 10_000);
    assert!(asked.get() <= MAX_MATERIALS, "{}", asked.get());
}

#[test]
#[ignore = "needs an install: set SWTOR_ASSETS"]
fn a_real_model_is_drawn_with_its_texture() {
    let assets = std::env::var("SWTOR_ASSETS").unwrap();
    let root = std::path::Path::new(&assets).parent().unwrap();
    let handler = rustydemon_lib::CascHandler::open_local(root, "swtor").unwrap();
    let by_name = |path: &str| handler.open_file_by_name(path).ok();
    for path in [
        "resources/art/dynamic/hair/model/hair_bfn_lana_a01.gr2",
        "resources/art/dynamic/head/model/head_bfn_lana_a01.gr2",
    ] {
        let data = handler.open_file_by_name(path).unwrap();
        assert!(GawbPreview.can_preview(path, &data));
        let out = build_with(path, &data, &by_name);
        let text = out.text.unwrap();
        println!("{path}\n{text}");
        let mesh = out.mesh3d.expect("a mesh to draw");
        assert!(!mesh.batches.is_empty());
        assert!(
            mesh.materials.iter().any(|m| m.rgba.is_some()),
            "no material was painted"
        );
    }
}
