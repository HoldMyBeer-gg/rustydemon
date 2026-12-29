//! Viewer for the models of Star Wars: The Old Republic.
//!
//! The game calls them `.gr2`, but they are BioWare's own format, which
//! starts `GAWB`.  A model names its materials; each is a `.mat` beside
//! the shaders whose `DiffuseMap` input names the texture drawn here.

// What a model says about itself is checked before it is used.
#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)
)]

use std::sync::Arc;

use rustydemon_gawb::{Mesh, Model};

use super::{
    dds, frostbite_mesh::stand_up, ExportAction, Mesh3dCpu, MeshBatch, MeshMaterial, PreviewOutput,
    PreviewPlugin, SiblingFetcher,
};

#[cfg(test)]
#[path = "gawb_tests.rs"]
mod tests;

pub struct GawbPreview;

const MAGIC: &[u8] = b"GAWB";
/// The most materials of one model that are looked up.  A character part
/// has a handful.
const MAX_MATERIALS: usize = 64;
/// The most of the manifest's materials tried for one of the model's.
const MAX_WORN_TRIED: usize = 4;

/// Whether a mesh has a texture coordinate for every vertex.
fn textured(mesh: &Mesh) -> bool {
    !mesh.positions.is_empty() && mesh.uvs.len() == mesh.positions.len()
}

/// The batches of one mesh, whose indices start at `start` in the joined
/// list: one for each piece that lies within the mesh, or one for the whole
/// mesh when it has none.
fn batches(mesh: &Mesh, start: u32, materials: usize) -> Vec<MeshBatch> {
    let whole = u32::try_from(mesh.indices.len()).unwrap_or(u32::MAX);
    let mut out = Vec::new();
    for piece in &mesh.pieces {
        let Some(first) = piece.first_face.checked_mul(3) else {
            continue;
        };
        let Some(count) = piece.face_count.checked_mul(3) else {
            continue;
        };
        let within = first.checked_add(count).is_some_and(|end| end <= whole);
        let Some(start_index) = start.checked_add(first) else {
            continue;
        };
        if count == 0 || !within {
            continue;
        }
        let known = usize::try_from(piece.material).is_ok_and(|m| m < materials);
        out.push(MeshBatch {
            start_index,
            index_count: count,
            material_id: if known { piece.material } else { u32::MAX },
            blend: Default::default(),
        });
    }
    if out.is_empty() {
        out.push(MeshBatch {
            start_index: start,
            index_count: whole,
            material_id: u32::MAX,
            blend: Default::default(),
        });
    }
    out
}

/// The model as one mesh for the viewport.  A mesh of positions alone is
/// there to collide with, and is left out when the model has others.
fn cpu_mesh(model: &Model) -> Result<Mesh3dCpu, String> {
    let any_textured = model.meshes.iter().any(textured);
    let mut cpu = Mesh3dCpu {
        positions: Vec::new(),
        uvs: Vec::new(),
        indices: Vec::new(),
        bbox_min: [f32::MAX; 3],
        bbox_max: [f32::MIN; 3],
        batches: Vec::new(),
        materials: Vec::new(),
    };
    for mesh in &model.meshes {
        if mesh.positions.is_empty() || mesh.indices.is_empty() || (any_textured && !textured(mesh))
        {
            continue;
        }
        let count = mesh.positions.len();
        if let Some(bad) = mesh
            .indices
            .iter()
            .find(|&&i| usize::try_from(i).map_or(true, |i| i >= count))
        {
            return Err(format!(
                "mesh {} points at vertex {bad} of {count}",
                mesh.name
            ));
        }
        let too_big = || "it has more vertices than can be drawn".to_owned();
        let base = u32::try_from(cpu.positions.len()).map_err(|_| too_big())?;
        let start = u32::try_from(cpu.indices.len()).map_err(|_| too_big())?;
        cpu.batches
            .extend(batches(mesh, start, model.materials.len()));
        cpu.indices
            .extend(mesh.indices.iter().map(|&i| base.saturating_add(i)));
        cpu.positions
            .extend(mesh.positions.iter().copied().map(stand_up));
        if textured(mesh) {
            cpu.uvs.extend(&mesh.uvs);
        } else {
            cpu.uvs.resize(cpu.positions.len(), [0.0; 2]);
        }
    }
    if cpu.positions.is_empty() {
        return Err("it has no meshes to draw".into());
    }
    let (mut low, mut high) = (cpu.bbox_min, cpu.bbox_max);
    for p in &cpu.positions {
        for ((lo, hi), v) in low.iter_mut().zip(high.iter_mut()).zip(p.iter()) {
            *lo = lo.min(*v);
            *hi = hi.max(*v);
        }
    }
    cpu.bbox_min = low;
    cpu.bbox_max = high;
    Ok(cpu)
}

/// The materials the manifest of a model's kind of art lists for it, the
/// one it starts with first.  Empty for a file listed by hash, which has
/// no path to look up.
fn worn(filename: &str, by_name: &dyn Fn(&str) -> Option<Vec<u8>>) -> Vec<String> {
    let Some(slot) = rustydemon_myp::slot_of(filename) else {
        return Vec::new();
    };
    match by_name(&rustydemon_myp::manifest_path(slot)) {
        Some(manifest) => rustydemon_myp::manifest_materials(&manifest, filename),
        None => Vec::new(),
    }
}

/// Materials in the order to try them for a model: one cut for the other
/// sex goes last.  A body type in the model's name tells its sex, `bfn`
/// female and `bmn` male; a material's ends `_f`, `_m` or `_u` for both.
fn in_order(filename: &str, materials: &[String]) -> Vec<String> {
    let name = filename.to_ascii_lowercase();
    let other = if name.contains("_bf") {
        "_m.mat"
    } else if name.contains("_bm") {
        "_f.mat"
    } else {
        return materials.to_vec();
    };
    let (last, first): (Vec<String>, Vec<String>) = materials
        .iter()
        .cloned()
        .partition(|m| m.to_ascii_lowercase().ends_with(other));
    first.into_iter().chain(last).collect()
}

