//! RustyDemon design-system → egui mapping.
//!
//! Translates the tokens in `RustyDemon Design System/colors_and_type.css`
//! into a single `apply(ctx)` call.  Cold gunmetal surfaces, rune-blue for
//! technical data, ember fills for selection / focus / active state.
//!
//! Fonts: bundled OFL faces baked into the binary via `include_bytes!`:
//! Cinzel Decorative for engraved mastheads, Inter for body/UI, JetBrains
//! Mono for hashes/hex. OpenDyslexic Regular/Bold ship as the a11y
//! alternate the design system explicitly calls for; toggle via
//! View → Dyslexia-friendly type, which calls `set_fonts(ctx, true)`.

use egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, Style,
    TextStyle, Visuals,
};
use std::sync::Arc;

// ── Bundled font data (baked into the binary) ──────────────────────────────
// All four faces are OFL-licensed; safe to ship with this AGPL/FOSS tool.
const FONT_INTER: &[u8] = include_bytes!("../../assets/fonts/Inter-Regular.ttf");
const FONT_JETBRAINS: &[u8] = include_bytes!("../../assets/fonts/JetBrainsMono-Regular.ttf");
const FONT_CINZEL: &[u8] = include_bytes!("../../assets/fonts/CinzelDecorative-Bold.ttf");
const FONT_DYSLEXIA_REG: &[u8] = include_bytes!("../../assets/fonts/OpenDyslexic-Regular.otf");
const FONT_DYSLEXIA_BOLD: &[u8] = include_bytes!("../../assets/fonts/OpenDyslexic-Bold.otf");

/// Custom font family used by `engraved()` / `section_label()`. Cinzel
/// Decorative, the medieval-Roman display face from the design system.
fn display_family() -> FontFamily {
    FontFamily::Name(Arc::from("display"))
}

/// RustyDemon design tokens, transcribed from
/// `RustyDemon Design System/colors_and_type.css`.  Keep in sync if the
/// design system changes: token names match the CSS custom properties.
#[allow(dead_code)]
pub mod rd {
    use egui::Color32;

    // ── Frost / steel (cold neutrals) ───────────────────────────────
    pub const FROST_000: Color32 = Color32::from_rgb(0x05, 0x08, 0x0c);
    pub const FROST_050: Color32 = Color32::from_rgb(0x0a, 0x0e, 0x14);
    pub const FROST_100: Color32 = Color32::from_rgb(0x10, 0x16, 0x1f);
    pub const FROST_150: Color32 = Color32::from_rgb(0x13, 0x1a, 0x24);
    pub const FROST_200: Color32 = Color32::from_rgb(0x16, 0x1d, 0x28);
    pub const FROST_300: Color32 = Color32::from_rgb(0x1d, 0x26, 0x33);
    pub const FROST_400: Color32 = Color32::from_rgb(0x2a, 0x35, 0x42);
    pub const FROST_500: Color32 = Color32::from_rgb(0x3a, 0x47, 0x57);
    pub const FROST_600: Color32 = Color32::from_rgb(0x5a, 0x6a, 0x7e);
    pub const FROST_700: Color32 = Color32::from_rgb(0x8a, 0x9a, 0xaf);
    pub const FROST_800: Color32 = Color32::from_rgb(0xc2, 0xcb, 0xd6);
    pub const FROST_900: Color32 = Color32::from_rgb(0xe6, 0xec, 0xf3);

    // ── Rune-blue (cold accent: technical data) ────────────────────
    pub const RUNE_300: Color32 = Color32::from_rgb(0x6f, 0xc8, 0xff);
    pub const RUNE_400: Color32 = Color32::from_rgb(0x3a, 0xa7, 0xff);
    pub const RUNE_500: Color32 = Color32::from_rgb(0x1d, 0x8e, 0xe8);

