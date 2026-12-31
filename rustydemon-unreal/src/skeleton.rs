//! A `Skeleton` object: the bones a set of meshes and animations share.
//!
//! An animation's tracks number the bones of its skeleton, not those of
//! any one mesh, so the skeleton is what turns a track into a bone's
//! name.
//!
//! After the object's [`properties`](mod@crate::properties) and an
//! optional id come the bones, laid out as a skeletal mesh lays out its
//! own: each bone's name and parent, each bone's rest pose, then a table
//! from name to place.  What follows them is not read.

use crate::bytes::Bytes;
use crate::mesh::{reference_skeleton, Bone};
use crate::{properties, PakError};

/// The bones of a skeleton, parents before their children.
#[derive(Debug, Clone, PartialEq)]
pub struct Skeleton {
    pub bones: Vec<Bone>,
}

impl Skeleton {
    /// Read a skeleton from its object's data, with the package's names.
    pub fn parse(names: &[String], data: &[u8]) -> Result<Skeleton, PakError> {
        let r = &mut Bytes::new(data);
        properties::read(names, r)?;
        if r.i32()? != 0 {
            r.take(16)?;
        }
        Ok(Skeleton {
            bones: reference_skeleton(names, r)?,
        })
    }
}

/// Skeleton data made in memory, for this crate's tests and for others'.
#[doc(hidden)]
pub mod fixture {
    /// The names a made skeleton's data refers to.
    pub const NAMES: [&str; 4] = ["None", "Root", "Spine", "Hand"];

    fn name(at: i32) -> Vec<u8> {
        [at.to_le_bytes(), 0i32.to_le_bytes()].concat()
    }

