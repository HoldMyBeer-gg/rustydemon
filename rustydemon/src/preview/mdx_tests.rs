//! Tests for the Warcraft III model viewer.

use super::dds::Image;
use super::mdx::*;
use super::{Blend, PreviewPlugin};
use rustydemon_mdx::{Filter, Geoset, Layer, Material, Model, Texture};

fn image(width: u32, height: u32, pixel: [u8; 4]) -> Image {
    Image {
        rgba: pixel.repeat((width * height) as usize),
        width,
        height,
        format: "test",
    }
}

fn layer(filter: Filter, texture: usize) -> Layer {
    Layer {
        filter,
        texture: Some(texture),
        orm: None,
        alpha: 1.0,
    }
}

#[test]
fn claims_by_magic() {
    assert!(MdxPreview.can_preview("footman.mdx", b"MDLXVERS"));
    assert!(MdxPreview.can_preview("", b"MDLXVERS"));
    assert!(!MdxPreview.can_preview("footman.mdx", b"MD20"));
}

#[test]
fn looks_for_a_texture_in_the_models_own_set_first() {
    let paths = texture_paths(
        "war3.w3mod/_hd.w3mod/_teen.w3mod/units/human/footman/footman.mdx",
        "Units/Human/Footman/Main_Diffuse.tif",
    );
    let t = "Units/Human/Footman/Main_Diffuse.dds";
    assert_eq!(paths[0], format!("war3.w3mod/_hd.w3mod/_teen.w3mod/{t}"));
    let at = |p: &str| paths.iter().position(|x| x == p);
    let hd = at(&format!("war3.w3mod/_hd.w3mod/{t}")).unwrap();
    let base = at(&format!("war3.w3mod/{t}")).unwrap();
    assert!(hd < base);
}

#[test]
fn reads_texture_names_with_backslashes_and_any_ending() {
    let paths = texture_paths("war3.w3mod/units/a.mdx", "Textures\\Footman.blp");
    assert_eq!(paths[0], "war3.w3mod/Textures/Footman.dds");
    assert!(paths.contains(&"war3.w3mod/Textures/Footman.blp".to_owned()));
}

#[test]
fn a_model_outside_the_archive_layout_still_finds_the_base_set() {
    let paths = texture_paths("footman.mdx", "Textures/Footman.blp");
    assert!(paths.contains(&"war3.w3mod/Textures/Footman.dds".to_owned()));
}

#[test]
fn the_team_colour_shows_where_the_skin_is_see_through() {
    let m = Material {
        layers: vec![layer(Filter::Opaque, 0), layer(Filter::Blend, 1)],
    };
    let team = image(1, 1, [255, 0, 0, 255]);
    let mut skin = image(2, 1, [0, 0, 200, 255]);
    skin.rgba[7] = 0;
    let textures = [Some(team), Some(skin)];
    let (out, blend) = flatten(&m, |i| textures.get(i)?.as_ref()).unwrap();
    assert_eq!((out.width, out.height), (2, 1));
    assert_eq!(out.rgba, [0, 0, 200, 255, 255, 0, 0, 255]);
    assert_eq!(blend, Blend::Opaque);
}

#[test]
fn a_reforged_skin_is_tinted_where_its_map_says() {
    let m = Material {
        layers: vec![Layer {
            orm: Some(1),
            ..layer(Filter::Transparent, 0)
        }],
    };
    let skin = image(2, 1, [200, 100, 50, 255]);
    let mut orm = image(2, 1, [0, 0, 0, 255]);
    orm.rgba[7] = 0;
    let textures = [Some(skin), Some(orm)];
    let (out, blend) = flatten(&m, |i| textures.get(i)?.as_ref()).unwrap();
    assert_eq!(out.rgba[..4], [200, 1, 1, 255]);
    assert_eq!(out.rgba[4..], [200, 100, 50, 255]);
    assert_eq!(blend, Blend::AlphaKey);
}

#[test]
fn a_glow_on_top_adds_to_the_picture() {
    let m = Material {
        layers: vec![layer(Filter::Opaque, 0), layer(Filter::Additive, 1)],
    };
    let textures = [
        Some(image(1, 1, [100, 100, 200, 255])),
        Some(image(1, 1, [100, 0, 100, 255])),
    ];
    let (out, _) = flatten(&m, |i| textures.get(i)?.as_ref()).unwrap();
    assert_eq!(out.rgba, [200, 100, 255, 255]);
}

