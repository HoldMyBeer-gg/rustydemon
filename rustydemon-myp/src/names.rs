//! The paths an install's own files name.
//!
//! The archives keep hashes, not paths.  Some of the files in them spell
//! paths out, and a path that hashes to a file the install holds is that
//! file's name:
//!
//! - Each kind of character art has a manifest, `index.xml`, an XML
//!   `<Assets>` list.  An `<Asset>` names its model in `<BaseFile>` and its
//!   attachments, materials and material overrides in `filename`
//!   attributes, all without the leading `/resources`.  `[bt]` in a name
//!   stands for each of the asset's `<Bodytype>`s and `[gen]` for the sex
//!   the file is cut for: `f`, `m` or `u`.
//! - A material (`.mat`) is XML too.  A texture input's `<value>` is the
//!   texture's path with backslashes, no leading slash and no `.dds`.
//!
//! Nothing here is trusted: a name is passed on only when it is a plain
//! path down from the root, and how many names a file yields is bounded.

use std::collections::BTreeSet;

use crate::{hash_path, Install};

#[cfg(test)]
#[path = "names_tests.rs"]
mod tests;

/// The longest path passed on.
pub const MAX_NAME_LEN: usize = 512;
/// The most names taken from one file.
pub const MAX_NAMES_PER_FILE: usize = 1_000_000;
/// The most names an install is asked for.
pub const MAX_NAMES: usize = 4_000_000;
/// The most body types one asset's names are spelled out for.
const MAX_BODY_TYPES: usize = 64;
/// The largest manifest read.  The game's run to a few megabytes.
const MAX_MANIFEST_SIZE: u32 = 64 << 20;
/// The largest material read.  The game's are a few kilobytes.
const MAX_MATERIAL_SIZE: u32 = 1 << 20;

/// The kinds of art that have a manifest.  One more manifest is known to
/// exist, of about four thousand assets that name few files; where it is
/// kept is not known.
pub const MANIFEST_SLOTS: &[&str] = &[
    "age",
    "boot",
    "bracer",
    "chest",
    "complexion",
    "creature",
    "eyecolor",
    "face",
    "facehair",
    "facepaint",
    "garmenthue",
    "hair",
    "haircolor",
    "hand",
    "head",
    "leg",
    "skincolor",
    "waist",
];

/// Where the manifest of one kind of art is kept.
pub fn manifest_path(slot: &str) -> String {
    format!("/resources/art/dynamic/{slot}/index.xml")
}

/// The text between each `open` and the `close` that follows it.  A piece
/// with no `close` before the next `open` is passed over.
fn between<'a>(text: &'a str, open: &'a str, close: &'a str) -> impl Iterator<Item = &'a str> {
    text.split(open)
        .skip(1)
        .filter_map(move |rest| rest.split_once(close).map(|(value, _)| value))
}

/// The path the game asks for, from a name as a file spells it.  `None`
/// unless it is a plain path down from the root.
fn resource_path(value: &str) -> Option<String> {
    let value = value.trim();
    if value.len() > MAX_NAME_LEN {
        return None;
    }
    let path = value.replace('\\', "/");
    let path = path.strip_prefix('/').unwrap_or(&path);
    let plain = |part: &str| {
        !part.is_empty()
            && part != "."
            && part != ".."
            && !part
                .chars()
                .any(|c| c.is_control() || matches!(c, ':' | '[' | ']' | '<' | '>' | '"'))
    };
    path.split('/')
        .all(plain)
        .then(|| format!("/resources/{}", path.to_ascii_lowercase()))
}

