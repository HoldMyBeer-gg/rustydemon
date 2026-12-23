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
//! with the colour texture its material wears there, coloured the way
//! its kind of material is: outfits through their tint mask, hair and
//! lashes by their colour parameter (see [`rustydemon_frostbite::shade`]).

use std::sync::Arc;

use rustydemon_frostbite::{
    material,
    mesh::{Lod, MeshSet},
    shade::{self, Pixels},
    texture::TextureHeader,
    MaterialWear, MeshLook,
};
use rustydemon_lib::root::frostbite::{chunk_path, META_SUFFIX};

use super::{
    dds, Blend, ExportAction, Mesh3dCpu, MeshBatch, MeshMaterial, PreviewOutput, PreviewPlugin,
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

/// The eye textures every head shares; a head's materials name none.
const EYE_DIFFUSE: &str = "da3/actors/baseheads/textures/eye/uh_eye_d";
const EYE_MASK: &str = "da3/actors/baseheads/textures/eye/uh_eye_t";

/// How one material's colour is made.
#[derive(Debug, PartialEq)]
enum Recipe<'a> {
    /// The texture as painted.
    Plain(&'a str),
    /// An outfit: pale paint coloured through a mask.
    Tinted {
        diffuse: &'a str,
        mask: &'a str,
        colours: [[f32; 3]; 3],
    },
    Hair {
        diffuse: &'a str,
        colour: [f32; 3],
    },
    Lash {
        diffuse: &'a str,
        colour: [f32; 3],
    },
    Eye {
        colour: [f32; 3],
    },
}

impl Recipe<'_> {
    fn blend(&self) -> Blend {
        match self {
            Recipe::Hair { .. } => Blend::AlphaKey,
            Recipe::Lash { .. } => Blend::Alpha,
            _ => Blend::Opaque,
        }
    }

    /// The texture it starts from, and a word on what is done to it.
    fn said(&self) -> (&str, &'static str) {
        match self {
            Recipe::Plain(d) => (d, ""),
            Recipe::Tinted { diffuse, .. } => (diffuse, ", tinted"),
            Recipe::Hair { diffuse, .. } => (diffuse, ", hair colour"),
            Recipe::Lash { diffuse, .. } => (diffuse, ", lash colour"),
            Recipe::Eye { .. } => (EYE_DIFFUSE, ", eye colour"),
        }
    }
}

/// Pick how to colour a material from the slots and parameters it has.
fn recipe(wear: &MaterialWear) -> Option<Recipe<'_>> {
    let slot = |name: &str| {
        wear.textures
            .iter()
            .find(|(slot, _)| slot == name)
            .map(|(_, texture)| texture.as_str())
    };
    let colour = |name: &str| material::find(&wear.vectors, name).map(|v| [v[0], v[1], v[2]]);
    if let (Some(diffuse), Some(colour)) = (slot("HairCardDiffuse"), colour("hairColor")) {
        return Some(Recipe::Hair { diffuse, colour });
    }
    if let (Some(diffuse), Some(colour)) = (slot("EyeLashDiffuse"), colour("LashColor")) {
        return Some(Recipe::Lash { diffuse, colour });
    }
    // The colour slot is `Diffuse`, or one ending `_Diffuse`, or failing
    // those any diffuse slot that is not a tiling cloth pattern.
    let pick = |wanted: &dyn Fn(&str) -> bool| {
        wear.textures
            .iter()
            .find(|(slot, _)| wanted(slot))
            .map(|(_, texture)| texture.as_str())
    };
    let diffuse = pick(&|slot| slot == "Diffuse" || slot.ends_with("_Diffuse"))
        .or_else(|| pick(&|slot| slot.contains("Diffuse") && !slot.starts_with("Pattern")));
    let Some(diffuse) = diffuse else {
        // An eye names no textures, only its colours.
        return colour("TintMid").map(|colour| Recipe::Eye { colour });
    };
    match (slot("Tint"), colour("TintColor1")) {
        (Some(mask), Some(first)) => Some(Recipe::Tinted {
            diffuse,
            mask,
            colours: [
                first,
                colour("TintColor2").unwrap_or([1.0; 3]),
                colour("TintColor3").unwrap_or([1.0; 3]),
            ],
        }),
        _ => Some(Recipe::Plain(diffuse)),
    }
}

/// Read a texture asset's largest mip as pixels.
fn pixels(name: &str, siblings: &SiblingFetcher<'_>) -> Result<Pixels, String> {
    let missing = |what: &str| format!("{name} could not be read: {what}");
    let res = (siblings.by_name)(&format!("{name}.Texture"))
        .ok_or_else(|| missing("its resource is missing"))?;
    let header = TextureHeader::parse(&res).map_err(|e| missing(&e.to_string()))?;
    let chunk = (siblings.by_name)(&chunk_path(&header.chunk))
        .ok_or_else(|| missing("its pixels are missing"))?;
    let file = header.to_dds(&chunk).map_err(|e| missing(&e.to_string()))?;
    let img = dds::decode(&file).map_err(|e| missing(&e))?;
    Ok(Pixels {
        width: img.width,
        height: img.height,
        rgba: img.rgba,
    })
}

