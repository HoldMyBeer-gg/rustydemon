use crate::app::CascExplorerApp;
use crate::ui::theme::{self, rd};

/// Draw the right-panel details/preview area.
pub fn draw_preview(ui: &mut egui::Ui, app: &mut CascExplorerApp) {
    let pill = app
        .selected
        .as_ref()
        .and_then(|s| s.result.filename.as_deref())
        .and_then(|n| n.rsplit('.').next())
        .map(str::to_uppercase);
    theme::panel_header(ui, "Details / Preview", pill.as_deref());

    if app.selected.is_none() {
        ui.add_space(8.0);
        ui.label(egui::RichText::new("Select a file to preview it.").color(rd::FG_MUTED));
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt("preview_pane_outer")
        .auto_shrink([false, false])
        .show(ui, |ui| draw_preview_body(ui, app));
}

fn draw_preview_body(ui: &mut egui::Ui, app: &mut CascExplorerApp) {
    let Some(sel) = &app.selected else {
        return;
    };
    // The manifest is walked once for each archive opened.
    let install_locales = match &app.handler {
        Some(handler) => *app.locales.get_or_init(|| handler.locales()),
        None => rustydemon_lib::LocaleFlags::ALL,
    };

    // ── File metadata ──────────────────────────────────────────────────────────
    // The values get what the keys leave, so a long one wraps inside
    // the pane and does not widen it.
    let room = (ui.available_width() - META_KEY_WIDTH).max(META_KEY_WIDTH);
    egui::Grid::new("preview_meta")
        .num_columns(2)
        .spacing([4.0, 2.0])
        .max_col_width(room)
        .show(ui, |ui| {
            let name = sel
                .result
                .filename
                .as_deref()
                .and_then(|p| p.rsplit(['/', '\\']).next())
                .unwrap_or("(unknown)");

            meta_row(ui, "Name:", name);

            let ext = name.rsplit('.').next().unwrap_or("").to_uppercase();
            meta_row(ui, "Type:", &ext);

            if let Some(id) = sel.result.file_data_id {
                meta_row(ui, "FDID:", &id.to_string());
            }

            meta_row(ui, "Hash:", &format!("{:016X}", sel.result.hash));
            meta_row(ui, "CKey:", &sel.result.ckey.to_hex()[..16]);
            if let Some(locales) = locales_said(sel.result.locale, install_locales) {
                meta_row(ui, "Locale:", &locales);
            }

            if let Some(data) = &sel.data {
                meta_row(ui, "Size:", &format_size(data.len()));
            }
        });

    // ── Error ──────────────────────────────────────────────────────────────────
    if let Some(err) = &sel.load_error {
        theme::section_label(ui, "Error");
        ui.colored_label(rd::DANGER, format!("⚠ {err}"));
        return;
    }

    // ── Loading spinner while the background task is running ──────────────────
    if sel.data.is_none() && sel.load_error.is_none() && app.loading {
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(egui::RichText::new("Loading file data…").color(rd::FG_MUTED));
        });
        return;
    }

    // ── Viewer override dropdown ──────────────────────────────────────────────
    // Lets the user force a specific preview plugin on files whose
    // format isn't auto-detected.  Great for reverse-engineering new
    // formats: try the BC-texture decoder on a mystery blob, see if
    // anything recognisable comes out.  Deferred because we can't
    // mutate `app` while `sel` is borrowed.
    let mut override_change: Option<Option<usize>> = None;
    let mut open_model_window = false;
    let mut open_table_window = false;
    let mut export_choice: Option<ExportChoice> = None;
    if sel.data.is_some() {
        // Only the viewers that can mean something in the open game.
        let game = app.handler.as_ref().map(|h| h.config.game_type);
        let names = crate::preview::viewers_for(game);
        // Plugin-provided exports (e.g. "Export As PNG", "Export As BK2").
        let labels: Vec<&str> = sel
            .preview
            .iter()
            .flat_map(|p| p.extra_exports.iter().map(|a| a.label))
            .collect();
        theme::section_label(ui, "Viewer");
        (override_change, export_choice) = viewer_row(ui, sel.preview_override, &names, &labels);
    }

    // ── Plugin-provided preview ───────────────────────────────────────────────
    if let Some(preview) = &sel.preview {
        // Texture (inline image).
        if let Some(tex) = &preview.texture {
            let tex_size = tex.size_vec2();
            theme::section_label(
                ui,
                &format!(
                    "Texture · {}×{}",
                    tex_size.x.round() as u32,
                    tex_size.y.round() as u32
                ),
            );
            texture_image(ui, tex);
        }

        // 3D mesh viewport. A file with variants (a model's looks) gets a
        // dropdown, and the chosen one is drawn; exports read the same
        // choice.
        if let Some(variants) = &preview.variants {
            theme::section_label(ui, variants.label);
            ui.horizontal(|ui| {
                if let Some(k) =
                    variant_combo(ui, variants.label, &variants.names, variants.chosen())
                {
                    variants.choose(k);
                }
            });
        }
        if let Some(mesh) = super::model_window::mesh_of(preview) {
            theme::section_label(ui, "Mesh");
            let mut open = app.model_window_open;
            super::model_window::pane(ui, mesh, &mut open);
            open_model_window = open && !app.model_window_open;
        }

        if let Some(table) = &preview.table {
            let name = match table.grid.name.as_str() {
                "" => "Table",
                name => name,
            };
            theme::section_label(ui, name);
            let mut open = app.table_window_open;
            super::table::pane(ui, table, &mut open);
            open_table_window = open && !app.table_window_open;
        }

        // Text block (formatted summary or full text file). The outer
        // ScrollArea handles overflow; this widget just lays out as tall
        // as its contents.
        if let Some(text) = &preview.text {
            theme::section_label(ui, "Text");
            text_block(ui, text, "File contents");
        }
    } else if let Some(data) = &sel.data {
        // ── Hex-dump fallback (no plugin claimed this file) ───────────────────
        let preview_len = data.len().min(256);
        theme::section_label(ui, &format!("Hex · first {preview_len} bytes"));
        let hex: String = data[..preview_len]
            .chunks(16)
            .enumerate()
            .map(|(i, row)| {
                let hex_part: String = row.iter().map(|b| format!("{b:02X} ")).collect();
                let ascii_part: String = row
                    .iter()
                    .map(|&b| {
                        if b.is_ascii_graphic() || b == b' ' {
                            b as char
                        } else {
                            '.'
                        }
                    })
                    .collect();
                format!("{:04X}  {hex_part:<48}  {ascii_part}", i * 16)
            })
            .collect::<Vec<_>>()
            .join("\n");

        text_block(ui, &hex, "Hex dump");
    }

    // ── Deep-search content matches ────────────────────────────────────────────
    if !sel.content_matches.is_empty() {
        theme::section_label(
            ui,
            &format!("Deep search · {} entries", sel.content_matches.len()),
        );
        for m in &sel.content_matches {
            ui.label(
                egui::RichText::new(format!("[{}] {}", m.kind, m.inner_path))
                    .small()
                    .monospace()
                    .color(rd::FG_PRIMARY),
            );
        }
    }

    // ── PCX palette picker (for SC1 assets with external palettes) ───────────
    let is_pcx = sel
        .result
        .filename
        .as_deref()
        .map(|n| n.to_ascii_lowercase().ends_with(".pcx"))
        .unwrap_or(false);

    // Deferred actions: we can't mutate `app` while `sel` (a shared borrow
    // of `app.selected`) is live, so collect intents here and run them after.
    let mut pcx_load_palette = false;
    let mut pcx_clear_palette = false;
    let mut audio_action: Option<crate::app::AudioAction> = None;

    if is_pcx {
        theme::section_label(ui, "PCX palette");
        ui.horizontal(|ui| {
            if ui
                .button("Load Palette…")
                .on_hover_text("Apply an external .pal/.wpe palette to this PCX")
                .clicked()
            {
                pcx_load_palette = true;
            }
            if app.pcx_palette.is_some() && ui.button("Clear").clicked() {
                pcx_clear_palette = true;
            }
            if let Some(name) = &app.pcx_palette_name {
                ui.label(
                    egui::RichText::new(format!("Palette: {name}"))
                        .small()
                        .color(rd::FG_SECONDARY),
                );
            }
        });
    }

    // ── Audio playback controls ───────────────────────────────────────────────
    // Shown whenever the selected file has a playable audio extension
    // (.wav / .mp3 / .ogg / .flac) and its bytes are loaded.  The
    // rodio-backed AudioPlayer lives on app.audio_player and owns the
    // output stream for the whole process lifetime, so the controls
    // just queue Play / Pause / Stop intents for the next frame.
    let is_audio = sel
        .result
        .filename
        .as_deref()
        .map(crate::audio::is_audio_filename)
        .unwrap_or(false);
    if is_audio && sel.data.is_some() {
        theme::section_label(ui, "Audio");
        // Look at the live player (if any) to decide button states.
        // We can't borrow `app` mutably here, but the immutable peek
        // at `audio_player` is fine because we only read is_playing /
        // is_paused / current_label: the AudioPlayer's interior
        // state is all owned values we can copy out.
        let (is_playing, is_paused, current_label, elapsed) =
            match app.audio_player.as_ref().and_then(|slot| slot.as_ref()) {
                Some(p) => (
                    p.is_playing(),
                    p.is_paused(),
                    p.current_label().map(str::to_owned),
                    p.elapsed_secs(),
                ),
                None => (false, false, None, 0.0),
            };

        let own_label = sel
            .result
            .filename
            .as_deref()
            .and_then(|p| p.rsplit(['/', '\\']).next())
            .map(str::to_owned);

        // Only show this track as "the current one" if the player's
        // loaded track label matches the currently-selected file.
        let this_is_current = current_label == own_label && current_label.is_some();

        ui.horizontal(|ui| {
            let play_label = if this_is_current && is_playing {
                "▶ Playing"
            } else if this_is_current && is_paused {
                "▶ Resume"
            } else {
                "▶ Play"
            };
            // Spoken name without the glyph ("Play", not "black triangle Play").
            let play_spoken = play_label.trim_start_matches("▶ ");
            if super::a11y::button_enabled(
                ui,
                !(this_is_current && is_playing),
                play_label,
                play_spoken,
            )
            .clicked()
            {
                if this_is_current && is_paused {
                    audio_action = Some(crate::app::AudioAction::TogglePause);
                } else if let Some(data) = sel.data.clone() {
                    audio_action = Some(crate::app::AudioAction::Play(
                        data,
                        own_label.clone().unwrap_or_else(|| "audio".into()),
                    ));
                }
            }
            if super::a11y::button_enabled(ui, this_is_current && is_playing, "⏸ Pause", "Pause")
                .clicked()
            {
                audio_action = Some(crate::app::AudioAction::TogglePause);
            }
            if super::a11y::button_enabled(
                ui,
                this_is_current && (is_playing || is_paused),
                "⏹ Stop",
                "Stop",
            )
            .clicked()
            {
                audio_action = Some(crate::app::AudioAction::Stop);
            }
            if this_is_current && (is_playing || is_paused) {
                ui.label(
                    egui::RichText::new(format!(
                        "{:02}:{:05.2}",
                        (elapsed as u64) / 60,
                        elapsed % 60.0
                    ))
                    .monospace()
                    .small()
                    .color(rd::RUNE_400),
                );
            }
        });

        // Keep the frame ticking while audio is playing so the elapsed
        // counter updates even if the user doesn't move the mouse.
        if this_is_current && is_playing {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(200));
        }
    }

    // Drop the `sel` immutable borrow before touching `app` mutably.
    let _ = sel;

    if open_model_window {
        app.model_window_open = true;
    }
    if open_table_window {
        app.table_window_open = true;
    }

    if let Some(new_override) = override_change {
        // Defer the actual swap to the next frame: dropping the old
        // PreviewOutput's GPU texture mid-frame (after egui already
        // queued a paint command using it) crashes wgpu.  The top of
        // `App::update` drains `pending_preview_override` before any
        // rendering starts.
        app.pending_preview_override = Some(new_override);
        ui.ctx().request_repaint();
    }
    if let Some(action) = audio_action {
        app.pending_audio_action = Some(action);
        ui.ctx().request_repaint();
    }
    if pcx_load_palette {
        load_pcx_palette(app, ui.ctx());
    }
    if pcx_clear_palette {
        app.pcx_palette = None;
        app.pcx_palette_name = None;
        reload_current_pcx(app, ui.ctx());
    }
    if let Some(ExportChoice::Plugin(idx)) = export_choice {
        // Re-borrow the action: it lives on `app.selected.preview.extra_exports`.
        let action = app
            .selected
            .as_ref()
            .and_then(|s| s.preview.as_ref())
            .and_then(|p| p.extra_exports.get(idx))
            .cloned();
        if let Some(a) = action {
            run_plugin_export(app, &a);
        }
    }
    if export_choice == Some(ExportChoice::Raw) {
        export_raw(app);
    }
}

