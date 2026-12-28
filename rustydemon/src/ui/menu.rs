use crate::app::CascExplorerApp;

/// Ctrl+O on Linux/Windows, ⌘+O on macOS: egui's `COMMAND` modifier maps
/// to whichever the host platform uses.
const OPEN_SHORTCUT: egui::KeyboardShortcut =
    egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::O);

/// File → Open Game Directory…, with its shortcut drawn on the right.
///
/// egui publishes the shortcut as part of the button's name ("Open Game
/// Directory… Ctrl+O"). The name is set back to the label alone, and the
/// shortcut is published where assistive technology looks for one.
fn open_dir_button(ui: &mut egui::Ui) -> egui::Response {
    const LABEL: &str = "Open Game Directory…";
    let shortcut = ui.ctx().format_shortcut(&OPEN_SHORTCUT);
    let resp = ui.add(egui::Button::new(LABEL).shortcut_text(shortcut.clone()));
    ui.ctx().accesskit_node_builder(resp.id, |node| {
        node.set_label(LABEL);
        node.set_keyboard_shortcut(shortcut);
    });
    resp
}

/// What an Edit menu item asks to be copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Copy {
    Hash,
    CKey,
}

/// The Edit menu's items. Both copy from the selected file.
fn edit_items(ui: &mut egui::Ui, has_selection: bool) -> Option<Copy> {
    let mut item = |label: &str| {
        ui.add_enabled(has_selection, egui::Button::new(label))
            .clicked()
    };
    if item("Copy Hash") {
        return Some(Copy::Hash);
    }
    if item("Copy CKey") {
        return Some(Copy::CKey);
    }
    None
}

