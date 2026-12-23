//! Reader for Frostbite 3 game data, as shipped by Dragon Age: Inquisition.
//!
//! ## Layout
//!
//! ```text
//! <install>/Data/
//!   cas.cat             catalogue: where every payload lives
//!   cas_01.cas ...      payloads, back to back
//!   Win32/**/*.toc      table of contents of one superbundle
//!   Win32/**/*.sb       the superbundle: bundles listing what they hold
//! ```
//!
//! A `.toc` and each bundle in a `.sb` is one tagged value (see [`parse_db`]).
//! A bundle lists three kinds of thing, each by the SHA-1 of its payload:
//!
//! * `ebx`: an asset's description, found by name
//! * `res`: a resource such as a mesh or texture, found by name and type
//! * `chunks`: bulk data such as vertex buffers, found by a 16-byte id
//!
//! The catalogue turns a SHA-1 into an archive number, offset and size:
//!
//! ```text
//! cas.cat
//!   [16] "NyanNyanNyanNyan"
//!   entry * n:
//!     [20] SHA-1
//!     u32  offset
//!     u32  size
//!     u32  archive number (cas_NN.cas)
//! ```
//!
//! A payload is a run of blocks (see [`unpack_blocks`]).

use std::{
    borrow::Cow,
    collections::HashMap,
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::OnceLock,
};

pub mod ebx;
#[cfg(any(test, feature = "fixture"))]
pub mod fixture;
pub mod material;
pub mod mesh;
pub mod patch;
#[cfg(test)]
mod patch_tests;
pub mod shade;
#[cfg(test)]
mod tests;
pub mod texture;
pub mod variation;

/// Errors from reading a Frostbite install.
#[derive(Debug, thiserror::Error)]
pub enum FrostbiteError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("data is truncated or malformed: {0}")]
    Malformed(String),
    #[error("no Data/cas.cat under {0}")]
    NotAnInstall(PathBuf),
    #[error("nothing named {0}")]
    NotFound(String),
    #[error("zlib block did not decompress: {0}")]
    Decompress(String),
    /// A file the install should hold could not be opened, as with a partial
    /// copy of the game or a network mount that dropped.
    #[error("could not open {}: {source}", path.display())]
    DataFile {
        path: PathBuf,
        source: std::io::Error,
    },
}

type Result<T> = std::result::Result<T, FrostbiteError>;

pub(crate) fn malformed<T>(what: impl Into<String>) -> Result<T> {
    Err(FrostbiteError::Malformed(what.into()))
}

// ── Tagged values ────────────────────────────────────────────────────────────

/// One value from a table of contents or a bundle.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    List(Vec<Value>),
    /// Fields in file order.
    Object(Vec<(String, Value)>),
    Bool(bool),
    String(String),
    Int(i32),
    Long(i64),
    Float(f32),
    Double(f64),
    Guid([u8; 16]),
    Sha1([u8; 20]),
    Blob(Vec<u8>),
}

