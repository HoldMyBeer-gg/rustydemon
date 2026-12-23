//! Tests for the Frostbite texture preview, on a resource built by hand.

use rustydemon_frostbite::fixture::{texture_resource, TEXTURE_CHUNK};
use rustydemon_lib::root::frostbite::chunk_path;

use super::frostbite_tex::*;
use super::{PreviewPlugin, SiblingFetcher};

/// A colour block where every pixel is pure red.
const RED: [u8; 8] = [0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0];

fn build(name: &str, res: &[u8], chunk: Option<&[u8]>) -> super::PreviewOutput {
    let wanted = chunk_path(&TEXTURE_CHUNK);
    let by_name = |path: &str| (path == wanted).then(|| chunk.map(<[u8]>::to_vec))?;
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
        frostbite_look: &|_| crate::preview::frostbite_mesh::Look::Unavailable,
    };
    FrostbiteTexturePreview.build(name, res, &egui::Context::default(), &siblings)
}

#[test]
fn a_texture_resource_is_claimed_by_its_listed_extension() {
    let res = texture_resource(0x00, 4, 4, 1, &[8]);
    assert!(FrostbiteTexturePreview.can_preview("da3/props/staff_d.Texture", &res));
    assert!(!FrostbiteTexturePreview.can_preview("da3/props/staff.MeshSet", &res));
    assert!(!FrostbiteTexturePreview.can_preview("unit.texture", &res));
}

#[test]
fn the_pixels_come_from_the_chunk_the_resource_names() {
    let res = texture_resource(0x00, 4, 4, 1, &[8]);
    let out = build("da3/props/staff_d.Texture", &res, Some(&RED));
    let (rgba, w, h) = out.texture_pixels.expect("pixels");
    assert_eq!((w, h), (4, 4));
    assert_eq!(&rgba[..4], &[255, 0, 0, 255]);
    let text = out.text.unwrap();
    assert!(text.contains("4×4"), "{text}");
    assert!(text.contains("DXT1"), "{text}");
    let labels: Vec<_> = out.extra_exports.iter().map(|e| e.label).collect();
    assert_eq!(labels, ["Export As PNG", "Export As DDS"]);
}

#[test]
fn the_exports_carry_the_pixels_not_the_bare_resource() {
    let res = texture_resource(0x00, 4, 4, 1, &[8]);
    let out = build("da3/props/staff_d.Texture", &res, Some(&RED));
    let path = std::path::Path::new("out");
    let png = (out.extra_exports[0].build)(&res, path).unwrap();
    assert!(png.starts_with(b"\x89PNG"));
    let dds = (out.extra_exports[1].build)(&res, path).unwrap();
    assert!(dds.starts_with(b"DDS "));
    assert!(dds.ends_with(&RED));
}

#[test]
fn a_missing_chunk_is_said_in_the_panel() {
    let res = texture_resource(0x00, 4, 4, 1, &[8]);
    let out = build("da3/props/staff_d.Texture", &res, None);
    assert!(out.texture_pixels.is_none());
    let text = out.text.unwrap();
    assert!(text.contains("chunk"), "{text}");
    assert!(text.contains("c4c4c4c4"), "{text}");
}

#[test]
fn a_format_not_read_yet_is_said_in_the_panel() {
    let res = texture_resource(0x2A, 4, 4, 1, &[64]);
    let out = build("da3/props/staff_d.Texture", &res, Some(&[0; 64]));
    assert!(out.texture_pixels.is_none());
    assert!(out.text.unwrap().contains("0x2a"));
}
