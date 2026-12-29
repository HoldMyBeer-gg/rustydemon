//! Reader for GAWB models, the `.gr2` files of Star Wars: The Old Republic.
//!
//! The game gives its models Granny's extension, but they are BioWare's
//! own format and open with `GAWB`.  This reads version 5.3, the only one
//! found in a survey of 2,671 models from the 64-bit client.
//!
//! ## Layout
//!
//! All offsets are from the start of the file.
//!
//! ```text
//! header
//!   0x00 [4]  "GAWB"
//!   0x04 u32  version, major then minor (5, 3)
//!   0x14 u32  kind: 0 geometry, 1 geometry with a collision mesh, 2 skeleton
//!   0x18 u16  meshes
//!   0x1a u16  materials
//!   0x1c u16  bones
//!   0x1e u16  attachments
//!   0x20 f32 * 8  bounding box
//!   0x58 u64  offset of the mesh headers
//!   0x60 u64  offset of the material name offsets, a u64 each
//!
//! mesh header, 0x40 bytes
//!   0x00 u64  offset of the name
//!   0x0c u16  pieces
//!   0x0e u16  bones the mesh uses
//!   0x10 u16  vertex flags
//!   0x14 u32  bytes to a vertex
//!   0x18 u32  vertices
//!   0x1c u32  indices, three to a triangle
//!   0x20 u64  offset of the vertices
//!   0x28 u64  offset of the pieces
//!   0x30 u64  offset of the indices: a u16 each, or a u32 each in a
//!             mesh of more than 65,536 vertices
//!   0x38 u64  offset of the bones
//!
//! piece, 0x30 bytes
//!   u32  first triangle
//!   u32  triangles
//!   u32  material
//!   u32  number of the piece
//!   f32 * 8  bounding box
//! ```
//!
//! A vertex holds the fields its mesh's flags name, in this order:
//!
//! ```text
//! 0x001  position, three f32
//! 0x100  four bone weights, then four bone numbers, a byte each
//! 0x002  normal then tangent, four bytes each, an axis from -1 at 0 to 1 at 255
//! 0x010  colour, four bytes
//! 0x020  texture coordinate, two half floats
//! 0x040  a second texture coordinate
//! 0x080  a third
//! ```
//!
//! Names are text ending in a zero byte.

// Every number here comes from a file: no index or sum goes unchecked.
#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)
)]

#[cfg(test)]
mod tests;

/// Errors from reading a GAWB model.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum GawbError {
    #[error("not a GAWB model")]
    NotAModel,
    #[error("GAWB model is truncated or malformed: {0}")]
    Malformed(String),
}

/// The most meshes or materials a model may claim.  The game's have a
/// handful.
pub const MAX_PARTS: u16 = 1024;
/// The longest name read.
pub const MAX_NAME: usize = 256;

/// The most vertices two bytes can number.  A mesh with more keeps four
/// bytes to an index.
const MAX_NARROW_VERTICES: u32 = 0x1_0000;

const MAGIC: &[u8; 4] = b"GAWB";
const MESH_HEADER_LEN: usize = 0x40;
const PIECE_LEN: usize = 0x30;

const HAS_POSITION: u16 = 0x001;
const HAS_NORMAL: u16 = 0x002;
const HAS_COLOUR: u16 = 0x010;
const HAS_UV: u16 = 0x020;
const HAS_UV2: u16 = 0x040;
const HAS_UV3: u16 = 0x080;
const HAS_SKIN: u16 = 0x100;
/// Bits 0x004 and 0x008 are set wherever a normal is and add no bytes.
const KNOWN_FLAGS: u16 = 0x1ff;

/// What a file holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Geometry,
    /// Geometry, with a mesh of positions alone to collide with.
    GeometryWithCollision,
    /// Bones and no meshes.
    Skeleton,
    Other(u32),
}

/// A run of a mesh's triangles drawn with one material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    pub first_face: u32,
    pub face_count: u32,
    /// Which of the model's materials, by position in its list.
    pub material: u32,
}

/// One mesh.  A list a mesh's flags leave out is empty; the others have
/// an item for every vertex.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Mesh {
    pub name: String,
    pub flags: u16,
    pub positions: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub uvs: Vec<[f32; 2]>,
    /// Four bone weights to a vertex, summing to 255.
    pub weights: Vec<[u8; 4]>,
    /// The bones those weights are for, numbered within the mesh.
    pub joints: Vec<[u8; 4]>,
    /// Three to a triangle, each below the number of vertices.
    pub indices: Vec<u32>,
    pub pieces: Vec<Piece>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Model {
    /// Major, minor.
    pub version: (u32, u32),
    pub kind: Kind,
    /// Material names, in the order pieces number them.
    pub materials: Vec<String>,
    pub meshes: Vec<Mesh>,
}

// ── Reading numbers ─────────────────────────────────────────────────────────

fn bytes_at<const N: usize>(data: &[u8], at: usize) -> Option<[u8; N]> {
    let end = at.checked_add(N)?;
    data.get(at..end)?.try_into().ok()
}

