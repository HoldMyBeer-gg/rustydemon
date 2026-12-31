//! Preview for the animations of an Unreal Engine game.
//!
//! An animation moves the bones of a skeleton, which is a package of its
//! own that the animation names.  There is nothing to draw: the panel
//! says how long the animation is and which bones it moves, and the
//! export writes the skeleton with the animation on it.  A mesh exported
//! from the same game has bones of the same names, so the animation can
//! be played on it in a program that reads both files.

use std::collections::HashMap;
use std::sync::Arc;

use rustydemon_unreal::{file_of, Animation, Package, Skeleton};

use super::gltf;
use super::unreal_mesh::{in_metres, mirrored, open, project_of};
use super::unreal_tex::beside;
use super::{ExportAction, PreviewOutput, PreviewPlugin, SiblingFetcher};

pub struct UnrealAnimPreview;

const CLASS: &str = "AnimSequence";
const SKELETON_CLASS: &str = "Skeleton";
/// The most bones the panel names.
const MAX_NAMED: usize = 200;

type ByName<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

/// When each key of `frames` falls, in seconds, in an animation of
/// `count` frames that lasts `seconds`: the first frame at none, the
/// last at all of them.  A length that is no length times them all at
/// none.
fn times(frames: &[f32], count: usize, seconds: f32) -> Vec<f32> {
    let last = count.saturating_sub(1) as f32;
    let each = if seconds.is_finite() && seconds > 0.0 && last > 0.0 {
        seconds / last
    } else {
        0.0
    };
    frames
        .iter()
        .map(|f| {
            let t = f * each;
            if t.is_finite() && t > 0.0 {
                t
            } else {
                0.0
            }
        })
        .collect()
}

/// The animation as a clip for the glTF writer, on the bones named
/// `onto`: those of a mesh, or of the skeleton itself.  A track finds
/// its bone by the name the skeleton gives it, the first of that name;
/// one for a bone that is not among them is left out.
pub fn clip(
    skeleton: &Skeleton,
    animation: &Animation,
    name: &str,
    onto: &[String],
) -> gltf::Animation {
    let mut place: HashMap<&str, usize> = HashMap::new();
    for (at, bone) in onto.iter().enumerate() {
        place.entry(bone.as_str()).or_insert(at);
    }
    let mut channels = Vec::new();
    for track in &animation.tracks {
        let bone = skeleton
            .bones
            .get(track.bone)
            .and_then(|b| place.get(b.name.as_str()));
        let Some(&bone) = bone else {
            continue;
        };
        if let Some(keys) = &track.translation {
            channels.push(gltf::Channel {
                bone,
                times: times(&keys.frames, animation.frames, animation.seconds),
                values: gltf::Values::Translation(
                    keys.values.iter().copied().map(in_metres).collect(),
                ),
            });
        }
        if let Some(keys) = &track.rotation {
            channels.push(gltf::Channel {
                bone,
                times: times(&keys.frames, animation.frames, animation.seconds),
                values: gltf::Values::Rotation(keys.values.iter().copied().map(mirrored).collect()),
            });
        }
    }
    gltf::Animation {
        name: name.to_owned(),
        channels,
    }
}

/// The animation for the glTF writer, on its own skeleton: the
/// skeleton's bones, and the keys of each bone the animation moves.
pub fn animated(skeleton: &Skeleton, animation: &Animation, name: &str) -> gltf::Model {
    let names: Vec<String> = skeleton.bones.iter().map(|b| b.name.clone()).collect();
    let bones = skeleton
        .bones
        .iter()
        .map(|b| gltf::Bone {
            name: b.name.clone(),
            parent: b.parent,
            rotation: mirrored(b.rotation),
            translation: in_metres(b.translation),
            scale: b.scale,
        })
        .collect();
    gltf::Model {
        bones,
        animations: vec![clip(skeleton, animation, name, &names)],
        z_up: true,
        ..Default::default()
    }
}

