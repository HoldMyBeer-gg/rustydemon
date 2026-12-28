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
//! * `EMAP`, which columns hold codes and which list of them, and `EDFS`,
//!   the lists; a file without them, or with damaged ones, still names
//!   its columns
//!
//! The file is the user's to download: its licence (CC BY-SA 4.0) is not
//! this program's.

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)
)]

use std::cell::Cell;
use std::collections::HashMap;
use std::sync::Arc;

/// The largest definitions file read.  The real one is 13 MB.
pub const MAX_FILE: u64 = 128 << 20;
/// The file's name in the settings folder, where it is found at start.
pub const FILE_NAME: &str = "all.bdbd";
/// The longest name read, and as much of a note as is kept.
const MAX_TEXT: usize = 512;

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
    /// The community's note on the column, or empty.
    pub comment: String,
    /// The codes it holds.
    pub codes: Vec<CodeUse>,
}

/// A list of codes and what each means.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Codes {
    /// Each bit is a code of its own.
    pub flags: bool,
    pub names: HashMap<i64, String>,
}

/// Where a column holds the codes of a list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeUse {
    /// Which value of an array; `None` for every one.
    pub index: Option<usize>,
    /// Only in rows where this column has this value.
    pub when: Option<(String, String)>,
    pub codes: Arc<Codes>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TableNames {
    pub name: String,
    pub columns: Vec<Column>,
}

#[derive(Default)]
pub struct Definitions {
    tables: HashMap<u32, Stored>,
    /// By table name, then column name.
    uses: HashMap<(String, String), Vec<CodeUse>>,
}

/// A column's own facts, the same in every layout.
struct Base {
    name: String,
    kind: Type,
    refers_to: String,
    comment: String,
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

/// The string block, and how much text may still be copied out of it.
struct Strings<'a> {
    block: &'a [u8],
    /// Anything may name the same string again, so the copies are held to
    /// the size of the file. The real one uses a small part of that.
    left: Cell<usize>,
}

impl Strings<'_> {
    /// The string at `at`; -1 is no string.
    fn bytes(&self, at: u32) -> Option<&[u8]> {
        if at == u32::MAX {
            return Some(&[]);
        }
        let mut r = Reader {
            left: self.block.get(usize::try_from(at).ok()?..)?,
        };
        let len = usize::from(r.u16()?);
        r.take(len)
    }

    fn copy(&self, bytes: &[u8]) -> Option<String> {
        self.left.set(self.left.get().checked_sub(bytes.len())?);
        Some(String::from_utf8_lossy(bytes).into_owned())
    }

    /// A name, refused when it is longer than any real one.
    fn name(&self, at: u32) -> Option<String> {
        let bytes = self.bytes(at)?;
        (bytes.len() <= MAX_TEXT).then(|| self.copy(bytes))?
    }

    /// A note, cut short when it is long.
    fn note(&self, at: u32) -> Option<String> {
        let bytes = self.bytes(at)?;
        match bytes.get(..MAX_TEXT) {
            Some(start) if bytes.len() > MAX_TEXT => {
                let start = self.copy(start)?;
                Some(format!("{}...", start.trim_end_matches('\u{FFFD}')))
            }
            _ => self.copy(bytes),
        }
    }
}

/// `WEAPON_PERCENT_DAMAGE` as `Weapon percent damage`; a name that is not
/// all capitals is left as it is.
fn readable(name: &str) -> String {
    if name.chars().any(|c| c.is_ascii_lowercase()) {
        return name.to_string();
    }
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        out.push(match c {
            '_' => ' ',
            c if i == 0 => c,
            c => c.to_ascii_lowercase(),
        });
    }
    out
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
            .map(|(tables, block)| Self {
                tables,
                uses: Self::uses(&mut r, &block).unwrap_or_default(),
            })
            .ok_or_else(|| "the table definitions file is cut short or damaged".into())
    }

    /// Which columns hold codes, joined with what the codes mean.
    fn uses(r: &mut Reader, block: &Strings) -> Option<HashMap<(String, String), Vec<CodeUse>>> {
        r.tag(b"EMAP")?;
        let mut maps = Vec::new();
        for _ in 0..r.count(30)? {
            let _kind = r.u8()?;
            let column = (block.name(r.u32()?)?, block.name(r.u32()?)?);
            // -1 is "not an array".
            let index = usize::from(r.u8()?);
            let index = (index != 0xFF).then_some(index);
            let list = block.name(r.u32()?)?;
            let table = block.name(r.u32()?)?;
            let when = (block.name(r.u32()?)?, block.name(r.u32()?)?);
            r.skip(1, 4)?;
            // A condition on another table cannot be looked up from a row.
            if table.is_empty() || table == column.0 {
                maps.push((column, index, list, (!when.0.is_empty()).then_some(when)));
            }
        }

        r.tag(b"EDFS")?;
        let mut lists: HashMap<String, Arc<Codes>> = HashMap::new();
        for _ in 0..r.count(9)? {
            let mut codes = Codes {
                flags: r.u8()? == 0,
                names: HashMap::new(),
            };
            let name = block.name(r.u32()?)?;
            for _ in 0..r.count(24)? {
                let value = i64::from_le_bytes(r.array()?);
                let mut says = readable(&block.name(r.u32()?)?);
                let note = block.note(r.u32()?)?;
                let ranges = r.count(14)?;
                r.skip(ranges, 14)?;
                let builds = r.count(7)?;
                r.skip(builds, 7)?;
                // Meanings some builds had of their own are left out: which
                // build a table is from is not known here.
                if ranges > 0 || builds > 0 {
                    continue;
                }
                if !note.is_empty() {
                    says = if says.is_empty() {
                        note
                    } else {
                        format!("{says} ({note})")
                    };
                }
                if !says.is_empty() {
                    codes.names.entry(value).or_insert(says);
                }
            }
            lists.insert(name, Arc::new(codes));
        }

        let mut uses: HashMap<_, Vec<CodeUse>> = HashMap::new();
        for (column, index, list, when) in maps {
            if let Some(codes) = lists.get(&list) {
                uses.entry(column).or_default().push(CodeUse {
                    index,
                    when,
                    codes: Arc::clone(codes),
                });
            }
        }
        Some(uses)
    }

    fn tables<'a>(r: &mut Reader<'a>) -> Option<(HashMap<u32, Stored>, Strings<'a>)> {
        r.tag(b"STRB")?;
        let size = r.count(1)?;
        let whole = r.left.len();
        let block = Strings {
            block: r.take(size)?,
            left: Cell::new(whole),
        };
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
                &block,
            )?;
            tables.insert(hash, table);
        }
        Some((tables, block))
    }

    fn table(r: &mut Reader, block: &Strings) -> Option<(u32, Stored)> {
        let hash = r.u32()?;
        r.skip(2, 4)?;
        let name = block.name(r.u32()?)?;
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
            let name = block.name(r.u32()?)?;
            let refers_to = block.name(r.u32()?)?;
            r.skip(1, 4)?;
            let comment = block.note(r.u32()?)?;
            columns.push(Base {
                name,
                kind,
                refers_to,
                comment,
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
                    comment: base.comment.clone(),
                    codes: self
                        .uses
                        .get(&(table.name.clone(), base.name.clone()))
                        .cloned()
                        .unwrap_or_default(),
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
