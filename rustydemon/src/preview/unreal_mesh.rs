//! Preview for the skeletal meshes of an Unreal Engine game.
//!
//! A mesh's header file names the materials it is drawn with.  Each is a
//! package of its own, which names the textures it sets and the material
//! it is made from.  The one texture drawn here is the colour: the first
//! of [`COLOUR`] the material, or one it is made from, sets.

use std::sync::Arc;

use rustydemon_unreal::{file_of, Material, Package, SkeletalMesh};

use super::unreal_tex::{beside, show};
use super::{
    ExportAction, Mesh3dCpu, MeshBatch, MeshMaterial, PreviewOutput, PreviewPlugin, SiblingFetcher,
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
fn project_of(filename: &str) -> &str {
    filename.split('/').next().unwrap_or("")
}

/// A package's header and the file its objects' data is in.
fn open(path: &str, by_name: ByName) -> Result<(Package, Vec<u8>), String> {
    let header = by_name(path).ok_or_else(|| format!("{path} was not found"))?;
    let package = Package::parse(&header).map_err(|e| format!("{path}: {e}"))?;
    let second_path = beside(path, "uexp");
    let second = by_name(&second_path).ok_or_else(|| format!("{second_path} was not found"))?;
    Ok((package, second))
}

/// The colour texture of the material in the file at `path`, or of one
/// it is made from, and a line saying which it is.
fn colour(path: &str, project: &str, by_name: ByName) -> Result<(MeshMaterial, String), String> {
    let mut path = path.to_owned();
    for _ in 0..=MAX_PARENTS {
        let (package, second) = open(&path, by_name)?;
        let export = package
            .exports
            .iter()
            .find(|e| package.class_of(e) == Some(MATERIAL_CLASS))
            .ok_or_else(|| format!("{path} holds no material made from another"))?;
        let data = package
            .data(export, &second)
            .map_err(|e| format!("{path}: {e}"))?;
        let material = Material::parse(&package.names, data).map_err(|e| format!("{path}: {e}"))?;
        let file = |object: i32| package.package_of(object).and_then(|p| file_of(project, p));
        let set = COLOUR.iter().find_map(|name| {
            let parameter = material.textures.iter().find(|t| t.name == *name)?;
            Some((*name, file(parameter.texture)?))
        });
        if let Some((name, texture_path)) = set {
            let header =
                by_name(&texture_path).ok_or_else(|| format!("{texture_path} was not found"))?;
            let mut shown = show(&texture_path, &header, by_name)
                .map_err(|e| format!("{texture_path}: {e}"))?;
            // The alpha of a colour texture is a mask the shader reads,
            // not how see-through the surface is.
            for [_, _, _, alpha] in shown.rgba.as_chunks_mut::<4>().0 {
                *alpha = 255;
            }
            let (width, height) = (shown.mip.width, shown.mip.height);
            let said = format!("{name}: {texture_path}  {width}x{height}");
            let material = MeshMaterial {
                rgba: Some(shown.rgba),
                width,
                height,
            };
            return Ok((material, said));
        }
        path = file(material.parent).ok_or("it and what it is made from set no colour texture")?;
    }
    Err("the materials it is made from go on too long".into())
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
            continue;
        }
        if at >= MAX_MATERIALS {
            text.push_str("    not looked up\n");
            materials.push(unpainted);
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
            Ok((material, said)) => {
                text.push_str(&format!("    {said}\n"));
                materials.push(material);
            }
            Err(why) => {
                text.push_str(&format!("    not painted: {why}\n"));
                materials.push(unpainted);
            }
        }
    }

    // The game's axes are left-handed and the viewport's are not: Y runs
    // the other way.  `0.0 - y` keeps a zero from turning negative.
    let positions: Vec<[f32; 3]> = lod
        .positions
        .iter()
        .map(|[x, y, z]| [*x, 0.0 - *y, *z])
        .collect();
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
                blend: Default::default(),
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
