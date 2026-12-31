// Not yet moved to checked indexing and arithmetic.
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use std::{
    collections::HashMap,
    io::{BufRead, BufReader, Read},
    path::Path,
};

use crate::{
    error::CascError,
    game::GameType,
    types::{LocaleFlags, Md5Hash},
};

// ── KeyValueConfig ─────────────────────────────────────────────────────────────

/// A `key = value [value …]` configuration file (build config, CDN config).
///
/// Lines starting with `#` and blank lines are ignored.  Each key maps to a
/// list of whitespace-separated values on the right-hand side.
#[derive(Debug, Default)]
pub struct KeyValueConfig {
    data: HashMap<String, Vec<String>>,
}

impl KeyValueConfig {
    /// Parse from any `Read` source.
    pub fn from_reader<R: Read>(reader: R) -> Result<Self, CascError> {
        let mut cfg = KeyValueConfig::default();
        for line in BufReader::new(reader).lines() {
            let line = line?;
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            let eq = line.find('=').ok_or_else(|| {
                CascError::Config(format!("KeyValueConfig: no '=' in line: {line}"))
            })?;

            let key = line[..eq].trim().to_string();
            let right = line[eq + 1..].trim();
            let vals: Vec<String> = right.split_ascii_whitespace().map(str::to_owned).collect();

            cfg.data.insert(key, vals);
        }
        Ok(cfg)
    }

    /// Look up a key, returning `None` if absent.
    pub fn get(&self, key: &str) -> Option<&Vec<String>> {
        self.data.get(key)
    }

    /// Shorthand for `get(key).and_then(|v| v.first())`.
    pub fn get_first(&self, key: &str) -> Option<&str> {
        self.data.get(key)?.first().map(String::as_str)
    }

    /// Iterate all key-value pairs.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Vec<String>)> {
        self.data.iter().map(|(k, v)| (k.as_str(), v))
    }
}

// ── VerBarConfig ───────────────────────────────────────────────────────────────

/// A pipe-and-bar configuration table, used by `.build.info`, `versions`, and
/// `cdns` responses.
///
/// The first non-comment line defines column headers in `Name!TYPE:SIZE`
/// format.  Subsequent lines are data rows.
#[derive(Debug, Default)]
pub struct VerBarConfig {
    columns: Vec<String>,
    rows: Vec<HashMap<String, String>>,
}

impl VerBarConfig {
    /// Parse from any `Read` source.
    ///
    /// Supports both pipe-delimited (Battle.net) and tab-delimited (Steam)
    /// `.build.info` formats.
    pub fn from_reader<R: Read>(reader: R) -> Result<Self, CascError> {
        let mut cfg = VerBarConfig::default();
        let mut first_row = true;
        let mut delimiter = '|';

        for line in BufReader::new(reader).lines() {
            let line = line?;
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }

            // Auto-detect delimiter from the header row: if the line has no
            // pipes but does contain tabs, switch to tab-delimited mode.
            if first_row && !line.contains('|') && line.contains('\t') {
                delimiter = '\t';
            }

            let tokens: Vec<&str> = line.split(delimiter).collect();

            if first_row {
                // header row: strip type annotations after '!'
                cfg.columns = tokens
                    .iter()
                    .map(|t| {
                        let name = t.split('!').next().unwrap_or(*t);
                        name.replace(' ', "")
                    })
                    .collect();
                first_row = false;
            } else {
                let mut row = HashMap::new();
                for (col, val) in cfg.columns.iter().zip(tokens.iter()) {
                    row.insert(col.clone(), val.trim().to_string());
                }
                cfg.rows.push(row);
            }
        }

        Ok(cfg)
    }

    /// Return the value of `column` in the first row where `filter_col ==
    /// filter_val`, or in the first row if no filter column exists.
    pub fn get(&self, filter_col: &str, filter_val: &str, column: &str) -> Option<&str> {
        if self.rows.is_empty() {
            return None;
        }

        let has_filter = self.columns.iter().any(|c| c == filter_col);

        if has_filter {
            self.rows.iter().find_map(|row| {
                if row.get(filter_col).map(String::as_str) == Some(filter_val) {
                    row.get(column).map(String::as_str)
                } else {
                    None
                }
            })
        } else {
            self.rows.first()?.get(column).map(String::as_str)
        }
    }

    /// Iterate all rows.
    pub fn rows(&self) -> &[HashMap<String, String>] {
        &self.rows
    }

    /// Number of data rows.
    pub fn count(&self) -> usize {
        self.rows.len()
    }

    /// All values of `column` across every row (skips rows where the column is absent).
    pub fn all_values(&self, column: &str) -> impl Iterator<Item = &str> + use<'_> {
        let col = column.to_owned();
        self.rows
            .iter()
            .filter_map(move |r| r.get(&col).map(String::as_str))
    }
}

