//! MeshSet resources: a model as levels of detail, each cut into sections.
//!
//! The resource holds the description; vertices and indices are in a chunk
//! per level of detail, or, for a level without a chunk, after the
//! resource's own description.
//!
//! ```text
//! MeshSet (Dragon Age: Inquisition)
//!   0  f32 * 8   bounding box: least corner, greatest corner (x y z w)
//!  32  i64 * 6   where each level of detail starts
//!  80  i64       full name
//!  88  i64       name
//!  96  u32       name hash
//! 100  u32       kind: 0 rigid, 1 skinned, 2 composite
//! 104  u32       flags
//! 108  u16       levels of detail
//! 110  u16       sections in all
//!
//! Level of detail
//!   0  u32       kind
//!   4  u32       most instances
//!   8  i32       section count
//!  12  i64       where the sections start
//!  20  (i32 count, i64 offset) * 4   sections by draw category
//!  68  u32       flags
//!  72  i32       index width: 0 sixteen bits, 1 thirty-two
//!  76  u32       index bytes
//!  80  u32       vertex bytes
//!  84  i32       adjacency bytes
//!  88  [16]      chunk id, zeros when the data is inline
//! 104  u32       inline offset
//! 108  i64       adjacency
//! 116  i64 * 3   debug name, name, short name
//! 140  ...
//!
//! Section (192 bytes)
//!   0  i64
//!   8  i64       name
//!  16  i32       material
//!  20  u32       triangle count
//!  24  u32       first index
//!  28  u32       vertex offset in bytes
//!  32  u32       vertex count
//!  36  u8 * 4    stride, primitive kind, bones per vertex, bone count
//!  40  i64       bone list (u16 each)
//!  48  (usage, format, offset, stream) * 16   vertex elements, a byte each
//! 112  (stride, class) * 4                    vertex streams
//! 120  u8 * 2    element count, stream count
//! ```
//!
//! A chunk is the level's vertex bytes, then its index bytes.  Offsets in
//! the resource count from its first byte.  Names are zero-ended.
//!
//! The resource's meta says where inline data sits: a u32 offset, then a
//! u32 size.  Levels without a chunk take their data from there in order,
//! each padded to sixteen bytes.

use std::ops::Range;

use crate::{malformed, FrostbiteError};

#[cfg(test)]
#[path = "mesh_tests.rs"]
mod tests;

type Result<T> = std::result::Result<T, FrostbiteError>;

const SECTION_LEN: usize = 192;
/// More than any model has; a larger count is a bad file.
const MAX_SECTIONS: usize = 4096;

/// What a vertex element holds.
pub mod usage {
    pub const POSITION: u8 = 0x01;
    pub const BONE_INDICES: u8 = 0x02;
    pub const BONE_WEIGHTS: u8 = 0x04;
    pub const NORMAL: u8 = 0x06;
    pub const TANGENT: u8 = 0x07;
    pub const COLOR0: u8 = 0x1E;
    pub const UV0: u8 = 0x21;
    pub const UV1: u8 = 0x22;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeshKind {
    Rigid,
    Skinned,
    Composite,
    Other(u32),
}

impl From<u32> for MeshKind {
    fn from(v: u32) -> Self {
        match v {
            0 => Self::Rigid,
            1 => Self::Skinned,
            2 => Self::Composite,
            other => Self::Other(other),
        }
    }
}

/// One piece of a vertex: what it is, how it is stored, and where.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Element {
    pub usage: u8,
    pub format: u8,
    /// Bytes from the start of the vertex in its stream.
    pub offset: u8,
    pub stream: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    /// Empty for the depth-only copies the game keeps of each section.
    pub name: String,
    pub material_id: i32,
    pub triangles: u32,
    pub start_index: u32,
    /// Where this section's vertices start in the level's data, in bytes.
    pub vertex_offset: u32,
    pub vertex_count: u32,
    pub stride: u8,
    pub primitive_kind: u8,
    pub bones_per_vertex: u8,
    /// The skeleton bone each of this section's bone numbers stands for.
    pub bones: Vec<u16>,
    pub elements: Vec<Element>,
    /// Bytes per vertex in each stream.
    pub stream_strides: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lod {
    pub kind: MeshKind,
    pub name: String,
    pub sections: Vec<Section>,
    pub wide_indices: bool,
    pub index_bytes: u32,
    pub vertex_bytes: u32,
    /// The chunk holding vertices then indices; `None` when inline.
    pub chunk: Option<[u8; 16]>,
    /// Where the data sits in the resource, for a level without a chunk.
    pub inline: Option<Range<usize>>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshSet {
    pub name: String,
    pub full_name: String,
    pub kind: MeshKind,
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
    /// Most detailed first.
    pub lods: Vec<Lod>,
}

/// A bounds-checked reader over the resource.
struct Reader<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn at(data: &'a [u8], at: usize) -> Self {
        Reader { data, at }
    }

    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.data.len());
        match end {
            Some(end) => {
                let out = &self.data[self.at..end];
                self.at = end;
                Ok(out)
            }
            None => malformed(format!("mesh wants {n} bytes at {}", self.at)),
        }
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("length checked"))
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_le_bytes(self.array()?))
    }

    /// An offset into the resource, stored as 64 bits.
    fn offset(&mut self) -> Result<usize> {
        let v = i64::from_le_bytes(self.array()?);
        match usize::try_from(v) {
            Ok(v) if v <= self.data.len() => Ok(v),
            _ => malformed(format!("mesh points outside itself, to {v}")),
        }
    }

    /// The zero-ended name at `at`, or nothing for a null offset.
    fn name(&self, at: usize) -> Result<String> {
        if at == 0 {
            return Ok(String::new());
        }
        let rest = &self.data[at..];
        match rest.iter().position(|&b| b == 0) {
            Some(len) => Ok(rest[..len].iter().map(|&b| char::from(b)).collect()),
            None => malformed(format!("mesh name at {at} never ends")),
        }
    }
}

