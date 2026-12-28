use super::super::db2::tests::{file, record, text_ref, Section, HAS_ID_LIST};
use super::super::db_defs::tests::{Col, Writer, ENUM, FLAGS, IS_ID, IS_PARENT, OUTSIDE, SIGNED};
use super::*;

const TABLE: u32 = 0x1111_1111;
const LAYOUT: u32 = 0xABCD_0123;

/// Names for the six columns the `db2` tests' tables have.
fn defs() -> Definitions {
    Definitions::parse(&named_columns().done()).unwrap()
}

fn named_columns() -> Writer {
    let col = |kind, name, refers_to| Col {
        kind,
        name,
        refers_to,
    };
    let cols = [
        col(0, "ID", ""),
        col(1, "Coefficient", ""),
        col(0, "Tiny", ""),
        col(0, "Looks", ""),
        col(0, "Mask", ""),
        col(0, "Common", ""),
        col(0, "Bonus", ""),
        col(0, "SpellID", "Spell"),
    ];
    Writer::default().table(
        TABLE,
        "SpellEffect",
        &cols,
        &[(
            &[LAYOUT],
            &[
                (OUTSIDE | IS_ID, 32, 0),
                (0, 0, 1),
                (SIGNED, 8, 2),
                (0, 32, 3),
                (0, 32, 4),
                (0, 32, 5),
                (SIGNED, 32, 6),
                (OUTSIDE | IS_PARENT, 32, 7),
            ],
        )],
    )
}

fn table() -> Vec<u8> {
    file(
        HAS_ID_LIST,
        &[Section {
            key: 0,
            records: vec![
                record(0.429f32.to_bits(), 255, 1, 0, -3),
                record(1.0f32.to_bits(), 1, 2, 1, 5),
            ],
            ids: vec![10, 20],
            copies: vec![],
            parents: vec![(1866, 0), (635, 1)],
            strings: vec![],
        }],
    )
}

fn spells() -> Names {
    Arc::new(HashMap::from([
        (1866, "Holy Strike".to_string()),
        (635, "Holy Light".to_string()),
    ]))
}

fn grid() -> Grid {
    let mut g = Grid::read(&table(), Some(&defs())).unwrap();
    g.name_spells(spells());
    g
}

fn cell(g: &Grid, row: usize, label: &str) -> String {
    let at = g.labels().position(|l| l == label).expect(label);
    g.cell(row, at)
}

#[test]
fn the_spell_comes_first_and_arrays_have_one_column_each() {
    let g = grid();
    assert_eq!(g.name, "SpellEffect");
    assert_eq!(g.note, None);
    let labels: Vec<_> = g.labels().collect();
    assert_eq!(
        labels,
        [
            "Spell name",
            "SpellID",
            "ID",
            "Coefficient",
            "Tiny",
            "Looks",
            "Mask_0",
            "Mask_1",
            "Common",
            "Bonus",
        ]
    );
}

#[test]
fn values_read_as_their_type_says() {
    let g = grid();
    assert_eq!(g.len(), 2);
    assert_eq!(cell(&g, 0, "ID"), "10");
    assert_eq!(cell(&g, 0, "Coefficient"), "0.429");
    assert_eq!(cell(&g, 1, "Coefficient"), "1");
    // Eight signed bits kept in a wider unsigned field.
    assert_eq!(cell(&g, 0, "Tiny"), "-1");
    assert_eq!(cell(&g, 0, "Bonus"), "-3");
    assert_eq!(cell(&g, 1, "Mask_1"), "4");
    assert_eq!(cell(&g, 0, "SpellID"), "1866");
    assert_eq!(cell(&g, 0, "Spell name"), "Holy Strike");
}

#[test]
fn without_definitions_the_numbers_still_show() {
    let g = Grid::read(&table(), None).unwrap();
    assert!(g.note.is_some());
    assert_eq!(cell(&g, 0, "ID"), "10");
    assert_eq!(cell(&g, 0, "Column 1"), "255");
    assert_eq!(cell(&g, 0, "Parent"), "1866");
}

