//! Where an archive's file may be written when it is exported.

use std::path::PathBuf;

/// The path to write `name` at, below the folder the user chose.
///
/// `name` comes from the archive, so it is not trusted.
///
/// Only plain folder and file names are kept. A step upwards, a drive, a
/// leading separator or an empty step is dropped, so the result is always
/// relative and never climbs. `None` when nothing is left.
pub fn export_path(name: &str) -> Option<PathBuf> {
    let mut path = PathBuf::new();
    for step in name.split(['/', '\\']) {
        if step.is_empty() || step == "." || step == ".." {
            continue;
        }
        // A colon is a drive or a stream on Windows; NUL ends a C path.
        if step.contains([':', '\0']) {
            continue;
        }
        path.push(step);
    }
    (!path.as_os_str().is_empty()).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::export_path;
    use std::path::{Component, Path, PathBuf};

    fn at(name: &str) -> Option<PathBuf> {
        export_path(name)
    }

    #[test]
    fn an_ordinary_name_keeps_its_folders() {
        assert_eq!(
            at("world/maps/azeroth.wdt"),
            Some(PathBuf::from("world").join("maps").join("azeroth.wdt"))
        );
        assert_eq!(
            at("World\\Maps\\Azeroth.wdt"),
            Some(PathBuf::from("World").join("Maps").join("Azeroth.wdt"))
        );
    }

    #[test]
    fn a_name_that_climbs_out_stays_inside() {
        assert_eq!(at("../../.bashrc"), Some(PathBuf::from(".bashrc")));
        assert_eq!(at("a/../../b"), Some(PathBuf::from("a").join("b")));
        assert_eq!(at("..\\..\\x.txt"), Some(PathBuf::from("x.txt")));
    }

    #[test]
    fn an_absolute_name_is_made_relative() {
        assert_eq!(
            at("/home/deck/.bashrc"),
            Some(PathBuf::from("home").join("deck").join(".bashrc"))
        );
        assert_eq!(
            at("C:\\Users\\x\\y.txt"),
            Some(PathBuf::from("Users").join("x").join("y.txt"))
        );
        assert_eq!(
            at("\\\\server\\share\\y.txt"),
            Some(PathBuf::from("server").join("share").join("y.txt"))
        );
    }

    #[test]
    fn a_name_with_nothing_left_has_no_path() {
        for name in ["", "/", "..", "../..", "./.", "C:", "\\"] {
            assert_eq!(at(name), None, "{name:?}");
        }
    }

    #[test]
    fn no_name_leaves_the_chosen_folder() {
        let chosen = Path::new("/chosen/folder");
        for name in [
            "../../etc/passwd",
            "/etc/passwd",
            "a/b/../../../../c",
            "C:\\Windows\\x",
            "..\\..\\..\\x",
            "a/./b",
            "a\0b/../c",
            "D:evil",
        ] {
            let Some(rel) = at(name) else { continue };
            assert!(rel.is_relative(), "{name:?} gave {rel:?}");
            assert!(
                rel.components().all(|c| matches!(c, Component::Normal(_))),
                "{name:?} gave {rel:?}"
            );
            assert!(
                chosen.join(&rel).starts_with(chosen),
                "{name:?} gave {rel:?}"
            );
        }
    }
}
