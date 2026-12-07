//! Tests for the Frostbite mesh preview, on a mesh built by hand.

use rustydemon_frostbite::fixture::{mesh_resource, MeshFixture, MESH_CHUNK, SQUARE_INDICES};
use rustydemon_lib::root::frostbite::{chunk_path, META_SUFFIX};

use super::frostbite_mesh::*;
use super::{PreviewPlugin, SiblingFetcher};

const NAME: &str = "props/square_mesh.MeshSet";

/// Preview the fixture, answering for its chunk and meta when `siblings`.
fn build(f: &MeshFixture, siblings: bool) -> super::PreviewOutput {
    let chunk = chunk_path(&MESH_CHUNK);
    let meta = format!("{NAME}{META_SUFFIX}");
    let by_name = |path: &str| {
        if !siblings {
            None
        } else if path == chunk {
            Some(f.data.clone())
        } else if path == meta {
            Some(f.meta.clone())
        } else {
            None
        }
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
    };
    FrostbiteMeshPreview.build(NAME, &f.res, &egui::Context::default(), &siblings)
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
