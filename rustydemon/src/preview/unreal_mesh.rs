//! Preview for the skeletal meshes of an Unreal Engine game.
//!
//! A mesh's header file names the materials it is drawn with.  Each is a
//! package of its own, which names the textures it sets and the material
//! it is made from.  The one texture drawn here is the colour: the first
//! of [`COLOUR`] the material, or one it is made from, sets.

use std::collections::HashMap;
use std::sync::Arc;

use rustydemon_unreal::mesh::Weights;
use rustydemon_unreal::{file_of, Material, Package, SkeletalMesh};

use super::gltf;
use super::unreal_tex::{beside, show};
use super::{
    Blend, ExportAction, Mesh3dCpu, MeshBatch, MeshMaterial, PreviewOutput, PreviewPlugin,
    SiblingFetcher,
};

pub struct UnrealMeshPreview;

const CLASS: &str = "SkeletalMesh";
const MATERIAL_CLASS: &str = "MaterialInstanceConstant";
/// The names materials give their colour texture, the likeliest first.
/// They are the ones the materials of Torchlight: Infinite use.
pub const COLOUR: &[&str] = &[
    "NPR_ColoEmisMaskTex",
    "BaseColor",
    "Base",
    "BaseTexture",
    "BaseTex",
    "Base Tex",
    "BasisTex",
];
/// The most materials of one mesh that are looked up.
const MAX_MATERIALS: usize = 64;
/// How many materials are followed from one to the one it is made from.
const MAX_PARENTS: usize = 4;

type ByName<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

/// The folder of the project a file is in: the first part of its path.
pub(super) fn project_of(filename: &str) -> &str {
    filename.split('/').next().unwrap_or("")
}

/// A package's header and the file its objects' data is in.
pub(super) fn open(path: &str, by_name: ByName) -> Result<(Package, Vec<u8>), String> {
    let header = by_name(path).ok_or_else(|| format!("{path} was not found"))?;
    let package = Package::parse(&header).map_err(|e| format!("{path}: {e}"))?;
    let second_path = beside(path, "uexp");
    let second = by_name(&second_path).ok_or_else(|| format!("{second_path} was not found"))?;
    Ok((package, second))
}

/// How the viewport lays a material of the game's blend mode over what
/// is behind it.
fn blend_of(mode: &str) -> Blend {
    match mode {
        "BLEND_Translucent" => Blend::Alpha,
        "BLEND_Masked" => Blend::AlphaKey,
        "BLEND_Additive" => Blend::Add,
        "BLEND_Modulate" => Blend::Mod,
        _ => Blend::Opaque,
    }
}

/// The material in the file at `path`.
fn material_at(path: &str, by_name: ByName) -> Result<(Package, Material), String> {
    let (package, second) = open(path, by_name)?;
    let export = package
        .exports
        .iter()
        .find(|e| package.class_of(e) == Some(MATERIAL_CLASS))
        .ok_or_else(|| format!("{path} holds no material made from another"))?;
    let data = package
        .data(export, &second)
        .map_err(|e| format!("{path}: {e}"))?;
    let material = Material::parse(&package.names, data).map_err(|e| format!("{path}: {e}"))?;
    Ok((package, material))
}

/// What a material is painted with.
struct Painted {
    material: MeshMaterial,
    blend: Blend,
    /// A line for the panel: which texture it is.
    said: String,
}