// ── CascConfig ─────────────────────────────────────────────────────────────────

/// Parsed configuration for a local CASC installation.
///
/// The language of the text an install has on disk, from the `Tags` column
/// of its `.build.info` row.
///
/// The column lists what was installed, one group per kind of content,
/// groups joined by `:`.  A group reads like
/// `Windows x86_64 US? acct-USA? geoip-US? enUS text?`: the word before
/// `text?` is the language.  Several text groups give several languages.
/// `None` when no group names a language this library knows.
pub fn text_locale_of_tags(tags: &str) -> Option<LocaleFlags> {
    let mut found = LocaleFlags::NONE;
    for group in tags.split(':') {
        let mut words = group.split_ascii_whitespace().rev();
        if words.next() != Some("text?") {
            continue;
        }
        if let Some(locale) = words.next().and_then(LocaleFlags::from_code) {
            found |= locale;
        }
    }
    (!found.is_empty()).then_some(found)
}

/// Loads and cross-references `.build.info`, the build config, and the CDN
/// config from the game's data folder.
#[derive(Debug)]
pub struct CascConfig {
    /// Root of the game installation (parent of the data folder).
    pub base_path: std::path::PathBuf,
    /// Detected game type.
    pub game_type: GameType,
    /// Product UID (e.g. `"wow"`, `"d3"`).
    pub product: String,
    /// Active build configuration (there is usually exactly one).
    pub build: KeyValueConfig,
    /// CDN configuration.
    pub cdn: KeyValueConfig,
    /// Actual on-disk name of the data folder (`Data`, `data`, `SC2Data`,
    /// etc.).  Case-insensitive match against whatever `base_path` contains,
    /// so D2R's lowercase `data/` works on case-sensitive filesystems like
    /// Linux without regressing games that ship `Data/`.  `None` for
    /// installations loaded via [`Self::load_local_static`], which resolve
    /// their container directory differently.
    data_folder: Option<String>,
    /// CDN host list from `.build.info` (`level3.blizzard.com`, etc.).
    /// Populated by [`Self::load_local`] so the optional CDN fetcher can
    /// construct download URLs without re-parsing `.build.info`.
    cdn_hosts: Vec<String>,
    /// CDN URL path from `.build.info` (e.g. `tpr/osi` for D2R).
    cdn_path: String,
    /// The language of the installed text; see [`text_locale_of_tags`].
    text_locale: Option<LocaleFlags>,
}

impl CascConfig {
    /// Read the product UIDs present in a `.build.info` file without fully
    /// loading the installation.
    ///
    /// Returns a list of internal product UIDs (e.g. `"fenris"` for D4,
    /// `"wow"` for World of Warcraft).  Returns an empty vec if the file does
    /// not exist or has no `Product` column.
    pub fn detect_products(base_path: impl AsRef<Path>) -> Vec<String> {
        // Diablo Immortal ships no `.build.info`; its MPK packages name it.
        let mpk_index = base_path
            .as_ref()
            .join("Package")
            .join("MPK")
            .join("Resources.mpkinfo");
        if mpk_index.is_file() {
            return vec!["anbs".to_owned()];
        }
        if Self::is_frostbite(base_path.as_ref()) {
            return vec!["dai".to_owned()];
        }
        if Self::is_swtor(base_path.as_ref()) {
            return vec!["swtor".to_owned()];
        }
        if Self::is_unreal(base_path.as_ref()) {
            return vec!["unreal".to_owned()];
        }
        let path = base_path.as_ref().join(".build.info");
        let Ok(file) = std::fs::File::open(&path) else {
            // Steam's static containers have no `.build.info` to ask.
            return Self::static_product(base_path.as_ref())
                .into_iter()
                .collect();
        };
        let Ok(info) = VerBarConfig::from_reader(file) else {
            return vec![];
        };
        let mut products: Vec<String> = info
            .all_values("Product")
            .filter(|s| !s.is_empty())
            .map(std::borrow::ToOwned::to_owned)
            .collect();

        // If the Product column was empty or missing, try to infer the product
        // from the CDN path (e.g. "tpr/fenris" → "fenris").
        if products.is_empty() {
            products = info
                .all_values("CDNPath")
                .filter_map(|p| p.strip_prefix("tpr/"))
                .filter(|s| !s.is_empty())
                .map(std::borrow::ToOwned::to_owned)
                .collect();
        }

        // Last resort: older games (e.g. SC:R) may have no Product or CDNPath
        // columns.  Infer from the directory name.
        if products.is_empty() {
            let dir = base_path
                .as_ref()
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase();
            let inferred = match dir.as_str() {
                "starcraft" => Some("s1"),
                "starcraft ii" => Some("s2"),
                "heroes of the storm" => Some("hero"),
                "hearthstone" => Some("hs"),
                _ => None,
            };
            if let Some(uid) = inferred {
                products.push(uid.to_owned());
            }
        }

        products
    }

