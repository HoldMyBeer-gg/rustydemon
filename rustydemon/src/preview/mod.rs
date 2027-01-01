//! Preview plug-in architecture.
//!
//! Each file format that wants a richer view than the default hex dump
//! implements [`PreviewPlugin`].  Plugins are consulted in priority order
//! by [`poll_background`](crate::app::CascExplorerApp::poll_background);
//! the first one whose [`can_preview`](PreviewPlugin::can_preview) returns
//! `true` takes ownership of the selection.
//!
//! This mirrors the existing [`deep_search`](crate::deep_search) plug-in
//! pattern so users can port one new format by dropping a module under
//! `preview/` and adding one line to [`registry`].

pub mod adt;
pub mod adt_lite;
pub mod audio;
pub mod blp;
pub mod bodies;
pub mod character;
pub mod creature_skins;
pub mod d3_ani;
#[cfg(test)]
mod d3_ani_tests;
pub mod d3_app;
#[cfg(test)]
mod d3_app_tests;
pub mod d3_stl;
#[cfg(test)]
mod d3_stl_tests;
pub mod d3_tex;
#[cfg(test)]
mod d3_tex_tests;
pub mod db2;
pub mod db_defs;
pub mod db_preview;
pub mod db_table;
pub mod dds;
#[cfg(test)]
mod dds_tests;
pub mod frostbite_mesh;
#[cfg(test)]
mod frostbite_mesh_tests;
pub mod frostbite_tex;
#[cfg(test)]
mod frostbite_tex_tests;
mod gawb;
pub mod gear;
pub mod geosets;
pub mod glossary;
pub mod gltf;
#[cfg(test)]
mod gltf_tests;
pub mod grp;
pub mod grp_format;
pub mod item_sets;
pub mod m2;
pub mod m2_anim;
pub mod m2_anim_names;
mod m2_anim_names_table;
#[cfg(test)]
mod m2_anim_names_tests;
#[cfg(test)]
mod m2_anim_tests;
pub mod m2_lite;
pub mod m2_rig;
#[cfg(test)]
mod m2_rig_tests;
pub mod m3;
#[cfg(test)]
mod m3_tests;
pub mod mdx;
#[cfg(test)]
mod mdx_tests;
pub mod messiah;
pub mod model3d;
pub mod model_d2r;
#[cfg(test)]
mod obj_export_tests;
pub mod pcx;
pub mod pow;
pub mod tex;
pub mod text;
pub mod texture;
pub mod unreal_anim;
#[cfg(test)]
mod unreal_anim_tests;
pub mod unreal_mesh;
#[cfg(test)]
mod unreal_mesh_tests;
pub mod unreal_tex;
#[cfg(test)]
mod unreal_tex_tests;
pub mod vid;
#[cfg(test)]
mod viewers_tests;
pub mod web_page;
#[cfg(test)]
mod web_page_tests;

use std::sync::Arc;

/// Closure type used by [`ExportAction::build`] to transform the original
/// file bytes into the exported representation (e.g. PNG, BK2).
///
/// The second argument is the output path chosen by the user. Most
/// exporters ignore it, but multi-file exports (OBJ+MTL+textures)
/// use it to derive sibling file paths.
pub type ExportBuilder =
    Arc<dyn Fn(&[u8], &std::path::Path) -> Result<Vec<u8>, String> + Send + Sync>;

/// Output produced by a preview plugin for one selected file.
///
/// All fields are optional: a minimalist plugin might only fill in
/// `text`, while a texture plugin fills in `texture` + `texture_pixels`
/// and adds an "Export As PNG" action.  The UI renders whichever fields
/// are present, in a fixed order, so plugins never have to think about
/// layout.
pub struct PreviewOutput {
    /// A human-readable text block (shown in a monospace scroll view).
    /// Used for text-like files and format summaries.
    pub text: Option<String>,
    /// GPU-side texture handle for inline image rendering.
    pub texture: Option<egui::TextureHandle>,
    /// CPU-side RGBA pixels + `(width, height)` kept so texture-based
    /// formats can be re-exported to PNG without re-decoding.
    pub texture_pixels: Option<(Vec<u8>, u32, u32)>,
    /// Extra export buttons beyond the baseline `Export Raw`.
    pub extra_exports: Vec<ExportAction>,
    /// Indexed CPU-side mesh for the wgpu 3D viewport. When present, the
    /// preview pane allocates an inline 3D rect and feeds this to
    /// [`crate::viewport3d::paint_mesh`].
    pub mesh3d: Option<Arc<Mesh3dCpu>>,
    /// Alternative meshes of the same file to choose between, such as a
    /// model's looks. When present the pane shows a dropdown and draws the
    /// chosen one in place of `mesh3d`.
    pub variants: Option<MeshVariants>,
    /// A data table to show as rows and columns.
    pub table: Option<db_table::TableView>,
    /// Whether the model is a character body, which armour can be put on.
    pub wearable: bool,
}