    // ── Ember / rust (brand heart) ──────────────────────────────────
    pub const EMBER_400: Color32 = Color32::from_rgb(0xa8, 0x40, 0x0f);
    pub const EMBER_500: Color32 = Color32::from_rgb(0xd8, 0x5a, 0x12);
    pub const EMBER_600: Color32 = Color32::from_rgb(0xf0, 0x78, 0x20);
    pub const EMBER_700: Color32 = Color32::from_rgb(0xff, 0xa0, 0x48);
    pub const EMBER_800: Color32 = Color32::from_rgb(0xff, 0xd2, 0x8a);
    pub const FG_ON_EMBER: Color32 = Color32::from_rgb(0x1a, 0x0a, 0x04);

    // ── Semantic aliases ────────────────────────────────────────────
    pub const BG_APP: Color32 = FROST_050;
    pub const BG_PANEL: Color32 = FROST_100;
    pub const BG_RAISED: Color32 = FROST_200;
    pub const BG_HOVER: Color32 = FROST_300;
    pub const BG_INSET: Color32 = FROST_000;

    pub const FG_PRIMARY: Color32 = FROST_900;
    pub const FG_SECONDARY: Color32 = FROST_700;
    pub const FG_MUTED: Color32 = FROST_600;

    pub const BORDER_SUBTLE: Color32 = FROST_300;
    pub const BORDER_DEFAULT: Color32 = FROST_400;
    pub const BORDER_STRONG: Color32 = FROST_500;

    pub const DANGER: Color32 = Color32::from_rgb(0xd0, 0x45, 0x3d);
    pub const WARNING: Color32 = Color32::from_rgb(0xe2, 0xa4, 0x3a);
    pub const SUCCESS: Color32 = Color32::from_rgb(0x4a, 0xa5, 0x64);
}

/// Install the bundled design-system fonts on `ctx`.
///
/// `dyslexia_friendly = false` (default): Inter for body/UI, JetBrains
/// Mono for hashes/hex, Cinzel Decorative as a custom `display` family
/// for engraved mastheads.
///
/// `dyslexia_friendly = true`: swaps Inter and JetBrains Mono out for
/// OpenDyslexic Regular / Bold: the a11y alternate the design system
/// ships specifically for this toggle. Cinzel stays put (the engraved
/// look is brand identity, not body type).
///
/// Safe to call any time; egui re-shapes affected text on the next frame.
pub fn set_fonts(ctx: &Context, dyslexia_friendly: bool) {
    let mut fonts = FontDefinitions::default();

    fonts.font_data.insert(
        "rd_cinzel".into(),
        Arc::new(FontData::from_static(FONT_CINZEL)),
    );

    if dyslexia_friendly {
        fonts.font_data.insert(
            "rd_proportional".into(),
            Arc::new(FontData::from_static(FONT_DYSLEXIA_REG)),
        );
        fonts.font_data.insert(
            "rd_monospace".into(),
            Arc::new(FontData::from_static(FONT_DYSLEXIA_BOLD)),
        );
    } else {
        fonts.font_data.insert(
            "rd_proportional".into(),
            Arc::new(FontData::from_static(FONT_INTER)),
        );
        fonts.font_data.insert(
            "rd_monospace".into(),
            Arc::new(FontData::from_static(FONT_JETBRAINS)),
        );
    }

    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "rd_proportional".into());
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .insert(0, "rd_monospace".into());
    fonts
        .families
        .insert(display_family(), vec!["rd_cinzel".into()]);

    ctx.set_fonts(fonts);
}