/// The colour texture of the material in the file at `path`, or of one
/// it is made from, and how it blends: what the nearest of them says.
fn colour(path: &str, project: &str, by_name: ByName) -> Result<Painted, String> {
    let mut path = path.to_owned();
    let mut blend = None;
    let mut found: Option<(Vec<u8>, u32, u32, String)> = None;
    let mut why = "the materials it is made from go on too long".to_owned();
    for _ in 0..=MAX_PARENTS {
        let (package, material) = match material_at(&path, by_name) {
            Ok(read) => read,
            // With the colour in hand, a parent that cannot be read only
            // leaves the blend unsaid.
            Err(_) if found.is_some() => break,
            Err(e) => return Err(e),
        };
        let file = |object: i32| package.package_of(object).and_then(|p| file_of(project, p));
        if blend.is_none() {
            blend = material.blend.as_deref().map(blend_of);
        }
        if found.is_none() {
            let set = COLOUR.iter().find_map(|name| {
                let parameter = material.textures.iter().find(|t| t.name == *name)?;
                Some((*name, file(parameter.texture)?))
            });
            if let Some((name, texture_path)) = set {
                let header = by_name(&texture_path)
                    .ok_or_else(|| format!("{texture_path} was not found"))?;
                let shown = show(&texture_path, &header, by_name)
                    .map_err(|e| format!("{texture_path}: {e}"))?;
                let (width, height) = (shown.mip.width, shown.mip.height);
                let said = format!("{name}: {texture_path}  {width}x{height}");
                found = Some((shown.rgba, width, height, said));
            }
        }
        if found.is_some() && blend.is_some() {
            break;
        }
        match file(material.parent) {
            Some(parent) => path = parent,
            None => {
                why = "it and what it is made from set no colour texture".to_owned();
                break;
            }
        }
    }
    let (mut rgba, width, height, mut said) = found.ok_or(why)?;
    let blend = blend.unwrap_or_default();
    match blend {
        // The alpha of a solid material's colour texture is a mask the
        // shader reads, not how see-through the surface is.
        Blend::Opaque => {
            for [_, _, _, alpha] in rgba.as_chunks_mut::<4>().0 {
                *alpha = 255;
            }
        }
        Blend::AlphaKey => said.push_str(", cut out by its alpha"),
        _ => said.push_str(", see-through"),
    }
    let material = MeshMaterial {
        rgba: Some(rgba),
        width,
        height,
    };
    Ok(Painted {
        material,
        blend,
        said,
    })
}

/// A point in the viewport's axes.  The game's are left-handed and the
/// viewport's are not: Y runs the other way.  `0.0 - y` keeps a zero
/// from turning negative.
fn flipped([x, y, z]: [f32; 3]) -> [f32; 3] {
    [x, 0.0 - y, z]
}

/// A point for a glTF file: flipped as for the viewport, and in metres
/// where the game counts centimetres.
pub(super) fn in_metres(p: [f32; 3]) -> [f32; 3] {
    flipped(p).map(|v| v / 100.0)
}

/// A rotation in the viewport's axes: the game's, with Y the other way.
/// A rotation's axis turns with the mirror, so the other two parts
/// change sign.
pub fn mirrored([x, y, z, w]: [f32; 4]) -> [f32; 4] {
    [0.0 - x, y, 0.0 - z, w]
}

/// What the glTF writer calls the material in slot `at`.  Slots can
/// share a name, so its place goes in front.
pub fn material_name(at: usize, slot: &str) -> String {
    format!("{at:02}_{slot}")
}

/// The four bones a vertex follows most, as bones of the mesh.  A place
/// past the end of the section's bone map names no bone and is left out.
fn influences(weights: &Weights, bone_map: &[u16]) -> [(u16, f32); 4] {
    let mut all: Vec<(u16, u8)> = weights
        .bones
        .iter()
        .zip(weights.weights)
        .filter(|(_, weight)| *weight > 0)
        .filter_map(|(place, weight)| Some((*bone_map.get(usize::from(*place))?, weight)))
        .collect();
    // The heaviest first; ones as heavy stay in the order stored.
    all.sort_by_key(|(_, weight)| std::cmp::Reverse(*weight));
    let mut out = [(0u16, 0.0f32); 4];
    for (slot, (bone, weight)) in out.iter_mut().zip(all) {
        *slot = (bone, f32::from(weight) / 255.0);
    }
    out
}

