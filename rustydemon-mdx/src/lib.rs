//! Reader for MDX, the model format of Warcraft III and Reforged.
//!
//! A file is the magic `MDLX` followed by tagged chunks, each with its
//! length.  This reads the meshes ("geosets"), materials, texture names and
//! sequence names, and which parts are visible while the model stands idle.
//! Every offset, count and length is checked against the data.

#![deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

mod reader;
#[cfg(test)]
mod tests;

use reader::Reader;

/// The most texture layers one material may have.
pub const MAX_LAYERS: usize = 64;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum MdxError {
    #[error("not an MDX file")]
    NotMdx,
    #[error("{0} runs past the end of the data")]
    Truncated(&'static str),
    #[error("{0}")]
    Invalid(String),
}

/// How a layer is laid over the ones below it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filter {
    Opaque,
    /// Solid, with see-through texels cut out.
    Transparent,
    Blend,
    Additive,
    AddAlpha,
    Modulate,
    Modulate2x,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub filter: Filter,
    /// Index into [`Model::textures`] of the colour texture.
    pub texture: Option<usize>,
    /// The occlusion, roughness and metal map of a Reforged layer.  Its
    /// alpha says where the team colour goes.
    pub orm: Option<usize>,
    /// How solid the layer is while the model stands idle.
    pub alpha: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Material {
    /// Bottom layer first.
    pub layers: Vec<Layer>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Texture {
    /// Not 0 for a texture the game picks: 1 is the team colour, 2 the team
    /// glow, 11 and up belong to the map's tileset.
    pub replaceable: u32,
    pub path: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sequence {
    pub name: String,
    /// Milliseconds on the model's one timeline.
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Geoset {
    pub name: String,
    /// 0 is the most detailed.
    pub lod: u32,
    pub material: usize,
    pub positions: Vec<[f32; 3]>,
    /// As long as `positions`.
    pub uvs: Vec<[f32; 2]>,
    /// Three per triangle, each less than `positions.len()`.
    pub indices: Vec<u32>,
    /// False for parts hidden while the model stands idle, such as gore.
    pub visible: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    pub version: u32,
    pub name: String,
    pub geosets: Vec<Geoset>,
    pub materials: Vec<Material>,
    pub textures: Vec<Texture>,
    pub sequences: Vec<Sequence>,
}

impl Model {
    /// The geosets to draw for the model standing idle at full detail.
    ///
    /// Some effects hide every part until they play. Those give all parts,
    /// so that there is something to see.
    pub fn idle(&self) -> impl Iterator<Item = &Geoset> {
        let lod = self.geosets.iter().map(|g| g.lod).min().unwrap_or(0);
        let detailed = move |g: &&Geoset| g.lod == lod;
        let all_hidden = !self.geosets.iter().filter(detailed).any(|g| self.shows(g));
        self.geosets
            .iter()
            .filter(detailed)
            .filter(move |g| all_hidden || self.shows(g))
    }

    fn shows(&self, g: &Geoset) -> bool {
        let solid = |m: &Material| m.layers.is_empty() || m.layers.iter().any(|l| l.alpha > 0.0);
        g.visible && self.materials.get(g.material).is_none_or(solid)
    }
}

pub fn is_mdx(data: &[u8]) -> bool {
    data.starts_with(b"MDLX")
}

pub fn parse(data: &[u8]) -> Result<Model, MdxError> {
    let mut file = Reader::new(data, "the file");
    if !is_mdx(data) {
        return Err(MdxError::NotMdx);
    }
    file.take(4)?;

    let mut chunks = Vec::new();
    while !file.is_empty() {
        let tag = file.array::<4>()?;
        let len = file.u32()? as usize;
        chunks.push((tag, file.take(len)?));
    }
    let all = |tag: &[u8; 4], what: &'static str| {
        let tag = *tag;
        chunks
            .iter()
            .filter(move |(t, _)| *t == tag)
            .map(move |(_, body)| Reader::new(body, what))
    };

    let mut model = Model {
        // The original game's format, should a file not say.
        version: 800,
        ..Model::default()
    };
    if let Some(mut r) = all(b"VERS", "the version").next() {
        model.version = r.u32()?;
    }
    if let Some(mut r) = all(b"MODL", "the model header").next() {
        model.name = r.text(80)?;
    }
    for mut r in all(b"SEQS", "the sequence list") {
        while !r.is_empty() {
            model.sequences.push(Sequence {
                name: r.text(80)?,
                start: r.u32()?,
                end: r.u32()?,
            });
            // Speed, flags, rarity, sync point and bounds.
            r.take(44)?;
        }
    }
    let idle = idle_time(&model.sequences);
    for mut r in all(b"TEXS", "the texture list") {
        while !r.is_empty() {
            let replaceable = r.u32()?;
            let path = r.text(260)?;
            r.take(4)?;
            model.textures.push(Texture { replaceable, path });
        }
    }
    for mut r in all(b"MTLS", "the material list") {
        while !r.is_empty() {
            let body = r.sized("a material")?;
            model.materials.push(material(body, model.version, idle)?);
        }
    }
    for mut r in all(b"GEOS", "the geoset list") {
        while !r.is_empty() {
            let body = r.sized("a geoset")?;
            model.geosets.push(geoset(body, model.version)?);
        }
    }
    for mut r in all(b"GEOA", "the geoset animation list") {
        while !r.is_empty() {
            let mut body = r.sized("a geoset animation")?;
            let alpha = body.f32()?;
            // Flags and colour.
            body.take(16)?;
            let target = body.u32()? as usize;
            let alpha = idle_value(&mut body, b"KGAO", idle)?.map_or(alpha, |v| v.unwrap_or(1.0));
            if let Some(g) = model.geosets.get_mut(target) {
                g.visible = alpha > 0.0;
            }
        }
    }
    Ok(model)
}

/// When the model stands idle: the span of its first standing sequence, or
/// of its first sequence at all.
fn idle_time(sequences: &[Sequence]) -> Option<(u32, u32)> {
    let stands = |s: &&Sequence| {
        s.name
            .get(..5)
            .is_some_and(|start| start.eq_ignore_ascii_case("stand"))
    };
    sequences
        .iter()
        .find(stands)
        .or(sequences.first())
        .map(|s| (s.start, s.end))
}

/// Read the track `tag` if it comes next, and return the bits of its value
/// at the start of the idle span.  `None` when there is no such track, and
/// `Some(None)` when it has no key in that span.
fn idle_bits(
    r: &mut Reader<'_>,
    tag: &[u8; 4],
    idle: Option<(u32, u32)>,
) -> Result<Option<Option<u32>>, MdxError> {
    if !r.rest().starts_with(tag) {
        return Ok(None);
    }
    r.take(4)?;
    let count = r.u32()? as usize;
    // Kinds 2 and 3 are curves, which add two handles to every key.
    let key = if r.u32()? > 1 { 16 } else { 8 };
    let global = r.u32()? != u32::MAX;
    let mut keys = Reader::new(r.entries(count, key)?, "a track");
    let (start, end) = match idle {
        Some(span) if !global => span,
        // A global sequence runs on its own clock.
        _ => (0, u32::MAX),
    };
    let mut value = None;
    while !keys.is_empty() {
        let mut k = Reader::new(keys.take(key)?, "a key");
        let (time, bits) = (k.u32()?, k.u32()?);
        if time < start || time > end {
            continue;
        }
        // The last key at the start, else the first one after it.
        if value.is_none() || time == start {
            value = Some(bits);
        }
    }
    Ok(Some(value))
}

fn idle_value(
    r: &mut Reader<'_>,
    tag: &[u8; 4],
    idle: Option<(u32, u32)>,
) -> Result<Option<Option<f32>>, MdxError> {
    Ok(idle_bits(r, tag, idle)?.map(|v| v.map(f32::from_bits)))
}

fn material(
    mut r: Reader<'_>,
    version: u32,
    idle: Option<(u32, u32)>,
) -> Result<Material, MdxError> {
    // Priority plane and flags.
    r.take(8)?;
    if (900..1100).contains(&version) {
        // Shader name; later versions give each layer a number instead.
        r.take(80)?;
    }
    let mut layers = Vec::new();
    if !r.is_empty() {
        let count = r.tagged(b"LAYS")?;
        if count > MAX_LAYERS {
            return Err(MdxError::Invalid(format!(
                "a material claims {count} layers"
            )));
        }
        for _ in 0..count {
            layers.push(layer(r.sized("a layer")?, version, idle)?);
        }
    }
    Ok(Material { layers })
}

fn layer(mut r: Reader<'_>, version: u32, idle: Option<(u32, u32)>) -> Result<Layer, MdxError> {
    let filter = match r.u32()? {
        0 => Filter::Opaque,
        1 => Filter::Transparent,
        2 => Filter::Blend,
        3 => Filter::Additive,
        4 => Filter::AddAlpha,
        5 => Filter::Modulate,
        6 => Filter::Modulate2x,
        n => {
            return Err(MdxError::Invalid(format!(
                "filter mode {n} is not a known one"
            )))
        }
    };
    let _shading = r.u32()?;
    let single = r.u32()?;
    let _texture_animation = r.u32()?;
    let _uv_set = r.u32()?;
    let alpha = r.f32()?;
    if version >= 900 {
        let _glow = r.f32()?;
    }
    if version >= 1000 {
        // Fresnel colour, opacity and team colour.
        r.take(20)?;
    }

    let mut slots = [None; 3];
    if version >= 1100 {
        let _shader = r.u32()?;
        let count = r.u32()?;
        for _ in 0..count {
            let texture = r.u32()?;
            let slot = r.u32()? as usize;
            let texture = idle_bits(&mut r, b"KMTF", idle)?
                .flatten()
                .unwrap_or(texture);
            // The first one wins: a slot can be given twice.
            if let Some(s @ None) = slots.get_mut(slot) {
                *s = Some(texture as usize);
            }
        }
    } else {
        let texture = idle_bits(&mut r, b"KMTF", idle)?.flatten();
        slots = [Some(texture.unwrap_or(single) as usize), None, None];
    }
    let alpha = idle_value(&mut r, b"KMTA", idle)?.map_or(alpha, |v| v.unwrap_or(1.0));
    let [texture, _, orm] = slots;
    Ok(Layer {
        filter,
        texture,
        orm,
        alpha,
    })
}

fn floats<const N: usize>(bytes: &[u8]) -> Result<Vec<[f32; N]>, MdxError> {
    let mut r = Reader::new(bytes, "a vertex list");
    let mut out = Vec::new();
    while !r.is_empty() {
        let mut v = [0.0; N];
        for c in &mut v {
            *c = Some(r.f32()?).filter(|c| c.is_finite()).unwrap_or(0.0);
        }
        out.push(v);
    }
    Ok(out)
}

fn geoset(mut r: Reader<'_>, version: u32) -> Result<Geoset, MdxError> {
    let mut g = Geoset {
        visible: true,
        ..Geoset::default()
    };
    let count = r.tagged(b"VRTX")?;
    g.positions = floats(r.entries(count, 12)?)?;
    let count = r.tagged(b"NRMS")?;
    r.entries(count, 12)?;

    let count = r.tagged(b"PTYP")?;
    let mut kinds = Reader::new(r.entries(count, 4)?, "a face type list");
    while !kinds.is_empty() {
        let kind = kinds.u32()?;
        if kind != 4 {
            return Err(MdxError::Invalid(format!(
                "faces of type {kind} are not triangles"
            )));
        }
    }
    let count = r.tagged(b"PCNT")?;
    r.entries(count, 4)?;
    let count = r.tagged(b"PVTX")?;
    if count % 3 != 0 {
        return Err(MdxError::Invalid(format!(
            "{count} corners do not make whole triangles"
        )));
    }
    let mut corners = Reader::new(r.entries(count, 2)?, "a face list");
    while !corners.is_empty() {
        let corner = u16::from_le_bytes(corners.array()?);
        if usize::from(corner) >= g.positions.len() {
            return Err(MdxError::Invalid(format!(
                "a face uses vertex {corner} of {}",
                g.positions.len()
            )));
        }
        g.indices.push(u32::from(corner));
    }

    // Which bones move each vertex.
    let count = r.tagged(b"GNDX")?;
    r.entries(count, 1)?;
    let count = r.tagged(b"MTGC")?;
    r.entries(count, 4)?;
    let count = r.tagged(b"MATS")?;
    r.entries(count, 4)?;

    g.material = r.u32()? as usize;
    // Selection group and flags.
    r.take(8)?;
    if version >= 900 {
        g.lod = r.u32()?;
        g.name = r.text(80)?;
    }
    // Bounds, then bounds per sequence.
    r.take(28)?;
    let count = r.u32()? as usize;
    r.entries(count, 28)?;

    if r.rest().starts_with(b"TANG") {
        let count = r.tagged(b"TANG")?;
        r.entries(count, 16)?;
    }
    if r.rest().starts_with(b"SKIN") {
        let count = r.tagged(b"SKIN")?;
        // Values are one byte, or two in newer files. Nothing says which,
        // so see where the texture coordinates start.
        let mut narrow = r.clone();
        if narrow.take(count).is_ok() && narrow.rest().starts_with(b"UVAS") {
            r = narrow;
        } else {
            r.entries(count, 2)?;
        }
    }
    if !r.is_empty() {
        let sets = r.tagged(b"UVAS")?;
        if sets > 0 {
            let count = r.tagged(b"UVBS")?;
            g.uvs = floats(r.entries(count, 8)?)?;
        }
    }
    g.uvs.resize(g.positions.len(), [0.0; 2]);
    Ok(g)
}
