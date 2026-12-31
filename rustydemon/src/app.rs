use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::Arc;

use egui::Context;
use rustydemon_lib::{CascConfig, CascHandler, LocaleFlags, PreparedLoad, SearchResult};

use crate::deep_search::{registry, ContentMatch, ContentSearcher};

/// Re-render a PCX selection using an external palette, replacing the
/// plugin-built texture in place. Updates `texture`, `texture_pixels`, and
/// rewrites the Export-As-PNG action to bake the same palette.
pub fn apply_pcx_palette_override(
    sel: &mut SelectedFile,
    data: &[u8],
    palette: &[u8],
    ctx: &Context,
) {
    let Ok((pixels, w, h)) = crate::preview::pcx::decode_pcx_with_palette(data, Some(palette))
    else {
        return;
    };
    let color_image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &pixels);
    if let Some(preview) = sel.preview.as_mut() {
        preview.texture =
            Some(ctx.load_texture("pcx_preview", color_image, egui::TextureOptions::default()));
        preview.texture_pixels = Some((pixels, w, h));
        // Swap the Export As PNG action for one that bakes in the palette.
        let pal_vec: Vec<u8> = palette.to_vec();
        let pal_arc = std::sync::Arc::new(pal_vec);
        preview.extra_exports.clear();
        let pal_clone = pal_arc.clone();
        preview.extra_exports.push(crate::preview::ExportAction {
            label: "Export As PNG",
            default_extension: "png",
            filter_name: "PNG image",
            build: std::sync::Arc::new(move |data, _path| {
                let (pixels, w, h) =
                    crate::preview::pcx::decode_pcx_with_palette(data, Some(pal_clone.as_slice()))
                        .map_err(|e| format!("pcx decode: {e}"))?;
                crate::preview::encode_png(&pixels, w, h)
            }),
        });
    }
}

// ── Selected file ──────────────────────────────────────────────────────────────

/// State for whichever file is shown in the right preview panel.
pub struct SelectedFile {
    pub result: SearchResult,
    /// Decoded bytes (lazily loaded on selection).
    pub data: Option<Vec<u8>>,
    /// Error string if loading failed.
    pub load_error: Option<String>,
    /// Output produced by the first matching [`PreviewPlugin`].  When
    /// `None`, the panel falls back to a hex dump.
    pub preview: Option<crate::preview::PreviewOutput>,
    /// Index into [`crate::preview::registry`] of a plugin the user
    /// forced via the "Viewer:" dropdown.  `None` means auto-dispatch
    /// (first matching `can_preview` wins, same as before).  Cleared
    /// when the selection changes.
    pub preview_override: Option<usize>,
    /// Deep-search hits inside this container file.
    pub content_matches: Vec<ContentMatch>,
}

impl SelectedFile {
    pub fn new(result: SearchResult) -> Self {
        Self {
            result,
            data: None,
            load_error: None,
            preview: None,
            preview_override: None,
            content_matches: vec![],
        }
    }
}

// ── Background task results ────────────────────────────────────────────────────

#[allow(clippy::large_enum_variant)]
enum BgResult {
    /// A CASC archive was opened successfully.
    Opened {
        handler: CascHandler,
        path: std::path::PathBuf,
    },
    /// Opening failed.
    OpenError(String),
    /// A file was loaded (by hash).
    FileLoaded {
        result: SearchResult,
        data: Result<Vec<u8>, String>,
    },
    /// A listfile was parsed and the tree was built in the background.
    ListfileLoaded {
        filenames: std::collections::HashMap<u64, String>,
        tree: rustydemon_lib::CascFolder,
        path: std::path::PathBuf,
    },
    /// Listfile loading failed.
    ListfileError(String),
    /// A batch export finished.
    ExportComplete {
        ok: usize,
        fail: usize,
        /// Requested files the archive couldn't resolve at all.
        missing: usize,
        /// Diablo Immortal files also written as OBJ or PNG.
        converted: usize,
        label: String,
    },
    /// A text search completed.
    SearchComplete {
        results: Vec<SearchResult>,
        query: String,
    },
}

/// One file prepared for background export.
struct ExportItem {
    filename: String,
    prepared: PreparedLoad,
}

// ── App state ──────────────────────────────────────────────────────────────────

pub struct CascExplorerApp {
    // ── CASC backend ──────────────────────────────────────────────────────────
    pub handler: Option<Arc<CascHandler>>,
    /// Creature skin lookup for `handler`'s archive, built on first use.
    pub creature_skins: crate::preview::creature_skins::Cache,
    /// The languages the files of the open archive are in, taken
    /// together, worked out on first use.
    pub locales: std::sync::OnceLock<rustydemon_lib::LocaleFlags>,
    /// What the open archive calls its spells, read on first use.
    pub spell_names: crate::preview::db_preview::Cache,
    /// The character tables of the open archive, read on first use.
    pub character_looks: crate::preview::character::Cache,
    /// Items the character in the preview is wearing, and what the set
    /// they came from is called.
    pub worn_items: Vec<u32>,
    pub worn_name: Option<String>,
    /// The items the preview was last built with.
    pub worn_drawn: Vec<u32>,
    /// What is typed in the model window's set search box.
    pub set_query: String,
    /// What is typed in the model window's character box.
    pub body_query: String,
    /// The search for installed games in the usual places, started the
    /// first time the File menu opens.  It walks the disk, so it runs once
    /// and off the UI thread.
    pub installs: Option<crate::installs::Search>,
    /// Internal product UID (e.g. "fenris", "wow").  Found when a game opens;
    /// the Tools menu offers a choice when an install holds several.
    pub product: String,
    /// Products detected from the last directory's .build.info.
    pub detected_products: Vec<String>,

