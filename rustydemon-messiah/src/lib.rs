//! Reader for assets of NetEase's Messiah engine, as shipped by Diablo
//! Immortal inside its MPK packages.
//!
//! ## Mesh objects
//!
//! A mesh is a `.MESSIAH` object that names its vertex layouts:
//!
//! ```text
//! [8]  ".MESSIAH"
//! u32  version (8)
//! u32  unknown
//! u16  flag: 0 plain, 2 quantised (see below)
//! u16  submesh count
//! u32  vertex count
//! u32  index count
//! 4 *  (u16 length, layout name)   e.g. "P3F", "Q4H_T2H", "W4B_I4B", "None"
//! 6 f32 bounding box min, max
//! 4 f32 bounding sphere centre, radius
//! submesh count * 4 u32: start index, index count, start vertex, vertex count
//! indices (u16, or u32 above 65535 vertices), absolute into the vertex list
//! one stream per layout that is not "None", vertex count entries each
//! submesh count * 52 bytes of per-submesh bounds
//! ```
//!
//! With flag 2 the indices and streams are quantised instead. The indices,
//! then each element of each stream in layout order, are stored as
//!
//! ```text
//! u32  value count
//! f32  range, f32 minimum        (F and H elements only)
//! u8   bits per value
//! values packed least significant bit first, rounded up to whole bytes
//! ```
//!
//! and a float element's value is `minimum + q / (2^bits - 1) * range`.
//!
//! A layout name is elements joined by `_`: a letter for the meaning
//! (P position, N normal, T texture coordinate, Q tangent frame, C colour,
//! W bone weights, I bone indices), a component count, and a type letter
//! (F f32, H f16, B byte).

// Every number here comes from a file: no index or sum goes unchecked.
#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)
)]

pub mod glossary;
pub mod material;
pub mod repository;
pub mod texture;

#[cfg(test)]
mod glossary_tests;
#[cfg(test)]
mod material_tests;
#[cfg(test)]
mod repo_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod texture_tests;

/// Errors from reading a Messiah asset.
#[derive(Debug, thiserror::Error)]
pub enum MessiahError {
    #[error("not a Messiah mesh object")]
    NotAMesh,
    #[error("mesh object is malformed: {0}")]
    Malformed(String),
}

/// One draw range of a mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Submesh {
    pub start_index: u32,
    pub index_count: u32,
    pub start_vertex: u32,
    pub vertex_count: u32,
}

/// Geometry decoded from a mesh object.
#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub positions: Vec<[f32; 3]>,
    /// First texture coordinate set, or zeros when the mesh has none.
    pub uvs: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
    pub submeshes: Vec<Submesh>,
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
    /// Layout name of each vertex stream, in file order.
    pub formats: Vec<String>,
}

const MAGIC: &[u8; 8] = b".MESSIAH";
const SUBMESH_BOUNDS: usize = 52;

/// Cheap check for a mesh object: the magic, then a vertex layout name
/// where the first one belongs.
pub fn looks_like_mesh(data: &[u8]) -> bool {
    if data.len() < 32 || !data.starts_with(MAGIC) {
        return false;
    }
    let Some((len, rest)) = data.get(28..).and_then(|d| d.split_first_chunk::<2>()) else {
        return false;
    };
    rest.get(..usize::from(u16::from_le_bytes(*len)))
        .and_then(|n| std::str::from_utf8(n).ok())
        .is_some_and(|n| n.starts_with("P3F"))
}

#[derive(Clone, Copy)]
struct Element {
    meaning: u8,
    count: usize,
    kind: u8,
    offset: usize,
}

impl Element {
    fn size(self) -> usize {
        let width = if self.kind == b'F' {
            4
        } else if self.kind == b'H' {
            2
        } else {
            1
        };
        // The count is 1 to 4.
        self.count.saturating_mul(width)
    }
}