    /// A skeleton's data with no properties.  A bone is the place of
    /// its name in [`NAMES`] and its parent; bone `i` rests at
    /// `[i, 2, 3]`, unturned.
    pub fn skeleton(bones: &[(i32, i32)]) -> Vec<u8> {
        let mut out = name(0);
        out.extend(0i32.to_le_bytes());
        out.extend((bones.len() as i32).to_le_bytes());
        for (bone, parent) in bones {
            out.extend(name(*bone));
            out.extend(parent.to_le_bytes());
        }
        out.extend((bones.len() as i32).to_le_bytes());
        for i in 0..bones.len() {
            let pose = [0.0, 0.0, 0.0, 1.0, i as f32, 2.0, 3.0, 1.0, 1.0, 1.0f32];
            out.extend(pose.iter().flat_map(|f| f.to_le_bytes()));
        }
        out.extend((bones.len() as i32).to_le_bytes());
        for (i, (bone, _)) in bones.iter().enumerate() {
            out.extend(name(*bone));
            out.extend((i as i32).to_le_bytes());
        }
        // What a real skeleton goes on to hold.
        out.extend([0xEE; 24]);
        out
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
    use super::fixture::{skeleton, NAMES};
    use super::*;

    fn names() -> Vec<String> {
        NAMES.map(String::from).to_vec()
    }

    const THREE: [(i32, i32); 3] = [(1, -1), (2, 0), (3, 1)];

    #[test]
    fn reads_the_bones_their_parents_and_their_rest() {
        let s = Skeleton::parse(&names(), &skeleton(&THREE)).unwrap();
        let said: Vec<_> = s
            .bones
            .iter()
            .map(|b| (b.name.as_str(), b.parent))
            .collect();
        assert_eq!(
            said,
            [("Root", None), ("Spine", Some(0)), ("Hand", Some(1))]
        );
        assert_eq!(s.bones[2].translation, [2.0, 2.0, 3.0]);
        assert_eq!(s.bones[2].rotation, [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(s.bones[2].scale, [1.0; 3]);
    }

    #[test]
    fn a_skeleton_with_no_bones_is_read() {
        assert!(Skeleton::parse(&names(), &skeleton(&[]))
            .unwrap()
            .bones
            .is_empty());
    }

    #[test]
    fn empty_data_is_refused() {
        assert!(Skeleton::parse(&names(), &[]).is_err());
    }

    #[test]
    fn data_cut_short_is_refused() {
        let data = skeleton(&THREE);
        // The last 24 bytes are past what is read.
        for len in 0..data.len() - 24 {
            assert!(Skeleton::parse(&names(), &data[..len]).is_err(), "{len}");
        }
    }

    #[test]
    fn a_bone_whose_parent_is_not_before_it_is_refused() {
        for parent in [1, 2, 7, -2, i32::MAX, i32::MIN] {
            let data = skeleton(&[(1, -1), (2, parent)]);
            assert!(Skeleton::parse(&names(), &data).is_err(), "{parent}");
        }
    }

    #[test]
    fn a_huge_count_of_bones_is_refused() {
        for count in [-1i32, i32::MAX, 1 << 30, 65_537] {
            let mut data = skeleton(&THREE);
            data[12..16].copy_from_slice(&count.to_le_bytes());
            assert!(Skeleton::parse(&names(), &data).is_err(), "{count}");
        }
    }

    #[test]
    fn a_name_the_package_does_not_have_is_refused() {
        let data = skeleton(&[(9, -1)]);
        assert!(Skeleton::parse(&names(), &data).is_err());
        assert!(Skeleton::parse(&[], &skeleton(&THREE)).is_err());
    }

    #[test]
    fn rest_poses_that_do_not_match_the_bones_are_refused() {
        let mut data = skeleton(&THREE);
        // The count of poses follows 12 bytes of head and three bones.
        let at = 12 + 4 + 3 * 12;
        data[at..at + 4].copy_from_slice(&2i32.to_le_bytes());
        assert!(Skeleton::parse(&names(), &data).is_err());
    }

    #[test]
    fn no_changed_byte_makes_it_panic() {
        let data = skeleton(&THREE);
        for i in 0..data.len() {
            for flip in [0xFF, 0x80, 0x01] {
                let mut data = data.clone();
                data[i] ^= flip;
                let _ = Skeleton::parse(&names(), &data);
            }
        }
    }

    /// Reads the skeletons of the install the folder `UNREAL_INSTALL`
    /// names, one in every `UNREAL_SKELETON_STEP`, and says what it
    /// found.  Does nothing when the first is not set.
    #[test]
    fn real_skeletons_are_read() {
        use crate::{Install, Package};
        let Some(root) = std::env::var_os("UNREAL_INSTALL") else {
            return;
        };
        let step: usize = std::env::var("UNREAL_SKELETON_STEP")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(1);
        let install = Install::open(std::path::Path::new(&root)).unwrap();
        let paths: Vec<String> = install
            .files()
            .iter()
            .map(|f| f.file.path.clone())
            .filter(|p| p.ends_with("_Skeleton.uasset"))
            .collect();
        let (mut read, mut refused, mut other) = (0, 0, 0);
        for path in paths.iter().step_by(step.max(1)) {
            let Some(Ok(header)) = install.read_path(path) else {
                continue;
            };
            let Ok(package) = Package::parse(&header) else {
                continue;
            };
            let Some(export) = package
                .exports
                .iter()
                .find(|e| package.class_of(e) == Some("Skeleton"))
            else {
                other += 1;
                continue;
            };
            let Some(Ok(second)) = install.read_path(&path.replace(".uasset", ".uexp")) else {
                continue;
            };
            let Ok(data) = package.data(export, &second) else {
                continue;
            };
            match Skeleton::parse(&package.names, data) {
                Ok(s) => {
                    read += 1;
                    if path.contains("Norm_Skin_Zero_body") {
                        let names: Vec<_> = s.bones.iter().take(6).map(|b| &b.name).collect();
                        println!("{path}: {} bones, {names:?}", s.bones.len());
                    }
                }
                Err(e) => {
                    refused += 1;
                    println!("{path}: {e}");
                }
            }
        }
        println!("{read} read, {refused} refused, {other} hold no skeleton");
    }
}
