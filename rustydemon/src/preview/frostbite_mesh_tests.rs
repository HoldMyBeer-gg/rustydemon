//! Tests for the Frostbite mesh preview, on a mesh built by hand.

use rustydemon_frostbite::fixture::{
    mesh_resource, texture_resource, MeshFixture, MESH_CHUNK, SQUARE_INDICES, TEXTURE_CHUNK,
};
use rustydemon_lib::root::frostbite::{chunk_path, META_SUFFIX};

use super::frostbite_mesh::*;
use super::{PreviewPlugin, SiblingFetcher};

const NAME: &str = "props/square_mesh.MeshSet";

/// A colour block where every pixel is pure red.
const RED: [u8; 8] = [0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0];

/// Preview the fixture, answering for its chunk and meta when `siblings`.
fn build(f: &MeshFixture, siblings: bool) -> super::PreviewOutput {
    build_with(f, siblings, || Look::Unavailable)
}

/// The fixture's one named section uses material 3.  Dress that material
/// in `props/square_d`, a 4 x 4 red texture the siblings can supply.
fn dressed() -> Look {
    let mut materials = vec![Vec::new(); 4];
    materials[3] = vec![
        ("Normal".to_owned(), "props/square_n".to_owned()),
        ("Diffuse".to_owned(), "props/square_d".to_owned()),
    ];
    Look::Found(materials)
}

fn build_with(f: &MeshFixture, siblings: bool, look: impl Fn() -> Look) -> super::PreviewOutput {
    let chunk = chunk_path(&MESH_CHUNK);
    let meta = format!("{NAME}{META_SUFFIX}");
    let texture_chunk = chunk_path(&TEXTURE_CHUNK);
    let by_name = |path: &str| {
        if !siblings {
            None
        } else if path == chunk {
            Some(f.data.clone())
        } else if path == meta {
            Some(f.meta.clone())
        } else if path == "props/square_d.Texture" {
            Some(texture_resource(0x00, 4, 4, 1, &[8]))
        } else if path == texture_chunk {
            Some(RED.to_vec())
        } else {
            None
        }
    };
    let asked = std::cell::RefCell::new(Vec::new());
    let frostbite_look = |mesh: &str| {
        asked.borrow_mut().push(mesh.to_owned());
        look()
    };
    let none = |_: u32| None;
    let no_info = |_: &str| None;
    let no_skins = || None;
    let no_repo = || None;
    let siblings = SiblingFetcher {
        by_name: &by_name,
        by_fdid: &none,
        texture_info: &no_info,
        monster_skins: &no_skins,
        character: &|| Ok(None),
        messiah_repo: &no_repo,
        frostbite_look: &frostbite_look,
    };
    let out = FrostbiteMeshPreview.build(NAME, &f.res, &egui::Context::default(), &siblings);
    // Asked by the mesh's asset name, once, and only for a mesh that draws.
    let expected: &[&str] = if out.mesh3d.is_some() {
        &["props/square_mesh"]
    } else {
        &[]
    };
    assert_eq!(*asked.borrow(), expected);
    out
}

#[test]
fn a_mesh_resource_is_claimed_by_its_listed_extension() {
    let f = mesh_resource(false, false);
    assert!(FrostbiteMeshPreview.can_preview(NAME, &f.res));
    assert!(!FrostbiteMeshPreview.can_preview("props/square_d.Texture", &f.res));
    assert!(!FrostbiteMeshPreview.can_preview("props/square.meshset", &f.res));
}

#[test]
fn the_named_sections_reach_the_viewport() {
    let out = build(&mesh_resource(false, false), true);
    let mesh = out.mesh3d.expect("a mesh to draw");
    assert_eq!(mesh.positions.len(), 4, "the unnamed copy is left out");
    assert_eq!(mesh.indices, SQUARE_INDICES);
    assert_eq!(mesh.uvs[1], [1.0, 1.0]);
    assert_eq!(mesh.batches.len(), 1);
    assert_eq!(
        (mesh.batches[0].start_index, mesh.batches[0].index_count),
        (0, 6)
    );
    let text = out.text.unwrap();
    assert!(text.contains("square_mesh"), "{text}");
    assert!(text.contains("Body"), "{text}");
    let labels: Vec<_> = out.extra_exports.iter().map(|e| e.label).collect();
    assert_eq!(labels, ["Export As OBJ"]);
}

