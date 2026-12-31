//! A `SkeletalMesh` object: its bones, materials and the geometry of each
//! level of detail.
//!
//! After the object's [`properties`](mod@crate::properties) and the flag
//! for an id that follows them:
//!
//! ```text
//! [2]   flags for what was left out of the cooked data
//! [28]  bounds: a centre, a box's half size and a radius, as floats
//! i32   count of materials, each:
//!         i32   the material, an object of the package
//!         name  its slot
//!         i32   1 when another name follows, then that name
//!         [24]  how its texture coordinates are scaled
//! i32   count of bones, each a name and the i32 place of its parent
//! i32   the same count again, then for each bone its rest pose:
//!         a rotation of four floats, a translation of three and a
//!         scale of three
//! i32   count of a name-to-bone map, each a name and an i32
//! i32   1 for cooked data
//! i32   count of levels of detail
//! ```
//!
//! Each level of detail:
//!
//! ```text
//! [2]   flags
//! i32   1 when this level was left out of the cooked data: it ends here
//! i32   1 when its buffers follow
//! u32   count of the bones it needs, each a u16
//! u32   count of sections, each:
//!         [2]   flags
//!         u16   material
//!         u32   first index, u32 count of triangles
//!         i32   recompute tangents, u8 channel, i32 cast shadow
//!         u32   first vertex
//!         u32   count of cloth mappings, 64 bytes each
//!         u32   count of bones in its bone map, each a u16
//!         i32   count of vertices, i32 most bones a vertex follows
//!         [22]  cloth
//!         u32   count of duplicated vertices, each a u32
//!         u32   count of the pairs that index them, 8 bytes each
//!         i32   1 when the section is off
//! u32   count of active bones, each a u16
//! u32   size of the buffers that follow
//! [2]   flags, u8 size of an index
//!       indices, as an array
//! u32   size of a position, u32 count of vertices
//!       positions, as an array of three floats
//! [2]   flags, u32 texture coordinates per vertex, u32 count of
//!       vertices, i32 1 for float coordinates, i32 1 for wide tangents
//!       tangents and normals, as an array of two packed vectors, or
//!       for wide tangents of two vectors of four 16-bit parts
//!       texture coordinates, as an array of two half floats or floats
//!       Torchlight: Infinite only: an array of one packed vector per
//!       vertex, a copy of the normal
//! [2]   flags, i32 1 for a varying count of bones, u32 most bones,
//!       u32 count of weights, u32 count of vertices, i32 1 for wide
//!       bone numbers
//!       weights, as an array of bytes: for each vertex the places of
//!       its four or eight bones in the section's bone map, then as
//!       many weights
//!       more, up to the size the buffers were said to take
//! ```
//!
//! An array is a u32 size of one element, a u32 count, and the bytes.  A
//! packed vector is four signed bytes, each 127 for one.

use crate::{bytes::Bytes, package, properties, PakError};

/// A material slot of a mesh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Material {
    /// The material, numbered as the [`package`](mod@crate::package) docs
    /// say: below zero for an import.
    pub object: i32,
    pub slot: String,
}

/// A bone and its rest pose, relative to its parent.
#[derive(Debug, Clone, PartialEq)]
pub struct Bone {
    pub name: String,
    /// The parent's place in the list, or `None` for a root.
    pub parent: Option<usize>,
    /// A quaternion: x, y, z, w.
    pub rotation: [f32; 4],
    pub translation: [f32; 3],
    pub scale: [f32; 3],
}

/// A run of triangles drawn with one material.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Section {
    /// Place in [`SkeletalMesh::materials`].
    pub material: usize,
    pub first_index: usize,
    pub triangles: usize,
    pub first_vertex: usize,
    pub vertices: usize,
    /// The bones its vertices follow, as places in [`SkeletalMesh::bones`].
    /// A vertex names a bone by its place in this list.
    pub bone_map: Vec<u16>,
}

/// The bones one vertex follows: places in its section's bone map, and
/// how much it follows each, out of 255.  A mesh keeps four or eight for
/// a vertex; with four the rest are zero.  A place can be past the end of
/// the map: check it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Weights {
    pub bones: [u8; 8],
    pub weights: [u8; 8],
}

/// One level of detail.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lod {
    pub sections: Vec<Section>,
    /// Three to a triangle, each a place in the vertex lists.
    pub indices: Vec<u32>,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    /// The first set of texture coordinates.
    pub uvs: Vec<[f32; 2]>,
    pub weights: Vec<Weights>,
}

/// A mesh that bones move.
#[derive(Debug, Clone, PartialEq)]
pub struct SkeletalMesh {
    pub materials: Vec<Material>,
    pub bones: Vec<Bone>,
    /// Most detailed first.  A level left out of the cooked data is not
    /// listed.
    pub lods: Vec<Lod>,
}

/// The most levels of detail a mesh is read with.
pub const MAX_LODS: usize = 16;
/// The most sections one level of detail is read with.
pub const MAX_SECTIONS: usize = 256;
/// The most materials a mesh is read with.
pub const MAX_MATERIALS: usize = 256;
/// The most bones a mesh is read with: a bone map names them in 16 bits.
pub const MAX_BONES: usize = 65_536;

fn bad(what: impl Into<String>) -> PakError {
    PakError::Malformed(what.into())
}

fn unsupported(what: &str) -> PakError {
    PakError::Unsupported(what.into())
}

/// A count kept as a signed number, of things that each take at least
/// `each` bytes, and no more than `most` of them.
fn count(r: &mut Bytes, each: usize, most: usize, what: &str) -> Result<usize, PakError> {
    let n = usize::try_from(r.i32()?).map_err(|_| bad(format!("a count of {what} below zero")))?;
    match n.checked_mul(each) {
        Some(bytes) if n <= most && bytes <= r.left() => Ok(n),
        _ => Err(bad(format!("a count of {n} {what} does not fit"))),
    }
}

