//! Tests for the Frostbite mesh preview, on a mesh built by hand.

use rustydemon_frostbite::fixture::{
    mesh_resource, texture_resource, MeshFixture, MESH_CHUNK, SQUARE_INDICES, TEXTURE_CHUNK,
};
use rustydemon_frostbite::MaterialWear;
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
/// in these textures and colours.  The siblings can supply two 4 x 4
/// textures, both pure red: `props/square_d` and `props/square_t`.
fn wearing(textures: &[(&str, &str)], vectors: &[(&str, [f32; 4])]) -> Look {
    let mut materials = vec![MaterialWear::default(); 4];
    materials[3] = MaterialWear {
        textures: textures
            .iter()
            .map(|(slot, name)| ((*slot).to_owned(), (*name).to_owned()))
            .collect(),
        vectors: vectors.iter().map(|(n, v)| ((*n).to_owned(), *v)).collect(),
    };
    Look::Found(materials)
}

fn dressed() -> Look {
    wearing(
        &[("Normal", "props/square_n"), ("Diffuse", "props/square_d")],
        &[],
    )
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
        } else if path == "props/square_d.Texture" || path == "props/square_t.Texture" {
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

/// The game's up is Y and the viewport's is Z, and a figure faces the
/// game's +Z where the viewport looks along +Y: two turns, not a mirror.
#[test]
fn the_model_stands_up_and_faces_the_viewer() {
    let out = build(&mesh_resource(false, false), true);
    let mesh = out.mesh3d.unwrap();
    // The square's far corner is one across and one up; turned about, the
    // across is to the other side.
    assert_eq!(mesh.positions[2], [-1.0, 0.0, 1.0]);
    assert_eq!(mesh.bbox_min, [-1.0, 0.0, 0.0]);
    assert_eq!(mesh.bbox_max, [0.0, 0.0, 1.0]);
}

/// Something in front of the figure in the game is towards the viewer.
#[test]
fn the_games_front_is_towards_the_viewer() {
    assert_eq!(stand_up([0.0, 0.0, 1.0]), [0.0, 1.0, 0.0]);
    assert_eq!(stand_up([0.0, 1.0, 0.0]), [0.0, 0.0, 1.0]);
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
    let look = || wearing(&[("Diffuse", "props/gone_d")], &[]);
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

const BLACK: [f32; 4] = [0.0, 0.0, 0.0, 0.0];
const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 0.0];

fn painted(look: impl Fn() -> Look) -> (Vec<u8>, super::Blend) {
    let out = build_with(&mesh_resource(false, false), true, look);
    let mesh = out.mesh3d.expect("a mesh to draw");
    let pixel = mesh.materials[0].rgba.as_ref().expect("pixels")[..4].to_vec();
    (pixel, mesh.batches[0].blend)
}

/// The mask texture is pure red, so the whole outfit takes the first
/// tint colour: red cloth tinted black is black.
#[test]
fn an_outfit_is_tinted_through_its_mask() {
    let look = || {
        wearing(
            &[("Diffuse", "props/square_d"), ("Tint", "props/square_t")],
            &[
                ("TintColor1", BLACK),
                ("TintColor2", WHITE),
                ("TintColor3", WHITE),
            ],
        )
    };
    assert_eq!(painted(look), (vec![0, 0, 0, 255], super::Blend::Opaque));
}

#[test]
fn an_outfit_without_tint_colours_keeps_its_paint() {
    let look = || {
        wearing(
            &[("Diffuse", "props/square_d"), ("Tint", "props/square_t")],
            &[],
        )
    };
    assert_eq!(painted(look).0, [255, 0, 0, 255]);
}

#[test]
fn hair_is_coloured_by_its_parameter_and_cut_out_by_its_alpha() {
    let look = || {
        wearing(
            &[("HairCardDiffuse", "props/square_d")],
            &[("hairColor", WHITE)],
        )
    };
    assert_eq!(
        painted(look),
        (vec![255, 255, 255, 255], super::Blend::AlphaKey)
    );
}

#[test]
fn lashes_are_one_colour_blended_by_their_shape() {
    let look = || {
        wearing(
            &[("EyeLashDiffuse", "props/square_d")],
            &[("LashColor", BLACK)],
        )
    };
    let (pixel, blend) = painted(look);
    assert_eq!(&pixel[..3], &[0, 0, 0]);
    assert_eq!(blend, super::Blend::Alpha);
}

#[test]
fn the_panel_says_how_each_section_was_coloured() {
    let look = || {
        wearing(
            &[("Diffuse", "props/square_d"), ("Tint", "props/square_t")],
            &[("TintColor1", BLACK)],
        )
    };
    let text = build_with(&mesh_resource(false, false), true, look)
        .text
        .unwrap();
    assert!(text.contains("props/square_d, tinted"), "{text}");
}

/// An eye's material names no textures, only colours; every head uses
/// the same eye textures, which this made-up game does not hold.
#[test]
fn an_eye_reaches_for_the_shared_eye_textures() {
    let look = || wearing(&[], &[("TintMid", WHITE)]);
    let out = build_with(&mesh_resource(false, false), true, look);
    let text = out.text.unwrap();
    assert!(text.contains("baseheads/textures/eye/uh_eye_d"), "{text}");
    assert!(text.contains("could not be read"), "{text}");
    assert_eq!(out.mesh3d.unwrap().batches[0].material_id, u32::MAX);
}

/// A level's inline range is read from the file: one that runs past the
/// resource is an error to report, never a panic.
#[test]
fn inline_data_past_the_end_of_the_resource_is_refused() {
    let res = [0u8; 16];
    assert_eq!(inline_bytes(&res, &(4..8)).map(|b| b.len()), Ok(4));
    assert!(inline_bytes(&res, &(8..64)).is_err());
    assert!(inline_bytes(&res, &(64..128)).is_err());
    assert!(inline_bytes(&res, &(usize::MAX - 1..usize::MAX)).is_err());
}