#[test]
fn definitions_with_another_number_of_columns_are_not_believed() {
    let cols = [Col {
        kind: 0,
        name: "ID",
        refers_to: "",
    }];
    let bytes = Writer::default()
        .table(TABLE, "Wrong", &cols, &[(&[LAYOUT], &[(0, 32, 0)])])
        .done();
    let g = Grid::read(&table(), Some(&Definitions::parse(&bytes).unwrap())).unwrap();
    assert!(g.note.is_some());
    assert!(g.labels().any(|l| l == "Column 5"));
}

#[test]
fn a_number_finds_the_rows_that_hold_it_and_words_the_rows_that_say_it() {
    let g = grid();
    assert_eq!(g.matching(""), [0, 1]);
    assert_eq!(g.matching(" holy  "), [0, 1]);
    assert_eq!(g.matching("STRIKE"), [0]);
    assert_eq!(g.matching("635"), [1]);
    assert_eq!(g.matching("-3"), [0]);
    assert_eq!(g.matching("0.429"), [0]);
    // Part of a number is not that number.
    assert!(g.matching("86").is_empty());
    assert!(g.matching("nothing").is_empty());
}

#[test]
fn asking_past_the_end_gives_nothing() {
    let g = grid();
    assert_eq!(g.cell(99, 0), "");
    assert_eq!(g.cell(0, 99), "");
}

fn named(words: &str) -> (Vec<u8>, Definitions) {
    let mut sections = [Section {
        key: 0,
        records: vec![record(0, 0, 0, 0, 0)],
        ids: vec![5],
        copies: vec![],
        parents: vec![],
        strings: [b"\0", words.as_bytes(), b"\0"].concat(),
    }];
    let at = text_ref(&sections, 0, 1);
    sections[0].records[0] = record(at, 0, 0, 0, 0);
    let cols = [
        Col {
            kind: 0,
            name: "ID",
            refers_to: "",
        },
        Col {
            kind: 3,
            name: "Name_lang",
            refers_to: "",
        },
        Col {
            kind: 0,
            name: "Other",
            refers_to: "",
        },
    ];
    let mut places = vec![(OUTSIDE | IS_ID, 32, 0), (0, 0, 1)];
    places.extend([(0, 32, 2); 5]);
    let bytes = Writer::default()
        .table(TABLE, "SpellName", &cols, &[(&[LAYOUT], &places)])
        .done();
    (
        file(HAS_ID_LIST, &sections),
        Definitions::parse(&bytes).unwrap(),
    )
}

#[test]
fn text_reads_as_text_and_gives_the_spell_names() {
    let (data, defs) = named("Seal of Fury");
    let g = Grid::read(&data, Some(&defs)).unwrap();
    assert_eq!(cell(&g, 0, "Name_lang"), "Seal of Fury");
    assert_eq!(g.names().get(&5).unwrap(), "Seal of Fury");
}

#[test]
fn csv_quotes_what_needs_it() {
    let (data, defs) = named("Say \"hi\", crab");
    let csv = String::from_utf8(Grid::read(&data, Some(&defs)).unwrap().csv().unwrap()).unwrap();
    assert!(csv.starts_with("ID,Name_lang,Other"), "{csv}");
    assert!(csv.contains("5,\"Say \"\"hi\"\", crab\","), "{csv}");
}

/// A spreadsheet runs a cell that starts like a formula.
#[test]
fn csv_text_from_the_file_is_never_a_formula() {
    for bad in ["=cmd|' /C calc'!A0", "+1", "-1+1", "@SUM(A1)", "\t=1"] {
        let (data, defs) = named(bad);
        let csv =
            String::from_utf8(Grid::read(&data, Some(&defs)).unwrap().csv().unwrap()).unwrap();
        let cell = csv.lines().nth(1).unwrap().strip_prefix("5,").unwrap();
        assert!(cell.trim_start_matches('"').starts_with('\''), "{csv}");
    }
    // Negative numbers stay numbers.
    assert!(String::from_utf8(grid().csv().unwrap())
        .unwrap()
        .contains(",-3\r\n"));
}