/// The mesh for the glTF writer: its skeleton, and each section of its
/// most detailed level as a part.  `textures` are PNGs named as
/// [`material_name`] names the materials.  `blends` says how each
/// material is laid over what is behind it, by its place in the mesh.
pub fn rigged(
    mesh: &SkeletalMesh,
    textures: Vec<(String, Vec<u8>)>,
    blends: &[Blend],
) -> gltf::Model {
    let bones = mesh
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
    let mut parts = Vec::new();
    let sections = mesh
        .lods
        .first()
        .map(|lod| (lod, lod.sections.iter().enumerate()));
    for (lod, (n, section)) in sections
        .into_iter()
        .flat_map(|(lod, s)| s.map(move |s| (lod, s)))
    {
        let end = section
            .triangles
            .saturating_mul(3)
            .saturating_add(section.first_index);
        let Some(indices) = lod.indices.get(section.first_index..end) else {
            continue;
        };
        let slot = mesh.materials.get(section.material);
        let mut part = gltf::Part {
            name: format!("part_{n}"),
            material: slot.map(|m| material_name(section.material, &m.slot)),
            blend: blends.get(section.material).copied().unwrap_or_default(),
            ..Default::default()
        };
        // A part carries only the vertices its triangles use, numbered
        // in order of first use.
        let mut local: HashMap<u32, u32> = HashMap::new();
        for &i in indices {
            let next = u32::try_from(part.positions.len()).unwrap_or(u32::MAX);
            let v = *local.entry(i).or_insert_with(|| {
                let at = usize::try_from(i).unwrap_or(usize::MAX);
                let position = lod.positions.get(at).copied().unwrap_or_default();
                part.positions.push(in_metres(position));
                part.uvs.push(lod.uvs.get(at).copied().unwrap_or_default());
                let weights = lod.weights.get(at).copied().unwrap_or_default();
                part.skin.push(influences(&weights, &section.bone_map));
                next
            });
            part.indices.push(v);
        }
        parts.push(part);
    }
    gltf::Model {
        name: String::new(),
        bones,
        parts,
        textures,
        animations: Vec::new(),
        z_up: true,
        inverse_bind: Vec::new(),
    }
}

