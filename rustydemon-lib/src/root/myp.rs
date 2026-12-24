//! Root handler for a Star Wars: The Old Republic install.
//!
//! The game's archives file everything under a hash of its path and keep
//! no names, so each file gets a synthetic content key: the bytes `MYP\0`
//! followed by its place in [`Install::files`].  [`MypStore`] turns that
//! back into the file.
//!
//! A file whose path is known is listed there.  The rest are listed under
//! the name of their archive, by hash.

use std::collections::HashMap;

use rustydemon_myp::{hash_path, Install, InstallFile, MypError};

use crate::{
    jenkins96::jenkins96,
    types::{ContentFlags, LocaleFlags, Md5Hash, RootEntry},
};

use super::RootHandler;

const KEY_TAG: [u8; 4] = *b"MYP\0";
/// The longest path taken from a list of names.
const MAX_PATH_LEN: usize = 1_024;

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

/// Where a file with no known path is listed: under its archive, by hash.
pub fn unnamed_path(archive: &str, hash: u64) -> String {
    format!("{archive}/{hash:016x}")
}

/// The path the game asks for, from one as the tree or a file spells it:
/// lower case, with a leading slash.
pub fn game_path(path: &str) -> String {
    let path = path.trim_start_matches('/').to_ascii_lowercase();
    format!("/{path}")
}

/// Where a file with a known path is listed: the path in lower case
/// without its leading slash.  `None` for a name that is not a plain path
/// down from the root, which a list of names read from a file may hold.
pub fn listing_path(name: &str) -> Option<String> {
    if name.len() > MAX_PATH_LEN {
        return None;
    }
    let path = name.strip_prefix('/').unwrap_or(name);
    let plain = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && !part
                .chars()
                .any(|c| c.is_control() || matches!(c, '\\' | ':'))
    };
    path.split('/')
        .all(plain)
        .then(|| path.to_ascii_lowercase())
}

/// An opened install with its files numbered for [`key_for`].
pub struct MypStore {
    install: Install,
    files: Vec<InstallFile>,
}

impl MypStore {
    /// Number the install's files and build the root handler over them.
    /// `names` are paths the game asks for; one that no archive holds, or
    /// that is not a plain path, is passed over.
    pub fn new(install: Install, names: &[String]) -> (Self, MypRootHandler) {
        let files = install.files();
        // The file each name stands for.  A file held twice answers from
        // one archive; only that copy takes the name.
        let mut named: HashMap<(usize, u64), String> = HashMap::new();
        for name in names {
            let Some(path) = listing_path(name) else {
                continue;
            };
            if let Some(file) = install.find(hash_path(&game_path(&path))) {
                named.insert((file.archive, file.entry.hash), path);
            }
        }
        let archives = install.archive_names();
        let mut entries_by_hash: HashMap<u64, Vec<RootEntry>> = HashMap::new();
        let mut file_paths = HashMap::new();
        for (i, f) in files.iter().enumerate() {
            let path = named.remove(&(f.archive, f.entry.hash)).unwrap_or_else(|| {
                let archive = archives.get(f.archive).copied().unwrap_or("archive");
                unnamed_path(archive, f.entry.hash)
            });
            let hash = jenkins96(&path);
            entries_by_hash.entry(hash).or_default().push(RootEntry {
                ckey: key_for(i),
                locale: LocaleFlags::ALL,
                content: ContentFlags::NONE,
            });
            file_paths.entry(hash).or_insert(path);
        }
        let root = MypRootHandler {
            entries_by_hash,
            file_paths,
        };
        (MypStore { install, files }, root)
    }

    /// The install itself, for reading a file by the path the game asks for.
    pub fn install(&self) -> &Install {
        &self.install
    }

    /// Read the file a key from [`key_for`] stands for.
    pub fn read(&self, key: &Md5Hash) -> Option<Result<Vec<u8>, MypError>> {
        let file = self.files.get(entry_index(key)?)?;
        Some(self.install.read(file))
    }
}

pub struct MypRootHandler {
    entries_by_hash: HashMap<u64, Vec<RootEntry>>,
    file_paths: HashMap<u64, String>,
}

impl RootHandler for MypRootHandler {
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
        "MYP"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustydemon_myp::fixture::{install, ARCHIVES, FILES, NAMED_BODY, NAMED_PATH, UNNAMED_HASH};

    #[test]
    fn keys_round_trip() {
        assert_eq!(entry_index(&key_for(827_703)), Some(827_703));
        assert_eq!(entry_index(&Md5Hash([0xAB; 16])), None);
        assert_eq!(entry_index(&crate::root::frostbite::key_for(3)), None);
        assert_eq!(crate::root::frostbite::entry_index(&key_for(3)), None);
    }

    #[test]
    fn a_file_nobody_named_is_listed_under_its_archive_by_hash() {
        assert_eq!(
            unnamed_path("swtor_main_gfx_1", 0xAB),
            "swtor_main_gfx_1/00000000000000ab"
        );
    }

    fn paths(names: &[String]) -> Vec<String> {
        let inst = install(&format!("root-{}", names.len()));
        let (_, root) = MypStore::new(rustydemon_myp::Install::open(&inst.root).unwrap(), names);
        let mut paths: Vec<String> = root.builtin_paths().into_iter().map(|(_, p)| p).collect();
        paths.sort();
        paths
    }

    #[test]
    fn with_no_names_every_file_is_listed_by_hash() {
        let listed = paths(&[]);
        assert_eq!(listed.len(), FILES);
        assert!(listed.contains(&unnamed_path(ARCHIVES[1], UNNAMED_HASH)));
        assert!(listed.iter().all(|p| !p.starts_with("resources")));
    }

    #[test]
    fn a_known_name_puts_its_file_where_the_game_keeps_it() {
        let listed = paths(&[NAMED_PATH.to_owned(), "/resources/not/here.gr2".to_owned()]);
        assert_eq!(listed.len(), FILES, "a name with no file lists nothing");
        assert!(
            listed.contains(&NAMED_PATH.trim_start_matches('/').to_owned()),
            "{listed:?}"
        );
        assert_eq!(
            listed.iter().filter(|p| p.starts_with(ARCHIVES[0])).count(),
            3,
            "the three nobody named stay by hash: {listed:?}"
        );
    }

    /// A name comes from a file, so it may say anything.  The tree is only
    /// a listing, but nothing in it may point out of the install.
    #[test]
    fn a_name_that_climbs_out_or_is_absurd_is_not_used() {
        let long = format!("/resources/{}.gr2", "a".repeat(5000));
        for bad in [
            "/../../etc/passwd",
            "/resources/../../x",
            "C:\\x",
            "",
            "/",
            "/a\0b",
            &long,
        ] {
            let h = rustydemon_myp::hash_path(bad);
            assert_eq!(listing_path(bad), None, "{bad:?} ({h:x})");
        }
        assert_eq!(
            listing_path("/Resources/Art/A.gr2").as_deref(),
            Some("resources/art/a.gr2")
        );
    }

    #[test]
    fn the_store_reads_what_a_key_stands_for() {
        let inst = install("root-read");
        let (store, root) = MypStore::new(
            rustydemon_myp::Install::open(&inst.root).unwrap(),
            &[NAMED_PATH.to_owned()],
        );
        let hash = jenkins96(NAMED_PATH.trim_start_matches('/'));
        let key = root.get_all_entries(hash)[0].ckey;
        assert_eq!(store.read(&key).unwrap().unwrap(), NAMED_BODY);
        assert!(store.read(&key_for(99)).is_none());
        assert!(store.read(&Md5Hash([0; 16])).is_none());
    }
}
