//! A data table: a filter, the rows that match, and the picked row's values
//! listed one below the other.

use crate::preview::db_preview::DOWNLOAD;
use crate::preview::db_table::{TableView, ViewState};
use crate::ui::theme::rd;
use egui::{pos2, vec2, Label, Rect, RichText, Sense};

/// Space between a cell's text and the next column.
const GAP: f32 = 12.0;
/// The most characters of one cell drawn; the row's list has all of them.
const CELL_CHARS: usize = 120;

pub const TITLE: &str = "Rusty Demon - Table";
/// On the button that opens the window.
pub const OPEN: &str = "Open in window";
/// In the preview pane, where the table would be.
pub const MOVED: &str = "Shown in the table window.";
/// In the window, when the selection is not a table.
pub const NOTHING: &str = "Select a data table in the main window.";
/// On the button that closes the window.
pub const CLOSE: &str = "Close";

/// The table's part of the preview pane, or a note that the window has it.
/// The button sets `window_open`.
pub fn pane(ui: &mut egui::Ui, view: &TableView, window_open: &mut bool) {
    if *window_open {
        ui.label(RichText::new(MOVED).color(rd::FG_MUTED));
        return;
    }
    if ui.button(OPEN).clicked() {
        *window_open = true;
    }
    let state = &mut *view.state.borrow_mut();
    controls(ui, view, state);
    let room = (ui.ctx().content_rect().height() * 0.45).max(160.0);
    rows(ui, view, state, room);
    values(ui, view, state);
}

/// What the window shows. Returns whether to close it.
fn body(ui: &mut egui::Ui, view: Option<&TableView>) -> bool {
    let frame = egui::Frame::central_panel(ui.style()).fill(rd::BG_APP);
    frame
        .show(ui, |ui| {
            // Under gamescope there is no title bar to close it from.
            let mut close =
                ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            ui.horizontal(|ui| {
                if let Some(view) = view {
                    ui.label(RichText::new(&view.grid.name).color(rd::FG_PRIMARY));
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close |= ui.button(CLOSE).clicked();
                });
            });
            let Some(view) = view else {
                ui.label(RichText::new(NOTHING).color(rd::FG_MUTED));
                return close;
            };
            let state = &mut *view.state.borrow_mut();
            controls(ui, view, state);
            if state.picked.is_some() {
                egui::Panel::right("table_row_values")
                    .resizable(true)
                    .default_size(360.0)
                    .show(ui, |ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| values(ui, view, state));
                    });
            }
            let room = ui.available_height().max(160.0);
            rows(ui, view, state, room);
            close
        })
        .inner
}

/// The window, which fills the screen under gamescope like the main one.
pub(crate) fn builder(fullscreen: bool) -> egui::ViewportBuilder {
    let builder = egui::ViewportBuilder::default()
        .with_title(TITLE)
        .with_inner_size([1200.0, 700.0]);
    if fullscreen {
        builder.with_fullscreen(true)
    } else {
        builder
    }
}

/// Draw the window, if it is open.  Closing it clears the flag.
pub fn show_window(ctx: &egui::Context, app: &mut crate::app::CascExplorerApp) {
    if !app.table_window_open {
        return;
    }
    let view = app
        .selected
        .as_ref()
        .and_then(|s| s.preview.as_ref())
        .and_then(|p| p.table.as_ref());
    let id = egui::ViewportId::from_hash_of("table_window");
    let builder = builder(crate::gamescope::here());
    let close = ctx.show_viewport_immediate(id, builder, |ui, _class| {
        body(ui, view) || ui.input(|i| i.viewport().close_requested())
    });
    if close {
        app.table_window_open = false;
    }
}