fn section(r: &mut Reader<'_>) -> Result<Section> {
    r.take(8)?;
    let name_at = r.offset()?;
    let material_id = r.i32()?;
    let triangles = r.u32()?;
    let start_index = r.u32()?;
    let vertex_offset = r.u32()?;
    let vertex_count = r.u32()?;
    let stride = r.u8()?;
    let primitive_kind = r.u8()?;
    let bones_per_vertex = r.u8()?;
    let bone_count = r.u8()?;
    let bones_at = r.offset()?;
    let mut elements = Vec::with_capacity(16);
    for _ in 0..16 {
        elements.push(Element {
            usage: r.u8()?,
            format: r.u8()?,
            offset: r.u8()?,
            stream: r.u8()?,
        });
    }
    let mut stream_strides = Vec::with_capacity(4);
    for _ in 0..4 {
        stream_strides.push(r.u8()?);
        r.u8()?; // class
    }
    let element_count = usize::from(r.u8()?).min(16);
    let stream_count = usize::from(r.u8()?).min(4);
    elements.truncate(element_count);
    stream_strides.truncate(stream_count);
    // Padding, UV ratios and bytes whose meaning is not known.
    r.take(2 + 24 + 44)?;
    let mut bones = Vec::with_capacity(usize::from(bone_count));
    if bone_count > 0 {
        let mut b = Reader::at(r.data, bones_at);
        for _ in 0..bone_count {
            bones.push(b.u16()?);
        }
    }
    Ok(Section {
        name: r.name(name_at)?,
        material_id,
        triangles,
        start_index,
        vertex_offset,
        vertex_count,
        stride,
        primitive_kind,
        bones_per_vertex,
        bones,
        elements,
        stream_strides,
    })
}

fn lod(data: &[u8], at: usize) -> Result<Lod> {
    let mut r = Reader::at(data, at);
    let kind = MeshKind::from(r.u32()?);
    r.u32()?; // most instances
    let section_count = usize::try_from(r.i32()?).unwrap_or(usize::MAX);
    let sections_at = r.offset()?;
    if section_count > MAX_SECTIONS {
        return malformed(format!("mesh claims {section_count} sections"));
    }
    r.take(4 * 12)?; // sections by draw category
    r.u32()?; // flags
    let wide_indices = r.i32()? == 1;
    let index_bytes = r.u32()?;
    let vertex_bytes = r.u32()?;
    r.i32()?; // adjacency size
    let chunk: [u8; 16] = r.array()?;
    r.u32()?; // inline offset
    r.take(8)?; // adjacency
    r.take(8)?; // debug name
    let name_at = r.offset()?;

    let mut s = Reader::at(data, sections_at);
    let mut sections = Vec::with_capacity(section_count);
    for i in 0..section_count {
        s.at = sections_at + i * SECTION_LEN;
        sections.push(section(&mut s)?);
    }
    Ok(Lod {
        kind,
        name: r.name(name_at)?,
        sections,
        wide_indices,
        index_bytes,
        vertex_bytes,
        chunk: chunk.iter().any(|&b| b != 0).then_some(chunk),
        inline: None,
    })
}

