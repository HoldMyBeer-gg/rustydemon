//! Warcraft III models (`.mdx`), from the original game to Reforged.
//!
//! [`rustydemon_mdx`] reads the file. This finds the textures, lays the
//! layers of each material into one picture, and hands the parts visible
//! while the model stands idle to the 3D view.

#![deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use super::dds::{self, Image};
use super::{
    gltf, Blend, ExportAction, Mesh3dCpu, MeshBatch, MeshMaterial, PreviewOutput, PreviewPlugin,
    SiblingFetcher,
};
use rustydemon_mdx::{Filter, Layer, Material, Model, Texture};
use std::collections::HashMap;
use std::fmt::Write;
use std::sync::Arc;

/// The most pixels of finished pictures one model may ask for. Reforged
/// units need about a third of this.
const MAX_PIXELS: u64 = 96 << 20;

/// The colour of player one.
const TEAM: [u8; 3] = [255, 3, 3];

/// The texture behind a number the game fills in, as it is on the first
/// player's units and on the maps of its first tileset.
fn replaceable(id: u32) -> Option<&'static str> {
    Some(match id {
        1 => "ReplaceableTextures/TeamColor/TeamColor00.blp",
        2 => "ReplaceableTextures/TeamGlow/TeamGlow00.blp",
        31 => "ReplaceableTextures/LordaeronTree/LordaeronSummerTree.blp",
        32 => "ReplaceableTextures/AshenvaleTree/AshenTree.blp",
        33 => "ReplaceableTextures/BarrensTree/BarrensTree.blp",
        34 => "ReplaceableTextures/NorthrendTree/NorthTree.blp",
        35 => "ReplaceableTextures/Mushroom/MushroomTree.blp",
        36 => "ReplaceableTextures/RuinsTree/RuinsTree.blp",
        37 => "ReplaceableTextures/OutlandMushroomTree/MushroomTree.blp",
        _ => return None,
    })
}

/// Where in the archive a texture can be, most likely first.
///
/// The classic and Reforged sets are folders inside one another
/// (`war3.w3mod/_hd.w3mod/`), and the innermost one that has a file wins.
/// Models name the artist's `.tif`; the game ships `.dds`.
pub fn texture_paths(model_path: &str, texture: &str) -> Vec<String> {
    let model_path = model_path.replace('\\', "/");
    let texture = texture.replace('\\', "/");
    let stem = match texture.rsplit_once('.') {
        Some((stem, ending)) if !ending.contains('/') => stem,
        _ => &texture,
    };

    let mut sets = Vec::new();
    let mut set = String::new();
    for folder in model_path.split('/') {
        if !folder.to_ascii_lowercase().ends_with(".w3mod") {
            break;
        }
        set.push_str(folder);
        set.push('/');
        sets.insert(0, set.clone());
    }
    for base in ["war3.w3mod/", "war3.w3mod/_hd.w3mod/"] {
        if !sets.iter().any(|s| s.eq_ignore_ascii_case(base)) {
            sets.push(base.to_owned());
        }
    }
    sets.iter()
        .flat_map(|set| ["dds", "blp"].map(|ending| format!("{set}{stem}.{ending}")))
        .collect()
}

fn decode(data: &[u8]) -> Option<Image> {
    if data.starts_with(b"DDS ") {
        return dds::decode(data).ok();
    }
    let blp = rustydemon_blp2::BlpFile::from_bytes(data.to_vec()).ok()?;
    let (rgba, width, height) = blp.get_pixels(0).ok()?;
    Some(Image {
        rgba,
        width,
        height,
        format: "BLP",
    })
}

fn load(texture: &Texture, model_path: &str, siblings: &SiblingFetcher<'_>) -> Option<Image> {
    let path = match replaceable(texture.replaceable) {
        Some(path) => path,
        None if texture.path.is_empty() => return None,
        None => &texture.path,
    };
    texture_paths(model_path, path)
        .iter()
        .find_map(|p| (siblings.by_name)(p))
        .and_then(|data| decode(&data))
}