    // ── Tree state ────────────────────────────────────────────────────────────
    /// Folder paths that should be expanded (written by View menu).
    pub expanded: HashSet<String>,
    /// Set to `true` when `expanded` changes so the tree re-applies the states.
    pub expansion_dirty: bool,
    /// Listfile given on the command line (`--listfile`), applied once to
    /// the next archive that opens.
    pub pending_listfile: Option<std::path::PathBuf>,

    // ── Search / browsing ────────────────────────────────────────────────────
    pub search_text: String,
    pub search_results: Vec<SearchResult>,
    pub deep_search_enabled: bool,
    /// True while a search is in progress (placeholder for async later).
    #[allow(dead_code)]
    pub searching: bool,
    /// Currently browsed folder path (set when clicking a folder in the tree).
    pub browsed_folder: Option<String>,
    /// Sorted contents of the folders shown so far.
    pub listings: crate::ui::listing::Listings,

    // ── Selection ─────────────────────────────────────────────────────────────
    pub selected: Option<SelectedFile>,
    /// Multi-selected file hashes for batch export.
    pub multi_selected: HashSet<u64>,

    // ── Deep-search plug-ins ──────────────────────────────────────────────────
    pub searchers: Vec<Box<dyn ContentSearcher>>,

    // ── PCX palette override ──────────────────────────────────────────────────
    /// 768-byte RGB palette loaded by the user to re-render palettized assets
    /// (SC1 PCX files that reference an external `.pal`/`.wpe` file).
    pub pcx_palette: Option<Vec<u8>>,
    /// Display name of the currently loaded palette (filename only).
    pub pcx_palette_name: Option<String>,

    // ── Status bar ────────────────────────────────────────────────────────────
    pub status: String,

    // ── Background tasks ──────────────────────────────────────────────────────
    bg_rx: Option<mpsc::Receiver<BgResult>>,
    cancel: Arc<AtomicBool>,
    /// True while a background task is running.
    pub loading: bool,

    // ── 3D viewport spike ─────────────────────────────────────────────────────
    pub viewport3d_open: bool,
    /// Whether the model has a window of its own (see `ui::model_window`).
    pub model_window_open: bool,
    /// Whether the data table has a window of its own (see `ui::table`).
    pub table_window_open: bool,

    // ── About window ──────────────────────────────────────────────────────────
    pub about_open: bool,
    pub about_logo: Option<egui::TextureHandle>,

    // ── Accessibility ─────────────────────────────────────────────────────────
    /// Swap Inter / JetBrains Mono for OpenDyslexic per the design
    /// system's a11y opt-in. Toggled from View → Dyslexia-friendly type.
    pub dyslexia_friendly: bool,

    // ── Deferred actions ──────────────────────────────────────────────────────
    /// A viewer-override change requested on the previous frame.  Applied
    /// at the top of the next `update` so the old `PreviewOutput`'s GPU
    /// texture handle isn't dropped mid-frame while egui still has paint
    /// commands referencing it: dropping a live `egui::TextureHandle`
    /// inside the frame that used it crashes wgpu at queue-submit time.
    /// `Some(None)` means "switch back to Auto"; `Some(Some(idx))` means
    /// "force plugin at registry index idx".
    pub pending_preview_override: Option<Option<usize>>,

    // ── Audio playback ────────────────────────────────────────────────────────
    /// Lazily-initialised audio player.  `None` means "not yet tried"
    /// until the first selection with an audio file, at which point we
    /// attempt `AudioPlayer::try_new()`.  If that fails (no audio
    /// device), this stays `Some(None)` as a sentinel so we don't
    /// keep retrying.
    pub audio_player: Option<Option<crate::audio::AudioPlayer>>,
    /// Audio action collected from the preview panel's Play / Pause /
    /// Stop buttons, applied during the next [`poll_background`] tick.
    pub pending_audio_action: Option<AudioAction>,
}

#[derive(Debug, Clone)]
pub enum AudioAction {
    /// Decode the given bytes with the given display label and start
    /// playback, replacing any current track.
    Play(Vec<u8>, String),
    TogglePause,
    Stop,
}