impl Value {
    /// The field of an object with this name.
    pub fn get(&self, name: &str) -> Option<&Value> {
        match self {
            Value::Object(fields) => fields.iter().find(|(n, _)| n == name).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[Value]> {
        match self {
            Value::List(items) => Some(items),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    /// Either width of integer.
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Value::Int(x) => Some(i64::from(*x)),
            Value::Long(x) => Some(*x),
            _ => None,
        }
    }

    pub fn as_guid(&self) -> Option<[u8; 16]> {
        match self {
            Value::Guid(g) => Some(*g),
            _ => None,
        }
    }

    pub fn as_sha1(&self) -> Option<[u8; 20]> {
        match self {
            Value::Sha1(s) => Some(*s),
            _ => None,
        }
    }

    pub fn as_blob(&self) -> Option<&[u8]> {
        match self {
            Value::Blob(b) => Some(b),
            _ => None,
        }
    }

    fn list(&self, name: &str) -> &[Value] {
        self.get(name).and_then(Value::as_list).unwrap_or(&[])
    }
}

struct Cursor<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.data.len());
        match end {
            Some(end) => {
                let out = &self.data[self.at..end];
                self.at = end;
                Ok(out)
            }
            None => malformed(format!("{n} bytes wanted at {}", self.at)),
        }
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("length checked"))
    }

    fn leb(&mut self) -> Result<usize> {
        let (mut out, mut shift) = (0usize, 0u32);
        loop {
            let b = self.byte()?;
            if shift >= usize::BITS {
                return malformed("length runs on too long");
            }
            out |= usize::from(b & 0x7F) << shift;
            if b < 0x80 {
                return Ok(out);
            }
            shift += 7;
        }
    }

    fn cstr(&mut self) -> Result<String> {
        let rest = &self.data[self.at..];
        let Some(len) = rest.iter().position(|&b| b == 0) else {
            return malformed(format!("name at {} never ends", self.at));
        };
        self.at += len + 1;
        Ok(latin1(&rest[..len]))
    }

    /// The end of a sized value that starts here, which may not lie past
    /// `within`, the end of what holds it.
    fn sized_end(&mut self, within: usize) -> Result<usize> {
        let size = self.leb()?;
        match self.at.checked_add(size).filter(|&e| e <= within) {
            Some(end) => Ok(end),
            None => malformed(format!(
                "value of {size} bytes at {} runs past the end",
                self.at
            )),
        }
    }

    /// Refuse a child that read past `end`, the end of the list or object
    /// it is in.  Stepping back to `end` instead would have whatever
    /// holds that list read the same bytes again.
    fn still_within(&self, end: usize) -> Result<()> {
        if self.at > end {
            return malformed(format!(
                "value ending at {} runs past the end of what holds it, at {end}",
                self.at
            ));
        }
        Ok(())
    }

    /// Read one value of this kind.  `within` is the end of what holds it.
    fn value(&mut self, kind: u8, depth: usize, within: usize) -> Result<Value> {
        if depth > 64 {
            return malformed("values nested too deeply");
        }
        Ok(match kind {
            // A list or object ends with a zero byte inside its size.
            0x01 => {
                let end = self.sized_end(within)?;
                let mut items = Vec::new();
                while self.at + 1 < end {
                    let tag = self.byte()?;
                    items.push(self.value(tag & 0x1F, depth + 1, end)?);
                    self.still_within(end)?;
                }
                self.at = end;
                Value::List(items)
            }
            0x02 => {
                let end = self.sized_end(within)?;
                let mut fields = Vec::new();
                while self.at + 1 < end {
                    let tag = self.byte()?;
                    let name = self.cstr()?;
                    fields.push((name, self.value(tag & 0x1F, depth + 1, end)?));
                    self.still_within(end)?;
                }
                self.at = end;
                Value::Object(fields)
            }
            0x06 => Value::Bool(self.byte()? == 1),
            0x07 => {
                let size = self.leb()?;
                let bytes = self.take(size)?;
                Value::String(latin1(bytes.strip_suffix(&[0]).unwrap_or(bytes)))
            }
            0x08 => Value::Int(i32::from_le_bytes(self.array()?)),
            0x09 => Value::Long(i64::from_le_bytes(self.array()?)),
            0x0B => Value::Float(f32::from_le_bytes(self.array()?)),
            0x0C => Value::Double(f64::from_le_bytes(self.array()?)),
            0x0F => Value::Guid(self.array()?),
            0x10 => Value::Sha1(self.array()?),
            0x05 | 0x13 => {
                let size = self.leb()?;
                Value::Blob(self.take(size)?.to_vec())
            }
            other => {
                return malformed(format!(
                    "unknown value type 0x{other:02x} at {}",
                    self.at - 1
                ))
            }
        })
    }
}

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

/// Parse one tagged value.
///
/// ```text
/// value:
///   u8   tag; the low five bits are the type
///   ...  body by type:
///     0x01 list     LEB128 size, then values, then a zero byte
///     0x02 object   LEB128 size, then (tag, name\0, body) fields, then zero
///     0x06 bool     u8
///     0x07 string   LEB128 size, text ending in a zero byte
///     0x08 int      i32
///     0x09 long     i64
///     0x0B float    f32
///     0x0C double   f64
///     0x0F guid     [16]
///     0x10 sha1     [20]
///     0x13 blob     LEB128 size, bytes (0x05 is read the same way)
/// ```
pub fn parse_db(data: &[u8]) -> Result<Value> {
    let mut c = Cursor { data, at: 0 };
    let tag = c.byte()?;
    c.value(tag & 0x1F, 0, data.len())
}

// ── Table of contents wrapper ────────────────────────────────────────────────

const TOC_KEY_AT: usize = 296;
const TOC_BODY_AT: usize = 556;

/// The tagged value inside a `.toc` file.
///
/// A signed file starts `00 D1 CE`, carries a key at byte 296 and its body at
/// byte 556.  Each body byte is XORed with `key[i % 257] ^ 0x7B`, unless the
/// key is all zeros, when the body is in the clear.  Dragon Age: Inquisition
/// ships every table with a zero key.
pub fn toc_body(raw: &[u8]) -> Result<Cow<'_, [u8]>> {
    if !raw.starts_with(&[0x00, 0xD1, 0xCE]) {
        return Ok(Cow::Borrowed(raw));
    }
    if raw.len() < TOC_BODY_AT {
        return malformed("signed table of contents is shorter than its header");
    }
    let key = &raw[TOC_KEY_AT..TOC_BODY_AT];
    let body = &raw[TOC_BODY_AT..];
    if key.iter().all(|&k| k == 0) {
        return Ok(Cow::Borrowed(body));
    }
    Ok(Cow::Owned(
        body.iter()
            .enumerate()
            .map(|(i, &b)| b ^ key[i % 257] ^ 0x7B)
            .collect(),
    ))
}