/// The skeleton the animation names, and the file it is in.
pub(super) fn skeleton_of(
    package: &Package,
    animation: &Animation,
    project: &str,
    by_name: ByName,
) -> Result<(String, Skeleton), String> {
    if animation.skeleton == 0 {
        return Err("it does not name its skeleton".to_owned());
    }
    let path = package
        .package_of(animation.skeleton)
        .ok_or_else(|| "it does not say where its skeleton is".to_owned())
        .and_then(|p| {
            file_of(project, p)
                .ok_or_else(|| format!("its skeleton is in {p}, which is not with the game's art"))
        })?;
    let (bones, second) = open(&path, by_name)?;
    let export = bones
        .exports
        .iter()
        .find(|e| bones.class_of(e) == Some(SKELETON_CLASS))
        .ok_or_else(|| format!("{path} holds no skeleton"))?;
    let data = bones
        .data(export, &second)
        .map_err(|e| format!("{path}: {e}"))?;
    let skeleton = Skeleton::parse(&bones.names, data).map_err(|e| format!("{path}: {e}"))?;
    Ok((path, skeleton))
}

/// The file's name without its folders or its ending.
fn stem(filename: &str) -> &str {
    let name = filename.rsplit(['/', '\\']).next().unwrap_or(filename);
    name.rsplit_once('.').map_or(name, |(stem, _)| stem)
}

pub fn build_with(filename: &str, header: &[u8], by_name: ByName) -> PreviewOutput {
    let mut out = PreviewOutput::new();
    let read = || -> Result<(Package, Animation), String> {
        let package = Package::parse(header).map_err(|e| e.to_string())?;
        let export = package
            .exports
            .iter()
            .find(|e| package.class_of(e) == Some(CLASS))
            .ok_or("the package holds no animation")?;
        let second_path = beside(filename, "uexp");
        let second = by_name(&second_path).ok_or_else(|| format!("{second_path} was not found"))?;
        let data = package.data(export, &second).map_err(|e| e.to_string())?;
        let animation = Animation::parse(&package.names, data).map_err(|e| e.to_string())?;
        Ok((package, animation))
    };
    let (package, animation) = match read() {
        Ok(read) => read,
        Err(e) => {
            out.text = Some(format!("Unreal animation: {e}"));
            return out;
        }
    };

    let tracks = animation.tracks.len();
    let mut text = format!(
        "Unreal animation\n{} frames, {} seconds, {tracks} track{}\n",
        animation.frames,
        animation.seconds,
        if tracks == 1 { "" } else { "s" },
    );
    match skeleton_of(&package, &animation, project_of(filename), by_name) {
        Ok((path, skeleton)) => {
            text.push_str(&format!(
                "\nSkeleton:\n  {path}\n  {} bones\n\nBones it moves:\n",
                skeleton.bones.len()
            ));
            let moved = animation
                .tracks
                .iter()
                .filter_map(|t| skeleton.bones.get(t.bone));
            for bone in moved.clone().take(MAX_NAMED) {
                text.push_str(&format!("  {}\n", bone.name));
            }
            let more = moved.count().saturating_sub(MAX_NAMED);
            if more > 0 {
                text.push_str(&format!("  and {more} more\n"));
            }
            let name = stem(filename).to_owned();
            let (skeleton, animation) = (Arc::new(skeleton), Arc::new(animation));
            out.extra_exports.push(ExportAction {
                label: "Export As glTF (animation)",
                default_extension: "glb",
                filter_name: "glTF binary",
                build: Arc::new(move |_raw, _path| {
                    Ok(gltf::to_glb(&animated(&skeleton, &animation, &name)))
                }),
            });
        }
        Err(why) => text.push_str(&format!("\nNot exported: {why}\n")),
    }
    out.text = Some(text);
    out
}

impl PreviewPlugin for UnrealAnimPreview {
    fn name(&self) -> &str {
        "Unreal animation"
    }

    fn family(&self) -> super::Family {
        super::Family::Unreal
    }

    /// A package's header file that holds an animation.  The animation
    /// itself is in the file beside it.
    fn can_preview(&self, filename: &str, data: &[u8]) -> bool {
        filename.to_ascii_lowercase().ends_with(".uasset")
            && Package::parse(data)
                .is_ok_and(|p| p.exports.iter().any(|e| p.class_of(e) == Some(CLASS)))
    }

    fn build(
        &self,
        filename: &str,
        data: &[u8],
        _ctx: &egui::Context,
        siblings: &SiblingFetcher<'_>,
    ) -> PreviewOutput {
        build_with(filename, data, siblings.by_name)
    }
}