/// Builds the mesh of one variant, by its place in [`MeshVariants::names`].
pub type VariantBuilder = Arc<dyn Fn(usize) -> Arc<Mesh3dCpu> + Send + Sync>;

/// A file's alternative meshes. Each is built when first chosen, since a
/// character can have dozens and every one carries its textures.
pub struct MeshVariants {
    /// What the choice is called in the pane ("Look").
    pub label: &'static str,
    pub names: Vec<String>,
    /// The chosen variant. Shared with export actions, so an export writes
    /// what the pane shows.
    pub selected: Arc<std::sync::atomic::AtomicUsize>,
    make: VariantBuilder,
    shown: std::sync::Mutex<Option<(usize, Arc<Mesh3dCpu>)>>,
}

impl MeshVariants {
    pub fn new(
        label: &'static str,
        names: Vec<String>,
        selected: Arc<std::sync::atomic::AtomicUsize>,
        make: VariantBuilder,
    ) -> Self {
        Self {
            label,
            names,
            selected,
            make,
            shown: std::sync::Mutex::new(None),
        }
    }

    /// The chosen variant's place in `names`.
    pub fn chosen(&self) -> usize {
        let k = self.selected.load(std::sync::atomic::Ordering::Relaxed);
        k.min(self.names.len().saturating_sub(1))
    }

    pub fn choose(&self, k: usize) {
        self.selected.store(k, std::sync::atomic::Ordering::Relaxed);
    }

    /// The chosen variant's mesh, built on first use and kept until the
    /// choice changes.
    pub fn mesh(&self) -> Arc<Mesh3dCpu> {
        let k = self.chosen();
        let mut shown = self.shown.lock().unwrap_or_else(|e| e.into_inner());
        match shown.as_ref() {
            Some((have, mesh)) if *have == k => Arc::clone(mesh),
            _ => {
                let mesh = (self.make)(k);
                *shown = Some((k, Arc::clone(&mesh)));
                mesh
            }
        }
    }
}

/// CPU-side indexed mesh handed from a preview plugin to the 3D viewport.
/// Geometry + UVs + per-batch material indices + decoded textures.
pub struct Mesh3dCpu {
    pub positions: Vec<[f32; 3]>,
    /// One UV per vertex, laid out parallel to `positions`. Filled with
    /// zeros if the source format doesn't carry texture coordinates.
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
    /// Index ranges for separately-textured draws. Each batch covers
    /// `indices[start_index .. start_index + index_count]` and references
    /// a material slot by index into `materials` (or `u32::MAX` for
    /// "no material: use fallback texture").
    pub batches: Vec<MeshBatch>,
    /// Decoded materials in the order referenced by `MeshBatch::material_id`.
    /// Empty when the source had no material info (e.g. a single group
    /// file viewed without its root); the renderer falls back to flat
    /// per-batch hash colours in that case.
    pub materials: Vec<MeshMaterial>,
}

#[derive(Clone, Copy)]
pub struct MeshBatch {
    pub start_index: u32,
    pub index_count: u32,
    pub material_id: u32,
    pub blend: Blend,
}

impl MeshBatch {
    /// The indices this batch draws, when all of them are in a buffer of
    /// `len`. Batches come from the file and may name indices that are not
    /// there.
    pub fn range_in(&self, len: usize) -> Option<std::ops::Range<usize>> {
        let start = self.start_index as usize;
        let end = start.checked_add(self.index_count as usize)?;
        (end <= len).then_some(start..end)
    }
}

