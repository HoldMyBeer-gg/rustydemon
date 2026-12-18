//! A small made-up install, laid out the way the game lays one out.
//!
//! For this crate's tests and, through the `fixture` feature, for the tests
//! of crates that open an install.

use std::{fs, io::Write, path::PathBuf};

use flate2::{write::ZlibEncoder, Compression};

// ── Builders that lay bytes out the way the game does ────────────────────────

pub fn leb(mut n: usize) -> Vec<u8> {
    let mut b = Vec::new();
    loop {
        let low = (n & 0x7F) as u8;
        n >>= 7;
        if n == 0 {
            b.push(low);
            return b;
        }
        b.push(low | 0x80);
    }
}

/// A value without its tag byte, and the tag's type bits.
pub enum V {
    List(Vec<V>),
    Obj(Vec<(&'static str, V)>),
    Bool(bool),
    Str(&'static str),
    Int(i32),
    Long(i64),
    Guid([u8; 16]),
    Sha([u8; 20]),
    Blob(Vec<u8>),
}

pub fn kind(v: &V) -> u8 {
    match v {
        V::List(_) => 0x01,
        V::Obj(_) => 0x02,
        V::Bool(_) => 0x06,
        V::Str(_) => 0x07,
        V::Int(_) => 0x08,
        V::Long(_) => 0x09,
        V::Guid(_) => 0x0F,
        V::Sha(_) => 0x10,
        V::Blob(_) => 0x13,
    }
}

pub fn body(v: &V) -> Vec<u8> {
    let sized = |inner: Vec<u8>| {
        let mut b = leb(inner.len());
        b.extend(inner);
        b
    };
    match v {
        V::List(items) => {
            let mut inner = Vec::new();
            for item in items {
                inner.push(0x80 | kind(item));
                inner.extend(body(item));
            }
            inner.push(0);
            sized(inner)
        }
        V::Obj(fields) => {
            let mut inner = Vec::new();
            for (name, item) in fields {
                inner.push(kind(item));
                inner.extend(name.as_bytes());
                inner.push(0);
                inner.extend(body(item));
            }
            inner.push(0);
            sized(inner)
        }
        V::Bool(x) => vec![u8::from(*x)],
        V::Str(s) => {
            let mut inner = s.as_bytes().to_vec();
            inner.push(0);
            sized(inner)
        }
        V::Int(x) => x.to_le_bytes().to_vec(),
        V::Long(x) => x.to_le_bytes().to_vec(),
        V::Guid(x) => x.to_vec(),
        V::Sha(x) => x.to_vec(),
        V::Blob(x) => sized(x.clone()),
    }
}

pub fn encode(v: &V) -> Vec<u8> {
    let mut b = vec![0x80 | kind(v)];
    b.extend(body(v));
    b
}

pub fn zlib_block(plain: &[u8]) -> Vec<u8> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(plain).unwrap();
    let packed = enc.finish().unwrap();
    let mut b = (plain.len() as u32).to_be_bytes().to_vec();
    b.extend(0x0270u16.to_be_bytes());
    b.extend((packed.len() as u16).to_be_bytes());
    b.extend(packed);
    b
}

pub fn raw_block(plain: &[u8]) -> Vec<u8> {
    let mut b = (plain.len() as u32).to_be_bytes().to_vec();
    b.extend(0x0070u16.to_be_bytes());
    b.extend((plain.len() as u16).to_be_bytes());
    b.extend(plain);
    b
}

pub fn zero_block(len: u32) -> Vec<u8> {
    let mut b = len.to_be_bytes().to_vec();
    b.extend([0u8; 4]);
    b
}

pub fn signed_toc(body: &[u8], key: Option<&[u8; 260]>) -> Vec<u8> {
    let mut b = vec![0x00, 0xD1, 0xCE, 0x03];
    b.resize(296, b'x');
    match key {
        Some(key) => {
            b.extend(key);
            b.extend(
                body.iter()
                    .enumerate()
                    .map(|(i, &c)| c ^ key[i % 257] ^ 0x7B),
            );
        }
        None => {
            b.extend([0u8; 260]);
            b.extend(body);
        }
    }
    b
}

/// A two-archive install with one superbundle, laid out under a fresh
/// temporary folder.
pub struct Install {
    pub root: PathBuf,
}

impl Drop for Install {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

pub const SHA_EBX: [u8; 20] = [1; 20];
pub const SHA_RES: [u8; 20] = [2; 20];
pub const SHA_CHUNK: [u8; 20] = [3; 20];
pub const SHA_LOOSE: [u8; 20] = [4; 20];
pub const GUID_CHUNK: [u8; 16] = [7; 16];
pub const GUID_LOOSE: [u8; 16] = [8; 16];
pub const MESH_SET: u32 = 0x49B1_56D4;

pub fn install(tag: &str) -> Install {
    let root = std::env::temp_dir().join(format!("rd-fb-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    let data = root.join("Data");
    let win = data.join("Win32").join("levels");
    fs::create_dir_all(&win).unwrap();

    // Payloads, spread over two archives.
    let ebx = zlib_block(&ebx_material());
    let mut res = raw_block(b"mesh ");
    res.extend(zlib_block(b"set"));
    let chunk = zero_block(6);
    let loose = raw_block(b"loose chunk");
    let mut cas1 = b"pad!".to_vec();
    let at_ebx = cas1.len();
    cas1.extend(&ebx);
    let at_res = cas1.len();
    cas1.extend(&res);
    let mut cas2 = Vec::new();
    let at_chunk = cas2.len();
    cas2.extend(&chunk);
    let at_loose = cas2.len();
    cas2.extend(&loose);
    fs::write(data.join("cas_01.cas"), &cas1).unwrap();
    fs::write(data.join("cas_02.cas"), &cas2).unwrap();

    let mut cat = b"NyanNyanNyanNyan".to_vec();
    for (sha, at, len, cas) in [
        (SHA_EBX, at_ebx, ebx.len(), 1u32),
        (SHA_RES, at_res, res.len(), 1),
        (SHA_CHUNK, at_chunk, chunk.len(), 2),
        (SHA_LOOSE, at_loose, loose.len(), 2),
    ] {
        cat.extend(sha);
        cat.extend((at as u32).to_le_bytes());
        cat.extend((len as u32).to_le_bytes());
        cat.extend(cas.to_le_bytes());
    }
    fs::write(data.join("cas.cat"), cat).unwrap();
    // The install's own table, which a reader takes as the sign of one.
    let layout = encode(&V::Obj(vec![("head", V::Int(1))]));
    fs::write(data.join("layout.toc"), signed_toc(&layout, None)).unwrap();

    let bundle = encode(&V::Obj(vec![
        (
            "ebx",
            V::List(vec![V::Obj(vec![
                ("name", V::Str("DA3/Props/Staff")),
                ("sha1", V::Sha(SHA_EBX)),
                ("originalSize", V::Long(22)),
            ])]),
        ),
        (
            "res",
            V::List(vec![V::Obj(vec![
                ("name", V::Str("da3/props/staff_mesh")),
                ("sha1", V::Sha(SHA_RES)),
                ("originalSize", V::Long(8)),
                ("resType", V::Int(MESH_SET as i32)),
                ("resMeta", V::Blob(vec![9; 16])),
                ("resRid", V::Long(-5)),
            ])]),
        ),
        (
            "chunks",
            V::List(vec![V::Obj(vec![
                ("id", V::Guid(GUID_CHUNK)),
                ("sha1", V::Sha(SHA_CHUNK)),
            ])]),
        ),
    ]));
    let mut sb = b"junk before".to_vec();
    let at_bundle = sb.len();
    sb.extend(&bundle);
    fs::write(win.join("one.sb"), sb).unwrap();

    let toc = encode(&V::Obj(vec![
        ("cas", V::Bool(true)),
        (
            "bundles",
            V::List(vec![V::Obj(vec![
                ("id", V::Str("win32/levels/one")),
                ("offset", V::Long(at_bundle as i64)),
                ("size", V::Int(bundle.len() as i32)),
            ])]),
        ),
        (
            "chunks",
            V::List(vec![V::Obj(vec![
                ("id", V::Guid(GUID_LOOSE)),
                ("sha1", V::Sha(SHA_LOOSE)),
            ])]),
        ),
    ]));
    fs::write(win.join("one.toc"), signed_toc(&toc, None)).unwrap();

    // A superbundle that keeps its data inline lists chunks without a hash.
    let inline = encode(&V::Obj(vec![
        ("cas", V::Bool(false)),
        (
            "chunks",
            V::List(vec![V::Obj(vec![("id", V::Guid([5; 16]))])]),
        ),
    ]));
    fs::write(win.join("inline.toc"), signed_toc(&inline, None)).unwrap();
    Install { root }
}

/// The chunk a [`texture_resource`] keeps its pixels in.
pub const TEXTURE_CHUNK: [u8; 16] = [0xC4; 16];

/// A texture resource laid out the way the game lays one out.
pub fn texture_resource(
    format: i32,
    width: u16,
    height: u16,
    mips: u8,
    mip_sizes: &[u32],
) -> Vec<u8> {
    let mut b = Vec::new();
    b.extend(0u32.to_le_bytes()); // mip offsets
    b.extend(0u32.to_le_bytes());
    b.extend(0u32.to_le_bytes()); // kind: two-dimensional
    b.extend(format.to_le_bytes());
    b.extend(0u16.to_le_bytes()); // flags
    b.extend(width.to_le_bytes());
    b.extend(height.to_le_bytes());
    b.extend(1u16.to_le_bytes()); // depth
    b.extend(1u16.to_le_bytes()); // slices
    b.push(mips);
    b.push(0); // first mip
    b.extend(TEXTURE_CHUNK); // chunk id
    for i in 0..15 {
        b.extend(mip_sizes.get(i).copied().unwrap_or(0).to_le_bytes());
    }
    b.extend(mip_sizes.iter().sum::<u32>().to_le_bytes());
    b.extend(0x1234_5678u32.to_le_bytes());
    let mut group = *b"Characters\0\0\0\0\0\0";
    group[15] = 0;
    b.extend(group);
    b
}

/// The chunk a [`mesh_resource`] keeps its vertices and indices in.
pub const MESH_CHUNK: [u8; 16] = [0x3E; 16];

/// A square of two triangles, one metre a side, with a second, unnamed
/// section repeating it (the game's depth-only copies have no name).
pub struct MeshFixture {
    /// The MeshSet resource.
    pub res: Vec<u8>,
    /// Its sixteen bytes of meta: where inline data sits, and how much.
    pub meta: Vec<u8>,
    /// Vertex data, then index data: what the chunk holds, or what follows
    /// the resource when `inline`.
    pub data: Vec<u8>,
}

pub const SQUARE: [[f32; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [1.0, 0.0, 0.0],
    [1.0, 1.0, 0.0],
    [0.0, 1.0, 0.0],
];
pub const SQUARE_UVS: [[f32; 2]; 4] = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
pub const SQUARE_INDICES: [u32; 6] = [0, 1, 2, 0, 2, 3];

/// 0.0, 0.5 and 1.0 as sixteen-bit floats.
fn half(v: f32) -> u16 {
    match v {
        0.0 => 0x0000,
        0.5 => 0x3800,
        1.0 => 0x3C00,
        other => panic!("no sixteen-bit float written down for {other}"),
    }
}

/// Build a rigid mesh with one level of detail.  `inline` keeps the data
/// after the resource instead of in a chunk; `wide` uses 32-bit indices.
pub fn mesh_resource(inline: bool, wide: bool) -> MeshFixture {
    const STRIDE: usize = 16; // position as three floats, UV as two halves
    let mut vertices = Vec::new();
    for (p, uv) in SQUARE.iter().zip(SQUARE_UVS) {
        for c in p {
            vertices.extend(c.to_le_bytes());
        }
        vertices.extend(half(uv[0]).to_le_bytes());
        vertices.extend(half(uv[1]).to_le_bytes());
    }
    let mut indices = Vec::new();
    for i in SQUARE_INDICES {
        if wide {
            indices.extend(i.to_le_bytes());
        } else {
            indices.extend((i as u16).to_le_bytes());
        }
    }
    let mut data = vertices.clone();
    data.extend(&indices);

    const HEADER: usize = 128;
    const LOD: usize = 176;
    const SECTION: usize = 192;
    let lod_at = HEADER;
    let sections_at = lod_at + LOD;
    let strings_at = sections_at + 2 * SECTION;
    let strings = b"props/square_mesh\0square_mesh\0square_lod0\0Body\0";
    let (full_at, name_at) = (strings_at, strings_at + 18);
    let (lod_name_at, section_name_at) = (strings_at + 30, strings_at + 42);
    let mut inline_at = strings_at + strings.len();
    inline_at += (16 - inline_at % 16) % 16;

    let mut b = Vec::new();
    for v in [0.0f32, 0.0, 0.0, 0.0, 1.0, 1.0, 0.0, 0.0] {
        b.extend(v.to_le_bytes()); // bounding box: least corner, greatest
    }
    b.extend((lod_at as i64).to_le_bytes());
    b.extend([0u8; 40]); // five more levels of detail, unused
    b.extend((full_at as i64).to_le_bytes());
    b.extend((name_at as i64).to_le_bytes());
    b.extend(0xABCDu32.to_le_bytes()); // name hash
    b.extend(0u32.to_le_bytes()); // kind: rigid
    b.extend(0u32.to_le_bytes()); // flags
    b.extend(1u16.to_le_bytes()); // levels of detail
    b.extend(2u16.to_le_bytes()); // sections in all
    b.resize(HEADER, 0);

    b.extend(0u32.to_le_bytes()); // kind: rigid
    b.extend(1u32.to_le_bytes()); // most instances
    b.extend(2i32.to_le_bytes());
    b.extend((sections_at as i64).to_le_bytes());
    b.extend([0u8; 48]); // four empty categories
    b.extend(0u32.to_le_bytes()); // flags
    b.extend(i32::from(wide).to_le_bytes());
    b.extend((indices.len() as u32).to_le_bytes());
    b.extend((vertices.len() as u32).to_le_bytes());
    b.extend(0i32.to_le_bytes()); // adjacency size
    b.extend(if inline { [0u8; 16] } else { MESH_CHUNK });
    b.extend(0u32.to_le_bytes()); // inline offset, unused by the game here
    b.extend(0i64.to_le_bytes()); // adjacency
    b.extend(0i64.to_le_bytes()); // debug name
    b.extend((lod_name_at as i64).to_le_bytes());
    b.extend(0i64.to_le_bytes()); // short name
    b.extend(0u32.to_le_bytes()); // name hash
    b.extend(0i64.to_le_bytes());
    b.extend(0u32.to_le_bytes()); // bone count
    b.resize(lod_at + LOD, 0);

    for name_at in [section_name_at, 0] {
        let start = b.len();
        b.extend(0i64.to_le_bytes());
        b.extend((name_at as i64).to_le_bytes());
        b.extend(3i32.to_le_bytes()); // material
        b.extend(2u32.to_le_bytes()); // triangles
        b.extend(0u32.to_le_bytes()); // first index
        b.extend(0u32.to_le_bytes()); // vertex offset
        b.extend(4u32.to_le_bytes()); // vertex count
        b.extend([STRIDE as u8, 3, 0, 0]); // stride, triangle list, no bones
        b.extend(0i64.to_le_bytes()); // bone list
        b.extend([0x01, 0x03, 0, 0]); // position: three floats at 0
        b.extend([0x21, 0x06, 12, 0]); // first UV: two halves at 12
        b.extend([0u8; 14 * 4]);
        b.extend([STRIDE as u8, 0, 0, 0, 0, 0, 0, 0]); // one stream
        b.extend([2, 1, 0, 0]); // element count, stream count
        b.resize(start + SECTION, 0);
    }
    b.extend(strings);
    let mut meta = vec![0u8; 16];
    if inline {
        b.resize(inline_at, 0);
        b.extend(&data);
        meta[..4].copy_from_slice(&(inline_at as u32).to_le_bytes());
        meta[4..8].copy_from_slice(&(data.len() as u32).to_le_bytes());
    }
    MeshFixture { res: b, meta, data }
}

// ── An asset description (EBX) ───────────────────────────────────────────────

/// The file id of [`ebx_material`].
pub const EBX_FILE: [u8; 16] = [0xE1; 16];
/// The file and instance its one import points at.
pub const EBX_IMPORT_FILE: [u8; 16] = [0x71; 16];
pub const EBX_IMPORT_INSTANCE: [u8; 16] = [0x72; 16];
/// The id of the first instance, the only one other files can point at.
pub const EBX_INSTANCE: [u8; 16] = [0xA5; 16];
/// The value of the material's `Id` field.
pub const EBX_ID_FIELD: [u8; 16] = [0x1D; 16];

fn ebx_hash(name: &str) -> u32 {
    name.bytes()
        .fold(5381u32, |h, c| h.wrapping_mul(33) ^ u32::from(c))
}

/// An asset description holding one `Material` and two `Tag`s:
///
/// ```text
/// Material (from Named: Name = "body")
///   Weight 0.5, Count 7, Mode Mode_On, Texture -> import 0,
///   Tints [1.0, 0.25], Id, Flag true, Tag -> the first Tag, Label ""
/// Tag  Value 11
/// Tag  Value 22
/// ```
///
/// `Tag` is aligned to four bytes, which the format treats specially: its
/// field offsets count from eight bytes before the instance.
pub fn ebx_material() -> Vec<u8> {
    const NAMED: u16 = 0;
    const MODE: u16 = 2;
    const FLOATS: u16 = 3;
    let fields: [EbxField; 16] = [
        ("Name", 0x07, 0, 0),  // Named
        ("$", 0x00, NAMED, 0), // Material
        ("Weight", 0x13, 0, 8),
        ("Count", 0x10, 0, 12),
        ("Mode", 0x08, MODE, 16),
        ("Texture", 0x03, 0, 20),
        ("Tints", 0x04, FLOATS, 24),
        ("Id", 0x15, 0, 28),
        ("Flag", 0x0A, 0, 44),
        ("Tag", 0x03, 0, 48),
        ("Label", 0x07, 0, 52),
        ("Mode_Off", 0x00, 0, 0), // Mode: the offset is the value
        ("Mode_On", 0x00, 0, 1),
        ("member", 0x13, 0, 0), // array of floats
        ("Value", 0x10, 0, 8),  // Tag
        ("Unused", 0x10, 0, 0),
    ];
    let types: [EbxType; 5] = [
        ("Named", 0, 1, 8, 8),
        ("Material", 1, 10, 8, 56),
        ("Mode", 11, 2, 4, 4),
        ("Float-Array", 13, 1, 4, 4),
        ("Tag", 14, 1, 4, 12),
    ];
    let strings = b"body\0\0\0\0\0\0\0\0\0\0\0\0"; // sixteen bytes, to keep what follows aligned
    let mut payload = Vec::new();
    payload.extend(EBX_INSTANCE);
    payload.extend(0u32.to_le_bytes()); // Name: "body" at string 0
    payload.extend(0u32.to_le_bytes());
    payload.extend(0.5f32.to_le_bytes()); // Weight
    payload.extend(7u32.to_le_bytes()); // Count
    payload.extend(1i32.to_le_bytes()); // Mode
    payload.extend(0x8000_0000u32.to_le_bytes()); // Texture: import 0
    payload.extend(0u32.to_le_bytes()); // Tints: array 0
    payload.extend(EBX_ID_FIELD);
    payload.extend([1, 0, 0, 0]); // Flag
    payload.extend(2u32.to_le_bytes()); // Tag: instance 1, counted from one
    payload.extend(0xFFFF_FFFFu32.to_le_bytes()); // Label: no string
    payload.extend(11u32.to_le_bytes()); // first Tag
    payload.extend(22u32.to_le_bytes()); // second Tag
    let mut arrays = Vec::new();
    arrays.extend(1.0f32.to_le_bytes());
    arrays.extend(0.25f32.to_le_bytes());

    ebx_file(&EbxParts {
        imports: &[(EBX_IMPORT_FILE, EBX_IMPORT_INSTANCE)],
        fields: &fields,
        types: &types,
        runs: &[(1, 1), (4, 2)],
        runs_with_ids: 1,
        arrays: &[(0, 2, u32::from(FLOATS))],
        strings,
        payload: &payload,
        array_data: &arrays,
    })
}

/// A field: (name, kind, type it refers to, offset).
pub type EbxField = (&'static str, u16, u16, u32);
/// A type: (name, first field, field count, alignment, size).
pub type EbxType = (&'static str, u32, u8, u8, u16);

/// Everything an asset description is made of, to put together.
pub struct EbxParts<'a> {
    pub imports: &'a [([u8; 16], [u8; 16])],
    pub fields: &'a [EbxField],
    pub types: &'a [EbxType],
    /// (type, how many instances)
    pub runs: &'a [(u16, u16)],
    pub runs_with_ids: u16,
    /// (offset in the array data, count, type)
    pub arrays: &'a [(u32, u32, u32)],
    pub strings: &'a [u8],
    pub payload: &'a [u8],
    pub array_data: &'a [u8],
}

/// An asset description laid out as the game lays them out.
pub fn ebx_file(p: &EbxParts) -> Vec<u8> {
    let mut names = Vec::new();
    for name in p
        .fields
        .iter()
        .map(|f| f.0)
        .chain(p.types.iter().map(|t| t.0))
    {
        names.extend(name.as_bytes());
        names.push(0);
    }
    names.resize(names.len().next_multiple_of(16), 0);

    let mut body = Vec::new();
    for (file, instance) in p.imports {
        body.extend(file);
        body.extend(instance);
    }
    body.extend(&names);
    for &(name, kind, refers, offset) in p.fields {
        body.extend(ebx_hash(name).to_le_bytes());
        body.extend((kind << 4).to_le_bytes());
        body.extend(refers.to_le_bytes());
        body.extend(offset.to_le_bytes());
        body.extend(0u32.to_le_bytes());
    }
    for &(name, first, count, align, size) in p.types {
        body.extend(ebx_hash(name).to_le_bytes());
        body.extend(first.to_le_bytes());
        body.extend([count, align]);
        body.extend(0u16.to_le_bytes());
        body.extend(size.to_le_bytes());
        body.extend(0u16.to_le_bytes());
    }
    for &(type_index, count) in p.runs {
        body.extend(type_index.to_le_bytes());
        body.extend(count.to_le_bytes());
    }
    body.resize(body.len().next_multiple_of(16), 0);
    for &(offset, count, kind) in p.arrays {
        body.extend(offset.to_le_bytes());
        body.extend(count.to_le_bytes());
        body.extend(kind.to_le_bytes());
    }
    body.resize(body.len().next_multiple_of(16), 0);

    let strings_at = 64 + body.len();
    let mut b = vec![0xCE, 0xD1, 0xB2, 0x0F];
    b.extend((strings_at as u32).to_le_bytes());
    b.extend(((p.strings.len() + p.payload.len() + p.array_data.len()) as u32).to_le_bytes());
    b.extend((p.imports.len() as u32).to_le_bytes());
    b.extend((p.runs.len() as u16).to_le_bytes());
    b.extend(p.runs_with_ids.to_le_bytes());
    b.extend((p.runs.len() as u16).to_le_bytes()); // distinct types among the instances
    b.extend((p.types.len() as u16).to_le_bytes());
    b.extend((p.fields.len() as u16).to_le_bytes());
    b.extend((names.len() as u16).to_le_bytes());
    b.extend((p.strings.len() as u32).to_le_bytes());
    b.extend((p.arrays.len() as u32).to_le_bytes());
    b.extend((p.payload.len() as u32).to_le_bytes());
    b.extend(EBX_FILE);
    b.resize(64, 0);
    b.extend(body);
    b.extend(p.strings);
    b.extend(p.payload);
    b.extend(p.array_data);
    b
}

// ── A patch laid over an install ─────────────────────────────────────────────

/// The staff's description as the patch replaces it, whole.
pub const SHA_PATCH_STAFF: [u8; 20] = [0x11; 20];
/// The wand: the base staff payload with a change laid over it.  This
/// hash names the result and is in no catalogue.
pub const SHA_WAND: [u8; 20] = [0x12; 20];
pub const SHA_WAND_DELTA: [u8; 20] = [0x13; 20];
/// A resource only the patch has.
pub const SHA_ORB: [u8; 20] = [0x14; 20];
/// What the wand's change puts ahead of the staff's bytes.
pub const WAND_PREFIX: &[u8] = b"wand:";

pub fn lz4_block(plain_len: u32, packed: &[u8]) -> Vec<u8> {
    let mut b = plain_len.to_be_bytes().to_vec();
    b.extend(0x0970u16.to_be_bytes());
    b.extend((packed.len() as u16).to_be_bytes());
    b.extend(packed);
    b
}

/// A stored block that leaves its stored size at zero, as a full 64 KiB
/// block must: the size does not fit in two bytes.
pub fn raw_block_unsized(plain: &[u8]) -> Vec<u8> {
    let mut b = (plain.len() as u32).to_be_bytes().to_vec();
    b.extend(0x0071u16.to_be_bytes());
    b.extend([0u8; 2]);
    b.extend(plain);
    b
}

/// One step of a change: its kind in the top four bits, a count below.
pub fn delta_step(kind: u32, count: u32) -> Vec<u8> {
    (kind << 28 | count).to_be_bytes().to_vec()
}

/// Lay a patch under `Update/<folder>` of an install made by [`install`].
/// `staff` is what the patch makes of `DA3/Props/Staff`.
pub fn add_patch(install: &Install, folder: &str, version: u32, staff: &[u8]) {
    let patch = install.root.join("Update").join(folder);
    let data = patch.join("Data");
    let win = data.join("Win32").join("levels");
    fs::create_dir_all(&win).unwrap();
    fs::write(
        patch.join("package.mft"),
        format!("Name patch\r\nAuthoritative\r\nVersion {version}\r\n"),
    )
    .unwrap();

    let staff = raw_block(staff);
    let mut wand = delta_step(3, 1);
    wand.extend(raw_block(WAND_PREFIX));
    wand.extend(delta_step(0, 1));
    let orb = raw_block(b"orb");
    let mut cas = Vec::new();
    let mut cat = b"NyanNyanNyanNyan".to_vec();
    for (sha, payload) in [
        (SHA_PATCH_STAFF, &staff),
        (SHA_WAND_DELTA, &wand),
        (SHA_ORB, &orb),
    ] {
        cat.extend(sha);
        cat.extend((cas.len() as u32).to_le_bytes());
        cat.extend((payload.len() as u32).to_le_bytes());
        cat.extend(1u32.to_le_bytes());
        cas.extend(payload);
    }
    fs::write(data.join("cas_01.cas"), cas).unwrap();
    fs::write(data.join("cas.cat"), cat).unwrap();
    let layout = encode(&V::Obj(vec![("head", V::Int(2))]));
    fs::write(data.join("layout.toc"), signed_toc(&layout, None)).unwrap();

    let bundle = encode(&V::Obj(vec![
        (
            "ebx",
            V::List(vec![
                V::Obj(vec![
                    ("name", V::Str("DA3/Props/Staff")),
                    ("sha1", V::Sha(SHA_PATCH_STAFF)),
                    ("casPatchType", V::Int(1)),
                ]),
                V::Obj(vec![
                    ("name", V::Str("DA3/Props/Wand")),
                    ("sha1", V::Sha(SHA_WAND)),
                    ("casPatchType", V::Int(2)),
                    ("baseSha1", V::Sha(SHA_EBX)),
                    ("deltaSha1", V::Sha(SHA_WAND_DELTA)),
                ]),
            ]),
        ),
        (
            "res",
            V::List(vec![V::Obj(vec![
                ("name", V::Str("da3/props/orb_mesh")),
                ("sha1", V::Sha(SHA_ORB)),
                ("originalSize", V::Long(3)),
                ("resType", V::Int(MESH_SET as i32)),
                ("resMeta", V::Blob(vec![6; 16])),
                ("resRid", V::Long(0)),
                ("casPatchType", V::Int(1)),
            ])]),
        ),
    ]));
    let mut sb = b"patch junk".to_vec();
    let at_bundle = sb.len();
    sb.extend(&bundle);
    fs::write(win.join("one.sb"), sb).unwrap();
    let toc = encode(&V::Obj(vec![
        ("cas", V::Bool(true)),
        (
            "bundles",
            V::List(vec![
                // Unchanged: its listing is in the base superbundle, at a
                // place this patch's own file does not reach.
                V::Obj(vec![
                    ("id", V::Str("win32/levels/one")),
                    ("offset", V::Long(9_000_000)),
                    ("size", V::Int(64)),
                    ("base", V::Bool(true)),
                ]),
                V::Obj(vec![
                    ("id", V::Str("win32/levels/one_patched")),
                    ("offset", V::Long(at_bundle as i64)),
                    ("size", V::Int(bundle.len() as i32)),
                    ("delta", V::Bool(true)),
                ]),
            ]),
        ),
    ]));
    fs::write(win.join("one.toc"), signed_toc(&toc, None)).unwrap();
}
