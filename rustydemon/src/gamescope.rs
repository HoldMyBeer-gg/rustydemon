//! SteamOS Game Mode runs apps inside gamescope, which draws no window
//! chrome: a window that opens at its default size can't be maximised by
//! hand, and stays a small box in the middle of the screen. Detect it so
//! the windows fill the screen themselves.

/// Whether we're running inside gamescope (SteamOS Game Mode, or gamescope
/// nested on a desktop). `env` reads an environment variable.
pub fn under_gamescope(env: impl Fn(&str) -> Option<String>) -> bool {
    let desktop = env("XDG_CURRENT_DESKTOP").unwrap_or_default();
    desktop
        .split(':')
        .any(|d| d.eq_ignore_ascii_case("gamescope"))
        || env("GAMESCOPE_WAYLAND_DISPLAY").is_some_and(|v| !v.is_empty())
}

/// Whether this process is running inside gamescope.
pub fn here() -> bool {
    under_gamescope(|k| std::env::var(k).ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |k| map.get(k).cloned()
    }

    /// Under gamescope both windows fill the screen; on a desktop they
    /// open at their usual size.
    #[test]
    fn under_gamescope_the_windows_fill_the_screen() {
        assert_eq!(crate::viewport(true).fullscreen, Some(true));
        assert_ne!(crate::viewport(false).fullscreen, Some(true));
        assert!(crate::viewport(false).inner_size.is_some());
        let model = crate::ui::model_window::builder(true);
        assert_eq!(model.fullscreen, Some(true));
        let table = crate::ui::table::builder(true);
        assert_eq!(table.fullscreen, Some(true));
        assert_ne!(
            crate::ui::model_window::builder(false).fullscreen,
            Some(true)
        );
    }

    #[test]
    fn steam_deck_game_mode_is_detected() {
        // As captured from a Steam Deck launching an app in Game Mode.
        assert!(under_gamescope(env(&[
            ("XDG_CURRENT_DESKTOP", "gamescope"),
            ("GAMESCOPE_WAYLAND_DISPLAY", "gamescope-0"),
            ("SteamDeck", "1"),
        ])));
    }

    #[test]
    fn either_signal_is_enough() {
        assert!(under_gamescope(env(&[(
            "XDG_CURRENT_DESKTOP",
            "gamescope"
        )])));
        assert!(under_gamescope(env(&[(
            "XDG_CURRENT_DESKTOP",
            "KDE:gamescope"
        )])));
        assert!(under_gamescope(env(&[(
            "GAMESCOPE_WAYLAND_DISPLAY",
            "gamescope-0"
        )])));
    }

    #[test]
    fn desktop_mode_and_other_desktops_are_not() {
        // Deck Desktop Mode is Plasma; SteamDeck=1 alone doesn't mean gamescope.
        assert!(!under_gamescope(env(&[
            ("XDG_CURRENT_DESKTOP", "KDE"),
            ("SteamDeck", "1")
        ])));
        assert!(!under_gamescope(env(&[("XDG_CURRENT_DESKTOP", "GNOME")])));
        assert!(!under_gamescope(env(&[("GAMESCOPE_WAYLAND_DISPLAY", "")])));
        assert!(!under_gamescope(env(&[])));
    }
}