impl CascExplorerApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // Install GPU resources for the 3D viewport spike, if wgpu is active.
        if let Some(render_state) = cc.wgpu_render_state.as_ref() {
            crate::viewport3d::init(render_state);
        }
        // Install the RustyDemon design-system theme (frost/ember palette,
        // ember selection, forge radii).  Persists across frames, so one
        // call at startup is enough.
        crate::ui::theme::apply(&cc.egui_ctx);

        // Per-user TACT keys, if the file exists.  Best-effort: absence is the
        // normal case and never blocks startup.  Surfaced in the status bar
        // because stderr is invisible in the packaged Windows/macOS builds.
        let key_status = rustydemon_lib::key_service::load_user_keys()
            .map(|(path, n)| format!(" Loaded {n} TACT key(s) from {}.", path.display()))
            .unwrap_or_default();

        Self {
            handler: None,
            creature_skins: Default::default(),
            locales: Default::default(),
            spell_names: Default::default(),
            character_looks: Default::default(),
            worn_items: Vec::new(),
            worn_name: None,
            worn_drawn: Vec::new(),
            set_query: String::new(),
            body_query: String::new(),
            installs: None,
            product: String::new(),
            detected_products: vec![],
            expanded: HashSet::new(),
            expansion_dirty: false,
            pending_listfile: None,
            search_text: String::new(),
            search_results: vec![],
            deep_search_enabled: false,
            searching: false,
            browsed_folder: None,
            listings: Default::default(),
            selected: None,
            multi_selected: HashSet::new(),
            searchers: registry(),
            pcx_palette: None,
            pcx_palette_name: None,
            status: format!("No archive open. Use File → Open Game Directory.{key_status}"),
            bg_rx: None,
            cancel: Arc::new(AtomicBool::new(false)),
            loading: false,
            viewport3d_open: false,
            model_window_open: false,
            table_window_open: false,
            about_open: false,
            about_logo: None,
            dyslexia_friendly: false,
            pending_preview_override: None,
            audio_player: None,
            pending_audio_action: None,
        }
    }

    /// Display label for the currently-open game (e.g. "FENRIS"), or
    /// `None` when no archive is open.
    pub fn game_label(&self) -> Option<String> {
        self.handler.as_ref().map(|_| self.product.to_uppercase())
    }

    /// Access the audio player, initialising it on first use.  Returns
    /// `None` if the player cannot start: no output device, or a build
    /// without playback.
    pub fn audio_player_mut(&mut self) -> Option<&mut crate::audio::AudioPlayer> {
        let slot = self
            .audio_player
            .get_or_insert_with(crate::audio::AudioPlayer::try_new);
        slot.as_mut()
    }

    /// Apply any queued audio action.  Called from `update()` so the
    /// preview panel can collect button clicks into an intent and let
    /// the app touch `audio_player` (which requires `&mut self`)
    /// outside of the borrow-conflicted `sel` render loop.
    pub fn apply_pending_audio(&mut self) {
        let Some(action) = self.pending_audio_action.take() else {
            return;
        };
        let Some(player) = self.audio_player_mut() else {
            self.status = crate::audio::UNAVAILABLE.into();
            return;
        };
        match action {
            AudioAction::Play(bytes, label) => {
                if let Err(e) = player.play(bytes, label.clone()) {
                    self.status = format!("Audio: {e}");
                } else {
                    self.status = format!("Playing {label}");
                }
            }
            AudioAction::TogglePause => player.toggle_pause(),
            AudioAction::Stop => player.stop(),
        }
    }

    /// Cancel any in-flight background task.
    fn cancel_bg(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.cancel = Arc::new(AtomicBool::new(false));
        self.bg_rx = None;
        self.loading = false;
    }

    /// Poll for background task completion. Called every frame.
    pub fn poll_background(&mut self, ctx: &Context) {
        let rx = match &self.bg_rx {
            Some(rx) => rx,
            None => return,
        };

        match rx.try_recv() {
            Ok(BgResult::Opened { mut handler, path }) => {
                handler.set_locale(LocaleFlags::EN_US);
                handler.load_builtin_paths();
                let count = handler.root_count();
                let fnames = handler.filename_count();
                let root_ty = handler.root_type_name();
                let idx = handler.local_index_count();
                let enc = handler.encoding_count();
                let patch = patch_note(handler.frostbite().and_then(|a| a.patch_dir()));
                self.status = format!(
                    "Opened: {} ({})  |  root={root_ty}  entries={count}  names={fnames}  idx={idx}  enc={enc}{patch}",
                    path.display(),
                    handler.config.product,
                );
                self.handler = Some(Arc::new(handler));
                self.listings.clear();
                self.creature_skins = Default::default();
                self.locales = Default::default();
                self.spell_names = Default::default();
                self.character_looks = Default::default();
                self.search_results.clear();
                self.selected = None;
                self.expanded.clear();
                self.bg_rx = None;
                self.loading = false;
                // `--listfile`: the archive is ready, so the tree can be
                // built now without a trip through the file dialog.
                if let Some(listfile) = self.pending_listfile.take() {
                    self.load_listfile(listfile);
                }
            }
            Ok(BgResult::OpenError(e)) => {
                self.status = e;
                self.bg_rx = None;
                self.loading = false;
            }
            Ok(BgResult::ListfileLoaded {
                filenames,
                tree,
                path,
            }) => {
                if let Some(handler) = self.handler.as_mut().and_then(Arc::get_mut) {
                    handler.apply_listfile(filenames, tree);
                    self.listings.clear();
                    self.status = format!("Listfile loaded: {}", path.display());
                }
                self.bg_rx = None;
                self.loading = false;
            }
            Ok(BgResult::ListfileError(e)) => {
                self.status = e;
                self.bg_rx = None;
                self.loading = false;
            }
            Ok(BgResult::ExportComplete {
                ok,
                fail,
                missing,
                converted,
                label,
            }) => {
                self.status = export_status_converted(ok, fail, missing, converted, &label);
                self.bg_rx = None;
                self.loading = false;
            }
            Ok(BgResult::SearchComplete { results, query }) => {
                self.status = format!("{} results for {query:?}", results.len());
                self.search_results = results;
                self.bg_rx = None;
                self.loading = false;
            }
            Ok(BgResult::FileLoaded { result, data }) => {
                let mut sel = SelectedFile::new(result.clone());
                match data {
                    Ok(data) => {
                        // Dispatch to the first matching preview plugin.
                        // Plugins are registered in `crate::preview::registry()`.
                        // The sibling fetchers let multi-file formats
                        // (WMO root → groups) pull related files from the
                        // open archive by name OR by FileDataID. Modern
                        // WoW (Legion+) uses FDIDs for group references.
                        let handler_ref = self.handler.as_ref();
                        let by_name = |path: &str| -> Option<Vec<u8>> {
                            handler_ref?.open_file_by_name(path).ok()
                        };
                        let by_fdid = |id: u32| -> Option<Vec<u8>> {
                            handler_ref?.open_file_by_fdid(id).ok()
                        };
                        let texture_info = |path: &str| handler_ref?.texture_info_for_path(path);
                        let skins_cache = &self.creature_skins;
                        let model_file = result.file_data_id;
                        let monster_skins = || {
                            crate::preview::creature_skins::lookup(
                                skins_cache,
                                handler_ref.map(|h| h.as_ref()),
                                model_file,
                            )
                        };
                        let looks_cache = &self.character_looks;
                        let worn = &self.worn_items;
                        let character = || {
                            crate::preview::character::lookup(
                                looks_cache,
                                handler_ref.map(|h| h.as_ref()),
                                model_file,
                                worn,
                            )
                        };
                        let messiah_repo = || handler_ref?.mpk_repository();
                        let frostbite_look = |mesh: &str| {
                            crate::preview::frostbite_mesh::look_up(
                                handler_ref.map(|h| h.as_ref()),
                                mesh,
                            )
                        };
                        let siblings = crate::preview::SiblingFetcher {
                            by_name: &by_name,
                            by_fdid: &by_fdid,
                            texture_info: &texture_info,
                            monster_skins: &monster_skins,
                            character: &character,
                            messiah_repo: &messiah_repo,
                            frostbite_look: &frostbite_look,
                        };
                        sel.preview =
                            crate::preview::run(result.filename.as_deref(), &data, ctx, &siblings);
                        if let Some(preview) = &mut sel.preview {
                            crate::preview::db_preview::finish(
                                preview,
                                &self.spell_names,
                                handler_ref.map(|h| h.as_ref()),
                            );
                        }

                        // If a PCX palette override is active, re-render the
                        // texture with it so SC1 assets that rely on external
                        // .pal/.wpe files display correctly.
                        let is_pcx = result
                            .filename
                            .as_deref()
                            .map(|n| n.to_ascii_lowercase().ends_with(".pcx"))
                            .unwrap_or(false);
                        if is_pcx {
                            if let Some(pal) = self.pcx_palette.as_deref() {
                                apply_pcx_palette_override(&mut sel, &data, pal, ctx);
                            }
                        }

                        if self.deep_search_enabled {
                            for searcher in &self.searchers {
                                let name = result.filename.as_deref().unwrap_or("");
                                if searcher.can_search(name) {
                                    let hits = searcher.search(&data, "");
                                    sel.content_matches.extend(hits);
                                }
                            }
                        }

                        sel.data = Some(data);
                    }
                    Err(e) => {
                        sel.load_error = Some(e);
                    }
                }
                self.selected = Some(sel);
                self.bg_rx = None;
                self.loading = false;
            }
            Err(mpsc::TryRecvError::Empty) => {
                // Still working: poll again in 100ms (not every frame).
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            Err(mpsc::TryRecvError::Disconnected) => {
                // Thread dropped without sending: treat as cancelled.
                self.bg_rx = None;
                self.loading = false;
            }
        }
    }

    // ── Handler actions ────────────────────────────────────────────────────────

    pub fn open_game_dir(&mut self, path: std::path::PathBuf) {
        self.cancel_bg();

        // Drop the previous game's handler and any per-game state right
        // away so the UI can't keep serving stale data (or chewing memory
        // for two archives at once) while the new bg thread is loading.
        // Searches and selections become no-ops until the new handler
        // arrives in the `Opened` branch.
        self.handler = None;
        self.listings.clear();
        self.creature_skins = Default::default();
        self.locales = Default::default();
        self.spell_names = Default::default();
        self.character_looks = Default::default();
        self.search_results.clear();
        self.selected = None;
        self.browsed_folder = None;
        self.multi_selected.clear();
        self.expanded.clear();
        self.expansion_dirty = true;
        self.pcx_palette = None;
        self.pcx_palette_name = None;
        self.pending_preview_override = None;
        self.pending_audio_action = None;
        if let Some(Some(player)) = self.audio_player.as_mut() {
            player.stop();
        }

        // Detect products (fast, stays on UI thread).
        let products = CascConfig::detect_products(&path);
        self.detected_products = products.clone();

        let product = if products.iter().any(|p| p == &self.product) {
            self.product.clone()
        } else if let Some(first) = products.into_iter().next() {
            self.product = first.clone();
            first
        } else {
            if self.product.is_empty() {
                self.product = "wow".into();
            }
            self.product.clone()
        };

        self.status = format!("Opening {}…", path.display());
        self.loading = true;

        let (tx, rx) = mpsc::channel();
        let cancel = self.cancel.clone();
        self.bg_rx = Some(rx);

        std::thread::spawn(move || {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            match CascHandler::open_local(&path, &product) {
                Ok(handler) => {
                    if !cancel.load(Ordering::Relaxed) {
                        let _ = tx.send(BgResult::Opened { handler, path });
                    }
                }
                Err(e) => {
                    let _ = tx.send(BgResult::OpenError(format!(
                        "Error opening {}: {e}",
                        path.display()
                    )));
                }
            }
        });
    }

    /// Load TACT decryption keys from a user-supplied key file.
    ///
    /// Keys land in the shared runtime table, so they apply to the already-open
    /// archive immediately: encrypted files that previously failed with
    /// "missing TACT key" will open on the next click without reopening.
    pub fn load_tact_keys(&mut self, path: std::path::PathBuf) {
        match rustydemon_lib::key_service::load_keys_from_file(&path) {
            Ok(0) => {
                self.status = format!(
                    "No keys found in {}. Expected 'KEYNAME KEYVALUE' lines.",
                    path.display()
                );
            }
            Ok(n) => {
                self.status = format!("Loaded {n} TACT key(s) from {}.", path.display());
            }
            Err(e) => {
                self.status = format!("Failed to read {}: {e}", path.display());
            }
        }
    }

    /// Use the table definitions in this file, and show the selected file
    /// again with them.
    pub fn load_table_definitions(&mut self, path: &std::path::Path) {
        self.status = match crate::preview::db_preview::load(path) {
            Ok(n) => format!("Loaded the column names of {n} tables."),
            Err(e) => e,
        };
        self.spell_names = Default::default();
        self.pending_preview_override = self.selected.as_ref().map(|s| s.preview_override);
    }

    pub fn load_listfile(&mut self, path: std::path::PathBuf) {
        if self.handler.is_none() {
            self.status = "Open a game directory first.".into();
            return;
        }
        self.cancel_bg();
        self.status = format!("Loading listfile {}…", path.display());
        self.loading = true;

        // Snapshot the fdid→hash map so the bg thread can resolve hashes
        // without borrowing the handler.
        let fdid_hashes = self.handler.as_ref().unwrap().fdid_hash_snapshot();

        let (tx, rx) = mpsc::channel();
        let cancel = self.cancel.clone();
        self.bg_rx = Some(rx);

        std::thread::spawn(move || {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            // Lossy decode: community listfiles are mostly ASCII but
            // occasionally contain non-UTF-8 bytes (Latin-1 path fragments,
            // stray binary). Strict read_to_string fails the whole file;
            // lossy decode keeps every valid path and replaces only the
            // bad bytes inside whichever line they appear on.
            match std::fs::read(&path) {
                Ok(bytes) => {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    let content = String::from_utf8_lossy(&bytes);
                    let (filenames, tree) =
                        rustydemon_lib::prepare_listfile(&content, &fdid_hashes);
                    let _ = tx.send(BgResult::ListfileLoaded {
                        filenames,
                        tree,
                        path,
                    });
                }
                Err(e) => {
                    let _ = tx.send(BgResult::ListfileError(format!(
                        "Failed to read listfile: {e}"
                    )));
                }
            }
        });
    }

    /// Run a search and populate `search_results`.
    ///
    /// Auto-detects whether `search_text` is a glob pattern (contains `*`,
    /// `?`, `{`, or `[`) and dispatches accordingly: globs resolve against
    /// the virtual file tree via [`PathQuery`](rustydemon_lib::PathQuery),
    /// everything else uses the existing case-insensitive substring search
    /// over the root manifest.
    pub fn run_search(&mut self) {
        if self.handler.is_none() {
            return;
        }
        self.cancel_bg();
        self.browsed_folder = None;
        self.search_results.clear();
        self.loading = true;
        self.status = format!("Searching for {:?}…", self.search_text);

        let handler = Arc::clone(self.handler.as_ref().unwrap());
        let query = self.search_text.clone();
        let (tx, rx) = mpsc::channel();
        self.bg_rx = Some(rx);

        std::thread::spawn(move || {
            let results = handler.search_by_text(&query, 500);
            let _ = tx.send(BgResult::SearchComplete { results, query });
        });
    }

    /// Run the full global (deep) search: every entry, optionally searching
    /// inside container files.
    pub fn run_deep_search(&mut self) {
        if self.handler.is_none() {
            return;
        }
        self.cancel_bg();
        self.search_results.clear();
        self.loading = true;
        self.status = format!("Deep searching for {:?}…", self.search_text);

        let handler = Arc::clone(self.handler.as_ref().unwrap());
        let query = self.search_text.clone();
        let (tx, rx) = mpsc::channel();
        self.bg_rx = Some(rx);

        std::thread::spawn(move || {
            let results = handler.search_by_text(&query, 0);
            let _ = tx.send(BgResult::SearchComplete { results, query });
        });
    }

    /// Select the file with this FileDataID, as if it were clicked in the
    /// tree.  Says so in the status bar when the archive has no such file.
    pub fn open_file_data_id(&mut self, id: u32, ctx: &Context) {
        let Some(handler) = self.handler.as_ref() else {
            return;
        };
        let hash = rustydemon_lib::jenkins96::file_data_id_hash(id);
        match handler.search_by_hash(hash).into_iter().next() {
            Some(result) => self.select_result(result, ctx),
            None => self.status = format!("File {id} is not in this archive."),
        }
    }

    /// Select a search result and load its raw bytes in the background.
    pub fn select_result(&mut self, result: SearchResult, _ctx: &Context) {
        if self.handler.is_none() {
            return;
        }

        // Cancel any previous file load.
        self.cancel_bg();

        let handler = self.handler.as_ref().unwrap();
        let ckey = result.ckey;
        let (tx, rx) = mpsc::channel();
        self.bg_rx = Some(rx);
        self.loading = true;

        if handler.is_static_container() {
            // Static containers: load synchronously (fast path, no .idx).
            let data = handler.open_by_ckey(&ckey).map_err(|e| format!("{e}"));
            let _ = tx.send(BgResult::FileLoaded { result, data });
            return;
        }

        // A data table exists once per language under one id, and parts of it
        // can be locked with a key nobody has.  Take the installed language's
        // copy, and what can be read of it.
        let table = result
            .filename
            .as_deref()
            .is_some_and(|n| n.to_ascii_lowercase().ends_with(".db2"))
            .then_some(result.file_data_id)
            .flatten();
        if let Some(id) = table {
            let (handler, cancel) = (Arc::clone(handler), self.cancel.clone());
            std::thread::spawn(move || {
                let data = handler
                    .open_text_file_by_fdid_partial(id)
                    .map(|f| f.data)
                    .map_err(|e| format!("{e}"));
                if !cancel.load(Ordering::Relaxed) {
                    let _ = tx.send(BgResult::FileLoaded { result, data });
                }
            });
            return;
        }

        // Fast hash lookups stay on the UI thread; the heavy I/O + BLTE
        // decompression runs on a background thread.
        let prepared = match handler.prepare_load(&ckey) {
            Ok(p) => p,
            Err(e) => {
                let _ = tx.send(BgResult::FileLoaded {
                    result,
                    data: Err(format!("{e}")),
                });
                return;
            }
        };

        let cancel = self.cancel.clone();

        std::thread::spawn(move || {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            let data = prepared.execute().map_err(|e| format!("{e}"));
            if !cancel.load(Ordering::Relaxed) {
                let _ = tx.send(BgResult::FileLoaded { result, data });
            }
        });
    }

    /// Export all multi-selected files to a directory (background thread).
    pub fn export_selected(&mut self) {
        let handler = match self.handler.as_ref() {
            Some(h) => h,
            None => return,
        };

        if self.multi_selected.is_empty() {
            return;
        }

        let Some(dest) = rfd::FileDialog::new()
            .set_title("Export Selected Files")
            .pick_folder()
        else {
            return;
        };

        // Prepare all work items on the UI thread (fast hash lookups).
        let total = self.multi_selected.len();
        let items =
            self.prepare_export_items(handler, self.multi_selected.iter().copied().collect());
        let missing = total - items.len();

        self.cancel_bg();
        self.status = format!("Exporting {total} files…");
        self.loading = true;

        let (tx, rx) = mpsc::channel();
        let cancel = self.cancel.clone();
        self.bg_rx = Some(rx);

        let owned = self.handler.clone();
        std::thread::spawn(move || {
            let (ok, fail, converted) = run_export(&items, &dest, &cancel, owned.as_deref());
            if !cancel.load(Ordering::Relaxed) {
                let _ = tx.send(BgResult::ExportComplete {
                    ok,
                    fail,
                    missing,
                    converted,
                    label: format!("{total} selected files"),
                });
            }
        });
    }

    /// Export all files in the currently browsed folder (background thread).
    pub fn export_folder(&mut self) {
        let handler = match self.handler.as_ref() {
            Some(h) => h,
            None => return,
        };

        let folder_path = match &self.browsed_folder {
            Some(p) => p.clone(),
            None => return,
        };

        let root_folder = match handler.root_folder.as_ref() {
            Some(f) => f,
            None => return,
        };

        let folder = if folder_path.is_empty() {
            root_folder
        } else {
            match root_folder.navigate(&folder_path) {
                Some(f) => f,
                None => return,
            }
        };

        let Some(dest) = rfd::FileDialog::new()
            .set_title("Export Folder")
            .pick_folder()
        else {
            return;
        };

        let mut hashes = Vec::new();
        collect_file_hashes(folder, &mut hashes);
        let total = hashes.len();

        let items = self.prepare_export_items(handler, hashes);
        let missing = total - items.len();

        self.cancel_bg();
        self.status = format!("Exporting {total} files from {folder_path}…");
        self.loading = true;

        let (tx, rx) = mpsc::channel();
        let cancel = self.cancel.clone();
        self.bg_rx = Some(rx);

        let owned = self.handler.clone();
        std::thread::spawn(move || {
            let (ok, fail, converted) = run_export(&items, &dest, &cancel, owned.as_deref());
            if !cancel.load(Ordering::Relaxed) {
                let _ = tx.send(BgResult::ExportComplete {
                    ok,
                    fail,
                    missing,
                    converted,
                    label: folder_path,
                });
            }
        });
    }

    /// Prepare export work items: resolve hashes to filenames + PreparedLoads.
    fn prepare_export_items(&self, handler: &CascHandler, hashes: Vec<u64>) -> Vec<ExportItem> {
        let mut items = Vec::with_capacity(hashes.len());
        for hash in hashes {
            let filename = handler
                .filename(hash)
                .unwrap_or("unknown")
                .replace('\\', "/");

            let entries = handler.search_by_hash(hash);
            let Some(entry) = entries.first() else {
                continue;
            };

            if let Ok(prepared) = handler.prepare_load(&entry.ckey) {
                items.push(ExportItem { filename, prepared });
            }
        }
        items
    }
}

