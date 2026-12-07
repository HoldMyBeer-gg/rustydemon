use super::*;
use crate::fixture::{mesh_resource, MESH_CHUNK, SQUARE, SQUARE_INDICES, SQUARE_UVS};

#[test]
fn a_mesh_names_itself_and_its_levels_of_detail() {
    let f = mesh_resource(false, false);
    let m = MeshSet::parse(&f.res, &f.meta).unwrap();
    assert_eq!(m.name, "square_mesh");
    assert_eq!(m.full_name, "props/square_mesh");
    assert_eq!(m.kind, MeshKind::Rigid);
    assert_eq!(m.bbox_min, [0.0, 0.0, 0.0]);
    assert_eq!(m.bbox_max, [1.0, 1.0, 0.0]);
    assert_eq!(m.lods.len(), 1);
    let lod = &m.lods[0];
    assert_eq!(lod.name, "square_lod0");
    assert_eq!(lod.chunk, Some(MESH_CHUNK));
    assert!(lod.inline.is_none());
}

#[test]
fn sections_carry_their_name_material_and_layout() {
    let f = mesh_resource(false, false);
    let m = MeshSet::parse(&f.res, &f.meta).unwrap();
    let sections = &m.lods[0].sections;
    assert_eq!(sections.len(), 2);
    let s = &sections[0];
    assert_eq!(s.name, "Body");
    assert_eq!((s.material_id, s.triangles, s.vertex_count), (3, 2, 4));
    assert_eq!(s.stride, 16);
    assert_eq!(s.elements.len(), 2);
    assert_eq!(sections[1].name, "", "the depth-only copy has no name");
}

#[test]
fn positions_uvs_and_indices_read_from_the_chunk() {
    let f = mesh_resource(false, false);
    let m = MeshSet::parse(&f.res, &f.meta).unwrap();
    let lod = &m.lods[0];
    let s = &lod.sections[0];
    assert_eq!(s.positions(&f.data).unwrap(), SQUARE);
    assert_eq!(s.uvs(&f.data).unwrap().unwrap(), SQUARE_UVS);
    assert_eq!(lod.indices(s, &f.data).unwrap(), SQUARE_INDICES);
}

#[test]
fn thirty_two_bit_indices_read_too() {
    let f = mesh_resource(false, true);
    let m = MeshSet::parse(&f.res, &f.meta).unwrap();
    let lod = &m.lods[0];
    assert_eq!(
        lod.indices(&lod.sections[0], &f.data).unwrap(),
        SQUARE_INDICES
    );
}

#[test]
fn a_level_of_detail_without_a_chunk_keeps_its_data_after_the_resource() {
    let f = mesh_resource(true, false);
    let m = MeshSet::parse(&f.res, &f.meta).unwrap();
    let lod = &m.lods[0];
    assert_eq!(lod.chunk, None);
    let data = &f.res[lod.inline.clone().expect("inline data")];
    assert_eq!(data, &f.data[..]);
    assert_eq!(lod.sections[0].positions(data).unwrap(), SQUARE);
}

#[test]
fn data_too_short_for_the_vertices_is_an_error_not_a_panic() {
    let f = mesh_resource(false, false);
    let m = MeshSet::parse(&f.res, &f.meta).unwrap();
    let lod = &m.lods[0];
    assert!(lod.sections[0].positions(&f.data[..20]).is_err());
    assert!(lod.indices(&lod.sections[0], &f.data[..66]).is_err());
}

#[test]
fn a_truncated_resource_is_an_error_not_a_panic() {
    let f = mesh_resource(false, false);
    for len in [0, 40, 130, 200, 400] {
        assert!(MeshSet::parse(&f.res[..len], &f.meta).is_err(), "at {len}");
    }
}

#[test]
fn a_section_without_positions_says_so() {
    let mut f = mesh_resource(false, false);
    // Rename the position element's usage to something else.
    let at = f
        .res
        .windows(4)
        .position(|w| w == [0x01, 0x03, 0, 0])
        .unwrap();
    f.res[at] = 0x06;
    let m = MeshSet::parse(&f.res, &f.meta).unwrap();
    let err = m.lods[0].sections[0].positions(&f.data).unwrap_err();
    assert!(err.to_string().contains("position"), "{err}");
}

#[test]
fn sixteen_bit_floats_decode() {
    assert_eq!(half_to_f32(0x0000), 0.0);
    assert_eq!(half_to_f32(0x3C00), 1.0);
    assert_eq!(half_to_f32(0xC000), -2.0);
    assert_eq!(half_to_f32(0x3555), 0.333_251_95);
    assert_eq!(half_to_f32(0x0001), 5.960_464_5e-8, "subnormal");
    assert!(half_to_f32(0x7C00).is_infinite());
    assert!(half_to_f32(0x7E00).is_nan());
}