/// The diffuse texture of the material kept at `material`, and where the
/// texture is kept.
fn texture_at(
    material: &str,
    by_name: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Result<(MeshMaterial, String), String> {
    let text = by_name(material).ok_or_else(|| "its material file was not found".to_owned())?;
    let path = rustydemon_myp::material_texture(&text, "DiffuseMap")
        .ok_or_else(|| "its material names no diffuse texture".to_owned())?;
    let data = by_name(&path).ok_or_else(|| format!("{path} was not found"))?;
    let mut image = dds::decode(&data).map_err(|e| format!("{path}: {e}"))?;
    // The alpha of these textures is a mask the shader reads, not how
    // see-through the surface is.
    for [_, _, _, alpha] in image.rgba.as_chunks_mut::<4>().0 {
        *alpha = 255;
    }
    let material = MeshMaterial {
        rgba: Some(image.rgba),
        width: image.width,
        height: image.height,
    };
    Ok((material, path))
}

/// The texture for a material a model names.  A name of its own is looked
/// up first; `default` and the like are stand-ins, and what the manifest
/// lists (`worn`) comes before them.
fn texture(
    name: &str,
    worn: &[String],
    by_name: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> Result<(MeshMaterial, String), String> {
    let own = rustydemon_myp::material_path(name);
    let listed = worn.iter().take(MAX_WORN_TRIED).cloned();
    let stand_in = name.to_ascii_lowercase().starts_with("default");
    let candidates: Vec<String> = if stand_in {
        listed.chain(own).collect()
    } else {
        own.into_iter().chain(listed).collect()
    };
    let mut why = None;
    for material in &candidates {
        match texture_at(material, by_name) {
            Ok(found) => return Ok(found),
            Err(e) => {
                why.get_or_insert(e);
            }
        }
    }
    Err(why.unwrap_or_else(|| "not a name a material file has".to_owned()))
}

/// A material for each name, in order, and what was found for each.  One
/// that cannot be painted keeps its place, since batches count by position.
fn paint(
    names: &[String],
    worn: &[String],
    by_name: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> (Vec<MeshMaterial>, String) {
    let unpainted = || MeshMaterial {
        rgba: None,
        width: 0,
        height: 0,
    };
    let mut said = String::new();
    let mut materials = Vec::new();
    for (at, name) in names.iter().enumerate() {
        if at >= MAX_MATERIALS {
            materials.push(unpainted());
            continue;
        }
        match texture(name, worn, by_name) {
            Ok((material, path)) => {
                said.push_str(&format!(
                    "  {name}\n    {path}  {}x{}\n",
                    material.width, material.height
                ));
                materials.push(material);
            }
            Err(why) => {
                said.push_str(&format!("  {name}\n    not painted: {why}\n"));
                materials.push(unpainted());
            }
        }
    }
    if names.len() > MAX_MATERIALS {
        said.push_str(&format!(
            "  and {} more, not looked up\n",
            names.len().saturating_sub(MAX_MATERIALS)
        ));
    }
    (materials, said)
}

fn describe(model: &Model) -> String {
    let mut text = format!(
        "Star Wars: The Old Republic model\n\nVersion  {}.{}\nKind     {:?}\n\nMeshes:\n",
        model.version.0, model.version.1, model.kind
    );
    for mesh in &model.meshes {
        text.push_str(&format!(
            "  {:<32} {:>6} vertices {:>6} triangles{}\n",
            mesh.name,
            mesh.positions.len(),
            mesh.indices.len().checked_div(3).unwrap_or(0),
            if textured(mesh) {
                ""
            } else {
                "  (no texture coordinates)"
            }
        ));
    }
    if model.meshes.is_empty() {
        text.push_str("  none\n");
    }
    text
}

/// The preview of a model's bytes, reading its manifest, materials and
/// textures through `by_name`.
fn build_with(
    filename: &str,
    data: &[u8],
    by_name: &dyn Fn(&str) -> Option<Vec<u8>>,
) -> PreviewOutput {
    let mut out = PreviewOutput::new();
    let model = match rustydemon_gawb::parse(data) {
        Ok(model) => model,
        Err(e) => {
            out.text = Some(format!(
                "Star Wars: The Old Republic model\n\nCould not read it: {e}"
            ));
            return out;
        }
    };
    let mut text = describe(&model);
    match cpu_mesh(&model) {
        Ok(mut mesh) => {
            let worn = in_order(filename, &worn(filename, by_name));
            let (materials, said) = paint(&model.materials, &worn, by_name);
            mesh.materials = materials;
            if !said.is_empty() {
                text.push_str("\nMaterials:\n");
                text.push_str(&said);
            }
            let cpu = Arc::new(mesh);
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
                    build: Arc::new(move |_raw, path| {
                        super::encode_obj_with_materials(&for_mtl, path)
                    }),
                });
            }
            out.mesh3d = Some(cpu);
        }
        Err(e) => text.push_str(&format!("\nCould not draw it: {e}\n")),
    }
    out.text = Some(text);
    out
}

impl PreviewPlugin for GawbPreview {
    fn name(&self) -> &str {
        "The Old Republic model"
    }

    fn family(&self) -> super::Family {
        super::Family::OldRepublic
    }

    /// By content: most of the game's files are listed by hash, with no
    /// extension to go by.
    fn can_preview(&self, _filename: &str, data: &[u8]) -> bool {
        data.starts_with(MAGIC)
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
