//! Root handler for a Frostbite install (Dragon Age: Inquisition).
//!
//! Frostbite names payloads by SHA-1, which does not fit a content key, so
//! each listed file gets a synthetic one: the bytes `FB3\0` followed by its
//! place in [`Archive::files`].  [`FrostbiteStore`] turns that back into the
//! payload.

use std::collections::HashMap;

use rustydemon_frostbite::{Archive, FrostbiteError};

use crate::{
    jenkins96::jenkins96,
    types::{ContentFlags, LocaleFlags, Md5Hash, RootEntry},
};

use super::RootHandler;

const KEY_TAG: [u8; 4] = *b"FB3\0";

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

/// Added to a resource's path, names the sixteen bytes of meta its bundle
/// listing carries (for a mesh: where inline data sits).
pub const META_SUFFIX: &str = ".resmeta";

/// The path a chunk answers to.  Chunks have no names and are not listed;
/// this lets a preview ask for one the way it asks for any sibling file.
pub fn chunk_path(id: &[u8; 16]) -> String {
    let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
    format!("chunks/{hex}.chunk")
}

/// The chunk id in a path from [`chunk_path`], or `None` for any other path.
pub fn chunk_id(path: &str) -> Option<[u8; 16]> {
    let hex = path.strip_prefix("chunks/")?.strip_suffix(".chunk")?;
    if hex.len() != 32 || !hex.is_ascii() {
        return None;
    }
    let mut id = [0u8; 16];
    for (i, b) in id.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(id)
}

/// An opened install with its files numbered for [`key_for`].
pub struct FrostbiteStore {
    archive: Archive,
    payloads: Vec<[u8; 20]>,
}

impl FrostbiteStore {
    /// Number the install's files and build the root handler over them.
    pub fn new(archive: Archive) -> (Self, FrostbiteRootHandler) {
        let files = archive.files();
        let mut entries_by_hash: HashMap<u64, Vec<RootEntry>> = HashMap::new();
        let mut file_paths = HashMap::new();
        for (i, f) in files.iter().enumerate() {
            let hash = jenkins96(&f.path);
            entries_by_hash.entry(hash).or_default().push(RootEntry {
                ckey: key_for(i),
                locale: LocaleFlags::ALL,
                content: ContentFlags::NONE,
            });
            file_paths.entry(hash).or_insert_with(|| f.path.clone());
        }
        let store = FrostbiteStore {
            archive,
            payloads: files.into_iter().map(|f| f.sha1).collect(),
        };
        let root = FrostbiteRootHandler {
            entries_by_hash,
            file_paths,
        };
        (store, root)
    }

    /// The install itself, for reading what has no path: chunks, and
    /// resources by name and type.
    pub fn archive(&self) -> &Archive {
        &self.archive
    }

    /// Read the file a key from [`key_for`] stands for.
    pub fn read(&self, key: &Md5Hash) -> Option<Result<Vec<u8>, FrostbiteError>> {
        let sha = self.payloads.get(entry_index(key)?)?;
        Some(self.archive.read_payload(sha))
    }
}

pub struct FrostbiteRootHandler {
    entries_by_hash: HashMap<u64, Vec<RootEntry>>,
    file_paths: HashMap<u64, String>,
}

impl RootHandler for FrostbiteRootHandler {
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
        "Frostbite"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chunk_paths_round_trip() {
        let id = [0x0A, 0xB1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 0xFF];
        let path = chunk_path(&id);
        assert_eq!(path, "chunks/0ab102030405060708090a0b0c0d0eff.chunk");
        assert_eq!(chunk_id(&path), Some(id));
        assert_eq!(chunk_id("chunks/short.chunk"), None);
        assert_eq!(chunk_id("da3/props/staff.ebx"), None);
        assert_eq!(
            chunk_id("chunks/zzb102030405060708090a0b0c0d0eff.chunk"),
            None
        );
    }

    #[test]
    fn keys_round_trip() {
        assert_eq!(entry_index(&key_for(297_760)), Some(297_760));
        assert_eq!(entry_index(&Md5Hash([0xAB; 16])), None);
        assert_eq!(entry_index(&crate::root::mpk::key_for(3)), None);
    }
}