/// The nearest pixel of `image` to pixel `x`, `y` of a picture `w` by `h`.
fn sample(image: &Image, x: u32, y: u32, w: u32, h: u32) -> [u8; 4] {
    let scale = |at: u32, from: u32, to: u32| {
        u64::from(at)
            .saturating_mul(u64::from(to))
            .checked_div(u64::from(from))
            .unwrap_or(0)
    };
    let at = scale(y, h, image.height)
        .saturating_mul(u64::from(image.width))
        .saturating_add(scale(x, w, image.width));
    usize::try_from(at)
        .ok()
        .and_then(|at| image.rgba.as_chunks::<4>().0.get(at))
        .copied()
        .unwrap_or([0; 4])
}

fn unit(c: u8) -> f32 {
    f32::from(c) / 255.0
}

fn byte(c: f32) -> u8 {
    (c.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// One pixel of a layer, with the team colour on it where a Reforged
/// layer's map puts it.
fn layer_pixel(
    (layer, skin, orm): &(&Layer, &Image, Option<&Image>),
    [x, y, w, h]: [u32; 4],
) -> [f32; 4] {
    let [r, g, b, a] = sample(skin, x, y, w, h).map(unit);
    let mut rgb = [r, g, b];
    if let Some(orm) = orm {
        let [_, _, _, amount] = sample(orm, x, y, w, h).map(unit);
        for (c, team) in rgb.iter_mut().zip(TEAM.map(unit)) {
            *c *= 1.0 - amount + amount * team;
        }
    }
    let [r, g, b] = rgb;
    [r, g, b, a * layer.alpha.clamp(0.0, 1.0)]
}

/// [`layer_pixel`] for a whole solid layer, whose map is the size of its
/// skin or absent. That is nearly every Reforged material, and working it
/// out pixel by pixel takes several times longer.
fn tinted((layer, skin, orm): &(&Layer, &Image, Option<&Image>)) -> Option<Image> {
    if layer.alpha < 1.0 {
        return None;
    }
    let mut rgba = skin.rgba.clone();
    if let Some(orm) = orm {
        if (orm.width, orm.height) != (skin.width, skin.height) {
            return None;
        }
        // What each amount of team colour multiplies red, green and blue by,
        // in 65536ths.
        let mut factors = [[0u32; 3]; 256];
        for (amount, factor) in (0u8..=255).map(unit).zip(&mut factors) {
            for (f, team) in factor.iter_mut().zip(TEAM.map(unit)) {
                *f = ((1.0 - amount + amount * team) * 65536.0).round() as u32;
            }
        }
        let (pixels, _) = rgba.as_chunks_mut::<4>();
        let (amounts, _) = orm.rgba.as_chunks::<4>();
        for ([r, g, b, _], [.., amount]) in pixels.iter_mut().zip(amounts) {
            let [fr, fg, fb] = factors.get(usize::from(*amount))?;
            for (c, f) in [(r, fr), (g, fg), (b, fb)] {
                let scaled = u32::from(*c).wrapping_mul(*f).wrapping_add(32768) >> 16;
                *c = u8::try_from(scaled).unwrap_or(u8::MAX);
            }
        }
    }
    Some(Image {
        width: skin.width,
        height: skin.height,
        rgba,
        format: "",
    })
}

/// The layers to draw: those not faded out, or all of them made solid when
/// every one is.
fn visible_layers(material: &Material) -> Vec<Layer> {
    let mut layers = material.layers.clone();
    if layers.iter().any(|l| l.alpha > 0.0) {
        layers.retain(|l| l.alpha > 0.0);
    } else {
        layers.iter_mut().for_each(|l| l.alpha = 1.0);
    }
    layers
}

/// Lay a material's layers into one picture, with how the whole is drawn.
/// `None` when it has no layer with a texture.
///
/// The 3D view draws a surface once, so layers cannot be drawn over one
/// another there. Layers that move their texture are laid in as they start.
pub fn flatten<'a>(
    material: &Material,
    texture: impl Fn(usize) -> Option<&'a Image>,
) -> Option<(Image, Blend)> {
    let visible = visible_layers(material);
    let layers: Vec<(&Layer, &Image, Option<&Image>)> = visible
        .iter()
        .filter_map(|l| Some((l, texture(l.texture?)?, l.orm.and_then(&texture))))
        .collect();
    let (bottom, above) = layers.split_first()?;
    let width = layers.iter().map(|(_, i, _)| i.width).max()?;
    let height = layers.iter().map(|(_, i, _)| i.height).max()?;
    if u64::from(width).saturating_mul(u64::from(height)) > MAX_PIXELS {
        return None;
    }

    let blend = match bottom.0.filter {
        Filter::Opaque => Blend::Opaque,
        Filter::Transparent => Blend::AlphaKey,
        Filter::Blend => Blend::Alpha,
        Filter::Additive | Filter::AddAlpha => Blend::AddAlpha,
        Filter::Modulate => Blend::Mod,
        Filter::Modulate2x => Blend::Mod2x,
    };
    if let (true, Some(image)) = (above.is_empty(), tinted(bottom)) {
        return Some((image, blend));
    }

    let mut rgba = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let at = [x, y, width, height];
            let [mut r, mut g, mut b, mut a] = layer_pixel(bottom, at);
            for layer in above {
                let [lr, lg, lb, la] = layer_pixel(layer, at);
                let mix = |under: f32, over: f32| match layer.0.filter {
                    Filter::Opaque => over,
                    Filter::Transparent if la < 0.5 => under,
                    Filter::Transparent => over,
                    Filter::Blend => under * (1.0 - la) + over * la,
                    Filter::Additive | Filter::AddAlpha => under + over * la,
                    Filter::Modulate => under * over,
                    Filter::Modulate2x => under * over * 2.0,
                };
                (r, g, b) = (mix(r, lr), mix(g, lg), mix(b, lb));
                match layer.0.filter {
                    Filter::Opaque => a = la,
                    Filter::Transparent | Filter::Blend => a = a.max(la),
                    _ => {}
                }
            }
            rgba.extend([r, g, b, a].map(byte));
        }
    }
    let image = Image {
        width,
        height,
        rgba,
        format: "",
    };
    Some((image, blend))
}