/// An array: the size of one element, a count, and the bytes.  The size
/// must be one of `sizes`.
fn array<'a>(
    r: &mut Bytes<'a>,
    sizes: &[usize],
    what: &str,
) -> Result<(usize, &'a [u8]), PakError> {
    let each = usize::try_from(r.u32()?).map_err(|_| bad("an element size"))?;
    let n = usize::try_from(r.u32()?).map_err(|_| bad("an element count"))?;
    if !sizes.contains(&each) {
        return Err(unsupported(&format!("{what} of {each} bytes each")));
    }
    let bytes = n
        .checked_mul(each)
        .ok_or_else(|| bad(format!("{what} too long to count")))?;
    Ok((each, r.take(bytes)?))
}

fn floats<const N: usize>(r: &mut Bytes) -> Result<[f32; N], PakError> {
    let mut out = [0.0; N];
    for f in &mut out {
        *f = r.f32()?;
    }
    Ok(out)
}

/// A packed vector's first three parts as floats from -1 to 1.
fn unpacked(v: [u8; 4]) -> [f32; 3] {
    let [x, y, z, _] = v.map(|b| (f32::from(b.cast_signed()) / 127.0).max(-1.0));
    [x, y, z]
}

impl SkeletalMesh {
    /// Read a mesh from its object's data, with the package's names.
    pub fn parse(names: &[String], data: &[u8]) -> Result<SkeletalMesh, PakError> {
        let r = &mut Bytes::new(data);
        properties::read(names, r)?;
        if r.i32()? != 0 {
            r.take(16)?;
        }
        r.take(2)?;
        r.take(28)?;

        let n = count(r, 40, MAX_MATERIALS, "materials")?;
        let mut materials = Vec::with_capacity(n);
        for _ in 0..n {
            let object = r.i32()?;
            let slot = package::name(names, r)?;
            if r.i32()? != 0 {
                package::name(names, r)?;
            }
            r.take(24)?;
            materials.push(Material { object, slot });
        }

        let bones = reference_skeleton(names, r)?;

        if r.i32()? == 0 {
            return Err(unsupported("meshes that are not cooked"));
        }
        let n = count(r, 10, MAX_LODS, "levels of detail")?;
        let mut lods = Vec::with_capacity(n);
        for _ in 0..n {
            if let Some(lod) = read_lod(r, materials.len(), bones.len())? {
                lods.push(lod);
            }
        }
        Ok(SkeletalMesh {
            materials,
            bones,
            lods,
        })
    }
}

/// The bones of a mesh or of a skeleton: each bone's name and parent,
/// each bone's rest pose, and a table from name to place, which is
/// passed over.  A bone's parent comes before it.
pub(crate) fn reference_skeleton(names: &[String], r: &mut Bytes) -> Result<Vec<Bone>, PakError> {
    let n = count(r, 12, MAX_BONES, "bones")?;
    let mut bones = Vec::with_capacity(n);
    for at in 0..n {
        let name = package::name(names, r)?;
        let parent = match r.i32()? {
            -1 => None,
            p => Some(
                usize::try_from(p)
                    .ok()
                    .filter(|p| *p < at)
                    .ok_or_else(|| bad(format!("bone {at} has parent {p}")))?,
            ),
        };
        bones.push(Bone {
            name,
            parent,
            rotation: [0.0, 0.0, 0.0, 1.0],
            translation: [0.0; 3],
            scale: [1.0; 3],
        });
    }
    if count(r, 40, MAX_BONES, "rest poses")? != bones.len() {
        return Err(bad("the rest poses do not match the bones"));
    }
    for bone in &mut bones {
        bone.rotation = floats(r)?;
        bone.translation = floats(r)?;
        bone.scale = floats(r)?;
    }
    let n = count(r, 12, bones.len(), "bone names")?;
    r.take(n.checked_mul(12).ok_or_else(|| bad("bone names"))?)?;
    Ok(bones)
}

/// One level of detail, or `None` for one left out of the cooked data.
fn read_lod(r: &mut Bytes, materials: usize, bones: usize) -> Result<Option<Lod>, PakError> {
    r.take(2)?;
    let cooked_out = r.i32()? != 0;
    let inlined = r.i32()? != 0;
    let n = r.count(2)?;
    r.take(n.checked_mul(2).ok_or_else(|| bad("required bones"))?)?;
    if cooked_out {
        return Ok(None);
    }
    if !inlined {
        return Err(unsupported("meshes with their buffers in another file"));
    }

    let n = r.count(57)?;
    if n > MAX_SECTIONS {
        return Err(bad(format!("{n} sections")));
    }
    let mut sections = Vec::with_capacity(n);
    for _ in 0..n {
        r.take(2)?;
        let material = usize::from(r.u16()?);
        let first_index = r.u32()?;
        let triangles = r.u32()?;
        r.take(9)?;
        let first_vertex = r.u32()?;
        let cloth = r.count(64)?;
        r.take(cloth.checked_mul(64).ok_or_else(|| bad("cloth"))?)?;
        let mapped = r.count(2)?;
        let mut bone_map = Vec::with_capacity(mapped);
        for _ in 0..mapped {
            let bone = r.u16()?;
            if usize::from(bone) >= bones {
                return Err(bad(format!("a section follows bone {bone} of {bones}")));
            }
            bone_map.push(bone);
        }
        let vertices = r.i32()?;
        r.take(4)?;
        r.take(22)?;
        let doubled = r.count(4)?;
        r.take(
            doubled
                .checked_mul(4)
                .ok_or_else(|| bad("doubled vertices"))?,
        )?;
        let pairs = r.count(8)?;
        r.take(
            pairs
                .checked_mul(8)
                .ok_or_else(|| bad("doubled vertices"))?,
        )?;
        r.take(4)?;
        if material >= materials {
            return Err(bad(format!("a section drawn with material {material}")));
        }
        let wide = |n: u32| usize::try_from(n).map_err(|_| bad("a section's place"));
        sections.push(Section {
            material,
            first_index: wide(first_index)?,
            triangles: wide(triangles)?,
            first_vertex: wide(first_vertex)?,
            vertices: usize::try_from(vertices).map_err(|_| bad("a section's vertices"))?,
            bone_map,
        });
    }
    let n = r.count(2)?;
    r.take(n.checked_mul(2).ok_or_else(|| bad("active bones"))?)?;
    let size = usize::try_from(r.u32()?).map_err(|_| bad("the size of the buffers"))?;
    let mut lod = read_buffers(&mut Bytes::new(r.take(size)?))?;

    let (indices, vertices) = (lod.indices.len(), lod.positions.len());
    for s in &sections {
        let indices_end = s
            .triangles
            .checked_mul(3)
            .and_then(|n| n.checked_add(s.first_index));
        let vertices_end = s.first_vertex.checked_add(s.vertices);
        if indices_end.is_none_or(|end| end > indices)
            || vertices_end.is_none_or(|end| end > vertices)
        {
            return Err(bad("a section runs past its buffers"));
        }
    }
    lod.sections = sections;
    Ok(Some(lod))
}