/// What was picked from the export menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ExportChoice {
    /// A plugin's export, by its place in the preview's list.
    Plugin(usize),
    /// The file as it is stored.
    Raw,
}

/// One button that opens the exports as a menu: a model can offer several,
/// and a row of buttons runs out of panel.
fn export_menu(ui: &mut egui::Ui, labels: &[&str]) -> Option<ExportChoice> {
    ui.menu_button("Export", |ui| export_items(ui, labels))
        .inner
        .flatten()
}

/// The menu's items: the plugin exports in their order, then the raw file.
fn export_items(ui: &mut egui::Ui, labels: &[&str]) -> Option<ExportChoice> {
    let mut choice = None;
    for (i, label) in labels.iter().enumerate() {
        if ui.button(*label).clicked() {
            choice = Some(ExportChoice::Plugin(i));
        }
    }
    if ui.button("Export Raw").clicked() {
        choice = Some(ExportChoice::Raw);
    }
    if choice.is_some() {
        ui.close();
    }
    choice
}

/// Apply a new viewer override to the current selection and re-run
/// the preview pipeline.  `new_override` is `None` for auto-dispatch
/// or `Some(index)` to force a specific plugin from the registry.
///
/// **Must be called from the top of `App::update`**: dropping the old
/// `PreviewOutput`'s GPU texture handle mid-frame (after egui has
/// already queued a paint using it) crashes wgpu at queue-submit time.
/// UI code should set `app.pending_preview_override` and let the next
/// frame pick it up instead of calling this directly.
pub fn apply_preview_override(
    app: &mut CascExplorerApp,
    new_override: Option<usize>,
    ctx: &egui::Context,
) {
    // Snapshot everything we need before we take any borrows that
    // would conflict with `app.handler`.
    let (data, filename, model_file) = {
        let Some(sel) = app.selected.as_ref() else {
            return;
        };
        let Some(data) = sel.data.clone() else {
            return;
        };
        (data, sel.result.filename.clone(), sel.result.file_data_id)
    };

    // Multi-file plugins (WMO → groups, M2 → textures) need a sibling
    // fetcher; the override path gives them the same one the initial
    // dispatch uses.
    let handler_ref = app.handler.as_ref();
    let by_name = |path: &str| -> Option<Vec<u8>> { handler_ref?.open_file_by_name(path).ok() };
    let by_fdid = |id: u32| -> Option<Vec<u8>> { handler_ref?.open_file_by_fdid(id).ok() };
    let texture_info = |path: &str| handler_ref?.texture_info_for_path(path);
    let monster_skins = || {
        crate::preview::creature_skins::lookup(
            &app.creature_skins,
            handler_ref.map(|h| h.as_ref()),
            model_file,
        )
    };
    let character = || {
        crate::preview::character::lookup(
            &app.character_looks,
            handler_ref.map(|h| h.as_ref()),
            model_file,
            &app.worn_items,
        )
    };
    let messiah_repo = || handler_ref?.mpk_repository();
    let siblings = crate::preview::SiblingFetcher {
        by_name: &by_name,
        by_fdid: &by_fdid,
        texture_info: &texture_info,
        monster_skins: &monster_skins,
        character: &character,
        messiah_repo: &messiah_repo,
        frostbite_look: &|_| crate::preview::frostbite_mesh::Look::Unavailable,
    };

    let new_preview = match new_override {
        Some(idx) => {
            crate::preview::run_with_override(idx, filename.as_deref(), &data, ctx, &siblings)
        }
        None => crate::preview::run(filename.as_deref(), &data, ctx, &siblings),
    };
    let new_preview = new_preview.map(|mut p| {
        crate::preview::db_preview::finish(
            &mut p,
            &app.spell_names,
            handler_ref.map(|h| h.as_ref()),
        );
        p
    });

    if let Some(sel) = app.selected.as_mut() {
        sel.preview_override = new_override;
        sel.preview = new_preview;
    }
}