/// The model as the 3D view draws it: one batch per part visible while it
/// stands idle. `load` gets the picture of a texture, by its number.
pub fn to_mesh(model: &Model, mut load: impl FnMut(usize) -> Option<Image>) -> Mesh3dCpu {
    let mut mesh = Mesh3dCpu {
        positions: Vec::new(),
        uvs: Vec::new(),
        indices: Vec::new(),
        bbox_min: [0.0; 3],
        bbox_max: [0.0; 3],
        batches: Vec::new(),
        materials: Vec::new(),
    };
    // What each of the model's materials became here.
    let mut made: HashMap<usize, (u32, Blend)> = HashMap::new();
    let mut pixels = 0u64;

    for g in model.idle() {
        let (Ok(first_vertex), Ok(start_index), Ok(index_count)) = (
            u32::try_from(mesh.positions.len()),
            u32::try_from(mesh.indices.len()),
            u32::try_from(g.indices.len()),
        ) else {
            break;
        };
        let (material_id, blend) = *made.entry(g.material).or_insert_with(|| {
            let none = (u32::MAX, Blend::Opaque);
            let Some(material) = model.materials.get(g.material) else {
                return none;
            };
            if pixels >= MAX_PIXELS {
                return none;
            }
            // Only this material's textures are held at once.
            let images: HashMap<usize, Image> = visible_layers(material)
                .iter()
                .flat_map(|l| [l.texture, l.orm])
                .flatten()
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .filter_map(|t| Some((t, load(t)?)))
                .collect();
            let Some((image, blend)) = flatten(material, |t| images.get(&t)) else {
                return none;
            };
            let Ok(id) = u32::try_from(mesh.materials.len()) else {
                return none;
            };
            pixels = pixels
                .saturating_add(u64::from(image.width).saturating_mul(u64::from(image.height)));
            mesh.materials.push(MeshMaterial {
                rgba: Some(image.rgba),
                width: image.width,
                height: image.height,
            });
            (id, blend)
        });
        mesh.positions.extend(&g.positions);
        mesh.uvs.extend(&g.uvs);
        mesh.indices
            .extend(g.indices.iter().map(|i| i.saturating_add(first_vertex)));
        mesh.batches.push(MeshBatch {
            start_index,
            index_count,
            material_id,
            blend,
        });
    }

    // The camera frames the solid parts; a glow can be many times wider.
    let all_glow = mesh.batches.iter().all(|b| is_glow(b.blend));
    let mut bounds: Option<([f32; 3], [f32; 3])> = None;
    for batch in &mesh.batches {
        if is_glow(batch.blend) && !all_glow {
            continue;
        }
        for p in part_indices(&mesh, batch)
            .iter()
            .filter_map(|&i| mesh.positions.get(i as usize))
        {
            let (low, high) = bounds.get_or_insert((*p, *p));
            for ((c, low), high) in p.iter().zip(low).zip(high) {
                *low = low.min(*c);
                *high = high.max(*c);
            }
        }
    }
    (mesh.bbox_min, mesh.bbox_max) = bounds.unwrap_or_default();
    mesh
}

