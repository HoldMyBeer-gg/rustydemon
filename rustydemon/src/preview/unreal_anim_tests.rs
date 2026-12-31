//! Tests for the Unreal animation preview, on packages built by hand.

use std::collections::HashMap;

use rustydemon_unreal::animation::fixture::{animation_of, floats, identity, Spec, TrackSpec};
use rustydemon_unreal::skeleton::fixture::skeleton;
use rustydemon_unreal::{animation, skeleton, Animation, Skeleton};

use super::gltf::Values;
use super::unreal_anim::*;
use super::unreal_mesh_tests::halves;
use super::PreviewPlugin;

const PATH: &str = "Game/Content/Art/ACT_Wave.uasset";
const SECOND: &str = "Game/Content/Art/ACT_Wave.uexp";
const BONES: &str = "Game/Content/Art/SK_Skeleton.uasset";
const BONES_2: &str = "Game/Content/Art/SK_Skeleton.uexp";

/// An animation named `ACT_Wave`, of the skeleton `/Game/Art/SK_Skeleton`
/// when `named`.
fn an_animation(
    frames: i32,
    seconds: f32,
    tracks: &[TrackSpec],
    named: bool,
) -> (Vec<u8>, Vec<u8>) {
    let mut names: Vec<&str> = animation::fixture::NAMES.to_vec();
    let n = names.len() as i32;
    names.extend([
        "/Script/Engine",
        "Class",
        "/Script/CoreUObject",
        "AnimSequence",
        "ACT_Wave",
        "Skeleton",
        "SK_Skeleton",
        "/Game/Art/SK_Skeleton",
        "Package",
    ]);
    let imports = [
        (n + 2, n + 1, 0, n + 3),
        (n, n + 5, -3, n + 6),
        (n + 2, n + 8, 0, n + 7),
    ];
    let spec = Spec {
        frames,
        seconds,
        packing: 2,
        tracks,
    };
    let data = animation_of(&spec, named.then_some(-2));
    halves(&names, &imports, n + 4, &data)
}

/// The skeleton `SK_Skeleton`: Root, Spine under it, Hand under that.
fn a_skeleton() -> (Vec<u8>, Vec<u8>) {
    let mut names: Vec<&str> = skeleton::fixture::NAMES.to_vec();
    let n = names.len() as i32;
    names.extend([
        "/Script/Engine",
        "Class",
        "/Script/CoreUObject",
        "Skeleton",
        "SK_Skeleton",
    ]);
    let data = skeleton(&[(1, -1), (2, 0), (3, 1)]);
    halves(&names, &[(n + 2, n + 1, 0, n + 3)], n + 4, &data)
}

/// Spine moves over three keys and is not turned.
fn waving() -> Vec<TrackSpec> {
    let moves = floats(
        7,
        &[
            [100.0, 200.0, 300.0],
            [400.0, 500.0, 600.0],
            [700.0, 800.0, 900.0],
        ],
    );
    vec![(1, Some(moves), Some(identity()))]
}

fn build(name: &str, header: &[u8], others: &[(&str, &[u8])]) -> super::PreviewOutput {
    let files: HashMap<&str, &[u8]> = others.iter().copied().collect();
    build_with(name, header, &|path: &str| {
        files.get(path).map(|b| b.to_vec())
    })
}

/// The animation shown with its skeleton beside it.
fn shown(frames: i32, seconds: f32, tracks: &[TrackSpec]) -> super::PreviewOutput {
    let (header, second) = an_animation(frames, seconds, tracks, true);
    let (bones, bones_2) = a_skeleton();
    build(
        PATH,
        &header,
        &[(SECOND, &second), (BONES, &bones), (BONES_2, &bones_2)],
    )
}

fn export(out: &super::PreviewOutput) -> Option<Vec<u8>> {
    let export = out
        .extra_exports
        .iter()
        .find(|e| e.label == "Export As glTF (animation)")?;
    Some((export.build)(&[], std::path::Path::new("out")).unwrap())
}

