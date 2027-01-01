//! Tests for the StarCraft II model reader, on files built here by hand.

use super::m3::*;

/// One chunk of a test file: tag, version, entry count, bytes.
type Chunk = (&'static str, u32, u32, Vec<u8>);

fn tag_bytes(tag: &str) -> [u8; 4] {
    let mut t: [u8; 4] = tag.as_bytes().try_into().unwrap();
    t.reverse();
    t
}

/// A reference: how many entries, and which chunk holds them.
fn rf(entries: u32, chunk: u32) -> Vec<u8> {
    let mut v = entries.to_le_bytes().to_vec();
    v.extend_from_slice(&chunk.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v
}

fn put(buf: &mut [u8], at: usize, bytes: &[u8]) {
    buf[at..at + bytes.len()].copy_from_slice(bytes);
}

/// Lay the chunks out after the header and write the index table last.
/// Chunk numbers in references count the header as chunk 0, so the first
/// chunk passed in is chunk 1 and must be the model.
fn file(chunks: &[Chunk]) -> Vec<u8> {
    let mut out = vec![0u8; 24];
    let mut index = vec![("MD34", 0u32, 1u32, 11u32)];
    for (tag, version, count, bytes) in chunks {
        index.push((tag, out.len() as u32, *count, *version));
        out.extend_from_slice(bytes);
        out.resize(out.len().next_multiple_of(16), 0xAA);
    }
    let index_offset = out.len() as u32;
    for (tag, offset, count, version) in &index {
        out.extend_from_slice(&tag_bytes(tag));
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&version.to_le_bytes());
    }
    put(&mut out, 0, &tag_bytes("MD34"));
    put(&mut out, 4, &index_offset.to_le_bytes());
    put(&mut out, 8, &(index.len() as u32).to_le_bytes());
    put(&mut out, 12, &rf(1, 1));
    out
}

fn chars(s: &str) -> Chunk {
    let mut b = s.as_bytes().to_vec();
    b.push(0);
    ("CHAR", 0, b.len() as u32, b)
}

fn u16s(tag: &'static str, v: &[u16]) -> Chunk {
    let b = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    (tag, 0, v.len() as u32, b)
}

/// A vertex in the plainest layout: position, four weights, four lookup
/// slots, normal, one uv, tangent.  32 bytes.
fn vertex(pos: [f32; 3], weights: [u8; 4], slots: [u8; 4], uv: [i16; 2]) -> Vec<u8> {
    let mut v = Vec::new();
    for c in pos {
        v.extend_from_slice(&c.to_le_bytes());
    }
    v.extend_from_slice(&weights);
    v.extend_from_slice(&slots);
    v.extend_from_slice(&[255, 127, 0, 0]); // normal (1, 0, -1) and sign
    for c in uv {
        v.extend_from_slice(&c.to_le_bytes());
    }
    v.extend_from_slice(&[0; 4]); // tangent
    v
}

const PLAIN: u32 = 0x0182_007D;

/// A region of the given version.
fn region(
    version: u32,
    first_vertex: u32,
    vertices: u32,
    first_index: u32,
    indices: u32,
) -> Vec<u8> {
    let size = match version {
        2 => 28,
        3 => 36,
        4 => 40,
        _ => 48,
    };
    let mut r = vec![0u8; size];
    let rest = if version == 2 {
        put(&mut r, 4, &(first_vertex as u16).to_le_bytes());
        put(&mut r, 6, &(vertices as u16).to_le_bytes());
        8
    } else {
        put(&mut r, 8, &first_vertex.to_le_bytes());
        put(&mut r, 12, &vertices.to_le_bytes());
        16
    };
    put(&mut r, rest, &first_index.to_le_bytes());
    put(&mut r, rest + 4, &indices.to_le_bytes());
    r
}

/// Where a region keeps the first slot of its part of the bone lookup.
fn set_first_lookup(region: &mut [u8], version: u32, first: u16) {
    let at = if version == 2 { 18 } else { 26 };
    put(region, at, &first.to_le_bytes());
}

fn batch(region: u16, material_ref: u16) -> Vec<u8> {
    let mut b = vec![0u8; 14];
    put(&mut b, 4, &region.to_le_bytes());
    put(&mut b, 10, &material_ref.to_le_bytes());
    b
}

fn bone(name_chunk: u32, name_len: u32, parent: i16, at: [f32; 3]) -> Vec<u8> {
    let mut b = vec![0u8; 160];
    put(&mut b, 4, &rf(name_len, name_chunk));
    put(&mut b, 20, &parent.to_le_bytes());
    for (k, c) in at.iter().enumerate() {
        put(&mut b, 32 + 4 * k, &c.to_le_bytes());
    }
    put(&mut b, 68 + 12, &1f32.to_le_bytes()); // rotation w
    for k in 0..3 {
        put(&mut b, 112 + 4 * k, &1f32.to_le_bytes()); // scale
    }
    b
}

/// A model of two regions: a triangle of vertices 0 to 2, then a triangle
/// of vertices 3 to 5 whose indices start again at 0.
fn two_regions(region_version: u32) -> Vec<u8> {
    file(&two_region_chunks(region_version))
}

/// The chunks of [`two_regions`]; the model is the first of them and the
/// bones are the twelfth.
fn two_region_chunks(region_version: u32) -> Vec<Chunk> {
    let mut vertices = Vec::new();
    for i in 0..6u8 {
        vertices.extend(vertex(
            [f32::from(i), 2.0, 3.0],
            [255, 0, 0, 0],
            [0, 0, 0, 0],
            [1024, 512],
        ));
    }
    let mut regions = region(region_version, 0, 3, 0, 3);
    let mut second = region(region_version, 3, 3, 3, 3);
    set_first_lookup(&mut second, region_version, 1);
    regions.extend(second);
    let mut batches = batch(0, 0);
    batches.extend(batch(1, 0));

    let mut modl = vec![0u8; 784];
    put(&mut modl, 0, &rf(5, 2));
    put(&mut modl, 80, &rf(2, 12));
    put(&mut modl, 96, &PLAIN.to_le_bytes());
    put(&mut modl, 100, &rf(vertices.len() as u32, 3));
    put(&mut modl, 112, &rf(1, 4));
    put(&mut modl, 124, &rf(2, 15));

    let mut div = vec![0u8; 52];
    put(&mut div, 0, &rf(6, 5));
    put(&mut div, 12, &rf(2, 6));
    put(&mut div, 24, &rf(2, 7));

    let mut matm = 1u32.to_le_bytes().to_vec();
    matm.extend_from_slice(&0u32.to_le_bytes());

    let mut mat = vec![0u8; 268];
    put(&mut mat, 0, &rf(5, 9 + 1));
    put(&mut mat, 52, &rf(1, 11));

    let mut layer = vec![0u8; 356];
    put(&mut layer, 4, &rf(24, 12 + 2));

    let mut bones = bone(13, 5, -1, [0.0, 0.0, 1.0]);
    bones.extend(bone(13, 5, 0, [0.0, 2.0, 0.0]));

    vec![
        ("MODL", 23, 1, modl),                        // 1
        chars("Unit"),                                // 2
        ("U8__", 0, vertices.len() as u32, vertices), // 3
        ("DIV_", 2, 1, div),                          // 4
        u16s("U16_", &[0, 1, 2, 2, 1, 0]),            // 5
        ("REGN", region_version, 2, regions),         // 6
        ("BAT_", 1, 2, batches),                      // 7
        ("MATM", 0, 1, matm),                         // 8
        ("MAT_", 15, 1, mat),                         // 9
        chars("Skin"),                                // 10
        ("LAYR", 22, 1, layer),                       // 11
        ("BONE", 1, 2, bones),                        // 12
        chars("Root"),                                // 13
        chars("Assets\\Textures\\unit.dds"),          // 14
        u16s("U16_", &[0, 1]),                        // 15
    ]
}

#[test]
fn a_file_is_claimed_by_its_first_four_bytes() {
    assert!(claims("Unit.m3", &two_regions(3)));
    assert!(!claims("Unit.m3", b"MD20 and more bytes after that"));
    assert!(!claims("Unit.m3", b"43"));
}

#[test]
fn vertices_come_out_with_position_normal_and_uv() {
    let m = parse(&two_regions(3)).unwrap();
    assert_eq!(m.name, "Unit");
    assert_eq!(m.positions.len(), 6);
    assert_eq!(m.positions[4], [4.0, 2.0, 3.0]);
    // 1024 and 512 over 2048.
    assert_eq!(m.uvs[0], [0.5, 0.25]);
    let n = m.normals[0];
    assert!((n[0] - 1.0).abs() < 0.01 && n[1].abs() < 0.01 && (n[2] + 1.0).abs() < 0.01);
}

#[test]
fn triangle_indices_restart_in_every_region() {
    for version in [2, 3, 4, 5] {
        let m = parse(&two_regions(version)).unwrap();
        assert_eq!(m.indices, [0, 1, 2, 5, 4, 3], "region version {version}");
        assert_eq!(m.parts.len(), 2);
        assert_eq!((m.parts[1].first_index, m.parts[1].index_count), (3, 3));
    }
}

#[test]
fn a_part_names_its_colour_texture_through_the_material() {
    let m = parse(&two_regions(3)).unwrap();
    assert_eq!(m.materials.len(), 1);
    assert_eq!(m.materials[0].name, "Skin");
    assert_eq!(
        m.materials[0].diffuse.as_deref(),
        Some("Assets\\Textures\\unit.dds")
    );
    assert_eq!(m.parts[0].material, Some(0));
}

#[test]
fn bones_keep_their_parent_and_rest_pose() {
    let m = parse(&two_regions(3)).unwrap();
    assert_eq!(m.bones.len(), 2);
    assert_eq!(m.bones[0].name, "Root");
    assert_eq!(m.bones[0].parent, None);
    assert_eq!(m.bones[1].parent, Some(0));
    assert_eq!(m.bones[1].translation, [0.0, 2.0, 0.0]);
    assert_eq!(m.bones[0].rotation, [0.0, 0.0, 0.0, 1.0]);
    assert_eq!(m.bones[0].scale, [1.0, 1.0, 1.0]);
}

#[test]
fn a_vertex_is_tied_to_bones_through_its_regions_part_of_the_lookup() {
    let m = parse(&two_regions(3)).unwrap();
    // Slot 0 in the first region is bone 0; in the second region the
    // lookup starts one entry later, so slot 0 is bone 1.
    assert_eq!(m.skin[0][0], (0, 1.0));
    assert_eq!(m.skin[3][0], (1, 1.0));
    assert_eq!(m.skin[3][1].1, 0.0);
}

#[test]
fn a_colour_and_a_second_uv_widen_the_vertex() {
    // Colour adds 4 bytes after the normal, each further uv 4 more.
    let mut wide = Vec::new();
    for i in 0..6u8 {
        let v = vertex([f32::from(i), 0.0, 0.0], [255, 0, 0, 0], [0; 4], [2048, 0]);
        wide.extend_from_slice(&v[..24]);
        wide.extend_from_slice(&[9; 4]); // colour
        wide.extend_from_slice(&v[24..28]); // first uv
        wide.extend_from_slice(&[7; 4]); // second uv
        wide.extend_from_slice(&v[28..]);
    }
    let flags: u32 = PLAIN | 0x200 | 0x40000;
    let mut modl = vec![0u8; 784];
    put(&mut modl, 96, &flags.to_le_bytes());
    put(&mut modl, 100, &rf(wide.len() as u32, 3));
    put(&mut modl, 112, &rf(1, 4));
    let mut div = vec![0u8; 52];
    put(&mut div, 0, &rf(3, 5));
    put(&mut div, 12, &rf(1, 6));
    put(&mut div, 24, &rf(1, 7));
    let data = file(&[
        ("MODL", 23, 1, modl),
        chars("Unit"),
        ("U8__", 0, wide.len() as u32, wide),
        ("DIV_", 2, 1, div),
        u16s("U16_", &[0, 1, 2]),
        ("REGN", 3, 1, region(3, 0, 6, 0, 3)),
        ("BAT_", 1, 1, batch(0, 0)),
    ]);
    let m = parse(&data).unwrap();
    assert_eq!(m.positions.len(), 6);
    assert_eq!(m.positions[5], [5.0, 0.0, 0.0]);
    assert_eq!(m.uvs[5], [1.0, 0.0]);
    assert!(m.materials.is_empty());
    assert_eq!(m.parts[0].material, None);
}

#[test]
fn counts_that_point_past_the_file_are_errors() {
    let good = two_regions(3);
    // The index table offset.
    let mut bad = good.clone();
    put(&mut bad, 4, &0x7FFF_FFF0u32.to_le_bytes());
    assert!(parse(&bad).is_err());
    // The index table length.
    let mut bad = good.clone();
    put(&mut bad, 8, &0x00FF_FFFFu32.to_le_bytes());
    assert!(parse(&bad).is_err());
    // The vertex byte count in the model, at 24 + 100.
    let mut bad = good.clone();
    put(&mut bad, 24 + 100, &0x7FFF_FFFFu32.to_le_bytes());
    assert!(parse(&bad).is_err());
    // A cut file.
    assert!(parse(&good[..good.len() / 2]).is_err());
    assert!(parse(&[]).is_err());
}

#[test]
fn a_triangle_index_past_its_regions_vertices_is_an_error() {
    let mut data = two_regions(3);
    // The first u16 of the face chunk.  Find it by its six known values.
    let faces: Vec<u8> = [0u16, 1, 2, 2, 1, 0]
        .iter()
        .flat_map(|x| x.to_le_bytes())
        .collect();
    let at = data
        .windows(faces.len())
        .position(|w| w == faces.as_slice())
        .unwrap();
    put(&mut data, at, &500u16.to_le_bytes());
    assert!(parse(&data).is_err());
}

#[test]
fn the_viewer_mesh_has_one_batch_per_part_and_the_models_bounds() {
    let m = parse(&two_regions(3)).unwrap();
    let mesh = to_mesh(&m, &[None]);
    assert_eq!(mesh.positions.len(), 6);
    assert_eq!(mesh.indices, m.indices);
    assert_eq!(mesh.batches.len(), 2);
    assert_eq!(
        (mesh.batches[1].start_index, mesh.batches[1].index_count),
        (3, 3)
    );
    // Without a decoded texture every batch falls back to flat colour.
    assert!(mesh.materials.is_empty());
    assert_eq!(mesh.batches[0].material_id, u32::MAX);
    assert_eq!(mesh.bbox_min, [0.0, 2.0, 3.0]);
    assert_eq!(mesh.bbox_max, [5.0, 2.0, 3.0]);
}

#[test]
fn the_summary_counts_the_model_and_lists_its_textures() {
    let text = summary(&parse(&two_regions(3)).unwrap());
    assert!(text.starts_with("StarCraft II model"), "{text}");
    for line in [
        "Vertices     6",
        "Triangles    2",
        "Parts        2",
        "Bones        2",
        "Skin: Assets\\Textures\\unit.dds",
    ] {
        assert!(text.contains(line), "missing {line:?} in:\n{text}");
    }
}

#[test]
fn the_rigged_export_gives_each_part_its_own_vertices_and_skin() {
    let m = parse(&two_regions(3)).unwrap();
    let g = to_gltf(&m, "Unit.m3");
    assert!(g.z_up);
    assert_eq!(g.name, "Unit");
    assert_eq!(g.bones.len(), 2);
    assert_eq!(g.bones[1].name, "Root");
    assert_eq!(g.bones[1].parent, Some(0));
    assert_eq!(g.bones[1].translation, [0.0, 2.0, 0.0]);

    assert_eq!(g.parts.len(), 2);
    // The second part drew vertices 5, 4, 3; it keeps only those three,
    // numbered from zero in the order they are first used.
    let second = &g.parts[1];
    assert_eq!(second.indices, [0, 1, 2]);
    assert_eq!(second.positions.len(), 3);
    assert_eq!(second.positions[0], [5.0, 2.0, 3.0]);
    assert_eq!(second.uvs[0], [0.5, 0.25]);
    assert_eq!(second.skin[0][0], (1, 1.0));
    assert_eq!(second.material.as_deref(), Some("Skin"));
    assert_eq!(second.name, "Unit_1");
}

#[test]
fn a_model_without_bones_exports_unskinned() {
    let mut m = parse(&two_regions(3)).unwrap();
    m.bones.clear();
    let g = to_gltf(&m, "Unit.m3");
    assert!(g.bones.is_empty());
    assert!(g.parts.iter().all(|p| p.skin.is_empty()));
}

#[test]
fn a_weight_on_a_bone_that_is_not_there_is_dropped() {
    let mut m = parse(&two_regions(3)).unwrap();
    m.skin[0][1] = (99, 0.5);
    let g = to_gltf(&m, "Unit.m3");
    assert_eq!(g.parts[0].skin[0][1], (0, 0.0));
}

#[test]
fn a_decoded_texture_becomes_the_material_its_parts_draw_with() {
    let m = parse(&two_regions(3)).unwrap();
    let texture = super::dds::Image {
        width: 1,
        height: 1,
        rgba: vec![1, 2, 3, 4],
        format: "DXT1",
    };
    let mesh = to_mesh(&m, &[Some(texture)]);
    assert_eq!(mesh.materials.len(), 1);
    assert_eq!(mesh.materials[0].rgba.as_deref(), Some(&[1u8, 2, 3, 4][..]));
    assert_eq!((mesh.materials[0].width, mesh.materials[0].height), (1, 1));
    assert_eq!(mesh.batches[0].material_id, 0);
    assert_eq!(mesh.batches[1].material_id, 0);
}

#[test]
fn a_texture_is_looked_for_beside_the_model_first_then_in_the_base_archives() {
    let found = texture_paths(
        "campaigns/void.sc2campaign/base.sc2assets/Assets/Units/Protoss/Zealot/Zealot.m3",
        "Assets\\Textures\\zealot_diffuse.dds",
    );
    assert_eq!(
        found[0],
        "campaigns/void.sc2campaign/base.sc2assets/Assets/Textures/zealot_diffuse.dds"
    );
    assert_eq!(
        found[1],
        "mods/liberty.sc2mod/base.sc2assets/Assets/Textures/zealot_diffuse.dds"
    );
    // The model's own archive is not tried twice.
    assert_eq!(
        found
            .iter()
            .filter(|p| p.starts_with("campaigns/void"))
            .count(),
        1
    );
    assert!(found.contains(
        &"mods/core.sc2mod/base.sc2assets/Assets/Textures/zealot_diffuse.dds".to_owned()
    ));
}

#[test]
fn a_model_known_only_by_its_file_name_still_gets_the_base_archives() {
    let found = texture_paths("Marine.m3", "Assets/Textures/marine_diffuse.dds");
    assert_eq!(
        found[0],
        "mods/liberty.sc2mod/base.sc2assets/Assets/Textures/marine_diffuse.dds"
    );
    assert!(found.len() > 3);
}

#[test]
fn the_rigged_export_carries_each_texture_under_its_material_name() {
    let m = parse(&two_regions(3)).unwrap();
    let mut g = to_gltf(&m, "Unit.m3");
    assert!(g.textures.is_empty());
    g.textures = export_textures(&m, &[Some(vec![9, 9, 9])]);
    assert_eq!(g.textures, [("Skin".to_owned(), vec![9, 9, 9])]);
    assert!(export_textures(&m, &[None]).is_empty());
}

fn u32s(v: &[u32]) -> Chunk {
    let b = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    ("U32_", 0, v.len() as u32, b)
}

fn f32s(tag: &'static str, width: usize, v: &[f32]) -> Chunk {
    let b = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    (tag, 0, (v.len() / width) as u32, b)
}

/// A block of keys: when they fall, where the sequence ends, the values.
fn key_block(frames: Vec<u8>, end: u32, keys: Vec<u8>) -> Vec<u8> {
    let mut b = vec![0u8; 32];
    put(&mut b, 0, &frames);
    put(&mut b, 16, &end.to_le_bytes());
    put(&mut b, 20, &keys);
    b
}

const MOVE_ID: u32 = 0xA1;
const TURN_ID: u32 = 0xB2;

/// [`two_regions`] with bind matrices and one sequence, "Walk", a second
/// long, that moves and turns the second bone.
fn animated() -> Vec<u8> {
    file(&file_chunks_animated())
}

/// The chunks of [`animated`].
fn file_chunks_animated() -> Vec<Chunk> {
    let mut chunks = two_region_chunks(3);
    let modl = &mut chunks[0].3;
    put(modl, 16, &rf(1, 16));
    put(modl, 28, &rf(1, 20));
    put(modl, 40, &rf(1, 18));
    let bones = &mut chunks[11].3;
    put(bones, 160 + 28, &MOVE_ID.to_le_bytes());
    put(bones, 160 + 64, &TURN_ID.to_le_bytes());

    let mut seq = vec![0u8; 96];
    put(&mut seq, 8, &rf(5, 17));
    put(&mut seq, 24, &1000u32.to_le_bytes());
    let mut group = rf(5, 17);
    group.extend(rf(1, 19));
    let mut stc = vec![0u8; 204];
    put(&mut stc, 0, &rf(5, 17));
    put(&mut stc, 20, &rf(3, 21));
    put(&mut stc, 32, &rf(3, 22));
    put(&mut stc, 72, &rf(1, 23));
    put(&mut stc, 84, &rf(1, 26));
    let frames = |v: &[i32]| -> Chunk {
        let b = v.iter().flat_map(|x| x.to_le_bytes()).collect();
        ("I32_", 0, v.len() as u32, b)
    };
    // Bone 0 sits at z = 1 in its bind pose; bone 1 two further along y.
    #[rustfmt::skip]
    let bind = [
        1.0, 0.0, 0.0, 0.0,  0.0, 1.0, 0.0, 0.0,  0.0, 0.0, 1.0, 0.0,  0.0, 0.0, -1.0, 1.0,
        1.0, 0.0, 0.0, 0.0,  0.0, 1.0, 0.0, 0.0,  0.0, 0.0, 1.0, 0.0,  0.0, -2.0, -1.0, 1.0,
    ];
    chunks.extend([
        ("SEQS", 1, 1, seq),   // 16
        chars("Walk"),         // 17
        ("STG_", 0, 1, group), // 18
        u32s(&[0]),            // 19
        ("STC_", 4, 1, stc),   // 20
        // The third id belongs to no bone.
        u32s(&[MOVE_ID, TURN_ID, 0x999]), // 21
        // Kind of key block in the high half, which block in the low.
        u32s(&[2 << 16, 3 << 16, 0]),                          // 22
        ("SD3V", 0, 1, key_block(rf(4, 24), 1000, rf(4, 25))), // 23
        frames(&[0, 0, 500, 2000]),                            // 24
        f32s(
            "VEC3",
            3,
            &[0.0, 0.0, 0.0, 9.0, 9.0, 9.0, 1.0, 0.0, 0.0, 4.0, 0.0, 0.0],
        ), // 25
        ("SD4Q", 0, 1, key_block(rf(2, 27), 1000, rf(2, 28))), // 26
        frames(&[0, 1000]),                                    // 27
        f32s("QUAT", 4, &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0]), // 28
        f32s("IREF", 16, &bind),                               // 29
    ]);
    chunks
}