/// How a batch is laid over what is already drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blend {
    /// Solid; texture alpha is ignored.
    #[default]
    Opaque,
    /// Solid, with texels below half alpha cut out.
    AlphaKey,
    /// Mixed in by texture alpha.
    Alpha,
    /// Added to what is behind, ignoring alpha (glows).
    Add,
    /// Added to what is behind, scaled by alpha.
    AddAlpha,
    /// Multiplies what is behind (shadows, tints).
    Mod,
    /// Multiplies what is behind, doubled.
    Mod2x,
}

/// CPU-side decoded texture for one material. RGBA8, ready to upload.
/// `None` rgba means "decode failed, use fallback".
pub struct MeshMaterial {
    pub rgba: Option<Vec<u8>>,
    pub width: u32,
    pub height: u32,
}

impl PreviewOutput {
    /// Construct an empty output that a plugin can fill in.
    pub fn new() -> Self {
        Self {
            text: None,
            texture: None,
            texture_pixels: None,
            extra_exports: vec![],
            mesh3d: None,
            variants: None,
            table: None,
            wearable: false,
        }
    }

    /// Plugins call this to register an extra export button.
    #[allow(dead_code)] // Convenience builder; not all plugins use it.
    pub fn add_export(mut self, action: ExportAction) -> Self {
        self.extra_exports.push(action);
        self
    }
}

/// A single export-button row registered by a plugin.
///
/// The UI wires the button label to a file dialog with the given
/// filter and then calls `build` to produce the bytes to write.
#[derive(Clone)]
pub struct ExportAction {
    pub label: &'static str,
    pub default_extension: &'static str,
    pub filter_name: &'static str,
    /// Closure that takes the original file bytes and returns the
    /// transformed bytes to write.  For lossless exports (`Export Raw`)
    /// this is the identity function; for texture exports it re-encodes
    /// to PNG; for `.vid` → `.bk2` it strips the 128-byte header.
    pub build: ExportBuilder,
}

/// Bundle of closures plugins can call to fetch sibling files from the
/// open archive. Two lookup paths because modern WoW (Legion+) uses
/// FileDataIDs rather than virtual paths for things like WMO group
/// references; older formats still resolve by name.
pub struct SiblingFetcher<'a> {
    pub by_name: &'a dyn Fn(&str) -> Option<Vec<u8>>,
    pub by_fdid: &'a dyn Fn(u32) -> Option<Vec<u8>>,
    /// D4 texture descriptor lookup by display path. Returns `None` for
    /// non-D4 archives or when the descriptor table couldn't be loaded.
    pub texture_info:
        &'a dyn Fn(&str) -> Option<rustydemon_lib::root::d4_texture::TextureDescriptor>,
    /// FileDataIDs of the "monster skin" textures (slots 1 to 3, 0 for
    /// none) that the game's creature tables give the file being previewed.
    /// `None` when it is not a creature model or the tables are unreadable.
    pub monster_skins: &'a dyn Fn() -> Option<[u32; 3]>,
    /// The default look of the player character whose body the file being
    /// previewed is: the textures to paint and the model parts to show.
    /// `Ok(None)` when it is not a character body; `Err` says which of the
    /// game's tables could not be used.
    pub character: &'a dyn Fn() -> Result<Option<character::Look>, String>,
    /// Diablo Immortal's resource registry, for previews that follow a
    /// mesh to its materials and textures. `None` for other games.
    pub messiah_repo: &'a dyn Fn() -> Option<Arc<rustydemon_messiah::repository::Repository>>,
    /// The textures a Frostbite mesh wears, by the mesh's asset name.
    pub frostbite_look: &'a dyn Fn(&str) -> frostbite_mesh::Look,
}

/// The engine a viewer's format belongs to.  The viewer dropdown offers
/// a game the viewers of its own engine and the general ones.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// A format any game may carry: plain text, sound, common pictures.
    Any,
    /// Blizzard's own games.  One game's format can turn up in another,
    /// so they are offered together.
    Blizzard,
    /// Diablo Immortal's engine.
    Messiah,
    /// Dragon Age: Inquisition's engine.
    Frostbite,
    /// Star Wars: The Old Republic.
    OldRepublic,
    /// Games on Unreal Engine.
    Unreal,
}

