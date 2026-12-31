//! Root handler for a game on Unreal Engine 4.
//!
//! The game's paks list every file by its path, so the tree is theirs.
//! Each file gets a synthetic content key: the bytes `UEP\0` followed by
//! its place in [`Install::files`].  [`UnrealStore`] turns that back into
//! the file.

use std::collections::HashMap;

use rustydemon_unreal::{Install, PakError};

use crate::{
    jenkins96::jenkins96,
    types::{ContentFlags, LocaleFlags, Md5Hash, RootEntry},
};

use super::RootHandler;

const KEY_TAG: [u8; 4] = *b"UEP\0";

/// Synthetic content key for the file at `index`.
pub fn key_for(index: usize) -> Md5Hash {
    let mut b = [0u8; 16];
    b[..4].copy_from_slice(&KEY_TAG);
    b[4..12].copy_from_slice(&(index as u64).to_le_bytes());
    Md5Hash(b)
}

/// File index carried by a key from [`key_for`], or `None` for any other key.
pub fn entry_index(key: &Md5Hash) -> Option<usize> {
    if key.0[..4] != KEY_TAG {
        return None;
    }
    usize::try_from(u64::from_le_bytes(key.0[4..12].try_into().ok()?)).ok()
}

/// An opened install, its files numbered for [`key_for`].
pub struct UnrealStore {
    install: Install,
}

impl UnrealStore {
    /// Build the root handler over the install's files.
    pub fn new(install: Install) -> (Self, UnrealRootHandler) {
        let mut entries_by_hash: HashMap<u64, Vec<RootEntry>> = HashMap::new();
        let mut file_paths = HashMap::new();
        for (i, f) in install.files().iter().enumerate() {
            let hash = jenkins96(&f.file.path);
            entries_by_hash.entry(hash).or_default().push(RootEntry {
                ckey: key_for(i),
                locale: LocaleFlags::ALL,
                content: ContentFlags::NONE,
            });
            file_paths
                .entry(hash)
                .or_insert_with(|| f.file.path.clone());
        }
        let root = UnrealRootHandler {
            entries_by_hash,
            file_paths,
        };
        (UnrealStore { install }, root)
    }

    /// The install itself.
    pub fn install(&self) -> &Install {
        &self.install
    }

    /// Read the file a key from [`key_for`] stands for.
    pub fn read(&self, key: &Md5Hash) -> Option<Result<Vec<u8>, PakError>> {
        let file = self.install.get(entry_index(key)?)?;
        Some(self.install.read(&file))
    }
}

pub struct UnrealRootHandler {
    entries_by_hash: HashMap<u64, Vec<RootEntry>>,
    file_paths: HashMap<u64, String>,
}

impl RootHandler for UnrealRootHandler {
    fn count(&self) -> usize {
        self.entries_by_hash.len()
    }

    fn get_all_entries(&self, hash: u64) -> &[RootEntry] {
        self.entries_by_hash
            .get(&hash)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    fn all_entries(&self) -> Box<dyn Iterator<Item = (u64, &RootEntry)> + '_> {
        Box::new(
            self.entries_by_hash
                .iter()
                .flat_map(|(&h, v)| v.iter().map(move |e| (h, e))),
        )
    }

    fn hash_for_file_data_id(&self, _id: u32) -> Option<u64> {
        None
    }

    fn file_data_id_for_hash(&self, _hash: u64) -> Option<u32> {
        None
    }

    fn builtin_paths(&self) -> Vec<(u64, String)> {
        self.file_paths
            .iter()
            .map(|(&h, p)| (h, p.clone()))
            .collect()
    }

    fn has_builtin_paths(&self) -> bool {
        !self.file_paths.is_empty()
    }

    fn type_name(&self) -> &'static str {
        "Unreal"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_round_trip() {
        assert_eq!(entry_index(&key_for(435_604)), Some(435_604));
        assert_eq!(entry_index(&Md5Hash([0xAB; 16])), None);
        assert_eq!(entry_index(&crate::root::myp::key_for(3)), None);
        assert_eq!(crate::root::myp::entry_index(&key_for(3)), None);
        assert_eq!(crate::root::frostbite::entry_index(&key_for(3)), None);
    }
}