fn load_pcx_palette(app: &mut CascExplorerApp, ctx: &egui::Context) {
    let Some(path) = rfd::FileDialog::new()
        .add_filter("Palette", &["pal", "wpe", "act"])
        .add_filter("Any", &["*"])
        .pick_file()
    else {
        return;
    };
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            app.status = format!("Palette read failed: {e}");
            return;
        }
    };
    let Some(palette) = crate::preview::pcx::parse_palette_file(&bytes) else {
        app.status = "Palette format not recognised".into();
        return;
    };
    app.pcx_palette_name = path.file_name().and_then(|n| n.to_str()).map(String::from);
    app.pcx_palette = Some(palette);
    reload_current_pcx(app, ctx);
}

fn reload_current_pcx(app: &mut CascExplorerApp, ctx: &egui::Context) {
    let Some(sel) = app.selected.as_mut() else {
        return;
    };
    let Some(data) = sel.data.clone() else {
        return;
    };
    let is_pcx = sel
        .result
        .filename
        .as_deref()
        .map(|n| n.to_ascii_lowercase().ends_with(".pcx"))
        .unwrap_or(false);
    if !is_pcx {
        return;
    }
    if let Some(pal) = app.pcx_palette.as_deref() {
        crate::app::apply_pcx_palette_override(sel, &data, pal, ctx);
    } else {
        // Rebuild with default decoder
        // No sibling fetcher on PCX reload: palette swaps don't trigger
        // multi-file plugins.
        let no_name = |_: &str| -> Option<Vec<u8>> { None };
        let no_fdid = |_: u32| -> Option<Vec<u8>> { None };
        let no_tex_info = |_: &str| None;
        let no_skins = || None;
        let no_repo = || None;
        let siblings = crate::preview::SiblingFetcher {
            by_name: &no_name,
            by_fdid: &no_fdid,
            texture_info: &no_tex_info,
            monster_skins: &no_skins,
            character: &|| Ok(None),
            messiah_repo: &no_repo,
            frostbite_look: &|_| crate::preview::frostbite_mesh::Look::Unavailable,
        };
        sel.preview = crate::preview::run(sel.result.filename.as_deref(), &data, ctx, &siblings);
    }
}