impl Family {
    pub fn of(game: rustydemon_lib::GameType) -> Self {
        match game {
            rustydemon_lib::GameType::Anbs => Family::Messiah,
            rustydemon_lib::GameType::DragonAgeInquisition => Family::Frostbite,
            rustydemon_lib::GameType::OldRepublic => Family::OldRepublic,
            rustydemon_lib::GameType::Unreal => Family::Unreal,
            _ => Family::Blizzard,
        }
    }
}

/// Plug-in interface for format-specific preview panels.
///
/// Implementers go under `src/preview/` and register themselves in
/// [`registry`].  Keep `can_preview` cheap. It runs on every file load.
pub trait PreviewPlugin: Send + Sync {
    /// Human-readable name (e.g. `".blp texture"`).  Used in debug output
    /// and future plugin-management UI.
    #[allow(dead_code)]
    fn name(&self) -> &str;

    /// The engine the format belongs to.
    fn family(&self) -> Family {
        Family::Blizzard
    }

    /// Return `true` if this plugin should handle the given file.
    ///
    /// Plugins may check the filename, the data, or both.  Returning
    /// `false` lets lower-priority plugins (or the hex-dump fallback)
    /// take over.
    fn can_preview(&self, filename: &str, data: &[u8]) -> bool;

    /// Build the preview output.  Called only after `can_preview`
    /// returns `true` for the same `(filename, data)` pair.
    ///
    /// `ctx` is provided for plugins that need to upload GPU textures.
    /// `fetch_sibling` lets the plugin pull related files out of the
    /// open archive, e.g. a WMO root loading its group files. Most
    /// plugins ignore it.
    fn build(
        &self,
        filename: &str,
        data: &[u8],
        ctx: &egui::Context,
        siblings: &SiblingFetcher<'_>,
    ) -> PreviewOutput;
}

/// All registered preview plug-ins, in priority order.
///
/// The first plugin whose `can_preview` returns `true` wins.  Add a new
/// plugin here after dropping its module into `src/preview/`.
pub fn registry() -> Vec<Box<dyn PreviewPlugin>> {
    vec![
        // Texture-bearing formats come first. They short-circuit before
        // the text heuristic could false-positive on a binary header.
        Box::new(blp::BlpPreview),
        Box::new(pcx::PcxPreview),
        Box::new(grp::GrpPreview),
        // D2R `<DE(` container: magic-sniffed, so it sits above the
        // extension-only `.tex` plugin to claim D2R textures before a
        // name collision could matter.
        Box::new(texture::TextureDePreview),
        Box::new(d3_tex::D3TexPreview),
        Box::new(d3_stl::D3StlPreview),
        Box::new(d3_app::D3AppPreview),
        Box::new(m3::M3Preview),
        Box::new(mdx::MdxPreview),
        Box::new(dds::DdsPreview),
        Box::new(d3_ani::D3AniPreview),
        Box::new(tex::TexPreview),
        // Structured-data format summaries.
        Box::new(model3d::Model3dPreview),
        // M2: 3D viewport + BLP textures via TXID FDIDs.
        Box::new(m2::M2Preview),
        // D2R .model (Granny3D): 3D viewport + texture materials.
        Box::new(model_d2r::ModelD2rPreview),
        // Diablo Immortal mesh objects: magic plus a vertex layout name.
        Box::new(messiah::MessiahMeshPreview),
        Box::new(messiah::MessiahTexturePreview),
        // Dragon Age: Inquisition, by the extension its listing gives.
        Box::new(frostbite_tex::FrostbiteTexturePreview),
        Box::new(frostbite_mesh::FrostbiteMeshPreview),
        Box::new(gawb::GawbPreview),
        // Unreal packages, by what the header says they hold.
        Box::new(unreal_tex::UnrealTexturePreview),
        Box::new(unreal_mesh::UnrealMeshPreview),
        Box::new(unreal_anim::UnrealAnimPreview),
        Box::new(adt::AdtPreview),
        Box::new(db_preview::Db2Preview),
        Box::new(pow::PowPreview),
        Box::new(vid::VidPreview),
        Box::new(audio::AudioPreview),
        // Generic text detector runs last so specific formats win.
        Box::new(text::TextPreview),
    ]
}