/// The game's up is Y and the viewport's is Z; a turn, not a mirror.
#[test]
fn the_model_stands_up_in_the_viewport() {
    let out = build(&mesh_resource(false, false), true);
    let mesh = out.mesh3d.unwrap();
    // The square's far corner is one across and one up.
    assert_eq!(mesh.positions[2], [1.0, 0.0, 1.0]);
    assert_eq!(mesh.bbox_min, [0.0, 0.0, 0.0]);
    assert_eq!(mesh.bbox_max, [1.0, 0.0, 1.0]);
}

#[test]
fn data_kept_inline_is_found_through_the_resources_meta() {
    let out = build(&mesh_resource(true, false), true);
    assert_eq!(out.mesh3d.expect("a mesh to draw").positions.len(), 4);
}

#[test]
fn a_missing_chunk_is_said_in_the_panel() {
    let out = build(&mesh_resource(false, false), false);
    assert!(out.mesh3d.is_none());
    let text = out.text.unwrap();
    assert!(text.contains("3e3e3e3e"), "{text}");
    assert!(
        text.contains("Body"),
        "the description is still shown: {text}"
    );
}

#[test]
fn bytes_that_are_not_a_mesh_are_said_in_the_panel() {
    let mut f = mesh_resource(false, false);
    f.res.truncate(50);
    let out = build(&f, true);
    assert!(out.mesh3d.is_none());
    assert!(out.text.unwrap().contains("Could not read it"));
}

#[test]
fn a_dressed_section_is_painted_with_its_colour_texture() {
    let out = build_with(&mesh_resource(false, false), true, dressed);
    let mesh = out.mesh3d.expect("a mesh to draw");
    assert_eq!(mesh.materials.len(), 1);
    assert_eq!(mesh.batches[0].material_id, 0);
    let m = &mesh.materials[0];
    assert_eq!((m.width, m.height), (4, 4));
    assert_eq!(&m.rgba.as_ref().expect("pixels")[..4], &[255, 0, 0, 255]);
    let text = out.text.unwrap();
    assert!(text.contains("props/square_d"), "{text}");
    let labels: Vec<_> = out.extra_exports.iter().map(|e| e.label).collect();
    assert_eq!(labels, ["Export As OBJ", "Export As OBJ + MTL"]);
}

#[test]
fn an_undressed_mesh_is_drawn_plain() {
    for look in [|| Look::Unavailable, || Look::NoneFound] {
        let out = build_with(&mesh_resource(false, false), true, look);
        let mesh = out.mesh3d.expect("a mesh to draw");
        assert!(mesh.materials.is_empty());
        assert_eq!(mesh.batches[0].material_id, u32::MAX);
    }
}

#[test]
fn a_mesh_looked_at_before_the_index_is_ready_says_so() {
    let out = build_with(&mesh_resource(false, false), true, || Look::Indexing);
    assert!(out.mesh3d.expect("a mesh to draw").materials.is_empty());
    let text = out.text.unwrap();
    assert!(text.contains("still being indexed"), "{text}");
}

#[test]
fn a_texture_that_will_not_read_is_named_and_the_section_drawn_plain() {
    let look = || {
        let mut materials = vec![Vec::new(); 4];
        materials[3] = vec![("Diffuse".to_owned(), "props/gone_d".to_owned())];
        Look::Found(materials)
    };
    let out = build_with(&mesh_resource(false, false), true, look);
    let mesh = out.mesh3d.expect("a mesh to draw");
    assert_eq!(mesh.batches[0].material_id, u32::MAX);
    let text = out.text.unwrap();
    assert!(text.contains("props/gone_d"), "{text}");
    assert!(text.contains("could not be read"), "{text}");
}

#[test]
fn a_failed_lookup_is_said_in_the_panel() {
    let out = build_with(&mesh_resource(false, false), true, || {
        Look::Failed("the database is cut short".into())
    });
    assert!(out.mesh3d.is_some());
    assert!(out.text.unwrap().contains("the database is cut short"));
}
