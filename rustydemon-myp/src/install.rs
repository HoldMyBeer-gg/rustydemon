//! A whole install: every archive under its `Assets/` folder, as one.
//!
//! The game keeps about a hundred `.tor` archives side by side.  A file is
//! asked for by the hash of its path and may sit in any of them.

use std::{
    fs::File,
    io::Read,
    path::{Path, PathBuf},
    sync::Mutex,
};

use crate::{hash_path, MypArchive, MypEntry, MypError, MAGIC, MAX_FILES};

#[cfg(test)]
#[path = "install_tests.rs"]
mod tests;

/// The most archives an install may hold.  The game ships about a hundred.
pub const MAX_ARCHIVES: usize = 4_096;
/// The most entries of `Assets/` looked at while searching for archives.
const MAX_FOLDER_ENTRIES: usize = 65_536;

/// One file of an install: the archive it sits in, and its entry there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InstallFile {
    /// Index into [`Install::archive_names`].
    pub archive: usize,
    pub entry: MypEntry,
}

/// The `.tor` files of an install, as `(name without .tor, path)`, in order
/// of name.  Folders and anything that cannot be looked at are passed over.
fn candidates(root: &Path) -> Vec<(String, PathBuf)> {
    let Ok(listing) = std::fs::read_dir(root.join("Assets")) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for entry in listing.take(MAX_FOLDER_ENTRIES).flatten() {
        let path = entry.path();
        let is_tor = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("tor"));
        if !is_tor || !path.is_file() {
            continue;
        }
        if let Some(stem) = path.file_stem() {
            found.push((stem.to_string_lossy().into_owned(), path));
        }
    }
    found.sort();
    found
}

/// Whether the file at `path` starts the way an archive does.
fn starts_like_an_archive(path: &Path) -> bool {
    let mut start = Vec::new();
    File::open(path)
        .and_then(|f| f.take(MAGIC.len() as u64).read_to_end(&mut start))
        .is_ok_and(|_| start == MAGIC)
}

/// Whether `root` is an install: an `Assets/` folder with an archive in it.
pub fn is_install(root: &Path) -> bool {
    candidates(root)
        .iter()
        .take(MAX_ARCHIVES)
        .any(|(_, path)| starts_like_an_archive(path))
}

struct Opened {
    name: String,
    /// Sorted by hash, as the archive keeps them.
    entries: Vec<MypEntry>,
    archive: Mutex<MypArchive<File>>,
}

/// Every archive of an install, opened.
pub struct Install {
    archives: Vec<Opened>,
    skipped: Vec<(String, String)>,
}

impl Install {
    /// Open the archives under `root/Assets`.
    ///
    /// An archive that does not open is set aside (see [`Install::skipped`])
    /// and the rest are used.  With none that open, `root` is not an
    /// install.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, MypError> {
        Self::open_capped(root, MAX_ARCHIVES, MAX_FILES)
    }

    /// [`Install::open`] with its limits given: the most archives to open
    /// and the most files to list across them.
    pub(crate) fn open_capped(
        root: impl AsRef<Path>,
        max_archives: usize,
        max_files: usize,
    ) -> Result<Self, MypError> {
        let root = root.as_ref();
        let mut archives: Vec<Opened> = Vec::new();
        let mut skipped = Vec::new();
        let mut files = 0usize;
        for (name, path) in candidates(root) {
            if archives.len() >= max_archives {
                skipped.push((name, "more archives than this reader opens".to_owned()));
                continue;
            }
            let archive = match MypArchive::open(&path) {
                Ok(archive) => archive,
                Err(e) => {
                    skipped.push((name, e.to_string()));
                    continue;
                }
            };
            let entries = archive.entries().to_vec();
            let total = files.saturating_add(entries.len());
            if total > max_files {
                skipped.push((name, "more files than this reader lists".to_owned()));
                continue;
            }
            files = total;
            archives.push(Opened {
                name,
                entries,
                archive: Mutex::new(archive),
            });
        }
        if archives.is_empty() {
            return Err(MypError::NotAnInstall(root.to_owned()));
        }
        Ok(Install { archives, skipped })
    }

    /// The archives that opened, without `.tor`, in order of name.
    pub fn archive_names(&self) -> Vec<&str> {
        self.archives.iter().map(|a| a.name.as_str()).collect()
    }

    /// The archives set aside, each with why.
    pub fn skipped(&self) -> &[(String, String)] {
        &self.skipped
    }

    /// Every file, archive by archive, in order of hash within each.
    pub fn files(&self) -> Vec<InstallFile> {
        self.archives
            .iter()
            .enumerate()
            .flat_map(|(archive, a)| {
                a.entries
                    .iter()
                    .map(move |&entry| InstallFile { archive, entry })
            })
            .collect()
    }

    /// The file filed under a hash from [`hash_path`].
    ///
    /// When more than one archive holds it, the one that sorts last by name
    /// is used.  Which the game prefers is not known.
    pub fn find(&self, hash: u64) -> Option<InstallFile> {
        self.archives
            .iter()
            .enumerate()
            .rev()
            .find_map(|(archive, a)| {
                let i = a.entries.binary_search_by_key(&hash, |e| e.hash).ok()?;
                let entry = *a.entries.get(i)?;
                Some(InstallFile { archive, entry })
            })
    }

    /// Read a file and unpack it.
    pub fn read(&self, file: &InstallFile) -> Result<Vec<u8>, MypError> {
        let opened = self.archives.get(file.archive).ok_or_else(|| {
            MypError::Malformed(format!("the install has no archive {}", file.archive))
        })?;
        // A reader left mid-seek by a panic elsewhere is still usable: every
        // read seeks first.
        let mut archive = opened
            .archive
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        archive.read(&file.entry)
    }

    /// Read the file at a path the game would ask for, such as
    /// `/resources/art/dynamic/hair/model/hair_bfn_lana_a01.gr2`.
    /// `None` when no archive holds it.
    pub fn read_path(&self, path: &str) -> Option<Result<Vec<u8>, MypError>> {
        let file = self.find(hash_path(path))?;
        Some(self.read(&file))
    }
}
