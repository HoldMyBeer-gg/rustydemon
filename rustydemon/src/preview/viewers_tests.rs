use rustydemon_lib::GameType;

use super::{registry, viewers_for};

/// Every viewer's name, in the registry's order.
fn plugin_names() -> Vec<String> {
    registry().iter().map(|p| p.name().to_owned()).collect()
}

fn names(game: Option<GameType>) -> Vec<String> {
    viewers_for(game)
        .into_iter()
        .map(|(_, name)| name)
        .collect()
}

fn has(list: &[String], name: &str) -> bool {
    list.iter().any(|n| n == name)
}

#[test]
fn a_frostbite_game_lists_its_own_viewers_and_the_general_ones() {
    let list = names(Some(GameType::DragonAgeInquisition));
    for wanted in [
        "Frostbite texture",
        "Frostbite mesh",
        ".dds texture",
        "audio",
        "text",
    ] {
        assert!(has(&list, wanted), "{wanted} is missing from {list:?}");
    }
    for other in [
        ".blp texture",
        ".m2 (WoW model)",
        "Diablo III texture",
        ".tex (D4 BC texture)",
        "Messiah mesh (Diablo Immortal)",
    ] {
        assert!(!has(&list, other), "{other} is listed in {list:?}");
    }
}

#[test]
fn a_blizzard_game_lists_every_blizzard_viewer_and_no_other_engine() {
    // A format of one Blizzard game can turn up in another, so they are
    // offered together.
    for game in [GameType::WorldOfWarcraft, GameType::DiabloIV] {
        let list = names(Some(game));
        for wanted in [
            ".blp texture",
            ".m2 (WoW model)",
            "Diablo III texture",
            ".tex (D4 BC texture)",
            ".dds texture",
            "text",
        ] {
            assert!(has(&list, wanted), "{wanted} is missing from {list:?}");
        }
        for other in ["Frostbite mesh", "Messiah texture (Diablo Immortal)"] {
            assert!(!has(&list, other), "{other} is listed in {list:?}");
        }
    }
}

#[test]
fn diablo_immortal_lists_its_own_viewers_and_the_general_ones() {
    let list = names(Some(GameType::Anbs));
    assert!(has(&list, "Messiah mesh (Diablo Immortal)"), "{list:?}");
    assert!(has(&list, "Messiah texture (Diablo Immortal)"), "{list:?}");
    assert!(has(&list, "text"), "{list:?}");
    assert!(!has(&list, ".blp texture"), "{list:?}");
    assert!(!has(&list, "Frostbite mesh"), "{list:?}");
}

#[test]
fn with_no_game_open_every_viewer_is_listed() {
    assert_eq!(names(None), plugin_names());
}

#[test]
fn a_listed_viewer_keeps_its_place_in_the_registry() {
    let all = plugin_names();
    let list = viewers_for(Some(GameType::DragonAgeInquisition));
    assert!(list.len() < all.len());
    for (at, name) in list {
        assert_eq!(all[at], name);
    }
}
