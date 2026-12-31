//! A whole install: every pak under a game's folder, as one.
//!
//! A game keeps its paks in a few folders, such as `Content/Paks` under
//! the project's own folder.  A file may sit in more than one pak: the
//! game ships a pak and later downloads patches that hold newer copies.
//! A patch's name ends in `_P`, and the paks are put in this order, so
//! that of two copies the later one is used:
//!
//! 1. paks that are not patches, by their path under the install
//! 2. patches, shorter names first and then by name, which puts the
//!    numbers games give them in counting order

use std::{
    fs,
    io::{BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::Mutex,
};

use crate::{Dialect, File, Footer, Key, Pak, PakError};

/// The most paks an install may hold.
pub const MAX_PAKS: usize = 4_096;
/// The most files listed across an install's paks.
pub const MAX_FILES: usize = 4_000_000;
/// How many folders down from the install's own a pak is looked for.
pub const MAX_DEPTH: usize = 8;
/// The most folders of an install looked at as a project.
const MAX_PROJECTS: usize = 256;
/// The most folder entries looked at while searching for paks.
const MAX_ENTRIES: usize = 65_536;

/// One file of an install: the pak it sits in, and what that pak lists.
#[derive(Clone, Copy, Debug)]
pub struct InstallFile<'a> {
    /// Index into [`Install::pak_names`].
    pub pak: usize,
    pub file: &'a File,
}

/// The `.pak` files under `root`, as `(name, path)` in the order the
/// module docs give.  The name is the path under `root` with `/` between
/// folders.  Links are not followed, and anything that cannot be looked
/// at is passed over.
fn candidates(root: &Path) -> Vec<(String, PathBuf)> {
    let mut found = Vec::new();
    let mut folders = vec![(root.to_owned(), String::new(), 0usize)];
    let mut looked_at = 0usize;
    while let Some((folder, prefix, depth)) = folders.pop() {
        let Ok(listing) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in listing.flatten() {
            looked_at = looked_at.saturating_add(1);
            if looked_at > MAX_ENTRIES {
                break;
            }
            // The entry's own kind: a link is neither a file nor a folder.
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if kind.is_dir() {
                if depth < MAX_DEPTH {
                    folders.push((entry.path(), format!("{name}/"), depth.saturating_add(1)));
                }
            } else if kind.is_file() {
                let path = entry.path();
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("pak"))
                {
                    found.push((name, path));
                }
            }
        }
    }
    found.sort_by_cached_key(|(name, path)| {
        let stem = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        (stem.ends_with("_p"), stem.len(), stem, name.clone())
    });
    // Paks that are not patches go by their whole name, not its length.
    let patches = found.partition_point(|(_, path)| !is_patch(path));
    if let Some(plain) = found.get_mut(..patches) {
        plain.sort();
    }
    found
}

fn is_patch(path: &Path) -> bool {
    path.file_stem()
        .is_some_and(|s| s.to_string_lossy().to_ascii_lowercase().ends_with("_p"))
}

/// The footer of the file at `path`, when it ends the way a pak does.
fn footer_of(path: &Path) -> Option<Footer> {
    let read = || -> Result<Footer, PakError> {
        let mut file = fs::File::open(path)?;
        let len = file.seek(SeekFrom::End(0))?;
        let tail_len = len.min(Dialect::LONGEST_FOOTER);
        file.seek(SeekFrom::Start(len.saturating_sub(tail_len)))?;
        let mut tail = Vec::new();
        file.take(tail_len).read_to_end(&mut tail)?;
        Footer::parse(&tail, len)
    };
    read().ok()
}

/// Whether the file at `path` ends the way a pak does.
fn ends_like_a_pak(path: &Path) -> bool {
    footer_of(path).is_some()
}