// ── eframe::App ────────────────────────────────────────────────────────────────

impl eframe::App for CascExplorerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        // Apply any viewer-override swap requested on the previous frame
        // BEFORE we start drawing.  Doing this at the top of update()
        // guarantees the old `PreviewOutput`'s texture handle is dropped
        // while no egui paint command references it: dropping mid-frame
        // crashes wgpu with "Texture has been destroyed".
        if let Some(new_override) = self.pending_preview_override.take() {
            crate::ui::preview::apply_preview_override(self, new_override, ctx);
        }
        publish_window_name(ctx);
        self.apply_pending_audio();
        self.poll_background(ctx);
        let content = crate::ui::draw(ui, self);
        crate::viewport3d::show_window(ctx, &mut self.viewport3d_open, content);
        crate::ui::model_window::show(ctx, self);
        crate::ui::table::show_window(ctx, self);
    }
}

// ── Helpers ────────────────────────────────────────────────────────────────────

/// Window title, shared by the native window and the accessibility root.
pub const APP_TITLE: &str = "Rusty Demon - Game Explorer";

/// The window's app id on Linux: the name of the desktop entry the
/// packages install (`rustydemon.desktop`).
pub const APP_ID: &str = "rustydemon";

/// Give the accessibility root node the window title.
///
/// egui creates the root as an unnamed `Window`, so without this the
/// window has an empty accessible name and can't be found by title.
pub fn publish_window_name(ctx: &egui::Context) {
    ctx.accesskit_node_builder(egui::accesskit_root_id(), |node| {
        node.set_label(APP_TITLE);
    });
}