/// The buffers of one level of detail.
fn read_buffers(r: &mut Bytes) -> Result<Lod, PakError> {
    r.take(3)?;
    let (each, raw) = array(r, &[2, 4], "indices")?;
    let indices: Vec<u32> = if each == 2 {
        let (pairs, _) = raw.as_chunks::<2>();
        pairs
            .iter()
            .map(|p| u32::from(u16::from_le_bytes(*p)))
            .collect()
    } else {
        let (fours, _) = raw.as_chunks::<4>();
        fours.iter().map(|f| u32::from_le_bytes(*f)).collect()
    };

    r.take(8)?;
    let (_, raw) = array(r, &[12], "positions")?;
    let (threes, _) = raw.as_chunks::<12>();
    let positions: Vec<[f32; 3]> = threes
        .iter()
        .map(|p| {
            let (parts, _) = p.as_chunks::<4>();
            let mut out = [0.0; 3];
            for (o, part) in out.iter_mut().zip(parts) {
                *o = f32::from_le_bytes(*part);
            }
            out
        })
        .collect();
    let count = positions.len();
    if indices
        .iter()
        .any(|i| usize::try_from(*i).ok().is_none_or(|i| i >= count))
    {
        return Err(bad("an index names a vertex that is not there"));
    }

    r.take(2)?;
    let sets = usize::try_from(r.u32()?).map_err(|_| bad("texture coordinates"))?;
    r.take(4)?;
    let float_uvs = r.i32()? != 0;
    let wide_tangents = r.i32()? != 0;
    // A tangent and a normal, each four parts of 8 bits or of 16.
    let normals: Vec<[f32; 3]> = if wide_tangents {
        let (_, raw) = array(r, &[16], "tangents")?;
        let (sixteens, _) = raw.as_chunks::<16>();
        sixteens
            .iter()
            .map(|t| {
                let [_, _, _, _, _, _, _, _, a, b, c, d, e, f, _, _] = *t;
                [[a, b], [c, d], [e, f]]
                    .map(|part| (f32::from(i16::from_le_bytes(part)) / 32767.0).max(-1.0))
            })
            .collect()
    } else {
        let (_, raw) = array(r, &[8], "tangents")?;
        let (eights, _) = raw.as_chunks::<8>();
        eights
            .iter()
            .map(|t| {
                let [_, _, _, _, x, y, z, w] = *t;
                unpacked([x, y, z, w])
            })
            .collect()
    };
    let want = if float_uvs { 8 } else { 4 };
    let (_, raw) = array(r, &[want], "texture coordinates")?;
    let all: Vec<[f32; 2]> = if float_uvs {
        let (eights, _) = raw.as_chunks::<8>();
        eights
            .iter()
            .map(|e| {
                let [a, b, c, d, e, f, g, h] = *e;
                [
                    f32::from_le_bytes([a, b, c, d]),
                    f32::from_le_bytes([e, f, g, h]),
                ]
            })
            .collect()
    } else {
        let (fours, _) = raw.as_chunks::<4>();
        fours
            .iter()
            .map(|f| {
                let [a, b, c, d] = *f;
                [
                    half(u16::from_le_bytes([a, b])),
                    half(u16::from_le_bytes([c, d])),
                ]
            })
            .collect()
    };
    if sets == 0 || count.checked_mul(sets) != Some(all.len()) || normals.len() != count {
        return Err(bad("the vertex lists differ in length"));
    }
    // The first set of each vertex.
    let uvs: Vec<[f32; 2]> = all.into_iter().step_by(sets).collect();

    // Torchlight: Infinite writes one more array here, a packed vector
    // for each vertex.  It starts with its element size, 4, where the
    // weights start with two flag bytes and a zero.
    if r.peek().first_chunk::<4>() == Some(&4u32.to_le_bytes()) {
        array(r, &[4], "the extra normals")?;
    }

    r.take(2)?;
    if r.i32()? != 0 {
        return Err(unsupported(
            "meshes with a varying count of bones for a vertex",
        ));
    }
    let most = r.u32()?;
    r.take(4)?;
    let weighted = usize::try_from(r.u32()?).map_err(|_| bad("weights"))?;
    if r.i32()? != 0 {
        return Err(unsupported("meshes with wide bone numbers"));
    }
    // For each vertex the places of its bones, then as many weights.
    let (_, raw) = array(r, &[1], "weights")?;
    let weights: Vec<Weights> = match most {
        4 => {
            let (eights, rest) = raw.as_chunks::<8>();
            if !rest.is_empty() {
                return Err(bad("the weights do not divide by vertex"));
            }
            eights
                .iter()
                .map(|e| {
                    let [a, b, c, d, w, x, y, z] = *e;
                    Weights {
                        bones: [a, b, c, d, 0, 0, 0, 0],
                        weights: [w, x, y, z, 0, 0, 0, 0],
                    }
                })
                .collect()
        }
        8 => {
            let (sixteens, rest) = raw.as_chunks::<16>();
            if !rest.is_empty() {
                return Err(bad("the weights do not divide by vertex"));
            }
            sixteens
                .iter()
                .map(|s| {
                    let (bones, weights) = s.split_at(8);
                    let mut out = Weights::default();
                    out.bones.copy_from_slice(bones);
                    out.weights.copy_from_slice(weights);
                    out
                })
                .collect()
        }
        _ => {
            return Err(unsupported(&format!(
                "meshes with {most} bones for a vertex"
            )))
        }
    };
    if weighted != count || weights.len() != count {
        return Err(bad("the vertex lists differ in length"));
    }

    Ok(Lod {
        sections: Vec::new(),
        indices,
        positions,
        normals,
        uvs,
        weights,
    })
}