#[test]
fn an_animation_is_claimed_and_other_packages_are_not() {
    let (header, _) = an_animation(3, 1.0, &waving(), true);
    let (bones, _) = a_skeleton();
    let plugin = UnrealAnimPreview;
    assert!(plugin.can_preview(PATH, &header));
    assert!(!plugin.can_preview("Game/Content/Art/ACT_Wave.uexp", &header));
    assert!(!plugin.can_preview(BONES, &bones));
    assert!(!plugin.can_preview(PATH, &[]));
    assert!(!plugin.can_preview(PATH, &[0xFF; 64]));
}

#[test]
fn the_panel_says_how_long_it_is_and_whose_bones_it_moves() {
    let out = shown(3, 1.5, &waving());
    let text = out.text.expect("text");
    assert!(text.contains("3 frames"), "{text}");
    assert!(text.contains("1.5 seconds"), "{text}");
    assert!(text.contains("1 track"), "{text}");
    assert!(text.contains(BONES), "{text}");
    assert!(text.contains("3 bones"), "{text}");
    assert!(text.contains("Spine"), "{text}");
}

#[test]
fn it_exports_the_skeleton_and_the_keys_of_each_bone() {
    let out = shown(3, 1.0, &waving());
    let glb = export(&out).expect("the export");
    assert!(glb.starts_with(b"glTF"));
    let text = String::from_utf8_lossy(&glb);
    for word in ["Root", "Spine", "Hand", "ACT_Wave", "\"animations\""] {
        assert!(text.contains(word), "{word}");
    }
}

/// The skeleton and the animation the fixtures hold, read back.
fn read_back(frames: i32, seconds: f32, tracks: &[TrackSpec]) -> (Skeleton, Animation) {
    let names = |all: &[&str]| -> Vec<String> { all.iter().map(|s| s.to_string()).collect() };
    let bones = Skeleton::parse(
        &names(&skeleton::fixture::NAMES),
        &skeleton(&[(1, -1), (2, 0), (3, 1)]),
    )
    .unwrap();
    let spec = Spec {
        frames,
        seconds,
        packing: 2,
        tracks,
    };
    let moves = Animation::parse(
        &names(&animation::fixture::NAMES),
        &animation_of(&spec, None),
    )
    .unwrap();
    (bones, moves)
}

#[test]
fn keys_are_timed_across_the_length_and_turned_to_the_exports_axes() {
    let (bones, moves) = read_back(3, 2.0, &waving());
    let model = animated(&bones, &moves, "ACT_Wave");
    assert!(model.z_up);
    assert!(model.parts.is_empty());
    let named: Vec<_> = model
        .bones
        .iter()
        .map(|b| (b.name.as_str(), b.parent))
        .collect();
    assert_eq!(
        named,
        [("Root", None), ("Spine", Some(0)), ("Hand", Some(1))]
    );
    // Bone 2 rests at [2, 2, 3] centimetres; Y runs the other way.
    assert_eq!(model.bones[2].translation, [0.02, -0.02, 0.03]);

    assert_eq!(model.animations.len(), 1);
    let clip = &model.animations[0];
    assert_eq!(clip.name, "ACT_Wave");
    let moved = clip
        .channels
        .iter()
        .find(|c| matches!(c.values, Values::Translation(_)))
        .expect("a translation");
    assert_eq!(moved.bone, 1);
    // Three frames over two seconds: the first at 0, the last at 2.
    assert_eq!(moved.times, [0.0, 1.0, 2.0]);
    assert_eq!(
        moved.values,
        Values::Translation(vec![[1.0, -2.0, 3.0], [4.0, -5.0, 6.0], [7.0, -8.0, 9.0]])
    );
    let turned = clip
        .channels
        .iter()
        .find(|c| matches!(c.values, Values::Rotation(_)))
        .expect("a rotation");
    assert_eq!(turned.bone, 1);
    assert_eq!(turned.times, [0.0]);
    let Values::Rotation(values) = &turned.values else {
        unreachable!()
    };
    assert_eq!(values[0].map(f32::abs), [0.0, 0.0, 0.0, 1.0]);
}

