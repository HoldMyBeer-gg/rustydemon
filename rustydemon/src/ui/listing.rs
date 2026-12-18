//! What is in a folder, in the order it is shown.
//!
//! The panels are drawn again for every frame and a folder can hold tens of
//! thousands of files, so each folder is sorted once and the result kept.

use rustydemon_lib::{CascFile, CascFolder};
use std::collections::HashMap;
use std::sync::Arc;

pub struct Listing {
    /// Names of the sub-folders, sorted.
    pub folders: Vec<String>,
    /// The files, sorted by name.
    pub files: Vec<CascFile>,
}

/// The folders listed so far, by path. Must be [cleared](Self::clear) when
/// the archive or its tree changes.
#[derive(Default)]
pub struct Listings(HashMap<String, Arc<Listing>>);

impl Listings {
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// The contents of the folder at `path` under `root`; `""` is `root`.
    pub fn get(&mut self, root: &CascFolder, path: &str) -> Option<Arc<Listing>> {
        if let Some(known) = self.0.get(path) {
            return Some(Arc::clone(known));
        }
        let folder = if path.is_empty() {
            root
        } else {
            root.navigate(path)?
        };
        let mut folders: Vec<String> = folder.folders.keys().cloned().collect();
        folders.sort_unstable();
        let mut files: Vec<CascFile> = folder.files.values().cloned().collect();
        files.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        let listing = Arc::new(Listing { folders, files });
        self.0.insert(path.to_owned(), Arc::clone(&listing));
        Some(listing)
    }
}
