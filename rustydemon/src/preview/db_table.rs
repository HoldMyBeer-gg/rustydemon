//! A data table as people read it: named columns, decimals as decimals,
//! signs, text, and the name of each spell beside its number.
//!
//! [`db2`](super::db2) gives raw values and [`db_defs`](super::db_defs)
//! says what they mean.  Without definitions the values are shown as whole
//! numbers under numbered columns.

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)
)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;

use super::db2::Table;
use super::db_defs::{CodeUse, Column, Definitions, Type};
use super::glossary;

/// FileDataID of the table that names spells.
pub const SPELL_NAMES: u32 = 1990283;

pub type Names = Arc<HashMap<u32, String>>;

/// The most columns shown; the widest real tables have a few hundred.
const MAX_COLUMNS: usize = 4096;
/// The most text a CSV export makes.
const MAX_CSV: usize = 1 << 30;

pub struct Grid {
    pub name: String,
    /// What the reader should know about how the table was read.
    pub note: Option<String>,
    /// Whether loading newer definitions would name the columns.
    pub unnamed: bool,
    heads: Vec<Head>,
    table: Table,
    spells: Names,
}

#[derive(Clone)]
struct Head {
    label: String,
    source: Source,
    show: Show,
    is_spell: bool,
    /// The column's name in the definitions, without a place in an array.
    name: String,
    comment: String,
    codes: Vec<CodeUse>,
}

impl Head {
    /// Whether this is the spell the whole row belongs to.
    fn is_owner(&self) -> bool {
        self.is_spell && self.name == "SpellID"
    }
}

