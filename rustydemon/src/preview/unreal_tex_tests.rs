//! Tests for the Unreal texture preview, on packages built by hand.

use std::collections::HashMap;

use rustydemon_unreal::{
    package::fixture::package,
    texture::fixture::{bulk, inline, texture, MipSpec},
};

use super::unreal_tex::*;
use super::{PreviewPlugin, SiblingFetcher};

/// A colour block where every pixel is pure red.
const RED: [u8; 8] = [0x00, 0xF8, 0x00, 0xF8, 0, 0, 0, 0];
/// And one where every pixel is pure blue.
const BLUE: [u8; 8] = [0x1F, 0x00, 0x1F, 0x00, 0, 0, 0, 0];

const NAMES: &[&str] = &[
    "None",
    "PF_DXT1",
    "Texture2D",
    "/Script/Engine",
    "Class",
    "/Script/CoreUObject",
    "T_Red",
    "SkeletalMesh",
];

/// The two halves of a package holding one object of the class at
/// `class` in [`NAMES`], whose data is `data`.
fn halves(class: i32, data: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let imports = [(5, 4, 0, class)];
    let size = data.len() as i64;
    let at = package(NAMES, &imports, &[(-1, (6, 0), size, 0)]).len() as i64;
    let header = package(NAMES, &imports, &[(-1, (6, 0), size, at)]);
    let mut second = data.to_vec();
    second.extend([0xC1, 0x83, 0x2A, 0x9E]);
    (header, second)
}

fn a_texture(format: &str, size: (i32, i32), mips: &[MipSpec]) -> (Vec<u8>, Vec<u8>) {
    halves(2, &texture(0, (1, format), size, mips))
}

fn build(name: &str, header: &[u8], others: &[(&str, &[u8])]) -> super::PreviewOutput {
    let files: HashMap<&str, &[u8]> = others.iter().copied().collect();
    let by_name = |path: &str| files.get(path).map(|b| b.to_vec());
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
    UnrealTexturePreview.build(name, header, &egui::Context::default(), &siblings)
}

const PATH: &str = "Game/Content/Art/T_Red.uasset";
const SECOND: &str = "Game/Content/Art/T_Red.uexp";
const BULK: &str = "Game/Content/Art/T_Red.ubulk";

#[test]
fn a_package_holding_a_texture_is_claimed() {
    let (header, _) = a_texture("PF_DXT1", (4, 4), &[inline(4, 4, &RED)]);
    assert!(UnrealTexturePreview.can_preview(PATH, &header));
    // The same package under another extension, another class of object,
    // and a file that is no package.
    assert!(!UnrealTexturePreview.can_preview("Game/Content/Art/T_Red.uexp", &header));
    let (mesh, _) = halves(7, &[0; 40]);
    assert!(!UnrealTexturePreview.can_preview(PATH, &mesh));
    assert!(!UnrealTexturePreview.can_preview(PATH, b"not a package"));
    assert!(!UnrealTexturePreview.can_preview(PATH, &[]));
}

#[test]
fn the_pixels_come_from_the_second_file() {
    let (header, second) = a_texture("PF_DXT1", (4, 4), &[inline(4, 4, &RED)]);
    let out = build(PATH, &header, &[(SECOND, &second)]);
    let (rgba, w, h) = out.texture_pixels.expect("pixels");
    assert_eq!((w, h), (4, 4));
    assert_eq!(rgba.len(), 64);
    assert!(rgba.chunks(4).all(|p| p == [255, 0, 0, 255]));
    let text = out.text.unwrap();
    assert!(text.contains("4×4"), "{text}");
    assert!(text.contains("PF_DXT1"), "{text}");
    let labels: Vec<_> = out.extra_exports.iter().map(|e| e.label).collect();
    assert_eq!(labels, ["Export As PNG"]);
    let png = (out.extra_exports[0].build)(&header, std::path::Path::new("out")).unwrap();
    assert!(png.starts_with(b"\x89PNG"));
}

#[test]
fn the_biggest_mip_is_fetched_from_the_bulk_file() {
    // 8x8 blue in the bulk file, 4x4 red in the object.
    let mips = [bulk(8, 8, 8, 32), inline(4, 4, &RED)];
    let (header, second) = a_texture("PF_DXT1", (8, 8), &mips);
    let mut ubulk = vec![0xEE; 8];
    ubulk.extend(BLUE.repeat(4));
    let out = build(PATH, &header, &[(SECOND, &second), (BULK, &ubulk)]);
    let (rgba, w, h) = out.texture_pixels.expect("pixels");
    assert_eq!((w, h), (8, 8));
    assert!(rgba.chunks(4).all(|p| p == [0, 0, 255, 255]));
}