fn u16_at(data: &[u8], at: usize) -> Option<u16> {
    bytes_at(data, at).map(u16::from_le_bytes)
}

fn u32_at(data: &[u8], at: usize) -> Option<u32> {
    bytes_at(data, at).map(u32::from_le_bytes)
}

fn f32_at(data: &[u8], at: usize) -> Option<f32> {
    bytes_at(data, at).map(f32::from_le_bytes)
}

/// An offset kept as a u64, as a place in memory.
fn offset_at(data: &[u8], at: usize) -> Option<usize> {
    let offset = bytes_at(data, at).map(u64::from_le_bytes)?;
    usize::try_from(offset).ok()
}

/// `count` items of `size` bytes at `at`, if the file holds them all.
fn span(data: &[u8], at: usize, count: usize, size: usize) -> Option<&[u8]> {
    let end = at.checked_add(count.checked_mul(size)?)?;
    data.get(at..end)
}

fn bad(what: &str) -> GawbError {
    GawbError::Malformed(what.to_string())
}

/// The text at `at`, up to its zero byte.
fn name_at(data: &[u8], at: usize) -> Option<String> {
    let rest = data.get(at..)?;
    let window = rest.get(..MAX_NAME).unwrap_or(rest);
    let end = window.iter().position(|b| *b == 0)?;
    Some(String::from_utf8_lossy(window.get(..end)?).into_owned())
}

/// A half float as an f32.
fn half(bits: u16) -> f32 {
    let sign = u32::from(bits & 0x8000) << 16;
    let exponent = u32::from((bits >> 10) & 0x1f);
    let fraction = u32::from(bits & 0x03ff);
    let wide = match exponent {
        // Zero, and the numbers too small for an exponent of their own:
        // the fraction counts steps of 2^-24.
        0 => {
            let small = f32::from(bits & 0x03ff) / 16_777_216.0;
            return if sign == 0 { small } else { -small };
        }
        0x1f => sign | 0x7f80_0000 | (fraction << 13),
        _ => sign | (exponent.saturating_add(112) << 23) | (fraction << 13),
    };
    f32::from_bits(wide)
}

// ── Vertices ────────────────────────────────────────────────────────────────

/// How many bytes a vertex with these flags takes, or `None` for flags
/// with no position or with a field this reader does not know.
pub fn vertex_size(flags: u16) -> Option<u32> {
    if flags & HAS_POSITION == 0 || flags & !KNOWN_FLAGS != 0 {
        return None;
    }
    let fields = [
        (HAS_SKIN, 8u32),
        (HAS_NORMAL, 8),
        (HAS_COLOUR, 4),
        (HAS_UV, 4),
        (HAS_UV2, 4),
        (HAS_UV3, 4),
    ];
    let mut size = 12u32;
    for (flag, bytes) in fields {
        if flags & flag != 0 {
            size = size.checked_add(bytes)?;
        }
    }
    Some(size)
}

/// An axis of a normal, from the byte it is kept in.
fn axis(byte: u8) -> f32 {
    f32::from(byte) / 127.5 - 1.0
}

/// Take one vertex apart into the mesh's lists.  `v` is exactly the bytes
/// of a vertex with the mesh's flags.
fn read_vertex(mesh: &mut Mesh, v: &[u8]) -> Option<()> {
    let flags = mesh.flags;
    mesh.positions
        .push([f32_at(v, 0)?, f32_at(v, 4)?, f32_at(v, 8)?]);
    let mut at = 12usize;
    if flags & HAS_SKIN != 0 {
        mesh.weights.push(bytes_at(v, at)?);
        mesh.joints.push(bytes_at(v, at.checked_add(4)?)?);
        at = at.checked_add(8)?;
    }
    if flags & HAS_NORMAL != 0 {
        let [x, y, z, _] = bytes_at(v, at)?;
        mesh.normals.push([axis(x), axis(y), axis(z)]);
        at = at.checked_add(8)?;
    }
    if flags & HAS_COLOUR != 0 {
        at = at.checked_add(4)?;
    }
    if flags & HAS_UV != 0 {
        let u = u16_at(v, at)?;
        let w = u16_at(v, at.checked_add(2)?)?;
        mesh.uvs.push([half(u), half(w)]);
    }
    Some(())
}

// ── Meshes ──────────────────────────────────────────────────────────────────