fn run_plugin_export(app: &CascExplorerApp, action: &crate::preview::ExportAction) {
    let Some(sel) = &app.selected else { return };
    let Some(data) = &sel.data else { return };

    let stem = sel
        .result
        .filename
        .as_deref()
        .and_then(|n| std::path::Path::new(n).file_stem())
        .and_then(|s| s.to_str())
        .unwrap_or("export");

    let Some(path) = rfd::FileDialog::new()
        .set_file_name(format!("{stem}.{}", action.default_extension))
        .add_filter(action.filter_name, &[action.default_extension])
        .save_file()
    else {
        return;
    };

    match (action.build)(data, &path) {
        Ok(bytes) => {
            if let Err(e) = std::fs::write(&path, &bytes) {
                rfd::MessageDialog::new()
                    .set_title("Export failed")
                    .set_description(format!("Could not write {}: {e}", path.display()))
                    .set_level(rfd::MessageLevel::Warning)
                    .show();
            }
        }
        Err(e) => {
            rfd::MessageDialog::new()
                .set_title("Export failed")
                .set_description(format!("{}: {e}", action.label))
                .set_level(rfd::MessageLevel::Warning)
                .show();
        }
    }
}

fn export_raw(app: &CascExplorerApp) {
    let Some(sel) = &app.selected else { return };
    let Some(data) = &sel.data else { return };

    let default_name = sel
        .result
        .filename
        .as_deref()
        .and_then(|n| n.rsplit(['/', '\\']).next())
        .unwrap_or("export.bin");

    if let Some(path) = rfd::FileDialog::new()
        .set_file_name(default_name)
        .save_file()
    {
        let _ = std::fs::write(&path, data);
    }
}

