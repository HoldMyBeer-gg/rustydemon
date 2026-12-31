//! The tagged properties an object's data opens with.
//!
//! Each property is a tag and a value, and the list ends at a property
//! named `None`.
//!
//! ```text
//! name  the property's name
//! name  its type, such as IntProperty
//! i32   size of the value in bytes
//! i32   index, for a property that is one of an array of them
//!       more, by type:
//!         StructProperty             name of the struct, [16] its id
//!         BoolProperty               u8, the value itself
//!         ByteProperty, EnumProperty name of the enum
//!         ArrayProperty, SetProperty name of the type inside
//!         MapProperty                names of the key and value types
//! u8    1 when a 16-byte id follows
//!       the value
//! ```
//!
//! A name is the two numbers the [`package`](mod@crate::package) docs describe.

use crate::{bytes::Bytes, package, PakError};

const ID: usize = 16;

/// One property of an object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Property<'a> {
    pub name: String,
    /// The type's name, such as `IntProperty`.
    pub kind: String,
    /// The struct, enum or inner type the tag names, when it names one.
    pub of: Option<String>,
    pub index: u32,
    /// The value's bytes.  A `BoolProperty` has one, its value.
    pub value: &'a [u8],
}

/// The properties at the front of an object's data, up to the one named
/// `None`.
pub fn of<'a>(names: &[String], data: &'a [u8]) -> Result<Vec<Property<'a>>, PakError> {
    read(names, &mut Bytes::new(data))
}

/// Read properties up to the one named `None`, leaving `r` after it.
pub(crate) fn read<'a>(names: &[String], r: &mut Bytes<'a>) -> Result<Vec<Property<'a>>, PakError> {
    let mut out = Vec::new();
    loop {
        let name = package::name(names, r)?;
        if name == "None" {
            return Ok(out);
        }
        let kind = package::name(names, r)?;
        let size = usize::try_from(r.i32()?)
            .map_err(|_| PakError::Malformed(format!("{name} has a size below zero")))?;
        let index = u32::try_from(r.i32()?)
            .map_err(|_| PakError::Malformed(format!("{name} has an index below zero")))?;
        let mut flag = None;
        let of = match kind.as_str() {
            "StructProperty" => {
                let of = package::name(names, r)?;
                r.take(ID)?;
                Some(of)
            }
            "BoolProperty" => {
                flag = Some(r.take(1)?);
                None
            }
            "ByteProperty" | "EnumProperty" | "ArrayProperty" | "SetProperty" => {
                Some(package::name(names, r)?)
            }
            "MapProperty" => {
                let of = package::name(names, r)?;
                package::name(names, r)?;
                Some(of)
            }
            _ => None,
        };
        match r.take(1)? {
            [0] => {}
            [1] => {
                r.take(ID)?;
            }
            _ => {
                return Err(PakError::Malformed(format!(
                    "{name} has a tag that does not end as one should"
                )))
            }
        }
        let value = r.take(size)?;
        out.push(Property {
            name,
            kind,
            of,
            index,
            value: flag.unwrap_or(value),
        });
    }
}

/// Builds property lists for tests.
#[cfg(any(test, feature = "fixture"))]
#[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
pub mod fixture {
    /// A name with no number, as its place in the list.
    pub fn name(at: i32) -> Vec<u8> {
        [at.to_le_bytes(), 0i32.to_le_bytes()].concat()
    }

