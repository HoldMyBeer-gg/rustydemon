//! Help that appears when something is pointed at.
//!
//! Any viewer can use it: a name with what it means, or a value with what
//! it stands for.  The words come from the caller, for a file format from
//! [`crate::preview::glossary`].  Nothing is worked out until the pointer
//! is there.

use egui::{Response, RichText};

use super::theme::rd;

/// How wide a hint gets before its text wraps.
const WIDTH: f32 = 320.0;

/// Shows `title` and, under it, what `text` returns.  Without a text there
/// is no hint.
pub fn show<T: Into<String>>(
    on: Response,
    title: &str,
    text: impl FnOnce() -> Option<T>,
) -> Response {
    if !on.hovered() {
        return on;
    }
    match text() {
        Some(text) => on.on_hover_ui(|ui| body(ui, title, &text.into())),
        None => on,
    }
}

fn body(ui: &mut egui::Ui, title: &str, text: &str) {
    ui.set_max_width(WIDTH);
    ui.label(RichText::new(title).monospace().color(rd::RUNE_300));
    ui.label(text);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::a11y::testing::nodes;

    #[test]
    fn a_hint_says_the_name_and_what_it_means() {
        let words: Vec<_> = nodes(|ui| body(ui, "Variance", "How much it differs."))
            .iter()
            .filter_map(|n| n.value().or(n.label()).map(str::to_owned))
            .collect();
        for what in ["Variance", "How much it differs."] {
            assert!(words.iter().any(|w| w == what), "{what}: {words:?}");
        }
    }

    #[test]
    fn nothing_is_looked_up_until_it_is_pointed_at() {
        nodes(|ui| {
            let label = ui.label("x");
            show(label, "x", || -> Option<String> { panic!("looked up") });
        });
    }
}