    /// The `.build.config` of a Steam-style static-container install: in the
    /// game folder itself or in its `Data` folder, however that is cased
    /// (Diablo IV ships `Data`, Diablo II: Resurrected `data`).
    pub fn static_build_config(base_path: &Path) -> Option<std::path::PathBuf> {
        let data = resolve_folder_case(base_path, "Data");
        [
            base_path.join(".build.config"),
            base_path.join(data).join(".build.config"),
        ]
        .into_iter()
        .find(|p| p.is_file())
    }

    /// Product UID of a static-container install, `None` when `base_path`
    /// is not one.  The config rarely names its product, so the game's
    /// executable decides.
    pub fn static_product(base_path: &Path) -> Option<String> {
        Self::load_local_static(base_path)
            .ok()
            .filter(Self::is_static_container)
            .map(|c| c.product)
    }

    /// Load a Steam-style static-container installation.
    ///
    /// Static containers ship only a `.build.config` file (typically under
    /// `<base>/Data/.build.config`). There is no `.build.info`, no CDN
    /// config, and no separate build/CDN hash keys.  The resulting
    /// [`CascConfig`] has empty `cdn` and the build config parsed directly
    /// from `.build.config`.
    pub fn load_local_static(base_path: impl AsRef<Path>) -> Result<Self, CascError> {
        let base_path = base_path.as_ref().to_path_buf();

        let build_cfg_path = Self::static_build_config(&base_path).ok_or_else(|| {
            CascError::Config(format!(
                "No .build.config found under {}",
                base_path.display()
            ))
        })?;

        let build = KeyValueConfig::from_reader(std::fs::File::open(&build_cfg_path)?)?;

        let product = build
            .get_first("build-uid")
            .map_or_else(|| product_by_exe(&base_path).to_owned(), str::to_owned);
        let game_type = GameType::from_uid(&product).unwrap_or(GameType::DiabloIV);

        Ok(CascConfig {
            base_path,
            game_type,
            product,
            build,
            cdn: KeyValueConfig::default(),
            data_folder: None,
            cdn_hosts: Vec::new(),
            text_locale: None,
            cdn_path: String::new(),
        })
    }

    /// Config for a Diablo Immortal install, whose content lives in Messiah
    /// MPK packages rather than CASC.  There is no build or CDN config to read.
    /// Whether `base_path` is a Frostbite install: a catalogue beside a
    /// layout table under `Data/`.
    pub fn is_frostbite(base_path: impl AsRef<Path>) -> bool {
        let data = base_path.as_ref().join("Data");
        data.join("cas.cat").is_file() && data.join("layout.toc").is_file()
    }

    /// Stand-in config for a Frostbite install, which has no build files.
    pub fn for_frostbite(base_path: impl AsRef<Path>) -> Self {
        CascConfig {
            game_type: GameType::DragonAgeInquisition,
            product: "dai".to_owned(),
            ..Self::for_mpk(base_path)
        }
    }

    /// Whether `base_path` is a Star Wars: The Old Republic install: an
    /// `Assets` folder with a MYP archive in it.
    pub fn is_swtor(base_path: impl AsRef<Path>) -> bool {
        rustydemon_myp::is_install(base_path.as_ref())
    }

    /// Stand-in config for an Old Republic install, which has no build files.
    pub fn for_swtor(base_path: impl AsRef<Path>) -> Self {
        CascConfig {
            game_type: GameType::OldRepublic,
            product: "swtor".to_owned(),
            ..Self::for_mpk(base_path)
        }
    }

    /// Whether `base_path` is the install of an Unreal Engine 4 game whose
    /// paks open: a project folder with `Content/Paks` and a pak in it.
    pub fn is_unreal(base_path: impl AsRef<Path>) -> bool {
        rustydemon_unreal::is_install(base_path.as_ref())
    }

    /// Stand-in config for an Unreal install, which has no build files.
    pub fn for_unreal(base_path: impl AsRef<Path>) -> Self {
        CascConfig {
            game_type: GameType::Unreal,
            product: "unreal".to_owned(),
            ..Self::for_mpk(base_path)
        }
    }

    pub fn for_mpk(base_path: impl AsRef<Path>) -> Self {
        CascConfig {
            base_path: base_path.as_ref().to_path_buf(),
            game_type: GameType::Anbs,
            product: "anbs".to_owned(),
            build: KeyValueConfig::default(),
            cdn: KeyValueConfig::default(),
            data_folder: None,
            cdn_hosts: Vec::new(),
            text_locale: None,
            cdn_path: String::new(),
        }
    }