/// Whether `path` is a folder itself, not a link to one.
fn is_folder(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Whether `root` is an install this reader can open: one of its folders
/// is a project with a `Content/Paks` folder, and a pak there opens with
/// no key or with one that is built in.
///
/// This looks in that one place and no further, so it is cheap enough to
/// ask of every folder in a library of games.  [`Install::open`] looks
/// through the whole folder.
pub fn is_install(root: &Path) -> bool {
    let Ok(projects) = fs::read_dir(root) else {
        return false;
    };
    for project in projects.flatten().take(MAX_PROJECTS) {
        let project = project.path();
        let content = project.join("Content");
        let paks = content.join("Paks");
        if !(is_folder(&project) && is_folder(&content) && is_folder(&paks)) {
            continue;
        }
        let Ok(listing) = fs::read_dir(&paks) else {
            continue;
        };
        for entry in listing.flatten().take(MAX_PAKS) {
            let path = entry.path();
            let is_pak = entry.file_type().is_ok_and(|k| k.is_file())
                && path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("pak"));
            if !is_pak {
                continue;
            }
            let opens = footer_of(&path)
                .is_some_and(|f| !f.index_encrypted || Key::known(f.dialect).is_some());
            if opens {
                return true;
            }
        }
    }
    false
}

/// Every pak of an install, opened.
pub struct Install {
    paks: Vec<Opened>,
    skipped: Vec<(String, String)>,
    /// The copy in use of every path, in order of path: pak, then place
    /// in that pak's list.
    files: Vec<(usize, usize)>,
}

struct Opened {
    name: String,
    files: Vec<File>,
    pak: Mutex<Pak<BufReader<fs::File>>>,
}

impl Install {
    /// Open the paks under `root`.
    ///
    /// A pak that does not open is set aside (see [`Install::skipped`])
    /// and the rest are used.  With none that open, `root` is not an
    /// install.
    pub fn open(root: impl AsRef<Path>) -> Result<Self, PakError> {
        Self::open_capped(root, MAX_PAKS, MAX_FILES)
    }

    /// [`Install::open`] with its limits given: the most paks to open and
    /// the most files to list across them.
    pub(crate) fn open_capped(
        root: impl AsRef<Path>,
        max_paks: usize,
        max_files: usize,
    ) -> Result<Self, PakError> {
        let root = root.as_ref();
        let mut paks: Vec<Opened> = Vec::new();
        let mut skipped = Vec::new();
        let mut listed = 0usize;
        for (name, path) in candidates(root) {
            // A browser's language packs end in .pak too: not ours, and
            // not worth a line in the list of what was set aside.
            if !ends_like_a_pak(&path) {
                continue;
            }
            if paks.len() >= max_paks {
                skipped.push((name, "more paks than this reader opens".to_owned()));
                continue;
            }
            let mut pak = match Pak::open(&path, None) {
                Ok(pak) => pak,
                Err(e) => {
                    skipped.push((name, e.to_string()));
                    continue;
                }
            };
            let files = pak.take_files();
            let total = listed.saturating_add(files.len());
            if total > max_files {
                skipped.push((name, "more files than this reader lists".to_owned()));
                continue;
            }
            listed = total;
            paks.push(Opened {
                name,
                files,
                pak: Mutex::new(pak),
            });
        }
        if paks.is_empty() {
            return Err(PakError::NotAnInstall(root.to_owned()));
        }

        // Every copy of every path, in order of path and then of pak, so
        // the copy to use is the last of each run.
        let mut all: Vec<(&str, usize, usize)> = Vec::with_capacity(listed);
        for (pak, opened) in paks.iter().enumerate() {
            for (at, file) in opened.files.iter().enumerate() {
                all.push((file.path.as_str(), pak, at));
            }
        }
        all.sort_unstable();
        let mut files: Vec<(usize, usize)> = Vec::with_capacity(all.len());
        let mut last: Option<&str> = None;
        for (path, pak, at) in all {
            if last == Some(path) {
                files.pop();
            }
            files.push((pak, at));
            last = Some(path);
        }
        files.shrink_to_fit();
        Ok(Install {
            paks,
            skipped,
            files,
        })
    }

