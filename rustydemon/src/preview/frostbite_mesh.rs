//! Frostbite MeshSet resources (Dragon Age: Inquisition).
//!
//! The resource describes the model; its vertices and indices are in a
//! chunk, or after the description when the resource's meta says so.  The
//! most detailed level goes to the 3D viewport, one batch per named
//! section.  Unnamed sections are the game's depth-only copies and are
//! left out.
//!
//! A mesh does not name its textures; the game's mesh variation databases
//! do (see [`rustydemon_frostbite::variation`]).  Each section is painted
//! with the colour texture its material wears there.

use std::sync::Arc;

use rustydemon_frostbite::{
    mesh::{Lod, MeshSet},
    texture::TextureHeader,
    MeshLook,
};
use rustydemon_lib::root::frostbite::{chunk_path, META_SUFFIX};

use super::{
    dds, ExportAction, Mesh3dCpu, MeshBatch, MeshMaterial, PreviewOutput, PreviewPlugin,
    SiblingFetcher,
};

/// What is known of the textures a mesh wears.
pub enum Look {
    /// The open game is not a Frostbite one.
    Unavailable,
    /// The game's variation databases are still being read.
    Indexing,
    /// No database dresses the mesh.
    NoneFound,
    Found(MeshLook),
    Failed(String),
}

/// Ask the open game what a mesh wears.
pub fn look_up(handler: Option<&rustydemon_lib::CascHandler>, mesh: &str) -> Look {
    match handler.and_then(rustydemon_lib::CascHandler::frostbite) {
        None => Look::Unavailable,
        Some(archive) if !archive.looks_indexed() => Look::Indexing,
        Some(archive) => match archive.mesh_look(mesh) {
            Ok(Some(look)) => Look::Found(look),
            Ok(None) => Look::NoneFound,
            Err(e) => Look::Failed(e.to_string()),
        },
    }
}

/// The slot that gives a material its colour: `Diffuse`, or one ending
/// `_Diffuse`, or failing those any diffuse slot that is not a tiling
/// cloth pattern.
fn colour_texture(slots: &[(String, String)]) -> Option<&str> {
    let pick = |wanted: &dyn Fn(&str) -> bool| {
        slots
            .iter()
            .find(|(slot, _)| wanted(slot))
            .map(|(_, texture)| texture.as_str())
    };
    pick(&|slot| slot == "Diffuse" || slot.ends_with("_Diffuse"))
        .or_else(|| pick(&|slot| slot.contains("Diffuse") && !slot.starts_with("Pattern")))
}

/// Read a texture asset's largest mip as pixels.
fn texture(name: &str, siblings: &SiblingFetcher<'_>) -> Result<MeshMaterial, String> {
    let res = (siblings.by_name)(&format!("{name}.Texture")).ok_or("its resource is missing")?;
    let header = TextureHeader::parse(&res).map_err(|e| e.to_string())?;
    let chunk = (siblings.by_name)(&chunk_path(&header.chunk)).ok_or("its pixels are missing")?;
    let img = dds::decode(&header.to_dds(&chunk).map_err(|e| e.to_string())?)?;
    Ok(MeshMaterial {
        rgba: Some(img.rgba),
        width: img.width,
        height: img.height,
    })
}

pub struct FrostbiteMeshPreview;

/// The game's up is Y, the viewport's is Z: a quarter turn about X.
fn stand_up(p: [f32; 3]) -> [f32; 3] {
    // `0.0 - z` keeps a zero from turning into a negative zero.
    [p[0], 0.0 - p[2], p[1]]
}

/// Vertices then indices of a level of detail, from wherever it keeps them.
fn lod_data(lod: &Lod, res: &[u8], siblings: &SiblingFetcher<'_>) -> Result<Vec<u8>, String> {
    if let Some(id) = &lod.chunk {
        let path = chunk_path(id);
        return (siblings.by_name)(&path)
            .ok_or_else(|| format!("its vertices are in {path}, which could not be read"));
    }
    match &lod.inline {
        Some(range) => Ok(res[range.clone()].to_vec()),
        None => Err("its vertices are kept inline, and the resource's meta was not found".into()),
    }
}

/// Give each batch the colour texture its section's material wears.
/// Returns what to say about it in the panel.
fn paint(
    mesh: &mut Mesh3dCpu,
    lod: &Lod,
    look: &MeshLook,
    siblings: &SiblingFetcher<'_>,
) -> String {
    let mut text = String::from("\nTextures:\n");
    let mut loaded: Vec<&str> = Vec::new();
    let named = lod.sections.iter().filter(|s| !s.name.is_empty());
    for (batch, section) in mesh.batches.iter_mut().zip(named) {
        let wears = usize::try_from(section.material_id)
            .ok()
            .and_then(|i| look.get(i))
            .and_then(|slots| colour_texture(slots));
        let Some(name) = wears else {
            text.push_str(&format!("  {:<24} none\n", section.name));
            continue;
        };
        if let Some(i) = loaded.iter().position(|have| *have == name) {
            batch.material_id = i as u32;
            text.push_str(&format!("  {:<24} {name}\n", section.name));
            continue;
        }
        match texture(name, siblings) {
            Ok(material) => {
                batch.material_id = loaded.len() as u32;
                loaded.push(name);
                mesh.materials.push(material);
                text.push_str(&format!("  {:<24} {name}\n", section.name));
            }
            Err(e) => text.push_str(&format!(
                "  {:<24} {name} could not be read: {e}\n",
                section.name
            )),
        }
    }
    text
}