/// Whether a part only tints what is behind it, as glows and shadows do.
/// Model files have no way to say so, and it would come out solid there.
fn is_glow(blend: Blend) -> bool {
    matches!(
        blend,
        Blend::Add | Blend::AddAlpha | Blend::Mod | Blend::Mod2x
    )
}

fn part_indices<'a>(mesh: &'a Mesh3dCpu, batch: &MeshBatch) -> &'a [u32] {
    mesh.indices
        .get(batch.start_index as usize..)
        .and_then(|rest| rest.get(..batch.index_count as usize))
        .unwrap_or(&[])
}

/// A copy of the mesh to export, with only the parts a file can describe.
pub fn without_glows(mesh: &Mesh3dCpu) -> Mesh3dCpu {
    let keep_all = mesh.batches.iter().all(|b| is_glow(b.blend));
    let mut out = Mesh3dCpu {
        positions: Vec::new(),
        uvs: Vec::new(),
        indices: Vec::new(),
        bbox_min: mesh.bbox_min,
        bbox_max: mesh.bbox_max,
        batches: Vec::new(),
        materials: Vec::new(),
    };
    let mut vertices: HashMap<u32, u32> = HashMap::new();
    let mut materials: HashMap<u32, u32> = HashMap::new();
    for batch in &mesh.batches {
        if is_glow(batch.blend) && !keep_all {
            continue;
        }
        let Ok(start_index) = u32::try_from(out.indices.len()) else {
            break;
        };
        for &old in part_indices(mesh, batch) {
            let at = old as usize;
            let (Some(position), Some(uv)) = (mesh.positions.get(at), mesh.uvs.get(at)) else {
                continue;
            };
            let next = u32::try_from(out.positions.len()).unwrap_or(u32::MAX);
            out.indices.push(*vertices.entry(old).or_insert_with(|| {
                out.positions.push(*position);
                out.uvs.push(*uv);
                next
            }));
        }
        let material_id = match mesh.materials.get(batch.material_id as usize) {
            None => u32::MAX,
            Some(m) => {
                let next = u32::try_from(out.materials.len()).unwrap_or(u32::MAX);
                *materials.entry(batch.material_id).or_insert_with(|| {
                    out.materials.push(MeshMaterial {
                        rgba: m.rgba.clone(),
                        width: m.width,
                        height: m.height,
                    });
                    next
                })
            }
        };
        out.batches.push(MeshBatch {
            start_index,
            material_id,
            ..*batch
        });
    }
    out
}

/// The text shown beside the model.
pub fn summary(model: &Model) -> String {
    let shown: Vec<_> = model.idle().collect();
    let sum = |count: fn(&rustydemon_mdx::Geoset) -> usize| {
        shown
            .iter()
            .map(|g| count(g))
            .fold(0, usize::saturating_add)
    };
    let mut s = format!("Warcraft III model, version {}\n\n", model.version);
    let _ = writeln!(s, "Name         {}", model.name);
    let _ = writeln!(s, "Vertices     {}", sum(|g| g.positions.len()));
    let _ = writeln!(s, "Triangles    {}", sum(|g| g.indices.len()) / 3);
    let _ = writeln!(
        s,
        "Parts        {} shown of {}",
        shown.len(),
        model.geosets.len()
    );
    if model.geosets.is_empty() {
        s.push_str(
            "\nNo mesh: effects like this one are made of particles, which are not drawn.\n",
        );
    }
    if !model.textures.is_empty() {
        let _ = writeln!(s, "\nTextures     {}", model.textures.len());
        for t in &model.textures {
            let _ = match t.replaceable {
                0 => writeln!(s, "  {}", t.path),
                1 => writeln!(s, "  (team colour)"),
                2 => writeln!(s, "  (team glow)"),
                n => writeln!(s, "  (set by the map, number {n})"),
            };
        }
    }
    if !model.sequences.is_empty() {
        let _ = writeln!(s, "\nAnimations   {}", model.sequences.len());
        for q in &model.sequences {
            let seconds = f64::from(q.end.saturating_sub(q.start)) / 1000.0;
            let _ = writeln!(s, "  {} ({seconds:.1} s)", q.name);
        }
    }
    s
}