    /// A property whose tag carries `extra` between the index and the id
    /// flag.
    pub fn property(name_at: i32, kind_at: i32, extra: &[u8], value: &[u8]) -> Vec<u8> {
        let mut out = [name(name_at), name(kind_at)].concat();
        out.extend((value.len() as i32).to_le_bytes());
        out.extend(0i32.to_le_bytes());
        out.extend(extra);
        out.push(0);
        out.extend(value);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::*;
    use super::*;

    fn names() -> Vec<String> {
        [
            "None",
            "IntProperty",
            "StructProperty",
            "BoolProperty",
            "ByteProperty",
            "ArrayProperty",
            "MapProperty",
            "Size",
            "IntPoint",
            "Group",
            "TextureGroup",
            "Flag",
            "List",
            "Table",
            "NameProperty",
        ]
        .map(String::from)
        .to_vec()
    }

    fn all() -> Vec<u8> {
        let mut b = property(7, 1, &[], &[5, 0, 0, 0]);
        b.extend(property(7, 2, &[name(8), vec![0xEE; 16]].concat(), &[1; 8]));
        b.extend(property(9, 4, &name(10), &[2; 8]));
        b.extend(property(11, 3, &[1], &[]));
        b.extend(property(12, 5, &name(1), &[3; 12]));
        b.extend(property(13, 6, &[name(14), name(1)].concat(), &[4; 6]));
        b.extend(name(0));
        b
    }

    #[test]
    fn reads_each_kind_of_tag() {
        let (names, mut bytes) = (names(), all());
        bytes.extend([0xDD; 3]);
        let mut r = Bytes::new(&bytes);
        let p = read(&names, &mut r).unwrap();
        let seen: Vec<_> = p
            .iter()
            .map(|p| (p.name.as_str(), p.kind.as_str(), p.of.as_deref(), p.value))
            .collect();
        assert_eq!(
            seen,
            [
                ("Size", "IntProperty", None, &[5u8, 0, 0, 0][..]),
                ("Size", "StructProperty", Some("IntPoint"), &[1; 8][..]),
                ("Group", "ByteProperty", Some("TextureGroup"), &[2; 8][..]),
                ("Flag", "BoolProperty", None, &[1][..]),
                ("List", "ArrayProperty", Some("IntProperty"), &[3; 12][..]),
                ("Table", "MapProperty", Some("NameProperty"), &[4; 6][..]),
            ]
        );
        // What follows the list is left to read.
        assert_eq!(r.left(), 3);
    }

    #[test]
    fn an_id_after_the_tag_is_passed_over() {
        let names = names();
        let mut bytes = property(7, 1, &[], &[5, 0, 0, 0]);
        // Set the id flag and put an id in front of the value.
        let flag = bytes.len() - 5;
        bytes[flag] = 1;
        bytes.splice(flag + 1..flag + 1, [0xAB; 16]);
        bytes.extend(name(0));
        let p = read(&names, &mut Bytes::new(&bytes)).unwrap();
        assert_eq!(p[0].value, [5, 0, 0, 0]);
    }

    #[test]
    fn the_index_is_kept() {
        let names = names();
        let mut bytes = property(7, 1, &[], &[5, 0, 0, 0]);
        bytes[20] = 3;
        bytes.extend(name(0));
        assert_eq!(read(&names, &mut Bytes::new(&bytes)).unwrap()[0].index, 3);
    }

    #[test]
    fn an_empty_list_is_read() {
        let (names, bytes) = (names(), name(0));
        assert!(read(&names, &mut Bytes::new(&bytes)).unwrap().is_empty());
    }

    #[test]
    fn a_list_cut_short_is_refused() {
        let (names, bytes) = (names(), all());
        for len in 0..bytes.len() {
            assert!(
                read(&names, &mut Bytes::new(&bytes[..len])).is_err(),
                "{len} bytes were read"
            );
        }
    }

    #[test]
    fn a_size_that_does_not_fit_is_refused() {
        let names = names();
        for size in [-1, i32::MIN, i32::MAX, 5, 0x0100_0000] {
            let mut bytes = property(7, 1, &[], &[5, 0, 0, 0]);
            bytes[16..20].copy_from_slice(&size.to_le_bytes());
            assert!(read(&names, &mut Bytes::new(&bytes)).is_err(), "{size}");
        }
        // An index below zero is no index.
        let mut bytes = property(7, 1, &[], &[5, 0, 0, 0]);
        bytes[20..24].copy_from_slice(&(-1i32).to_le_bytes());
        bytes.extend(name(0));
        assert!(read(&names, &mut Bytes::new(&bytes)).is_err());
    }

    #[test]
    fn a_name_that_is_not_in_the_list_is_refused() {
        let names = names();
        for at in [15, -1, i32::MAX] {
            let mut bytes = property(at, 1, &[], &[0; 4]);
            bytes.extend(name(0));
            assert!(read(&names, &mut Bytes::new(&bytes)).is_err());
            let mut bytes = property(7, at, &[], &[0; 4]);
            bytes.extend(name(0));
            assert!(read(&names, &mut Bytes::new(&bytes)).is_err());
        }
        assert!(read(&[], &mut Bytes::new(&name(0))).is_err());
    }

    #[test]
    fn an_id_flag_that_is_neither_0_nor_1_is_refused() {
        let names = names();
        let mut bytes = property(7, 1, &[], &[5, 0, 0, 0]);
        let flag = bytes.len() - 5;
        bytes[flag] = 2;
        bytes.extend(name(0));
        assert!(read(&names, &mut Bytes::new(&bytes)).is_err());
    }

    #[test]
    fn no_changed_byte_makes_it_panic() {
        let (names, whole) = (names(), all());
        for i in 0..whole.len() {
            for flip in [0x01, 0x80, 0xFF] {
                let mut bytes = whole.clone();
                bytes[i] ^= flip;
                let _ = read(&names, &mut Bytes::new(&bytes));
            }
        }
    }
}