/// Make a material's colour texture by its recipe.
fn cook(recipe: &Recipe<'_>, siblings: &SiblingFetcher<'_>) -> Result<MeshMaterial, String> {
    let mut out = pixels(recipe.said().0, siblings)?;
    match recipe {
        Recipe::Plain(_) => {}
        Recipe::Tinted { mask, colours, .. } => {
            shade::tint(&mut out, &pixels(mask, siblings)?, *colours);
        }
        Recipe::Hair { colour, .. } => shade::hair(&mut out, *colour),
        Recipe::Lash { colour, .. } => shade::lash(&mut out, *colour),
        Recipe::Eye { colour } => shade::eye(&mut out, &pixels(EYE_MASK, siblings)?, *colour),
    }
    Ok(MeshMaterial {
        rgba: Some(out.rgba),
        width: out.width,
        height: out.height,
    })
}

pub struct FrostbiteMeshPreview;

/// Turn a point from the game's axes to the viewport's.  The game's up is
/// Y and the viewport's is Z; a figure faces the game's +Z, and is turned
/// to face the viewport's +Y, where the camera starts.  Two quarter and
/// half turns, so nothing is mirrored.
pub(super) fn stand_up(p: [f32; 3]) -> [f32; 3] {
    // `0.0 - x` keeps a zero from turning into a negative zero.
    [0.0 - p[0], p[2], p[1]]
}

/// Vertices then indices of a level of detail, from wherever it keeps them.
fn lod_data(lod: &Lod, res: &[u8], siblings: &SiblingFetcher<'_>) -> Result<Vec<u8>, String> {
    if let Some(id) = &lod.chunk {
        let path = chunk_path(id);
        return (siblings.by_name)(&path)
            .ok_or_else(|| format!("its vertices are in {path}, which could not be read"));
    }
    match &lod.inline {
        Some(range) => inline_bytes(res, range),
        None => Err("its vertices are kept inline, and the resource's meta was not found".into()),
    }
}

/// The part of a resource a level keeps its own data in.  The range comes
/// from the file, so it may point past the end.
pub(super) fn inline_bytes(res: &[u8], range: &std::ops::Range<usize>) -> Result<Vec<u8>, String> {
    res.get(range.clone())
        .map(<[u8]>::to_vec)
        .ok_or_else(|| "its vertices are kept inline, past the end of the resource".to_string())
}

/// Give each batch the colour its section's material wears.  Returns what
/// to say about it in the panel.
fn paint(
    mesh: &mut Mesh3dCpu,
    lod: &Lod,
    look: &MeshLook,
    siblings: &SiblingFetcher<'_>,
) -> String {
    let mut text = String::from("\nTextures:\n");
    let mut cooked: Vec<Recipe<'_>> = Vec::new();
    let named = lod.sections.iter().filter(|s| !s.name.is_empty());
    for (batch, section) in mesh.batches.iter_mut().zip(named) {
        let wears = usize::try_from(section.material_id)
            .ok()
            .and_then(|i| look.get(i))
            .and_then(recipe);
        let Some(recipe) = wears else {
            text.push_str(&format!("  {:<24} none\n", section.name));
            continue;
        };
        let (texture, how) = recipe.said();
        let line = format!("  {:<24} {texture}{how}\n", section.name);
        batch.blend = recipe.blend();
        if let Some(i) = cooked.iter().position(|have| *have == recipe) {
            batch.material_id = i as u32;
            text.push_str(&line);
            continue;
        }
        match cook(&recipe, siblings) {
            Ok(material) => {
                batch.material_id = cooked.len() as u32;
                cooked.push(recipe);
                mesh.materials.push(material);
                text.push_str(&line);
            }
            Err(e) => {
                batch.blend = Blend::Opaque;
                text.push_str(&format!("  {:<24} {e}\n", section.name));
            }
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
        mesh.indices
            .extend(indices.iter().map(|i| i.saturating_add(base)));
        mesh.positions.extend(positions.into_iter().map(stand_up));
        mesh.uvs.extend(uvs);
    }
    if mesh.positions.is_empty() {
        return Err("it has no named sections to draw".into());
    }
    let (mut low, mut high) = (mesh.bbox_min, mesh.bbox_max);
    for p in &mesh.positions {
        for ((lo, hi), v) in low.iter_mut().zip(high.iter_mut()).zip(p.iter()) {
            *lo = lo.min(*v);
            *hi = hi.max(*v);
        }
    }
    mesh.bbox_min = low;
    mesh.bbox_max = high;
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

    fn family(&self) -> super::Family {
        super::Family::Frostbite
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