    /// Load a local CASC installation.
    ///
    /// `base_path` should be the directory that contains the `.build.info`
    /// file (typically the game's installation root).
    pub fn load_local(base_path: impl AsRef<Path>, product: &str) -> Result<Self, CascError> {
        let base_path = base_path.as_ref().to_path_buf();

        // ── .build.info ────────────────────────────────────────────────────
        let build_info_path = base_path.join(".build.info");
        let build_info =
            VerBarConfig::from_reader(std::fs::File::open(&build_info_path).map_err(|e| {
                CascError::Config(format!(
                    "Cannot open .build.info at {}: {e}",
                    build_info_path.display()
                ))
            })?)?;

        // Resolve the effective product UID:
        //   1. Try the row where Product == product (exact match).
        //   2. If no exact match, try the row whose Product UID *starts with* product
        //      (e.g. user types "fenris", file has "fenris_beta").
        //   3. If still no match, fall back to the first row (single-product installs).
        // In all cases we use the UID actually stored in the file for game-type detection
        // so the caller doesn't need to know Blizzard's internal code names.
        let has_product_col = build_info.columns.iter().any(|c| c == "Product");

        let resolved_product: String = if has_product_col {
            // Exact match first.
            if build_info.get("Product", product, "Product").is_some() && !product.is_empty() {
                product.to_owned()
            } else {
                // Prefix/fallback: pick the first row whose UID starts with `product`,
                // or, if nothing matches at all, use the first row's UID.
                let from_product = build_info
                    .all_values("Product")
                    .filter(|s| !s.is_empty())
                    .find(|uid| uid.starts_with(product) || product.starts_with(*uid))
                    .or_else(|| build_info.all_values("Product").find(|s| !s.is_empty()));

                // If Product values are all empty, infer from CDN path
                // (e.g. "tpr/fenris" → "fenris").
                from_product
                    .or_else(|| {
                        build_info
                            .all_values("CDNPath")
                            .find_map(|p| p.strip_prefix("tpr/").filter(|s| !s.is_empty()))
                    })
                    .map_or_else(|| product.to_owned(), std::borrow::ToOwned::to_owned)
            }
        } else {
            // Older format: no Product column, fall back to passed-in product.
            product.to_owned()
        };

        let game_type = GameType::from_uid(&resolved_product)?;

        let expected_folder = game_type.data_folder().ok_or_else(|| {
            CascError::Config(format!(
                "Game type {game_type:?} has no known local data folder"
            ))
        })?;

        // Resolve the actual on-disk casing.  D2R ships lowercase `data/`
        // where every other Blizzard game ships `Data/`: on Linux that's
        // the difference between "opens" and "No such file or directory".
        // Falls back to the expected casing if we can't read the base dir,
        // which matches the old hard-coded behaviour.
        let data_folder = resolve_folder_case(&base_path, expected_folder);

        // Extract CDN info up front so the config-blob opener can fall back
        // to CDN when a blob isn't cached locally (common after a game update).
        let pick_col = |col: &str| -> String {
            build_info
                .get("Product", &resolved_product, col)
                .or_else(|| {
                    build_info
                        .rows()
                        .first()
                        .and_then(|r| r.get(col).map(String::as_str))
                })
                .unwrap_or("")
                .to_owned()
        };
        let cdn_hosts: Vec<String> = pick_col("CDNHosts")
            .split_ascii_whitespace()
            .map(std::borrow::ToOwned::to_owned)
            .collect();
        let cdn_path = pick_col("CDNPath");
        let text_locale = text_locale_of_tags(&pick_col("Tags"));

        // Helper: open a two-level hash-keyed config file (aa/bb/aabb…).
        // Falls back to CDN (when the `cdn` feature is enabled) so a fresh
        // install or post-update state where the blob isn't yet cached locally
        // can still open the archive.  The fetched blob is written into the
        // game's own config tree so subsequent opens are local.
        let data_folder_ref = &data_folder;
        let config_dir = base_path.join(data_folder_ref).join("config");
        let open_config = |key: &str| -> Result<std::fs::File, CascError> {
            let path = config_dir.join(&key[..2]).join(&key[2..4]).join(key);
            if path.is_file() {
                return std::fs::File::open(&path).map_err(|e| {
                    CascError::Config(format!("Cannot open config {}: {e}", path.display()))
                });
            }
            // Not cached locally: try CDN.
            #[cfg(feature = "cdn")]
            if !cdn_hosts.is_empty() && !cdn_path.is_empty() {
                match crate::cdn::CdnFetcher::new(
                    cdn_hosts.clone(),
                    cdn_path.clone(),
                    config_dir.clone(),
                ) {
                    Ok(fetcher) => {
                        fetcher.fetch_config_key(key, &config_dir)?;
                        return std::fs::File::open(&path).map_err(|e| {
                            CascError::Config(format!(
                                "Cannot open config {} (after CDN fetch): {e}",
                                path.display()
                            ))
                        });
                    }
                    Err(e) => {
                        return Err(CascError::Config(format!(
                            "Cannot open config {}: not cached locally and CDN init failed: {e}",
                            path.display()
                        )));
                    }
                }
            }
            Err(CascError::Config(format!(
                "Cannot open config {}: not cached locally{}",
                path.display(),
                if cfg!(feature = "cdn") {
                    " and no CDN hosts available"
                } else {
                    " (cdn feature disabled)"
                }
            )))
        };

        // ── Build config ───────────────────────────────────────────────────
        let build_key = build_info
            .get("Product", &resolved_product, "BuildKey")
            .or_else(|| {
                build_info
                    .rows()
                    .first()?
                    .get("BuildKey")
                    .map(String::as_str)
            })
            .ok_or_else(|| CascError::Config("BuildKey missing from .build.info".into()))?
            .to_lowercase();
        require_config_key("BuildKey", &build_key)?;

        let build = KeyValueConfig::from_reader(open_config(&build_key)?)?;

        // ── CDN config ─────────────────────────────────────────────────────
        let cdn_key = build_info
            .get("Product", &resolved_product, "CDNKey")
            .or_else(|| build_info.rows().first()?.get("CDNKey").map(String::as_str))
            .ok_or_else(|| CascError::Config("CDNKey missing from .build.info".into()))?
            .to_lowercase();
        require_config_key("CDNKey", &cdn_key)?;

        let cdn = KeyValueConfig::from_reader(open_config(&cdn_key)?)?;

        Ok(CascConfig {
            base_path,
            game_type,
            product: resolved_product,
            build,
            cdn,
            data_folder: Some(data_folder),
            cdn_hosts,
            cdn_path,
            text_locale,
        })
    }

