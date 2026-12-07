//! Frostbite MeshSet resources (Dragon Age: Inquisition).
//!
//! The resource describes the model; its vertices and indices are in a
//! chunk, or after the description when the resource's meta says so.  The
//! most detailed level goes to the 3D viewport, one batch per named
//! section.  Unnamed sections are the game's depth-only copies and are
//! left out.

use std::sync::Arc;

use rustydemon_frostbite::mesh::{Lod, MeshSet};
use rustydemon_lib::root::frostbite::{chunk_path, META_SUFFIX};

use super::{ExportAction, Mesh3dCpu, MeshBatch, PreviewOutput, PreviewPlugin, SiblingFetcher};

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
            Ok(mesh) => {
                let cpu = Arc::new(mesh);
                let for_obj = Arc::clone(&cpu);
                out.extra_exports.push(ExportAction {
                    label: "Export As OBJ",
                    default_extension: "obj",
                    filter_name: "Wavefront OBJ",
                    build: Arc::new(move |_raw, _path| Ok(super::encode_obj(&for_obj))),
                });
                out.mesh3d = Some(cpu);
            }
            Err(e) => text.push_str(&format!("\nCould not draw it: {e}\n")),
        }
        out.text = Some(text);
        out
    }
}