// ── Catalogue ────────────────────────────────────────────────────────────────

const CAT_MAGIC: &[u8; 16] = b"NyanNyanNyanNyan";

/// Where one payload lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CatEntry {
    pub offset: u32,
    pub size: u32,
    /// Archive number: `n` is `cas_NN.cas`.
    pub archive: u32,
}

/// Parse `cas.cat` into a map from payload SHA-1 to location.
pub fn parse_cat(data: &[u8]) -> Result<HashMap<[u8; 20], CatEntry>> {
    let Some(entries) = data.strip_prefix(CAT_MAGIC) else {
        return malformed("catalogue does not start with its magic");
    };
    let u32_at = |e: &[u8], at: usize| u32::from_le_bytes(e[at..at + 4].try_into().unwrap());
    Ok(entries
        .as_chunks::<32>()
        .0
        .iter()
        .map(|e| {
            let sha: [u8; 20] = e[..20].try_into().unwrap();
            let entry = CatEntry {
                offset: u32_at(e, 20),
                size: u32_at(e, 24),
                archive: u32_at(e, 28),
            };
            (sha, entry)
        })
        .collect())
}

// ── Payload blocks ───────────────────────────────────────────────────────────

/// Undo the block packing of a payload.
///
/// ```text
/// block:
///   u32 BE  size once unpacked
///   u16 BE  kind: 0x0270 zlib, 0x0970 LZ4, 0x0070 or 0x0071 stored,
///           0x0000 zeros
///   u16 BE  size as stored (absent meaning for zeros; zero on a stored
///           block means the unpacked size, which may not fit here)
///   ...     the stored bytes
/// ```
pub fn unpack_blocks(raw: &[u8]) -> Result<Vec<u8>> {
    unpack_blocks_up_to(raw, MAX_PAYLOAD)
}

/// The most a packed or zeros block may unpack to.  A block's header can
/// claim four gigabytes; no block of the game is over 64 KiB.
const MAX_BLOCK: usize = 0x1_0000;

/// The most a payload may unpack to.  A zeros block is eight bytes that
/// become 64 KiB, so the size of what is stored bounds nothing.  The
/// largest payload of Dragon Age: Inquisition unpacks to 158 MB.
pub(crate) const MAX_PAYLOAD: usize = 1 << 30;

/// [`unpack_blocks`], refusing a payload that unpacks to more than `limit`.
pub(crate) fn unpack_blocks_up_to(raw: &[u8], limit: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut c = Cursor { data: raw, at: 0 };
    while c.at < raw.len() {
        unpack_block(&mut c, &mut out, limit)?;
    }
    Ok(out)
}

/// Unpack the one block the cursor stands at onto the end of `out`, which
/// may not grow past `limit`.
fn unpack_block(c: &mut Cursor<'_>, out: &mut Vec<u8>, limit: usize) -> Result<()> {
    let at = c.at;
    let full = u32::from_be_bytes(c.array()?) as usize;
    let kind = u16::from_be_bytes(c.array()?);
    let packed = usize::from(u16::from_be_bytes(c.array()?));
    let before = out.len();
    // Checked before any room is made: the size is the file's word alone.
    let fits = |len: usize, most: usize| {
        if len > most {
            return malformed(format!(
                "block at {at} says it unpacks to {len} bytes, and none is over {most}"
            ));
        }
        if len > limit.saturating_sub(before) {
            return malformed(format!(
                "block at {at} takes the payload past {limit} bytes"
            ));
        }
        Ok(())
    };
    match kind {
        0x0270 => {
            fits(full, MAX_BLOCK)?;
            // One byte more than it should give is enough to know it is
            // wrong, without unpacking the rest.
            flate2::read::ZlibDecoder::new(c.take(packed)?)
                .take(full as u64 + 1)
                .read_to_end(out)
                .map_err(|e| FrostbiteError::Decompress(e.to_string()))?;
            if out.len() - before != full {
                return malformed(format!("zlib block at {at} is not the size it says"));
            }
        }
        0x0970 => {
            fits(full, MAX_BLOCK)?;
            unpack_lz4(c.take(packed)?, out, full)?;
            if out.len() - before != full {
                return malformed(format!("lz4 block at {at} is not the size it says"));
            }
        }
        0x0070 | 0x0071 => {
            // As long as what is stored, so the file's own length bounds it.
            let stored = c.take(if packed == 0 { full } else { packed })?;
            fits(stored.len(), usize::MAX)?;
            out.extend_from_slice(stored);
        }
        0x0000 => {
            fits(full, MAX_BLOCK)?;
            out.resize(before + full, 0);
        }
        other => return malformed(format!("unknown block kind 0x{other:04x} at {at}")),
    }
    Ok(())
}

