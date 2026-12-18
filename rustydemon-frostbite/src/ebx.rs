//! Asset descriptions ("ebx"): typed records that carry their own layout.
//!
//! Every asset has one: a mesh's materials, a skeleton's bones, a table of
//! which textures a mesh wears.  The file lists the types and fields it
//! uses, then the records themselves, so it can be read without knowing
//! the game's classes.
//!
//! ```text
//!   0  CE D1 B2 0F   magic (little-endian files)
//!   4  u32   where the strings start
//!   8  u32   bytes from there to the end
//!  12  u32   import count
//!  16  u16   instance runs
//!  18  u16   how many of those runs give their instances an id
//!  20  u16   distinct types among the instances
//!  22  u16   type count
//!  24  u16   field count
//!  26  u16   bytes of names
//!  28  u32   bytes of strings
//!  32  u32   array count
//!  36  u32   bytes of instance data
//!  40  [16]  this file's id
//!  64  imports: [16] file id, [16] instance id, each
//!      names, zero-ended, found by hash
//!      fields: u32 name hash, u16 type, u16 refers to, u32 offset, u32
//!      types:  u32 name hash, u32 first field, u8 field count,
//!              u8 alignment, u16 type, u16 size, u16
//!      instance runs: u16 type, u16 how many
//!      (padding to sixteen bytes)
//!      arrays: u32 offset, u32 count, u32 type
//!  strings, then instance data, then array data
//! ```
//!
//! A field's kind is bits 4 to 8 of its type.  A base class is a field
//! named `$` laid over the start of the object; its fields are given here
//! as the object's own.
//!
//! An instance aligned to four bytes counts its field offsets, and its
//! size, from eight bytes before where it starts.

use std::cell::Cell;

use crate::{malformed, FrostbiteError};

#[cfg(test)]
#[path = "ebx_tests.rs"]
mod tests;

type Result<T> = std::result::Result<T, FrostbiteError>;

const MAGIC: [u8; 4] = [0xCE, 0xD1, 0xB2, 0x0F];
const MAGIC_SWAPPED: [u8; 4] = [0x0F, 0xB2, 0xD1, 0xCE];
const HEADER_LEN: usize = 64;
/// Deeper than any asset nests; past it the file is taken as bad.
const MAX_DEPTH: usize = 64;
/// What one value is counted as against a file's allowance, on top of the
/// text it carries: about what it takes in memory.
const VALUE_COST: usize = 64;
/// How many bytes of values a file may make for each byte of its own.
/// Types can name each other, and many fields can share one string, so
/// without a ceiling a small file could describe more than memory holds.
/// The fullest file in Dragon Age: Inquisition, an array of single bytes,
/// spends 64.
const ALLOWANCE_PER_BYTE: usize = 512;

/// A pointer to an instance in another file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Import {
    pub file: [u8; 16],
    pub instance: [u8; 16],
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Object(Object),
    Array(Vec<Value>),
    /// Another instance of this file, by its place in [`Ebx::instances`].
    Instance(usize),
    /// An instance of another file, by its place in [`Ebx::imports`].
    Import(usize),
    /// A reference that points at nothing.
    Null,
    String(String),
    /// An enum's value by name.
    Enum(String),
    /// An enum value its type does not name.
    EnumNumber(i32),
    Bool(bool),
    Int(i64),
    UInt(u64),
    Float(f64),
    Guid([u8; 16]),
    Sha1([u8; 20]),
    /// The id of a resource.
    Resource(u64),
    FileRef(u32),
}

impl Value {
    pub fn as_object(&self) -> Option<&Object> {
        match self {
            Value::Object(o) => Some(o),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&[Value]> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) | Value::Enum(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Float(f) => Some(*f),
            Value::Int(i) => Some(*i as f64),
            Value::UInt(u) => Some(*u as f64),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        match self {
            Value::UInt(u) => Some(*u),
            Value::Int(i) => u64::try_from(*i).ok(),
            _ => None,
        }
    }
}

/// A record: its type's name and its fields in file order.
#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub type_name: String,
    pub fields: Vec<(String, Value)>,
}