/// Status-bar summary for a finished batch export.
///
/// `missing` counts requested files the archive couldn't resolve (not in the
/// root manifest, or no local data), which never reach the export thread.
fn export_status_converted(
    ok: usize,
    fail: usize,
    missing: usize,
    converted: usize,
    label: &str,
) -> String {
    let base = export_status(ok, fail, missing, label);
    if converted == 0 {
        base
    } else {
        format!("{base}, {converted} also as OBJ or PNG")
    }
}

fn export_status(ok: usize, fail: usize, missing: usize, label: &str) -> String {
    if missing == 0 {
        format!("Exported {ok} files from {label} ({fail} failed)")
    } else {
        format!("Exported {ok} files from {label} ({fail} failed, {missing} not in this build)")
    }
}

/// Execute a batch of prepared exports on a background thread.
fn run_export(
    items: &[ExportItem],
    dest: &std::path::Path,
    cancel: &AtomicBool,
    handler: Option<&CascHandler>,
) -> (usize, usize, usize) {
    let mut ok = 0usize;
    let mut fail = 0usize;
    let mut converted = 0usize;

    // Diablo Immortal meshes and textures are also written as OBJ or PNG,
    // which needs the registry and sibling files.
    let repo = handler.and_then(CascHandler::mpk_repository);
    let by_name = |path: &str| handler?.open_file_by_name(path).ok();
    let none = |_: u32| None;
    let no_info = |_: &str| None;
    let no_skins = || None;
    let messiah_repo = || repo.clone();
    let siblings = crate::preview::SiblingFetcher {
        by_name: &by_name,
        by_fdid: &none,
        texture_info: &no_info,
        monster_skins: &no_skins,
        character: &|| Ok(None),
        messiah_repo: &messiah_repo,
        frostbite_look: &|mesh| crate::preview::frostbite_mesh::look_up(handler, mesh),
    };

    for item in items {
        if cancel.load(Ordering::Relaxed) {
            break;
        }

        let Some(out_path) = export_destination(dest, &item.filename) else {
            fail += 1;
            continue;
        };
        if let Some(parent) = out_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }

        match read_and_write_export(&item.prepared, &out_path) {
            Ok(data) => {
                ok += 1;
                if repo.is_some()
                    && matches!(
                        crate::preview::messiah::convert_for_export(
                            &item.filename,
                            &data,
                            &siblings,
                            &out_path,
                        ),
                        Ok(Some(_))
                    )
                {
                    converted += 1;
                }
            }
            Err(_) => fail += 1,
        }
    }

    (ok, fail, converted)
}

