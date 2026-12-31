//! The header file of a cooked package: its names, imports and exports.
//!
//! A cooked asset is split in two.  The `.uasset` file is the header read
//! here; the `.uexp` file beside it holds the data of the objects the
//! header lists.  Cooked packages carry no version numbers, so this reads
//! the one layout Unreal Engine 4.26 writes.
//!
//! ```text
//! u32   tag, 0x9E2A83C1
//! i32   layout, -7
//! i32   unused
//! i32   engine version, 0 in a cooked package
//! i32   licensee version, 0 in a cooked package
//! i32   count of custom versions, 20 bytes each
//! i32   size of this header file
//! str   folder name
//! u32   flags
//! i32   count of names, i32 offset of the first
//! i32   count and i32 offset of text to gather, unused
//! i32   count of exports, i32 offset of the first
//! i32   count of imports, i32 offset of the first
//! ```
//!
//! A name is a string and four bytes of hashes.  Everything else refers
//! to a name by two numbers: its place in the list, and a number that,
//! when not zero, adds `_` and one less than itself to the name.
//!
//! An import is 28 bytes: the name of its class's package, the name of
//! its class, the object it sits in, and its own name.  An export is 104
//! bytes, of which this reads the class, the object it sits in, its name,
//! its size and its offset.  Objects are numbered from 1 for exports and
//! from -1 downward for imports; 0 is none.
//!
//! An export's offset counts from the start of the header file, as if the
//! `.uexp` file followed it directly.

use crate::{bytes::Bytes, PakError};

/// The four bytes every package starts with, as a little-endian number.
pub const TAG: u32 = 0x9E2A_83C1;

const LAYOUT: i32 = -7;
const CUSTOM_VERSION: usize = 20;
const NAME_AT_LEAST: usize = 8;
const IMPORT: usize = 28;
const EXPORT: usize = 104;

/// The most objects followed outward to find what one sits in.
pub const MAX_OUTERS: usize = 32;

/// An object the package uses from another package.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub class_package: String,
    pub class: String,
    /// The object this one sits in, numbered as the module docs say.
    pub outer: i32,
    pub name: String,
}

/// An object the package holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export {
    /// The object's class, numbered as the module docs say.
    pub class: i32,
    pub outer: i32,
    pub name: String,
    pub size: u64,
    pub offset: u64,
}

/// A package's header.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Package {
    pub header_size: u64,
    pub names: Vec<String>,
    pub imports: Vec<Import>,
    pub exports: Vec<Export>,
}

impl Package {
    /// Read the header file of a cooked package.
    pub fn parse(data: &[u8]) -> Result<Package, PakError> {
        let mut r = Bytes::new(data);
        if r.u32()? != TAG {
            return Err(PakError::Malformed("not a package".into()));
        }
        let layout = r.i32()?;
        if layout != LAYOUT {
            return Err(PakError::Unsupported(format!("package layout {layout}")));
        }
        r.i32()?;
        if r.i32()? != 0 || r.i32()? != 0 {
            return Err(PakError::Unsupported(
                "packages that carry a version".into(),
            ));
        }
        let custom = r.count(CUSTOM_VERSION)?;
        r.take(custom.checked_mul(CUSTOM_VERSION).ok_or_else(overflow)?)?;
        let header_size = place(r.i32()?)?;
        if header_size > data.len() {
            return Err(PakError::Malformed(
                "a package's header is cut short".into(),
            ));
        }
        r.string()?;
        r.u32()?;
        let (name_count, name_offset) = (r.i32()?, r.i32()?);
        r.take(8)?;
        let (export_count, export_offset) = (r.i32()?, r.i32()?);
        let (import_count, import_offset) = (r.i32()?, r.i32()?);

        let (count, mut r) = table(data, name_count, name_offset, NAME_AT_LEAST)?;
        let mut names = Vec::with_capacity(count);
        for _ in 0..count {
            names.push(r.string()?);
            r.take(4)?;
        }

        let (count, mut r) = table(data, import_count, import_offset, IMPORT)?;
        let mut imports = Vec::with_capacity(count);
        for _ in 0..count {
            imports.push(Import {
                class_package: name(&names, &mut r)?,
                class: name(&names, &mut r)?,
                outer: r.i32()?,
                name: name(&names, &mut r)?,
            });
        }

        let (count, mut r) = table(data, export_count, export_offset, EXPORT)?;
        let mut exports = Vec::with_capacity(count);
        for _ in 0..count {
            let class = r.i32()?;
            r.take(8)?;
            let outer = r.i32()?;
            let name = name(&names, &mut r)?;
            r.u32()?;
            let (size, offset) = (signed(r.u64()?)?, signed(r.u64()?)?);
            r.take(60)?;
            exports.push(Export {
                class,
                outer,
                name,
                size,
                offset,
            });
        }

        Ok(Package {
            header_size: u64::try_from(header_size).map_err(|_| overflow())?,
            names,
            imports,
            exports,
        })
    }