#[test]
fn a_sequence_gathers_the_keys_of_the_bones_it_moves() {
    use super::gltf::Values;
    let m = parse(&animated()).unwrap();
    assert_eq!(m.sequences.len(), 1);
    let walk = &m.sequences[0];
    assert_eq!(walk.name, "Walk");
    assert_eq!(walk.length, 1.0);
    assert_eq!(walk.channels.len(), 2);

    // Two keys share the first instant, so the second is dropped; the key
    // past the end is cut back to the end, a third of the way along.
    let moved = &walk.channels[0];
    assert_eq!(moved.bone, 1);
    assert_eq!(moved.times, [0.0, 0.5, 1.0]);
    assert_eq!(
        moved.values,
        Values::Translation(vec![[0.0; 3], [1.0, 0.0, 0.0], [2.0, 0.0, 0.0]])
    );

    let turned = &walk.channels[1];
    assert_eq!(turned.bone, 1);
    assert_eq!(turned.times, [0.0, 1.0]);
    assert_eq!(
        turned.values,
        Values::Rotation(vec![[0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 1.0, 0.0]])
    );
}

#[test]
fn a_model_without_sequences_has_none() {
    let m = parse(&two_regions(3)).unwrap();
    assert!(m.sequences.is_empty());
    assert!(m.bind.is_empty());
}