/// The shown parts for the shared glTF writer, in their rest pose.
fn to_gltf(mesh: &Mesh3dCpu, name: &str) -> Result<gltf::Model, String> {
    let mut out = gltf::Model {
        name: name.to_owned(),
        z_up: true,
        ..gltf::Model::default()
    };
    for (n, m) in mesh.materials.iter().enumerate() {
        if let Some(rgba) = &m.rgba {
            let png = super::encode_png(rgba, m.width, m.height)?;
            out.textures.push((format!("material_{n}"), png));
        }
    }
    for (n, batch) in mesh.batches.iter().enumerate() {
        let corners = part_indices(mesh, batch);
        let mut part = gltf::Part {
            name: format!("{name}_{n}"),
            material: (batch.material_id != u32::MAX)
                .then(|| format!("material_{}", batch.material_id)),
            ..gltf::Part::default()
        };
        let mut renumbered = HashMap::new();
        for &old in corners {
            let vertex = old as usize;
            let (Some(position), Some(uv)) = (mesh.positions.get(vertex), mesh.uvs.get(vertex))
            else {
                return Err("a face uses a vertex that is not there".into());
            };
            let next = u32::try_from(part.positions.len()).map_err(|e| e.to_string())?;
            let new = *renumbered.entry(old).or_insert_with(|| {
                part.positions.push(*position);
                part.uvs.push(*uv);
                next
            });
            part.indices.push(new);
        }
        out.parts.push(part);
    }
    Ok(out)
}

pub struct MdxPreview;

impl PreviewPlugin for MdxPreview {
    fn name(&self) -> &str {
        ".mdx model (Warcraft III)"
    }

    fn can_preview(&self, _filename: &str, data: &[u8]) -> bool {
        rustydemon_mdx::is_mdx(data)
    }

    fn build(
        &self,
        filename: &str,
        data: &[u8],
        _ctx: &egui::Context,
        siblings: &SiblingFetcher<'_>,
    ) -> PreviewOutput {
        let mut out = PreviewOutput::new();
        let model = match rustydemon_mdx::parse(data) {
            Ok(model) => model,
            Err(e) => {
                out.text = Some(format!("Warcraft III model\n\nCould not be read: {e}"));
                return out;
            }
        };
        let mut missing = Vec::new();
        let mesh = to_mesh(&model, |t| {
            let texture = model.textures.get(t)?;
            let image = load(texture, filename, siblings);
            if image.is_none() {
                missing.push(texture.path.clone());
            }
            image
        });
        let mut text = summary(&model);
        missing.sort();
        missing.dedup();
        for path in &missing {
            let _ = writeln!(text, "\nTexture not found or not readable: {path}");
        }
        out.text = Some(text);
        if mesh.indices.is_empty() {
            return out;
        }

        let mesh = Arc::new(mesh);
        let for_obj = Arc::clone(&mesh);
        out.extra_exports.push(ExportAction {
            label: "Export As OBJ",
            default_extension: "obj",
            filter_name: "Wavefront OBJ",
            build: Arc::new(move |_raw, path| {
                super::encode_obj_with_materials(&without_glows(&for_obj), path)
            }),
        });
        let for_gltf = Arc::clone(&mesh);
        out.extra_exports.push(ExportAction {
            label: "Export As glTF",
            default_extension: "glb",
            filter_name: "glTF binary",
            build: Arc::new(move |_raw, path| {
                let name = path
                    .file_stem()
                    .map_or("model".into(), |s| s.to_string_lossy());
                Ok(gltf::to_glb(&to_gltf(&without_glows(&for_gltf), &name)?))
            }),
        });
        // The same model as one page that opens in a browser.
        super::web_page::offer(&mut out.extra_exports);
        out.mesh3d = Some(mesh);
        out
    }
}
