//! A data table: a filter, the rows that match, and the picked row's values
//! listed one below the other.

use crate::preview::db_preview::DOWNLOAD;
use crate::preview::db_table::TableView;
use crate::ui::theme::rd;
use egui::{pos2, vec2, Label, Rect, RichText, Sense};

/// Space between a cell's text and the next column.
const GAP: f32 = 12.0;
/// The most characters of one cell drawn; the row's list has all of them.
const CELL_CHARS: usize = 120;

pub fn show(ui: &mut egui::Ui, view: &TableView) {
    let grid = &view.grid;
    let state = &mut *view.state.borrow_mut();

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
    let room = (ui.ctx().content_rect().height() * 0.45).max(160.0);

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
                        format!("Show row {}", grid.cell(row, 0)),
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
                        .cell(row, column)
                        .chars()
                        .take(CELL_CHARS)
                        .map(|c| if c.is_control() { ' ' } else { c })
                        .collect();
                    if !text.is_empty() {
                        ui.put(
                            place(from, to, top),
                            Label::new(RichText::new(text).monospace())
                                .selectable(false)
                                .truncate()
                                .halign(egui::Align::LEFT),
                        );
                    }
                }
            }

            // Drawn last and at the top of what is seen, so it stays put.
            let top = origin.y + seen.min.y.max(0.0);
            let line = Rect::from_min_size(pos2(origin.x, top), vec2(width, height));
            ui.painter().rect_filled(line, 0.0, rd::BG_INSET);
            for &(column, from, to) in &columns {
                if let Some(label) = labels.get(column) {
                    ui.put(
                        place(from, to, top),
                        Label::new(RichText::new(*label).monospace().color(rd::RUNE_300))
                            .selectable(false)
                            .truncate()
                            .halign(egui::Align::LEFT),
                    )
                    .on_hover_text(*label);
                }
            }
        });

    if let Some(row) = state.picked {
        ui.add_space(6.0);
        ui.label(RichText::new(format!("Row {}", grid.cell(row, 0))).strong());
        egui::Grid::new("data_table_row")
            .num_columns(2)
            .spacing([12.0, 2.0])
            .show(ui, |ui| {
                for (column, label) in labels.iter().enumerate() {
                    ui.label(RichText::new(*label).color(rd::FG_SECONDARY));
                    ui.add(Label::new(RichText::new(grid.cell(row, column)).monospace()).wrap());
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
        nodes(|ui| show(ui, view))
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
}