/// Unpack one LZ4 block onto the end of `out`, stopping with an error as
/// soon as it would write more than `full` bytes.  A match may reach back
/// only into what this block has written.
///
/// ```text
/// sequence:
///   u8      high four bits: literal count, low four: match length less 4;
///           a count of 15 goes on in further bytes, each added, until
///           one is below 255
///   ...     the literals
///   u16 LE  how far back the match starts (absent after the last literals)
/// ```
fn unpack_lz4(src: &[u8], out: &mut Vec<u8>, full: usize) -> Result<()> {
    let start = out.len();
    // A count runs on for as long as its bytes are 255, so one match can
    // claim megabytes: each is checked before it is written.
    let room = |out: &Vec<u8>, more: usize| {
        if more > full - (out.len() - start) {
            return malformed(format!(
                "lz4 block unpacks to more than the {full} bytes it says"
            ));
        }
        Ok(())
    };
    let mut c = Cursor { data: src, at: 0 };
    let long = |c: &mut Cursor<'_>, mut n: usize| -> Result<usize> {
        if n == 15 {
            loop {
                let more = c.byte()?;
                n += usize::from(more);
                if more != 255 {
                    break;
                }
            }
        }
        Ok(n)
    };
    while c.at < src.len() {
        let token = c.byte()?;
        let literals = long(&mut c, usize::from(token >> 4))?;
        room(out, literals)?;
        out.extend_from_slice(c.take(literals)?);
        if c.at == src.len() {
            break;
        }
        let back = usize::from(u16::from_le_bytes(c.array()?));
        let length = long(&mut c, usize::from(token & 15))? + 4;
        if back == 0 || back > out.len() - start {
            return malformed(format!("lz4 match reaches {back} back at {}", c.at));
        }
        room(out, length)?;
        // Byte by byte: a match may run into the bytes it is writing.
        for _ in 0..length {
            out.push(out[out.len() - back]);
        }
    }
    Ok(())
}

// ── A whole install ──────────────────────────────────────────────────────────

/// A resource as a bundle lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResEntry {
    pub sha1: [u8; 20],
    /// Size once unpacked.
    pub original_size: u64,
    /// Sixteen bytes whose meaning depends on the resource type.
    pub meta: Vec<u8>,
    pub rid: i64,
}

/// An opened install: every name it holds, and the means to read each.
pub struct Archive {
    /// Where payloads are kept: the patch first when there is one, then
    /// the install's own archives.
    layers: Vec<Layer>,
    /// Payloads made by laying a change over a base payload, by the hash
    /// of the result: (base, change).
    deltas: HashMap<[u8; 20], ([u8; 20], [u8; 20])>,
    ebx: HashMap<String, [u8; 20]>,
    res: HashMap<(String, u32), ResEntry>,
    chunks: HashMap<[u8; 16], [u8; 20]>,
    /// Asset names by file id, filled on first use.
    ebx_by_guid: OnceLock<HashMap<[u8; 16], String>>,
    /// Which variation databases point at each file, filled on first use.
    variation_dbs: OnceLock<VariationIndex>,
}

/// One `Data` folder: its archives and the catalogue of what is in them.
struct Layer {
    dir: PathBuf,
    cat: HashMap<[u8; 20], CatEntry>,
}

/// Variation database names, and for each file id the databases (by their
/// place in `names`) that import it.
#[derive(Default)]
struct VariationIndex {
    names: Vec<String>,
    by_import: HashMap<[u8; 16], Vec<u32>>,
}

impl std::fmt::Debug for Archive {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Archive")
            .field(
                "data_dirs",
                &self.layers.iter().map(|l| &l.dir).collect::<Vec<_>>(),
            )
            .field("ebx", &self.ebx.len())
            .field("res", &self.res.len())
            .field("chunks", &self.chunks.len())
            .finish()
    }
}

fn open_file(path: &Path) -> Result<fs::File> {
    fs::File::open(path).map_err(|source| FrostbiteError::DataFile {
        path: path.to_owned(),
        source,
    })
}

fn read_file(path: &Path) -> Result<Vec<u8>> {
    fs::read(path).map_err(|source| FrostbiteError::DataFile {
        path: path.to_owned(),
        source,
    })
}

fn toc_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            toc_files(&path, out)?;
        } else if path.extension().is_some_and(|e| e == "toc") {
            out.push(path);
        }
    }
    Ok(())
}