    /// CDN host names from `.build.info` (e.g. `level3.blizzard.com`).
    /// Empty for static-container installs loaded via [`Self::load_local_static`].
    pub fn cdn_hosts(&self) -> &[String] {
        &self.cdn_hosts
    }

    /// The language of the text this install has on disk, when its
    /// `.build.info` says.  Files that exist once per language (the game's
    /// data tables) should be opened in this one: the others are not on
    /// disk.
    pub fn text_locale(&self) -> Option<LocaleFlags> {
        self.text_locale
    }

    /// CDN URL path from `.build.info` (e.g. `tpr/osi`).  Empty for
    /// static-container installs.
    pub fn cdn_path(&self) -> &str {
        &self.cdn_path
    }

    /// First build config key = `file-index` value, if present.  D2R 3.1.2+
    /// uses this to point at an archive-style index listing loose metadata
    /// blobs (ENCODING, DOWNLOAD, TVFS root) stored at CDN paths, not in
    /// any `data.NNN` archive.
    pub fn file_index_hash(&self) -> Option<&str> {
        self.cdn.get_first("file-index")
    }

    // ── Build config accessors ─────────────────────────────────────────────

    fn build_hex_key(&self, field: &str) -> Option<Md5Hash> {
        let hex = self.build.get_first(field)?;
        Md5Hash::from_hex(hex)
    }

    /// Content key for the root manifest.
    pub fn root_ckey(&self) -> Option<Md5Hash> {
        self.build_hex_key("root")
    }

    /// Content key for the VFS root (used by D4, OW2, and other newer titles
    /// that set `root = 00…00`).
    pub fn vfs_root_ckey(&self) -> Option<Md5Hash> {
        let hex = self.build.get_first("vfs-root")?;
        Md5Hash::from_hex(hex)
    }

    /// Encoding key for the VFS root.
    pub fn vfs_root_ekey(&self) -> Option<Md5Hash> {
        let vals = self.build.get("vfs-root")?;
        vals.get(1).and_then(|s| Md5Hash::from_hex(s))
    }

    /// All `vfs-N` entries from the build config as `(ckey, ekey)` pairs.
    ///
    /// These are the sub-directory VFS roots that can be recursively referenced
    /// from the primary VFS root.
    pub fn vfs_root_list(&self) -> Vec<(Md5Hash, Md5Hash)> {
        let mut out = Vec::new();
        for (key, vals) in self.build.iter() {
            // Match vfs-root and vfs-<digits>
            let is_vfs = key == "vfs-root"
                || (key.starts_with("vfs-") && key[4..].bytes().all(|b| b.is_ascii_digit()));
            if !is_vfs || vals.len() < 2 {
                continue;
            }
            if let (Some(ckey), Some(ekey)) =
                (Md5Hash::from_hex(&vals[0]), Md5Hash::from_hex(&vals[1]))
            {
                out.push((ckey, ekey));
            }
        }
        out
    }

