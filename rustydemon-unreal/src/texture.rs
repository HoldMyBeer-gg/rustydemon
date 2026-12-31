//! A `Texture2D` object: its size, pixel format and mips.
//!
//! After the object's [`properties`](mod@crate::properties):
//!
//! ```text
//! i32   1 when an id follows the properties, 0 in a cooked package
//! [2]   flags for what was left out of the cooked data
//! [2]   the same, for the 2D texture's own part
//! i32   1 for cooked data
//! name  the pixel format
//! i64   where this format's data ends, counted from the header file
//! i32   width
//! i32   height
//! u32   packed number of slices
//! str   the pixel format again, as text
//! i32   first mip kept
//! i32   count of mips
//!       the mips, biggest first
//! i32   1 for a virtual texture
//! name  None
//! ```
//!
//! Each mip:
//!
//! ```text
//! i32   1 for cooked data
//! u32   flags: 0x100 when the bytes are in another file, 0x800 when
//!       that file is the optional `.uptnl` and not the `.ubulk`
//! i32   count of bytes
//! i32   count of bytes as stored, the same when not compressed
//! i64   offset of the bytes in that other file
//!       the bytes themselves, when they are not in another file
//! i32   width
//! i32   height
//! i32   depth
//! ```
//!
//! The bytes are left in the format the texture names, such as `PF_DXT5`.

use crate::{bytes::Bytes, package, properties, PakError};

/// No texture is wider or taller than this.
pub const MAX_SIDE: u32 = 16384;

const IN_ANOTHER_FILE: u32 = 0x100;
const OPTIONAL: u32 = 0x800;
/// Compressed, or sized with 64-bit numbers: nothing cooked for a game
/// has been seen to use them.
const NOT_READ: u32 = 0x2 | 0x10 | 0x80 | 0x200 | 0x2000;
const MIP_AT_LEAST: usize = 36;

/// Where a mip's bytes are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// In the object's own data, at this offset into it.
    Inline { offset: usize, size: usize },
    /// In the `.ubulk` file beside the package.
    Bulk { offset: u64, size: u64 },
    /// In the `.uptnl` file beside the package.
    Optional { offset: u64, size: u64 },
}

/// One size of a texture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mip {
    pub width: u32,
    pub height: u32,
    pub place: Place,
}

/// A 2D texture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Texture {
    pub width: u32,
    pub height: u32,
    /// The pixel format's name, such as `PF_DXT5`.
    pub format: String,
    /// Biggest first.  The first can be smaller than the texture, when
    /// it was cooked without its biggest mips.
    pub mips: Vec<Mip>,
}