/// Where an archive's file is written: below `dest`, whatever its name
/// says. `None` when the name leaves nothing to write to.
fn export_destination(dest: &std::path::Path, filename: &str) -> Option<std::path::PathBuf> {
    Some(dest.join(rustydemon_lib::export_path(filename)?))
}

/// Read a file from the archive, write it to disk, and hand back its bytes.
fn read_and_write_export(
    prepared: &PreparedLoad,
    out_path: &std::path::Path,
) -> Result<Vec<u8>, String> {
    let data = prepared.execute_ref().map_err(|e| format!("{e}"))?;
    std::fs::write(out_path, &data).map_err(|e| format!("{e}"))?;
    Ok(data)
}

fn collect_file_hashes(folder: &rustydemon_lib::CascFolder, out: &mut Vec<u64>) {
    for file in folder.files.values() {
        out.push(file.hash);
    }
    for sub in folder.folders.values() {
        collect_file_hashes(sub, out);
    }
}

/// What the status line adds for an install read with a patch laid over
/// it: the patch's folder under `Update`, so a mod manager's merged patch
/// can be told from the game's own.
fn patch_note(patch_data_dir: Option<&std::path::Path>) -> String {
    patch_data_dir
        .and_then(|dir| dir.parent()?.file_name()?.to_str())
        .map(|folder| format!("  patch={folder}"))
        .unwrap_or_default()
}