    /// The name of an export's class, when the package names it.
    pub fn class_of(&self, export: &Export) -> Option<&str> {
        let class = export.class;
        if class < 0 {
            let at = usize::try_from(class.checked_neg()?.checked_sub(1)?).ok()?;
            self.imports.get(at).map(|i| i.name.as_str())
        } else {
            let at = usize::try_from(class.checked_sub(1)?).ok()?;
            self.exports.get(at).map(|e| e.name.as_str())
        }
    }

    /// The package an imported object is in, such as
    /// `/Game/Art/Hero/T_Hero_D`: the outermost of what it sits in.
    /// `None` for an object of this package, or one that is not there.
    pub fn package_of(&self, object: i32) -> Option<&str> {
        let mut at = object;
        // What an object sits in is a short chain; one that loops ends.
        for _ in 0..MAX_OUTERS {
            let place = usize::try_from(at.checked_neg()?.checked_sub(1)?).ok()?;
            let import = self.imports.get(place)?;
            if import.outer == 0 {
                return (import.class == "Package").then_some(import.name.as_str());
            }
            at = import.outer;
        }
        None
    }

    /// An export's bytes, out of the `.uexp` file that goes with the header.
    pub fn data<'a>(&self, export: &Export, uexp: &'a [u8]) -> Result<&'a [u8], PakError> {
        let outside = || PakError::Malformed(format!("{} lies outside its file", export.name));
        let start = export
            .offset
            .checked_sub(self.header_size)
            .ok_or_else(outside)?;
        let end = start.checked_add(export.size).ok_or_else(outside)?;
        let start = usize::try_from(start).map_err(|_| outside())?;
        let end = usize::try_from(end).map_err(|_| outside())?;
        uexp.get(start..end).ok_or_else(outside)
    }
}

fn overflow() -> PakError {
    PakError::Malformed("a package's sizes overflow".into())
}

/// A count or offset, which the file keeps signed.
fn place(n: i32) -> Result<usize, PakError> {
    usize::try_from(n).map_err(|_| PakError::Malformed(format!("{n} is no count or offset")))
}

/// A size or offset the file keeps as a signed 64-bit number.
fn signed(n: u64) -> Result<u64, PakError> {
    match i64::try_from(n) {
        Ok(_) => Ok(n),
        Err(_) => Err(PakError::Malformed("a size or offset is below zero".into())),
    }
}

/// The bytes of a table of `count` things of at least `each` bytes that
/// starts at `offset`, once the count is known to fit in them.
fn table(
    data: &[u8],
    count: i32,
    offset: i32,
    each: usize,
) -> Result<(usize, Bytes<'_>), PakError> {
    let (count, offset) = (place(count)?, place(offset)?);
    let rest = data
        .get(offset..)
        .ok_or_else(|| PakError::Malformed("a table starts past the end of its file".into()))?;
    match count.checked_mul(each) {
        Some(bytes) if bytes <= rest.len() => Ok((count, Bytes::new(rest))),
        _ => Err(PakError::Malformed(format!(
            "a count of {count} is more than the data left"
        ))),
    }
}