/// A dropdown over a file's variants, named `label`. Returns the entry the
/// user picked, if they picked one this frame.
pub(crate) fn variant_combo(
    ui: &mut egui::Ui,
    label: &str,
    names: &[String],
    current: usize,
) -> Option<usize> {
    let mut picked = None;
    let combo = egui::ComboBox::from_id_salt(("preview_variant", label))
        .selected_text(names.get(current).map_or("", String::as_str))
        .show_ui(ui, |ui| {
            for (i, name) in names.iter().enumerate() {
                if ui.selectable_label(current == i, name.as_str()).clicked() {
                    picked = Some(i);
                }
            }
        });
    // The dropdown has no label of its own; the heading above it is a
    // separate node.
    super::a11y::name(ui.ctx(), combo.response.id, label);
    picked
}

/// The viewer override dropdown: `names` is each viewer on offer with its
/// place in the registry. Returns the new choice when the user picks
/// one: `Some(None)` for Auto, `Some(Some(i))` for plugin `i`.
pub(crate) fn viewer_combo(
    ui: &mut egui::Ui,
    current: Option<usize>,
    names: &[(usize, String)],
) -> Option<Option<usize>> {
    let current_label = match current {
        None => "Auto".to_string(),
        Some(i) => names
            .iter()
            .find(|(at, _)| *at == i)
            .map_or_else(|| format!("#{i}"), |(_, name)| name.clone()),
    };
    let mut change = None;
    let combo = egui::ComboBox::from_id_salt("preview_override")
        .selected_text(current_label)
        .show_ui(ui, |ui| {
            if ui.selectable_label(current.is_none(), "Auto").clicked() {
                change = Some(None);
            }
            for (i, name) in names {
                if ui
                    .selectable_label(current == Some(*i), name.as_str())
                    .clicked()
                {
                    change = Some(Some(*i));
                }
            }
        });
    // The dropdown has no label of its own; the heading above it is a
    // separate node.
    super::a11y::name(ui.ctx(), combo.response.id, "Viewer");
    change
}