    /// The paks that opened, as paths under the install with `/` between
    /// folders, in the order the module docs give.
    pub fn pak_names(&self) -> Vec<&str> {
        self.paks.iter().map(|p| p.name.as_str()).collect()
    }

    /// The paks set aside, each with why.
    pub fn skipped(&self) -> &[(String, String)] {
        &self.skipped
    }

    /// How many files there are, counting a path once.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// The file at a place in the list [`Install::files`] gives.
    pub fn get(&self, index: usize) -> Option<InstallFile<'_>> {
        self.at(*self.files.get(index)?)
    }

    fn at(&self, place: (usize, usize)) -> Option<InstallFile<'_>> {
        let (pak, at) = place;
        let file = self.paks.get(pak)?.files.get(at)?;
        Some(InstallFile { pak, file })
    }

    /// Every file, in order of path.  A path that more than one pak holds
    /// is listed once, from the pak that comes last.
    pub fn files(&self) -> Vec<InstallFile<'_>> {
        self.files.iter().filter_map(|p| self.at(*p)).collect()
    }

    /// The file at a path, as [`File::path`] spells it.
    pub fn find(&self, path: &str) -> Option<InstallFile<'_>> {
        let found = self
            .files
            .binary_search_by(|p| match self.at(*p) {
                Some(f) => f.file.path.as_str().cmp(path),
                None => std::cmp::Ordering::Less,
            })
            .ok()?;
        self.at(*self.files.get(found)?)
    }

    /// Read a file, decrypted and unpacked.
    pub fn read(&self, file: &InstallFile) -> Result<Vec<u8>, PakError> {
        let opened = self
            .paks
            .get(file.pak)
            .ok_or_else(|| PakError::Malformed(format!("the install has no pak {}", file.pak)))?;
        // A reader left mid-seek by a panic elsewhere is still usable:
        // every read seeks first.
        let mut pak = opened
            .pak
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        pak.read(&file.file.entry)
    }

    /// Read the file at a path.  `None` when no pak holds it.
    pub fn read_path(&self, path: &str) -> Option<Result<Vec<u8>, PakError>> {
        let file = self.find(path)?;
        Some(self.read(&file))
    }
}

/// Builds paks for tests of an install.
#[cfg(any(test, feature = "fixture"))]
#[allow(clippy::arithmetic_side_effects, clippy::indexing_slicing)]
pub mod fixture {
    use crate::{pak::fixture::pak, Dialect, Entry};