/// A mesh numbers its bones its own way, so a track finds its bone on
/// a mesh by the bone's name.
#[test]
fn a_clip_is_put_on_a_meshes_bones_by_their_names() {
    let mut tracks = waving();
    // Hand, which the mesh below does not have, and Root.
    tracks.push((2, Some(floats(7, &[[1.0, 2.0, 3.0]])), None));
    tracks.push((0, None, Some(identity())));
    let (bones, moves) = read_back(3, 2.0, &tracks);
    let onto = ["Spine".to_owned(), "Root".to_owned(), "Tail".to_owned()];
    let made = clip(&bones, &moves, "ACT_Wave", &onto);
    assert_eq!(made.name, "ACT_Wave");
    let moved: Vec<usize> = made.channels.iter().map(|c| c.bone).collect();
    // Spine's two channels on the mesh's bone 0, Root's one on bone 1.
    assert_eq!(moved, [0, 0, 1]);
    assert_eq!(made.channels[0].times, [0.0, 1.0, 2.0]);
    // On no bones at all, nothing is left.
    assert!(clip(&bones, &moves, "x", &[]).channels.is_empty());
    // Two bones of one name: the first is the one moved.
    let twice = ["Spine".to_owned(), "Spine".to_owned()];
    assert!(clip(&bones, &moves, "x", &twice)
        .channels
        .iter()
        .all(|c| c.bone == 0));
}

#[test]
fn a_track_for_a_bone_the_skeleton_does_not_have_is_left_out() {
    let mut tracks = waving();
    tracks.push((9, Some(floats(7, &[[1.0, 2.0, 3.0]])), None));
    let (bones, moves) = read_back(3, 1.0, &tracks);
    assert_eq!(moves.tracks.len(), 2);
    let model = animated(&bones, &moves, "x");
    assert!(model.animations[0].channels.iter().all(|c| c.bone == 1));
    assert_eq!(model.animations[0].channels.len(), 2);
}

#[test]
fn no_time_is_not_a_number_whatever_the_length_says() {
    for (frames, seconds) in [
        (1, 1.0),
        (3, f32::NAN),
        (3, f32::INFINITY),
        (3, -1.0),
        (3, 0.0),
    ] {
        let (bones, moves) = read_back(frames, seconds, &waving());
        let model = animated(&bones, &moves, "x");
        for channel in &model.animations[0].channels {
            assert!(
                channel.times.iter().all(|t| t.is_finite() && *t >= 0.0),
                "{frames} {seconds}: {:?}",
                channel.times
            );
        }
    }
}

#[test]
fn an_animation_whose_skeleton_is_not_found_says_so_and_offers_no_export() {
    let (header, second) = an_animation(3, 1.0, &waving(), true);
    let out = build(PATH, &header, &[(SECOND, &second)]);
    let text = out.text.clone().expect("text");
    assert!(text.contains("3 frames"), "{text}");
    assert!(text.contains(&format!("{BONES} was not found")), "{text}");
    assert!(export(&out).is_none());

    let (header, second) = an_animation(3, 1.0, &waving(), false);
    let out = build(PATH, &header, &[(SECOND, &second)]);
    let text = out.text.clone().expect("text");
    assert!(text.contains("it does not name its skeleton"), "{text}");
    assert!(export(&out).is_none());
}

#[test]
fn a_missing_or_broken_file_is_said_and_nothing_panics() {
    let (header, second) = an_animation(3, 1.0, &waving(), true);
    let (bones, bones_2) = a_skeleton();
    let out = build(PATH, &header, &[]);
    assert!(out
        .text
        .expect("text")
        .contains(&format!("{SECOND} was not found")));

    for len in 0..second.len() {
        let out = build(
            PATH,
            &header,
            &[
                (SECOND, &second[..len]),
                (BONES, &bones),
                (BONES_2, &bones_2),
            ],
        );
        assert!(out.text.is_some(), "{len}");
    }
    for len in 0..bones_2.len() {
        let _ = build(
            PATH,
            &header,
            &[
                (SECOND, &second),
                (BONES, &bones),
                (BONES_2, &bones_2[..len]),
            ],
        );
    }
    for i in 0..header.len() {
        let mut header = header.clone();
        header[i] ^= 0xFF;
        let _ = build(
            PATH,
            &header,
            &[(SECOND, &second), (BONES, &bones), (BONES_2, &bones_2)],
        );
    }
}

