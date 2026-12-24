use std::{
    fs,
    path::{Path, PathBuf},
};

use super::*;
use crate::fixture::{archive, made, text, three_files};
use crate::MAX_FILES;

/// A folder under the system's temporary one, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "rustydemon-myp-install-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("Assets")).unwrap();
        Scratch(dir)
    }

    fn root(&self) -> &Path {
        &self.0
    }

    fn put(&self, name: &str, bytes: &[u8]) {
        fs::write(self.0.join("Assets").join(name), bytes).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn one_file(hash: u64, body: &[u8]) -> Vec<u8> {
    archive(&[made(hash, body, body.len(), 0)], 1000)
}

// ── Telling an install from any other folder ────────────────────────────────

#[test]
fn a_folder_with_an_archive_under_assets_is_an_install() {
    let s = Scratch::new("is");
    s.put("swtor_main_gfx_1.tor", &three_files());
    assert!(is_install(s.root()));
}

#[test]
fn a_folder_without_archives_is_not_an_install() {
    let s = Scratch::new("isnt");
    assert!(!is_install(s.root()), "an empty Assets folder");
    s.put("readme.txt", b"MYP\0 in a file of another name");
    assert!(!is_install(s.root()), "no .tor file");
    s.put("fake.tor", b"GAWB is some other kind of file altogether");
    assert!(!is_install(s.root()), "a .tor that is not an archive");
    s.put("short.tor", b"MY");
    s.put("empty.tor", b"");
    assert!(!is_install(s.root()), "short and empty .tor files");
    assert!(!is_install(&s.root().join("absent")), "no such folder");
}

#[test]
fn assets_that_is_a_file_is_not_an_install() {
    let s = Scratch::new("assets-file");
    fs::remove_dir_all(s.root().join("Assets")).unwrap();
    fs::write(s.root().join("Assets"), three_files()).unwrap();
    assert!(!is_install(s.root()));
    assert!(matches!(
        Install::open(s.root()),
        Err(MypError::NotAnInstall(_))
    ));
}

#[test]
fn a_folder_named_like_an_archive_is_passed_over() {
    let s = Scratch::new("dir-tor");
    fs::create_dir_all(s.root().join("Assets/folder.tor")).unwrap();
    assert!(!is_install(s.root()));
    s.put("real.tor", &three_files());
    let install = Install::open(s.root()).expect("an install");
    assert_eq!(install.archive_names(), ["real"]);
    assert!(install.skipped().is_empty());
}

// ── Opening one ─────────────────────────────────────────────────────────────

#[test]
fn a_folder_that_is_not_an_install_does_not_open() {
    let s = Scratch::new("not");
    assert!(matches!(
        Install::open(s.root()),
        Err(MypError::NotAnInstall(_))
    ));
    s.put("fake.tor", b"GAWB is some other kind of file altogether");
    assert!(matches!(
        Install::open(s.root()),
        Err(MypError::NotAnInstall(_))
    ));
    assert!(matches!(
        Install::open(s.root().join("absent")),
        Err(MypError::NotAnInstall(_))
    ));
}

#[test]
fn an_install_lists_the_files_of_every_archive() {
    let s = Scratch::new("lists");
    s.put("b_second.tor", &one_file(0x44, b"from the second"));
    s.put("a_first.tor", &three_files());
    let install = Install::open(s.root()).expect("an install");
    assert_eq!(install.archive_names(), ["a_first", "b_second"]);
    let files = install.files();
    let listed: Vec<(usize, u64)> = files.iter().map(|f| (f.archive, f.entry.hash)).collect();
    assert_eq!(listed, [(0, 0x11), (0, 0x22), (0, 0x33), (1, 0x44)]);
    assert_eq!(install.read(&files[0]).expect("zstd"), text());
    assert_eq!(install.read(&files[3]).expect("stored"), b"from the second");
}

#[test]
fn a_file_is_found_by_the_hash_of_its_path_in_any_archive() {
    let s = Scratch::new("finds");
    let path = "/resources/art/dynamic/hair/model/hair_bfn_lana_a01.gr2";
    s.put("a.tor", &three_files());
    s.put("b.tor", &one_file(crate::hash_path(path), b"GAWB"));
    let install = Install::open(s.root()).expect("an install");
    let found = install.find(crate::hash_path(path)).expect("listed");
    assert_eq!(found.archive, 1);
    assert_eq!(install.read(&found).expect("reads"), b"GAWB");
    assert_eq!(
        install.read_path(path).expect("held").expect("reads"),
        b"GAWB"
    );
    assert!(install.find(0xdead).is_none());
    assert!(install.read_path("/resources/absent.gr2").is_none());
}

/// Which copy the game prefers is not known.  This reader takes the one in
/// the archive that sorts last by name, every time.
#[test]
fn a_file_held_twice_is_read_from_the_archive_that_sorts_last() {
    let s = Scratch::new("twice");
    s.put("a.tor", &one_file(0x77, b"older"));
    s.put("b.tor", &one_file(0x77, b"newer"));
    let install = Install::open(s.root()).expect("an install");
    let found = install.find(0x77).expect("listed");
    assert_eq!(install.read(&found).expect("reads"), b"newer");
    assert_eq!(install.files().len(), 2, "both copies stay listed");
}

// ── Damage ──────────────────────────────────────────────────────────────────

#[test]
fn a_broken_archive_is_set_aside_and_the_rest_open() {
    let s = Scratch::new("broken");
    s.put("good.tor", &three_files());
    let mut cut = three_files();
    cut.truncate(cut.len() - 20);
    s.put("cut.tor", &cut);
    s.put("other.tor", b"GAWB is some other kind of file altogether");
    s.put("empty.tor", b"");
    let install = Install::open(s.root()).expect("the good archive is enough");
    assert_eq!(install.archive_names(), ["good"]);
    let skipped: Vec<&str> = install.skipped().iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(skipped, ["cut", "empty", "other"]);
    assert_eq!(install.files().len(), 3);
}

#[test]
fn more_archives_than_the_cap_are_set_aside() {
    let s = Scratch::new("cap");
    s.put("a.tor", &one_file(1, b"a"));
    s.put("b.tor", &one_file(2, b"b"));
    s.put("c.tor", &one_file(3, b"c"));
    let install = Install::open_capped(s.root(), 2, MAX_FILES).expect("an install");
    assert_eq!(install.archive_names(), ["a", "b"]);
    assert_eq!(install.skipped().len(), 1);
    assert_eq!(install.skipped()[0].0, "c");
}

#[test]
fn more_files_than_the_cap_are_set_aside() {
    let s = Scratch::new("file-cap");
    s.put("a.tor", &three_files());
    s.put("b.tor", &one_file(0x44, b"one more"));
    let install = Install::open_capped(s.root(), MAX_ARCHIVES, 3).expect("an install");
    assert_eq!(install.archive_names(), ["a"]);
    assert_eq!(install.skipped()[0].0, "b");
    assert_eq!(install.files().len(), 3);
}

#[test]
fn reading_a_file_no_archive_holds_is_an_error() {
    let s = Scratch::new("outside");
    s.put("a.tor", &three_files());
    let install = Install::open(s.root()).expect("an install");
    let mut file = install.files()[0];
    file.archive = 9;
    assert!(matches!(install.read(&file), Err(MypError::Malformed(_))));
    let mut file = install.files()[0];
    file.entry.offset = u64::MAX - 2;
    assert!(install.read(&file).is_err());
}

/// With `SWTOR_ASSETS` set to an install's `Assets` folder, open the whole
/// install.  Skipped otherwise: the project ships no game files.
#[test]
#[ignore = "needs an install: set SWTOR_ASSETS"]
fn a_real_install_opens_whole() {
    let Ok(dir) = std::env::var("SWTOR_ASSETS") else {
        return;
    };
    let root = Path::new(&dir).parent().expect("Assets has a parent");
    assert!(is_install(root));
    let install = Install::open(root).expect("the install");
    assert!(install.archive_names().len() > 50);
    assert!(install.skipped().is_empty(), "{:?}", install.skipped());
    assert!(install.files().len() > 500_000);
    let bytes = install
        .read_path("/resources/art/dynamic/hair/model/hair_bfn_lana_a01.gr2")
        .expect("the model is held")
        .expect("it unpacks");
    assert_eq!(bytes.get(..4), Some(&b"GAWB"[..]));
}