/// A half float as a float.
pub(crate) fn half(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exp = u32::from(bits >> 10) & 0x1F;
    let frac = u32::from(bits) & 0x3FF;
    match exp {
        // Zero, and the small numbers below the normal range: the
        // fraction counts steps of two to the minus 24.
        0 => {
            let small = f32::from(bits & 0x3FF) * f32::from_bits(0x3380_0000);
            f32::from_bits(small.to_bits() | sign)
        }
        31 => f32::from_bits(sign | 0x7F80_0000 | (frac << 13)),
        _ => f32::from_bits(sign | (exp.saturating_add(112) << 23) | (frac << 13)),
    }
}

/// Builds meshes for tests.
#[cfg(any(test, feature = "fixture"))]
#[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
pub mod fixture {
    use crate::properties::fixture::name;

    #[derive(Clone)]
    pub struct SectionSpec {
        pub material: u16,
        pub first_index: u32,
        pub triangles: u32,
        pub first_vertex: u32,
        pub vertices: i32,
        pub bone_map: Vec<u16>,
    }

    #[derive(Clone)]
    pub struct LodSpec {
        /// Left out of the cooked data.
        pub cooked_out: bool,
        pub sections: Vec<SectionSpec>,
        pub indices: Vec<u32>,
        /// Indices of four bytes, not two.
        pub wide_indices: bool,
        pub positions: Vec<[f32; 3]>,
        /// Packed: x, y, z as signed bytes.
        pub normals: Vec<[i8; 3]>,
        pub uvs: Vec<[f32; 2]>,
        /// Texture coordinates as floats, not half floats.
        pub float_uvs: bool,
        /// The extra array Torchlight: Infinite writes.
        pub extra: bool,
        /// Tangents and normals of 16 bits a part, not 8.
        pub wide_tangents: bool,
        /// Bone places and weights for each vertex.
        pub weights: Vec<([u8; 4], [u8; 4])>,
        /// Four more bones and weights for each vertex, when there are
        /// eight.
        pub more_weights: Option<Vec<([u8; 4], [u8; 4])>>,
        /// Bytes after the weights, inside the size the buffers take.
        pub rest: Vec<u8>,
    }

