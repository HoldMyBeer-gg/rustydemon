//! Names and types for the columns of the game's data tables.
//!
//! A `.db2` table stores its columns without names.  The WoWDBDefs project
//! keeps the names for every table and layout, and publishes them as one
//! file, `all.bdbd`:
//!
//! * `BDBD`, version 1
//! * `STRB`, a size, then strings, each a 16-bit length and its bytes;
//!   the rest of the file names a string by its offset here, or -1 for none
//! * `TBLS`, a count, a 12-byte index entry per table, then per table a
//!   `TABL` chunk with its columns and, for each layout it has had, which
//!   columns are stored and in what order
//! * enum names, which are not read here
//!
//! The file is the user's to download: its licence (CC BY-SA 4.0) is not
//! this program's.

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)
)]

use std::collections::HashMap;

/// The largest definitions file read.  The real one is 13 MB.
pub const MAX_FILE: u64 = 128 << 20;
/// The file's name in the settings folder, where it is found at start.
pub const FILE_NAME: &str = "all.bdbd";
/// The longest name read.
const MAX_NAME: usize = 512;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Int,
    Float,
    Text,
}

/// One column as a given layout stores it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub kind: Type,
    /// Width of one value in bits; 0 when the definitions give none.
    pub bits: u8,
    pub signed: bool,
    /// Kept beside the records and not in them: a row id or its parent.
    pub outside: bool,
    pub is_id: bool,
    /// The parent row's id, from the table's relationship data.
    pub is_parent: bool,
    /// The table this column's values are rows of, or empty.
    pub refers_to: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableNames {
    pub name: String,
    pub columns: Vec<Column>,
}

#[derive(Default)]
pub struct Definitions {
    tables: HashMap<u32, Stored>,
}

/// A column's own facts, the same in every layout.
struct Base {
    name: String,
    kind: Type,
    refers_to: String,
}

struct Stored {
    name: String,
    columns: Vec<Base>,
    /// The layouts a list of placed columns is for, and the list.
    layouts: Vec<(Vec<u32>, Vec<Placed>)>,
}

struct Placed {
    flags: u8,
    bits: u8,
    column: u16,
}

/// Reads forward through the file; `None` once it runs out.
struct Reader<'a> {
    left: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.left.split_at_checked(len)?;
        self.left = rest;
        Some(head)
    }
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }
    fn u8(&mut self) -> Option<u8> {
        self.array::<1>().map(|[b]| b)
    }
    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_le_bytes)
    }
    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }
    /// A count of things that each take at least `each` bytes, refused when
    /// the file is too short to hold them.
    fn count(&mut self, each: usize) -> Option<usize> {
        let n = usize::try_from(self.u32()?).ok()?;
        (n.checked_mul(each)? <= self.left.len()).then_some(n)
    }
    fn skip(&mut self, count: usize, each: usize) -> Option<()> {
        self.take(count.checked_mul(each)?).map(drop)
    }
    fn tag(&mut self, tag: &[u8; 4]) -> Option<()> {
        (self.take(4)? == tag).then_some(())
    }
}

/// The string at `at` in the string block; -1 is no string.
fn string(block: &[u8], at: u32) -> Option<String> {
    if at == u32::MAX {
        return Some(String::new());
    }
    let mut r = Reader {
        left: block.get(usize::try_from(at).ok()?..)?,
    };
    let len = usize::from(r.u16()?);
    // One string of 64 KB named by every column would take the memory of
    // many files this size; the real names are short.
    if len > MAX_NAME {
        return None;
    }
    Some(String::from_utf8_lossy(r.take(len)?).into_owned())
}

impl Definitions {
    pub fn parse(data: &[u8]) -> Result<Self, String> {
        let mut r = Reader { left: data };
        if r.tag(b"BDBD").is_none() {
            return Err("not a table definitions file (all.bdbd)".into());
        }
        match r.u32() {
            Some(1) => {}
            Some(v) => return Err(format!("table definitions version {v} is not supported")),
            None => return Err("the table definitions file is cut short".into()),
        }
        Self::tables(&mut r)
            .map(|tables| Self { tables })
            .ok_or_else(|| "the table definitions file is cut short or damaged".into())
    }