impl Archive {
    /// Open the game folder (the one holding `Data`).
    ///
    /// Reads the catalogue and every superbundle's listing.  The first
    /// listing of a name wins, as superbundles repeat what they share.
    ///
    /// When the install has a patch under `Update` (see
    /// [`patch::patch_data_dir`]) it is read first, so what it replaces,
    /// changes or adds is what the names give.
    pub fn open(root: impl AsRef<Path>) -> Result<Self> {
        let root = root.as_ref();
        let data_dir = root.join("Data");
        if !data_dir.join("cas.cat").is_file() {
            return Err(FrostbiteError::NotAnInstall(root.to_owned()));
        }
        let mut archive = Archive {
            layers: Vec::new(),
            deltas: HashMap::new(),
            ebx: HashMap::new(),
            res: HashMap::new(),
            chunks: HashMap::new(),
            ebx_by_guid: OnceLock::new(),
            variation_dbs: OnceLock::new(),
        };
        let patch_dir = patch::patch_data_dir(root);
        for dir in patch_dir.iter().chain([&data_dir]) {
            archive.layers.push(Layer {
                cat: parse_cat(&read_file(&dir.join("cas.cat"))?)?,
                dir: dir.clone(),
            });
        }
        for (dir, is_patch) in patch_dir
            .iter()
            .map(|d| (d, true))
            .chain([(&data_dir, false)])
        {
            let mut tocs = Vec::new();
            let win = dir.join("Win32");
            if win.is_dir() {
                toc_files(&win, &mut tocs)?;
            }
            tocs.sort();
            for toc in tocs {
                archive.add_superbundle(&toc, is_patch)?;
            }
        }
        Ok(archive)
    }

    /// Take in one superbundle's listing.  In a patch, a bundle marked
    /// `base` is unchanged and its listing sits in the install's own
    /// superbundle, read in its turn; only the others are in this one.
    fn add_superbundle(&mut self, toc_path: &Path, is_patch: bool) -> Result<()> {
        let raw = read_file(toc_path)?;
        let toc = parse_db(&toc_body(&raw)?)?;
        self.add_chunks(toc.list("chunks"));
        let in_cas = toc.get("cas").and_then(Value::as_bool).unwrap_or(false);
        let bundles: Vec<&Value> = toc
            .list("bundles")
            .iter()
            .filter(|b| !(is_patch && b.get("base").and_then(Value::as_bool).unwrap_or(false)))
            .collect();
        if !in_cas || bundles.is_empty() {
            return Ok(());
        }
        let sb_path = toc_path.with_extension("sb");
        let mut sb = open_file(&sb_path)?;
        let sb_len = sb.metadata()?.len();
        let mut buf = Vec::new();
        for b in bundles {
            let field = |name: &str| {
                b.get(name)
                    .and_then(Value::as_i64)
                    .and_then(|x| u64::try_from(x).ok())
            };
            let (Some(offset), Some(size)) = (field("offset"), field("size")) else {
                return malformed(format!("bundle without a place in {}", toc_path.display()));
            };
            // The table's word is checked against the file before any
            // room is made for it.
            let fits = offset.checked_add(size).is_some_and(|end| end <= sb_len);
            let (true, Ok(size)) = (fits, usize::try_from(size)) else {
                return malformed(format!(
                    "bundle of {size} bytes at {offset} runs past the end of {}",
                    sb_path.display()
                ));
            };
            buf.resize(size, 0);
            sb.seek(SeekFrom::Start(offset))?;
            sb.read_exact(&mut buf)?;
            let bundle = parse_db(&buf)?;
            for e in bundle.list("ebx") {
                if let (Some(name), Some(sha)) = (name_of(e), sha_of(e)) {
                    self.note_delta(e, sha);
                    self.ebx.entry(name).or_insert(sha);
                }
            }
            for e in bundle.list("res") {
                let (Some(name), Some(sha1)) = (name_of(e), sha_of(e)) else {
                    continue;
                };
                self.note_delta(e, sha1);
                let int = |n: &str| e.get(n).and_then(Value::as_i64).unwrap_or(0);
                self.res
                    .entry((name, int("resType") as u32))
                    .or_insert_with(|| ResEntry {
                        sha1,
                        original_size: int("originalSize") as u64,
                        meta: e
                            .get("resMeta")
                            .and_then(Value::as_blob)
                            .unwrap_or(&[])
                            .to_vec(),
                        rid: int("resRid"),
                    });
            }
            for e in bundle.list("chunks") {
                if let Some(sha) = sha_of(e) {
                    self.note_delta(e, sha);
                }
            }
            self.add_chunks(bundle.list("chunks"));
        }
        Ok(())
    }

    /// Remember an entry that is a base payload with a change laid over.
    fn note_delta(&mut self, entry: &Value, sha: [u8; 20]) {
        let part = |name: &str| entry.get(name).and_then(Value::as_sha1);
        if let (Some(base), Some(delta)) = (part("baseSha1"), part("deltaSha1")) {
            self.deltas.entry(sha).or_insert((base, delta));
        }
    }