#[cfg(test)]
mod patch_note_tests {
    use super::patch_note;
    use std::path::Path;

    #[test]
    fn an_install_read_with_a_patch_names_the_patch_folder() {
        let dir = Path::new("game")
            .join("Update")
            .join("Patch_ModManagerMerge")
            .join("Data");
        assert_eq!(patch_note(Some(&dir)), "  patch=Patch_ModManagerMerge");
    }

    #[test]
    fn an_install_without_a_patch_adds_nothing() {
        assert_eq!(patch_note(None), "");
    }
}

#[cfg(test)]
mod export_status_tests {
    use super::{export_status, export_status_converted};

    #[test]
    fn plain_when_everything_resolved() {
        assert_eq!(
            export_status(5, 1, 0, "6 selected files"),
            "Exported 5 files from 6 selected files (1 failed)"
        );
    }

    /// Diablo Immortal meshes and textures also get an OBJ or PNG.
    #[test]
    fn says_how_many_were_converted() {
        assert_eq!(
            export_status_converted(5, 0, 0, 3, "5 selected files"),
            "Exported 5 files from 5 selected files (0 failed), 3 also as OBJ or PNG"
        );
        assert_eq!(
            export_status_converted(5, 0, 0, 0, "5 selected files"),
            "Exported 5 files from 5 selected files (0 failed)"
        );
    }