impl Object {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.fields.iter().find(|(n, _)| n == name).map(|(_, v)| v)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    /// Present for the instances other files can point at.
    pub guid: Option<[u8; 16]>,
    pub object: Object,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ebx {
    pub guid: [u8; 16],
    pub imports: Vec<Import>,
    pub instances: Vec<Instance>,
}

/// The file's id, from its first 64 bytes or more.  `None` when the bytes
/// are too few or not an asset description.
pub fn file_guid(start: &[u8]) -> Option<[u8; 16]> {
    if !start.starts_with(&MAGIC) {
        return None;
    }
    start.get(40..56)?.try_into().ok()
}

/// The files this one points into, from as much of its start as holds the
/// import list.
pub fn import_files(start: &[u8]) -> Result<Vec<[u8; 16]>> {
    let r = Reader { data: start };
    if !start.starts_with(&MAGIC) {
        return malformed("not an asset description");
    }
    let count = r.u32(12)? as usize;
    // Each import is a file id, then an instance id.
    (0..count)
        .map(|i| {
            let import = r.slice(HEADER_LEN + i * 32, 32)?;
            Ok(import[..16].try_into().expect("length checked"))
        })
        .collect()
}

struct Reader<'a> {
    data: &'a [u8],
}

impl<'a> Reader<'a> {
    fn slice(&self, at: usize, len: usize) -> Result<&'a [u8]> {
        match at.checked_add(len).and_then(|end| self.data.get(at..end)) {
            Some(s) => Ok(s),
            None => malformed(format!(
                "asset description wants {len} bytes at {at}, and has {}",
                self.data.len()
            )),
        }
    }

    fn array<const N: usize>(&self, at: usize) -> Result<[u8; N]> {
        Ok(self.slice(at, N)?.try_into().expect("length checked"))
    }

    fn u16(&self, at: usize) -> Result<u16> {
        Ok(u16::from_le_bytes(self.array(at)?))
    }

    fn u32(&self, at: usize) -> Result<u32> {
        Ok(u32::from_le_bytes(self.array(at)?))
    }
}

struct Field {
    name: String,
    kind: u8,
    refers: usize,
    offset: u32,
}

struct Type {
    name: String,
    first_field: usize,
    field_count: usize,
    align: usize,
    size: usize,
}

struct Layout<'a> {
    r: Reader<'a>,
    fields: Vec<Field>,
    types: Vec<Type>,
    /// (offset, count) of each array in the array data.
    arrays: Vec<(usize, usize)>,
    import_count: usize,
    instance_count: usize,
    strings_at: usize,
    arrays_at: usize,
    /// What is left of the file's allowance; see [`ALLOWANCE_PER_BYTE`].
    allowance: Cell<usize>,
}

fn name_hash(name: &[u8]) -> u32 {
    name.iter()
        .fold(5381u32, |h, &c| h.wrapping_mul(33) ^ u32::from(c))
}

fn latin1(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| char::from(b)).collect()
}