    /// Chunks listed without a hash live inside their superbundle, not in
    /// the archives, and are left out.
    fn add_chunks(&mut self, list: &[Value]) {
        for c in list {
            if let (Some(id), Some(sha)) = (c.get("id").and_then(Value::as_guid), sha_of(c)) {
                self.chunks.entry(id).or_insert(sha);
            }
        }
    }

    /// The `Data` folder of the patch laid over this install, if any.
    pub fn patch_dir(&self) -> Option<&Path> {
        match self.layers.as_slice() {
            [patch, _base] => Some(&patch.dir),
            _ => None,
        }
    }

    pub fn ebx_count(&self) -> usize {
        self.ebx.len()
    }

    pub fn res_count(&self) -> usize {
        self.res.len()
    }

    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }

    /// Every asset name, lower case, in no set order.
    pub fn ebx_names(&self) -> impl Iterator<Item = &str> {
        self.ebx.keys().map(String::as_str)
    }

    /// Every resource as (name, type), in no set order.
    pub fn res_names(&self) -> impl Iterator<Item = (&str, u32)> {
        self.res.keys().map(|(n, t)| (n.as_str(), *t))
    }

    /// The listing of a resource, without reading it.
    pub fn res(&self, name: &str, res_type: u32) -> Option<&ResEntry> {
        self.res.get(&(name.to_ascii_lowercase(), res_type))
    }

    /// An asset's description, unpacked.  Names match whatever their case.
    pub fn read_ebx(&self, name: &str) -> Result<Vec<u8>> {
        match self.ebx.get(&name.to_ascii_lowercase()) {
            Some(sha) => self.read_payload(sha),
            None => Err(FrostbiteError::NotFound(name.to_owned())),
        }
    }

    /// A resource's bytes, unpacked.
    pub fn read_res(&self, name: &str, res_type: u32) -> Result<Vec<u8>> {
        match self.res(name, res_type) {
            Some(entry) => self.read_payload(&entry.sha1),
            None => Err(FrostbiteError::NotFound(format!(
                "{name} (type 0x{res_type:08x})"
            ))),
        }
    }

    /// A chunk's bytes, unpacked.
    pub fn read_chunk(&self, id: &[u8; 16]) -> Result<Vec<u8>> {
        match self.chunks.get(id) {
            Some(sha) => self.read_payload(sha),
            None => Err(FrostbiteError::NotFound(format!("chunk {}", hex(id)))),
        }
    }

    /// Every asset and resource as one flat list, sorted by path.
    ///
    /// An asset is `<name>.ebx`; a resource is `<name>.<type>`, with the type
    /// spelled by [`res_extension`].  Chunks are left out: they have no
    /// names, and are reached through the resource that owns them.
    pub fn files(&self) -> Vec<FileEntry> {
        let ebx = self.ebx.iter().map(|(name, sha1)| FileEntry {
            path: format!("{name}.ebx"),
            sha1: *sha1,
        });
        let res = self.res.iter().map(|((name, t), e)| FileEntry {
            path: format!("{name}.{}", res_extension(*t)),
            sha1: e.sha1,
        });
        let mut files: Vec<_> = ebx.chain(res).collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        files
    }

    /// A payload's bytes by its SHA-1, unpacked.
    pub fn read_payload(&self, sha: &[u8; 20]) -> Result<Vec<u8>> {
        if self.place(sha).is_none() {
            if let Some((base, delta)) = self.deltas.get(sha) {
                return patch::apply_delta(&self.read_stored(base)?, &self.read_stored(delta)?);
            }
        }
        unpack_blocks(&self.read_stored(sha)?)
    }

    /// The first block of a payload, unpacked: up to 64 KiB of its start,
    /// for reading a header without the rest.  A payload made from a
    /// base and a change is given whole.
    pub fn read_payload_start(&self, sha: &[u8; 20]) -> Result<Vec<u8>> {
        let Some((layer, at)) = self.place(sha) else {
            return self.read_payload(sha);
        };
        OpenArchive::open(layer.archive(at))?.first_block(at)
    }

    /// Which layer holds a payload, and where in it.
    fn place(&self, sha: &[u8; 20]) -> Option<(&Layer, &CatEntry)> {
        self.layers
            .iter()
            .find_map(|layer| Some((layer, layer.cat.get(sha)?)))
    }

    /// A payload's bytes as the archive keeps them, still packed.
    fn read_stored(&self, sha: &[u8; 20]) -> Result<Vec<u8>> {
        let Some((layer, at)) = self.place(sha) else {
            return Err(FrostbiteError::NotFound(format!(
                "payload {} in the catalogue",
                hex(sha)
            )));
        };
        OpenArchive::open(layer.archive(at))?.stored(at)
    }

    /// The name of the asset whose description has this file id.
    ///
    /// Assets point at each other by id.  The first call reads the start
    /// of every asset to learn its id, which takes a few seconds on a
    /// whole game; see [`Archive::index_ebx_guids`] to do that ahead.
    pub fn ebx_name(&self, guid: &[u8; 16]) -> Option<&str> {
        self.index_ebx_guids().get(guid).map(String::as_str)
    }

    /// Build the id-to-name index now, if it is not built yet.
    pub fn index_ebx_guids(&self) -> &HashMap<[u8; 16], String> {
        self.ebx_by_guid.get_or_init(|| {
            // In file order, so each archive is walked once front to back.
            let mut todo = Vec::new();
            let mut made = Vec::new();
            for (name, sha) in &self.ebx {
                let layer = self.layers.iter().position(|l| l.cat.contains_key(sha));
                match layer {
                    Some(layer) => todo.push((layer, &self.layers[layer].cat[sha], name)),
                    None if self.deltas.contains_key(sha) => made.push((name, sha)),
                    None => {}
                }
            }
            todo.sort_by_key(|(layer, at, _)| (*layer, at.archive, at.offset));
            let mut out = HashMap::with_capacity(self.ebx.len());
            let mut open: Option<((usize, u32), OpenArchive)> = None;
            for (layer, at, name) in todo {
                let which = (layer, at.archive);
                if open.as_ref().is_none_or(|(n, _)| *n != which) {
                    match OpenArchive::open(self.layers[layer].archive(at)) {
                        Ok(f) => open = Some((which, f)),
                        Err(_) => continue,
                    }
                }
                let Some((_, file)) = open.as_mut() else {
                    continue;
                };
                // An asset that will not read is left out, not fatal.
                if let Some(guid) = file.first_block(at).ok().and_then(|b| ebx::file_guid(&b)) {
                    out.entry(guid).or_insert_with(|| name.clone());
                }
            }
            for (name, sha) in made {
                if let Some(guid) = self.read_payload(sha).ok().and_then(|b| ebx::file_guid(&b)) {
                    out.entry(guid).or_insert_with(|| name.clone());
                }
            }
            out
        })
    }
}