/// Install the RustyDemon visual theme on `ctx`.  Safe to call once at
/// startup: takes immediate effect and persists across frames.
pub fn apply(ctx: &Context) {
    // The palette is dark only. Left to follow the desktop, egui swaps
    // in its own light style on a light desktop and none of this applies.
    ctx.set_theme(egui::ThemePreference::Dark);

    set_fonts(ctx, false);
    let mut visuals = Visuals::dark();

    visuals.dark_mode = true;
    visuals.override_text_color = Some(rd::FG_PRIMARY);
    visuals.panel_fill = rd::BG_PANEL;
    visuals.window_fill = rd::BG_PANEL;
    visuals.faint_bg_color = rd::BG_RAISED;
    visuals.extreme_bg_color = rd::BG_INSET;
    visuals.code_bg_color = rd::BG_INSET;
    visuals.warn_fg_color = rd::WARNING;
    visuals.error_fg_color = rd::DANGER;
    visuals.hyperlink_color = rd::RUNE_400;

    // Forge-colored selection, never OS blue.  Premultiplied so the
    // fill reads as a warm tint rather than an opaque slab over text.
    visuals.selection.bg_fill = Color32::from_rgba_premultiplied(0x6e, 0x2e, 0x09, 0x80);
    visuals.selection.stroke = Stroke::new(1.0_f32, rd::EMBER_600);

    // Radii: 4px for controls, 6px for windows/menus.  The design
    // system reserves 10px+ for major panels: egui panels ignore
    // Rounding entirely, so the effective ceiling is 6px here.
    let r_sm = CornerRadius::same(4);
    let r_md = CornerRadius::same(6);

    // Non-interactive surfaces (separators, labels, frames).
    visuals.widgets.noninteractive.bg_fill = rd::BG_PANEL;
    visuals.widgets.noninteractive.weak_bg_fill = rd::BG_PANEL;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, rd::BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, rd::FG_SECONDARY);
    visuals.widgets.noninteractive.corner_radius = r_sm;
    visuals.widgets.noninteractive.expansion = 0.0;

    // Inactive / default interactive (buttons at rest).
    visuals.widgets.inactive.bg_fill = rd::BG_RAISED;
    visuals.widgets.inactive.weak_bg_fill = rd::BG_RAISED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, rd::BORDER_DEFAULT);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, rd::FG_PRIMARY);
    visuals.widgets.inactive.corner_radius = r_sm;
    visuals.widgets.inactive.expansion = 0.0;

    // Hover: ember border takes over, and the glow IS the affordance.
    visuals.widgets.hovered.bg_fill = rd::BG_HOVER;
    visuals.widgets.hovered.weak_bg_fill = rd::BG_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.5_f32, rd::EMBER_600);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, rd::FG_PRIMARY);
    visuals.widgets.hovered.corner_radius = r_sm;
    visuals.widgets.hovered.expansion = 1.0;

    // Active / pressed: ember fill + near-black text.
    visuals.widgets.active.bg_fill = rd::EMBER_500;
    visuals.widgets.active.weak_bg_fill = rd::EMBER_500;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, rd::EMBER_600);
    visuals.widgets.active.fg_stroke = Stroke::new(1.5_f32, rd::FG_ON_EMBER);
    visuals.widgets.active.corner_radius = r_sm;
    visuals.widgets.active.expansion = 0.0;

    // Open (combobox, collapsing header unfolded).
    visuals.widgets.open.bg_fill = rd::BG_HOVER;
    visuals.widgets.open.weak_bg_fill = rd::BG_HOVER;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, rd::BORDER_STRONG);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, rd::FG_PRIMARY);
    visuals.widgets.open.corner_radius = r_sm;
    visuals.widgets.open.expansion = 0.0;

    // Windows, menus, popovers.
    visuals.window_corner_radius = r_md;
    visuals.menu_corner_radius = r_sm;
    visuals.window_stroke = Stroke::new(1.0_f32, rd::BORDER_DEFAULT);
    visuals.window_shadow.color = Color32::from_rgba_premultiplied(0, 0, 0, 160);
    visuals.popup_shadow.color = Color32::from_rgba_premultiplied(0, 0, 0, 160);

    visuals.slider_trailing_fill = true;
    visuals.striped = false;
    visuals.indent_has_left_vline = false;

    ctx.set_visuals(visuals);

    // Type scale (px sizes from the design system: 11/13/14/16/20).
    let mut style: Style = (*ctx.global_style()).clone();
    use egui::FontFamily::{Monospace, Proportional};
    style
        .text_styles
        .insert(TextStyle::Heading, FontId::new(20.0, Proportional));
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(14.0, Proportional));
    style
        .text_styles
        .insert(TextStyle::Button, FontId::new(13.0, Proportional));
    style
        .text_styles
        .insert(TextStyle::Small, FontId::new(11.0, Proportional));
    style
        .text_styles
        .insert(TextStyle::Monospace, FontId::new(13.0, Monospace));

    // 4-px spacing grid, tighter than egui's defaults.
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    style.spacing.button_padding = egui::vec2(8.0, 4.0);
    style.spacing.menu_margin = egui::Margin::same(6);

    ctx.set_global_style(style);
}