#[test]
fn a_missing_texture_leaves_the_other_layers() {
    let m = Material {
        layers: vec![layer(Filter::Opaque, 9), layer(Filter::Blend, 0)],
    };
    let textures = [Some(image(1, 1, [1, 2, 3, 255]))];
    let (out, blend) = flatten(&m, |i| textures.get(i)?.as_ref()).unwrap();
    assert_eq!((out.rgba, blend), (vec![1, 2, 3, 255], Blend::Alpha));
    assert!(flatten(&Material { layers: vec![] }, |_| None).is_none());
}

#[test]
fn builds_one_batch_per_visible_part() {
    let part = |material, visible| Geoset {
        material,
        visible,
        positions: vec![[0.0; 3], [2.0, 0.0, 0.0], [0.0, 3.0, 0.0]],
        uvs: vec![[0.0; 2]; 3],
        indices: vec![0, 1, 2],
        ..Geoset::default()
    };
    let model = Model {
        geosets: vec![part(0, true), part(0, false), part(7, true)],
        materials: vec![Material {
            layers: vec![layer(Filter::Opaque, 0)],
        }],
        textures: vec![Texture {
            replaceable: 0,
            path: "a.blp".into(),
        }],
        ..Model::default()
    };
    let mesh = to_mesh(&model, |_| Some(image(1, 1, [9, 9, 9, 255])));
    assert_eq!(mesh.indices, [0, 1, 2, 3, 4, 5]);
    assert_eq!((mesh.bbox_min, mesh.bbox_max), ([0.0; 3], [2.0, 3.0, 0.0]));
    let ids: Vec<u32> = mesh.batches.iter().map(|b| b.material_id).collect();
    assert_eq!(ids, [0, u32::MAX]);
    assert_eq!(mesh.materials.len(), 1);
}

#[test]
fn a_material_faded_out_at_rest_is_shown_solid() {
    let m = Material {
        layers: vec![Layer {
            alpha: 0.0,
            ..layer(Filter::Opaque, 0)
        }],
    };
    let textures = [Some(image(1, 1, [1, 2, 3, 255]))];
    let (out, _) = flatten(&m, |i| textures.get(i)?.as_ref()).unwrap();
    assert_eq!(out.rgba, [1, 2, 3, 255]);
}

/// A small solid part and a wide glow under it.
fn glowing() -> crate::preview::Mesh3dCpu {
    let part = |material, size: f32| Geoset {
        material,
        visible: true,
        positions: vec![[0.0; 3], [size, 0.0, 0.0], [0.0, size, 0.0]],
        uvs: vec![[0.0; 2]; 3],
        indices: vec![0, 1, 2],
        ..Geoset::default()
    };
    let material = |filter| Material {
        layers: vec![layer(filter, 0)],
    };
    let model = Model {
        geosets: vec![part(0, 100.0), part(1, 1.0)],
        materials: vec![material(Filter::Additive), material(Filter::Opaque)],
        ..Model::default()
    };
    to_mesh(&model, |_| Some(image(1, 1, [9, 9, 9, 255])))
}

#[test]
fn a_glow_does_not_push_the_camera_back() {
    let mesh = glowing();
    assert_eq!((mesh.batches.len(), mesh.bbox_max), (2, [1.0, 1.0, 0.0]));
}

#[test]
fn exports_leave_out_glows() {
    let mesh = without_glows(&glowing());
    assert_eq!((mesh.batches.len(), mesh.materials.len()), (1, 1));
    assert_eq!(mesh.batches[0].material_id, 0);
    assert_eq!(mesh.positions[1], [1.0, 0.0, 0.0]);
    assert_eq!(mesh.indices, [0, 1, 2]);
}

/// Layers the quick way cannot take go pixel by pixel. Both must agree.
#[test]
fn the_team_colour_is_the_same_at_any_map_size() {
    let m = Material {
        layers: vec![Layer {
            orm: Some(1),
            ..layer(Filter::Opaque, 0)
        }],
    };
    for amount in [0, 1, 77, 128, 254, 255] {
        let skin = image(2, 2, [200, 100, 255, 90]);
        let tint = |orm: Image| {
            flatten(&m, |i| [Some(&skin), Some(&orm)][i])
                .unwrap()
                .0
                .rgba
        };
        let same = tint(image(2, 2, [0, 0, 0, amount]));
        let smaller = tint(image(1, 1, [0, 0, 0, amount]));
        assert_eq!(same, smaller, "amount {amount}");
    }
}