    /// A triangle of three vertices that follow one bone.
    pub fn triangle() -> LodSpec {
        LodSpec {
            cooked_out: false,
            sections: vec![SectionSpec {
                material: 0,
                first_index: 0,
                triangles: 1,
                first_vertex: 0,
                vertices: 3,
                bone_map: vec![1],
            }],
            indices: vec![0, 1, 2],
            wide_indices: false,
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 2.0, 0.5]],
            normals: vec![[0, 0, 127], [127, 0, 0], [0, -127, 0]],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.5, 0.25]],
            float_uvs: false,
            extra: false,
            wide_tangents: false,
            weights: vec![([0, 0, 0, 0], [255, 0, 0, 0]); 3],
            more_weights: None,
            rest: vec![0xEE; 5],
        }
    }

    fn array(size: u32, count: u32, bytes: &[u8]) -> Vec<u8> {
        let mut out = [size.to_le_bytes(), count.to_le_bytes()].concat();
        out.extend(bytes);
        out
    }

    /// A float as a half float, for values a half holds exactly.
    pub fn to_half(f: f32) -> u16 {
        if f == 0.0 {
            return 0;
        }
        let bits = f.to_bits();
        let sign = ((bits >> 16) & 0x8000) as u16;
        let exp = ((bits >> 23) & 0xFF) as i32 - 127 + 15;
        let frac = ((bits >> 13) & 0x3FF) as u16;
        sign | ((exp as u16) << 10) | frac
    }

    fn lod(spec: &LodSpec) -> Vec<u8> {
        let mut out = vec![1, 0];
        out.extend((spec.cooked_out as i32).to_le_bytes());
        out.extend(1i32.to_le_bytes());
        out.extend(2u32.to_le_bytes());
        out.extend([0, 0, 1, 0]);
        if spec.cooked_out {
            return out;
        }
        out.extend((spec.sections.len() as u32).to_le_bytes());
        for s in &spec.sections {
            out.extend([1, 0]);
            out.extend(s.material.to_le_bytes());
            out.extend(s.first_index.to_le_bytes());
            out.extend(s.triangles.to_le_bytes());
            out.extend(0i32.to_le_bytes());
            out.push(0);
            out.extend(1i32.to_le_bytes());
            out.extend(s.first_vertex.to_le_bytes());
            // One cloth mapping, to be passed over.
            out.extend(1u32.to_le_bytes());
            out.extend([0xC1; 64]);
            out.extend((s.bone_map.len() as u32).to_le_bytes());
            for b in &s.bone_map {
                out.extend(b.to_le_bytes());
            }
            out.extend(s.vertices.to_le_bytes());
            out.extend(4i32.to_le_bytes());
            out.extend([0xC2; 22]);
            // Two duplicated vertices and one pair.
            out.extend(2u32.to_le_bytes());
            out.extend([0xD1; 8]);
            out.extend(1u32.to_le_bytes());
            out.extend([0xD2; 8]);
            out.extend(0i32.to_le_bytes());
        }
        out.extend(1u32.to_le_bytes());
        out.extend([1, 0]);

        let count = spec.positions.len() as u32;
        let mut buffers = vec![1, 0, if spec.wide_indices { 4 } else { 2 }];
        let indices: Vec<u8> = spec
            .indices
            .iter()
            .flat_map(|i| match spec.wide_indices {
                true => i.to_le_bytes().to_vec(),
                false => (*i as u16).to_le_bytes().to_vec(),
            })
            .collect();
        let each = if spec.wide_indices { 4 } else { 2 };
        buffers.extend(array(each, spec.indices.len() as u32, &indices));
        buffers.extend(12u32.to_le_bytes());
        buffers.extend(count.to_le_bytes());
        let positions: Vec<u8> = spec
            .positions
            .iter()
            .flatten()
            .flat_map(|f| f.to_le_bytes())
            .collect();
        buffers.extend(array(12, count, &positions));
        buffers.extend([1, 0]);
        buffers.extend(1u32.to_le_bytes());
        buffers.extend(count.to_le_bytes());
        buffers.extend((spec.float_uvs as i32).to_le_bytes());
        buffers.extend((spec.wide_tangents as i32).to_le_bytes());
        let packed = |n: &[i8; 3]| [n[0] as u8, n[1] as u8, n[2] as u8, 127];
        // 127 of 8 bits is 32767 of 16.
        let wide = |n: &[i8; 3]| -> Vec<u8> {
            let part = |x: i8| (x as i16 * 258 + x.signum() as i16).to_le_bytes();
            [part(n[0]), part(n[1]), part(n[2]), part(127)].concat()
        };
        let tangents: Vec<u8> = spec
            .normals
            .iter()
            .flat_map(|n| match spec.wide_tangents {
                true => [vec![0x11; 8], wide(n)].concat(),
                false => [[0x7F, 0, 0, 0x7F], packed(n)].concat(),
            })
            .collect();
        let each = if spec.wide_tangents { 16 } else { 8 };
        buffers.extend(array(each, spec.normals.len() as u32, &tangents));
        let uvs: Vec<u8> = spec
            .uvs
            .iter()
            .flatten()
            .flat_map(|f| match spec.float_uvs {
                true => f.to_le_bytes().to_vec(),
                false => to_half(*f).to_le_bytes().to_vec(),
            })
            .collect();
        let each = if spec.float_uvs { 8 } else { 4 };
        buffers.extend(array(each, spec.uvs.len() as u32, &uvs));
        if spec.extra {
            let copy: Vec<u8> = spec.normals.iter().flat_map(packed).collect();
            buffers.extend(array(4, count, &copy));
        }
        buffers.extend([1, 0]);
        buffers.extend(0i32.to_le_bytes());
        let most: u32 = if spec.more_weights.is_some() { 8 } else { 4 };
        buffers.extend(most.to_le_bytes());
        buffers.extend((spec.weights.len() as u32 * most).to_le_bytes());
        buffers.extend((spec.weights.len() as u32).to_le_bytes());
        buffers.extend(0i32.to_le_bytes());
        let weights: Vec<u8> = match &spec.more_weights {
            None => spec
                .weights
                .iter()
                .flat_map(|(b, w)| [*b, *w].concat())
                .collect(),
            // All eight bones, then all eight weights.
            Some(more) => spec
                .weights
                .iter()
                .zip(more)
                .flat_map(|((b, w), (b2, w2))| [*b, *b2, *w, *w2].concat())
                .collect(),
        };
        buffers.extend(array(1, weights.len() as u32, &weights));
        buffers.extend(&spec.rest);

        out.extend((buffers.len() as u32).to_le_bytes());
        out.extend(buffers);
        out
    }

    /// A mesh's data with no properties.  `none` is the place of `None`
    /// in the package's names; a material is an object and its slot's
    /// name, a bone its name and its parent.
    pub fn skeletal_mesh(
        none: i32,
        materials: &[(i32, i32)],
        bones: &[(i32, i32)],
        lods: &[LodSpec],
    ) -> Vec<u8> {
        let mut out = name(none);
        out.extend(0i32.to_le_bytes());
        out.extend([1, 0]);
        out.extend([0xB0; 28]);
        out.extend((materials.len() as i32).to_le_bytes());
        for (i, (object, slot)) in materials.iter().enumerate() {
            out.extend(object.to_le_bytes());
            out.extend(name(*slot));
            // Every other material carries the second name.
            out.extend((i as i32 % 2).to_le_bytes());
            if i % 2 == 1 {
                out.extend(name(*slot));
            }
            out.extend([0xA0; 24]);
        }
        out.extend((bones.len() as i32).to_le_bytes());
        for (bone, parent) in bones {
            out.extend(name(*bone));
            out.extend(parent.to_le_bytes());
        }
        out.extend((bones.len() as i32).to_le_bytes());
        for i in 0..bones.len() {
            let pose = [0.0, 0.0, 0.0, 1.0, i as f32, 2.0, 3.0, 1.0, 1.0, 1.0f32];
            out.extend(pose.iter().flat_map(|f| f.to_le_bytes()));
        }
        out.extend((bones.len() as i32).to_le_bytes());
        for (i, (bone, _)) in bones.iter().enumerate() {
            out.extend(name(*bone));
            out.extend((i as i32).to_le_bytes());
        }
        out.extend(1i32.to_le_bytes());
        out.extend((lods.len() as i32).to_le_bytes());
        for spec in lods {
            out.extend(lod(spec));
        }
        out.extend([3, 3, 0, 0, 0, 0]);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::*;
    use super::*;

    fn names() -> Vec<String> {
        ["None", "Root", "Spine", "Skin", "Hair"]
            .map(String::from)
            .to_vec()
    }

    const MATERIALS: &[(i32, i32)] = &[(-2, 3), (-3, 4)];
    const BONES: &[(i32, i32)] = &[(1, -1), (2, 0)];

    fn mesh_of(lods: &[LodSpec]) -> Vec<u8> {
        skeletal_mesh(0, MATERIALS, BONES, lods)
    }

    fn read(lods: &[LodSpec]) -> Result<SkeletalMesh, PakError> {
        SkeletalMesh::parse(&names(), &mesh_of(lods))
    }

    #[test]
    fn half_floats_become_floats() {
        for f in [
            0.0,
            1.0,
            -1.0,
            0.5,
            0.25,
            2.0,
            -0.375,
            1024.0,
            0.000_061_035_156,
        ] {
            assert_eq!(half(to_half(f)), f, "{f}");
        }
        // The smallest and a small one below the normal range, infinity
        // and not-a-number.
        assert_eq!(half(0x0001), 2f32.powi(-24));
        assert_eq!(half(0x03FF), 1023.0 * 2f32.powi(-24));
        assert_eq!(half(0x7C00), f32::INFINITY);
        assert_eq!(half(0xFC00), f32::NEG_INFINITY);
        assert!(half(0x7E00).is_nan());
        assert_eq!(half(0x8000).to_bits(), (-0.0f32).to_bits());
    }

    #[test]
    fn reads_materials_and_bones() {
        let m = read(&[triangle()]).unwrap();
        assert_eq!(
            m.materials,
            [
                Material {
                    object: -2,
                    slot: "Skin".into()
                },
                Material {
                    object: -3,
                    slot: "Hair".into()
                }
            ]
        );
        assert_eq!(m.bones.len(), 2);
        assert_eq!(
            (m.bones[0].name.as_str(), m.bones[0].parent),
            ("Root", None)
        );
        assert_eq!(
            (m.bones[1].name.as_str(), m.bones[1].parent),
            ("Spine", Some(0))
        );
        assert_eq!(m.bones[1].rotation, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(m.bones[1].translation, [1.0, 2.0, 3.0]);
        assert_eq!(m.bones[1].scale, [1.0, 1.0, 1.0]);
    }

    #[test]
    fn reads_a_triangle() {
        let m = read(&[triangle()]).unwrap();
        assert_eq!(m.lods.len(), 1);
        let lod = &m.lods[0];
        assert_eq!(
            lod.sections,
            [Section {
                material: 0,
                first_index: 0,
                triangles: 1,
                first_vertex: 0,
                vertices: 3,
                bone_map: vec![1]
            }]
        );
        assert_eq!(lod.indices, [0, 1, 2]);
        assert_eq!(lod.positions, triangle().positions);
        assert_eq!(
            lod.normals,
            [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]]
        );
        assert_eq!(lod.uvs, triangle().uvs);
        assert_eq!(
            lod.weights,
            [Weights {
                bones: [0; 8],
                weights: [255, 0, 0, 0, 0, 0, 0, 0]
            }; 3]
        );
    }

    #[test]
    fn reads_wide_indices_and_float_coordinates() {
        let spec = LodSpec {
            wide_indices: true,
            float_uvs: true,
            uvs: vec![[0.1, 0.2], [3.3, -4.4], [0.0, 1e-7]],
            ..triangle()
        };
        let m = read(std::slice::from_ref(&spec)).unwrap();
        assert_eq!(m.lods[0].indices, [0, 1, 2]);
        assert_eq!(m.lods[0].uvs, spec.uvs);
    }

    #[test]
    fn reads_eight_bones_for_a_vertex() {
        let spec = LodSpec {
            weights: vec![([1, 2, 3, 4], [100, 50, 40, 30]); 3],
            more_weights: Some(vec![([5, 6, 7, 8], [20, 10, 4, 1]); 3]),
            ..triangle()
        };
        for extra in [false, true] {
            let spec = LodSpec {
                extra,
                ..spec.clone()
            };
            let m = read(&[spec]).unwrap();
            assert_eq!(
                m.lods[0].weights,
                [Weights {
                    bones: [1, 2, 3, 4, 5, 6, 7, 8],
                    weights: [100, 50, 40, 30, 20, 10, 4, 1]
                }; 3]
            );
        }
        // A list of the wrong length for eight.
        let mut short = triangle();
        short.more_weights = Some(vec![([0; 4], [0; 4]); 2]);
        assert!(read(&[short]).is_err());
    }

    #[test]
    fn reads_tangents_of_sixteen_bits() {
        let spec = LodSpec {
            wide_tangents: true,
            ..triangle()
        };
        assert_eq!(read(&[spec]).unwrap(), read(&[triangle()]).unwrap());
    }

    #[test]
    fn the_extra_array_of_torchlight_infinite_is_passed_over() {
        let with = LodSpec {
            extra: true,
            ..triangle()
        };
        assert_eq!(read(&[with]).unwrap(), read(&[triangle()]).unwrap());
    }

    #[test]
    fn reads_each_level_and_leaves_out_one_that_was_not_cooked() {
        let gone = LodSpec {
            cooked_out: true,
            ..triangle()
        };
        let far = LodSpec {
            indices: vec![2, 1, 0],
            ..triangle()
        };
        let m = read(&[triangle(), gone, far]).unwrap();
        assert_eq!(m.lods.len(), 2);
        assert_eq!(m.lods[1].indices, [2, 1, 0]);
        assert!(read(&[]).unwrap().lods.is_empty());
    }

    #[test]
    fn properties_in_front_are_passed_over() {
        use crate::properties::fixture::property;
        let names: Vec<String> = ["None", "Root", "Spine", "Skin", "Hair", "IntProperty"]
            .map(String::from)
            .to_vec();
        let mut data = property(3, 5, &[], &[8, 0, 0, 0]);
        data.extend(mesh_of(&[triangle()]));
        assert_eq!(SkeletalMesh::parse(&names, &data).unwrap().lods.len(), 1);
    }

    #[test]
    fn data_cut_short_is_refused() {
        let data = mesh_of(&[triangle(), triangle()]);
        // The last six bytes close the object and are not read.
        for len in 0..data.len() - 6 {
            assert!(
                SkeletalMesh::parse(&names(), &data[..len]).is_err(),
                "{len} bytes were read"
            );
        }
    }

    #[test]
    fn an_index_past_the_vertices_is_refused() {
        for indices in [vec![0, 1, 3], vec![0, 1, u16::MAX as u32]] {
            let spec = LodSpec {
                indices,
                ..triangle()
            };
            assert!(read(&[spec]).is_err());
        }
    }

    #[test]
    fn a_section_past_its_buffers_is_refused() {
        let section = triangle().sections[0].clone();
        for bad in [
            SectionSpec {
                triangles: 2,
                ..section.clone()
            },
            SectionSpec {
                first_index: 1,
                ..section.clone()
            },
            SectionSpec {
                first_index: u32::MAX,
                ..section.clone()
            },
            SectionSpec {
                triangles: u32::MAX,
                ..section.clone()
            },
            SectionSpec {
                vertices: 4,
                ..section.clone()
            },
            SectionSpec {
                vertices: -1,
                ..section.clone()
            },
            SectionSpec {
                first_vertex: 1,
                ..section.clone()
            },
            SectionSpec {
                material: 2,
                ..section.clone()
            },
            SectionSpec {
                bone_map: vec![2],
                ..section.clone()
            },
        ] {
            let spec = LodSpec {
                sections: vec![bad],
                ..triangle()
            };
            assert!(read(&[spec]).is_err());
        }
    }

    #[test]
    fn vertex_lists_of_different_lengths_are_refused() {
        let mut short_normals = triangle();
        short_normals.normals.pop();
        let mut short_uvs = triangle();
        short_uvs.uvs.pop();
        let mut short_weights = triangle();
        short_weights.weights.pop();
        for spec in [short_normals, short_uvs, short_weights] {
            assert!(read(&[spec]).is_err());
        }
    }

    #[test]
    fn a_bone_whose_parent_is_not_before_it_is_refused() {
        for bones in [
            &[(1, 0), (2, 0)][..],
            &[(1, -1), (2, 1)],
            &[(1, -1), (2, 5)],
            &[(1, -1), (2, -2)],
        ] {
            let data = skeletal_mesh(0, MATERIALS, bones, &[triangle()]);
            assert!(SkeletalMesh::parse(&names(), &data).is_err(), "{bones:?}");
        }
    }

    /// The fixture with the four bytes at `at` replaced.
    fn with(at: usize, value: i32) -> Vec<u8> {
        let mut data = mesh_of(&[triangle()]);
        data[at..at + 4].copy_from_slice(&value.to_le_bytes());
        data
    }

    #[test]
    fn counts_that_do_not_fit_are_refused() {
        // Where the counts sit: materials after the 8-byte name, the
        // 4-byte flag, 2 bytes of flags and 28 of bounds.
        let materials = 42;
        let bones = materials + 4 + 40 + 48;
        let poses = bones + 4 + 2 * 12;
        let map = poses + 4 + 2 * 40;
        let lods = map + 4 + 2 * 12 + 4;
        let data = mesh_of(&[triangle()]);
        let at = |i: usize| i32::from_le_bytes(data[i..i + 4].try_into().unwrap());
        assert_eq!(
            (at(materials), at(bones), at(poses), at(map), at(lods)),
            (2, 2, 2, 2, 1)
        );
        for place in [materials, bones, poses, map, lods] {
            for value in [-1, 3, i32::MAX, 0x0100_0000] {
                assert!(
                    SkeletalMesh::parse(&names(), &with(place, value)).is_err(),
                    "{value} at {place}"
                );
            }
        }
        // Fewer poses than bones.
        assert!(SkeletalMesh::parse(&names(), &with(poses, 1)).is_err());
    }

    #[test]
    fn no_changed_byte_makes_it_panic() {
        let whole = mesh_of(&[
            triangle(),
            LodSpec {
                extra: true,
                wide_indices: true,
                ..triangle()
            },
        ]);
        for i in 0..whole.len() {
            for flip in [0x01, 0x80, 0xFF] {
                let mut data = whole.clone();
                data[i] ^= flip;
                if let Ok(m) = SkeletalMesh::parse(&names(), &data) {
                    // What is read holds together: every index names a
                    // vertex and every section lies in its buffers.
                    for lod in &m.lods {
                        let n = lod.positions.len();
                        assert!(lod.indices.iter().all(|i| (*i as usize) < n));
                        assert_eq!((lod.normals.len(), lod.uvs.len()), (n, n));
                        for s in &lod.sections {
                            assert!(s.first_index + s.triangles * 3 <= lod.indices.len());
                            assert!(s.material < m.materials.len());
                        }
                    }
                }
            }
        }
    }

    /// Reads skeletal meshes of the install the folder `UNREAL_INSTALL`
    /// names: the one `UNREAL_MESH` names, in full, and one in every
    /// `UNREAL_MESH_STEP` (default 20) of the rest.  Does nothing when
    /// the folder is not set.
    #[test]
    fn real_meshes_are_read() {
        use crate::{Install, Package};
        use std::collections::BTreeMap;
        let Some(root) = std::env::var_os("UNREAL_INSTALL") else {
            return;
        };
        let install = Install::open(std::path::Path::new(&root)).unwrap();
        let read = |path: &str| -> Result<Option<SkeletalMesh>, PakError> {
            let gone = || PakError::Malformed("a file is missing".into());
            let header = install.read_path(path).ok_or_else(gone)??;
            let package = Package::parse(&header)?;
            let Some(export) = package
                .exports
                .iter()
                .find(|e| package.class_of(e) == Some("SkeletalMesh"))
            else {
                return Ok(None);
            };
            let second = install
                .read_path(&path.replace(".uasset", ".uexp"))
                .ok_or_else(gone)??;
            SkeletalMesh::parse(&package.names, package.data(export, &second)?).map(Some)
        };
        if let Ok(path) = std::env::var("UNREAL_MESH") {
            let mesh = read(&path).unwrap().expect("a skeletal mesh");
            println!(
                "{} bones, {} materials",
                mesh.bones.len(),
                mesh.materials.len()
            );
            let named: Vec<&str> = mesh.bones.iter().map(|b| b.name.as_str()).collect();
            println!("  bones: {}", named.join(" "));
            for m in &mesh.materials {
                println!("  material {} in slot {}", m.object, m.slot);
            }
            for lod in &mesh.lods {
                println!(
                    "  {} vertices, {} indices",
                    lod.positions.len(),
                    lod.indices.len()
                );
                for s in &lod.sections {
                    println!(
                        "    material {} from index {}: {} triangles, {} vertices from {}, {} bones",
                        s.material,
                        s.first_index,
                        s.triangles,
                        s.vertices,
                        s.first_vertex,
                        s.bone_map.len()
                    );
                }
                // How many triangles turn the way their normals point,
                // with the numbers taken as they are stored.
                let agree = lod
                    .indices
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .filter(|t| {
                        let p = |i: u32| lod.positions[i as usize];
                        let n = |i: u32| lod.normals[i as usize];
                        let sub =
                            |a: [f32; 3], b: [f32; 3]| [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
                        let (e1, e2) = (sub(p(t[1]), p(t[0])), sub(p(t[2]), p(t[0])));
                        let c = [
                            e1[1] * e2[2] - e1[2] * e2[1],
                            e1[2] * e2[0] - e1[0] * e2[2],
                            e1[0] * e2[1] - e1[1] * e2[0],
                        ];
                        let m = [0, 1, 2].map(|k| n(t[0])[k] + n(t[1])[k] + n(t[2])[k]);
                        c[0] * m[0] + c[1] * m[1] + c[2] * m[2] > 0.0
                    })
                    .count();
                println!(
                    "    {agree} of {} triangles turn the way their normals point",
                    lod.indices.len() / 3
                );
                println!("    first vertex {:?}", lod.positions.first());
                println!("    first normal {:?}", lod.normals.first());
                println!("    first uv {:?}", lod.uvs.first());
                println!("    first weights {:?}", lod.weights.first());
            }
        }
        let step = std::env::var("UNREAL_MESH_STEP")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(20);
        let mut tally: BTreeMap<String, (usize, String)> = BTreeMap::new();
        let (mut normals, mut unit) = (0usize, 0usize);
        let files = install.files();
        let candidates = files.iter().filter(|f| {
            let name = f.file.path.rsplit('/').next().unwrap_or("");
            name.starts_with("SK_") && name.ends_with(".uasset")
        });
        for f in candidates.step_by(step) {
            let outcome = match read(&f.file.path) {
                Ok(Some(mesh)) => {
                    for lod in &mesh.lods {
                        let n = lod.positions.len();
                        assert_eq!(
                            (lod.normals.len(), lod.uvs.len(), lod.weights.len()),
                            (n, n, n)
                        );
                        let whole = lod
                            .weights
                            .iter()
                            .filter(|w| w.weights.iter().map(|x| u32::from(*x)).sum::<u32>() == 255)
                            .count();
                        assert!(
                            whole * 100 >= n * 99,
                            "{}: {whole} of {n} weights add up",
                            f.file.path
                        );
                        normals += n;
                        // A few normals of real meshes have no length.
                        unit += lod
                            .normals
                            .iter()
                            .map(|n| n.iter().map(|x| x * x).sum::<f32>().sqrt())
                            .filter(|len| (0.9..1.1).contains(len))
                            .count();
                    }
                    "read".to_string()
                }
                Ok(None) => "not a skeletal mesh".to_string(),
                Err(e) => e.to_string(),
            };
            let slot = tally.entry(outcome).or_insert((0, f.file.path.clone()));
            slot.0 += 1;
        }
        println!("{unit} of {normals} normals are one long");
        assert!(unit * 100 >= normals * 99);
        for (outcome, (n, first)) in &tally {
            println!("{n:6}  {outcome}  (first: {first})");
        }
    }
}