/// What to know about the table, the filter, and how many rows it leaves.
fn controls(ui: &mut egui::Ui, view: &TableView, state: &mut ViewState) {
    let grid = &view.grid;

    if let Some(note) = &grid.note {
        ui.label(RichText::new(note).color(rd::WARNING));
    }
    if grid.unnamed {
        ui.horizontal_wrapped(|ui| {
            ui.hyperlink_to("Download the definitions", DOWNLOAD);
            ui.label(
                RichText::new("then use File > Load Table Definitions.").color(rd::FG_SECONDARY),
            );
        });
    }
    if grid.locked() > 0 {
        ui.label(
            RichText::new(format!(
                "{} rows are locked with a key we do not have and are left out. Raw exports hold zeros in their place.",
                grid.locked()
            ))
            .color(rd::FG_SECONDARY),
        );
    }

    ui.horizontal(|ui| {
        let filter = ui.add(
            egui::TextEdit::singleline(&mut state.filter)
                .hint_text("A number or some text")
                .desired_width(180.0),
        );
        super::a11y::name(ui.ctx(), filter.id, "Filter rows");
        if filter.changed() {
            state.rows = grid.matching(&state.filter);
            state.picked = None;
        }
        let all = grid.len();
        let count = if state.rows.len() == all {
            format!("{all} rows")
        } else {
            format!("{} of {all} rows", state.rows.len())
        };
        ui.label(RichText::new(count).color(rd::FG_SECONDARY));
    });
}

/// One line of text at the left of `at`, cut short where that ends.
fn cell(ui: &mut egui::Ui, at: Rect, text: RichText) -> egui::Response {
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    ui.scope_builder(egui::UiBuilder::new().max_rect(at).layout(layout), |ui| {
        ui.add(Label::new(text.monospace()).selectable(false).truncate())
    })
    .inner
}

/// The rows the filter leaves, `room` points high at most.
fn rows(ui: &mut egui::Ui, view: &TableView, state: &mut ViewState, room: f32) {
    let grid = &view.grid;
    let labels: Vec<&str> = grid.labels().collect();
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let glyph = ui.fonts_mut(|f| f.glyph_width(&font, '0'));
    let height = ui.text_style_height(&egui::TextStyle::Monospace) + 6.0;
    // Where each column starts, and where the last one ends.
    let mut edges = vec![0.0f32];
    for chars in &state.widths {
        let last = edges.last().copied().unwrap_or(0.0);
        edges.push(last + *chars as f32 * glyph + GAP);
    }
    let width = edges.last().copied().unwrap_or(0.0);

    egui::ScrollArea::both()
        .id_salt("data_table")
        .max_height(room)
        .auto_shrink([false, true])
        .show_viewport(ui, |ui, seen| {
            ui.set_min_size(vec2(width, height * (state.rows.len() as f32 + 1.0)));
            let origin = ui.min_rect().min;
            let columns: Vec<(usize, f32, f32)> = edges
                .windows(2)
                .enumerate()
                .filter_map(|(i, e)| match e {
                    [from, to] if *to > seen.min.x && *from < seen.max.x => Some((i, *from, *to)),
                    _ => None,
                })
                .collect();
            let place = |from: f32, to: f32, top: f32| {
                Rect::from_min_max(
                    pos2(origin.x + from + 4.0, top),
                    pos2(origin.x + to - GAP + 8.0, top + height),
                )
            };

            let first = (seen.min.y / height).max(0.0) as usize;
            let count = (seen.height() / height).max(0.0) as usize + 2;
            for (at, &row) in state.rows.iter().enumerate().skip(first).take(count) {
                let top = origin.y + (at as f32 + 1.0) * height;
                let line = Rect::from_min_size(pos2(origin.x, top), vec2(width, height));
                let picked = state.picked == Some(row);
                let hit = ui.interact(line, ui.scope_id().with(("row", row)), Sense::click());
                hit.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::Role::Button,
                        true,
                        picked,
                        format!("Show row {}", grid.row_id(row).unwrap_or(0)),
                    )
                });
                let fill = if picked {
                    Some(rd::BG_HOVER)
                } else if hit.hovered() || hit.has_focus() || at % 2 == 1 {
                    Some(rd::BG_RAISED)
                } else {
                    None
                };
                if let Some(fill) = fill {
                    ui.painter().rect_filled(line, 0.0, fill);
                }
                if hit.clicked() {
                    state.picked = (!picked).then_some(row);
                }
                for &(column, from, to) in &columns {
                    let text: String = grid
                        .shown(row, column)
                        .chars()
                        .take(CELL_CHARS)
                        .map(|c| if c.is_control() { ' ' } else { c })
                        .collect();
                    if !text.is_empty() {
                        let at = cell(ui, place(from, to, top), RichText::new(&text));
                        // Only what the cell does not say itself.
                        super::hint::show(at, &text, || {
                            grid.meaning(row, column).filter(|m| !text.starts_with(m))
                        });
                    }
                }
            }

            // Drawn last and at the top of what is seen, so it stays put.
            let top = origin.y + seen.min.y.max(0.0);
            let line = Rect::from_min_size(pos2(origin.x, top), vec2(width, height));
            ui.painter().rect_filled(line, 0.0, rd::BG_INSET);
            for &(column, from, to) in &columns {
                if let Some(label) = labels.get(column) {
                    let text = RichText::new(*label).color(rd::RUNE_300);
                    let at = cell(ui, place(from, to, top), text);
                    super::hint::show(at, label, || grid.about(column));
                }
            }
        });
}