/// Run all registered plugins against a loaded file and return the first
/// matching preview, or `None` if no plugin can handle it.
pub fn run(
    filename: Option<&str>,
    data: &[u8],
    ctx: &egui::Context,
    siblings: &SiblingFetcher<'_>,
) -> Option<PreviewOutput> {
    let name = filename.unwrap_or("");
    for plugin in registry() {
        if plugin.can_preview(name, data) {
            return Some(plugin.build(name, data, ctx, siblings));
        }
    }
    None
}

/// Force a specific plugin to handle a file regardless of its
/// `can_preview` vote.  Used by the "Viewer:" override dropdown in the
/// preview panel to try an unrelated decoder on a mystery format.
///
/// Plugins already fail soft when handed unrelated bytes (they fill in
/// a human-readable `text` blob and return), so forcing a mismatch is
/// safe: you either see a decoded image or a "could not decode"
/// message, never a panic.
pub fn run_with_override(
    plugin_index: usize,
    filename: Option<&str>,
    data: &[u8],
    ctx: &egui::Context,
    siblings: &SiblingFetcher<'_>,
) -> Option<PreviewOutput> {
    let name = filename.unwrap_or("");
    let registry = registry();
    let plugin = registry.get(plugin_index)?;
    Some(plugin.build(name, data, ctx, siblings))
}

/// The viewers worth offering for `game`, each with its place in
/// [`registry`]: those of the game's engine and the general ones.  With
/// no game given, all of them.
pub fn viewers_for(game: Option<rustydemon_lib::GameType>) -> Vec<(usize, String)> {
    let family = game.map(Family::of);
    registry()
        .iter()
        .enumerate()
        .filter(|(_, p)| family.is_none_or(|f| p.family() == Family::Any || p.family() == f))
        .map(|(at, p)| (at, p.name().to_owned()))
        .collect()
}

/// Encode a `Mesh3dCpu` as Wavefront OBJ.  Used by model preview
/// plugins for their "Export As OBJ" buttons.
pub fn encode_obj(mesh: &Mesh3dCpu) -> Vec<u8> {
    use std::fmt::Write;
    let mut s = String::new();
    let _ = writeln!(s, "# rustydemon OBJ export");
    for p in &mesh.positions {
        let _ = writeln!(s, "v {:.6} {:.6} {:.6}", p[0], p[1], p[2]);
    }
    // OBJ uses V=0 at the bottom; WoW/Granny use V=0 at the top.
    for uv in &mesh.uvs {
        let _ = writeln!(s, "vt {:.6} {:.6}", uv[0], 1.0 - uv[1]);
    }
    let has_uvs = !mesh.uvs.is_empty();
    for tri in mesh.indices.as_chunks::<3>().0 {
        let [a, b, c] = obj_corners(tri);
        if has_uvs {
            let _ = writeln!(s, "f {a}/{a} {b}/{b} {c}/{c}");
        } else {
            let _ = writeln!(s, "f {a} {b} {c}");
        }
    }
    s.into_bytes()
}

/// A triangle's corners as OBJ names them: vertices are counted from 1.
fn obj_corners(tri: &[u32; 3]) -> [u64; 3] {
    // Widened first, so the last 32 bit index still has a next number.
    tri.map(|i| u64::from(i).saturating_add(1))
}

/// A file name that is safe to join onto an export folder: a single path
/// component that cannot climb out of it. Returns the name unchanged when
/// it is an ordinary leaf, or `None` for anything that carries a
/// separator, a `..`, a root or drive prefix, a control byte, or is empty
/// or a bare `.`. Every name an export writes beside its main file goes
/// through this, so a path that came out of a hostile model (an M2 stores
/// texture names as strings) can never steer where bytes land.
///
/// This guards the *name*, not the *resolved path*. It proves the leaf
/// holds no escape (no `..`, no separator, no root or drive), so the join
/// stays in the chosen folder on a normal filesystem. It does not follow
/// symlinks: if the export folder already holds a symlink whose name
/// matches a leaf we write, the write follows the link to wherever it
/// points, which a clean name cannot reveal. The export folder is the
/// user's own pick and the names are ours, so that route is not reachable
/// from a model's bytes; resolving the path before writing would be needed
/// to close it, and is the caller's job, not this check's.
pub fn safe_leaf(name: &str) -> Option<String> {
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    // Separators of either platform, drive colons, and control bytes.
    if name
        .bytes()
        .any(|b| b == b'/' || b == b'\\' || b == b':' || b < 0x20)
    {
        return None;
    }
    // Defence in depth: whatever the OS would read it as must still be the
    // one normal component we think it is.
    let mut parts = std::path::Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(std::path::Component::Normal(only)), None) if only == name => Some(name.to_owned()),
        _ => None,
    }
}