fn read_mesh(data: &[u8], header: &[u8]) -> Result<Mesh, GawbError> {
    let field = || bad("a mesh header is cut short");
    let name = offset_at(header, 0x00).ok_or_else(field)?;
    let piece_count = u16_at(header, 0x0c).ok_or_else(field)?;
    let flags = u16_at(header, 0x10).ok_or_else(field)?;
    let size = u32_at(header, 0x14).ok_or_else(field)?;
    let vertex_count = u32_at(header, 0x18).ok_or_else(field)?;
    let index_count = u32_at(header, 0x1c).ok_or_else(field)?;
    let vertices_at = offset_at(header, 0x20).ok_or_else(field)?;
    let pieces_at = offset_at(header, 0x28).ok_or_else(field)?;
    let indices_at = offset_at(header, 0x30).ok_or_else(field)?;

    if vertex_size(flags) != Some(size) {
        return Err(GawbError::Malformed(format!(
            "a vertex of {size} bytes does not fit flags {flags:#06x}"
        )));
    }
    let size = usize::try_from(size).map_err(|_| field())?;
    let vertex_total = usize::try_from(vertex_count).map_err(|_| field())?;
    let index_total = usize::try_from(index_count).map_err(|_| field())?;

    let mut mesh = Mesh {
        name: name_at(data, name).ok_or_else(|| bad("a mesh name lies outside the file"))?,
        flags,
        ..Mesh::default()
    };

    let vertices = span(data, vertices_at, vertex_total, size)
        .ok_or_else(|| bad("a mesh's vertices lie outside the file"))?;
    for v in vertices.chunks_exact(size) {
        read_vertex(&mut mesh, v).ok_or_else(|| bad("a vertex is cut short"))?;
    }

    if index_count.checked_rem(3) != Some(0) {
        return Err(bad("a mesh's indices do not make whole triangles"));
    }
    // Nothing in the header says how wide an index is.  In a whole
    // install the 12 meshes of more than 65,536 vertices keep four bytes
    // to an index and every other mesh keeps two; the largest of those
    // has 65,487 vertices.
    let wide = vertex_count > MAX_NARROW_VERTICES;
    let width = if wide { 4 } else { 2 };
    let indices = span(data, indices_at, index_total, width)
        .ok_or_else(|| bad("a mesh's indices lie outside the file"))?;
    let read: Vec<u32> = if wide {
        let (rows, _) = indices.as_chunks::<4>();
        rows.iter().map(|row| u32::from_le_bytes(*row)).collect()
    } else {
        let (rows, _) = indices.as_chunks::<2>();
        rows.iter()
            .map(|row| u32::from(u16::from_le_bytes(*row)))
            .collect()
    };
    if read.iter().any(|index| *index >= vertex_count) {
        return Err(bad("a triangle names a vertex the mesh lacks"));
    }
    mesh.indices = read;

    let pieces = span(data, pieces_at, usize::from(piece_count), PIECE_LEN)
        .ok_or_else(|| bad("a mesh's pieces lie outside the file"))?;
    let (rows, _) = pieces.as_chunks::<PIECE_LEN>();
    for row in rows {
        let piece = Piece {
            first_face: u32_at(row, 0).ok_or_else(field)?,
            face_count: u32_at(row, 4).ok_or_else(field)?,
            material: u32_at(row, 8).ok_or_else(field)?,
        };
        let last_index = piece
            .first_face
            .checked_add(piece.face_count)
            .and_then(|faces| faces.checked_mul(3));
        if !last_index.is_some_and(|last| last <= index_count) {
            return Err(bad("a piece runs past the mesh's triangles"));
        }
        mesh.pieces.push(piece);
    }
    Ok(mesh)
}

/// Read a model.
pub fn parse(data: &[u8]) -> Result<Model, GawbError> {
    if !data.starts_with(MAGIC) {
        return Err(GawbError::NotAModel);
    }
    let field = || bad("the header is cut short");
    let version = (
        u32_at(data, 0x04).ok_or_else(field)?,
        u32_at(data, 0x08).ok_or_else(field)?,
    );
    let kind = match u32_at(data, 0x14).ok_or_else(field)? {
        0 => Kind::Geometry,
        1 => Kind::GeometryWithCollision,
        2 => Kind::Skeleton,
        other => Kind::Other(other),
    };
    let mesh_count = u16_at(data, 0x18).ok_or_else(field)?;
    let material_count = u16_at(data, 0x1a).ok_or_else(field)?;
    let meshes_at = offset_at(data, 0x58).ok_or_else(field)?;
    let materials_at = offset_at(data, 0x60).ok_or_else(field)?;
    if mesh_count > MAX_PARTS || material_count > MAX_PARTS {
        return Err(GawbError::Malformed(format!(
            "it claims {mesh_count} meshes and {material_count} materials"
        )));
    }

    let mut materials = Vec::new();
    let table = span(data, materials_at, usize::from(material_count), 8)
        .ok_or_else(|| bad("the material names lie outside the file"))?;
    let (offsets, _) = table.as_chunks::<8>();
    for offset in offsets {
        let name = usize::try_from(u64::from_le_bytes(*offset))
            .ok()
            .and_then(|at| name_at(data, at))
            .ok_or_else(|| bad("a material name lies outside the file"))?;
        materials.push(name);
    }

    let mut meshes = Vec::new();
    let headers = span(data, meshes_at, usize::from(mesh_count), MESH_HEADER_LEN)
        .ok_or_else(|| bad("the mesh headers lie outside the file"))?;
    let (rows, _) = headers.as_chunks::<MESH_HEADER_LEN>();
    for header in rows {
        meshes.push(read_mesh(data, header)?);
    }

    Ok(Model {
        version,
        kind,
        materials,
        meshes,
    })
}