#[test]
fn bind_matrices_are_read_one_per_bone() {
    let m = parse(&animated()).unwrap();
    assert_eq!(m.bind.len(), 2);
    // Stored a column at a time; kept as rows.
    assert_eq!(m.bind[1][1], [0.0, 1.0, 0.0, -2.0]);
    assert_eq!(m.bind[1][2], [0.0, 0.0, 1.0, -1.0]);
    assert_eq!(m.bind[1][3], [0.0, 0.0, 0.0, 1.0]);
}

#[test]
fn the_rigged_export_carries_the_sequences_and_the_bind_pose() {
    let m = parse(&animated()).unwrap();
    let g = to_gltf(&m, "Unit.m3");
    assert_eq!(g.animations.len(), 1);
    assert_eq!(g.animations[0].name, "Walk");
    assert_eq!(g.animations[0].channels, m.sequences[0].channels);
    assert_eq!(g.inverse_bind, m.bind);
}

#[test]
fn the_summary_lists_the_sequences() {
    let text = summary(&parse(&animated()).unwrap());
    assert!(text.contains("Animations   1"), "{text}");
    assert!(text.contains("  Walk (1.0 s)"), "{text}");
}

// ── Small files that ask for a great deal ───────────────────────────────

/// Parse, and say how long it took.
fn timed(data: &[u8]) -> (Result<Model, String>, std::time::Duration) {
    let began = std::time::Instant::now();
    let got = parse(data);
    (got, began.elapsed())
}