pub fn draw_menu(ui: &mut egui::Ui, app: &mut CascExplorerApp) {
    let ctx = &ui.ctx().clone();
    // Global Ctrl/⌘+O: pop the same folder picker as File → Open Game Directory.
    // Guarded against text-field focus so typing the letter in the search bar
    // doesn't trigger a dialog.
    let typing = ctx.egui_wants_keyboard_input();
    if !typing && ctx.input_mut(|i| i.consume_shortcut(&OPEN_SHORTCUT)) {
        if let Some(path) = rfd::FileDialog::new().pick_folder() {
            app.open_game_dir(path);
        }
    }

    egui::Panel::top("menu_bar")
        .frame(
            egui::Frame::NONE
                .fill(crate::ui::theme::rd::FROST_150)
                .stroke(egui::Stroke::new(
                    1.0_f32,
                    crate::ui::theme::rd::BORDER_SUBTLE,
                ))
                .inner_margin(egui::Margin::symmetric(12, 4)),
        )
        .show(ui, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                // ── File ──────────────────────────────────────────────────────────
                ui.menu_button("File", |ui| {
                    // Auto-detected game installs.
                    let repaint = ui.ctx().clone();
                    let search = app
                        .installs
                        .get_or_insert_with(|| {
                            crate::installs::Search::start(crate::installs::detect, move || {
                                repaint.request_repaint()
                            })
                        })
                        .clone();
                    match search.found() {
                        None => {
                            ui.add_enabled(false, egui::Button::new("Looking for games…"));
                        }
                        Some([]) => {}
                        Some(installs) => {
                            ui.menu_button("Open Game", |ui| {
                                for (name, path) in installs {
                                    if ui.button(name).clicked() {
                                        ui.close();
                                        app.open_game_dir(path.clone());
                                    }
                                }
                            });
                        }
                    }

                    if open_dir_button(ui).clicked() {
                        ui.close();
                        if let Some(path) = rfd::FileDialog::new().pick_folder() {
                            app.open_game_dir(path);
                        }
                    }

                    let has_builtin = app
                        .handler
                        .as_ref()
                        .map(|h| h.has_builtin_paths())
                        .unwrap_or(false);
                    let listfile_enabled = app.handler.is_some() && !has_builtin;
                    let listfile_btn =
                        ui.add_enabled(listfile_enabled, egui::Button::new("Load Listfile…"));
                    let listfile_btn = if has_builtin {
                        listfile_btn.on_disabled_hover_text(
                            "Not needed: this game provides its own file paths.",
                        )
                    } else {
                        listfile_btn
                    };
                    if listfile_btn.clicked() {
                        ui.close();
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Listfile", &["csv", "txt"])
                            .pick_file()
                        {
                            app.load_listfile(path);
                        }
                    }

                    let defs_btn = ui.button("Load Table Definitions…").on_hover_text(
                        "Column names for World of Warcraft's data tables (all.bdbd).",
                    );
                    if defs_btn.clicked() {
                        ui.close();
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Table definitions", &["bdbd"])
                            .pick_file()
                        {
                            app.load_table_definitions(&path);
                        }
                    }

                    // Always enabled: keys apply to the shared runtime table,
                    // so they can be loaded before or after opening an archive.
                    let keys_btn = ui.button("Load TACT Keys…").on_hover_text(
                        rustydemon_lib::key_service::user_key_file()
                            .map(|p| {
                                format!(
                                    "Decryption keys for encrypted files.\n\
                                     Loaded automatically at startup from:\n{}",
                                    p.display()
                                )
                            })
                            .unwrap_or_else(|| "Decryption keys for encrypted files.".into()),
                    );
                    if keys_btn.clicked() {
                        ui.close();
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("TACT keys", &["keys", "txt"])
                            .pick_file()
                        {
                            app.load_tact_keys(path);
                        }
                    }

                    ui.separator();

                    let sel_count = app.multi_selected.len();
                    let has_selection = sel_count > 0;

                    if ui
                        .add_enabled(
                            has_selection,
                            egui::Button::new(format!("Export {sel_count} Selected…")),
                        )
                        .clicked()
                    {
                        ui.close();
                        app.export_selected();
                    }

                    if ui
                        .add_enabled(
                            app.browsed_folder.is_some(),
                            egui::Button::new("Export Current Folder…"),
                        )
                        .clicked()
                    {
                        ui.close();
                        app.export_folder();
                    }

                    ui.separator();

                    if ui.button("Quit").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });

                // ── Edit ──────────────────────────────────────────────────────────
                ui.menu_button("Edit", |ui| {
                    let copy = edit_items(ui, app.selected.is_some());
                    if let (Some(copy), Some(sel)) = (copy, &app.selected) {
                        ui.close();
                        ctx.copy_text(match copy {
                            Copy::Hash => format!("{:016X}", sel.result.hash),
                            Copy::CKey => sel.result.ckey.to_hex(),
                        });
                    }
                });

                // ── View ──────────────────────────────────────────────────────────
                ui.menu_button("View", |ui| {
                    if ui.button("Expand All").clicked() {
                        ui.close();
                        if let Some(handler) = &app.handler {
                            if let Some(root) = &handler.root_folder {
                                collect_folder_paths(root, "", &mut app.expanded);
                            }
                        }
                        app.expansion_dirty = true;
                    }
                    if ui.button("Collapse All").clicked() {
                        ui.close();
                        app.expanded.clear();
                        app.expansion_dirty = true;
                    }
                    ui.separator();
                    let wow = crate::ui::model_window::is_wow(app);
                    model_window_item(ui, &mut app.model_window_open, wow);
                    ui.checkbox(&mut app.viewport3d_open, "3D Test Viewport");
                    let mut dys = app.dyslexia_friendly;
                    if ui.checkbox(&mut dys, "Dyslexia-friendly type").changed() {
                        app.dyslexia_friendly = dys;
                        crate::ui::theme::set_fonts(ctx, dys);
                    }
                });

                // ── Tools ─────────────────────────────────────────────────────────
                tools_menu(ui, &app.detected_products, &mut app.product);

                // ── Help ──────────────────────────────────────────────────────────
                ui.menu_button("Help", |ui| {
                    if ui.button("About").clicked() {
                        ui.close();
                        app.about_open = true;
                    }
                });
            });
        });
}