/// What one material of a mesh wears.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MaterialWear {
    /// Shader slot names with the texture asset each holds.
    pub textures: Vec<(String, String)>,
    /// The material's colours and other four-number parameters.
    pub vectors: Vec<material::Vector>,
}

/// What a mesh wears, material by material in the mesh's own order.
pub type MeshLook = Vec<MaterialWear>;

impl Archive {
    /// Build the indexes [`Archive::mesh_look`] needs, if they are not
    /// built yet.  Takes a few seconds on a whole game, so call it from a
    /// background thread after opening.
    pub fn index_looks(&self) {
        self.index_ebx_guids();
        self.variation_index();
    }

    /// Whether [`Archive::index_looks`] has finished.
    pub fn looks_indexed(&self) -> bool {
        self.ebx_by_guid.get().is_some() && self.variation_dbs.get().is_some()
    }

    fn variation_index(&self) -> &VariationIndex {
        self.variation_dbs.get_or_init(|| {
            let mut index = VariationIndex::default();
            let mut names: Vec<&String> = self
                .ebx
                .keys()
                .filter(|name| name.contains("meshvariationdb"))
                .collect();
            names.sort();
            for name in names {
                // A database that will not read is left out, not fatal.
                let Ok(files) = self.read_ebx(name).and_then(|raw| ebx::import_files(&raw)) else {
                    continue;
                };
                let place = index.names.len() as u32;
                index.names.push(name.clone());
                for file in files {
                    let dbs = index.by_import.entry(file).or_default();
                    if dbs.last() != Some(&place) {
                        dbs.push(place);
                    }
                }
            }
            index
        })
    }

    /// The textures a mesh wears, from the first variation database that
    /// dresses it.  `Ok(None)` when no database does.
    ///
    /// The first call builds the indexes; see [`Archive::index_looks`].
    pub fn mesh_look(&self, mesh_name: &str) -> Result<Option<MeshLook>> {
        let Some(sha) = self.ebx.get(&mesh_name.to_ascii_lowercase()) else {
            return Err(FrostbiteError::NotFound(mesh_name.to_owned()));
        };
        let mesh = ebx::Ebx::parse(&self.read_payload(sha)?)?;
        let mesh_file = mesh.guid;
        let index = self.variation_index();
        let dbs = index
            .by_import
            .get(&mesh_file)
            .map_or(&[][..], Vec::as_slice);
        for &place in dbs {
            let db = ebx::Ebx::parse(&self.read_ebx(&index.names[place as usize])?)?;
            let looks = variation::looks(&db, &mesh_file);
            let Some(materials) = variation::dressed(&looks) else {
                continue;
            };
            let mut vectors = material::vectors(&mesh).into_iter();
            let wear = materials
                .iter()
                .map(|m| MaterialWear {
                    textures: m
                        .textures
                        .iter()
                        .filter_map(|(slot, id)| {
                            Some((slot.clone(), self.ebx_name(id)?.to_owned()))
                        })
                        .collect(),
                    vectors: vectors.next().unwrap_or_default(),
                })
                .collect();
            return Ok(Some(wear));
        }
        Ok(None)
    }
}