impl Texture {
    /// Read a texture from its object's data, with the package's names.
    pub fn parse(names: &[String], data: &[u8]) -> Result<Texture, PakError> {
        let mut r = Bytes::new(data);
        properties::read(names, &mut r)?;
        match r.i32()? {
            0 => {}
            1 => {
                r.take(16)?;
            }
            n => return Err(PakError::Malformed(format!("{n} is no flag"))),
        }
        r.take(4)?;
        if r.i32()? != 1 {
            return Err(PakError::Unsupported("textures that are not cooked".into()));
        }
        if package::name(names, &mut r)? == "None" {
            return Err(PakError::Malformed("a texture has no pixel format".into()));
        }
        r.u64()?;
        let (width, height) = (side(r.i32()?)?, side(r.i32()?)?);
        r.u32()?;
        let format = r.string()?;
        r.i32()?;

        let count = usize::try_from(r.i32()?)
            .ok()
            .filter(|n| n.checked_mul(MIP_AT_LEAST).is_some_and(|b| b <= r.left()))
            .ok_or_else(|| PakError::Malformed("a texture has more mips than data".into()))?;
        let mut mips = Vec::with_capacity(count);
        for _ in 0..count {
            r.i32()?;
            let flags = r.u32()?;
            if flags & NOT_READ != 0 {
                return Err(PakError::Unsupported(format!(
                    "mips stored with flags {flags:#x}"
                )));
            }
            let (size, stored) = (r.i32()?, r.i32()?);
            let offset = r.u64()?;
            let bad = || PakError::Malformed("a mip's size or place is below zero".into());
            let size = usize::try_from(size).map_err(|_| bad())?;
            if usize::try_from(stored).map_err(|_| bad())? != size {
                return Err(PakError::Unsupported("compressed mips".into()));
            }
            let place = if flags & IN_ANOTHER_FILE == 0 {
                let offset = data.len().saturating_sub(r.left());
                r.take(size)?;
                Place::Inline { offset, size }
            } else {
                i64::try_from(offset).map_err(|_| bad())?;
                let size = u64::try_from(size).map_err(|_| bad())?;
                match flags & OPTIONAL {
                    0 => Place::Bulk { offset, size },
                    _ => Place::Optional { offset, size },
                }
            };
            let (width, height) = (side(r.i32()?)?, side(r.i32()?)?);
            r.i32()?;
            mips.push(Mip {
                width,
                height,
                place,
            });
        }
        if r.i32()? != 0 {
            return Err(PakError::Unsupported("virtual textures".into()));
        }
        if package::name(names, &mut r)? != "None" {
            return Err(PakError::Unsupported(
                "textures cooked in more than one format".into(),
            ));
        }
        Ok(Texture {
            width,
            height,
            format,
            mips,
        })
    }

    /// A mip's bytes, out of the object's data or the file given for the
    /// place it names.
    pub fn bytes<'a>(
        &self,
        mip: &Mip,
        data: &'a [u8],
        other: Option<&'a [u8]>,
    ) -> Result<&'a [u8], PakError> {
        let outside = || PakError::Malformed("a mip lies outside its file".into());
        let (from, offset, size) = match mip.place {
            Place::Inline { offset, size } => (data, offset, size),
            Place::Bulk { offset, size } | Place::Optional { offset, size } => (
                other.ok_or_else(|| {
                    PakError::Malformed("a mip is in a file that was not given".into())
                })?,
                usize::try_from(offset).map_err(|_| outside())?,
                usize::try_from(size).map_err(|_| outside())?,
            ),
        };
        let end = offset.checked_add(size).ok_or_else(outside)?;
        from.get(offset..end).ok_or_else(outside)
    }
}

/// A width or height.
fn side(n: i32) -> Result<u32, PakError> {
    match u32::try_from(n) {
        Ok(n) if (1..=MAX_SIDE).contains(&n) => Ok(n),
        _ => Err(PakError::Malformed(format!(
            "{n} is no width or height of a texture"
        ))),
    }
}

/// Builds textures for tests.
#[cfg(any(test, feature = "fixture"))]
#[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
pub mod fixture {
    use crate::{index::fixture::string, properties::fixture::name};