/// The row under the "Viewer" heading: the viewer dropdown, then the export
/// button.  Export sits here, above the preview, because a model's text can
/// run to hundreds of lines and anything below it is a long scroll away.
fn viewer_row(
    ui: &mut egui::Ui,
    current: Option<usize>,
    names: &[(usize, String)],
    export_labels: &[&str],
) -> (Option<Option<usize>>, Option<ExportChoice>) {
    ui.horizontal(|ui| {
        let change = viewer_combo(ui, current, names);
        (change, export_menu(ui, export_labels))
    })
    .inner
}

/// A read-only block of monospace text, published under `name`.
pub(crate) fn text_block(ui: &mut egui::Ui, text: &str, name: &str) {
    let resp = ui.add(
        egui::TextEdit::multiline(&mut &*text)
            .font(egui::TextStyle::Monospace)
            .desired_width(f32::INFINITY),
    );
    super::a11y::name(ui.ctx(), resp.id, name);
}

/// The decoded texture, scaled down to the panel width. It is pixels, so
/// what a screen reader can be told is that it is there and how big it is.
pub(crate) fn texture_image(ui: &mut egui::Ui, tex: &egui::TextureHandle) {
    let tex_size = tex.size_vec2();
    let max_w = ui.available_width();
    let scale = (max_w / tex_size.x).min(1.0);
    let resp = ui.image((tex.id(), tex_size * scale));
    super::a11y::image(
        ui.ctx(),
        resp.id,
        &format!(
            "Texture preview, {} by {} pixels",
            tex_size.x.round() as u32,
            tex_size.y.round() as u32
        ),
    );
}

/// The least a value is shrunk to, as a share of its size, before it is
/// wrapped.
const SMALLEST: f32 = 0.8;

/// The size to draw text at so its one line fits in `room`: `size` when
/// it fits, smaller in step with how far over it is, and never below
/// [`SMALLEST`] of `size`.  `width` is how wide it is at `size`.
fn fitted(width: f32, room: f32, size: f32) -> f32 {
    // Nothing to measure, or a width or room that is no number, leaves
    // the size alone.
    if width.is_nan() || room.is_nan() || width <= 0.0 {
        return size;
    }
    size * (room / width).clamp(SMALLEST, 1.0)
}

/// The language codes a file's locales are written with, as Blizzard
/// writes them.
const LOCALES: [&str; 13] = [
    "enUS", "enGB", "deDE", "frFR", "esES", "esMX", "itIT", "ptBR", "ptPT", "ruRU", "koKR", "zhCN",
    "zhTW",
];

/// What the panel says of a file's locales: the languages it is in,
/// when it is in only some of those its install has.  A file in every
/// language of its install, or in none this knows, gets no line: there
/// is nothing to tell.
fn locales_said(
    locale: rustydemon_lib::LocaleFlags,
    install: rustydemon_lib::LocaleFlags,
) -> Option<String> {
    let known = || {
        LOCALES
            .iter()
            .filter_map(|code| Some((*code, rustydemon_lib::LocaleFlags::from_code(code)?)))
    };
    // Only the flags that name a language count on either side.
    let languages = known().fold(rustydemon_lib::LocaleFlags::NONE, |all, (_, flag)| {
        all.union(flag)
    });
    let held = locale.intersection(languages);
    if held.is_empty() || held == install.intersection(languages) {
        return None;
    }
    let codes: Vec<&str> = known()
        .filter(|(_, flag)| held.contains(*flag))
        .map(|(code, _)| code)
        .collect();
    Some(codes.join(", "))
}

/// Room kept for the keys of the metadata rows, the widest of which is
/// `Locale:`.
const META_KEY_WIDTH: f32 = 64.0;