/// Format a section masthead as ENGRAVED UPPERCASE with wide tracking:
/// the design system reserves this for brand/masthead moments.  egui
/// doesn't support CSS letter-spacing; we approximate by spacing the
/// chars with thin U+2009 gaps.
pub fn engraved(text: &str) -> egui::RichText {
    let spaced: String = text
        .to_uppercase()
        .chars()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join("\u{2009}");
    egui::RichText::new(spaced)
        .color(rd::FROST_700)
        .font(FontId::new(13.0, display_family()))
}

// ── v2 additions: panel chrome, row frames, meta grid helpers ────────────

/// Label for section masthead context: right-aligned metadata pill
/// ("Diablo IV", "482 hits") that sits next to `engraved()`.
/// Rune-blue on a translucent rune background.
#[allow(dead_code)]
pub fn masthead_pill(text: &str) -> egui::RichText {
    egui::RichText::new(text).small().color(rd::RUNE_400)
}

/// Draw a panel-header row: left-aligned engraved label,
/// right-aligned optional pill. Ends with a horizontal separator.
pub fn panel_header(ui: &mut egui::Ui, label: &str, pill: Option<&str>) {
    ui.horizontal(|ui| {
        ui.add_space(4.0);
        // The engraved text is letter-spaced with thin spaces, which a
        // screen reader would spell out; publish the plain words.
        super::a11y::decorated(ui, engraved(label), egui::Role::Heading, label);
        if let Some(p) = pill {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(4.0);
                egui::Frame::NONE
                    .fill(egui::Color32::from_rgba_premultiplied(29, 142, 232, 40))
                    .stroke(egui::Stroke::new(1.0_f32, rd::RUNE_400))
                    .corner_radius(egui::CornerRadius::same(2))
                    .inner_margin(egui::Margin::symmetric(8, 2))
                    .show(ui, |ui| {
                        super::a11y::decorated(
                            ui,
                            egui::RichText::new(p.to_uppercase())
                                .small()
                                .color(rd::FG_PRIMARY),
                            egui::Role::Label,
                            p,
                        );
                    });
            });
        }
    });
    ui.add_space(2.0);
    ui.separator();
}

/// Ember-tinted row background for the currently-selected file.
/// Use as the Frame fill inside a selectable row. Left border accent
/// is painted separately via `row_accent_stripe()`.
pub fn selected_row_fill() -> egui::Color32 {
    egui::Color32::from_rgba_premultiplied(0xd8, 0x5a, 0x12, 0x40)
}

/// Paint a 3px ember stripe on the left edge of `rect`: the
/// "inset 3px 0 0 ember" from the CSS mock.
pub fn row_accent_stripe(ui: &egui::Ui, rect: egui::Rect) {
    let stripe = egui::Rect::from_min_size(rect.min, egui::vec2(3.0, rect.height()));
    ui.painter().rect_filled(stripe, 0.0, rd::EMBER_500);
}

