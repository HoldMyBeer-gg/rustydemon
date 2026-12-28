use super::*;

/// Writes a definitions file.
#[derive(Default)]
pub struct Writer {
    strings: Vec<u8>,
    tables: Vec<u8>,
    count: u32,
    maps: Vec<Vec<u8>>,
    codes: Vec<Vec<u8>>,
}

pub const FLAGS: u8 = 0;
pub const ENUM: u8 = 1;

pub struct Col {
    pub kind: u8,
    pub name: &'static str,
    pub refers_to: &'static str,
}

/// (flags, bits, column)
pub type Place = (u8, u8, u16);

pub const SIGNED: u8 = 1;
pub const OUTSIDE: u8 = 2;
pub const IS_ID: u8 = 4;
pub const IS_PARENT: u8 = 8;

impl Writer {
    fn text(&mut self, s: &str) -> [u8; 4] {
        if s.is_empty() {
            return (-1i32).to_le_bytes();
        }
        let at = self.strings.len() as i32;
        self.strings.extend((s.len() as u16).to_le_bytes());
        self.strings.extend(s.as_bytes());
        at.to_le_bytes()
    }

    pub fn table(
        mut self,
        hash: u32,
        name: &str,
        cols: &[Col],
        layouts: &[(&[u32], &[Place])],
    ) -> Self {
        let mut b = Vec::new();
        b.extend(hash.to_le_bytes());
        b.extend([0; 8]);
        b.extend(self.text(name));
        b.extend((cols.len() as u16).to_le_bytes());
        b.extend((layouts.len() as u16).to_le_bytes());
        for c in cols {
            b.extend([c.kind, 1]);
            b.extend(self.text(c.name));
            b.extend(self.text(c.refers_to));
            b.extend(self.text(""));
            b.extend(self.text("a note"));
        }
        for (hashes, places) in layouts {
            b.extend((hashes.len() as u32).to_le_bytes());
            hashes.iter().for_each(|h| b.extend(h.to_le_bytes()));
            // One build of 7 bytes and one range of two.
            b.extend(1u32.to_le_bytes());
            b.extend([1, 60, 1, 9, 9, 0, 0]);
            b.extend(1u32.to_le_bytes());
            b.extend([0; 14]);
            b.extend((places.len() as u32).to_le_bytes());
            for (flags, bits, column) in *places {
                b.extend([*flags, *bits]);
                b.extend(column.to_le_bytes());
                b.push(0);
                b.extend((-1i32).to_le_bytes());
            }
            b.extend((-1i32).to_le_bytes());
        }
        self.tables.extend(b"TABL");
        self.tables.extend((b.len() as u32).to_le_bytes());
        self.tables.extend(b);
        self.count += 1;
        self
    }

    /// Says that `column` of `table` holds the codes called `codes`, when
    /// the column in `when` has the value given.
    pub fn map(
        mut self,
        kind: u8,
        (table, column, index): (&str, &str, i8),
        codes: &str,
        when: Option<(&str, &str)>,
    ) -> Self {
        let (on, value) = when.unwrap_or(("", ""));
        let mut b = vec![kind];
        b.extend(self.text(table));
        b.extend(self.text(column));
        b.extend(index.to_le_bytes());
        for s in [codes, if on.is_empty() { "" } else { table }, on, value, ""] {
            b.extend(self.text(s));
        }
        self.maps.push(b);
        self
    }

    /// Names codes: value, name, note, and whether for one build only.
    pub fn codes(mut self, kind: u8, name: &str, all: &[(i64, &str, &str, bool)]) -> Self {
        let mut b = vec![kind];
        b.extend(self.text(name));
        b.extend((all.len() as u32).to_le_bytes());
        for (value, name, note, one_build) in all {
            b.extend(value.to_le_bytes());
            b.extend(self.text(name));
            b.extend(self.text(note));
            b.extend(0u32.to_le_bytes());
            b.extend(u32::from(*one_build).to_le_bytes());
            b.extend(vec![1; if *one_build { 7 } else { 0 }]);
        }
        self.codes.push(b);
        self
    }

    pub fn done(self) -> Vec<u8> {
        let mut f = b"BDBD\x01\0\0\0STRB".to_vec();
        f.extend((self.strings.len() as u32).to_le_bytes());
        f.extend(&self.strings);
        f.extend(b"TBLS");
        f.extend(self.count.to_le_bytes());
        f.extend(vec![0; self.count as usize * 12]);
        f.extend(&self.tables);
        for (tag, list) in [(b"EMAP", &self.maps), (b"EDFS", &self.codes)] {
            if !list.is_empty() {
                f.extend(tag);
                f.extend((list.len() as u32).to_le_bytes());
                list.iter().for_each(|b| f.extend(b));
            }
        }
        f
    }
}

const COLS: &[Col] = &[
    Col {
        kind: 0,
        name: "ID",
        refers_to: "",
    },
    Col {
        kind: 1,
        name: "Coefficient",
        refers_to: "",
    },
    Col {
        kind: 3,
        name: "Name_lang",
        refers_to: "",
    },
    Col {
        kind: 0,
        name: "SpellID",
        refers_to: "Spell",
    },
];