/// Encode a `Mesh3dCpu` as OBJ + MTL + texture PNGs.
///
/// Writes the MTL and texture PNGs as siblings of `obj_path`. Returns the
/// OBJ file bytes (the caller writes those to `obj_path`).
pub fn encode_obj_with_materials(
    mesh: &Mesh3dCpu,
    obj_path: &std::path::Path,
) -> Result<Vec<u8>, String> {
    use std::fmt::Write;

    let raw_stem = obj_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("model");
    // The stem is the user's own from the save dialog, but every leaf this
    // writes beside the OBJ still goes through `safe_leaf`, so no name can
    // climb out of the export folder.
    let stem = safe_leaf(raw_stem).unwrap_or_else(|| "model".to_owned());
    let stem = stem.as_str();
    let parent = obj_path.parent().unwrap_or(std::path::Path::new("."));
    let mtl_name =
        safe_leaf(&format!("{stem}.mtl")).ok_or_else(|| "unsafe material file name".to_owned())?;

    // ── Write texture PNGs and build the MTL ─────────────────────────
    let mut mtl = String::new();
    let _ = writeln!(mtl, "# rustydemon material export");
    for (i, mat) in mesh.materials.iter().enumerate() {
        // Named after the file: two exports brought into one scene keep
        // their own materials.
        let mat_name = format!("{stem}_{i}");
        let through_alpha = mesh.batches.iter().any(|b| {
            b.material_id as usize == i && matches!(b.blend, Blend::AlphaKey | Blend::Alpha)
        });
        let _ = writeln!(mtl, "\nnewmtl {mat_name}");
        if let Some(rgba) = &mat.rgba {
            let tex_name = safe_leaf(&format!("{stem}_tex{i}.png"))
                .ok_or_else(|| format!("unsafe texture file name for material {i}"))?;
            let tex_path = parent.join(&tex_name);
            let png = encode_png(rgba, mat.width, mat.height)
                .map_err(|e| format!("texture {i} PNG encode: {e}"))?;
            std::fs::write(&tex_path, &png)
                .map_err(|e| format!("write {}: {e}", tex_path.display()))?;
            let _ = writeln!(mtl, "map_Kd {tex_name}");
            if through_alpha {
                let _ = writeln!(mtl, "map_d {tex_name}");
            }
        }
    }

    // Write the MTL file.
    let mtl_path = parent.join(&mtl_name);
    std::fs::write(&mtl_path, mtl.as_bytes())
        .map_err(|e| format!("write {}: {e}", mtl_path.display()))?;

    // ── Build the OBJ ────────────────────────────────────────────────
    let mut s = String::new();
    let _ = writeln!(s, "# rustydemon OBJ export");
    let _ = writeln!(s, "mtllib {mtl_name}");
    for p in &mesh.positions {
        let _ = writeln!(s, "v {:.6} {:.6} {:.6}", p[0], p[1], p[2]);
    }
    for uv in &mesh.uvs {
        let _ = writeln!(s, "vt {:.6} {:.6}", uv[0], 1.0 - uv[1]);
    }
    let has_uvs = !mesh.uvs.is_empty();

    // Group faces by batch so each batch gets its material assignment.
    for (bi, batch) in mesh.batches.iter().enumerate() {
        let mat_name = if (batch.material_id as usize) < mesh.materials.len() {
            format!("{stem}_{}", batch.material_id)
        } else {
            format!("{stem}_{bi}")
        };
        let Some(range) = batch.range_in(mesh.indices.len()) else {
            continue;
        };
        let Some(tri_indices) = mesh.indices.get(range) else {
            continue;
        };
        let _ = writeln!(s, "usemtl {mat_name}");
        for tri in tri_indices.as_chunks::<3>().0 {
            let [a, b, c] = obj_corners(tri);
            if has_uvs {
                let _ = writeln!(s, "f {a}/{a} {b}/{b} {c}/{c}");
            } else {
                let _ = writeln!(s, "f {a} {b} {c}");
            }
        }
    }

    Ok(s.into_bytes())
}

