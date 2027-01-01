//! Plain-English names for M2 animation ids.
//!
//! An M2 stores no string name for an animation, only a numeric id into
//! the game's `AnimationData` list (plus a variation index). This maps
//! each id to its word so an exported clip reads as `Run` instead of
//! `0005`. The words are the community list in [`super::m2_anim_names_table`];
//! an id past its end falls back to the raw id-variation that names the
//! `.anim` file.

use super::m2_anim_names_table::NAMES;

/// The plain word for an animation id, or `None` when the id is unknown.
pub fn anim_name(id: u16) -> Option<&'static str> {
    NAMES.get(usize::from(id)).copied()
}

/// A readable label for a clip: the word with the raw id-variation kept,
/// e.g. `Run (0005-00)`; or just the id-variation when the id has no word,
/// as the game names the `.anim` file.
pub fn anim_label(id: u16, variation: u16) -> String {
    let raw = format!("{id:04}-{variation:02}");
    match anim_name(id) {
        Some(word) => format!("{word} ({raw})"),
        None => raw,
    }
}