/// The file a package is kept in, for a project whose folder is
/// `project`: `/Game/Art/T_D` is `<project>/Content/Art/T_D.uasset` and
/// `/Engine/X` is `Engine/Content/X.uasset`.  `None` for a package of
/// code, or a path with a part that names no file.
pub fn file_of(project: &str, package: &str) -> Option<String> {
    let whole = |part: &str| {
        !part.is_empty() && part != "." && part != ".." && !part.contains(['\\', ':', '\0'])
    };
    let mut parts = package.strip_prefix('/')?.split('/');
    let root = match parts.next()? {
        "Game" if whole(project) && !project.contains('/') => project,
        "Engine" => "Engine",
        _ => return None,
    };
    let mut out = format!("{root}/Content");
    let mut any = false;
    for part in parts {
        if !whole(part) {
            return None;
        }
        out.push('/');
        out.push_str(part);
        any = true;
    }
    any.then(|| out + ".uasset")
}

/// A name, read as its place in the list and its number.
pub(crate) fn name(names: &[String], r: &mut Bytes) -> Result<String, PakError> {
    let (at, number) = (r.i32()?, r.i32()?);
    let base = usize::try_from(at)
        .ok()
        .and_then(|at| names.get(at))
        .ok_or_else(|| PakError::Malformed(format!("name {at} is not in the list")))?;
    match number.checked_sub(1) {
        None | Some(..-1) => Err(PakError::Malformed(format!("{number} is no name number"))),
        Some(-1) => Ok(base.clone()),
        Some(n) => Ok(format!("{base}_{n}")),
    }
}

/// Builds packages for tests.
#[cfg(any(test, feature = "fixture"))]
#[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
pub mod fixture {
    use super::{LAYOUT, TAG};
    use crate::index::fixture::string;

    /// An import, as places in the name list: class package, class, the
    /// object it sits in, name.
    pub type ImportSpec = (i32, i32, i32, i32);
    /// An export: class, name's place and number, size, offset.
    pub type ExportSpec = (i32, (i32, i32), i64, i64);

    /// Where the counts and offsets sit in a header [`package`] makes.
    pub const HEADER_SIZE_AT: usize = 24;
    pub const NAME_COUNT_AT: usize = 41;
    pub const NAME_OFFSET_AT: usize = 45;
    pub const EXPORT_COUNT_AT: usize = 57;
    pub const EXPORT_OFFSET_AT: usize = 61;
    pub const IMPORT_COUNT_AT: usize = 65;
    pub const IMPORT_OFFSET_AT: usize = 69;
    /// Where the names start.
    pub const NAMES_AT: usize = 80;