pub(crate) fn meta_row(ui: &mut egui::Ui, label: &str, value: &str) {
    // Frost-variant `.v-meta`: rune-blue bold keys, primary values.
    // Technical fields (FDID, Hash, CKey, Size) render mono; display
    // fields (Name, Type, Locale) stay proportional.
    ui.label(egui::RichText::new(label).strong().color(rd::RUNE_400));
    let is_technical = matches!(label, "FDID:" | "Hash:" | "CKey:" | "Size:");
    // The whole value, wrapped where the pane is narrow, as text that
    // can be selected.  A value cut short would be a picture of text.
    let mut rt = egui::RichText::new(value).color(rd::FG_PRIMARY);
    if is_technical {
        rt = rt.monospace();
    }
    // Measured on one line at its full size, then drawn at the size
    // that fits the line.  A hair of room is held back, since glyphs do
    // not narrow in exact step with their size.
    let style = if is_technical {
        egui::TextStyle::Monospace
    } else {
        egui::TextStyle::Body
    };
    let size = style.resolve(ui.style()).size;
    let room = ui.available_width();
    let width = egui::WidgetText::from(rt.clone())
        .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, style)
        .size()
        .x;
    let rt = rt.size(fitted(width, room * 0.98, size));
    ui.add(egui::Label::new(rt).wrap());
    ui.end_row();
}

fn format_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KiB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MiB", bytes as f64 / (1024.0 * 1024.0))
    }
}

#[cfg(test)]
mod locale_tests {
    use super::locales_said;
    use rustydemon_lib::LocaleFlags as L;

    #[test]
    fn a_file_in_every_language_says_nothing_of_them() {
        assert_eq!(locales_said(L::ALL, L::ALL), None);
        assert_eq!(locales_said(L::ALL_WOW, L::ALL_WOW), None);
        assert_eq!(locales_said(L::ALL_WOW | L::UNK1, L::ALL), None);
    }

    #[test]
    fn a_file_in_every_language_of_its_install_says_nothing_of_them() {
        // An install without Italian: a file in the other twelve is in
        // all there are.
        let install = L::ALL_WOW.difference(L::IT_IT);
        assert_eq!(locales_said(install, install), None);
        assert_eq!(locales_said(install | L::UNK8, install | L::UNK1), None);
        let two = L::EN_US | L::DE_DE;
        assert_eq!(locales_said(two, two), None);
        assert_eq!(locales_said(L::DE_DE, two).as_deref(), Some("deDE"));
    }

    #[test]
    fn a_file_in_some_languages_names_them() {
        assert_eq!(locales_said(L::DE_DE, L::ALL).as_deref(), Some("deDE"));
        assert_eq!(
            locales_said(L::EN_GB | L::EN_US | L::KO_KR, L::ALL_WOW).as_deref(),
            Some("enUS, enGB, koKR")
        );
        // Flags that are no language are not named.
        assert_eq!(
            locales_said(L::FR_FR | L::UNK1 | L::EN_CN, L::ALL).as_deref(),
            Some("frFR")
        );
        // All but one is still only some.
        let most = L::ALL_WOW.difference(L::PT_PT);
        assert_eq!(
            locales_said(most, L::ALL_WOW).map(|s| s.matches(',').count()),
            Some(11)
        );
    }

    #[test]
    fn a_file_in_a_language_its_install_is_not_said_to_have_still_names_it() {
        // The install's languages are only a hint: a file is never said
        // to be in fewer languages than its own flags give.
        assert_eq!(locales_said(L::DE_DE, L::EN_US).as_deref(), Some("deDE"));
        assert_eq!(locales_said(L::DE_DE, L::NONE).as_deref(), Some("deDE"));
    }

    #[test]
    fn a_file_in_no_language_this_knows_says_nothing() {
        assert_eq!(locales_said(L::NONE, L::ALL), None);
        assert_eq!(locales_said(L::UNK1 | L::UNK8, L::ALL_WOW), None);
        assert_eq!(
            locales_said(L::from_bits_retain(0x8000_0000), L::NONE),
            None
        );
    }

    #[test]
    fn every_code_is_one_the_library_knows() {
        for code in super::LOCALES {
            assert!(L::from_code(code).is_some(), "{code}");
        }
    }
}

#[cfg(test)]
mod fitted_tests {
    use super::fitted;