    /// Returns `true` when the build config uses a VFS root **exclusively**
    /// instead of a traditional root manifest.
    ///
    /// True only when `vfs-root` is present AND the `root` field is absent
    /// or all-zero.  That's the D4 / Overwatch case: those games have no
    /// legacy root manifest at all.
    ///
    /// Games like retail WoW ship BOTH a real non-zero `root` (valid MFST)
    /// **and** a populated `vfs-root` used for other purposes, and for
    /// those the traditional root wins.  D2R 3.1.2 is similar shape (both
    /// fields populated) but its `root` is a legacy stub that no current
    /// root handler recognises; those cases get picked up by a TVFS
    /// fallback in `CascHandler::open_local` when `root::load()` returns
    /// the Dummy handler.
    pub fn is_vfs_root(&self) -> bool {
        self.vfs_root_ekey().is_some() && self.root_ckey().is_none_or(|h| h.is_zero())
    }

    /// Returns `true` when the build config describes a static container
    /// (Steam D4 / Overwatch): no `encoding` field, and `key-layout-index-bits`
    /// defines bit layouts used to encode storage location directly in each EKey.
    pub fn is_static_container(&self) -> bool {
        self.build.get_first("key-layout-index-bits").is_some()
            && self.build.get("encoding").is_none()
    }

    /// Number of bits from the top of the EKey's high u64 used to select a
    /// key-layout.  Returns `None` if the build config does not define key-layouts.
    pub fn key_layout_index_bits(&self) -> Option<u8> {
        self.build.get_first("key-layout-index-bits")?.parse().ok()
    }

    /// Return all `key-layout-N` entries as (index, [chunkBits, archiveBits, offsetBits, flags]).
    ///
    /// The 4th value (`flags`) is the offset alignment: `0` means byte-level
    /// offsets into `-meta.dat`, and `4096` means 4 KiB-aligned offsets into
    /// `-payload.dat`.
    pub fn key_layouts(&self) -> Vec<(u8, Vec<u32>)> {
        let mut out = Vec::new();
        for (key, vals) in self.build.iter() {
            let Some(rest) = key.strip_prefix("key-layout-") else {
                continue;
            };
            if rest == "index-bits" {
                continue;
            }
            let Ok(idx) = rest.parse::<u8>() else {
                continue;
            };
            let parsed: Vec<u32> = vals.iter().filter_map(|v| v.parse().ok()).collect();
            if parsed.len() >= 3 {
                out.push((idx, parsed));
            }
        }
        out.sort_by_key(|(i, _)| *i);
        out
    }

    /// Content key for the encoding file.
    pub fn encoding_ckey(&self) -> Option<Md5Hash> {
        self.build_hex_key("encoding")
    }

    /// Encoding key for the encoding file (used to open it before the encoding
    /// table itself is loaded).
    pub fn encoding_ekey(&self) -> Option<Md5Hash> {
        let vals = self.build.get("encoding")?;
        vals.get(1).and_then(|s| Md5Hash::from_hex(s))
    }

    /// Content key for the install manifest.
    pub fn install_ckey(&self) -> Option<Md5Hash> {
        self.build_hex_key("install")
    }

    /// Content key for the download manifest.
    pub fn download_ckey(&self) -> Option<Md5Hash> {
        self.build_hex_key("download")
    }

    /// List of CDN archive IDs.
    pub fn archives(&self) -> &[String] {
        self.cdn
            .get("archives")
            .map_or(&[], std::vec::Vec::as_slice)
    }

    /// Name of the on-disk data folder (`Data`, `data`, `SC2Data`, etc.).
    ///
    /// Resolved case-insensitively at load time by [`load_local`](Self::load_local)
    /// so D2R's lowercase `data/` works on Linux.  For installs loaded via
    /// [`load_local_static`](Self::load_local_static) we fall back to the
    /// game type's expected casing since the static container path is
    /// resolved separately.
    fn data_folder_name(&self) -> &str {
        if let Some(name) = self.data_folder.as_deref() {
            return name;
        }
        self.game_type.data_folder().unwrap_or("Data")
    }

    /// Local data folder path (e.g. `<base>/Data/data/`).
    pub fn data_path(&self) -> std::path::PathBuf {
        self.base_path.join(self.data_folder_name()).join("data")
    }

    /// Secondary "ecache" storage introduced by D2R 3.1.2 for loose
    /// metadata blobs (ENCODING, DOWNLOAD, root manifests, TVFS tables).
    ///
    /// Returns the path whether or not the directory exists: callers
    /// should pass it to [`LocalIndexHandler::load_multi`](crate::local_index::LocalIndexHandler::load_multi)
    /// which silently skips missing storages.
    pub fn ecache_path(&self) -> std::path::PathBuf {
        self.base_path.join(self.data_folder_name()).join("ecache")
    }