    /// A mip to build: its flags, width, height, and either its bytes or
    /// where they are in another file.
    pub struct MipSpec<'a> {
        pub flags: u32,
        pub width: i32,
        pub height: i32,
        pub inline: &'a [u8],
        pub elsewhere: (i64, i32),
    }

    /// A mip kept in the object.
    pub fn inline(width: i32, height: i32, bytes: &[u8]) -> MipSpec<'_> {
        MipSpec {
            flags: 0x48,
            width,
            height,
            inline: bytes,
            elsewhere: (0, 0),
        }
    }

    /// A mip kept in the `.ubulk` file.
    pub fn bulk(width: i32, height: i32, offset: i64, size: i32) -> MipSpec<'static> {
        MipSpec {
            flags: 0x10501,
            width,
            height,
            inline: &[],
            elsewhere: (offset, size),
        }
    }

    /// A texture's data with no properties.  `none` and `format` are the
    /// places of `None` and the format's name in the package's names.
    pub fn texture(none: i32, format: (i32, &str), size: (i32, i32), mips: &[MipSpec]) -> Vec<u8> {
        let mut out = name(none);
        out.extend(0i32.to_le_bytes());
        out.extend([1, 0, 1, 0]);
        out.extend(1i32.to_le_bytes());
        out.extend(name(format.0));
        out.extend(0i64.to_le_bytes());
        out.extend(size.0.to_le_bytes());
        out.extend(size.1.to_le_bytes());
        out.extend(1u32.to_le_bytes());
        out.extend(string(format.1));
        out.extend(0i32.to_le_bytes());
        out.extend((mips.len() as i32).to_le_bytes());
        for mip in mips {
            let (offset, size) = match mip.flags & 0x100 {
                0 => (0, mip.inline.len() as i32),
                _ => mip.elsewhere,
            };
            out.extend(1i32.to_le_bytes());
            out.extend(mip.flags.to_le_bytes());
            out.extend(size.to_le_bytes());
            out.extend(size.to_le_bytes());
            out.extend(offset.to_le_bytes());
            out.extend(mip.inline);
            for n in [mip.width, mip.height, 1] {
                out.extend(n.to_le_bytes());
            }
        }
        out.extend(0i32.to_le_bytes());
        out.extend(name(none));
        out
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::*;
    use super::*;
    use crate::properties::fixture::{name, property};

    fn names() -> Vec<String> {
        ["None", "PF_DXT5", "IntProperty", "Size"]
            .map(String::from)
            .to_vec()
    }

    const SMALL: [u8; 16] = [9; 16];

    /// 8x8 in the bulk file, 4x4 in the object.
    fn two_mips() -> Vec<u8> {
        texture(
            0,
            (1, "PF_DXT5"),
            (8, 8),
            &[bulk(8, 8, 0, 64), inline(4, 4, &SMALL)],
        )
    }

    #[test]
    fn reads_size_format_and_mips() {
        let data = two_mips();
        let t = Texture::parse(&names(), &data).unwrap();
        assert_eq!((t.width, t.height, t.format.as_str()), (8, 8, "PF_DXT5"));
        assert_eq!(t.mips.len(), 2);
        assert_eq!((t.mips[0].width, t.mips[0].height), (8, 8));
        assert_eq!(
            t.mips[0].place,
            Place::Bulk {
                offset: 0,
                size: 64
            }
        );
        assert_eq!((t.mips[1].width, t.mips[1].height), (4, 4));
        assert!(matches!(t.mips[1].place, Place::Inline { size: 16, .. }));
    }

    #[test]
    fn gives_a_mips_bytes_from_where_they_are() {
        let data = two_mips();
        let t = Texture::parse(&names(), &data).unwrap();
        let ubulk: Vec<u8> = (0..80).collect();
        assert_eq!(t.bytes(&t.mips[1], &data, None).unwrap(), SMALL);
        assert_eq!(
            t.bytes(&t.mips[0], &data, Some(&ubulk)).unwrap(),
            &ubulk[..64]
        );
        // The other file is missing, or too short.
        assert!(t.bytes(&t.mips[0], &data, None).is_err());
        assert!(t.bytes(&t.mips[0], &data, Some(&ubulk[..63])).is_err());
        for place in [
            Place::Bulk {
                offset: u64::MAX,
                size: 2,
            },
            Place::Bulk {
                offset: 80,
                size: 1,
            },
            Place::Optional {
                offset: 1,
                size: u64::MAX,
            },
            Place::Inline {
                offset: usize::MAX,
                size: 2,
            },
            Place::Inline {
                offset: data.len(),
                size: 1,
            },
        ] {
            let mip = Mip {
                width: 4,
                height: 4,
                place,
            };
            assert!(t.bytes(&mip, &data, Some(&ubulk)).is_err(), "{mip:?}");
        }
    }

    #[test]
    fn properties_in_front_are_passed_over() {
        let mut data = property(3, 2, &[], &[8, 0, 0, 0]);
        let front = data.len();
        data.extend(two_mips());
        let t = Texture::parse(&names(), &data).unwrap();
        assert_eq!(t.bytes(&t.mips[1], &data, None).unwrap(), SMALL);
        match t.mips[1].place {
            Place::Inline { offset, .. } => assert!(offset > front),
            ref other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_mip_in_the_optional_file_says_so() {
        let mut far = bulk(8, 8, 32, 64);
        far.flags |= 0x800;
        let data = texture(0, (1, "PF_DXT5"), (8, 8), &[far]);
        let t = Texture::parse(&names(), &data).unwrap();
        assert_eq!(
            t.mips[0].place,
            Place::Optional {
                offset: 32,
                size: 64
            }
        );
    }

    #[test]
    fn data_cut_short_is_refused() {
        let data = two_mips();
        for len in 0..data.len() {
            assert!(
                Texture::parse(&names(), &data[..len]).is_err(),
                "{len} bytes were read"
            );
        }
        assert!(Texture::parse(&names(), &[]).is_err());
    }

    /// The fixture with one number replaced, `back` bytes from the end.
    fn with(back: usize, value: i32) -> Vec<u8> {
        let mut data = two_mips();
        let at = data.len() - back;
        data[at..at + 4].copy_from_slice(&value.to_le_bytes());
        data
    }

    #[test]
    fn sizes_that_make_no_sense_are_refused() {
        for size in [(0, 8), (8, 0), (-1, 8), (8, i32::MIN), (16385, 8)] {
            let data = texture(0, (1, "PF_DXT5"), size, &[inline(4, 4, &SMALL)]);
            assert!(Texture::parse(&names(), &data).is_err(), "{size:?}");
        }
        for (w, h) in [(-1, 4), (4, -1), (16385, 4), (i32::MAX, i32::MAX)] {
            let data = texture(0, (1, "PF_DXT5"), (8, 8), &[inline(w, h, &SMALL)]);
            assert!(Texture::parse(&names(), &data).is_err(), "{w}x{h}");
        }
    }

    #[test]
    fn a_count_of_mips_that_does_not_fit_is_refused() {
        // The count sits in front of the two mips: 36 and 52 bytes, and
        // 12 after them.
        for count in [-1, 3, i32::MAX, 0x0100_0000] {
            assert!(
                Texture::parse(&names(), &with(104, count)).is_err(),
                "{count}"
            );
        }
        assert_eq!(
            i32::from_le_bytes(
                two_mips()[two_mips().len() - 104..][..4]
                    .try_into()
                    .unwrap()
            ),
            2
        );
    }

    #[test]
    fn a_mip_whose_bytes_do_not_fit_is_refused() {
        // The small mip's two byte counts are 56 and 52 from the end.
        for size in [-1, 17, i32::MAX] {
            let mut data = with(56, size);
            let at = data.len() - 52;
            data[at..at + 4].copy_from_slice(&size.to_le_bytes());
            assert!(Texture::parse(&names(), &data).is_err(), "{size}");
        }
        // Counts that differ mean compressed bytes, which are not read.
        assert!(matches!(
            Texture::parse(&names(), &with(56, 15)),
            Err(PakError::Unsupported(_))
        ));
        // A place in another file below zero.
        let data = texture(0, (1, "PF_DXT5"), (8, 8), &[bulk(8, 8, -1, 64)]);
        assert!(Texture::parse(&names(), &data).is_err());
        let data = texture(0, (1, "PF_DXT5"), (8, 8), &[bulk(8, 8, 0, -64)]);
        assert!(Texture::parse(&names(), &data).is_err());
    }

    #[test]
    fn flags_this_does_not_read_are_named() {
        for flag in [0x2, 0x2000] {
            let mut mip = inline(4, 4, &SMALL);
            mip.flags |= flag;
            let data = texture(0, (1, "PF_DXT5"), (8, 8), &[mip]);
            assert!(
                matches!(
                    Texture::parse(&names(), &data),
                    Err(PakError::Unsupported(_))
                ),
                "{flag:#x}"
            );
        }
        // A virtual texture.
        assert!(matches!(
            Texture::parse(&names(), &with(12, 1)),
            Err(PakError::Unsupported(_))
        ));
    }

    #[test]
    fn a_texture_with_no_format_is_refused() {
        let data = texture(0, (0, "PF_DXT5"), (8, 8), &[inline(4, 4, &SMALL)]);
        assert!(Texture::parse(&names(), &data).is_err());
        let mut odd = name(0);
        odd.extend([0; 12]);
        odd.extend(name(7));
        assert!(Texture::parse(&names(), &odd).is_err());
    }

    #[test]
    fn no_changed_byte_makes_it_panic() {
        let whole = two_mips();
        let ubulk = [0u8; 64];
        for i in 0..whole.len() {
            for flip in [0x01, 0x80, 0xFF] {
                let mut data = whole.clone();
                data[i] ^= flip;
                if let Ok(t) = Texture::parse(&names(), &data) {
                    for mip in &t.mips {
                        let _ = t.bytes(mip, &data, Some(&ubulk));
                    }
                }
            }
        }
    }

    /// Reads `Texture2D` objects spread through every pak in the folder
    /// `UNREAL_PAKS` names, and the biggest mip of a few.  Does nothing
    /// when it is not set.
    #[test]
    fn real_textures_are_read() {
        use crate::{Package, Pak};
        let Some(dir) = std::env::var_os("UNREAL_PAKS") else {
            return;
        };
        let mut formats = std::collections::BTreeMap::<String, usize>::new();
        let (mut read, mut bulks, mut cut) = (0, 0, 0);
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let Ok(mut pak) = Pak::open(&path, None) else {
                continue;
            };
            let files = pak.files().to_vec();
            let find = |path: &str| {
                files
                    .iter()
                    .find(|f| f.path == path)
                    .map(|f| f.entry.clone())
            };
            let headers: Vec<_> = files
                .iter()
                .filter(|f| f.path.ends_with(".uasset"))
                .collect();
            let step = (headers.len() / 600).max(1);
            let mut bulks_here = 0;
            for file in headers.iter().step_by(step) {
                let stem = file.path.trim_end_matches(".uasset");
                let Some(second) = find(&format!("{stem}.uexp")) else {
                    continue;
                };
                let p = Package::parse(&pak.read(&file.entry).unwrap()).unwrap();
                let Some(export) = p
                    .exports
                    .iter()
                    .find(|e| p.class_of(e) == Some("Texture2D"))
                else {
                    continue;
                };
                let uexp = pak.read(&second).unwrap();
                let data = p.data(export, &uexp).unwrap();
                let t =
                    Texture::parse(&p.names, data).unwrap_or_else(|e| panic!("{}: {e}", file.path));
                assert!(!t.mips.is_empty(), "{}", file.path);
                *formats.entry(t.format.clone()).or_default() += 1;
                read += 1;
                for mip in &t.mips {
                    if matches!(mip.place, Place::Inline { .. }) {
                        t.bytes(mip, data, None).unwrap();
                    }
                }
                let first = &t.mips[0];
                // A texture can be cooked without its biggest mips.
                assert!(
                    first.width <= t.width && first.height <= t.height,
                    "{}",
                    file.path
                );
                if (first.width, first.height) != (t.width, t.height) {
                    cut += 1;
                }
                if matches!(first.place, Place::Bulk { .. }) && bulks_here < 3 {
                    if let Some(bulk) = find(&format!("{stem}.ubulk")) {
                        let ubulk = pak.read(&bulk).unwrap();
                        for mip in t
                            .mips
                            .iter()
                            .filter(|m| matches!(m.place, Place::Bulk { .. }))
                        {
                            t.bytes(mip, data, Some(&ubulk))
                                .unwrap_or_else(|e| panic!("{}: {e}", file.path));
                        }
                        bulks_here += 1;
                        bulks += 1;
                    }
                }
            }
        }
        println!("{read} textures, {cut} without their biggest mips, the bulk file checked for {bulks}: {formats:?}");
        assert!(read > 0);
    }
}