/// Split a layout name into elements with their byte offsets in a vertex.
fn parse_layout(name: &str) -> Result<(Vec<Element>, usize), MessiahError> {
    if name == "None" {
        return Ok((Vec::new(), 0));
    }
    let mut elements = Vec::new();
    let mut offset = 0;
    for token in name.split('_') {
        let e = match *token.as_bytes() {
            [meaning, digit @ b'1'..=b'4', kind @ (b'F' | b'H' | b'B')]
                if meaning.is_ascii_uppercase() =>
            {
                Element {
                    meaning,
                    count: usize::from(digit.saturating_sub(b'0')),
                    kind,
                    offset,
                }
            }
            _ => {
                return Err(MessiahError::Malformed(format!(
                    "unknown vertex element {token:?} in {name:?}"
                )))
            }
        };
        offset = offset
            .checked_add(e.size())
            .ok_or_else(|| MessiahError::Malformed(format!("layout {name:?} is too large")))?;
        elements.push(e);
    }
    Ok((elements, offset))
}

impl Mesh {
    /// Decode a mesh object.
    pub fn parse(data: &[u8]) -> Result<Self, MessiahError> {
        if !looks_like_mesh(data) {
            return Err(MessiahError::NotAMesh);
        }
        let mut r = Reader { data, pos: 8 };
        let _version = r.u32()?;
        let _unknown = r.u32()?;
        let flag = r.u16()?;
        let submesh_count = r.u16()? as usize;
        let vertex_count = r.u32()? as usize;
        let index_count = r.u32()? as usize;
        if flag != 0 && flag != 2 {
            return Err(MessiahError::Malformed(format!("unknown flag {flag}")));
        }

        let mut layouts = Vec::new();
        for _ in 0..4 {
            let len = r.u16()? as usize;
            let name = std::str::from_utf8(r.take(len)?)
                .map_err(|_| MessiahError::Malformed("layout name is not text".into()))?;
            if name != "None" {
                let (elements, stride) = parse_layout(name)?;
                layouts.push((name.to_owned(), elements, stride));
            }
        }

        let bbox_min = [r.f32()?, r.f32()?, r.f32()?];
        let bbox_max = [r.f32()?, r.f32()?, r.f32()?];
        r.take(16)?; // bounding sphere

        let mut submeshes = Vec::with_capacity(submesh_count);
        for _ in 0..submesh_count {
            submeshes.push(Submesh {
                start_index: r.u32()?,
                index_count: r.u32()?,
                start_vertex: r.u32()?,
                vertex_count: r.u32()?,
            });
        }

        let (indices, positions, uvs) = if flag == 2 {
            read_quantised(&mut r, &layouts, vertex_count, index_count)?
        } else {
            read_plain(&mut r, &layouts, vertex_count, index_count)?
        };
        if indices.len() != index_count {
            return Err(MessiahError::Malformed(format!(
                "{} indices, header says {index_count}",
                indices.len()
            )));
        }
        if let Some(&bad) = indices.iter().find(|&&i| i as usize >= vertex_count) {
            return Err(MessiahError::Malformed(format!(
                "index {bad} past {vertex_count} vertices"
            )));
        }
        for s in &submeshes {
            let fits = |start: u32, count: u32, len: usize| {
                u64::from(start)
                    .checked_add(u64::from(count))
                    .is_some_and(|end| end <= len as u64)
            };
            if !fits(s.start_index, s.index_count, indices.len())
                || !fits(s.start_vertex, s.vertex_count, vertex_count)
            {
                return Err(MessiahError::Malformed(format!(
                    "submesh {}+{} indices, {}+{} vertices runs past the {} and {} there are",
                    s.start_index,
                    s.index_count,
                    s.start_vertex,
                    s.vertex_count,
                    indices.len(),
                    vertex_count
                )));
            }
        }
        if positions.as_ref().is_some_and(|p| p.len() != vertex_count) {
            return Err(MessiahError::Malformed(
                "position count does not match".into(),
            ));
        }
        if uvs.as_ref().is_some_and(|u| u.len() != vertex_count) {
            return Err(MessiahError::Malformed("UV count does not match".into()));
        }

        let expected_end = SUBMESH_BOUNDS
            .checked_mul(submesh_count)
            .and_then(|n| r.pos.checked_add(n))
            .ok_or_else(|| MessiahError::Malformed("submesh bounds are too large".into()))?;
        if expected_end != data.len() {
            return Err(MessiahError::Malformed(format!(
                "mesh ends at byte {expected_end}, object is {} bytes",
                data.len()
            )));
        }
        let positions =
            positions.ok_or_else(|| MessiahError::Malformed("no P3F position element".into()))?;
        let uvs = uvs.unwrap_or_else(|| vec![[0.0, 0.0]; vertex_count]);

        Ok(Mesh {
            positions,
            uvs,
            indices,
            submeshes,
            bbox_min,
            bbox_max,
            formats: layouts.into_iter().map(|(name, _, _)| name).collect(),
        })
    }
}