    /// The header file of a package holding these.
    pub fn package(names: &[&str], imports: &[ImportSpec], exports: &[ExportSpec]) -> Vec<u8> {
        let mut name_bytes = Vec::new();
        for name in names {
            name_bytes.extend(string(name));
            name_bytes.extend([0xAA; 4]);
        }
        let mut import_bytes = Vec::new();
        for (package, class, outer, name) in imports {
            for n in [*package, 0, *class, 0, *outer, *name, 0] {
                import_bytes.extend(n.to_le_bytes());
            }
        }
        let mut export_bytes = Vec::new();
        for (class, (name, number), size, offset) in exports {
            for n in [*class, 0, 0, 0, *name, *number, 0] {
                export_bytes.extend(n.to_le_bytes());
            }
            export_bytes.extend(size.to_le_bytes());
            export_bytes.extend(offset.to_le_bytes());
            export_bytes.extend([0x55; 60]);
        }
        let imports_at = NAMES_AT + name_bytes.len();
        let exports_at = imports_at + import_bytes.len();
        let size = exports_at + export_bytes.len();

        let mut out = Vec::new();
        out.extend(TAG.to_le_bytes());
        for n in [LAYOUT, 864, 0, 0, 0, size as i32] {
            out.extend(n.to_le_bytes());
        }
        out.extend(string("None"));
        out.extend(0x8000_0000u32.to_le_bytes());
        for n in [
            names.len(),
            NAMES_AT,
            0,
            0,
            exports.len(),
            exports_at,
            imports.len(),
            imports_at,
            0,
        ] {
            out.extend((n as i32).to_le_bytes());
        }
        out.extend([0x77; 3]);
        assert_eq!(out.len(), NAMES_AT);
        out.extend(name_bytes);
        out.extend(import_bytes);
        out.extend(export_bytes);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::*;
    use super::*;

    const NAMES: &[&str] = &[
        "/Script/CoreUObject",
        "/Script/Engine",
        "Class",
        "Package",
        "Texture2D",
        "T_Crow_D",
    ];

    /// A texture package like a real one: one export of an imported class.
    fn texture() -> Vec<u8> {
        let size =
            package(NAMES, &[(0, 2, -2, 4), (0, 3, 0, 1)], &[(-1, (5, 0), 0, 0)]).len() as i64;
        package(
            NAMES,
            &[(0, 2, -2, 4), (0, 3, 0, 1)],
            &[(-1, (5, 0), 40, size)],
        )
    }

    fn put(bytes: &mut [u8], at: usize, value: i32) {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn reads_names_imports_and_exports() {
        let bytes = texture();
        let p = Package::parse(&bytes).unwrap();
        assert_eq!(p.header_size, bytes.len() as u64);
        assert_eq!(p.names, NAMES);
        assert_eq!(
            p.imports,
            [
                Import {
                    class_package: "/Script/CoreUObject".into(),
                    class: "Class".into(),
                    outer: -2,
                    name: "Texture2D".into()
                },
                Import {
                    class_package: "/Script/CoreUObject".into(),
                    class: "Package".into(),
                    outer: 0,
                    name: "/Script/Engine".into()
                },
            ]
        );
        assert_eq!(
            p.exports,
            [Export {
                class: -1,
                outer: 0,
                name: "T_Crow_D".into(),
                size: 40,
                offset: bytes.len() as u64
            }]
        );
    }

    #[test]
    fn the_fixture_puts_things_where_it_says() {
        let bytes = texture();
        let at = |i: usize| i32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        assert_eq!(at(HEADER_SIZE_AT), bytes.len() as i32);
        assert_eq!(at(NAME_COUNT_AT), 6);
        assert_eq!(at(NAME_OFFSET_AT), NAMES_AT as i32);
        assert_eq!(at(EXPORT_COUNT_AT), 1);
        assert_eq!(at(IMPORT_COUNT_AT), 2);
        assert_eq!(at(IMPORT_OFFSET_AT) + 56, at(EXPORT_OFFSET_AT));
    }

    #[test]
    fn a_numbered_name_gets_its_number() {
        let bytes = package(&["Bone"], &[], &[(0, (0, 1), 0, 200), (0, (0, 12), 0, 200)]);
        let p = Package::parse(&bytes).unwrap();
        assert_eq!(p.exports[0].name, "Bone_0");
        assert_eq!(p.exports[1].name, "Bone_11");
    }

    #[test]
    fn names_the_package_an_import_is_in() {
        let bytes = package(
            &[
                "/Script/Engine",
                "Texture2D",
                "T_D",
                "/Game/Art/T_D",
                "Package",
                "Inner",
            ],
            &[
                // A texture in a package, and something inside the texture.
                (0, 1, -2, 2),
                (0, 4, 0, 3),
                (0, 1, -1, 5),
                // Two that sit in each other, and one in nothing there.
                (0, 1, -5, 2),
                (0, 1, -4, 2),
                (0, 1, -99, 2),
                (0, 1, 3, 2),
            ],
            &[(0, (0, 0), 0, 200)],
        );
        let p = Package::parse(&bytes).unwrap();
        assert_eq!(p.package_of(-1), Some("/Game/Art/T_D"));
        assert_eq!(p.package_of(-3), Some("/Game/Art/T_D"));
        // A package is in itself.
        assert_eq!(p.package_of(-2), Some("/Game/Art/T_D"));
        for object in [0, 1, -4, -5, -6, -7, -8, i32::MIN, i32::MAX] {
            assert_eq!(p.package_of(object), None, "{object}");
        }
    }

    #[test]
    fn names_the_file_of_a_package() {
        assert_eq!(
            file_of("UE_game", "/Game/Art/Hero/T_Hero_D").as_deref(),
            Some("UE_game/Content/Art/Hero/T_Hero_D.uasset")
        );
        assert_eq!(
            file_of("UE_game", "/Engine/EngineResources/DefaultTexture").as_deref(),
            Some("Engine/Content/EngineResources/DefaultTexture.uasset")
        );
        for bad in [
            "",
            "/",
            "/Game",
            "/Game/",
            "Game/Art/T",
            "/Script/Engine",
            "/Game/../../etc/passwd",
            "/Game/Art/./T",
            "/Game/Art//T",
            "/Game/Art/T/",
            "/Game/C:/T",
            "/Game/Art\\T",
            "/Game/Art/T\0",
        ] {
            assert_eq!(file_of("UE_game", bad), None, "{bad:?}");
        }
        for project in ["", "..", "a/b", "a\\b", "C:"] {
            assert_eq!(file_of(project, "/Game/T"), None, "{project:?}");
        }
    }

    #[test]
    fn names_the_class_of_an_export() {
        let bytes = package(
            &["A", "B", "Thing", "Kind"],
            &[(0, 1, 0, 3)],
            &[
                (-1, (2, 0), 0, 400),
                (1, (2, 1), 0, 400),
                (0, (2, 2), 0, 400),
            ],
        );
        let p = Package::parse(&bytes).unwrap();
        assert_eq!(p.class_of(&p.exports[0]), Some("Kind"));
        assert_eq!(p.class_of(&p.exports[1]), Some("Thing"));
        assert_eq!(p.class_of(&p.exports[2]), None);
        for class in [-2, 4, i32::MIN, i32::MAX] {
            let export = Export {
                class,
                ..p.exports[0].clone()
            };
            assert_eq!(p.class_of(&export), None, "{class}");
        }
    }

    #[test]
    fn gives_an_exports_bytes_from_the_second_file() {
        let bytes = texture();
        let p = Package::parse(&bytes).unwrap();
        let mut uexp = vec![7u8; 40];
        uexp.extend(TAG.to_le_bytes());
        assert_eq!(p.data(&p.exports[0], &uexp).unwrap(), &[7u8; 40][..]);

        let first = p.exports[0].clone();
        let later = Export {
            offset: first.offset + 30,
            size: 10,
            ..first.clone()
        };
        assert_eq!(p.data(&later, &uexp).unwrap().len(), 10);
        for export in [
            Export {
                size: 45,
                ..first.clone()
            },
            Export {
                offset: first.offset - 1,
                ..first.clone()
            },
            Export {
                offset: first.offset + 44,
                size: 1,
                ..first.clone()
            },
            Export {
                offset: u64::MAX,
                size: 2,
                ..first.clone()
            },
            Export {
                size: u64::MAX,
                ..first.clone()
            },
            Export {
                offset: 0,
                ..first.clone()
            },
        ] {
            assert!(p.data(&export, &uexp).is_err(), "{export:?}");
        }
        assert!(p.data(&first, &[]).is_err());
    }

    #[test]
    fn an_empty_or_cut_short_file_is_refused() {
        let bytes = texture();
        assert!(Package::parse(&[]).is_err());
        for len in 0..bytes.len() {
            assert!(
                Package::parse(&bytes[..len]).is_err(),
                "{len} bytes were read"
            );
        }
    }

    #[test]
    fn another_kind_of_file_is_refused() {
        let mut bytes = texture();
        bytes[0] ^= 1;
        assert!(matches!(
            Package::parse(&bytes),
            Err(PakError::Malformed(_))
        ));
        assert!(
            Package::parse(b"\x89PNG\r\n\x1a\n and then some more bytes to fill it out").is_err()
        );
    }

    #[test]
    fn a_layout_this_does_not_read_is_named() {
        for (at, value) in [(4, -6), (4, -8), (4, 7), (12, 522), (16, 1)] {
            let mut bytes = texture();
            put(&mut bytes, at, value);
            assert!(
                matches!(Package::parse(&bytes), Err(PakError::Unsupported(_))),
                "{value} at {at}"
            );
        }
    }

    #[test]
    fn counts_and_offsets_that_do_not_fit_are_refused() {
        let len = texture().len() as i32;
        let places = [
            NAME_COUNT_AT,
            NAME_OFFSET_AT,
            EXPORT_COUNT_AT,
            EXPORT_OFFSET_AT,
            IMPORT_COUNT_AT,
            IMPORT_OFFSET_AT,
            HEADER_SIZE_AT,
            20,
        ];
        for at in places {
            for value in [-1, i32::MIN, i32::MAX, len + 1, 0x0100_0000] {
                let mut bytes = texture();
                put(&mut bytes, at, value);
                assert!(Package::parse(&bytes).is_err(), "{value} at {at} was read");
            }
        }
    }

    #[test]
    fn a_name_that_is_not_in_the_list_is_refused() {
        for name in [6, -1, i32::MAX, i32::MIN] {
            let bytes = package(NAMES, &[], &[(0, (name, 0), 0, 300)]);
            assert!(Package::parse(&bytes).is_err(), "export named {name}");
            let bytes = package(NAMES, &[(0, name, 0, 1)], &[]);
            assert!(Package::parse(&bytes).is_err(), "import of class {name}");
        }
        // A number below zero is no number at all.
        let bytes = package(NAMES, &[], &[(0, (0, -1), 0, 300)]);
        assert!(Package::parse(&bytes).is_err());
    }

    #[test]
    fn a_size_or_offset_below_zero_is_refused() {
        for (size, offset) in [(-1, 300), (0, -1), (i64::MIN, i64::MIN)] {
            let bytes = package(NAMES, &[], &[(0, (0, 0), size, offset)]);
            assert!(Package::parse(&bytes).is_err(), "{size} at {offset}");
        }
    }

    #[test]
    fn a_package_of_nothing_is_read() {
        let p = Package::parse(&package(&[], &[], &[])).unwrap();
        assert!(p.names.is_empty() && p.imports.is_empty() && p.exports.is_empty());
    }

    #[test]
    fn no_changed_byte_makes_it_panic() {
        let whole = texture();
        let uexp = [0u8; 64];
        for i in 0..whole.len() {
            for flip in [0x01, 0x80, 0xFF] {
                let mut bytes = whole.clone();
                bytes[i] ^= flip;
                if let Ok(p) = Package::parse(&bytes) {
                    for export in &p.exports {
                        let _ = p.class_of(export);
                        let _ = p.data(export, &uexp);
                    }
                }
            }
        }
    }

    /// Reads the headers of packages spread through every pak in the
    /// folder `UNREAL_PAKS` names.  Does nothing when it is not set.
    #[test]
    fn real_packages_are_read() {
        let Some(dir) = std::env::var_os("UNREAL_PAKS") else {
            return;
        };
        let mut classes = std::collections::BTreeMap::<String, usize>::new();
        let (mut read, mut exports) = (0, 0);
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let Ok(mut pak) = crate::Pak::open(&path, None) else {
                continue;
            };
            let headers: Vec<_> = pak
                .files()
                .iter()
                .filter(|f| f.path.ends_with(".uasset") || f.path.ends_with(".umap"))
                .cloned()
                .collect();
            let step = (headers.len() / 400).max(1);
            for file in headers.iter().step_by(step) {
                let bytes = pak.read(&file.entry).unwrap();
                let p = Package::parse(&bytes).unwrap_or_else(|e| panic!("{}: {e}", file.path));
                assert_eq!(p.header_size, bytes.len() as u64, "{}", file.path);
                for export in &p.exports {
                    assert!(export.offset >= p.header_size, "{}", file.path);
                    let class = p.class_of(export).unwrap_or("(none)");
                    *classes.entry(class.to_owned()).or_default() += 1;
                    exports += 1;
                }
                read += 1;
            }
        }
        let mut most: Vec<_> = classes.iter().collect();
        most.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
        println!(
            "{read} packages, {exports} exports, {} classes",
            classes.len()
        );
        for (class, n) in most.iter().take(25) {
            println!("{n:>7}  {class}");
        }
        assert!(read > 0 && exports > 0);
    }
}