/// Small rune-blue metadata line ("FDID 1280334 · a1b2c3… · 12.4 KiB").
#[allow(dead_code)]
pub fn filepath_line(text: &str) -> egui::RichText {
    egui::RichText::new(text)
        .monospace()
        .size(10.5)
        .color(rd::FG_MUTED)
}

/// Engraved section label inside a panel: the `.v-sectlabel` from the
/// frost variant (10.5px, uppercase, wide tracking, rune-blue, hairline
/// underneath). Use to introduce sub-sections of the preview panel
/// (`Hex · first 256 bytes`, `Export`, `Audio`, etc.) instead of a bare
/// `ui.separator()`.
pub fn section_label(ui: &mut egui::Ui, text: &str) {
    ui.add_space(8.0);
    let spaced: String = text
        .to_uppercase()
        .chars()
        .map(|c| c.to_string())
        .collect::<Vec<_>>()
        .join("\u{2009}");
    // Publish the plain words, not the letter-spaced uppercase.
    super::a11y::decorated(
        ui,
        egui::RichText::new(spaced)
            .font(FontId::new(10.5, display_family()))
            .color(rd::RUNE_400),
        egui::Role::Heading,
        text,
    );
    let avail = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(avail, 1.0), egui::Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.center().y,
        egui::Stroke::new(
            1.0_f32,
            egui::Color32::from_rgba_premultiplied(29, 50, 71, 153),
        ),
    );
    ui.add_space(4.0);
}

#[cfg(test)]
mod glyph_tests {
    use super::*;

    /// Every symbol the UI draws must exist in the fonts it is drawn with.
    /// A missing one renders as an empty box, and nothing else notices.
    #[test]
    fn every_ui_symbol_has_a_glyph() {
        for dyslexia_friendly in [false, true] {
            let ctx = Context::default();
            set_fonts(&ctx, dyslexia_friendly);
            crate::ui::a11y::testing::frame_plain(&ctx, |_| {});

            let proportional = FontId::proportional(13.0);
            let mut drawn: Vec<(FontId, &str)> = vec![
                (crate::ui::tree::caret_font(), crate::ui::tree::CARET_OPEN),
                (crate::ui::tree::caret_font(), crate::ui::tree::CARET_CLOSED),
                (proportional.clone(), "📁"),
                (proportional.clone(), "🔍"),
                (proportional.clone(), "▶"),
                (proportional.clone(), "⏸"),
                (proportional.clone(), "⏹"),
                (proportional.clone(), "●"),
                (proportional.clone(), "•"),
                (proportional.clone(), "→"),
                (proportional.clone(), "…"),
            ];
            for name in [
                "a.blp", "a.tex", "a.m2", "a.mdx", "a.pow", "a.mp3", "a.vid", "a.txt",
            ] {
                drawn.push((proportional.clone(), crate::ui::tree::file_icon(name)));
                drawn.push((proportional.clone(), crate::ui::results::file_icon(name)));
            }
            for (font, symbol) in drawn {
                let ok = ctx.fonts_mut(|f| f.has_glyphs(&font, symbol));
                assert!(
                    ok,
                    "no glyph for {symbol:?} (dyslexia_friendly={dyslexia_friendly})"
                );
            }
        }
    }
}

#[cfg(test)]
mod system_theme_tests {
    use super::*;

    /// The palette is dark only. A desktop set to light must not swap
    /// in egui's light style, which leaves pale text on pale panels.
    #[test]
    fn a_light_desktop_keeps_the_dark_palette() {
        let ctx = Context::default();
        apply(&ctx);

        let light_desktop = egui::RawInput {
            system_theme: Some(egui::Theme::Light),
            ..Default::default()
        };
        let mut out = ctx.run_ui(light_desktop, |_| {});
        out.textures_delta.clear();

        let style = ctx.global_style();
        assert!(style.visuals.dark_mode);
        assert_eq!(style.visuals.panel_fill, rd::BG_PANEL);
        assert_eq!(style.text_styles[&TextStyle::Body].size, 14.0);
    }
}