    /// Directory holding archive-style `<hash>.index` files (D2R 3.1.2+).
    ///
    /// Each `.index` file here corresponds to one CDN archive listed in
    /// [`Self::archives`]; its entries describe (ekey → archive_offset +
    /// encoded_size) mappings for the files packed into that archive.
    /// Returns the path whether or not the directory exists.
    pub fn archive_indices_path(&self) -> std::path::PathBuf {
        self.base_path.join(self.data_folder_name()).join("indices")
    }

    /// Root directory for static-container chunk subfolders.
    ///
    /// Steam D4 stores its chunk directories directly under `<base>/Data/`,
    /// without the extra `data/` level used by traditional local installs.
    /// If the `.build.config` itself lives in `<base>/`, that directory is
    /// returned instead.
    pub fn static_container_path(&self) -> std::path::PathBuf {
        // Prefer <base>/Data if it exists, otherwise use <base> directly.
        let data_dir = self
            .base_path
            .join(resolve_folder_case(&self.base_path, "Data"));
        if data_dir.is_dir() {
            data_dir
        } else {
            self.base_path.clone()
        }
    }

    /// Local config folder path.
    pub fn config_path(&self) -> std::path::PathBuf {
        self.base_path.join(self.data_folder_name()).join("config")
    }

    /// Local indices folder path.
    pub fn indices_path(&self) -> std::path::PathBuf {
        self.base_path.join(self.data_folder_name()).join("indices")
    }
}

/// Whether `key` is a config key: 32 hex digits, the MD5 of the file it
/// names. A key is used as a file name and in a URL, so nothing else is
/// let through.
pub(crate) fn is_config_key(key: &str) -> bool {
    Md5Hash::from_hex(key).is_some()
}

/// Refuse a `.build.info` value that is not a config key.
fn require_config_key(field: &str, key: &str) -> Result<(), CascError> {
    if is_config_key(key) {
        Ok(())
    } else {
        Err(CascError::Config(format!(
            "{field} in .build.info is not a 32-digit hash: {key:?}"
        )))
    }
}

/// Case-insensitive directory lookup: return the on-disk name of a
/// subdirectory in `base` whose lowercase matches `expected.to_lowercase()`.
///
/// Falls back to `expected` unchanged if the directory can't be read (e.g.
/// permission denied) or no case-insensitive match is found.  That fallback
/// preserves the old hard-coded behaviour and surfaces the failure at the
/// next file-open error rather than masking it here.
fn resolve_folder_case(base: &Path, expected: &str) -> String {
    let expected_lower = expected.to_ascii_lowercase();

    // Fast path: the expected casing exists as-is.  Avoids a directory scan
    // on every load for the overwhelmingly common case.
    if base.join(expected).is_dir() {
        return expected.to_owned();
    }

    // Scan the base directory for a case-insensitive match.
    if let Ok(entries) = std::fs::read_dir(base) {
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if !ft.is_dir() {
                continue;
            }
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if name_str.to_ascii_lowercase() == expected_lower {
                return name_str.to_owned();
            }
        }
    }

    expected.to_owned()
}

/// Product UID of a static-container install whose config does not name
/// one.  Diablo IV ("fenris") is the default: it was the first such game.
fn product_by_exe(base_path: &Path) -> &'static str {
    if base_path.join("D2R.exe").is_file() {
        "osi"
    } else {
        "fenris"
    }
}

#[cfg(test)]
mod resolve_folder_case_tests {
    use super::resolve_folder_case;
    use std::fs;

    #[test]
    fn fast_path_exact_match() {
        let tmp = tempdir();
        fs::create_dir(tmp.path().join("Data")).unwrap();
        assert_eq!(resolve_folder_case(tmp.path(), "Data"), "Data");
    }