    #[test]
    fn text_is_shrunk_by_how_far_over_it_is_down_to_a_floor() {
        assert_eq!(fitted(100.0, 200.0, 14.0), 14.0);
        assert_eq!(fitted(100.0, 100.0, 14.0), 14.0);
        assert!((fitted(100.0, 90.0, 14.0) - 12.6).abs() < 1e-4);
        assert!((fitted(200.0, 100.0, 14.0) - 11.2).abs() < 1e-4);
        // Nothing to measure, or nonsense, leaves the size alone.
        for (width, room) in [
            (0.0, 50.0),
            (-1.0, 50.0),
            (f32::NAN, 50.0),
            (50.0, f32::NAN),
        ] {
            assert_eq!(fitted(width, room, 14.0), 14.0, "{width} {room}");
        }
        assert!((fitted(50.0, 0.0, 14.0) - 11.2).abs() < 1e-4);
        assert!((fitted(50.0, -3.0, 14.0) - 11.2).abs() < 1e-4);
        assert_eq!(fitted(f32::INFINITY, 50.0, 14.0), 14.0 * 0.8);
    }
}

#[cfg(test)]
mod export_menu_tests {
    use super::{export_items, export_menu, ExportChoice};
    use crate::ui::a11y::testing::nodes;
    use egui::accesskit::Role;

    fn button_names(draw: impl FnMut(&mut egui::Ui)) -> Vec<String> {
        nodes(draw)
            .iter()
            .filter(|n| n.role() == Role::Button)
            .filter_map(|n| n.label().map(str::to_owned))
            .collect()
    }

    /// However many exports a file offers, the panel shows one button.
    #[test]
    fn the_exports_sit_behind_one_button() {
        let names = button_names(|ui| {
            export_menu(
                ui,
                &[
                    "Export As OBJ",
                    "Export As OBJ + MTL",
                    "Export As glTF (rigged)",
                ],
            );
        });
        assert_eq!(names, ["Export"]);
    }

    /// Export is reachable without scrolling past the preview: it shares
    /// the row of the viewer dropdown.  (Nodes come back in no drawing
    /// order, so this checks who is in the row, not who is first.)
    #[test]
    fn the_export_button_sits_beside_the_viewer_dropdown() {
        let mut row: Vec<(Role, String)> = nodes(|ui| {
            super::viewer_row(ui, None, &[(0, "BLP".to_string())], &["Export As PNG"]);
        })
        .iter()
        .filter(|n| matches!(n.role(), Role::Button | Role::ComboBox))
        .filter_map(|n| Some((n.role(), n.label()?.to_owned())))
        .collect();
        row.sort_by(|a, b| b.1.cmp(&a.1));
        assert_eq!(
            row,
            [
                (Role::ComboBox, "Viewer".to_string()),
                (Role::Button, "Export".to_string())
            ]
        );
    }

    #[test]
    fn the_menu_lists_the_plugin_exports_then_the_raw_file() {
        let names = button_names(|ui| {
            export_items(ui, &["Export As PNG", "Export As BK2"]);
        });
        assert_eq!(names, ["Export As PNG", "Export As BK2", "Export Raw"]);
    }

    #[test]
    fn a_file_with_no_plugin_exports_still_offers_the_raw_file() {
        let names = button_names(|ui| {
            export_items(ui, &[]);
        });
        assert_eq!(names, ["Export Raw"]);
    }

    #[test]
    fn nothing_is_chosen_until_an_item_is_pressed() {
        let mut chosen: Option<ExportChoice> = Some(ExportChoice::Raw);
        nodes(|ui| chosen = export_items(ui, &["Export As PNG"]));
        assert_eq!(chosen, None);
    }
}

#[cfg(test)]
mod variant_tests {
    use super::variant_combo;
    use crate::ui::a11y::testing::nodes;
    use egui::accesskit::Role;

    /// The dropdown is named after what it chooses, so a screen reader and
    /// a smoke script can both find "Look".
    #[test]
    fn the_dropdown_carries_the_name_of_the_choice() {
        let names = vec!["A".to_string(), "chestOnly".to_string()];
        let all = nodes(|ui| {
            variant_combo(ui, "Look", &names, 1);
        });
        let combo = all
            .iter()
            .find(|n| n.role() == Role::ComboBox)
            .expect("a dropdown");
        assert_eq!(combo.label(), Some("Look"));
        assert_eq!(combo.value(), Some("chestOnly"));
    }

    #[test]
    fn nothing_changes_until_an_entry_is_picked() {
        let names = vec!["A".to_string(), "chestOnly".to_string()];
        let mut picked = Some(7);
        nodes(|ui| picked = variant_combo(ui, "Look", &names, 0));
        assert_eq!(picked, None);
    }
}