/// `n` of a thing, with the word for one or for many.
fn counted(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// The preview of a mesh's header file, with a way to read other files
/// of the game by path.
pub fn build_with(filename: &str, header: &[u8], by_name: ByName) -> PreviewOutput {
    let mut out = PreviewOutput::new();
    let read = || -> Result<(Package, SkeletalMesh), String> {
        let package = Package::parse(header).map_err(|e| e.to_string())?;
        let export = package
            .exports
            .iter()
            .find(|e| package.class_of(e) == Some(CLASS))
            .ok_or("the package holds no skeletal mesh")?;
        let second_path = beside(filename, "uexp");
        let second = by_name(&second_path)
            .ok_or_else(|| format!("its data is in {second_path}, which could not be read"))?;
        let data = package.data(export, &second).map_err(|e| e.to_string())?;
        let mesh = SkeletalMesh::parse(&package.names, data).map_err(|e| e.to_string())?;
        Ok((package, mesh))
    };
    let (package, mesh) = match read() {
        Ok(read) => read,
        Err(e) => {
            out.text = Some(format!("Unreal skeletal mesh\n\nCould not read it: {e}"));
            return out;
        }
    };
    let Some(lod) = mesh.lods.first() else {
        out.text = Some("Unreal skeletal mesh\n\nIt has no level of detail to draw.".into());
        return out;
    };

    let mut text = format!(
        "Unreal skeletal mesh\n{}, {}, {}, {}\n",
        counted(mesh.bones.len(), "bone", "bones"),
        counted(lod.positions.len(), "vertex", "vertices"),
        counted(
            lod.indices.len().checked_div(3).unwrap_or(0),
            "triangle",
            "triangles"
        ),
        counted(mesh.lods.len(), "level of detail", "levels of detail"),
    );

    let project = project_of(filename);
    let mut materials = Vec::new();
    // How each material blends, beside it.
    let mut blends = Vec::new();
    if !mesh.materials.is_empty() {
        text.push_str("\nMaterials:\n");
    }
    for (at, slot) in mesh.materials.iter().enumerate() {
        let unpainted = MeshMaterial {
            rgba: None,
            width: 0,
            height: 0,
        };
        text.push_str(&format!("  {}\n", slot.slot));
        if slot.object == 0 {
            text.push_str("    no material is set\n");
            materials.push(unpainted);
            blends.push(Blend::Opaque);
            continue;
        }
        if at >= MAX_MATERIALS {
            text.push_str("    not looked up\n");
            materials.push(unpainted);
            blends.push(Blend::Opaque);
            continue;
        }
        let found = package
            .package_of(slot.object)
            .ok_or_else(|| "the mesh does not say where it is".to_owned())
            .and_then(|p| {
                file_of(project, p)
                    .ok_or_else(|| format!("it is in {p}, which is not with the game's art"))
            })
            .and_then(|path| {
                text.push_str(&format!("    {path}\n"));
                colour(&path, project, by_name)
            });
        match found {
            Ok(painted) => {
                text.push_str(&format!("    {}\n", painted.said));
                materials.push(painted.material);
                blends.push(painted.blend);
            }
            Err(why) => {
                text.push_str(&format!("    not painted: {why}\n"));
                materials.push(unpainted);
                blends.push(Blend::Opaque);
            }
        }
    }

    let positions: Vec<[f32; 3]> = lod.positions.iter().copied().map(flipped).collect();
    let (mut low, mut high) = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in &positions {
        for ((lo, hi), v) in low.iter_mut().zip(high.iter_mut()).zip(p) {
            *lo = lo.min(*v);
            *hi = hi.max(*v);
        }
    }
    let batches = lod
        .sections
        .iter()
        .filter_map(|s| {
            Some(MeshBatch {
                start_index: u32::try_from(s.first_index).ok()?,
                index_count: u32::try_from(s.triangles.checked_mul(3)?).ok()?,
                material_id: u32::try_from(s.material).ok()?,
                blend: blends.get(s.material).copied().unwrap_or_default(),
            })
        })
        .collect();
    let cpu = Arc::new(Mesh3dCpu {
        positions,
        uvs: lod.uvs.clone(),
        indices: lod.indices.clone(),
        bbox_min: low,
        bbox_max: high,
        batches,
        materials,
    });
    let for_obj = Arc::clone(&cpu);
    out.extra_exports.push(ExportAction {
        label: "Export As OBJ",
        default_extension: "obj",
        filter_name: "Wavefront OBJ",
        build: Arc::new(move |_raw, _path| Ok(super::encode_obj(&for_obj))),
    });
    if cpu.materials.iter().any(|m| m.rgba.is_some()) {
        let for_mtl = Arc::clone(&cpu);
        out.extra_exports.push(ExportAction {
            label: "Export As OBJ + MTL",
            default_extension: "obj",
            filter_name: "Wavefront OBJ",
            build: Arc::new(move |_raw, path| super::encode_obj_with_materials(&for_mtl, path)),
        });
    }
    let for_glb = Arc::clone(&cpu);
    let slots: Vec<String> = mesh.materials.iter().map(|m| m.slot.clone()).collect();
    let mesh = Arc::new(mesh);
    out.extra_exports.push(ExportAction {
        label: "Export As glTF (rigged)",
        default_extension: "glb",
        filter_name: "glTF binary",
        build: Arc::new(move |_raw, _path| {
            let mut textures = Vec::new();
            for (at, (material, slot)) in for_glb.materials.iter().zip(&slots).enumerate() {
                if let Some(rgba) = &material.rgba {
                    let png = super::encode_png(rgba, material.width, material.height)?;
                    textures.push((material_name(at, slot), png));
                }
            }
            Ok(gltf::to_glb(&rigged(&mesh, textures, &blends)))
        }),
    });
    // The same model as one page that opens in a browser.
    super::web_page::offer(&mut out.extra_exports);
    out.mesh3d = Some(cpu);
    out.text = Some(text);
    out
}

impl PreviewPlugin for UnrealMeshPreview {
    fn name(&self) -> &str {
        "Unreal mesh"
    }

    fn family(&self) -> super::Family {
        super::Family::Unreal
    }

    /// A package's header file that holds a skeletal mesh.  The mesh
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