#[test]
fn many_batches_of_one_long_region_cannot_copy_its_faces_without_end() {
    // 50,000 batches each re-append a run of 60,000 face indices: 12 GB of
    // indices from a file under a megabyte.
    let mut chunks = two_region_chunks(3);
    let div = &mut chunks[3].3;
    put(div, 0, &rf(60_000, 5));
    put(div, 24, &rf(50_000, 7));
    chunks[4] = u16s("U16_", &[0; 60_000]);
    let mut regions = region(3, 0, 3, 0, 60_000);
    regions.extend(region(3, 3, 3, 3, 3));
    chunks[5].3 = regions;
    chunks[6] = ("BAT_", 1, 50_000, batch(0, 0).repeat(50_000));
    let (got, took) = timed(&file(&chunks));
    assert!(got.is_err(), "parsed in {took:?}");
    assert!(took.as_secs() < 5, "{took:?}");
}

#[test]
fn many_bones_sharing_one_long_name_do_not_each_copy_it() {
    // 5,000 bones whose name is one megabyte: 5 GB of names.
    let mut chunks = two_region_chunks(3);
    put(&mut chunks[0].3, 80, &rf(5_000, 12));
    let mut bones = Vec::new();
    for _ in 0..5_000 {
        bones.extend(bone(13, 1 << 20, -1, [0.0; 3]));
    }
    chunks[11] = ("BONE", 1, 5_000, bones);
    chunks[12] = chars(&"n".repeat(1 << 20));
    let (got, took) = timed(&file(&chunks));
    assert!(took.as_secs() < 5, "{took:?}");
    if let Ok(m) = got {
        assert!(m.bones.iter().all(|b| b.name.len() <= 1024));
    }
}