#[test]
fn a_damaged_table_is_an_error_wherever_it_is_cut_or_changed() {
    let (whole, defs) = (table(), defs());
    for end in 0..whole.len() {
        let _ = Grid::read(&whole[..end], Some(&defs));
    }
    assert!(Grid::read(&whole[..100], Some(&defs)).is_err());
    for at in 0..whole.len() - 4 {
        for value in [u32::MAX, 0x0100_0000, 0] {
            let mut f = whole.clone();
            f[at..at + 4].copy_from_slice(&value.to_le_bytes());
            if let Ok(g) = Grid::read(&f, Some(&defs)) {
                g.matching("1");
                let _ = g.csv();
            }
        }
    }
}

/// Ids grow down the table, so its first rows alone say too little.
#[test]
fn a_column_is_wide_enough_for_the_last_rows() {
    let rows = 1000;
    let data = file(
        HAS_ID_LIST,
        &[Section {
            key: 0,
            records: (0..rows).map(|_| record(1, 1, 0, 0, 0)).collect(),
            ids: (0..rows)
                .map(|i| if i < 900 { i } else { 1_000_000 + i })
                .collect(),
            copies: vec![],
            parents: vec![],
            strings: vec![],
        }],
    );
    let g = Grid::read(&data, None).unwrap();
    assert_eq!(g.fresh_state().widths[0], 7);
}

fn meaning(g: &Grid, row: usize, label: &str) -> Option<String> {
    let at = g.labels().position(|l| l == label).expect(label);
    g.meaning(row, at)
}

#[test]
fn a_code_reads_as_what_it_means() {
    let bytes = named_columns()
        .map(ENUM, ("SpellEffect", "Common", -1), "Kinds", None)
        .map(ENUM, ("Other", "Bonus", -1), "Kinds", None)
        .map(FLAGS, ("SpellEffect", "Mask", 1), "Bits", None)
        .map(
            ENUM,
            ("SpellEffect", "Tiny", -1),
            "Kinds",
            Some(("Common", "99")),
        )
        .codes(
            ENUM,
            "Kinds",
            &[
                (7, "NORMALIZED_WEAPON_DMG", "", false),
                (7, "Wrong build", "", true),
                (99, "Mixed Case", "a note", false),
                (1, "ONE", "", false),
                (-1, "MINUS", "", false),
            ],
        )
        .codes(
            FLAGS,
            "Bits",
            &[(2, "SECOND", "", false), (4, "", "", false)],
        )
        .done();
    let g = Grid::read(&table(), Some(&Definitions::parse(&bytes).unwrap())).unwrap();
    // Row 20 is the test table's one row with 99 in this column.
    let says = |row, label| meaning(&g, row, label);
    assert_eq!(says(0, "Common").as_deref(), Some("Normalized weapon dmg"));
    assert_eq!(says(1, "Common").as_deref(), Some("Mixed Case (a note)"));
    // Mapped for another table, for the other half of the array, and only
    // where another column says so.
    assert_eq!(says(0, "Bonus"), None);
    assert_eq!(says(0, "Mask_0"), None);
    assert_eq!(says(0, "Mask_1").as_deref(), Some("Second"));
    // A flag with no name is still said to be there.
    assert_eq!(says(1, "Mask_1").as_deref(), Some("0x4"));
    assert_eq!(says(0, "Tiny"), None);
    assert_eq!(says(1, "Tiny").as_deref(), Some("One"));
    assert_eq!(g.meaning(99, 0), None);
    assert_eq!(g.meaning(0, 99), None);
}