#[derive(Clone, Copy)]
enum Source {
    Id,
    Parent,
    /// A place in the row's fields, and in that field's array.
    Field(usize, usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Show {
    /// As the raw reader gave it.
    Plain,
    Int {
        bits: u8,
        signed: bool,
    },
    Float,
    Text,
    /// The name of the spell with this number.
    SpellName,
}

impl Show {
    fn of(c: &Column) -> Self {
        match c.kind {
            Type::Int => Self::Int {
                bits: c.bits,
                signed: c.signed,
            },
            Type::Float => Self::Float,
            Type::Text => Self::Text,
        }
    }
}

/// The low `bits` of `v` as a number.
fn whole(v: u64, bits: u8, signed: bool) -> String {
    let spare = 64u32.saturating_sub(u32::from(bits));
    if bits == 0 || spare == 0 {
        return if signed {
            v.cast_signed().to_string()
        } else {
            v.to_string()
        };
    }
    let top = v.wrapping_shl(spare);
    if signed {
        top.cast_signed().wrapping_shr(spare).to_string()
    } else {
        top.wrapping_shr(spare).to_string()
    }
}

fn decimal(v: u64) -> String {
    let f = f32::from_bits(u32::try_from(v & 0xFFFF_FFFF).unwrap_or(0));
    if f != 0.0 && f.is_finite() && !(1e-6..1e15).contains(&f.abs()) {
        format!("{f:e}")
    } else {
        f.to_string()
    }
}

impl Grid {
    pub fn read(data: &[u8], defs: Option<&Definitions>) -> Result<Self, String> {
        let bare = Table::parse(data, &[])?;
        let count = bare.field_count;
        let known = defs.and_then(|d| d.find(bare.table_hash, bare.layout_hash));
        let mut note = match (defs, &known) {
            (None, _) => Some("Load the table definitions to see column names.".to_string()),
            (_, None) => {
                Some("The table definitions do not know this version of the table.".into())
            }
            _ => None,
        };
        let known = known.filter(|k| {
            let fits = k.columns.iter().filter(|c| !c.outside).count() == count;
            if !fits {
                note = Some("The table definitions do not fit this table.".into());
            }
            fits
        });

        let all: Vec<usize> = (0..count).collect();
        let text: Vec<usize> = known
            .iter()
            .flat_map(|k| k.columns.iter().filter(|c| !c.outside).enumerate())
            .filter(|(_, c)| c.kind == Type::Text)
            .map(|(i, _)| i)
            .collect();
        let table = Table::parse_text(data, &all, &text)?;

        let mut grid = Self {
            name: known.as_ref().map(|k| k.name.clone()).unwrap_or_default(),
            unnamed: note.is_some(),
            note,
            heads: Vec::new(),
            table,
            spells: Names::default(),
        };
        match known {
            Some(k) => {
                let mut field = 0usize;
                for c in &k.columns {
                    let first = grid.heads.len();
                    let (show, spell) = (Show::of(c), c.refers_to == "Spell");
                    if !c.outside {
                        // The id is taken from the row: a copied row still
                        // holds the id of the row it was copied from.
                        if c.is_id {
                            grid.head(&c.name, Source::Id, Show::Plain, spell)?;
                        } else {
                            grid.field(&c.name, field, show, spell)?;
                        }
                        field = field.saturating_add(1);
                    } else if c.is_id {
                        grid.head(&c.name, Source::Id, Show::Plain, spell)?;
                    } else if c.is_parent {
                        grid.head(&c.name, Source::Parent, show, spell)?;
                    }
                    for (i, head) in grid.heads.iter_mut().skip(first).enumerate() {
                        head.name.clone_from(&c.name);
                        head.comment.clone_from(&c.comment);
                        head.codes = c
                            .codes
                            .iter()
                            .filter(|u| u.index.is_none_or(|at| at == i))
                            .cloned()
                            .collect();
                    }
                }
            }
            None => {
                grid.head("ID", Source::Id, Show::Plain, false)?;
                for i in 0..count {
                    grid.field(&format!("Column {i}"), i, Show::Plain, false)?;
                }
                if grid.table.rows.iter().any(|r| r.parent != 0) {
                    grid.head("Parent", Source::Parent, Show::Plain, false)?;
                }
            }
        }
        // The game stores the spell a row belongs to last of all, where it
        // is off the screen; what a row is about reads best at the front,
        // and what people look it up for right after.
        let topic = grid.topic();
        let of_spell = grid.heads.iter().any(Head::is_owner);
        grid.heads.sort_by_key(|h| match h.source {
            // A row of a spell's table is known by the spell, and its own
            // number is of no use to anyone.
            Source::Id if of_spell => (2, 0),
            Source::Id => (0, 0),
            _ if h.is_owner() => (0, 0),
            _ => glossary::place(&topic, &h.name).map_or((3, 0), |p| (1, p)),
        });
        Ok(grid)
    }

    fn head(&mut self, name: &str, source: Source, show: Show, spell: bool) -> Result<(), String> {
        if self.heads.len() >= MAX_COLUMNS {
            return Err(format!("the table has more than {MAX_COLUMNS} columns"));
        }
        self.heads.push(Head {
            label: name.to_string(),
            source,
            show,
            is_spell: spell,
            name: name.to_string(),
            comment: String::new(),
            codes: Vec::new(),
        });
        Ok(())
    }

    /// One column for a field, or one for each value of an array.
    fn field(&mut self, name: &str, field: usize, show: Show, spell: bool) -> Result<(), String> {
        let first = self.table.rows.first().and_then(|r| r.fields.get(field));
        match first.map_or(1, Vec::len) {
            1 => self.head(name, Source::Field(field, 0), show, spell),
            n => (0..n).try_for_each(|i| {
                self.head(&format!("{name}_{i}"), Source::Field(field, i), show, spell)
            }),
        }
    }

    /// Adds a column of names after every column that holds a spell.
    pub fn name_spells(&mut self, spells: Names) {
        self.spells = spells;
        self.heads.retain(|h| h.show != Show::SpellName);
        self.heads = std::mem::take(&mut self.heads)
            .into_iter()
            .flat_map(|h| {
                let name = h.is_spell.then(|| Head {
                    label: format!("{} name", h.label.strip_suffix("ID").unwrap_or(&h.label)),
                    show: Show::SpellName,
                    is_spell: false,
                    name: String::new(),
                    comment: String::new(),
                    codes: Vec::new(),
                    source: h.source,
                });
                // The spell a row is about goes by its name first.
                let (first, second) = if h.is_owner() {
                    (name, Some(h))
                } else {
                    (Some(h), name)
                };
                first.into_iter().chain(second)
            })
            .collect();
    }

    /// Whether any column holds spells that could be named.
    pub fn has_spells(&self) -> bool {
        self.heads.iter().any(|h| h.is_spell)
    }

    /// How many rows are left out for want of a key.
    pub fn locked(&self) -> usize {
        self.table.locked
    }

    pub fn labels(&self) -> impl Iterator<Item = &str> {
        self.heads.iter().map(|h| h.label.as_str())
    }

    pub fn len(&self) -> usize {
        self.table.rows.len()
    }

    /// What a cell says; nothing for one that is not there.
    pub fn cell(&self, row: usize, column: usize) -> String {
        self.heads
            .get(column)
            .map(|h| self.say(row, h))
            .unwrap_or_default()
    }

    fn say(&self, row: usize, head: &Head) -> String {
        let Some(row) = self.table.rows.get(row) else {
            return String::new();
        };
        let value = match head.source {
            Source::Id => Some(u64::from(row.id)),
            Source::Parent => Some(u64::from(row.parent)),
            Source::Field(f, i) => row.fields.get(f).and_then(|v| v.get(i)).copied(),
        };
        let Some(v) = value else {
            return String::new();
        };
        match head.show {
            Show::Plain => whole(v, 0, v > u64::from(u32::MAX)),
            Show::Int { bits, signed } => whole(v, bits, signed),
            Show::Float => decimal(v),
            Show::Text => self.table.text(v).unwrap_or_default().to_string(),
            Show::SpellName => u32::try_from(v & 0xFFFF_FFFF)
                .ok()
                .and_then(|id| self.spells.get(&id))
                .cloned()
                .unwrap_or_default(),
        }
    }

    /// What the code in a cell means, where the definitions say.
    pub fn meaning(&self, row: usize, column: usize) -> Option<String> {
        Some(self.code(row, self.heads.get(column)?)?.0)
    }

    /// The meaning of a code, and whether it is a set of flags.
    fn code(&self, row: usize, head: &Head) -> Option<(String, bool)> {
        if head.codes.is_empty() {
            return None;
        }
        let value: i64 = self.say(row, head).parse().ok()?;
        let used = head.codes.iter().find(|u| {
            u.when.as_ref().is_none_or(|(name, value)| {
                let other = self.heads.iter().find(|h| h.name == *name);
                other.is_some_and(|h| self.say(row, h) == *value)
            })
        })?;
        let names = &used.codes.names;
        if !used.codes.flags || value == 0 {
            return Some((names.get(&value)?.clone(), used.codes.flags));
        }
        let set: Vec<String> = (0..63)
            .map(|bit| 1i64 << bit)
            .filter(|bit| value & bit != 0)
            .map(|bit| names.get(&bit).cloned().unwrap_or(format!("0x{bit:X}")))
            .collect();
        (!set.is_empty()).then(|| (set.join(", "), true))
    }

    /// A cell as the screen has it.
    pub fn shown(&self, row: usize, column: usize) -> String {
        self.heads
            .get(column)
            .map(|h| self.in_words(row, h))
            .unwrap_or_default()
    }

    /// What a cell says, with a code spelled out before its number.
    fn in_words(&self, row: usize, head: &Head) -> String {
        let said = self.say(row, head);
        match self.code(row, head) {
            Some((words, false)) if words != "None" => format!("{words} ({said})"),
            _ => said,
        }
    }

    pub fn row_id(&self, row: usize) -> Option<u32> {
        self.table.rows.get(row).map(|r| r.id)
    }

    /// What this table's columns are explained under.
    fn topic(&self) -> String {
        format!("wow.{}", self.name)
    }

    /// What a column holds, in plain words.
    pub fn about(&self, column: usize) -> Option<&str> {
        let head = self.heads.get(column)?;
        glossary::explain(&self.topic(), &head.name)
            .or_else(|| Some(head.comment.as_str()).filter(|c| !c.is_empty()))
    }

    /// The rows to show for a filter. A number finds the rows that hold
    /// exactly it, anything else the rows whose text contains it.
    pub fn matching(&self, filter: &str) -> Vec<usize> {
        let filter = filter.trim().to_lowercase();
        if filter.is_empty() {
            return (0..self.len()).collect();
        }
        let number = filter.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '.')
            && filter.parse::<f64>().is_ok();
        let heads: Vec<&Head> = self
            .heads
            .iter()
            .filter(|h| {
                let words = matches!(h.show, Show::Text | Show::SpellName);
                number || words || !h.codes.is_empty()
            })
            .collect();
        (0..self.len())
            .filter(|&row| {
                heads.iter().any(|h| {
                    if number {
                        self.say(row, h) == filter
                    } else {
                        self.in_words(row, h).to_lowercase().contains(&filter)
                    }
                })
            })
            .collect()
    }

    /// Each row's id and first text column: the names of a naming table.
    pub fn names(&self) -> HashMap<u32, String> {
        let Some(head) = self.heads.iter().find(|h| h.show == Show::Text) else {
            return HashMap::new();
        };
        self.table
            .rows
            .iter()
            .enumerate()
            .map(|(at, row)| (row.id, self.say(at, head)))
            .collect()
    }

    pub fn csv(&self) -> Result<Vec<u8>, String> {
        let mut out = String::new();
        let mut line = |cells: &mut dyn Iterator<Item = (String, bool)>| {
            for (i, (cell, words)) in cells.enumerate() {
                if i > 0 {
                    out.push(',');
                }
                push_csv(&mut out, &cell, words);
            }
            out.push_str("\r\n");
            (out.len() <= MAX_CSV)
                .then_some(())
                .ok_or("the table is too large to export as CSV")
        };
        line(&mut self.labels().map(|l| (l.to_string(), true)))?;
        for row in 0..self.len() {
            line(&mut self.heads.iter().map(|h| {
                let words = matches!(h.show, Show::Text | Show::SpellName);
                (self.say(row, h), words)
            }))?;
        }
        Ok(out.into_bytes())
    }
}

/// Text that a spreadsheet would run as a formula gets a leading quote mark.
fn push_csv(out: &mut String, cell: &str, words: bool) {
    let guard = words && cell.starts_with(['=', '+', '-', '@', '\t', '\r']);
    let quote = cell.contains(['"', ',', '\n', '\r']);
    if quote {
        out.push('"');
    }
    if guard {
        out.push('\'');
    }
    if quote {
        out.push_str(&cell.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(cell);
    }
}

/// A table on screen, and what the user has done with it.
pub struct TableView {
    pub grid: Arc<Grid>,
    pub state: RefCell<ViewState>,
}

#[derive(Default)]
pub struct ViewState {
    pub filter: String,
    /// The rows the filter leaves.
    pub rows: Vec<usize>,
    /// The row whose values are listed below the table.
    pub picked: Option<usize>,
    /// How many characters wide each column is.
    pub widths: Vec<usize>,
}

impl TableView {
    pub fn new(grid: Grid) -> Self {
        Self {
            state: RefCell::new(grid.fresh_state()),
            grid: Arc::new(grid),
        }
    }
}

impl Grid {
    /// Every row shown and none picked.
    pub fn fresh_state(&self) -> ViewState {
        ViewState {
            rows: self.matching(""),
            widths: self.widths(),
            ..ViewState::default()
        }
    }

    /// How wide each column has to be for its name, its first rows and its
    /// last, where the longest ids are.
    fn widths(&self) -> Vec<usize> {
        self.heads
            .iter()
            .map(|h| {
                (0..self.len().min(200))
                    .chain(self.len().saturating_sub(200)..self.len())
                    .map(|row| self.in_words(row, h).chars().take(40).count())
                    .chain([h.label.chars().count()])
                    .max()
                    .unwrap_or(0)
                    .clamp(4, 26.max(h.label.chars().count().min(40)))
            })
            .collect()
    }
}

#[cfg(test)]
#[path = "db_table_tests.rs"]
mod tests;

/// Real tables against wago's CSV of the same build, when both are there:
/// a folder of `name.db2` files, one of `Name.csv`, and the definitions.
#[cfg(test)]
#[test]
fn real_tables_read_as_the_community_reads_them() {
    let var = |n| std::env::var_os(n).map(std::path::PathBuf::from);
    let (Some(defs), Some(tables)) = (var("RUSTYDEMON_BDBD"), var("RUSTYDEMON_DB2")) else {
        return;
    };
    let defs = Definitions::parse(&std::fs::read(defs).unwrap()).unwrap();
    for file in std::fs::read_dir(tables).unwrap() {
        let path = file.unwrap().path();
        if path.extension().is_none_or(|e| e != "db2") {
            continue;
        }
        let started = std::time::Instant::now();
        let grid = Grid::read(&std::fs::read(&path).unwrap(), Some(&defs));
        match grid {
            Ok(g) => {
                println!(
                    "{}: {} rows, {} columns, {:?}, {:?}",
                    g.name,
                    g.len(),
                    g.heads.len(),
                    g.note,
                    started.elapsed()
                );
                std::fs::write(path.with_extension("ours.csv"), g.csv().unwrap()).unwrap();
            }
            Err(e) => println!("{}: {e}", path.display()),
        }
    }
}