impl Layer {
    /// The archive file a catalogue entry points into.
    fn archive(&self, at: &CatEntry) -> PathBuf {
        self.dir.join(format!("cas_{:02}.cas", at.archive))
    }
}

/// One archive file, open, with its length.
struct OpenArchive {
    file: fs::File,
    len: u64,
    path: PathBuf,
}

impl OpenArchive {
    fn open(path: PathBuf) -> Result<Self> {
        let file = open_file(&path)?;
        let len = file.metadata()?.len();
        Ok(OpenArchive { file, len, path })
    }

    /// Refuse a catalogue entry that does not lie inside this file.  The
    /// catalogue's size is trusted to make room only after this.
    fn holds(&self, at: &CatEntry) -> Result<()> {
        if u64::from(at.offset) + u64::from(at.size) > self.len {
            return malformed(format!(
                "payload of {} bytes at {} runs past the end of {}",
                at.size,
                at.offset,
                self.path.display()
            ));
        }
        Ok(())
    }

    /// The payload at `at` as the archive keeps it, still packed.
    fn stored(&mut self, at: &CatEntry) -> Result<Vec<u8>> {
        self.holds(at)?;
        let mut raw = vec![0; at.size as usize];
        self.file.seek(SeekFrom::Start(u64::from(at.offset)))?;
        self.file.read_exact(&mut raw)?;
        Ok(raw)
    }

    /// Read and unpack the first block of the payload at `at`.
    fn first_block(&mut self, at: &CatEntry) -> Result<Vec<u8>> {
        self.holds(at)?;
        let mut head = [0u8; 8];
        if (at.size as usize) < head.len() {
            return malformed(format!(
                "payload of {} bytes at {} in {} is shorter than a block's header",
                at.size,
                at.offset,
                self.path.display()
            ));
        }
        self.file.seek(SeekFrom::Start(u64::from(at.offset)))?;
        self.file.read_exact(&mut head)?;
        let mut stored = usize::from(u16::from_be_bytes([head[6], head[7]]));
        if stored == 0 && matches!(head[4..6], [0x00, 0x70 | 0x71]) {
            stored = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        }
        let mut raw = head.to_vec();
        // No more than the payload, which is known to lie in the file.
        raw.resize(stored.saturating_add(8).min(at.size as usize), 0);
        self.file.read_exact(&mut raw[8..])?;
        unpack_blocks(&raw)
    }
}

/// One line of [`Archive::files`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub path: String,
    pub sha1: [u8; 20],
}

/// Resource types with a known meaning.
const RES_TYPES: &[(u32, &str)] = &[
    (0x5C49_54A6, "Texture"),
    (0x49B1_56D4, "MeshSet"),
    (0x51A3_C853, "AssetBank"),
    (0x59C7_9990, "FaceFx"),
    (0xE36F_0D59, "ClothAsset"),
    (0xEB22_8507, "HeadMorph"),
    (0x24A0_19CC, "MaterialMorph"),
    (0x7674_2DC8, "DelayLoadBundle"),
    (0x36F3_F2C0, "ShaderDatabase"),
];

/// The file extension a resource of this type is listed under: its name
/// when known, else `res_` and the number in hex.
pub fn res_extension(res_type: u32) -> String {
    match RES_TYPES.iter().find(|(t, _)| *t == res_type) {
        Some((_, name)) => (*name).to_owned(),
        None => format!("res_{res_type:08x}"),
    }
}

/// Undo [`res_extension`]: the resource name and type a listed path stands
/// for, or `None` when the path is not a resource.
pub fn split_res_path(path: &str) -> Option<(&str, u32)> {
    let (name, ext) = path.rsplit_once('.')?;
    if let Some((t, _)) = RES_TYPES.iter().find(|(_, n)| *n == ext) {
        return Some((name, *t));
    }
    let hex = ext.strip_prefix("res_")?;
    Some((name, u32::from_str_radix(hex, 16).ok()?))
}

fn name_of(e: &Value) -> Option<String> {
    e.get("name")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase)
}

fn sha_of(e: &Value) -> Option<[u8; 20]> {
    e.get("sha1").and_then(Value::as_sha1)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