    /// Issue #3: 678 files selected, none present in the build.  The status
    /// must say so instead of "Exported 0 files from 0 selected files".
    #[test]
    fn reports_files_missing_from_build() {
        assert_eq!(
            export_status(0, 0, 678, "678 selected files"),
            "Exported 0 files from 678 selected files (0 failed, 678 not in this build)"
        );
    }
}

#[cfg(test)]
mod window_name_tests {
    use super::{publish_window_name, APP_TITLE};

    /// The accessibility root must carry the window title, or automation
    /// and screen readers can't find the window by name.
    #[test]
    fn root_node_carries_the_window_title() {
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        let out = crate::ui::a11y::testing::frame(&ctx, |ui| {
            publish_window_name(ui.ctx());
        });
        let update = out;
        let root = update
            .nodes
            .iter()
            .find(|(_, n)| n.role() == egui::accesskit::Role::Window)
            .expect("root window node");
        assert_eq!(root.1.label(), Some(APP_TITLE));
    }

    /// The app opens more kinds of archive than a title can list, so the
    /// title names none of them.
    #[test]
    fn the_title_names_no_one_kind_of_archive() {
        assert_eq!(APP_TITLE, "Rusty Demon - Game Explorer");
    }
}

#[cfg(test)]
mod export_destination_tests {
    use super::export_destination;
    use std::path::{Component, Path};

    #[test]
    fn a_hostile_name_is_written_below_the_chosen_folder() {
        let dest = Path::new("/chosen");
        for name in [
            "../../../.config/autostart/x.desktop",
            "/home/deck/.bashrc",
            "a/../../../b",
            "C:/Users/x/y.txt",
        ] {
            let out = export_destination(dest, name).expect(name);
            assert!(out.starts_with(dest), "{name:?} gave {out:?}");
            assert!(
                out.components().all(|c| !matches!(c, Component::ParentDir)),
                "{name:?} gave {out:?}"
            );
        }
        assert_eq!(export_destination(dest, "../.."), None);
    }
}