impl Layout<'_> {
    fn type_at(&self, index: usize) -> Result<&Type> {
        match self.types.get(index) {
            Some(t) => Ok(t),
            None => malformed(format!("asset description has no type {index}")),
        }
    }

    fn fields_of(&self, t: &Type) -> Result<&[Field]> {
        match self
            .fields
            .get(t.first_field..t.first_field.saturating_add(t.field_count))
        {
            Some(f) => Ok(f),
            None => malformed(format!("type {} has fields that are not there", t.name)),
        }
    }

    /// Take `cost` from the file's allowance, or refuse when it is spent.
    fn spend(&self, cost: usize) -> Result<()> {
        match self.allowance.get().checked_sub(cost) {
            Some(left) => {
                self.allowance.set(left);
                Ok(())
            }
            None => malformed("asset description holds more than a file its size can"),
        }
    }

    fn object(&self, type_index: usize, at: usize, depth: usize) -> Result<Object> {
        let t = self.type_at(type_index)?;
        self.spend(t.name.len())?;
        let mut fields = Vec::new();
        self.fill(t, at, depth, &mut fields)?;
        Ok(Object {
            type_name: t.name.clone(),
            fields,
        })
    }

    fn fill(
        &self,
        t: &Type,
        at: usize,
        depth: usize,
        out: &mut Vec<(String, Value)>,
    ) -> Result<()> {
        if depth > MAX_DEPTH {
            return malformed("asset description nests too deeply");
        }
        // A base class makes no value of its own, so it is counted here.
        self.spend(VALUE_COST)?;
        for f in self.fields_of(t)? {
            if f.name == "$" {
                // The base class shares this object's start.
                self.fill(self.type_at(f.refers)?, at, depth + 1, out)?;
            } else {
                let Some(field_at) = at.checked_add(f.offset as usize) else {
                    return malformed(format!("field {} lies past any file's end", f.name));
                };
                let value = self.value(f, field_at, depth + 1)?;
                self.spend(f.name.len())?;
                out.push((f.name.clone(), value));
            }
        }
        Ok(())
    }

    /// Bytes one value of this field's kind takes, as an array element.
    fn size(&self, f: &Field) -> Result<usize> {
        Ok(match f.kind {
            0x00 | 0x02 => self.type_at(f.refers)?.size,
            0x0A..=0x0C => 1,
            0x0D | 0x0E => 2,
            0x03 | 0x04 | 0x07..=0x09 | 0x0F | 0x10 | 0x13 => 4,
            0x11 | 0x12 | 0x14 | 0x17 => 8,
            0x15 => 16,
            0x16 => 20,
            other => return malformed(format!("field kind 0x{other:02x} is not read yet")),
        })
    }

    fn value(&self, f: &Field, at: usize, depth: usize) -> Result<Value> {
        if depth > MAX_DEPTH {
            return malformed("asset description nests too deeply");
        }
        self.spend(VALUE_COST)?;
        let r = &self.r;
        Ok(match f.kind {
            0x00 | 0x02 => Value::Object(self.object(f.refers, at, depth)?),
            0x03 => {
                let v = r.u32(at)?;
                let index = (v & 0x7FFF_FFFF) as usize;
                if v >> 31 == 1 {
                    if index >= self.import_count {
                        return malformed(format!(
                            "reference to import {index}, which is not there"
                        ));
                    }
                    Value::Import(index)
                } else if v == 0 {
                    Value::Null
                } else if index > self.instance_count {
                    return malformed(format!("reference to instance {index}, which is not there"));
                } else {
                    Value::Instance(index - 1)
                }
            }
            0x04 => {
                let which = r.u32(at)? as usize;
                let Some(&(offset, count)) = self.arrays.get(which) else {
                    return malformed(format!("field names array {which}, which is not there"));
                };
                let array_type = self.type_at(f.refers)?;
                let Some(member) = self.fields_of(array_type)?.first() else {
                    return malformed(format!("array type {} has no member", array_type.name));
                };
                let size = self.size(member)?;
                if size == 0 && count > 0 {
                    // Nothing in the file would bound how many there are.
                    return malformed(format!("array {which} holds {count} elements of no size"));
                }
                let Some(base) = self.arrays_at.checked_add(offset) else {
                    return malformed(format!("array {which} lies past any file's end"));
                };
                // Refuse a count the file cannot hold before reading any.
                r.slice(base, count.saturating_mul(size))?;
                // Room is made as the elements read, never from the count.
                let mut items = Vec::new();
                for i in 0..count {
                    // An array inside an array is a level deeper.
                    items.push(self.value(member, base + i * size, depth + 1)?);
                }
                Value::Array(items)
            }
            0x07 => {
                let offset = r.u32(at)?;
                if offset == u32::MAX {
                    Value::String(String::new())
                } else {
                    let start = self.strings_at.saturating_add(offset as usize);
                    let rest = r.data.get(start..).unwrap_or(&[]);
                    match rest.iter().position(|&b| b == 0) {
                        Some(len) => {
                            self.spend(len)?;
                            Value::String(latin1(&rest[..len]))
                        }
                        None => return malformed(format!("string at {start} never ends")),
                    }
                }
            }
            0x08 => {
                let v = r.u32(at)? as i32;
                let named = self
                    .fields_of(self.type_at(f.refers)?)?
                    .iter()
                    .find(|e| e.offset as i32 == v);
                match named {
                    Some(e) => {
                        self.spend(e.name.len())?;
                        Value::Enum(e.name.clone())
                    }
                    None => Value::EnumNumber(v),
                }
            }
            0x09 => Value::FileRef(r.u32(at)?),
            0x0A => Value::Bool(r.slice(at, 1)?[0] != 0),
            0x0B => Value::Int(i64::from(r.slice(at, 1)?[0] as i8)),
            0x0C => Value::UInt(u64::from(r.slice(at, 1)?[0])),
            0x0D => Value::Int(i64::from(r.u16(at)? as i16)),
            0x0E => Value::UInt(u64::from(r.u16(at)?)),
            0x0F => Value::Int(i64::from(r.u32(at)? as i32)),
            0x10 => Value::UInt(u64::from(r.u32(at)?)),
            0x11 => Value::Int(i64::from_le_bytes(r.array(at)?)),
            0x12 => Value::UInt(u64::from_le_bytes(r.array(at)?)),
            0x13 => Value::Float(f64::from(f32::from_le_bytes(r.array(at)?))),
            0x14 => Value::Float(f64::from_le_bytes(r.array(at)?)),
            0x15 => Value::Guid(r.array(at)?),
            0x16 => Value::Sha1(r.array(at)?),
            0x17 => Value::Resource(u64::from_le_bytes(r.array(at)?)),
            other => return malformed(format!("field kind 0x{other:02x} is not read yet")),
        })
    }
}