type Layout = (String, Vec<Element>, usize);
type Decoded = (Vec<u32>, Option<Vec<[f32; 3]>>, Option<Vec<[f32; 2]>>);

/// Indices and streams stored as plain arrays (flag 0).
fn read_plain(
    r: &mut Reader<'_>,
    layouts: &[Layout],
    vertex_count: usize,
    index_count: usize,
) -> Result<Decoded, MessiahError> {
    let wide = vertex_count > 0xFFFF;
    let index_bytes = r.take(
        index_count
            .checked_mul(if wide { 4 } else { 2 })
            .ok_or_else(|| MessiahError::Malformed(format!("{index_count} indices")))?,
    )?;
    let indices: Vec<u32> = if wide {
        index_bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| u32::from_le_bytes(*c))
            .collect()
    } else {
        index_bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u32::from(u16::from_le_bytes(*c)))
            .collect()
    };

    let mut positions = None;
    let mut uvs = None;
    for (_, elements, stride) in layouts {
        let stream = r.take(stride.checked_mul(vertex_count).ok_or_else(|| {
            MessiahError::Malformed(format!("{vertex_count} vertices of {stride} bytes"))
        })?)?;
        let vertices = stream.chunks_exact(*stride);
        let outside = || MessiahError::Malformed("vertex element runs past its vertex".into());
        for e in elements {
            match (e.meaning, e.count, e.kind) {
                (b'P', 3, b'F') if positions.is_none() => {
                    positions = Some(
                        vertices
                            .clone()
                            .map(|v| {
                                let p = v.get(e.offset..)?;
                                Some([f32_at(p, 0)?, f32_at(p, 4)?, f32_at(p, 8)?])
                            })
                            .collect::<Option<Vec<_>>>()
                            .ok_or_else(outside)?,
                    );
                }
                (b'T', 2, kind @ (b'F' | b'H')) if uvs.is_none() => {
                    let read = |v: &[u8], o: usize| {
                        if kind == b'H' {
                            f16_at(v, o)
                        } else {
                            f32_at(v, o)
                        }
                    };
                    let step = e.size() / 2;
                    uvs = Some(
                        vertices
                            .clone()
                            .map(|v| {
                                let t = v.get(e.offset..)?;
                                Some([read(t, 0)?, read(t, step)?])
                            })
                            .collect::<Option<Vec<_>>>()
                            .ok_or_else(outside)?,
                    );
                }
                _ => {}
            }
        }
    }

    Ok((indices, positions, uvs))
}

/// Indices and streams stored quantised and bit packed (flag 2).
fn read_quantised(
    r: &mut Reader<'_>,
    layouts: &[Layout],
    vertex_count: usize,
    index_count: usize,
) -> Result<Decoded, MessiahError> {
    let indices = read_packed(r, false)?.0;
    if indices.len() != index_count {
        return Err(MessiahError::Malformed("index count does not match".into()));
    }
    let mut positions = None;
    let mut uvs = None;
    for (_, elements, _) in layouts {
        for e in elements {
            let (q, scale) = read_packed(r, e.kind != b'B')?;
            if e.count.checked_mul(vertex_count) != Some(q.len()) {
                return Err(MessiahError::Malformed(format!(
                    "element holds {} values, expected {} for each of {vertex_count} vertices",
                    q.len(),
                    e.count
                )));
            }
            let value = |raw: u32| scale.map_or(raw as f32, |(min, step)| min + raw as f32 * step);
            match (e.meaning, e.count) {
                (b'P', 3) if positions.is_none() => {
                    // The length check above makes this one chunk per vertex.
                    positions = Some(q.as_chunks::<3>().0.iter().map(|c| c.map(value)).collect());
                }
                (b'T', 2) if uvs.is_none() => {
                    uvs = Some(q.as_chunks::<2>().0.iter().map(|c| c.map(value)).collect());
                }
                _ => {}
            }
        }
    }
    Ok((indices, positions, uvs))
}