/// Whether a body type is a plain word, fit to stand in a file name.
fn is_word(word: &str) -> bool {
    (1..=32).contains(&word.len()) && word.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Add `path` unless `out` is full.  `false` once it is.
fn push(out: &mut Vec<String>, max: usize, path: Option<String>) -> bool {
    if out.len() >= max {
        return false;
    }
    out.extend(path);
    out.len() < max
}

/// Spell a manifest's name out for each body type and sex it stands for.
/// `false` once `out` is full.
fn expand(value: &str, types: &[&str], out: &mut Vec<String>, max: usize) -> bool {
    if value.len() > MAX_NAME_LEN {
        return true;
    }
    let spelled: Vec<String> = if value.contains("[bt]") {
        types.iter().map(|t| value.replace("[bt]", t)).collect()
    } else {
        vec![value.to_owned()]
    };
    for name in spelled {
        if !name.contains("[gen]") {
            if !push(out, max, resource_path(&name)) {
                return false;
            }
            continue;
        }
        for sex in ["f", "m", "u"] {
            if !push(out, max, resource_path(&name.replace("[gen]", sex))) {
                return false;
            }
        }
    }
    true
}

/// The paths a manifest names, as the game asks for them.
pub fn manifest_paths(text: &[u8]) -> Vec<String> {
    manifest_paths_capped(text, MAX_NAMES_PER_FILE)
}

/// [`manifest_paths`], stopping at `max` names.
pub(crate) fn manifest_paths_capped(text: &[u8], max: usize) -> Vec<String> {
    let text = String::from_utf8_lossy(text);
    let mut out = Vec::new();
    for asset in text.split("<Asset>").skip(1) {
        let types: Vec<&str> = between(asset, "<Bodytype>", "</Bodytype>")
            .map(str::trim)
            .filter(|t| is_word(t))
            .take(MAX_BODY_TYPES)
            .collect();
        let values =
            between(asset, "<BaseFile>", "</BaseFile>").chain(between(asset, "filename=\"", "\""));
        for value in values {
            if !expand(value, &types, &mut out, max) {
                return out;
            }
        }
    }
    out
}

/// The texture paths a material names, as the game asks for them.
pub fn material_paths(text: &[u8]) -> Vec<String> {
    material_paths_capped(text, MAX_NAMES_PER_FILE)
}

/// [`material_paths`], stopping at `max` names.
pub(crate) fn material_paths_capped(text: &[u8], max: usize) -> Vec<String> {
    let text = String::from_utf8_lossy(text);
    let mut out = Vec::new();
    for value in between(&text, "<value>", "</value>") {
        // A colour or a number is a value too; a texture's has a folder.
        if !value.contains(['/', '\\']) {
            continue;
        }
        let path = resource_path(value).map(|path| {
            let has_extension = path.rsplit('/').next().is_some_and(|f| f.contains('.'));
            if has_extension {
                path
            } else {
                format!("{path}.dds")
            }
        });
        if !push(&mut out, max, path) {
            break;
        }
    }
    out
}

impl Install {
    /// A file of at most `max` bytes, by the path the game asks for.
    fn read_small(&self, path: &str, max: u32) -> Option<Vec<u8>> {
        let file = self.find(hash_path(path))?;
        if file.entry.size > max {
            return None;
        }
        self.read(&file).ok()
    }

    /// The paths this install's manifests name, and the textures the
    /// materials among them name: sorted, each once.  A path is not
    /// promised to be held; ask [`Install::find`].
    pub fn known_paths(&self) -> Vec<String> {
        let mut known = BTreeSet::new();
        let add = |known: &mut BTreeSet<String>, paths: Vec<String>| {
            for path in paths {
                if known.len() >= MAX_NAMES {
                    return;
                }
                known.insert(path);
            }
        };
        for slot in MANIFEST_SLOTS {
            let path = manifest_path(slot);
            if let Some(data) = self.read_small(&path, MAX_MANIFEST_SIZE) {
                add(&mut known, vec![path]);
                add(&mut known, manifest_paths(&data));
            }
        }
        let materials: Vec<String> = known
            .iter()
            .filter(|path| path.ends_with(".mat"))
            .cloned()
            .collect();
        for material in materials {
            if let Some(data) = self.read_small(&material, MAX_MATERIAL_SIZE) {
                add(&mut known, material_paths(&data));
            }
        }
        known.into_iter().collect()
    }
}
