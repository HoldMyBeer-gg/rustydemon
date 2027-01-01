//! Which package of a StarCraft II or Heroes of the Storm install a file
//! belongs to.
//!
//! A file's path begins with the path of its package, and the longest
//! package path that does so is the one.  An install has thousands of
//! packages and hundreds of thousands of files, so the packages are kept
//! as a tree of their bytes and each file walks its own path once.

use std::collections::HashMap;

/// The packages of an install, ready to be matched against file paths.
pub(super) struct Packages {
    nodes: Vec<Node>,
}

/// One byte along a package path.
#[derive(Default)]
struct Node {
    /// The bytes that can follow, each with the node it leads to.
    next: Vec<(u8, usize)>,
    /// The package whose path ends here, if one does.
    package: Option<i32>,
}

impl Packages {
    /// The tree of `packages`, package number to path.  Of two packages
    /// with one path the lower number is kept.
    pub(super) fn new(packages: &HashMap<i32, String>) -> Self {
        let mut tree = Self {
            nodes: vec![Node::default()],
        };
        for (&key, path) in packages {
            let mut at = 0;
            for &byte in path.as_bytes() {
                at = tree.step_or_add(at, byte);
            }
            if let Some(node) = tree.nodes.get_mut(at) {
                node.package = Some(node.package.map_or(key, |kept| kept.min(key)));
            }
        }
        tree
    }

    /// The node `byte` leads to from node `at`.
    fn step(&self, at: usize, byte: u8) -> Option<usize> {
        self.nodes
            .get(at)?
            .next
            .iter()
            .find(|(b, _)| *b == byte)
            .map(|(_, to)| *to)
    }

    /// The node `byte` leads to from node `at`, made if it is not there.
    fn step_or_add(&mut self, at: usize, byte: u8) -> usize {
        if let Some(to) = self.step(at, byte) {
            return to;
        }
        let to = self.nodes.len();
        self.nodes.push(Node::default());
        if let Some(node) = self.nodes.get_mut(at) {
            node.next.push((byte, to));
        }
        to
    }