    fn tables(r: &mut Reader) -> Option<HashMap<u32, Stored>> {
        r.tag(b"STRB")?;
        let size = r.count(1)?;
        let block = r.take(size)?;
        r.tag(b"TBLS")?;
        let count = r.count(12)?;
        r.skip(count, 12)?;
        let mut tables = HashMap::new();
        for _ in 0..count {
            r.tag(b"TABL")?;
            let size = r.count(1)?;
            let (hash, table) = Self::table(
                &mut Reader {
                    left: r.take(size)?,
                },
                block,
            )?;
            tables.insert(hash, table);
        }
        Some(tables)
    }

    fn table(r: &mut Reader, block: &[u8]) -> Option<(u32, Stored)> {
        let hash = r.u32()?;
        r.skip(2, 4)?;
        let name = string(block, r.u32()?)?;
        let (column_count, layout_count) = (r.u16()?, r.u16()?);
        let mut columns = Vec::new();
        for _ in 0..column_count {
            let kind = match r.u8()? {
                0 => Type::Int,
                1 => Type::Float,
                2 | 3 => Type::Text,
                _ => return None,
            };
            r.skip(1, 1)?;
            let name = string(block, r.u32()?)?;
            let refers_to = string(block, r.u32()?)?;
            r.skip(2, 4)?;
            columns.push(Base {
                name,
                kind,
                refers_to,
            });
        }
        let mut layouts = Vec::new();
        for _ in 0..layout_count {
            let n = r.count(4)?;
            let hashes = (0..n).map(|_| r.u32()).collect::<Option<Vec<_>>>()?;
            // Builds and build ranges: the layout hash already says which.
            let builds = r.count(7)?;
            r.skip(builds, 7)?;
            let ranges = r.count(14)?;
            r.skip(ranges, 14)?;
            let n = r.count(9)?;
            let mut placed = Vec::new();
            for _ in 0..n {
                let (flags, bits, column) = (r.u8()?, r.u8()?, r.u16()?);
                r.skip(5, 1)?;
                columns.get(usize::from(column))?;
                placed.push(Placed {
                    flags,
                    bits,
                    column,
                });
            }
            r.skip(1, 4)?;
            // Old formats have no layout hash, and no table here is one.
            if !hashes.is_empty() {
                layouts.push((hashes, placed));
            }
        }
        Some((
            hash,
            Stored {
                name,
                columns,
                layouts,
            },
        ))
    }

    /// The columns of the table whose header holds these two hashes.
    pub fn find(&self, table_hash: u32, layout_hash: u32) -> Option<TableNames> {
        let table = self.tables.get(&table_hash)?;
        let (_, placed) = table
            .layouts
            .iter()
            .find(|(hashes, _)| hashes.contains(&layout_hash))?;
        let columns = placed
            .iter()
            .map(|p| {
                let base = table.columns.get(usize::from(p.column))?;
                Some(Column {
                    name: base.name.clone(),
                    kind: base.kind,
                    bits: p.bits,
                    signed: p.flags & 1 != 0,
                    outside: p.flags & 2 != 0,
                    is_id: p.flags & 4 != 0,
                    is_parent: p.flags & 8 != 0,
                    refers_to: base.refers_to.clone(),
                })
            })
            .collect::<Option<_>>()?;
        Some(TableNames {
            name: table.name.clone(),
            columns,
        })
    }

    pub fn len(&self) -> usize {
        self.tables.len()
    }
}

#[cfg(test)]
#[path = "db_defs_tests.rs"]
pub(crate) mod tests;

#[cfg(test)]
#[test]
fn the_real_file_reads_when_it_is_there() {
    let Some(path) = std::env::var_os("RUSTYDEMON_BDBD") else {
        return;
    };
    let defs = Definitions::parse(&std::fs::read(path).unwrap()).unwrap();
    assert!(defs.len() > 900, "{}", defs.len());
    // ChrClasses as WoW Forever 1.60.1 stores it.
    let t = defs.find(0xf5889d8c, 0xafc9b0c2).unwrap();
    assert_eq!(t.name, "ChrClasses");
    assert_eq!(t.columns.len(), 43);
    assert!(t.columns.iter().any(|c| c.name == "AttackPowerPerStrength"));
}