fn collect_folder_paths(
    folder: &rustydemon_lib::CascFolder,
    prefix: &str,
    out: &mut std::collections::HashSet<String>,
) {
    for (name, sub) in &folder.folders {
        let path = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}/{name}")
        };
        out.insert(path.clone());
        collect_folder_paths(sub, &path, out);
    }
}

/// The View menu's item for the character viewer, shown only once a
/// World of Warcraft install has loaded.  Other games open the model
/// window from the preview pane's "Open in window".
fn model_window_item(ui: &mut egui::Ui, open: &mut bool, wow: bool) {
    if wow {
        ui.checkbox(open, crate::ui::model_window::MENU);
    }
}

/// The Tools menu, for choosing among the products of an install that
/// holds more than one.  The product is found when a game opens, so with
/// one there is nothing to choose and no menu.
fn tools_menu(ui: &mut egui::Ui, products: &[String], chosen: &mut String) {
    if products.len() < 2 {
        return;
    }
    ui.menu_button("Tools", |ui| {
        ui.menu_button("Product", |ui| {
            for product in products {
                if ui.selectable_label(chosen == product, product).clicked() {
                    *chosen = product.clone();
                    ui.close();
                }
            }
        });
    });
}

#[cfg(test)]
mod a11y_tests {
    use crate::ui::a11y::testing::nodes;
    use egui::accesskit::Role;

    /// The shortcut is drawn beside the label, but it is not part of the
    /// item's name: a screen reader should say "Open Game Directory" and
    /// offer the shortcut separately.
    #[test]
    fn open_item_name_does_not_include_its_shortcut() {
        let all = nodes(|ui| {
            super::open_dir_button(ui);
        });
        let item = all
            .iter()
            .find(|n| n.role() == Role::Button)
            .expect("the menu item");
        assert_eq!(item.label(), Some("Open Game Directory…"));
        let shortcut = item.keyboard_shortcut().expect("a published shortcut");
        assert!(shortcut.ends_with('O'), "{shortcut}");
    }

    /// The model window can be opened with no model selected: it has its
    /// own box for picking a character.
    #[test]
    fn the_view_menu_opens_the_model_window() {
        let mut open = false;
        let all = nodes(|ui| super::model_window_item(ui, &mut open, true));
        assert!(all.iter().any(
            |n| n.role() == Role::CheckBox && n.label() == Some(crate::ui::model_window::MENU)
        ));
    }

    fn edit_item_disabled(has_selection: bool, name: &str) -> bool {
        nodes(|ui| {
            super::edit_items(ui, has_selection);
        })
        .iter()
        .find(|n| n.label() == Some(name))
        .unwrap_or_else(|| panic!("no {name}"))
        .is_disabled()
    }

    #[test]
    fn copy_items_are_disabled_with_nothing_selected() {
        assert!(edit_item_disabled(false, "Copy Hash"));
        assert!(edit_item_disabled(false, "Copy CKey"));
    }

    #[test]
    fn copy_items_are_enabled_with_a_file_selected() {
        assert!(!edit_item_disabled(true, "Copy Hash"));
        assert!(!edit_item_disabled(true, "Copy CKey"));
    }

    /// The character viewer is World of Warcraft's, and only once a WoW
    /// install has loaded.
    #[test]
    fn outside_wow_the_view_menu_has_no_character_viewer() {
        let mut open = false;
        let all = nodes(|ui| super::model_window_item(ui, &mut open, false));
        assert!(!all.iter().any(|n| n.role() == Role::CheckBox), "{all:?}");
    }

    fn tools_menu_drawn(products: &[&str]) -> bool {
        let products: Vec<String> = products.iter().map(|p| p.to_string()).collect();
        let mut chosen = String::new();
        nodes(|ui| super::tools_menu(ui, &products, &mut chosen))
            .iter()
            .any(|n| n.label() == Some("Tools"))
    }

    /// The product is found when a game opens; the menu is only for an
    /// install that holds more than one.
    #[test]
    fn the_tools_menu_appears_only_for_an_install_of_several_products() {
        assert!(!tools_menu_drawn(&[]));
        assert!(!tools_menu_drawn(&["wow"]));
        assert!(tools_menu_drawn(&["wow", "wow_classic"]));
    }
}