fn sample() -> Vec<u8> {
    Writer::default()
        .table(1, "Other", &COLS[..1], &[(&[5], &[(IS_ID, 32, 0)])])
        .table(
            7,
            "SpellEffect",
            COLS,
            &[
                (&[10, 11], &[(SIGNED | IS_ID, 32, 0), (0, 0, 1)]),
                (
                    &[12],
                    &[
                        (OUTSIDE | IS_ID, 32, 0),
                        (0, 0, 2),
                        (0, 0, 1),
                        (OUTSIDE | IS_PARENT | SIGNED, 32, 3),
                    ],
                ),
            ],
        )
        .done()
}

#[test]
fn a_layout_gives_its_columns_in_stored_order() {
    let defs = Definitions::parse(&sample()).unwrap();
    assert_eq!(defs.len(), 2);
    let t = defs.find(7, 12).unwrap();
    assert_eq!(t.name, "SpellEffect");
    let names: Vec<_> = t.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["ID", "Name_lang", "Coefficient", "SpellID"]);
    assert_eq!(t.columns[1].kind, Type::Text);
    assert_eq!(t.columns[2].kind, Type::Float);
    let id = &t.columns[0];
    assert!(id.is_id && id.outside && !id.is_parent && !id.signed);
    let parent = &t.columns[3];
    assert!(parent.is_parent && parent.outside && parent.signed && parent.bits == 32);
    assert_eq!(parent.refers_to, "Spell");
}

#[test]
fn every_layout_hash_of_a_version_finds_it() {
    let defs = Definitions::parse(&sample()).unwrap();
    assert_eq!(defs.find(7, 10), defs.find(7, 11));
    assert_eq!(defs.find(7, 11).unwrap().columns.len(), 2);
}

#[test]
fn an_unknown_table_or_layout_is_not_found() {
    let defs = Definitions::parse(&sample()).unwrap();
    assert!(defs.find(8, 12).is_none());
    assert!(defs.find(7, 5).is_none());
}

#[test]
fn a_file_cut_anywhere_is_refused() {
    let whole = sample();
    for end in 0..whole.len() {
        assert!(Definitions::parse(&whole[..end]).is_err(), "cut at {end}");
    }
}

#[test]
fn what_follows_the_tables_is_ignored() {
    let mut f = sample();
    f.extend(b"EMAP\xff\xff\xff\xff");
    assert_eq!(Definitions::parse(&f).unwrap().len(), 2);
}

#[test]
fn another_kind_of_file_or_version_is_refused() {
    assert!(Definitions::parse(b"WDC5 and so on, long enough to read").is_err());
    let mut f = sample();
    f[4] = 2;
    assert!(Definitions::parse(&f).is_err());
}

/// Every 32-bit word set to its largest: counts, sizes and offsets alike.
#[test]
fn huge_numbers_anywhere_neither_crash_nor_take_memory() {
    let whole = sample();
    for at in 0..whole.len() - 4 {
        for value in [u32::MAX, i32::MAX as u32, 0x0100_0000] {
            let mut f = whole.clone();
            f[at..at + 4].copy_from_slice(&value.to_le_bytes());
            let _ = Definitions::parse(&f);
        }
    }
}

#[test]
fn a_column_number_past_the_columns_is_refused() {
    let f = Writer::default()
        .table(1, "T", &COLS[..1], &[(&[5], &[(0, 32, 9)])])
        .done();
    assert!(Definitions::parse(&f).is_err());
}

/// One long string that every column names would take far more memory than
/// the file that says so.
#[test]
fn a_string_named_over_and_over_is_refused() {
    let long: &'static str = Box::leak("x".repeat(500).into_boxed_str());
    let cols: Vec<_> = (0..5000)
        .map(|_| Col {
            kind: 0,
            name: long,
            refers_to: "",
        })
        .collect();
    let mut w = Writer::default();
    let at = w.text(long);
    let mut f = w.table(1, "T", &cols, &[]).done();
    // Point every name at the first copy and drop the others.
    let name = |i: usize| i * 18;
    let tabl = f.windows(4).rposition(|w| w == b"TABL").unwrap() + 8 + 20;
    for i in 0..cols.len() {
        f[tabl + name(i) + 2..][..4].copy_from_slice(&at);
    }
    let strings = u32::from_le_bytes(f[12..16].try_into().unwrap()) as usize;
    let keep = 502;
    // The table's own name and the notes sit past what is kept.
    f[tabl - 8..tabl - 4].copy_from_slice(&[0xFF; 4]);
    for i in 0..cols.len() {
        f[tabl + name(i) + 14..][..4].copy_from_slice(&[0xFF; 4]);
    }
    f.drain(16 + keep..16 + strings);
    f[12..16].copy_from_slice(&(keep as u32).to_le_bytes());
    let e = Definitions::parse(&f).err();
    assert!(e.is_some(), "{} bytes of file", f.len());
}

#[test]
fn a_long_note_is_cut_and_not_refused() {
    let long: &'static str = Box::leak("y".repeat(3000).into_boxed_str());
    let f = Writer::default()
        .table(1, "T", &COLS[..1], &[(&[5], &[(0, 32, 0)])])
        .codes(ENUM, "Kinds", &[(1, "ONE", long, false)])
        .map(ENUM, ("T", "ID", -1), "Kinds", None)
        .done();
    let t = Definitions::parse(&f).unwrap().find(1, 5).unwrap();
    let says = &t.columns[0].codes[0].codes.names[&1];
    assert!(says.starts_with("One (yyy") && says.len() < 600, "{says}");
}