/// Shows the animation `UNREAL_ANIMATION` names, of the install the
/// folder `UNREAL_INSTALL` names, and prints what the panel would say.
/// Writes its export to the file `UNREAL_GLB` names.  Does nothing when
/// the first two are not set.
#[test]
fn a_real_animation_is_shown() {
    let (Some(root), Ok(path)) = (
        std::env::var_os("UNREAL_INSTALL"),
        std::env::var("UNREAL_ANIMATION"),
    ) else {
        return;
    };
    let install = rustydemon_unreal::Install::open(std::path::Path::new(&root)).unwrap();
    let by_name = |p: &str| install.read_path(p).and_then(Result::ok);
    let header = by_name(&path).expect("the animation");
    let out = build_with(&path, &header, &by_name);
    let text = out.text.clone().unwrap_or_default();
    for line in text.lines().take(24) {
        println!("{line}");
    }
    if let (Ok(to), Some(glb)) = (std::env::var("UNREAL_GLB"), export(&out)) {
        std::fs::write(&to, glb).unwrap();
    }
}

/// Writes the mesh `UNREAL_MESH` names with the animations
/// `UNREAL_ANIMATIONS` names, commas between them, as one file at
/// `UNREAL_GLB`: what an export of a mesh with animations would hold.
/// Does nothing when any of them, or `UNREAL_INSTALL`, is not set.
#[test]
fn a_real_mesh_is_exported_with_animations() {
    use super::unreal_mesh;
    use rustydemon_unreal::{Package, SkeletalMesh};
    let (Some(root), Ok(mesh_path), Ok(animations), Ok(to)) = (
        std::env::var_os("UNREAL_INSTALL"),
        std::env::var("UNREAL_MESH"),
        std::env::var("UNREAL_ANIMATIONS"),
        std::env::var("UNREAL_GLB"),
    ) else {
        return;
    };
    let install = rustydemon_unreal::Install::open(std::path::Path::new(&root)).unwrap();
    let by_name = |p: &str| install.read_path(p).and_then(Result::ok);
    let object = |path: &str, class: &str| -> (Package, Vec<u8>) {
        let package = Package::parse(&by_name(path).expect("the file")).unwrap();
        let second = by_name(&path.replace(".uasset", ".uexp")).expect("its data");
        let export = package
            .exports
            .iter()
            .find(|e| package.class_of(e) == Some(class))
            .expect("the object");
        let data = package.data(export, &second).unwrap().to_vec();
        (package, data)
    };

    let (package, data) = object(&mesh_path, "SkeletalMesh");
    let mesh = SkeletalMesh::parse(&package.names, &data).unwrap();
    let shown = unreal_mesh::build_with(&mesh_path, &by_name(&mesh_path).unwrap(), &by_name);
    let drawn = shown.mesh3d.expect("a mesh");
    let mut textures = Vec::new();
    let mut blends = vec![super::Blend::Opaque; mesh.materials.len()];
    for batch in &drawn.batches {
        if let Some(blend) = blends.get_mut(batch.material_id as usize) {
            *blend = batch.blend;
        }
    }
    for (at, (material, slot)) in drawn.materials.iter().zip(&mesh.materials).enumerate() {
        if let Some(rgba) = &material.rgba {
            let png = super::encode_png(rgba, material.width, material.height).unwrap();
            textures.push((unreal_mesh::material_name(at, &slot.slot), png));
        }
    }
    let mut model = unreal_mesh::rigged(&mesh, textures, &blends);
    let onto: Vec<String> = mesh.bones.iter().map(|b| b.name.clone()).collect();
    for path in animations.split(',') {
        let (package, data) = object(path, "AnimSequence");
        let moves = Animation::parse(&package.names, &data).unwrap();
        let project = path.split('/').next().unwrap_or("");
        let (_, bones) = skeleton_of(&package, &moves, project, &by_name).unwrap();
        let name = path
            .rsplit('/')
            .next()
            .unwrap_or(path)
            .trim_end_matches(".uasset");
        let made = clip(&bones, &moves, name, &onto);
        println!(
            "{name}: {} channels on the mesh's {} bones",
            made.channels.len(),
            onto.len()
        );
        model.animations.push(made);
    }
    std::fs::write(&to, super::gltf::to_glb(&model)).unwrap();
}