impl MeshSet {
    /// Parse a MeshSet resource.  `meta` is the resource's meta from its
    /// bundle listing; pass an empty slice when it is not at hand, and
    /// levels of detail without a chunk will have no data.
    pub fn parse(res: &[u8], meta: &[u8]) -> Result<Self> {
        let mut r = Reader::at(res, 0);
        let mut bbox = [0f32; 8];
        for v in &mut bbox {
            *v = r.f32()?;
        }
        let mut lod_at = [0usize; 6];
        for at in &mut lod_at {
            *at = r.offset()?;
        }
        let full_name_at = r.offset()?;
        let name_at = r.offset()?;
        r.u32()?; // name hash
        let kind = MeshKind::from(r.u32()?);
        r.u32()?; // flags
        let lod_count = usize::from(r.u16()?);
        if lod_count > lod_at.len() {
            return malformed(format!("mesh claims {lod_count} levels of detail"));
        }
        let mut lods = lod_at[..lod_count]
            .iter()
            .map(|&at| lod(res, at))
            .collect::<Result<Vec<_>>>()?;

        if let Some(mut at) = inline_start(meta) {
            for l in lods.iter_mut().filter(|l| l.chunk.is_none()) {
                let len = l.vertex_bytes as usize + l.index_bytes as usize;
                match at.checked_add(len).filter(|&end| end <= res.len()) {
                    Some(end) => l.inline = Some(at..end),
                    None => return malformed("mesh's inline data runs past its end"),
                }
                at = (at + len).next_multiple_of(16);
            }
        }
        Ok(MeshSet {
            name: r.name(name_at)?,
            full_name: r.name(full_name_at)?,
            kind,
            bbox_min: [bbox[0], bbox[1], bbox[2]],
            bbox_max: [bbox[4], bbox[5], bbox[6]],
            lods,
        })
    }
}

/// Where inline data starts, from the resource's meta, when it has any.
fn inline_start(meta: &[u8]) -> Option<usize> {
    let at = u32::from_le_bytes(meta.get(..4)?.try_into().ok()?);
    let size = u32::from_le_bytes(meta.get(4..8)?.try_into().ok()?);
    (at != 0 && size != 0).then_some(at as usize)
}

/// Decode a sixteen-bit float.
pub fn half_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exponent = i32::from((h >> 10) & 0x1F);
    let fraction = f32::from(h & 0x3FF);
    sign * match exponent {
        0 => fraction * 2f32.powi(-24),
        31 if fraction == 0.0 => f32::INFINITY,
        31 => f32::NAN,
        e => (1.0 + fraction / 1024.0) * 2f32.powi(e - 15),
    }
}

/// How a format stores one component, and how many it has.
#[derive(Clone, Copy)]
enum Scalar {
    F32,
    F16,
    I8,
    I8Norm,
    U8,
    U8Norm,
    I16,
    I16Norm,
    U16,
    U16Norm,
}

impl Scalar {
    fn size(self) -> usize {
        match self {
            Scalar::F32 => 4,
            Scalar::F16 | Scalar::I16 | Scalar::I16Norm | Scalar::U16 | Scalar::U16Norm => 2,
            Scalar::I8 | Scalar::I8Norm | Scalar::U8 | Scalar::U8Norm => 1,
        }
    }

    fn read(self, b: &[u8]) -> f32 {
        match self {
            Scalar::F32 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
            Scalar::F16 => half_to_f32(u16::from_le_bytes([b[0], b[1]])),
            Scalar::I8 => f32::from(b[0] as i8),
            Scalar::I8Norm => f32::from(b[0] as i8) / 127.0,
            Scalar::U8 => f32::from(b[0]),
            Scalar::U8Norm => f32::from(b[0]) / 255.0,
            Scalar::I16 => f32::from(i16::from_le_bytes([b[0], b[1]])),
            Scalar::I16Norm => f32::from(i16::from_le_bytes([b[0], b[1]])) / 32767.0,
            Scalar::U16 => f32::from(u16::from_le_bytes([b[0], b[1]])),
            Scalar::U16Norm => f32::from(u16::from_le_bytes([b[0], b[1]])) / 65535.0,
        }
    }
}

