//! The plain-English names for M2 animation ids.

use super::m2_anim_names::{anim_label, anim_name};

#[test]
fn well_known_ids_get_their_name() {
    assert_eq!(anim_name(0), Some("Stand"));
    assert_eq!(anim_name(4), Some("Walk"));
    assert_eq!(anim_name(5), Some("Run"));
    assert_eq!(anim_name(1), Some("Death"));
}

#[test]
fn an_unknown_id_has_no_name() {
    assert_eq!(anim_name(60000), None);
}

#[test]
fn a_label_reads_as_a_word_and_keeps_the_raw_id() {
    // Known: the word, with the exact id and variation in parentheses.
    assert_eq!(anim_label(5, 0), "Run (0005-00)");
    assert_eq!(anim_label(4, 1), "Walk (0004-01)");
}

#[test]
fn an_unknown_id_falls_back_to_the_raw_id() {
    // No word for it: the id-variation the game names the .anim file.
    assert_eq!(anim_label(60000, 0), "60000-00");
    assert_eq!(anim_label(1776, 2), "1776-02");
}

#[test]
fn the_ids_follow_the_game_list_past_forty() {
    // SwimIdle sits at 41, so every id after it is one further along than
    // a list that skips it.
    assert_eq!(anim_name(41), Some("SwimIdle"));
    assert_eq!(anim_name(42), Some("Swim"));
    assert_eq!(anim_name(50), Some("Loot"));
    assert_eq!(anim_name(127), Some("Birth"));
    assert_eq!(anim_name(148), Some("Open"));
}

#[test]
fn the_list_has_no_holes_up_to_its_last_id() {
    assert_eq!(anim_name(1775), Some("FlyEmoteTalkFrustrated"));
    assert_eq!(anim_name(1776), None);
    assert_eq!(anim_name(u16::MAX), None);
    for id in 0..1776 {
        let name = anim_name(id).unwrap_or_default();
        assert!(!name.is_empty(), "id {id} has no name");
        assert!(
            name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "id {id} has an odd name: {name}"
        );
    }
}