/// Every value of the picked row, one below the other.
fn values(ui: &mut egui::Ui, view: &TableView, state: &ViewState) {
    let grid = &view.grid;
    if let Some(row) = state.picked {
        ui.add_space(6.0);
        ui.label(
            RichText::new(format!("Row {}", grid.row_id(row).unwrap_or(0))).color(rd::FG_PRIMARY),
        );
        egui::Grid::new("data_table_row")
            .num_columns(2)
            .spacing([12.0, 2.0])
            .show(ui, |ui| {
                for (column, label) in grid.labels().enumerate() {
                    let name = ui.label(RichText::new(label).color(rd::FG_SECONDARY));
                    super::hint::show(name, label, || grid.about(column));
                    // Said outright here, for a screen with no pointer.
                    let mut said = grid.cell(row, column);
                    if let Some(meaning) = grid.meaning(row, column) {
                        said = format!("{said}: {meaning}");
                    }
                    ui.add(Label::new(RichText::new(said).monospace()).wrap());
                    ui.end_row();
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::db2::tests::{file, record, Section, HAS_ID_LIST};
    use crate::preview::db_table::Grid;
    use crate::ui::a11y::testing::nodes;

    fn view(rows: u32) -> TableView {
        let data = file(
            HAS_ID_LIST,
            &[Section {
                key: 0,
                records: (0..rows).map(|i| record(5000 + i, 7, 1, 0, 0)).collect(),
                ids: (0..rows).map(|i| 900_000 + i).collect(),
                copies: vec![],
                parents: vec![],
                strings: vec![],
            }],
        );
        TableView::new(Grid::read(&data, None).unwrap())
    }

    /// Everything said on screen: names, and the text of labels.
    fn said(view: &TableView) -> Vec<String> {
        nodes(|ui| pane(ui, view, &mut false))
            .iter()
            .filter_map(|n| n.label().or(n.value()).map(str::to_owned))
            .collect()
    }

    fn says(view: &TableView, what: &str) -> bool {
        said(view).iter().any(|s| s == what)
    }

    #[test]
    fn the_columns_and_rows_are_on_screen() {
        let v = view(3);
        for what in ["ID", "Column 0", "900000", "5002", "3 rows", "Filter rows"] {
            assert!(says(&v, what), "{what}: {:?}", said(&v));
        }
    }

    #[test]
    fn only_the_rows_that_match_are_shown() {
        let v = view(3);
        let mut s = v.state.borrow_mut();
        s.filter = "5001".into();
        s.rows = v.grid.matching("5001");
        drop(s);
        assert!(says(&v, "1 of 3 rows"));
        assert!(says(&v, "900001"));
        assert!(!says(&v, "900000"));
    }

    #[test]
    fn a_picked_row_lists_its_values() {
        let v = view(3);
        assert!(!says(&v, "Row 900002"));
        v.state.borrow_mut().picked = Some(2);
        assert!(says(&v, "Row 900002"));
    }

    #[test]
    fn a_long_table_draws_only_what_fits() {
        let v = view(50_000);
        let n = said(&v).len();
        assert!(n > 10 && n < 3_000, "{n}");
    }

    #[test]
    fn a_table_without_names_says_where_to_get_them() {
        assert!(said(&view(1)).iter().any(|s| s.contains("column names")));
        assert!(says(&view(1), "Download the definitions"));
    }

    fn words(draw: impl FnMut(&mut egui::Ui)) -> Vec<String> {
        nodes(draw)
            .iter()
            .filter_map(|n| n.label().or(n.value()).map(str::to_owned))
            .collect()
    }

    #[test]
    fn the_table_is_in_the_pane_or_in_its_window_and_not_in_both() {
        let v = view(3);
        let here = said(&v);
        assert!(here.iter().any(|w| w == OPEN), "{here:?}");
        let away = words(|ui| pane(ui, &v, &mut true));
        assert!(away.iter().any(|w| w == MOVED), "{away:?}");
        assert!(!away.iter().any(|w| w == "900000"), "{away:?}");
    }

    #[test]
    fn the_window_shows_the_table_and_the_picked_row() {
        let v = view(3);
        v.state.borrow_mut().picked = Some(1);
        let all = words(|ui| {
            body(ui, Some(&v));
        });
        for what in [CLOSE, "Filter rows", "900000", "Row 900001"] {
            assert!(all.iter().any(|w| w == what), "{what}: {all:?}");
        }
    }

    #[test]
    fn the_window_says_what_to_do_when_no_table_is_selected() {
        let all = words(|ui| {
            body(ui, None);
        });
        assert!(all.iter().any(|w| w == NOTHING), "{all:?}");
    }

    /// What is on screen once the pointer has rested on the text `at`.
    fn pointed_at(view: &TableView, at: &str) -> Vec<String> {
        use crate::ui::a11y::testing::frame_in;
        let ctx = egui::Context::default();
        crate::ui::theme::apply(&ctx);
        ctx.enable_accesskit();
        let mut time = 0.0;
        let mut frame = |events: Vec<egui::Event>| {
            time += 1.0;
            let input = egui::RawInput {
                time: Some(time),
                events,
                ..Default::default()
            };
            frame_in(&ctx, input, |ui| pane(ui, view, &mut false)).nodes
        };
        let text = |n: &egui::accesskit::Node| n.label().or(n.value()).map(str::to_owned);
        frame(vec![]);
        let spot = frame(vec![])
            .iter()
            .find(|(_, n)| text(n).as_deref() == Some(at))
            .and_then(|(_, n)| n.bounds())
            .expect("on screen");
        let spot = pos2(spot.x0 as f32 + 4.0, (spot.y0 + spot.y1) as f32 / 2.0);
        frame(vec![egui::Event::PointerMoved(spot)]);
        frame(vec![]);
        frame(vec![]);
        frame(vec![]).iter().filter_map(|(_, n)| text(n)).collect()
    }

    #[test]
    fn pointing_at_a_code_or_a_column_says_what_it_means() {
        use crate::preview::db_defs::tests::{Col, Writer, ENUM, FLAGS, IS_ID, OUTSIDE};
        let col = |name| Col {
            kind: 0,
            name,
            refers_to: "",
        };
        let mut places = vec![(OUTSIDE | IS_ID, 32, 0), (0, 32, 1)];
        places.extend([(0, 32, 2); 5]);
        let defs = Writer::default()
            .table(
                0x1111_1111,
                "SpellEffect",
                &[col("ID"), col("Effect"), col("Other")],
                &[(&[0xABCD_0123], &places)],
            )
            .map(ENUM, ("SpellEffect", "Effect", -1), "Kinds", None)
            .map(FLAGS, ("SpellEffect", "Other", -1), "Bits", None)
            .codes(ENUM, "Kinds", &[(121, "NORMALIZED_WEAPON_DMG", "", false)])
            .codes(FLAGS, "Bits", &[(1, "ONE", "", false), (6, "", "", false)])
            .done();
        let data = file(
            HAS_ID_LIST,
            &[Section {
                key: 0,
                records: vec![record(121, 7, 1, 0, 0)],
                ids: vec![900_000],
                copies: vec![],
                parents: vec![],
                strings: vec![],
            }],
        );
        let defs = crate::preview::db_defs::Definitions::parse(&defs).unwrap();
        let v = TableView::new(Grid::read(&data, Some(&defs)).unwrap());

        let code = "Normalized weapon dmg";
        let shown = "Normalized weapon dmg (121)";
        assert!(!says(&v, code));
        let over = pointed_at(&v, shown);
        // The cell says it already.
        assert!(!over.iter().any(|w| w == code), "{over:?}");
        assert_eq!(over.iter().filter(|w| *w == shown).count(), 1, "{over:?}");
        let over = pointed_at(&v, "7");
        assert!(over.iter().any(|w| w == "One, 0x2, 0x4"), "{over:?}");
        let over = pointed_at(&v, "Effect");
        assert!(
            over.iter().any(|w| w.starts_with("What this part")),
            "{over:?}"
        );
        let over = pointed_at(&v, "900000");
        assert!(!over.iter().any(|w| w == code), "{over:?}");
    }
}
