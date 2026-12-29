use super::*;

const SKINNED: u16 = 0x012f;
const STATIC: u16 = 0x002f;
const COLLISION: u16 = 0x0001;

fn half_bytes(v: f32) -> [u8; 2] {
    // Enough of a half float for the values the tests use.
    let bits: u16 = match v {
        0.0 => 0x0000,
        0.25 => 0x3400,
        0.5 => 0x3800,
        0.75 => 0x3a00,
        1.0 => 0x3c00,
        _ => panic!("no half for {v}"),
    };
    bits.to_le_bytes()
}

/// One vertex in the layout `flags` asks for.
fn vertex(flags: u16, position: [f32; 3], uv: [f32; 2]) -> Vec<u8> {
    let mut out = Vec::new();
    for p in position {
        out.extend_from_slice(&p.to_le_bytes());
    }
    if flags & 0x100 != 0 {
        out.extend_from_slice(&[0xe3, 0x12, 0x0a, 0x00]);
        out.extend_from_slice(&[0x11, 0x13, 0x19, 0x11]);
    }
    if flags & 0x02 != 0 {
        out.extend_from_slice(&[0x7f, 0xff, 0x7f, 0xff]);
        out.extend_from_slice(&[0xff, 0x7f, 0x7f, 0x00]);
    }
    if flags & 0x10 != 0 {
        out.extend_from_slice(&[0xff, 0xff, 0xff, 0x00]);
    }
    if flags & 0x20 != 0 {
        out.extend_from_slice(&half_bytes(uv[0]));
        out.extend_from_slice(&half_bytes(uv[1]));
    }
    if flags & 0x40 != 0 {
        out.extend_from_slice(&[0; 4]);
    }
    if flags & 0x80 != 0 {
        out.extend_from_slice(&[0; 4]);
    }
    out
}

/// What goes into a made-up model, so a test can bend one thing.
#[derive(Clone)]
struct Made {
    flags: u16,
    vertex_size: Option<u32>,
    vertex_count: Option<u32>,
    index_count: Option<u32>,
    indices: Vec<u32>,
    /// How many vertices the mesh really has, the four of `POSITIONS`
    /// over and over.
    vertices: usize,
    pieces: Vec<(u32, u32, u32)>,
    piece_count: Option<u16>,
    materials: Vec<&'static str>,
    material_count: Option<u16>,
    mesh_count: Option<u16>,
    kind: u32,
}

impl Default for Made {
    fn default() -> Self {
        Made {
            flags: SKINNED,
            vertex_size: None,
            vertex_count: None,
            index_count: None,
            indices: vec![0, 1, 2, 2, 1, 3],
            vertices: POSITIONS.len(),
            pieces: vec![(0, 1, 0), (1, 1, 1)],
            piece_count: None,
            materials: vec!["default", "defaultMirror"],
            material_count: None,
            mesh_count: None,
            kind: 0,
        }
    }
}

const POSITIONS: [[f32; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [1.0, 0.0, 0.0],
    [0.0, 2.0, 0.0],
    [1.0, 2.0, -3.0],
];
const UVS: [[f32; 2]; 4] = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [0.25, 0.75]];

fn put(out: &mut [u8], at: usize, bytes: &[u8]) {
    out[at..at + bytes.len()].copy_from_slice(bytes);
}