fn cpu_mesh(lod: &Lod, data: &[u8]) -> Result<Mesh3dCpu, String> {
    let mut mesh = Mesh3dCpu {
        positions: Vec::new(),
        uvs: Vec::new(),
        indices: Vec::new(),
        bbox_min: [f32::MAX; 3],
        bbox_max: [f32::MIN; 3],
        batches: Vec::new(),
        materials: Vec::new(),
    };
    for s in lod.sections.iter().filter(|s| !s.name.is_empty()) {
        let positions = s.positions(data).map_err(|e| e.to_string())?;
        let uvs = s
            .uvs(data)
            .map_err(|e| e.to_string())?
            .unwrap_or_else(|| vec![[0.0; 2]; positions.len()]);
        let indices = lod.indices(s, data).map_err(|e| e.to_string())?;
        if let Some(bad) = indices.iter().find(|&&i| i as usize >= positions.len()) {
            return Err(format!(
                "section {} points at vertex {bad} of {}",
                s.name,
                positions.len()
            ));
        }
        let base = mesh.positions.len() as u32;
        mesh.batches.push(MeshBatch {
            start_index: mesh.indices.len() as u32,
            index_count: indices.len() as u32,
            material_id: u32::MAX,
            blend: Default::default(),
        });
        mesh.indices.extend(indices.iter().map(|i| i + base));
        mesh.positions.extend(positions.into_iter().map(stand_up));
        mesh.uvs.extend(uvs);
    }
    if mesh.positions.is_empty() {
        return Err("it has no named sections to draw".into());
    }
    for p in &mesh.positions {
        for k in 0..3 {
            mesh.bbox_min[k] = mesh.bbox_min[k].min(p[k]);
            mesh.bbox_max[k] = mesh.bbox_max[k].max(p[k]);
        }
    }
    Ok(mesh)
}

fn describe(set: &MeshSet) -> String {
    let mut text = format!(
        "Frostbite mesh\n\nName              {}\nKind              {:?}\nLevels of detail  {}\n",
        set.name,
        set.kind,
        set.lods.len()
    );
    if let Some(lod) = set.lods.first() {
        text.push_str("\nMost detailed level:\n");
        for s in lod.sections.iter().filter(|s| !s.name.is_empty()) {
            text.push_str(&format!(
                "  {:<24} {:>7} vertices {:>7} triangles\n",
                s.name, s.vertex_count, s.triangles
            ));
        }
    }
    text
}

impl PreviewPlugin for FrostbiteMeshPreview {
    fn name(&self) -> &str {
        "Frostbite mesh"
    }

    fn can_preview(&self, filename: &str, _data: &[u8]) -> bool {
        filename.ends_with(".MeshSet")
    }

    fn build(
        &self,
        filename: &str,
        data: &[u8],
        _ctx: &egui::Context,
        siblings: &SiblingFetcher<'_>,
    ) -> PreviewOutput {
        let mut out = PreviewOutput::new();
        let meta = (siblings.by_name)(&format!("{filename}{META_SUFFIX}")).unwrap_or_default();
        let set = match MeshSet::parse(data, &meta) {
            Ok(set) => set,
            Err(e) => {
                out.text = Some(format!("Frostbite mesh\n\nCould not read it: {e}"));
                return out;
            }
        };
        let mut text = describe(&set);
        let drawn = match set.lods.first() {
            Some(lod) => lod_data(lod, data, siblings).and_then(|d| cpu_mesh(lod, &d)),
            None => Err("it has no levels of detail".into()),
        };
        match drawn {
            Ok(mut mesh) => {
                // The mesh's asset has the resource's name.
                let look = (siblings.frostbite_look)(
                    filename.strip_suffix(".MeshSet").unwrap_or(filename),
                );
                match (&look, set.lods.first()) {
                    (Look::Found(look), Some(lod)) => {
                        text.push_str(&paint(&mut mesh, lod, look, siblings));
                    }
                    (Look::Indexing, _) => text.push_str(
                        "\nTextures: the game's texture assignments are still being indexed. \
                         Select the file again in a few seconds.\n",
                    ),
                    (Look::NoneFound, _) => {
                        text.push_str("\nTextures: no variation database dresses this mesh.\n");
                    }
                    (Look::Failed(e), _) => {
                        text.push_str(&format!("\nTextures: could not be looked up: {e}\n"));
                    }
                    _ => {}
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
}