#[test]
fn sequences_whose_groups_repeat_one_collection_stop_soon() {
    // 2,000 sequences, each walking a group that names collection 0 two
    // thousand times: four million key reads.
    let mut chunks = file_chunks_animated();
    put(&mut chunks[0].3, 16, &rf(2_000, 16));
    put(&mut chunks[0].3, 40, &rf(2_000, 18));
    let seq = chunks[15].3.clone();
    chunks[15] = ("SEQS", 1, 2_000, seq.repeat(2_000));
    let mut group = rf(5, 17);
    group.extend(rf(2_000, 19));
    chunks[17] = ("STG_", 0, 2_000, group.repeat(2_000));
    chunks[18] = u32s(&[0; 2_000]);
    let (got, took) = timed(&file(&chunks));
    assert!(took.as_secs() < 5, "{took:?}");
    let _ = got;
}

/// [`two_region_chunks`] with two standard materials, the first textured
/// and the second not, and one layered material the second part is drawn
/// with.  `references` are the model's material references as kind and
/// number; the layered material's layers name entries of them.
fn layered_chunks(references: &[(u32, u32)], layers: &[u32], claimed: u32) -> Vec<Chunk> {
    let mut chunks = two_region_chunks(3);
    let mut matm = Vec::new();
    for (kind, number) in references {
        matm.extend_from_slice(&kind.to_le_bytes());
        matm.extend_from_slice(&number.to_le_bytes());
    }
    chunks[7] = ("MATM", 0, references.len() as u32, matm);
    // A second standard material with a name and no layer.
    let mut second = vec![0u8; 268];
    put(&mut second, 0, &rf(5, 9 + 1));
    chunks[8].2 = 2;
    chunks[8].3.extend(second);
    // The second part is drawn with the last reference.
    let mut batches = batch(0, 0);
    batches.extend(batch(1, references.len() as u16 - 1));
    chunks[6] = ("BAT_", 1, 2, batches);

    let mut composite = vec![0u8; 28];
    put(&mut composite, 0, &rf(5, 9 + 1));
    put(&mut composite, 16, &rf(claimed, 17));
    chunks.push(("CMP_", 2, 1, composite)); // 16
    let mut sections = Vec::new();
    for layer in layers {
        let mut section = vec![0u8; 24];
        put(&mut section, 0, &layer.to_le_bytes());
        sections.extend(section);
    }
    chunks.push(("CMS_", 0, layers.len() as u32, sections)); // 17
    chunks
}