#[test]
fn without_the_bulk_file_the_biggest_mip_at_hand_is_shown() {
    let mips = [bulk(8, 8, 0, 32), inline(4, 4, &RED)];
    let (header, second) = a_texture("PF_DXT1", (8, 8), &mips);
    let out = build(PATH, &header, &[(SECOND, &second)]);
    let (rgba, w, h) = out.texture_pixels.expect("pixels");
    assert_eq!((w, h), (4, 4));
    assert_eq!(&rgba[..4], &[255, 0, 0, 255]);
    // The panel says the picture is smaller than the texture.
    let text = out.text.unwrap();
    assert!(text.contains("8×8"), "{text}");
    assert!(text.contains("4×4"), "{text}");
    // A bulk file too short for the mip is the same as none.
    let out = build(PATH, &header, &[(SECOND, &second), (BULK, &[0; 31])]);
    assert_eq!(out.texture_pixels.unwrap().1, 4);
}

#[test]
fn plain_pixels_are_put_in_order() {
    // Blue, green, red, alpha as stored.
    let (header, second) = a_texture(
        "PF_B8G8R8A8",
        (2, 1),
        &[inline(2, 1, &[1, 2, 3, 4, 5, 6, 7, 8])],
    );
    let out = build(PATH, &header, &[(SECOND, &second)]);
    assert_eq!(out.texture_pixels.unwrap().0, [3, 2, 1, 4, 7, 6, 5, 8]);
    let (header, second) = a_texture("PF_G8", (2, 1), &[inline(2, 1, &[9, 200])]);
    let out = build(PATH, &header, &[(SECOND, &second)]);
    assert_eq!(
        out.texture_pixels.unwrap().0,
        [9, 9, 9, 255, 200, 200, 200, 255]
    );
}

#[test]
fn a_missing_second_file_is_said_in_the_panel() {
    let (header, _) = a_texture("PF_DXT1", (4, 4), &[inline(4, 4, &RED)]);
    let out = build(PATH, &header, &[]);
    assert!(out.texture_pixels.is_none());
    let text = out.text.unwrap();
    assert!(text.contains("T_Red.uexp"), "{text}");
}

#[test]
fn a_format_not_read_yet_is_said_in_the_panel() {
    let (header, second) = a_texture("PF_ASTC_4x4", (4, 4), &[inline(4, 4, &[0; 16])]);
    let out = build(PATH, &header, &[(SECOND, &second)]);
    assert!(out.texture_pixels.is_none());
    assert!(out.text.unwrap().contains("PF_ASTC_4x4"));
}

#[test]
fn a_mip_with_too_few_bytes_is_said_and_does_not_panic() {
    for (format, bytes) in [
        ("PF_DXT1", 7),
        ("PF_DXT5", 15),
        ("PF_B8G8R8A8", 63),
        ("PF_G8", 15),
    ] {
        let short = vec![0u8; bytes];
        let (header, second) = a_texture(format, (4, 4), &[inline(4, 4, &short)]);
        let out = build(PATH, &header, &[(SECOND, &second)]);
        assert!(out.texture_pixels.is_none(), "{format}");
        assert!(out.text.is_some());
    }
}

#[test]
fn a_mip_too_big_to_show_is_passed_over_for_a_smaller_one() {
    // A mip of 16384 by 16384 would take gigabytes to decode.
    let mips = [bulk(16384, 16384, 0, 8), inline(4, 4, &RED)];
    let (header, second) = a_texture("PF_DXT1", (16384, 16384), &mips);
    let out = build(PATH, &header, &[(SECOND, &second), (BULK, &RED)]);
    assert_eq!(out.texture_pixels.unwrap().1, 4);
}