impl Ebx {
    pub fn parse(raw: &[u8]) -> Result<Self> {
        if raw.starts_with(&MAGIC_SWAPPED) {
            return malformed("big-endian asset descriptions are not read yet");
        }
        if !raw.starts_with(&MAGIC) {
            return malformed("not an asset description");
        }
        let r = Reader { data: raw };
        let strings_at = r.u32(4)? as usize;
        let import_count = r.u32(12)? as usize;
        let run_count = usize::from(r.u16(16)?);
        let runs_with_ids = usize::from(r.u16(18)?);
        let type_count = usize::from(r.u16(22)?);
        let field_count = usize::from(r.u16(24)?);
        let names_len = usize::from(r.u16(26)?);
        let strings_len = r.u32(28)? as usize;
        let array_count = r.u32(32)? as usize;
        let payload_len = r.u32(36)? as usize;
        let guid = r.array(40)?;

        let mut at = HEADER_LEN;
        // Check the tables fit before making room for them.
        r.slice(at, import_count.saturating_mul(32))?;
        let mut imports = Vec::with_capacity(import_count);
        for _ in 0..import_count {
            imports.push(Import {
                file: r.array(at)?,
                instance: r.array(at + 16)?,
            });
            at += 32;
        }
        let names: Vec<(u32, String)> = r
            .slice(at, names_len)?
            .split(|&b| b == 0)
            .filter(|n| !n.is_empty())
            .map(|n| (name_hash(n), latin1(n)))
            .collect();
        let name_of = |hash: u32| match names.iter().find(|(h, _)| *h == hash) {
            Some((_, name)) => name.clone(),
            None => format!("#{hash:08x}"),
        };
        at += names_len;

        r.slice(at, field_count * 16)?;
        let mut fields = Vec::with_capacity(field_count);
        for _ in 0..field_count {
            fields.push(Field {
                name: name_of(r.u32(at)?),
                kind: ((r.u16(at + 4)? >> 4) & 0x1F) as u8,
                refers: usize::from(r.u16(at + 6)?),
                offset: r.u32(at + 8)?,
            });
            at += 16;
        }
        r.slice(at, type_count * 16)?;
        let mut types = Vec::with_capacity(type_count);
        for _ in 0..type_count {
            let counts = r.slice(at + 8, 2)?;
            types.push(Type {
                name: name_of(r.u32(at)?),
                first_field: r.u32(at + 4)? as usize,
                field_count: usize::from(counts[0]),
                align: usize::from(counts[1]).max(1),
                size: usize::from(r.u16(at + 12)?),
            });
            at += 16;
        }
        let mut runs = Vec::with_capacity(run_count);
        for _ in 0..run_count {
            runs.push((usize::from(r.u16(at)?), usize::from(r.u16(at + 2)?)));
            at += 4;
        }
        at = at.next_multiple_of(16);
        r.slice(at, array_count.saturating_mul(12))?;
        let mut arrays = Vec::with_capacity(array_count);
        for _ in 0..array_count {
            arrays.push((r.u32(at)? as usize, r.u32(at + 4)? as usize));
            at += 12;
        }

        let payload_at = strings_at.saturating_add(strings_len);
        let layout = Layout {
            r,
            fields,
            types,
            arrays,
            import_count,
            instance_count: runs.iter().map(|(_, n)| n).sum(),
            strings_at,
            arrays_at: payload_at.saturating_add(payload_len),
            allowance: Cell::new(raw.len().saturating_mul(ALLOWANCE_PER_BYTE)),
        };

        // Find where each instance sits, then read them: a reference may
        // point forward.
        // Room is made as they are found, never from the counts: a run can
        // claim 65,535 instances of a type that takes no bytes.
        let mut placed = Vec::new();
        let mut at = payload_at;
        for (run, &(type_index, count)) in runs.iter().enumerate() {
            let t = layout.type_at(type_index)?;
            let shift = if t.align == 4 { 8 } else { 0 };
            for _ in 0..count {
                layout.spend(VALUE_COST)?;
                let Some(aligned) = at.checked_next_multiple_of(t.align) else {
                    return malformed("instance lies past any file's end");
                };
                at = aligned;
                let mut guid = None;
                if run < runs_with_ids {
                    guid = Some(layout.r.array(at)?);
                    at += 16;
                }
                let Some(origin) = at.checked_sub(shift) else {
                    return malformed("instance starts before the file does");
                };
                // The whole instance has to lie in the file.
                let len = t.size.max(shift);
                layout.r.slice(origin, len)?;
                placed.push((guid, type_index, origin));
                at = origin + len;
            }
        }
        let instances = placed
            .into_iter()
            .map(|(guid, type_index, origin)| {
                Ok(Instance {
                    guid,
                    object: layout.object(type_index, origin, 0)?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        Ok(Ebx {
            guid,
            imports,
            instances,
        })
    }
}