fn layered(references: &[(u32, u32)], layers: &[u32]) -> Option<usize> {
    let chunks = layered_chunks(references, layers, layers.len() as u32);
    parse(&file(&chunks)).unwrap().parts[1].material
}

#[test]
fn a_part_with_a_layered_material_is_painted_with_its_first_textured_layer() {
    // References: the textured material, the plain one, the layered one.
    let references = [(1, 0), (1, 1), (3, 0)];
    assert_eq!(layered(&references, &[0]), Some(0));
    assert_eq!(layered(&references, &[0, 1]), Some(0));
    // An untextured layer on top is passed over for the one under it.
    assert_eq!(layered(&references, &[1, 0]), Some(0));
    // With no textured layer the first is still the part's material.
    assert_eq!(layered(&references, &[1]), Some(1));
    // The first part still has its plain material.
    let chunks = layered_chunks(&references, &[0], 1);
    assert_eq!(parse(&file(&chunks)).unwrap().parts[0].material, Some(0));
}

#[test]
fn a_layered_material_that_cannot_be_followed_leaves_its_part_unpainted() {
    let references = [(1, 0), (1, 1), (3, 0)];
    // No layers at all.
    assert_eq!(layered(&references, &[]), None);
    // A layer that is the layered material itself, or another of its kind.
    assert_eq!(layered(&references, &[2]), None);
    assert_eq!(layered(&[(1, 0), (3, 0), (3, 0)], &[1, 2]), None);
    // A layer past the references, and one of a material past the materials.
    assert_eq!(layered(&references, &[3]), None);
    assert_eq!(layered(&references, &[u32::MAX]), None);
    assert_eq!(layered(&[(1, 9), (1, 1), (3, 0)], &[0]), None);
    // A layer of a kind that is neither.
    assert_eq!(layered(&[(7, 0), (1, 1), (3, 0)], &[0]), None);
    // A layered material past the ones the file has.
    assert_eq!(layered(&[(1, 0), (1, 1), (3, 5)], &[0]), None);
    assert_eq!(layered(&[(1, 0), (1, 1), (3, u32::MAX)], &[0]), None);
    // A bad layer is passed over for a good one after it.
    assert_eq!(layered(&references, &[2, 9, 0]), Some(0));
}

#[test]
fn a_layered_material_claiming_more_layers_than_the_file_has_is_not_followed() {
    let references = [(1, 0), (1, 1), (3, 0)];
    for claimed in [2, 1_000, u32::MAX] {
        let chunks = layered_chunks(&references, &[0], claimed);
        let model = parse(&file(&chunks)).unwrap();
        assert_eq!(model.parts[1].material, None, "{claimed} layers claimed");
    }
    // A version of the layered material this does not know.
    let mut chunks = layered_chunks(&references, &[0], 1);
    chunks[15].1 = 99;
    assert_eq!(parse(&file(&chunks)).unwrap().parts[1].material, None);
    // Its layers cut short.
    let mut chunks = layered_chunks(&references, &[0], 1);
    chunks[16].3.truncate(10);
    let cut = file(&chunks);
    let _ = parse(&cut);
}