/// Encode an 8-bit RGBA pixel buffer to a PNG byte stream.  Used by
/// texture-format plugins from their `Export As PNG` closures.
pub fn encode_png(pixels: &[u8], w: u32, h: u32) -> Result<Vec<u8>, String> {
    use image::{codecs::png::PngEncoder, ImageEncoder};
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(pixels, w, h, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("png encode: {e}"))?;
    Ok(out)
}

#[cfg(test)]
mod batch_bounds_tests {
    use super::*;

    fn triangle_with(batch: MeshBatch) -> Mesh3dCpu {
        Mesh3dCpu {
            positions: vec![[0.0; 3]; 3],
            uvs: vec![],
            indices: vec![0, 1, 2],
            bbox_min: [0.0; 3],
            bbox_max: [1.0; 3],
            batches: vec![batch],
            materials: vec![],
        }
    }

    fn batch(start_index: u32, index_count: u32) -> MeshBatch {
        MeshBatch {
            start_index,
            index_count,
            material_id: 0,
            blend: Blend::Opaque,
        }
    }

    #[test]
    fn a_batch_names_its_indices_only_when_they_are_there() {
        assert_eq!(batch(0, 3).range_in(3), Some(0..3));
        assert_eq!(batch(1, 3).range_in(3), None);
        assert_eq!(batch(u32::MAX, 2).range_in(3), None);
    }

    #[test]
    fn a_batch_past_the_index_buffer_is_left_out_of_the_obj_export() {
        let dir = std::env::temp_dir().join(format!("rd-obj-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let got =
            encode_obj_with_materials(&triangle_with(batch(2, 3_000_000)), &dir.join("m.obj"));
        std::fs::remove_dir_all(&dir).unwrap();
        let obj = String::from_utf8(got.unwrap()).unwrap();
        assert!(!obj.contains("\nf "), "{obj}");
    }
}

#[cfg(test)]
mod safe_leaf_tests {
    use super::safe_leaf;

    #[test]
    fn a_plain_name_is_kept() {
        assert_eq!(
            safe_leaf("arthas_tex0.png").as_deref(),
            Some("arthas_tex0.png")
        );
        assert_eq!(safe_leaf("model.mtl").as_deref(), Some("model.mtl"));
    }

    #[test]
    fn a_name_that_climbs_out_is_refused() {
        assert_eq!(safe_leaf("../evil.png"), None);
        assert_eq!(safe_leaf("..\\evil.png"), None);
        assert_eq!(safe_leaf("a/../../evil.png"), None);
        assert_eq!(safe_leaf(".."), None);
    }

    #[test]
    fn a_name_with_a_separator_is_refused() {
        assert_eq!(safe_leaf("sub/tex.png"), None);
        assert_eq!(safe_leaf("sub\\tex.png"), None);
        assert_eq!(safe_leaf("dir/"), None);
    }

    #[test]
    fn an_absolute_or_drive_rooted_name_is_refused() {
        assert_eq!(safe_leaf("/etc/passwd"), None);
        assert_eq!(safe_leaf("\\\\server\\share\\x"), None);
        assert_eq!(safe_leaf("C:\\Windows\\x.png"), None);
        assert_eq!(safe_leaf("C:x.png"), None);
    }

    #[test]
    fn an_empty_or_dot_name_is_refused() {
        assert_eq!(safe_leaf(""), None);
        assert_eq!(safe_leaf("."), None);
    }

    #[test]
    fn a_name_with_a_control_or_null_byte_is_refused() {
        assert_eq!(safe_leaf("tex\0.png"), None);
        assert_eq!(safe_leaf("tex\n.png"), None);
    }
}