    // The two case-variant tests need a case-sensitive filesystem.  macOS
    // volumes are case-insensitive by default, so "Data" already resolves
    // to "data"/"DATA" there and the fast path answers first.
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn lowercase_fallback() {
        let tmp = tempdir();
        fs::create_dir(tmp.path().join("data")).unwrap();
        assert_eq!(resolve_folder_case(tmp.path(), "Data"), "data");
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn uppercase_variant() {
        let tmp = tempdir();
        fs::create_dir(tmp.path().join("DATA")).unwrap();
        assert_eq!(resolve_folder_case(tmp.path(), "Data"), "DATA");
    }

    #[test]
    fn missing_directory_returns_expected() {
        let tmp = tempdir();
        assert_eq!(resolve_folder_case(tmp.path(), "Data"), "Data");
    }

    /// Minimal temp-dir helper so we don't add a dev-dependency on `tempfile`.
    fn tempdir() -> TempDir {
        // Process id + counter, not a timestamp: tests run in parallel and
        // coarse clocks hand two of them the same directory.
        static N: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let mut path = std::env::temp_dir();
        path.push(format!(
            "rustydemon-case-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        TempDir { path }
    }

    struct TempDir {
        path: std::path::PathBuf,
    }

    impl TempDir {
        fn path(&self) -> &std::path::Path {
            &self.path
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

#[cfg(test)]
mod text_locale_tests {
    use super::text_locale_of_tags;
    use crate::types::LocaleFlags;

    #[test]
    fn the_word_before_text_is_the_language() {
        let tags = "Windows x86_64 US? acct-USA? geoip-US? enUS speech?:\
                    Windows x86_64 US? acct-USA? geoip-US? enUS text?";
        assert_eq!(text_locale_of_tags(tags), Some(LocaleFlags::EN_US));
    }

    #[test]
    fn speech_alone_is_not_text() {
        // German voices, no text group at all.
        assert_eq!(text_locale_of_tags("Windows x86_64 EU? deDE speech?"), None);
    }

    #[test]
    fn several_text_groups_give_several_languages() {
        let tags = "Windows EU? deDE text?:Windows EU? frFR text?:Windows EU? deDE speech?";
        assert_eq!(
            text_locale_of_tags(tags),
            Some(LocaleFlags::DE_DE | LocaleFlags::FR_FR)
        );
    }

    #[test]
    fn an_unknown_language_or_no_tags_is_none() {
        assert_eq!(text_locale_of_tags("Windows xxYY text?"), None);
        assert_eq!(text_locale_of_tags("text?"), None);
        assert_eq!(text_locale_of_tags(""), None);
    }
}

#[cfg(test)]
mod static_install_tests {
    use super::CascConfig;
    use crate::game::GameType;
    use std::fs;

    const D2R_CONFIG: &str = "# Static Build Configuration\n\n\
        vfs-root = dcdf5a6b329dd2dc41357f3a03d5d824 a5ebfef2622d96d913001100004fc713\n\
        key-layout-index-bits = 0\nkey-layout-0 = 8 8 40 1\n";

    /// A folder laid out like Steam's Diablo II: Resurrected.
    fn d2r(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rd-static-cfg-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data")).unwrap();
        fs::write(dir.join("data/.build.config"), D2R_CONFIG).unwrap();
        fs::write(dir.join("D2R.exe"), "").unwrap();
        dir
    }

    #[test]
    fn a_build_config_in_a_lowercase_data_folder_is_found() {
        let dir = d2r("found");
        // Case-insensitive filesystems answer to `Data` as well, so ask what
        // the paths lead to and not how they are spelled.
        let found = CascConfig::static_build_config(&dir);
        let container = CascConfig::load_local_static(&dir).map(|c| c.static_container_path());
        let config_found = found.is_some_and(|p| p.is_file());
        let container_holds_it = container.is_ok_and(|p| p.join(".build.config").is_file());
        fs::remove_dir_all(&dir).unwrap();
        assert!(config_found);
        assert!(container_holds_it);
    }

    #[test]
    fn a_static_install_with_d2r_exe_is_diablo_ii_resurrected() {
        let dir = d2r("product");
        let config = CascConfig::load_local_static(&dir);
        let products = CascConfig::detect_products(&dir);
        fs::remove_dir_all(&dir).unwrap();
        let config = config.unwrap();
        assert_eq!(config.product, "osi");
        assert_eq!(config.game_type, GameType::DiabloIIResurrected);
        assert_eq!(products, vec!["osi".to_owned()]);
    }

    #[test]
    fn a_static_install_without_a_known_exe_is_still_diablo_iv() {
        let dir = d2r("fenris");
        fs::remove_file(dir.join("D2R.exe")).unwrap();
        let config = CascConfig::load_local_static(&dir);
        let products = CascConfig::detect_products(&dir);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(config.unwrap().product, "fenris");
        assert_eq!(products, vec!["fenris".to_owned()]);
    }
}

#[cfg(test)]
mod config_key_tests {
    use super::CascConfig;
    use std::fs;

    /// The keys in `.build.info` name a file to open and a file to
    /// download, so anything that is not a hash is refused.
    #[test]
    fn a_build_key_that_is_a_path_is_refused() {
        let dir = std::env::temp_dir().join(format!("rd-cfg-key-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("Data")).unwrap();
        let outside = dir.join("outside.txt");
        fs::write(&outside, "root = 00\n").unwrap();
        let key = outside.to_string_lossy();
        fs::write(
            dir.join(".build.info"),
            format!("Product!STRING:0|BuildKey!HEX:16|CDNKey!HEX:16\nwow|{key}|{key}\n"),
        )
        .unwrap();

        let loaded = CascConfig::load_local(&dir, "wow");
        fs::remove_dir_all(&dir).unwrap();

        let Err(err) = loaded else {
            panic!("a path was taken as a config key");
        };
        let err = err.to_string();
        assert!(err.contains("BuildKey"), "{err}");
    }
}