    /// The package with the longest path that `file_path` begins with
    /// and is longer than.  A package with an empty path is never it.
    pub(super) fn of(&self, file_path: &str) -> Option<i32> {
        let mut best = None;
        let mut at = 0;
        let mut bytes = file_path.as_bytes().iter().peekable();
        while let Some(&byte) = bytes.next() {
            let Some(to) = self.step(at, byte) else {
                break;
            };
            at = to;
            // A package is the file's only when the path goes on past it.
            if bytes.peek().is_some() {
                if let Some(package) = self.nodes.get(at).and_then(|n| n.package) {
                    best = Some(package);
                }
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The search this replaces: every package tried against the path.
    fn one_by_one(file_path: &str, packages: &HashMap<i32, String>) -> Option<i32> {
        let mut best: Option<(usize, i32)> = None;
        for (&key, path) in packages {
            let longer = best.is_none_or(|(len, _)| path.len() > len);
            let same = best.is_some_and(|(len, best_key)| path.len() == len && key < best_key);
            if !path.is_empty()
                && path.len() < file_path.len()
                && file_path.as_bytes().starts_with(path.as_bytes())
                && (longer || same)
            {
                best = Some((path.len(), key));
            }
        }
        best.map(|(_, key)| key)
    }

    fn packages(list: &[(i32, &str)]) -> HashMap<i32, String> {
        list.iter().map(|(k, p)| (*k, (*p).to_owned())).collect()
    }

    #[test]
    fn a_file_belongs_to_the_longest_package_its_path_begins_with() {
        let all = packages(&[
            (1, "mods/core.sc2mod"),
            (2, "mods/core.sc2mod/base.sc2assets"),
            (3, "mods/core.sc2mod/base.sc2data"),
            (4, "campaigns/liberty.sc2campaign/base.sc2assets"),
        ]);
        let tree = Packages::new(&all);
        assert_eq!(
            tree.of("mods/core.sc2mod/base.sc2assets/Assets/a.dds"),
            Some(2)
        );
        assert_eq!(tree.of("mods/core.sc2mod/base.sc2data/x.xml"), Some(3));
        assert_eq!(tree.of("mods/core.sc2mod/readme.txt"), Some(1));
        assert_eq!(
            tree.of("campaigns/liberty.sc2campaign/base.sc2assets/m.m3"),
            Some(4)
        );
        assert_eq!(tree.of("mods/other.sc2mod/x"), None);
        assert_eq!(tree.of(""), None);
    }

    #[test]
    fn a_path_that_is_only_a_package_is_not_in_it() {
        let tree = Packages::new(&packages(&[(1, "mods/a"), (2, "mods/a/b")]));
        // The path has to be longer than the package's.
        assert_eq!(tree.of("mods/a"), None);
        assert_eq!(tree.of("mods/a/b"), Some(1));
        assert_eq!(tree.of("mods/a/b/"), Some(2));
        // As before, the cut need not fall on a separator.
        assert_eq!(tree.of("mods/ab"), Some(1));
    }

    #[test]
    fn letter_case_counts() {
        let tree = Packages::new(&packages(&[(1, "Mods/A")]));
        assert_eq!(tree.of("Mods/A/x"), Some(1));
        assert_eq!(tree.of("mods/a/x"), None);
    }

    #[test]
    fn an_empty_package_path_matches_nothing_and_no_packages_match_nothing() {
        assert_eq!(Packages::new(&packages(&[(1, "")])).of("a/b"), None);
        assert_eq!(Packages::new(&HashMap::new()).of("a/b"), None);
        assert_eq!(
            Packages::new(&packages(&[(1, ""), (2, "a")])).of("a/b"),
            Some(2)
        );
    }

    #[test]
    fn of_two_packages_with_one_path_the_lower_number_is_kept() {
        let tree = Packages::new(&packages(&[(9, "a/b"), (4, "a/b"), (7, "a/b")]));
        assert_eq!(tree.of("a/b/c"), Some(4));
    }

    #[test]
    fn paths_of_wide_characters_are_matched_by_their_bytes() {
        let tree = Packages::new(&packages(&[(1, "m\u{e9}"), (2, "\u{4e2d}\u{6587}/x")]));
        assert_eq!(tree.of("m\u{e9}/a"), Some(1));
        assert_eq!(tree.of("\u{4e2d}\u{6587}/x/y"), Some(2));
        // One byte short of a character is no match and no panic.
        assert_eq!(tree.of("m"), None);
        assert_eq!(tree.of("\u{e9}abc"), None);
    }

    #[test]
    fn the_tree_answers_as_trying_every_package_does() {
        // Paths made from a few short pieces, so that many share a start.
        let pieces = ["a", "ab", "b", "a/b", "/", "mods", ".sc2", "\u{e9}"];
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let mut made = |parts: u64| -> String {
            (0..parts)
                .map(|_| pieces[(next() % pieces.len() as u64) as usize])
                .collect()
        };
        let mut all = HashMap::new();
        for key in 0..300 {
            let parts = 1 + (key as u64 % 5);
            all.insert(key, made(parts));
        }
        let tree = Packages::new(&all);
        for n in 0..3_000u64 {
            let path = made(1 + n % 8);
            assert_eq!(tree.of(&path), one_by_one(&path, &all), "{path:?}");
        }
    }

    #[test]
    fn many_packages_and_files_are_matched_quickly() {
        let all: HashMap<i32, String> = (0..6_000)
            .map(|n| (n, format!("mods/pack{n}.sc2mod/base.sc2assets")))
            .collect();
        let tree = Packages::new(&all);
        let started = std::time::Instant::now();
        let mut found = 0usize;
        for n in 0..200_000usize {
            let path = format!(
                "mods/pack{}.sc2mod/base.sc2assets/Assets/Textures/t{n}.dds",
                n % 6_000
            );
            found += usize::from(tree.of(&path) == Some((n % 6_000) as i32));
        }
        assert_eq!(found, 200_000);
        assert!(started.elapsed().as_secs() < 10, "{:?}", started.elapsed());
    }
}