/// The names are a bonus: a table still reads when they are damaged.
#[test]
fn damaged_meanings_leave_the_columns_named() {
    let whole = named_columns()
        .map(ENUM, ("SpellEffect", "Common", -1), "Kinds", None)
        .codes(ENUM, "Kinds", &[(7, "SEVEN", "", false)])
        .done();
    let start = whole.windows(4).position(|w| w == b"EMAP").unwrap();
    for end in start..whole.len() {
        let d = Definitions::parse(&whole[..end]).unwrap();
        let g = Grid::read(&table(), Some(&d)).unwrap();
        assert_eq!(meaning(&g, 0, "Common"), None);
        for value in [u32::MAX, 0x0100_0000] {
            let mut f = whole.clone();
            f.resize(whole.len() + 4, 0);
            f[end..end + 4].copy_from_slice(&value.to_le_bytes());
            if let Ok(d) = Definitions::parse(&f) {
                let g = Grid::read(&table(), Some(&d)).unwrap();
                let _ = meaning(&g, 0, "Common");
            }
        }
    }
}

#[test]
fn a_known_column_says_what_it_is() {
    let g = grid();
    let at = |l: &str| g.labels().position(|x| x == l).unwrap();
    assert!(g.about(at("SpellID")).is_some());
    // Not one of ours: the community's own note on it.
    assert_eq!(g.about(at("Looks")), Some("a note"));
    assert_eq!(g.about(99), None);
}

/// The amounts are what people come for, so they sit beside the name.
#[test]
fn the_damage_comes_before_the_rest() {
    let col = |kind, name| Col {
        kind,
        name,
        refers_to: "",
    };
    let cols = [
        col(0, "ID"),
        col(0, "EffectAttributes"),
        col(0, "EffectIndex"),
        col(1, "EffectBonusCoefficient"),
        col(0, "Mask"),
        col(1, "EffectBasePointsF"),
        col(0, "Effect"),
    ];
    let places: Vec<_> = (0..7)
        .map(|i| {
            if i == 0 {
                (OUTSIDE | IS_ID, 32, 0)
            } else {
                (0, 32, i)
            }
        })
        .collect();
    let bytes = Writer::default()
        .table(TABLE, "SpellEffect", &cols, &[(&[LAYOUT], &places)])
        .done();
    let g = Grid::read(&table(), Some(&Definitions::parse(&bytes).unwrap())).unwrap();
    let labels: Vec<_> = g.labels().collect();
    assert_eq!(
        labels[..4],
        [
            "ID",
            "Effect",
            "EffectBasePointsF",
            "EffectBonusCoefficient"
        ]
    );
}

/// One long name must not push the numbers off the screen.
#[test]
fn a_long_text_does_not_make_its_column_wide() {
    let (data, defs) = named("A spell with a very long name that goes on and on");
    let g = Grid::read(&data, Some(&defs)).unwrap();
    assert_eq!(g.fresh_state().widths[1], 26);
}

/// The table reads without pointing at anything, and by either name.
#[test]
fn a_code_is_shown_in_words_with_its_number() {
    let bytes = named_columns()
        .map(ENUM, ("SpellEffect", "Common", -1), "Kinds", None)
        .map(FLAGS, ("SpellEffect", "Mask", 1), "Bits", None)
        .codes(
            ENUM,
            "Kinds",
            &[(7, "WEAPON_DAMAGE", "", false), (99, "None", "", false)],
        )
        .codes(FLAGS, "Bits", &[(2, "SECOND", "", false)])
        .done();
    let g = Grid::read(&table(), Some(&Definitions::parse(&bytes).unwrap())).unwrap();
    let at = |l: &str| g.labels().position(|x| x == l).unwrap();
    assert_eq!(g.shown(0, at("Common")), "Weapon damage (7)");
    // Nothing gained by spelling out that there is nothing.
    assert_eq!(g.shown(1, at("Common")), "99");
    // Flags can be many: those stay a number to point at.
    assert_eq!(g.shown(0, at("Mask_1")), "2");
    assert_eq!(g.shown(0, at("Coefficient")), "0.429");
    assert_eq!(g.shown(0, 99), "");
    assert_eq!(g.matching("weapon"), [0]);
    assert_eq!(g.matching("7"), [0]);
    assert_eq!(g.row_id(1), Some(20));
    assert_eq!(g.row_id(9), None);
    // An export keeps the number a program can use.
    let csv = String::from_utf8(g.csv().unwrap()).unwrap();
    assert!(!csv.contains("Weapon damage"), "{csv}");
}