    /// A pak of stored files in the folder `Content/` of a game whose
    /// project is `Game`, so `a.txt` is listed as `Game/Content/a.txt`.
    pub fn holding(files: &[(&str, &[u8])]) -> Vec<u8> {
        let entries: Vec<(&str, Entry)> = files
            .iter()
            .enumerate()
            .map(|(i, (name, body))| {
                let entry = Entry {
                    offset: 100 + 300 * i as u64,
                    stored_size: body.len() as u64,
                    size: body.len() as u64,
                    method: 0,
                    encrypted: false,
                    block_size: 0,
                    blocks: vec![],
                };
                (*name, entry)
            })
            .collect();
        let mut bytes = pak(
            Dialect::TorchlightInfinite,
            None,
            "../../../Game/",
            &[],
            &[("Content/", &entries)],
        );
        for ((_, entry), (_, body)) in entries.iter().zip(files) {
            let at = (entry.offset + Dialect::TorchlightInfinite.record_size(entry)) as usize;
            bytes[at..at + body.len()].copy_from_slice(body);
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::fixture::holding;
    use super::*;
    use crate::{pak::fixture::pak, Entry};

    /// A folder under the system's temporary one, removed when dropped.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "rustydemon-unreal-install-{}-{name}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Scratch(dir)
        }

        fn root(&self) -> &Path {
            &self.0
        }

        /// Write a file at a path under the folder, making its folders.
        fn put(&self, path: &str, bytes: &[u8]) {
            let path = self.0.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const PAKS: &str = "Game/Content/Paks";

    fn paths(install: &Install) -> Vec<&str> {
        install
            .files()
            .iter()
            .map(|f| f.file.path.as_str())
            .collect()
    }

    // ── Telling an install from any other folder ────────────────────────

    #[test]
    fn a_folder_with_a_pak_under_it_is_an_install() {
        let s = Scratch::new("is");
        s.put(&format!("{PAKS}/base.pak"), &holding(&[("a.txt", b"one")]));
        assert!(is_install(s.root()));
    }

    #[test]
    fn a_folder_with_no_pak_is_not_an_install() {
        let s = Scratch::new("isnt");
        assert!(!is_install(s.root()));
        s.put("Game/readme.txt", b"hello");
        // A browser's language pack ends in .pak too.
        s.put("Engine/Resources/en-US.pak", &[7u8; 900]);
        s.put("Game/Content/Paks/empty.pak", b"");
        fs::create_dir_all(s.root().join("Game/folder.pak")).unwrap();
        assert!(!is_install(s.root()));
        assert!(!is_install(&s.root().join("no such folder")));
        assert!(matches!(
            Install::open(s.root()),
            Err(PakError::NotAnInstall(_))
        ));
    }

    #[test]
    fn only_a_projects_own_paks_folder_tells_an_install() {
        // Telling is done for every folder of a game library, so it looks
        // in the one usual place and no further.
        for elsewhere in ["Saved/base.pak", "a/b/Content/Paks/base.pak", "base.pak"] {
            let s = Scratch::new("elsewhere");
            s.put(elsewhere, &holding(&[("a.txt", b"one")]));
            assert!(!is_install(s.root()), "{elsewhere}");
            // Opening looks everywhere.
            assert!(Install::open(s.root()).is_ok(), "{elsewhere}");
        }
    }

    #[test]
    fn a_pak_that_needs_a_key_nobody_has_does_not_tell_an_install() {
        let files: &[(&str, Entry)] = &[];
        let locked = |dialect: Dialect, key: &crate::Key| {
            pak(dialect, Some(key), "../../../Game/", &[], &[("/", files)])
        };
        let s = Scratch::new("locked");
        let unknown = crate::Key::from_hex(&"07".repeat(32)).unwrap();
        s.put(
            &format!("{PAKS}/base.pak"),
            &locked(Dialect::Stock, &unknown),
        );
        assert!(!is_install(s.root()));
        let s = Scratch::new("known");
        let known = crate::Key::known(Dialect::TorchlightInfinite).unwrap();
        s.put(
            &format!("{PAKS}/base.pak"),
            &locked(Dialect::TorchlightInfinite, &known),
        );
        assert!(is_install(s.root()));
    }

    #[test]
    fn a_pak_too_many_folders_down_is_not_opened() {
        let s = Scratch::new("deep");
        let deep = "a/".repeat(MAX_DEPTH + 1);
        s.put(&format!("{deep}base.pak"), &holding(&[("a.txt", b"one")]));
        assert!(Install::open(s.root()).is_err());
        let s = Scratch::new("deep-enough");
        let deep = "a/".repeat(MAX_DEPTH);
        s.put(&format!("{deep}base.pak"), &holding(&[("a.txt", b"one")]));
        assert!(Install::open(s.root()).is_ok());
    }

    #[test]
    fn files_are_numbered_in_order_of_path() {
        let s = Scratch::new("numbered");
        s.put(
            &format!("{PAKS}/base.pak"),
            &holding(&[("b.txt", b"bee"), ("a.txt", b"ay")]),
        );
        let install = Install::open(s.root()).unwrap();
        assert_eq!(install.len(), 2);
        assert!(!install.is_empty());
        assert_eq!(install.get(0).unwrap().file.path, "Game/Content/a.txt");
        assert_eq!(install.read(&install.get(1).unwrap()).unwrap(), b"bee");
        assert!(install.get(2).is_none());
        assert!(install.get(usize::MAX).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_folder_or_a_pak_is_not_followed() {
        let outside = Scratch::new("link-target");
        outside.put("Paks/base.pak", &holding(&[("a.txt", b"one")]));
        let s = Scratch::new("link");
        fs::create_dir_all(s.root().join("Game/Content")).unwrap();
        std::os::unix::fs::symlink(
            outside.root().join("Paks"),
            s.root().join("Game/Content/Paks"),
        )
        .unwrap();
        fs::create_dir_all(s.root().join("Other/Content/Paks")).unwrap();
        std::os::unix::fs::symlink(
            outside.root().join("Paks/base.pak"),
            s.root().join("Other/Content/Paks/linked.pak"),
        )
        .unwrap();
        std::os::unix::fs::symlink(
            outside.root().join("Paks/base.pak"),
            s.root().join("linked.pak"),
        )
        .unwrap();
        assert!(!is_install(s.root()));
        assert!(Install::open(s.root()).is_err());
    }

    // ── Opening one ─────────────────────────────────────────────────────

    #[test]
    fn lists_and_reads_the_files_of_every_pak() {
        let s = Scratch::new("open");
        s.put(
            &format!("{PAKS}/base.pak"),
            &holding(&[("b.txt", b"bee"), ("a.txt", b"ay")]),
        );
        s.put(
            "Engine/Plugins/Paks/more.pak",
            &holding(&[("c.txt", b"sea")]),
        );
        let install = Install::open(s.root()).unwrap();
        assert_eq!(
            install.pak_names(),
            ["Engine/Plugins/Paks/more.pak", "Game/Content/Paks/base.pak"]
        );
        assert_eq!(
            paths(&install),
            [
                "Game/Content/a.txt",
                "Game/Content/b.txt",
                "Game/Content/c.txt"
            ]
        );
        assert!(install.skipped().is_empty());
        let b = install.find("Game/Content/b.txt").unwrap();
        assert_eq!(install.pak_names()[b.pak], "Game/Content/Paks/base.pak");
        assert_eq!(install.read(&b).unwrap(), b"bee");
        assert_eq!(
            install.read_path("Game/Content/c.txt").unwrap().unwrap(),
            b"sea"
        );
        assert!(install.find("Game/Content/d.txt").is_none());
        assert!(install.find("").is_none());
        assert!(install.read_path("../b.txt").is_none());
    }

    #[test]
    fn a_patch_is_used_over_the_pak_it_patches() {
        let s = Scratch::new("patch");
        // By name alone the patch would come first.
        s.put(
            &format!("{PAKS}/zzz.pak"),
            &holding(&[("a.txt", b"old"), ("b.txt", b"kept")]),
        );
        s.put("Saved/aaa_1_P.pak", &holding(&[("a.txt", b"new")]));
        let install = Install::open(s.root()).unwrap();
        assert_eq!(
            paths(&install),
            ["Game/Content/a.txt", "Game/Content/b.txt"]
        );
        assert_eq!(
            install.read_path("Game/Content/a.txt").unwrap().unwrap(),
            b"new"
        );
        assert_eq!(
            install.read_path("Game/Content/b.txt").unwrap().unwrap(),
            b"kept"
        );
    }

    #[test]
    fn of_two_patches_the_later_number_is_used() {
        let s = Scratch::new("patches");
        s.put(&format!("{PAKS}/base.pak"), &holding(&[("a.txt", b"old")]));
        s.put("Saved/Game_999_P.pak", &holding(&[("a.txt", b"999")]));
        s.put("Saved/Game_1000_P.pak", &holding(&[("a.txt", b"1000")]));
        s.put("Saved/Game_998_p.PAK", &holding(&[("a.txt", b"998")]));
        let install = Install::open(s.root()).unwrap();
        assert_eq!(
            install.pak_names(),
            [
                "Game/Content/Paks/base.pak",
                "Saved/Game_998_p.PAK",
                "Saved/Game_999_P.pak",
                "Saved/Game_1000_P.pak"
            ]
        );
        assert_eq!(
            install.read_path("Game/Content/a.txt").unwrap().unwrap(),
            b"1000"
        );
    }

    #[test]
    fn a_pak_that_does_not_open_is_set_aside() {
        let s = Scratch::new("skip");
        s.put(&format!("{PAKS}/good.pak"), &holding(&[("a.txt", b"one")]));
        // A footer that is right and an index that is not.
        let mut broken = holding(&[("b.txt", b"two")]);
        let at = broken.len() - 300;
        broken[at..at + 40].fill(0xFF);
        s.put(&format!("{PAKS}/broken.pak"), &broken);
        let install = Install::open(s.root()).unwrap();
        assert_eq!(install.pak_names(), ["Game/Content/Paks/good.pak"]);
        assert_eq!(install.skipped().len(), 1);
        assert_eq!(install.skipped()[0].0, "Game/Content/Paks/broken.pak");
        assert_eq!(paths(&install), ["Game/Content/a.txt"]);
    }

    #[test]
    fn paks_and_files_past_the_limits_are_set_aside() {
        let s = Scratch::new("caps");
        s.put(&format!("{PAKS}/a.pak"), &holding(&[("a.txt", b"one")]));
        s.put(
            &format!("{PAKS}/b.pak"),
            &holding(&[("b.txt", b"two"), ("c.txt", b"three")]),
        );
        s.put(&format!("{PAKS}/c.pak"), &holding(&[("d.txt", b"four")]));
        let install = Install::open_capped(s.root(), 2, MAX_FILES).unwrap();
        assert_eq!(install.pak_names().len(), 2);
        assert_eq!(install.skipped().len(), 1);
        // Three files do not fit in two, so the second pak is left out and
        // the third, which fits, is used.
        let install = Install::open_capped(s.root(), MAX_PAKS, 2).unwrap();
        assert_eq!(
            paths(&install),
            ["Game/Content/a.txt", "Game/Content/d.txt"]
        );
        assert_eq!(install.skipped()[0].0, "Game/Content/Paks/b.pak");
        assert!(Install::open_capped(s.root(), 0, MAX_FILES).is_err());
    }

    #[test]
    fn a_file_of_a_pak_this_install_lacks_is_refused() {
        let s = Scratch::new("stray");
        s.put(&format!("{PAKS}/a.pak"), &holding(&[("a.txt", b"one")]));
        let install = Install::open(s.root()).unwrap();
        let a = install.find("Game/Content/a.txt").unwrap();
        let stray = InstallFile {
            pak: 5,
            file: a.file,
        };
        assert!(install.read(&stray).is_err());
    }

    /// Opens the install the folder `UNREAL_INSTALL` names.  Does nothing
    /// when it is not set.
    #[test]
    fn a_real_install_opens() {
        let Some(root) = std::env::var_os("UNREAL_INSTALL") else {
            return;
        };
        let root = PathBuf::from(root);
        assert!(is_install(&root));
        let install = Install::open(&root).unwrap();
        let files = install.files();
        println!(
            "{} paks, {} set aside, {} files",
            install.pak_names().len(),
            install.skipped().len(),
            files.len()
        );
        for (name, why) in install.skipped() {
            println!("  set aside {name}: {why}");
        }
        assert!(files.windows(2).all(|w| w[0].file.path < w[1].file.path));
        let package = files
            .iter()
            .find(|f| f.file.path.ends_with(".uasset"))
            .unwrap();
        assert!(install
            .read(package)
            .unwrap()
            .starts_with(&[0xC1, 0x83, 0x2A, 0x9E]));
    }
}