/// A model of one mesh, laid out the way the game's files are: header,
/// mesh header, pieces, material name offsets, vertices, indices, then
/// the names, so the last bytes of the file are ones it needs.
fn build(m: &Made) -> Vec<u8> {
    let mut out = vec![0u8; 0x80];
    put(&mut out, 0, b"GAWB");
    put(&mut out, 4, &5u32.to_le_bytes());
    put(&mut out, 8, &3u32.to_le_bytes());
    put(&mut out, 0x14, &m.kind.to_le_bytes());
    put(&mut out, 0x18, &m.mesh_count.unwrap_or(1).to_le_bytes());
    let material_count = m.material_count.unwrap_or(m.materials.len() as u16);
    put(&mut out, 0x1a, &material_count.to_le_bytes());

    let mesh_at = out.len();
    out.resize(mesh_at + 0x40, 0);
    let pieces_at = out.len();
    for (first, count, material) in &m.pieces {
        out.extend_from_slice(&first.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&material.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&[0; 32]);
    }
    let material_table_at = out.len();
    out.resize(material_table_at + 8 * m.materials.len(), 0);
    let vertices_at = out.len();
    for (p, uv) in POSITIONS.iter().zip(UVS).cycle().take(m.vertices) {
        out.extend_from_slice(&vertex(m.flags, *p, uv));
    }
    let real_size = (out.len() - vertices_at) / m.vertices;
    let indices_at = out.len();
    // A mesh with more vertices than two bytes can number keeps four
    // bytes to an index.
    for i in &m.indices {
        if m.vertices > 0x1_0000 {
            out.extend_from_slice(&i.to_le_bytes());
        } else {
            out.extend_from_slice(&(*i as u16).to_le_bytes());
        }
    }
    let name_at = out.len();
    out.extend_from_slice(b"head_human_bfn_lana_a02\0");
    for (i, name) in m.materials.iter().enumerate() {
        let at = out.len() as u64;
        put(&mut out, material_table_at + 8 * i, &at.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.push(0);
    }

    put(&mut out, 0x58, &(mesh_at as u64).to_le_bytes());
    put(&mut out, 0x60, &(material_table_at as u64).to_le_bytes());

    put(&mut out, mesh_at, &(name_at as u64).to_le_bytes());
    let piece_count = m.piece_count.unwrap_or(m.pieces.len() as u16);
    put(&mut out, mesh_at + 0x0c, &piece_count.to_le_bytes());
    put(&mut out, mesh_at + 0x10, &m.flags.to_le_bytes());
    let size = m.vertex_size.unwrap_or(real_size as u32);
    put(&mut out, mesh_at + 0x14, &size.to_le_bytes());
    let count = m.vertex_count.unwrap_or(m.vertices as u32);
    put(&mut out, mesh_at + 0x18, &count.to_le_bytes());
    let index_count = m.index_count.unwrap_or(m.indices.len() as u32);
    put(&mut out, mesh_at + 0x1c, &index_count.to_le_bytes());
    put(
        &mut out,
        mesh_at + 0x20,
        &(vertices_at as u64).to_le_bytes(),
    );
    put(&mut out, mesh_at + 0x28, &(pieces_at as u64).to_le_bytes());
    put(&mut out, mesh_at + 0x30, &(indices_at as u64).to_le_bytes());
    out
}

fn model() -> Vec<u8> {
    build(&Made::default())
}

/// Where the one mesh's header is in a built model.
const MESH_AT: usize = 0x80;

// ── What a model holds ──────────────────────────────────────────────────────

#[test]
fn a_model_gives_its_mesh_materials_and_pieces() {
    let m = parse(&model()).expect("a model");
    assert_eq!(m.version, (5, 3));
    assert_eq!(m.kind, Kind::Geometry);
    assert_eq!(m.materials, ["default", "defaultMirror"]);
    assert_eq!(m.meshes.len(), 1);
    let mesh = &m.meshes[0];
    assert_eq!(mesh.name, "head_human_bfn_lana_a02");
    assert_eq!(mesh.flags, SKINNED);
    assert_eq!(mesh.positions, POSITIONS);
    assert_eq!(mesh.uvs, UVS);
    assert_eq!(mesh.indices, [0, 1, 2, 2, 1, 3]);
    assert_eq!(
        mesh.pieces,
        [
            Piece {
                first_face: 0,
                face_count: 1,
                material: 0
            },
            Piece {
                first_face: 1,
                face_count: 1,
                material: 1
            },
        ]
    );
}

#[test]
fn a_skinned_vertex_carries_its_weights_and_joints() {
    let m = parse(&model()).expect("a model");
    let mesh = &m.meshes[0];
    assert_eq!(mesh.weights, [[0xe3, 0x12, 0x0a, 0x00]; 4]);
    assert_eq!(mesh.joints, [[0x11, 0x13, 0x19, 0x11]; 4]);
}

/// A normal is four bytes, each axis from -1 at 0 to +1 at 255.
#[test]
fn a_normal_is_unpacked_from_bytes() {
    let m = parse(&model()).expect("a model");
    let n = m.meshes[0].normals[0];
    assert!(n[0].abs() < 0.01, "{n:?}");
    assert!((n[1] - 1.0).abs() < 0.01, "{n:?}");
    assert!(n[2].abs() < 0.01, "{n:?}");
}

/// Texture coordinates are half floats.
#[test]
fn a_half_float_widens_to_the_same_number() {
    assert_eq!(half(0x0000), 0.0);
    assert_eq!(half(0x3c00), 1.0);
    assert_eq!(half(0xc000), -2.0);
    assert_eq!(half(0x3800), 0.5);
    assert!((half(0x3555) - 0.333_25).abs() < 1e-4);
    assert_eq!(half(0x0001), 1.0 / 16_777_216.0, "the smallest there is");
    assert_eq!(half(0x03ff), 1023.0 / 16_777_216.0);
    assert_eq!(
        half(0x0400),
        1.0 / 16_384.0,
        "the smallest with an exponent"
    );
    assert_eq!(half(0x7bff), 65_504.0, "the largest");
    assert!(half(0x8000) == 0.0 && half(0x8000).is_sign_negative());
    assert_eq!(half(0x7c00), f32::INFINITY);
    assert_eq!(half(0xfc00), f32::NEG_INFINITY);
    assert!(half(0x7e00).is_nan());
}

/// The flags say which fields a vertex has, and so how long it is.  These
/// are every layout found in a survey of the game's files.
#[test]
fn the_flags_give_the_size_of_a_vertex() {
    for (flags, size) in [
        (0x0001, 12),
        (0x002f, 24),
        (0x012f, 32),
        (0x003f, 28),
        (0x00ef, 32),
        (0x013f, 36),
        (0x00ff, 36),
    ] {
        assert_eq!(vertex_size(flags), Some(size), "{flags:#06x}");
    }
    assert_eq!(vertex_size(0), None, "a vertex has a position");
    assert_eq!(vertex_size(0x0002), None, "a vertex has a position");
}

#[test]
fn every_layout_gives_positions_and_the_fields_it_has() {
    for flags in [STATIC, 0x003f, 0x00ef, 0x013f, 0x00ff] {
        let m = parse(&build(&Made {
            flags,
            ..Made::default()
        }))
        .unwrap_or_else(|e| panic!("{flags:#06x}: {e}"));
        let mesh = &m.meshes[0];
        assert_eq!(mesh.positions, POSITIONS, "{flags:#06x}");
        assert_eq!(mesh.uvs, UVS, "{flags:#06x}");
        assert_eq!(mesh.normals.len(), 4, "{flags:#06x}");
        assert_eq!(mesh.weights.len(), if flags & 0x100 != 0 { 4 } else { 0 });
    }
}

/// A collision mesh is positions and nothing else.
#[test]
fn a_mesh_of_positions_alone_has_no_other_fields() {
    let m = parse(&build(&Made {
        flags: COLLISION,
        ..Made::default()
    }))
    .expect("a model");
    let mesh = &m.meshes[0];
    assert_eq!(mesh.positions, POSITIONS);
    assert!(mesh.uvs.is_empty() && mesh.normals.is_empty() && mesh.weights.is_empty());
}

#[test]
fn the_kind_of_file_is_told() {
    for (kind, want) in [
        (0, Kind::Geometry),
        (1, Kind::GeometryWithCollision),
        (2, Kind::Skeleton),
        (9, Kind::Other(9)),
    ] {
        let m = parse(&build(&Made {
            kind,
            ..Made::default()
        }))
        .expect("a model");
        assert_eq!(m.kind, want);
    }
}

#[test]
fn a_file_with_no_meshes_is_a_model_with_none() {
    let m = parse(&build(&Made {
        mesh_count: Some(0),
        kind: 2,
        ..Made::default()
    }))
    .expect("a skeleton");
    assert!(m.meshes.is_empty());
}

// ── Hostile files ───────────────────────────────────────────────────────────

#[test]
fn an_empty_file_or_another_kind_of_file_is_refused() {
    assert_eq!(parse(&[]), Err(GawbError::NotAModel));
    assert_eq!(parse(b"GAW"), Err(GawbError::NotAModel));
    let mut other = model();
    other[..4].copy_from_slice(b"MYP\0");
    assert_eq!(parse(&other), Err(GawbError::NotAModel));
}

/// Cut anywhere, a model is an error and never a panic.
#[test]
fn a_model_cut_short_anywhere_is_refused() {
    let whole = model();
    for len in 0..whole.len() {
        assert!(parse(&whole[..len]).is_err(), "{len} of {}", whole.len());
    }
}

#[test]
fn counts_the_file_cannot_hold_are_refused() {
    for made in [
        Made {
            vertex_count: Some(u32::MAX),
            ..Made::default()
        },
        Made {
            index_count: Some(u32::MAX),
            ..Made::default()
        },
        Made {
            index_count: Some(0x8000_0000),
            ..Made::default()
        },
        Made {
            piece_count: Some(u16::MAX),
            ..Made::default()
        },
        Made {
            material_count: Some(u16::MAX),
            ..Made::default()
        },
        Made {
            mesh_count: Some(u16::MAX),
            ..Made::default()
        },
    ] {
        assert!(parse(&build(&made)).is_err());
    }
}

/// A vertex size that disagrees with the flags would have every field
/// read from the wrong place.
#[test]
fn a_vertex_size_that_is_not_what_the_flags_say_is_refused() {
    for size in [0, 1, 11, 24, 33, u32::MAX] {
        let made = Made {
            vertex_size: Some(size),
            ..Made::default()
        };
        assert!(parse(&build(&made)).is_err(), "{size}");
    }
}

#[test]
fn offsets_outside_the_file_are_refused() {
    // The header's mesh and material tables, then the mesh's name,
    // vertices, pieces and indices.
    for at in [
        0x58,
        0x60,
        MESH_AT,
        MESH_AT + 0x20,
        MESH_AT + 0x28,
        MESH_AT + 0x30,
    ] {
        for offset in [
            0x10_0000u64,
            u64::MAX,
            u64::MAX - 7,
            1 << 32,
            i64::MAX as u64,
        ] {
            let mut bytes = model();
            put(&mut bytes, at, &offset.to_le_bytes());
            assert!(parse(&bytes).is_err(), "{at:#x} {offset:#x}");
        }
    }
}

#[test]
fn a_material_name_outside_the_file_is_refused() {
    let mut bytes = model();
    let table = u64::from_le_bytes(bytes[0x60..0x68].try_into().unwrap()) as usize;
    put(&mut bytes, table, &u64::MAX.to_le_bytes());
    assert!(parse(&bytes).is_err());
}

#[test]
fn a_name_with_no_end_is_refused() {
    let mut bytes = model();
    let last = bytes.len() - 1;
    assert_eq!(bytes[last], 0);
    bytes[last] = b'x';
    assert!(parse(&bytes).is_err());
}

#[test]
fn a_triangle_that_names_a_vertex_the_mesh_lacks_is_refused() {
    for bad in [4u32, 5, u32::from(u16::MAX)] {
        let made = Made {
            indices: vec![0, 1, 2, 2, 1, bad],
            ..Made::default()
        };
        assert!(parse(&build(&made)).is_err(), "{bad}");
    }
}

/// A mesh of bare positions with this many vertices and two triangles.
fn big(vertices: usize, last: u32) -> Made {
    Made {
        flags: 0x001,
        vertices,
        indices: vec![0, 1, 2, 2, 1, last],
        ..Made::default()
    }
}

fn indices_of(bytes: &[u8]) -> Vec<u32> {
    let m = parse(bytes).expect("a model");
    m.meshes[0].indices.clone()
}

/// Two bytes number 65,536 vertices.  The game's meshes with more keep
/// four bytes to an index: all 12 such meshes in a whole install do, and
/// none with fewer does.
#[test]
fn a_mesh_past_65536_vertices_has_four_byte_indices() {
    let bytes = build(&big(0x1_0001, 0x1_0000));
    assert_eq!(indices_of(&bytes), [0, 1, 2, 2, 1, 0x1_0000]);
    assert_eq!(
        parse(&bytes).expect("a model").meshes[0].positions.len(),
        0x1_0001
    );
}

#[test]
fn a_mesh_of_65536_vertices_has_two_byte_indices() {
    let bytes = build(&big(0x1_0000, 0xffff));
    assert_eq!(indices_of(&bytes), [0, 1, 2, 2, 1, 0xffff]);
}

#[test]
fn a_four_byte_index_past_the_vertices_is_refused() {
    for bad in [0x1_0001u32, 0x2_0000, u32::MAX] {
        assert!(parse(&build(&big(0x1_0001, bad))).is_err(), "{bad}");
    }
}

/// Four bytes to an index take twice the room: a count that fits as two
/// bytes each must not be read past the end of the file as four.
#[test]
fn four_byte_indices_that_run_past_the_file_are_refused() {
    // No materials, so the indices are the last thing the file needs.
    let made = Made {
        materials: Vec::new(),
        ..big(0x1_0001, 0x1_0000)
    };
    let whole = build(&made);
    // The names follow the indices; cut the file inside the last index.
    let mesh_name = b"head_human_bfn_lana_a02\0";
    let names_at = whole
        .windows(mesh_name.len())
        .position(|w| w == mesh_name)
        .expect("the name");
    for cut in [1, 2, 3, 4, 13] {
        let mut bytes = whole[..names_at - cut].to_vec();
        // Point the name at the magic so only the indices are short.
        put(&mut bytes, MESH_AT, &0u64.to_le_bytes());
        assert!(parse(&bytes).is_err(), "cut {cut}");
    }
}

#[test]
fn a_piece_that_runs_past_the_triangles_is_refused() {
    for piece in [
        (1, 2, 0),
        (2, 1, 0),
        (u32::MAX, 1, 0),
        (1, u32::MAX, 0),
        (0, 0x5555_5556, 0),
    ] {
        let made = Made {
            pieces: vec![(0, 1, 0), piece],
            ..Made::default()
        };
        assert!(parse(&build(&made)).is_err(), "{piece:?}");
    }
}

#[test]
fn indices_that_do_not_make_whole_triangles_are_refused() {
    let made = Made {
        indices: vec![0, 1, 2, 2, 1],
        pieces: vec![(0, 1, 0)],
        ..Made::default()
    };
    assert!(parse(&build(&made)).is_err());
}

// ── The game's own files ────────────────────────────────────────────────────

fn assets() -> Option<std::path::PathBuf> {
    std::env::var_os("SWTOR_ASSETS").map(Into::into)
}

/// With `SWTOR_ASSETS` set to an install's `Assets` folder.  Skipped
/// otherwise: the project ships no game files.
#[test]
#[ignore = "needs an install: set SWTOR_ASSETS"]
fn a_real_head_reads_as_surveyed() {
    let Some(dir) = assets() else { return };
    let mut archive =
        rustydemon_myp::MypArchive::open(dir.join("swtor_main_art_dynamic_head_1.tor"))
            .expect("the head archive");
    let entry = archive
        .find(rustydemon_myp::hash_path(
            "/resources/art/dynamic/head/model/head_human_bfn_lana_a02.gr2",
        ))
        .expect("listed");
    let m = parse(&archive.read(&entry).expect("unpacks")).expect("a model");
    assert_eq!(m.materials, ["default", "defaultMirror"]);
    let mesh = &m.meshes[0];
    assert_eq!(mesh.name, "head_human_bfn_lana_a02");
    assert_eq!(mesh.positions.len(), 2098);
    assert_eq!(mesh.indices.len(), 3022 * 3);
    assert_eq!(mesh.pieces.len(), 2);
    assert_eq!(
        (mesh.pieces[1].first_face, mesh.pieces[1].face_count),
        (2750, 272)
    );
    assert_eq!(mesh.uvs.len(), 2098);
    assert_eq!(mesh.weights.len(), 2098);
}

/// Every model in a spread of archives reads, or says why not.
#[test]
#[ignore = "needs an install: set SWTOR_ASSETS"]
fn the_models_of_several_archives_all_read() {
    let Some(dir) = assets() else { return };
    let mut read = 0;
    let mut refused = Vec::new();
    for name in [
        "swtor_main_art_dynamic_head_1.tor",
        "swtor_main_art_dynamic_chest_1.tor",
        "swtor_main_art_creature_a_1.tor",
        "swtor_main_art_area_all_arch_1.tor",
        "swtor_main_art_weapon_1.tor",
    ] {
        let Ok(mut archive) = rustydemon_myp::MypArchive::open(dir.join(name)) else {
            continue;
        };
        let entries: Vec<_> = archive
            .entries()
            .iter()
            .filter(|e| e.size < 4_000_000)
            .take(1500)
            .copied()
            .collect();
        for e in entries {
            let Ok(bytes) = archive.read(&e) else {
                continue;
            };
            if !bytes.starts_with(b"GAWB") {
                continue;
            }
            match parse(&bytes) {
                Ok(_) => read += 1,
                Err(err) => refused.push(format!("{name} {:#018x}: {err}", e.hash)),
            }
        }
    }
    assert!(read > 500, "only {read} models read");
    assert!(
        refused.is_empty(),
        "{} refused: {:#?}",
        refused.len(),
        &refused[..refused.len().min(10)]
    );
}