fn format(code: u8) -> Option<(Scalar, usize)> {
    Some(match code {
        0x01..=0x04 => (Scalar::F32, usize::from(code)),
        0x05..=0x08 => (Scalar::F16, usize::from(code - 0x04)),
        0x0A => (Scalar::I8, 4),
        0x0B => (Scalar::I8Norm, 4),
        0x0C => (Scalar::U8, 4),
        0x0D => (Scalar::U8Norm, 4),
        0x0E..=0x11 => (Scalar::I16, usize::from(code - 0x0D)),
        0x12..=0x15 => (Scalar::I16Norm, usize::from(code - 0x11)),
        0x16 => (Scalar::U16, 2),
        0x17 => (Scalar::U16, 4),
        0x18 => (Scalar::U16Norm, 2),
        0x19 => (Scalar::U16Norm, 4),
        0x32 => (Scalar::U8Norm, 1),
        _ => return None,
    })
}

impl Section {
    /// One element of every vertex, as up to four numbers each (the rest
    /// zero).  `None` when the section has no element of that usage.
    ///
    /// `data` is the level of detail's chunk or inline data.
    pub fn attribute(&self, data: &[u8], usage: u8) -> Result<Option<Vec<[f32; 4]>>> {
        let Some(el) = self.elements.iter().find(|e| e.usage == usage) else {
            return Ok(None);
        };
        let Some((scalar, count)) = format(el.format) else {
            return malformed(format!("vertex format 0x{:02x} is not read yet", el.format));
        };
        let stream = usize::from(el.stream);
        let Some(&stride) = self.stream_strides.get(stream) else {
            return malformed(format!(
                "vertex element in stream {stream}, which is not there"
            ));
        };
        let (stride, n) = (usize::from(stride), self.vertex_count as usize);
        // Streams sit one after another, each holding every vertex.
        let before: usize = self.stream_strides[..stream]
            .iter()
            .map(|&s| usize::from(s) * n)
            .sum();
        let start = self.vertex_offset as usize + before;
        let within = usize::from(el.offset);
        if within + scalar.size() * count > stride {
            return malformed("vertex element runs past its vertex");
        }
        let Some(block) = start
            .checked_add(stride * n)
            .and_then(|end| data.get(start..end))
        else {
            return malformed(format!(
                "{n} vertices of {stride} bytes at {start} run past the data's {} bytes",
                data.len()
            ));
        };
        Ok(Some(
            block
                .chunks_exact(stride.max(1))
                .map(|v| {
                    let mut out = [0f32; 4];
                    for (k, slot) in out.iter_mut().take(count).enumerate() {
                        *slot = scalar.read(&v[within + k * scalar.size()..]);
                    }
                    out
                })
                .collect(),
        ))
    }

    pub fn positions(&self, data: &[u8]) -> Result<Vec<[f32; 3]>> {
        match self.attribute(data, usage::POSITION)? {
            Some(v) => Ok(v.iter().map(|p| [p[0], p[1], p[2]]).collect()),
            None => malformed(format!("section {:?} has no position element", self.name)),
        }
    }

    /// The first set of texture coordinates, when the section has one.
    pub fn uvs(&self, data: &[u8]) -> Result<Option<Vec<[f32; 2]>>> {
        Ok(self
            .attribute(data, usage::UV0)?
            .map(|v| v.iter().map(|p| [p[0], p[1]]).collect()))
    }
}

impl Lod {
    /// A section's triangles as vertex numbers within that section.
    pub fn indices(&self, section: &Section, data: &[u8]) -> Result<Vec<u32>> {
        let width = if self.wide_indices { 4 } else { 2 };
        let start = self.vertex_bytes as usize + section.start_index as usize * width;
        let count = section.triangles as usize * 3;
        let Some(bytes) = start
            .checked_add(count * width)
            .and_then(|end| data.get(start..end))
        else {
            return malformed(format!(
                "{count} indices at {start} run past the data's {} bytes",
                data.len()
            ));
        };
        Ok(if self.wide_indices {
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|b| u32::from_le_bytes(*b))
                .collect()
        } else {
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u32::from(u16::from_le_bytes(*b)))
                .collect()
        })
    }
}