/// The window can only draw a picture so big.  A wider one is drawn with
/// pixels left out, and kept whole for export.
#[test]
fn a_picture_wider_than_the_window_can_draw_is_thinned_for_the_screen() {
    let limit = egui::Context::default().input(|i| i.max_texture_side);
    let (w, h) = (limit * 2 + 6, 3);
    let stored: Vec<u8> = (0..w * h).flat_map(|i| [i as u8, 0, 0, 255]).collect();
    let (header, second) = a_texture(
        "PF_B8G8R8A8",
        (w as i32, h as i32),
        &[inline(w as i32, h as i32, &stored)],
    );
    let out = build(PATH, &header, &[(SECOND, &second)]);
    let (rgba, kept_w, kept_h) = out.texture_pixels.expect("pixels");
    assert_eq!((kept_w as usize, kept_h as usize), (w, h));
    assert_eq!(rgba.len(), w * h * 4);
    let drawn = out.texture.expect("a picture").size();
    assert!(drawn[0] <= limit && drawn[1] <= limit, "{drawn:?}");
    assert_eq!(drawn, [w.div_ceil(3), 1]);
}

#[test]
fn every_nth_pixel_is_kept_when_thinning() {
    // 5 by 3, each pixel numbered in its red channel.
    let rgba: Vec<u8> = (0..15u8).flat_map(|i| [i, 0, 0, 255]).collect();
    let (thin, w, h) = thinned(&rgba, 5, 3, 3);
    assert_eq!((w, h), (3, 2));
    let reds: Vec<u8> = thin.chunks(4).map(|p| p[0]).collect();
    assert_eq!(reds, [0, 2, 4, 10, 12, 14]);
    // A picture that fits is left as it is.
    let (same, w, h) = thinned(&rgba, 5, 3, 5);
    assert_eq!((same.len(), w, h), (60, 5, 3));
    // Nothing to draw on, or nothing to draw.
    assert_eq!(thinned(&rgba, 5, 3, 0).0.len(), 0);
    assert_eq!(thinned(&[], 0, 0, 8), (vec![], 0, 0));
    // Fewer bytes than the size says.
    let _ = thinned(&rgba[..7], 5, 3, 2);
}

#[test]
fn broken_halves_are_said_and_do_not_panic() {
    let (header, second) = a_texture("PF_DXT1", (4, 4), &[inline(4, 4, &RED)]);
    // The last four bytes are the tag that closes the file, not the object.
    for len in 0..second.len() - 4 {
        let out = build(PATH, &header, &[(SECOND, &second[..len])]);
        assert!(
            out.texture_pixels.is_none(),
            "{len} bytes of the second file"
        );
        assert!(out.text.is_some());
    }
    let out = build(PATH, &header[..header.len() / 2], &[(SECOND, &second)]);
    assert!(out.texture_pixels.is_none());
}

#[test]
fn it_is_offered_for_unreal_games_only() {
    use super::Family;
    assert_eq!(UnrealTexturePreview.family(), Family::Unreal);
    assert_eq!(Family::of(rustydemon_lib::GameType::Unreal), Family::Unreal);
}

/// Shows one texture of a real install: `UNREAL_INSTALL` is the game's
/// folder, `UNREAL_TEXTURE` the texture's path in it, and `UNREAL_PNG`
/// where to write the picture.  Does nothing when they are not set.
#[test]
fn a_real_texture_is_shown() {
    let var = |name: &str| std::env::var_os(name);
    let (Some(root), Some(path), Some(png)) = (
        var("UNREAL_INSTALL"),
        var("UNREAL_TEXTURE"),
        var("UNREAL_PNG"),
    ) else {
        return;
    };
    let path = path.to_string_lossy().into_owned();
    let handler = rustydemon_lib::CascHandler::open_local(root, "unreal").unwrap();
    let header = handler.open_file_by_name(&path).unwrap();
    assert!(UnrealTexturePreview.can_preview(&path, &header));
    let by_name = |name: &str| handler.open_file_by_name(name).ok();
    let siblings = SiblingFetcher {
        by_name: &by_name,
        by_fdid: &|_| None,
        texture_info: &|_| None,
        monster_skins: &|| None,
        character: &|| Ok(None),
        messiah_repo: &|| None,
        frostbite_look: &|_| crate::preview::frostbite_mesh::Look::Unavailable,
    };
    let out = UnrealTexturePreview.build(&path, &header, &egui::Context::default(), &siblings);
    println!("{}", out.text.as_deref().unwrap_or(""));
    let (rgba, w, h) = out.texture_pixels.expect("pixels");
    std::fs::write(png, super::encode_png(&rgba, w, h).unwrap()).unwrap();
}