/// Raw values of a packed run and, for float elements, (minimum, step).
type Packed = (Vec<u32>, Option<(f32, f32)>);

/// One packed run: count, (range, minimum,) bits, values. Returns the raw
/// values and, for float elements, (minimum, step).
fn read_packed(r: &mut Reader<'_>, float: bool) -> Result<Packed, MessiahError> {
    let count = r.u32()? as usize;
    let range_min = if float {
        Some((r.f32()?, r.f32()?))
    } else {
        None
    };
    let [bits] = r.array::<1>()?;
    let bits = u32::from(bits);
    if bits > 32 {
        return Err(MessiahError::Malformed(format!("{bits} bits per value")));
    }
    // At zero bits a run takes no input, so nothing but this ties its
    // count to the file. No run can hold more values than the file has bits.
    let most = r.data.len().saturating_mul(8);
    let packed = count
        .checked_mul(bits as usize)
        .filter(|_| count <= most)
        .ok_or_else(|| MessiahError::Malformed(format!("a run of {count} values")))?;
    let mut bytes = r.take(packed.div_ceil(8))?.iter();
    let mut values = Vec::with_capacity(count);
    let (mut acc, mut held) = (0u64, 0u32);
    let mask = if bits == 32 {
        u64::from(u32::MAX)
    } else {
        (1u64 << bits).saturating_sub(1)
    };
    for _ in 0..count {
        // Fewer than bits are held here, and bits is at most 32.
        while held < bits {
            let byte = bytes
                .next()
                .ok_or_else(|| MessiahError::Malformed("packed run ends early".into()))?;
            acc |= u64::from(*byte) << held;
            held = held.saturating_add(8);
        }
        values.push((acc & mask) as u32);
        acc >>= bits;
        // At least bits are held here.
        held = held.saturating_sub(bits);
    }
    let scale = range_min.map(|(range, min)| {
        let top = if bits == 0 { 1.0 } else { mask as f32 };
        (min, range / top)
    });
    Ok((values, scale))
}

fn f32_at(v: &[u8], o: usize) -> Option<f32> {
    v.get(o..)?
        .first_chunk::<4>()
        .map(|b| f32::from_le_bytes(*b))
}

fn f16_at(v: &[u8], o: usize) -> Option<f32> {
    v.get(o..)?
        .first_chunk::<2>()
        .map(|b| f16_to_f32(u16::from_le_bytes(*b)))
}

fn f16_to_f32(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 0x1f);
    let mant = f32::from(h & 0x3ff);
    match exp {
        0 => sign * mant * 2f32.powi(-24),
        31 => {
            if mant == 0.0 {
                sign * f32::INFINITY
            } else {
                f32::NAN
            }
        }
        // The exponent is 1 to 30 here.
        _ => sign * (1.0 + mant / 1024.0) * 2f32.powi(exp.saturating_sub(15)),
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], MessiahError> {
        let truncated = || MessiahError::Malformed(format!("truncated at byte {}", self.pos));
        let end = self.pos.checked_add(n).ok_or_else(truncated)?;
        let s = self.data.get(self.pos..end).ok_or_else(truncated)?;
        self.pos = end;
        Ok(s)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], MessiahError> {
        let at = self.pos;
        self.take(N)?
            .first_chunk::<N>()
            .copied()
            .ok_or_else(|| MessiahError::Malformed(format!("truncated at byte {at}")))
    }

    fn u16(&mut self) -> Result<u16, MessiahError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    fn u32(&mut self) -> Result<u32, MessiahError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    fn f32(&mut self) -> Result<f32, MessiahError> {
        Ok(f32::from_bits(self.u32()?))
    }
}
