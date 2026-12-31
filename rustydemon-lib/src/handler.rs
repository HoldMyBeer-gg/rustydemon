// Not yet moved to checked indexing and arithmetic.
#![allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]

use std::{
    collections::HashMap,
    fs,
    io::{Cursor, Read, Seek, SeekFrom},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use rustydemon_frostbite::FrostbiteError;
use rustydemon_messiah::repository::Repository;
use rustydemon_mpk::{MpkArchive, MpkError};

use crate::{
    blte,
    config::CascConfig,
    encoding::EncodingHandler,
    entry::{build_tree, parse_listfile, CascFolder},
    error::CascError,
    jenkins96::jenkins96,
    local_index::LocalIndexHandler,
    root::{self, tvfs::TvfsRootHandler, RootHandler},
    static_container::StaticContainer,
    types::{LocaleFlags, Md5Hash},
};

// How many bytes precede the BLTE payload in each data.NNN block.
const DATA_HEADER_BYTES: u64 = 30;

/// Parse a listfile and build the filename map + folder tree off-thread.
///
/// Entries with a FileDataID that `fdid_hashes` doesn't contain are dropped
/// when `fdid_hashes` is non-empty: they aren't in this build.
///
/// Call [`CascHandler::fdid_hash_snapshot`] to obtain `fdid_hashes` before
/// spawning the background thread, then pass the result to
/// [`CascHandler::apply_listfile`] on the UI thread.
pub fn prepare_listfile(
    content: &str,
    fdid_hashes: &HashMap<u32, u64>,
) -> (HashMap<u64, String>, CascFolder) {
    let mut filenames = HashMap::new();
    let mut entries: Vec<(u64, String, Option<u32>)> = Vec::new();

    // A root that indexes by FileDataID is authoritative: a listfile line
    // whose ID it doesn't know names a file this build doesn't ship (the
    // community listfile covers every WoW product), so leave it out of the
    // tree.  Roots without FileDataIDs can't be checked; fall back to the
    // name hash for those, and for path-only lines.
    let root_has_fdids = !fdid_hashes.is_empty();

    for (path, fdid) in parse_listfile(content) {
        let hash = match fdid.and_then(|id| fdid_hashes.get(&id).copied()) {
            Some(h) => h,
            None if fdid.is_some() && root_has_fdids => continue,
            None => jenkins96(&path),
        };

        filenames.insert(hash, path.clone());
        entries.push((hash, path, fdid));
    }

    let tree = build_tree(entries);
    (filenames, tree)
}

/// Top-level CASC storage handler for local installations.
///
/// Loads the index files, encoding table, and root manifest from a game
/// directory, then exposes methods to open and extract individual files.
///
/// # Example
///
/// ```no_run
/// use rustydemon_lib::{CascHandler, LocaleFlags};
///
/// let mut casc = CascHandler::open_local("/path/to/game", "wow")?;
/// casc.set_locale(LocaleFlags::EN_US);
///
/// let data = casc.open_file_by_name("Interface/Glues/Models/UI_MainMenu/UI_MainMenu.m2")?;
/// println!("Read {} bytes", data.len());
/// # Ok::<(), rustydemon_lib::CascError>(())
/// ```
pub struct CascHandler {
    /// Parsed configuration (paths, keys, etc.).
    pub config: CascConfig,

    /// Encoding table: absent for static-container installations.
    encoding: Option<EncodingHandler>,
    /// Local index files (`*.idx`): absent for static-container installations.
    local_index: Option<LocalIndexHandler>,
    /// Static container backend: present only for Steam D4/OW-style builds.
    /// Wrapped in `Arc` so `PreparedLoad` can clone-and-ship a handle to a
    /// background thread for batch extraction.
    static_container: Option<Arc<StaticContainer>>,
    /// Messiah MPK packages: present only for Diablo Immortal.  Keys from
    /// [`root::mpk::key_for`] index into it.
    mpk: Option<Arc<MpkArchive>>,
    /// A Frostbite install: present only for Dragon Age: Inquisition.  Keys
    /// from [`root::frostbite::key_for`] index into it.
    frostbite: Option<Arc<root::frostbite::FrostbiteStore>>,
    /// MYP archives: present only for Star Wars: The Old Republic.  Keys
    /// from [`root::myp::key_for`] index into it.
    myp: Option<Arc<root::myp::MypStore>>,
    /// The paks of an Unreal Engine game.  Keys from
    /// [`root::unreal::key_for`] index into it.
    unreal: Option<Arc<root::unreal::UnrealStore>>,
    /// Diablo Immortal's resource registry: names, types and dependencies
    /// of everything in the MPK packages.
    mpk_repository: Option<Arc<Repository>>,
    /// Optional CDN fallback fetcher.  Only present when the `cdn` feature
    /// is compiled in and the install's `.build.info` carries CDN host
    /// info.  Used to load D2R 3.1.2+ loose metadata blobs that aren't in
    /// any local `.idx` or `.index` file.  Wrapped in `Arc` so
    /// `PreparedLoad` can clone-and-ship it to a background thread.
    #[cfg(feature = "cdn")]
    cdn: Option<std::sync::Arc<crate::cdn::CdnFetcher>>,
    pub(crate) root: Box<dyn RootHandler>,

    /// Active locale filter applied to root lookups.
    locale: LocaleFlags,

    /// Navigable file tree (populated after [`CascHandler::load_listfile`]).
    pub root_folder: Option<CascFolder>,

    /// Flat hash → filename map (populated from listfile).
    pub(crate) filenames: HashMap<u64, String>,

    /// Cached open file handles for data.NNN archives (lazily opened).
    #[allow(dead_code)]
    data_files: Mutex<HashMap<u32, fs::File>>,

    /// Whether to validate MD5 hashes during BLTE decoding.
    pub validate_hashes: bool,

    /// D4-only: parsed `Texture-Base-Global.dat` descriptor index. Populated
    /// best-effort at archive open; absent for non-D4 installs or builds
    /// where the file is missing/encrypted.
    pub(crate) texture_base_index:
        Option<std::sync::Arc<crate::root::d4_texture::TextureBaseIndex>>,
}

impl CascHandler {
    /// Open a local CASC installation.
    ///
    /// This loads the index files, encoding file, and root manifest.  It does
    /// *not* load a listfile; call [`CascHandler::load_listfile`] separately.
    pub fn open_local(
        base_path: impl AsRef<std::path::Path>,
        product: &str,
    ) -> Result<Self, CascError> {
        let base_path = base_path.as_ref();

        // Diablo Immortal: Battle.net lays down a CASC skeleton, but the
        // content ships in Messiah MPK packages under `Package/MPK/`.
        let mpk_dir = base_path.join("Package").join("MPK");
        if mpk_dir.join("Resources.mpkinfo").is_file() {
            return Self::finish_mpk(base_path, &mpk_dir);
        }
        if CascConfig::is_frostbite(base_path) {
            return Self::finish_frostbite(base_path);
        }
        if CascConfig::is_swtor(base_path) {
            return Self::finish_myp(base_path);
        }
        if CascConfig::is_unreal(base_path) {
            return Self::finish_unreal(base_path);
        }

        // Steam-style static-container installs ship only a `.build.config`
        // (no `.build.info`, no CDN config).  Detect that case by looking
        // for the file directly and route to the static path.
        let has_build_info = base_path.join(".build.info").is_file();
        let has_static_cfg = CascConfig::static_build_config(base_path).is_some();

        if has_static_cfg {
            // Prefer the static container path whenever a `.build.config`
            // exists: even if `.build.info` is also present (Windows Steam
            // D4 ships both, but only the static config has key-layout fields).
            // Use if-let so a malformed/non-static `.build.config` falls
            // through to the `.build.info` path rather than hard-erroring.
            if let Ok(static_config) = CascConfig::load_local_static(base_path) {
                if static_config.is_static_container() {
                    return Self::finish_static(static_config);
                }
            }
        }

        if !has_build_info {
            return Err(CascError::Config(format!(
                "No .build.info found in {}",
                base_path.display()
            )));
        }

        let config = CascConfig::load_local(base_path, product)?;

        // ── Local index (primary + optional ecache) ───────────────────────
        // D2R 3.1.2 splits its CASC across two storages: the traditional
        // `<data>/data/` (game assets) and a new `<data>/ecache/` (loose
        // metadata: ENCODING, DOWNLOAD, root manifests, TVFS tables).
        // `load_multi` silently skips directories that don't exist so
        // passing both unconditionally is safe for every other game.
        let data_path = config.data_path();
        let ecache_path = config.ecache_path();
        let mut local_index =
            LocalIndexHandler::load_multi(&[data_path.as_path(), ecache_path.as_path()])?;

        // D2R 3.1.2+ ships archive-style `<hash>.index` files alongside
        // the legacy `.idx` files.  If present, merge their entries into
        // the index map so reads can resolve ekeys against `data.NNN`
        // files via the CDN config's `archives = ...` ordering.  Called
        // AFTER load_multi so legacy `.idx` entries take precedence on
        // conflict (first-seen wins).
        let indices_path = config.archive_indices_path();
        if indices_path.is_dir() {
            let archive_hashes = config.archives();
            if !archive_hashes.is_empty() {
                local_index.merge_archive_indices(&indices_path, archive_hashes, 0)?;
            }
        }

        // ── Optional CDN fallback fetcher ─────────────────────────────────
        // Built before loading ENCODING so the encoding load path itself
        // can fall back to CDN: required for D2R 3.1.2+ where ENCODING
        // lives in `file-index` as a loose CDN blob, not in any local
        // `data.NNN` archive.
        #[cfg(feature = "cdn")]
        let cdn_fetcher: Option<std::sync::Arc<crate::cdn::CdnFetcher>> =
            if !config.cdn_hosts().is_empty() && !config.cdn_path().is_empty() {
                let cache_dir = config.data_path().join("cdn-cache");
                match crate::cdn::CdnFetcher::new(
                    config.cdn_hosts().to_vec(),
                    config.cdn_path().to_owned(),
                    cache_dir,
                ) {
                    Ok(f) => Some(std::sync::Arc::new(f)),
                    Err(e) => {
                        eprintln!("cdn disabled: {e}");
                        None
                    }
                }
            } else {
                None
            };

        // Fallback read: try the local index first, then CDN (when the
        // `cdn` feature is compiled in and a fetcher was built).  Used for
        // ENCODING and for the legacy root manifest: both can be loose
        // blobs on D2R 3.1.2+.
        #[allow(unused_variables)] // cdn arg is unused when feature is off
        let read_metadata_blob = |ekey: &Md5Hash| -> Result<Vec<u8>, CascError> {
            match local_index.read_block(ekey) {
                Ok(bytes) => Ok(bytes),
                Err(local_err) => {
                    #[cfg(feature = "cdn")]
                    if let Some(fetcher) = cdn_fetcher.as_ref() {
                        let at = local_index.cdn_archive_location(ekey);
                        match fetcher.fetch_block(ekey, at.as_ref()) {
                            Ok(bytes) => return Ok(bytes),
                            Err(cdn_err) => {
                                return Err(CascError::Config(format!(
                                    "read {} failed locally ({local_err}) and via CDN ({cdn_err})",
                                    ekey.to_hex()
                                )));
                            }
                        }
                    }
                    Err(local_err)
                }
            }
        };

        // ── Encoding file ──────────────────────────────────────────────────
        let enc_ekey = config
            .encoding_ekey()
            .ok_or_else(|| CascError::Config("build config missing encoding ekey".into()))?;

        let enc_data = read_metadata_blob(&enc_ekey)?;
        let enc_decoded = blte::decode(&enc_data, &enc_ekey, false)?;
        let encoding = EncodingHandler::from_reader(Cursor::new(enc_decoded))?;

        // ── Root manifest ──────────────────────────────────────────────────
        let root_handler: Box<dyn RootHandler> = if config.is_vfs_root() {
            // Newer TVFS-based root (D4, OW2, etc.).
            let vfs_ekey = config
                .vfs_root_ekey()
                .ok_or_else(|| CascError::Config("build config missing vfs-root ekey".into()))?;

            let vfs_list = config.vfs_root_list();

            let opener = crate::root::tvfs::LocalFileOpener {
                encoding: &encoding,
                local_index: &local_index,
                #[cfg(feature = "cdn")]
                cdn: cdn_fetcher.clone(),
            };

            let tvfs = TvfsRootHandler::load(&vfs_ekey, &vfs_list, &opener)?;
            Box::new(tvfs) as Box<dyn RootHandler>
        } else {
            // Traditional root manifest (WoW, D3 and others).
            let root_ckey = config
                .root_ckey()
                .ok_or_else(|| CascError::Config("build config missing root ckey".into()))?;

            let root_ekey = encoding
                .best_ekey(&root_ckey)
                .ok_or_else(|| CascError::EncodingNotFound(root_ckey.to_hex()))?;

            let root_data = read_metadata_blob(&root_ekey)?;

            let root_decoded = blte::decode(&root_data, &root_ekey, false)?;

            // Diablo III: the root only names sub-roots, so loading it needs
            // to open further files by content key. Those are read from local
            // storage only: sub-roots for locales that are not installed are
            // missing there, and asking the CDN for each one costs seconds
            // apiece only to be skipped.
            let mut handler = if root::d3::is_d3_root(&root_decoded) {
                let open = |ckey: &Md5Hash| -> Result<Vec<u8>, CascError> {
                    let ekey = encoding
                        .best_ekey(ckey)
                        .ok_or_else(|| CascError::EncodingNotFound(ckey.to_hex()))?;
                    blte::decode(&local_index.read_block(&ekey)?, &ekey, false)
                };
                Box::new(root::d3::D3RootHandler::load(&root_decoded, open)?)
                    as Box<dyn RootHandler>
            } else {
                root::load(root_decoded)?
            };

            // Fallback 1: D2R 3.1.2+ ships a non-zero `root` that's a
            // legacy stub no current root handler recognises, plus a real
            // `vfs-root` alongside.  When the traditional root returns
            // Dummy AND the build config has a vfs-root entry, try TVFS
            // before giving up on the root manifest.  Retail WoW also
            // ships both fields populated, but its `root` is a valid
            // MFST so this branch never fires there: MFST wins and WoW
            // keeps working.
            if handler.type_name() == "Dummy" && config.vfs_root_ekey().is_some() {
                let vfs_ekey = config.vfs_root_ekey().unwrap();
                let vfs_list = config.vfs_root_list();
                let opener = crate::root::tvfs::LocalFileOpener {
                    encoding: &encoding,
                    local_index: &local_index,
                    #[cfg(feature = "cdn")]
                    cdn: cdn_fetcher.clone(),
                };
                match TvfsRootHandler::load(&vfs_ekey, &vfs_list, &opener) {
                    Ok(tvfs) => {
                        eprintln!(
                            "root fallback: TVFS loaded ({} entries); legacy root was unrecognised",
                            tvfs.count()
                        );
                        handler = Box::new(tvfs);
                    }
                    Err(e) => {
                        eprintln!("root fallback: TVFS failed: {e}");
                    }
                }
            }

            // Fallback 2: if the root manifest format still isn't
            // recognised (e.g. SC1 Remastered), use the INSTALL manifest
            // as the authoritative file list.  Every CASC install has one.
            if handler.type_name() == "Dummy" {
                match load_install_as_root(&config, &encoding, &local_index) {
                    Ok(install) => {
                        eprintln!(
                            "root fallback: INSTALL loaded ({} entries)",
                            install.count()
                        );
                        handler = Box::new(install);
                    }
                    Err(e) => {
                        eprintln!("root fallback: INSTALL failed: {e}");
                    }
                }
            }

            handler
        };

        let mut handler = CascHandler {
            config,
            encoding: Some(encoding),
            local_index: Some(local_index),
            static_container: None,
            mpk: None,
            frostbite: None,
            myp: None,
            unreal: None,
            mpk_repository: None,
            #[cfg(feature = "cdn")]
            cdn: cdn_fetcher,
            root: root_handler,
            locale: LocaleFlags::ALL_WOW,
            root_folder: None,
            filenames: HashMap::new(),
            data_files: Mutex::new(HashMap::new()),
            validate_hashes: false,
            texture_base_index: None,
        };
        handler.try_load_texture_base_index();
        Ok(handler)
    }

    /// Open a local static-container install (Steam Diablo IV / Overwatch).
    ///
    /// Static containers have no `.idx` index files and no encoding file:
    /// every EKey encodes its own storage location through the `key-layout-*`
    /// bit fields in the build config.  The VFS root is loaded directly from
    /// the container using the EKey-driven backend.
    fn finish_static(config: CascConfig) -> Result<Self, CascError> {
        // Static containers store chunk directories (`000/`, `001/`, …)
        // directly under `<base>/Data/`, one level higher than the
        // traditional `<base>/Data/data/` layout.
        let container = Arc::new(StaticContainer::from_config(
            config.static_container_path(),
            &config,
        )?);

        // ── VFS root ───────────────────────────────────────────────────────
        // Static containers use a TVFS-only layout: there is no `root` field,
        // only `vfs-root` + `vfs-N` entries.
        let vfs_ekey = config
            .vfs_root_ekey()
            .ok_or_else(|| CascError::Config("static container: vfs-root missing".into()))?;
        let vfs_list = config.vfs_root_list();

        let opener = crate::root::tvfs::StaticFileOpener {
            container: &container,
        };

        let tvfs = TvfsRootHandler::load(&vfs_ekey, &vfs_list, &opener)?;

        let mut handler = CascHandler {
            config,
            encoding: None,
            local_index: None,
            static_container: Some(container),
            mpk: None,
            frostbite: None,
            myp: None,
            unreal: None,
            mpk_repository: None,
            #[cfg(feature = "cdn")]
            cdn: None,
            root: Box::new(tvfs),
            locale: LocaleFlags::ALL,
            root_folder: None,
            filenames: HashMap::new(),
            data_files: Mutex::new(HashMap::new()),
            validate_hashes: false,
            texture_base_index: None,
        };
        handler.try_load_texture_base_index();
        Ok(handler)
    }

    /// Build a handler over a Diablo Immortal install's MPK packages.
    fn finish_mpk(
        base_path: &std::path::Path,
        mpk_dir: &std::path::Path,
    ) -> Result<Self, CascError> {
        let archive = MpkArchive::open(mpk_dir).map_err(mpk_error)?;
        // Best effort: without the registry, files keep their GUID names.
        let repository = archive
            .entries()
            .iter()
            .position(|e| e.path == "Package/resource.repository")
            .and_then(|i| archive.read(i).ok())
            .and_then(|bytes| Repository::parse(&bytes).ok())
            .map(Arc::new);
        let root = root::mpk::MpkRootHandler::new(&archive, repository.as_deref());
        Ok(CascHandler {
            config: CascConfig::for_mpk(base_path),
            encoding: None,
            local_index: None,
            static_container: None,
            mpk: Some(Arc::new(archive)),
            frostbite: None,
            myp: None,
            unreal: None,
            mpk_repository: repository,
            #[cfg(feature = "cdn")]
            cdn: None,
            root: Box::new(root),
            locale: LocaleFlags::ALL,
            root_folder: None,
            filenames: HashMap::new(),
            data_files: Mutex::new(HashMap::new()),
            validate_hashes: false,
            texture_base_index: None,
        })
    }

    /// Build a handler over a Frostbite install.
    fn finish_frostbite(base_path: &std::path::Path) -> Result<Self, CascError> {
        let archive = rustydemon_frostbite::Archive::open(base_path).map_err(frostbite_error)?;
        let (store, root) = root::frostbite::FrostbiteStore::new(archive);
        let store = Arc::new(store);
        // What a mesh wears is found through indexes that take seconds to
        // build on a whole game; start them now, off this thread.
        let warm = Arc::clone(&store);
        std::thread::spawn(move || warm.archive().index_looks());
        Ok(CascHandler {
            config: CascConfig::for_frostbite(base_path),
            encoding: None,
            local_index: None,
            static_container: None,
            mpk: None,
            frostbite: Some(store),
            myp: None,
            unreal: None,
            mpk_repository: None,
            #[cfg(feature = "cdn")]
            cdn: None,
            root: Box::new(root),
            locale: LocaleFlags::ALL,
            root_folder: None,
            filenames: HashMap::new(),
            data_files: Mutex::new(HashMap::new()),
            validate_hashes: false,
            texture_base_index: None,
        })
    }

    /// Open the install of an Unreal Engine game: every pak under it.
    fn finish_unreal(base_path: &std::path::Path) -> Result<Self, CascError> {
        let install = rustydemon_unreal::Install::open(base_path).map_err(unreal_error)?;
        let (store, root) = root::unreal::UnrealStore::new(install);
        Ok(CascHandler {
            config: CascConfig::for_unreal(base_path),
            encoding: None,
            local_index: None,
            static_container: None,
            mpk: None,
            frostbite: None,
            myp: None,
            unreal: Some(Arc::new(store)),
            mpk_repository: None,
            #[cfg(feature = "cdn")]
            cdn: None,
            root: Box::new(root),
            locale: LocaleFlags::ALL,
            root_folder: None,
            filenames: HashMap::new(),
            data_files: Mutex::new(HashMap::new()),
            validate_hashes: false,
            texture_base_index: None,
        })
    }

    /// Open a Star Wars: The Old Republic install: every archive under its
    /// `Assets` folder.
    fn finish_myp(base_path: &std::path::Path) -> Result<Self, CascError> {
        let install = rustydemon_myp::Install::open(base_path).map_err(myp_error)?;
        // The install's own manifests and materials name a share of its
        // files; the rest are listed by hash.
        let names = install.known_paths();
        let (store, root) = root::myp::MypStore::new(install, &names);
        Ok(CascHandler {
            config: CascConfig::for_swtor(base_path),
            encoding: None,
            local_index: None,
            static_container: None,
            mpk: None,
            frostbite: None,
            myp: Some(Arc::new(store)),
            unreal: None,
            mpk_repository: None,
            #[cfg(feature = "cdn")]
            cdn: None,
            root: Box::new(root),
            locale: LocaleFlags::ALL,
            root_folder: None,
            filenames: HashMap::new(),
            data_files: Mutex::new(HashMap::new()),
            validate_hashes: false,
            texture_base_index: None,
        })
    }

    /// The Frostbite install behind this handler, for reading what has no
    /// path: chunks, and resources by name and type.
    pub fn frostbite(&self) -> Option<&rustydemon_frostbite::Archive> {
        self.frostbite.as_deref().map(|s| s.archive())
    }

    /// Diablo Immortal's resource registry, when the install has one.
    pub fn mpk_repository(&self) -> Option<Arc<Repository>> {
        self.mpk_repository.clone()
    }

    // ── D4 texture descriptor index ────────────────────────────────────────────

    /// Best-effort load of `base/Texture-Base-Global.dat`, the consolidated
    /// texture descriptor table that ships with D4 (Steam and Battle.net both).
    /// Failures are silent: the texture preview just falls back to brute-force.
    fn try_load_texture_base_index(&mut self) {
        if self.root.type_name() != "TVFS" {
            return; // Only D4 / OW2-class TVFS roots have this file.
        }
        // Same case-insensitivity dance as the CoreTOC loader: D4 ships
        // lowercase paths, but be generous in case other TVFS games differ.
        let candidates = [
            "base/Texture-Base-Global.dat",
            "Base/Texture-Base-Global.dat",
        ];
        let bytes = candidates
            .iter()
            .find_map(|p| self.open_file_by_name(p).ok());
        let Some(bytes) = bytes else { return };
        match crate::root::d4_texture::TextureBaseIndex::parse(&bytes) {
            Ok(idx) => {
                self.texture_base_index = Some(std::sync::Arc::new(idx));
            }
            Err(e) => {
                eprintln!("Texture-Base-Global.dat: parse failed ({e}); skipping");
            }
        }
    }

    /// Look up a D4 texture descriptor by its SNO ID.
    pub fn texture_info_by_sno(
        &self,
        sno_id: i32,
    ) -> Option<crate::root::d4_texture::TextureDescriptor> {
        self.texture_base_index.as_ref()?.get(sno_id).copied()
    }

    /// Look up a D4 texture descriptor by the Jenkins96 hash of its display
    /// path. Resolves the SNO ID via the TVFS handler first, then reads the
    /// descriptor out of `Texture-Base-Global.dat`.
    pub fn texture_info_for_hash(
        &self,
        hash: u64,
    ) -> Option<crate::root::d4_texture::TextureDescriptor> {
        let sno = self.root.sno_id_for_hash(hash)?;
        self.texture_info_by_sno(sno)
    }

    /// Convenience: look up a D4 texture descriptor by display path.
    pub fn texture_info_for_path(
        &self,
        path: &str,
    ) -> Option<crate::root::d4_texture::TextureDescriptor> {
        self.texture_info_for_hash(crate::jenkins96::jenkins96(path))
    }

    // ── Configuration ──────────────────────────────────────────────────────────

    /// Set the locale used when resolving files that exist in multiple locales.
    pub fn set_locale(&mut self, locale: LocaleFlags) {
        self.locale = locale;
    }

    /// Return the currently active locale.
    pub fn locale(&self) -> LocaleFlags {
        self.locale
    }

    /// Number of entries in the root manifest.
    pub fn root_count(&self) -> usize {
        self.root.count()
    }

    /// Every language any file of the archive is in, taken together.
    ///
    /// Walks the whole root manifest, so keep the answer.
    pub fn locales(&self) -> LocaleFlags {
        self.root.locales()
    }

    /// Look up the filename for a hash, if known.
    pub fn filename_for_hash(&self, hash: u64) -> Option<String> {
        self.filenames.get(&hash).cloned()
    }

    /// Whether the root handler already provides a complete built-in path
    /// table (MNDX, TVFS). When true, loading an external listfile is
    /// unnecessary and will clobber the working tree with unrelated paths.
    pub fn has_builtin_paths(&self) -> bool {
        self.root.has_builtin_paths()
    }

    /// Short name of the root handler format (e.g. "MNDX", "MFST (WoW)", "TVFS").
    pub fn root_type_name(&self) -> &'static str {
        self.root.type_name()
    }

    /// Number of entries in the filename map (populated from builtin paths
    /// and/or listfile).
    pub fn filename_count(&self) -> usize {
        self.filenames.len()
    }

    /// Number of entries in the encoding table (0 for static containers).
    pub fn encoding_count(&self) -> usize {
        self.encoding.as_ref().map_or(0, EncodingHandler::count)
    }

    /// Number of entries in the local index (0 for static containers).
    pub fn local_index_count(&self) -> usize {
        self.local_index
            .as_ref()
            .map_or(0, LocalIndexHandler::count)
    }

    /// `true` if this installation uses a static container backend.
    pub fn is_static_container(&self) -> bool {
        self.static_container.is_some()
    }

    // ── Listfile ───────────────────────────────────────────────────────────────

    /// Load a community listfile and build the virtual file tree.
    ///
    /// The listfile may use either `path\npath\n…` or `fileDataId;path\n…`
    /// format.  Both formats can be mixed in the same file.
    pub fn load_listfile(&mut self, content: &str) {
        let (filenames, tree) = prepare_listfile(content, &self.root.fdid_hash_map());
        self.filenames.extend(filenames);
        self.root_folder = Some(tree);
    }

    /// Snapshot the FileDataId → hash mapping so a background thread can
    /// resolve listfile entries without holding a reference to the handler.
    pub fn fdid_hash_snapshot(&self) -> HashMap<u32, u64> {
        self.root.fdid_hash_map()
    }

    /// Apply pre-computed listfile results produced by [`prepare_listfile`].
    ///
    /// When the handler already has a populated filename map (e.g. from
    /// [`load_builtin_paths`](Self::load_builtin_paths) on an MNDX/TVFS game),
    /// the new entries are merged in rather than replacing the existing tree.
    /// This prevents a mismatched listfile from clobbering a working state.
    pub fn apply_listfile(&mut self, filenames: HashMap<u64, String>, tree: CascFolder) {
        if self.filenames.is_empty() {
            self.filenames = filenames;
            self.root_folder = Some(tree);
            return;
        }

        // Merge: add new filenames that don't conflict, rebuild the tree.
        for (hash, path) in filenames {
            self.filenames.entry(hash).or_insert(path);
        }
        let entries: Vec<(u64, String, Option<u32>)> = self
            .filenames
            .iter()
            .map(|(&h, p)| (h, p.clone(), None))
            .collect();
        self.root_folder = Some(build_tree(entries));
    }

    /// Populate the file tree from the root handler's built-in path table
    /// (e.g. TVFS manifests that already know all file paths).
    ///
    /// This is a no-op if the root handler doesn't provide built-in paths.
    pub fn load_builtin_paths(&mut self) {
        let paths = self.root.builtin_paths();
        if paths.is_empty() {
            return;
        }

        let mut entries: Vec<(u64, String, Option<u32>)> = Vec::new();
        for (hash, path) in paths {
            self.filenames.insert(hash, path.clone());
            entries.push((hash, path, None));
        }
        self.root_folder = Some(build_tree(entries));
    }

    /// Look up the filename for a hash (requires listfile to be loaded).
    pub fn filename(&self, hash: u64) -> Option<&str> {
        self.filenames.get(&hash).map(std::string::String::as_str)
    }

    // ── File existence ─────────────────────────────────────────────────────────

    /// Return `true` if the file is present in the root manifest.
    pub fn file_exists_by_name(&self, path: &str) -> bool {
        let hash = jenkins96(path);
        !self.root.get_all_entries(hash).is_empty()
    }

    /// Return `true` if the file is present in the root manifest.
    pub fn file_exists_by_hash(&self, hash: u64) -> bool {
        !self.root.get_all_entries(hash).is_empty()
    }

    /// Return `true` if a file with this FileDataId exists.
    pub fn file_exists_by_fdid(&self, id: u32) -> bool {
        self.root
            .hash_for_file_data_id(id)
            .is_some_and(|h| self.file_exists_by_hash(h))
    }

    // ── File opening ───────────────────────────────────────────────────────────

    /// Decode and return the raw bytes of a file by its virtual path.
    pub fn open_file_by_name(&self, path: &str) -> Result<Vec<u8>, CascError> {
        // A Frostbite chunk has no listing; it answers to a path made
        // from its id.
        if let (Some(archive), Some(id)) = (self.frostbite(), root::frostbite::chunk_id(path)) {
            return archive.read_chunk(&id).map_err(|e| match e {
                FrostbiteError::NotFound(_) => CascError::FileNotFound(path.to_owned()),
                other => frostbite_error(other),
            });
        }
        // Nor has a resource's meta; it answers to the resource's path
        // with a suffix.
        if let (Some(archive), Some(res_path)) = (
            self.frostbite(),
            path.strip_suffix(root::frostbite::META_SUFFIX),
        ) {
            return rustydemon_frostbite::split_res_path(res_path)
                .and_then(|(name, res_type)| archive.res(name, res_type))
                .map(|entry| entry.meta.clone())
                .ok_or_else(|| CascError::FileNotFound(path.to_owned()));
        }
        // An Old Republic file reads by the path the game asks for, whether
        // or not the tree lists it there.
        if let Some(store) = &self.myp {
            if !self.file_exists_by_name(path) {
                return store
                    .install()
                    .read_path(&root::myp::game_path(path))
                    .ok_or_else(|| CascError::FileNotFound(path.to_owned()))?
                    .map_err(myp_error);
            }
        }
        let hash = jenkins96(path);
        self.open_file_by_hash(hash).map_err(|e| match e {
            CascError::FileNotFound(_) => CascError::FileNotFound(path.to_owned()),
            other => other,
        })
    }

    /// Decode and return the raw bytes of a file by its Jenkins96 hash.
    pub fn open_file_by_hash(&self, hash: u64) -> Result<Vec<u8>, CascError> {
        let ckey = self.resolve_hash(hash)?;
        self.open_by_ckey(&ckey)
    }

    /// Decode and return the raw bytes of a file by FileDataId.
    pub fn open_file_by_fdid(&self, id: u32) -> Result<Vec<u8>, CascError> {
        let hash = self
            .root
            .hash_for_file_data_id(id)
            .ok_or_else(|| CascError::FileNotFound(format!("FileDataId {id}")))?;
        self.open_file_by_hash(hash)
    }

    /// Decode and return the raw bytes of a file by content key.
    pub fn open_by_ckey(&self, ckey: &Md5Hash) -> Result<Vec<u8>, CascError> {
        // Static containers have no encoding table: the CKey is the EKey.
        let ekey = match &self.encoding {
            Some(enc) => enc
                .best_ekey(ckey)
                .ok_or_else(|| CascError::EncodingNotFound(ckey.to_hex()))?,
            None => *ckey,
        };
        self.open_by_ekey(&ekey)
    }

    /// Decode and return the raw bytes of a file by encoding key.
    ///
    /// Try local first; on any failure (lookup miss, read error, or BLTE
    /// decode error from stale/partial local data) fall back to CDN when
    /// the `cdn` feature is compiled in and a fetcher was configured.
    /// This matches olegbl/CascLib's D2R 3.1.2+ fix where local `.idx`
    /// entries can be stale or truncated and need a CDN-fetched blob to
    /// supersede them.
    pub fn open_by_ekey(&self, ekey: &Md5Hash) -> Result<Vec<u8>, CascError> {
        if let Some(archive) = &self.mpk {
            return read_mpk(archive, ekey);
        }
        if let Some(store) = &self.frostbite {
            return read_frostbite(store, ekey);
        }
        if let Some(store) = &self.myp {
            return read_myp(store, ekey);
        }
        if let Some(store) = &self.unreal {
            return read_unreal(store, ekey);
        }
        if let Some(container) = &self.static_container {
            // `open_by_ekey` autodetects BLTE vs raw zlib (D4's VFS roots
            // and locale manifests use `espec = z`, not BLTE).
            return container.open_by_ekey(ekey);
        }

        let local_index = self
            .local_index
            .as_ref()
            .ok_or_else(|| CascError::Config("no storage backend configured".into()))?;

        // Attempt 1: full local read + BLTE decode.  `read_block` routes
        // the lookup to the correct storage (primary / ecache / archive
        // indices) so we don't care which one holds the ekey.
        let local_attempt = local_index
            .read_block(ekey)
            .and_then(|raw| blte::decode(&raw, ekey, self.validate_hashes));

        match local_attempt {
            Ok(bytes) => Ok(bytes),
            // The block was on disk and structurally intact. We just don't hold
            // its decryption key.  The CDN serves the same ciphertext, so a
            // refetch cannot help; falling back would only bury the real
            // diagnostic behind an unrelated 404.
            Err(err @ CascError::MissingKey(_)) => Err(err),
            Err(local_err) => {
                #[cfg(feature = "cdn")]
                {
                    if let Some(fetcher) = self.cdn.as_ref() {
                        let at = local_index.cdn_archive_location(ekey);
                        let cdn_bytes =
                            fetcher.fetch_block(ekey, at.as_ref()).map_err(|cdn_err| {
                                CascError::Config(format!(
                                    "read {} failed locally ({local_err}) and via CDN ({cdn_err})",
                                    ekey.to_hex()
                                ))
                            })?;
                        return blte::decode(&cdn_bytes, ekey, self.validate_hashes);
                    }
                }
                Err(local_err)
            }
        }
    }

    /// [`open_file_by_fdid`](Self::open_file_by_fdid), but blocks encrypted
    /// with a key we do not hold come back as zeros instead of failing the
    /// whole file.  See [`blte::decode_partial`].
    pub fn open_file_by_fdid_partial(&self, id: u32) -> Result<blte::PartialDecode, CascError> {
        let hash = self
            .root
            .hash_for_file_data_id(id)
            .ok_or_else(|| CascError::FileNotFound(format!("FileDataId {id}")))?;
        let ckey = self.resolve_hash(hash)?;
        self.open_by_ckey_partial(&ckey)
    }

    /// [`open_file_by_fdid_partial`](Self::open_file_by_fdid_partial) for a
    /// file that holds text: the copy in the language this install has on
    /// disk is opened.  The game's data tables exist once per language under
    /// one FileDataID, and without this the first one listed is taken,
    /// which may be a language that has to be downloaded.
    pub fn open_text_file_by_fdid_partial(
        &self,
        id: u32,
    ) -> Result<blte::PartialDecode, CascError> {
        let hash = self
            .root
            .hash_for_file_data_id(id)
            .ok_or_else(|| CascError::FileNotFound(format!("FileDataId {id}")))?;
        let locale = self.config.text_locale().unwrap_or(self.locale);
        let ckey = self.resolve_hash_in(hash, locale)?;
        self.open_by_ckey_partial(&ckey)
    }

    /// [`open_by_ckey`](Self::open_by_ckey), but blocks encrypted with a key
    /// we do not hold come back as zeros.  See [`blte::decode_partial`].
    ///
    /// Only a missing key is forgiven.  Anything else that goes wrong takes
    /// the same path as [`open_by_ckey`](Self::open_by_ckey), CDN fallback
    /// included.
    pub fn open_by_ckey_partial(&self, ckey: &Md5Hash) -> Result<blte::PartialDecode, CascError> {
        let whole = |data| blte::PartialDecode {
            data,
            missing_keys: Vec::new(),
        };
        let Some(local_index) = self
            .local_index
            .as_ref()
            .filter(|_| self.static_container.is_none())
        else {
            return self.open_by_ckey(ckey).map(whole);
        };
        let ekey = match &self.encoding {
            Some(enc) => enc
                .best_ekey(ckey)
                .ok_or_else(|| CascError::EncodingNotFound(ckey.to_hex()))?,
            None => *ckey,
        };
        match local_index
            .read_block(&ekey)
            .and_then(|raw| blte::decode_partial(&raw, &ekey, self.validate_hashes))
        {
            Ok(partial) => Ok(partial),
            Err(err @ CascError::MissingKey(_)) => Err(err),
            Err(_) => self.open_by_ekey(&ekey).map(whole),
        }
    }

    // ── Internal helpers ───────────────────────────────────────────────────────

    /// Resolve a filename hash to a content key using the root manifest.
    fn resolve_hash(&self, hash: u64) -> Result<Md5Hash, CascError> {
        self.resolve_hash_in(hash, self.locale)
    }

    /// [`resolve_hash`](Self::resolve_hash), preferring the copy of the
    /// file in `locale`.
    fn resolve_hash_in(&self, hash: u64, locale: LocaleFlags) -> Result<Md5Hash, CascError> {
        let entries = self.root.get_entries(hash, locale);

        if entries.is_empty() {
            // Fall back to any locale.
            let all = self.root.get_all_entries(hash);
            if all.is_empty() {
                return Err(CascError::FileNotFound(format!("hash {hash:016X}")));
            }
            return Ok(all[0].ckey);
        }

        Ok(entries[0].ckey)
    }

    /// Resolve a content key to everything a background thread needs to read
    /// and decompress the file, without holding a reference to the handler.
    ///
    /// The returned [`PreparedLoad`] is `Send` and can be executed on any
    /// thread via [`PreparedLoad::execute`].  This keeps the heavy file I/O
    /// and BLTE decompression off the UI thread.
    ///
    /// Works for both traditional `.idx` CASC and static-container installs
    /// (Steam D4 / OW2): when the handler is backed by a static container,
    /// the prepared load carries an `Arc` clone of that container and reads
    /// through it on execute.
    pub fn prepare_load(&self, ckey: &Md5Hash) -> Result<PreparedLoad, CascError> {
        let ekey = match &self.encoding {
            Some(enc) => enc
                .best_ekey(ckey)
                .ok_or_else(|| CascError::EncodingNotFound(ckey.to_hex()))?,
            None => *ckey,
        };

        if let Some(archive) = &self.mpk {
            return Ok(PreparedLoad {
                storage_dir: None,
                archive_index: 0,
                offset: 0,
                size: 0,
                ekey,
                validate_hashes: self.validate_hashes,
                static_container: None,
                mpk: Some(Arc::clone(archive)),
                frostbite: None,
                myp: None,
                unreal: None,
                #[cfg(feature = "cdn")]
                cdn: None,
                #[cfg(feature = "cdn")]
                cdn_archive: None,
            });
        }

        if let Some(store) = &self.frostbite {
            return Ok(PreparedLoad {
                storage_dir: None,
                archive_index: 0,
                offset: 0,
                size: 0,
                ekey,
                validate_hashes: self.validate_hashes,
                static_container: None,
                mpk: None,
                frostbite: Some(Arc::clone(store)),
                myp: None,
                unreal: None,
                #[cfg(feature = "cdn")]
                cdn: None,
                #[cfg(feature = "cdn")]
                cdn_archive: None,
            });
        }

        if let Some(store) = &self.myp {
            return Ok(PreparedLoad {
                storage_dir: None,
                archive_index: 0,
                offset: 0,
                size: 0,
                ekey,
                validate_hashes: self.validate_hashes,
                static_container: None,
                mpk: None,
                frostbite: None,
                myp: Some(Arc::clone(store)),
                unreal: None,
                #[cfg(feature = "cdn")]
                cdn: None,
                #[cfg(feature = "cdn")]
                cdn_archive: None,
            });
        }

        if let Some(store) = &self.unreal {
            return Ok(PreparedLoad {
                storage_dir: None,
                archive_index: 0,
                offset: 0,
                size: 0,
                ekey,
                validate_hashes: self.validate_hashes,
                static_container: None,
                mpk: None,
                frostbite: None,
                myp: None,
                unreal: Some(Arc::clone(store)),
                #[cfg(feature = "cdn")]
                cdn: None,
                #[cfg(feature = "cdn")]
                cdn_archive: None,
            });
        }

        // Static-container backend: bypass the `.idx` machinery entirely.
        // The container Arc clone is cheap and gives the worker thread a
        // self-contained handle for `open_by_ekey`.
        if let Some(container) = &self.static_container {
            return Ok(PreparedLoad {
                storage_dir: None,
                archive_index: 0,
                offset: 0,
                size: 0,
                ekey,
                validate_hashes: self.validate_hashes,
                static_container: Some(Arc::clone(container)),
                mpk: None,
                frostbite: None,
                myp: None,
                unreal: None,
                #[cfg(feature = "cdn")]
                cdn: None,
                #[cfg(feature = "cdn")]
                cdn_archive: None,
            });
        }

        let local_index = self
            .local_index
            .as_ref()
            .ok_or_else(|| CascError::Config("no storage backend configured".into()))?;

        // If we have a local entry, route it to the correct storage
        // directory (primary `<data>/data/`, secondary `<data>/ecache/`,
        // or whatever else `load_multi` + `merge_archive_indices` added).
        // Missing entries aren't fatal when we have a CDN fetcher: the
        // background thread will fall through to CDN on execute.
        let (storage_dir, archive_index, offset, size) = match local_index.get_entry(&ekey) {
            Some(idx) => {
                let dir = local_index
                    .storages()
                    .get(idx.storage as usize)
                    .cloned()
                    .ok_or_else(|| {
                        CascError::InvalidData(format!(
                            "ekey {} references unknown storage id {}",
                            ekey.to_hex(),
                            idx.storage
                        ))
                    })?;
                (Some(dir), idx.index, idx.offset, idx.size)
            }
            None => {
                // No local entry: the read will go straight to CDN if the
                // fetcher is available, otherwise `execute` returns
                // IndexNotFound so the GUI can surface the error.
                (None, 0, 0, 0)
            }
        };

        Ok(PreparedLoad {
            storage_dir,
            archive_index,
            offset,
            size,
            ekey,
            validate_hashes: self.validate_hashes,
            static_container: None,
            mpk: None,
            frostbite: None,
            myp: None,
            unreal: None,
            #[cfg(feature = "cdn")]
            cdn: self.cdn.clone(),
            #[cfg(feature = "cdn")]
            cdn_archive: local_index.cdn_archive_location(&ekey),
        })
    }
}

/// All the data a background thread needs to read and decompress a file
/// from the CASC archives.
///
/// Created by [`CascHandler::prepare_load`] on the UI thread (fast hash
/// lookups), then sent to a worker thread for the heavy I/O + BLTE decode.
///
/// Carries the correct storage directory (so ecache- and archive-index-
/// routed entries resolve to the right `data.NNN` file) and an optional
/// clone of the handler's CDN fetcher (so loose-blob reads fall back to
/// CDN without holding a handler reference).
pub struct PreparedLoad {
    /// `None` when there's no local entry at all: execute() must fall
    /// straight to CDN.  `Some(dir)` points at whichever storage directory
    /// owns `data.{archive_index}`.
    storage_dir: Option<PathBuf>,
    archive_index: u32,
    offset: u32,
    size: u32,
    ekey: Md5Hash,
    validate_hashes: bool,
    /// Static-container backend, when the source install is Steam D4 / OW2.
    /// When `Some`, `execute_ref` reads through the container and ignores
    /// the `.idx`-style storage fields above.
    static_container: Option<Arc<StaticContainer>>,
    /// MPK packages, when the source install is Diablo Immortal.
    mpk: Option<Arc<MpkArchive>>,
    /// A Frostbite install, when the source is Dragon Age: Inquisition.
    frostbite: Option<Arc<root::frostbite::FrostbiteStore>>,
    /// MYP archives, when the source is Star Wars: The Old Republic.
    myp: Option<Arc<root::myp::MypStore>>,
    /// Paks, when the source is an Unreal Engine game.
    unreal: Option<Arc<root::unreal::UnrealStore>>,
    #[cfg(feature = "cdn")]
    cdn: Option<std::sync::Arc<crate::cdn::CdnFetcher>>,
    /// Where the block sits inside a CDN archive, when the local index
    /// knows; a block that is not on disk is fetched from there.
    #[cfg(feature = "cdn")]
    cdn_archive: Option<crate::types::CdnArchiveLocation>,
}

impl PreparedLoad {
    /// Execute the file read + BLTE decompression (consuming).
    ///
    /// This is the expensive part that should run on a background thread.
    pub fn execute(self) -> Result<Vec<u8>, CascError> {
        self.execute_ref()
    }

    /// Execute the file read + BLTE decompression (borrowing).
    ///
    /// Same as [`execute`](Self::execute) but borrows, allowing the same
    /// `PreparedLoad` to be retried or used multiple times.  Mirrors
    /// [`CascHandler::open_by_ekey`]'s try-local-then-CDN logic so the
    /// GUI's background loader gets the same D2R 3.1.2 fallback the
    /// synchronous API does.
    pub fn execute_ref(&self) -> Result<Vec<u8>, CascError> {
        if let Some(archive) = &self.mpk {
            return read_mpk(archive, &self.ekey);
        }
        if let Some(store) = &self.frostbite {
            return read_frostbite(store, &self.ekey);
        }
        if let Some(store) = &self.myp {
            return read_myp(store, &self.ekey);
        }
        if let Some(store) = &self.unreal {
            return read_unreal(store, &self.ekey);
        }
        // Static-container backend short-circuits: the container knows how
        // to resolve the EKey to a chunk file and decode the blob
        // (BLTE or raw zlib, autodetected).
        if let Some(container) = &self.static_container {
            return container.open_by_ekey(&self.ekey);
        }

        // Attempt 1: local read + BLTE decode, skipped entirely when
        // there was no local index entry.
        let local_attempt: Result<Vec<u8>, CascError> = match self.storage_dir.as_ref() {
            Some(dir) => read_data_block(dir, self.archive_index, self.offset, self.size)
                .and_then(|raw| blte::decode(&raw, &self.ekey, self.validate_hashes)),
            None => Err(CascError::IndexNotFound(self.ekey.to_hex())),
        };

        match local_attempt {
            Ok(bytes) => Ok(bytes),
            // See `CascHandler::open_by_ekey`: a missing key is not a storage
            // failure, so the CDN fallback has nothing to offer.
            Err(err @ CascError::MissingKey(_)) => Err(err),
            Err(local_err) => {
                #[cfg(feature = "cdn")]
                {
                    if let Some(fetcher) = self.cdn.as_ref() {
                        let at = self.cdn_archive.as_ref();
                        let cdn_bytes = fetcher.fetch_block(&self.ekey, at).map_err(|cdn_err| {
                            CascError::Config(format!(
                                "read {} failed locally ({local_err}) and via CDN ({cdn_err})",
                                self.ekey.to_hex()
                            ))
                        })?;
                        return blte::decode(&cdn_bytes, &self.ekey, self.validate_hashes);
                    }
                }
                Err(local_err)
            }
        }
    }
}

// ── Data archive reader ────────────────────────────────────────────────────────

/// Try to load the INSTALL manifest and parse it as a root handler.
fn load_install_as_root(
    config: &CascConfig,
    encoding: &EncodingHandler,
    local_index: &LocalIndexHandler,
) -> Result<crate::root::install::InstallRootHandler, CascError> {
    let install_ckey = config
        .install_ckey()
        .ok_or_else(|| CascError::Config("build config missing install ckey".into()))?;

    let install_ekey = encoding
        .best_ekey(&install_ckey)
        .ok_or_else(|| CascError::EncodingNotFound(install_ckey.to_hex()))?;

    let entry = local_index
        .get_entry(&install_ekey)
        .ok_or_else(|| CascError::IndexNotFound(install_ekey.to_hex()))?;

    let raw = read_data_block(&config.data_path(), entry.index, entry.offset, entry.size)?;
    let decoded = blte::decode(&raw, &install_ekey, false)?;

    crate::root::install::InstallRootHandler::parse(&decoded)
}

/// Read one data block from a `data.NNN` archive file.
///
/// Each block starts with a 30-byte header (16-byte reversed eKey, 4-byte
/// size, 10 unknown bytes).  The BLTE payload follows immediately after.
pub(crate) fn read_data_block(
    data_dir: &std::path::Path,
    archive_index: u32,
    offset: u32,
    size: u32,
) -> Result<Vec<u8>, CascError> {
    let path = data_dir.join(format!("data.{archive_index:03}"));

    let mut file = fs::File::open(&path).map_err(CascError::Io)?;

    let blte_offset = (offset as u64)
        .checked_add(DATA_HEADER_BYTES)
        .ok_or(CascError::Overflow("data block BLTE offset"))?;

    let blte_size = (size as u64)
        .checked_sub(DATA_HEADER_BYTES)
        .ok_or(CascError::Overflow("data block BLTE size"))?;

    // The size comes from an index entry. A buffer is made for it only
    // once the archive is known to be that long.
    let archive_len = file.metadata()?.len();
    if blte_offset
        .checked_add(blte_size)
        .is_none_or(|end| end > archive_len)
    {
        return Err(CascError::InvalidData(format!(
            "data block of {size} bytes at {offset} runs past the end of {} ({archive_len} bytes)",
            path.display()
        )));
    }

    file.seek(SeekFrom::Start(blte_offset))?;

    let mut buf = vec![0u8; blte_size as usize];
    file.read_exact(&mut buf)?;

    Ok(buf)
}

#[cfg(all(test, feature = "cdn"))]
mod missing_key_tests {
    //! Regression guards for issue #2.
    //!
    //! A missing TACT key must never trigger the CDN fallback: the block is
    //! already on disk and intact, and the CDN serves the same ciphertext.
    //! Falling back turns an actionable "missing key XYZ" into a confusing
    //! 404 and misdirects users to a network problem they don't have.
    //!
    //! These are gated on `cdn` because without it the fallback is compiled
    //! out and there is nothing to regress.  CI's `cargo test --workspace`
    //! does run them: both `rustydemon` and `rustydemon-cli` depend on the
    //! lib with `features = ["cdn"]`, so feature unification enables it.
    //! A bare `cargo test -p rustydemon-lib` skips them; use
    //! `--features cdn` when testing the lib in isolation.

    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A CDN fetcher pointed at a closed port: any attempt to use it fails
    /// fast with connection-refused (no network, no timeout wait).  If the
    /// fallback is ever reached, the error text changes and the test fails.
    fn unreachable_cdn(cache_dir: PathBuf) -> Arc<crate::cdn::CdnFetcher> {
        Arc::new(
            crate::cdn::CdnFetcher::new(vec!["127.0.0.1:1".into()], "tpr/test".into(), cache_dir)
                .expect("fetcher construction should succeed"),
        )
    }

    /// Headerless BLTE wrapping one Salsa20 ('E') block whose key we don't have.
    /// Byte order mirrors `blte::tests::make_blte_encrypted`.
    fn encrypted_blte(key_name_bytes: [u8; 8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&crate::blte::BLTE_MAGIC.to_le_bytes());
        out.extend_from_slice(&[0u8; 4]); // headerSize = 0
        out.push(b'E');
        out.push(8); // key name size
        out.extend_from_slice(&key_name_bytes);
        out.push(4); // IV size
        out.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]);
        out.push(b'S'); // Salsa20
        out.extend_from_slice(b"ciphertext-we-cannot-read");
        out
    }

    fn scratch_dir(tag: &str) -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "rustydemon-test-{}-{}-{}",
            tag,
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("create scratch dir");
        dir
    }

    /// Write `data.000` containing a single block: 30-byte archive header
    /// followed by `blte`.  Returns the block's `size` field (header + payload).
    fn write_data_archive(dir: &std::path::Path, blte: &[u8]) -> u32 {
        let mut file = vec![0u8; DATA_HEADER_BYTES as usize];
        file.extend_from_slice(blte);
        fs::write(dir.join("data.000"), &file).expect("write data.000");
        file.len() as u32
    }

    #[test]
    fn prepared_load_missing_key_does_not_fall_back_to_cdn() {
        let dir = scratch_dir("preparedload");
        // Filename hex 0a5015374c0f9fc7 → BLTE lookup ID C79F0F4C3715500A
        // (the key from the original bug report).
        let blte = encrypted_blte([0x0A, 0x50, 0x15, 0x37, 0x4C, 0x0F, 0x9F, 0xC7]);
        let size = write_data_archive(&dir, &blte);

        let load = PreparedLoad {
            storage_dir: Some(dir.clone()),
            archive_index: 0,
            offset: 0,
            size,
            ekey: Md5Hash::default(),
            validate_hashes: false,
            static_container: None,
            mpk: None,
            frostbite: None,
            myp: None,
            unreal: None,
            cdn: Some(unreachable_cdn(scratch_dir("preparedload-cache"))),
            cdn_archive: None,
        };

        let err = load.execute().expect_err("encrypted block must not decode");

        // The decisive assertion: MissingKey, not a Config error describing a
        // failed CDN round-trip.  Before the fix this was
        // `Config("read … failed locally (…) and via CDN (…)")`.
        match &err {
            CascError::MissingKey(id) => assert_eq!(*id, 0xC79F_0F4C_3715_500A),
            other => panic!("expected MissingKey, got {other:?}"),
        }
        let msg = err.to_string();
        assert!(
            !msg.to_lowercase().contains("cdn"),
            "leaked CDN detail: {msg}"
        );
        assert!(!msg.contains("404"), "leaked HTTP detail: {msg}");

        let _ = fs::remove_dir_all(&dir);
    }

    /// The complement: a genuine *storage* failure must still reach the CDN.
    /// This is what keeps the fix narrow. We only short-circuit MissingKey,
    /// so corrupt/absent local data can still be repaired by a refetch.
    #[test]
    fn absent_local_block_still_attempts_cdn() {
        let dir = scratch_dir("nolocal");
        // No data.000 written at all → read_data_block fails on File::open.
        let load = PreparedLoad {
            storage_dir: Some(dir.clone()),
            archive_index: 0,
            offset: 0,
            size: 64,
            ekey: Md5Hash::default(),
            validate_hashes: false,
            static_container: None,
            mpk: None,
            frostbite: None,
            myp: None,
            unreal: None,
            cdn: Some(unreachable_cdn(scratch_dir("nolocal-cache"))),
            cdn_archive: None,
        };

        let err = load
            .execute()
            .expect_err("no local data and no reachable CDN");
        let msg = err.to_string();
        assert!(
            msg.contains("and via CDN"),
            "storage failures must still try the CDN, got: {msg}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    /// A game that streams its data lists a block in an archive index
    /// before the block is on disk.  It is read out of that archive on the
    /// CDN, by byte range.
    #[test]
    fn a_block_not_on_disk_is_read_from_its_cdn_archive() {
        let dir = scratch_dir("streamed");
        let mut blte = Vec::new();
        blte.extend_from_slice(&crate::blte::BLTE_MAGIC.to_le_bytes());
        blte.extend_from_slice(&[0u8; 4]); // headerSize = 0
        blte.push(b'N');
        blte.extend_from_slice(b"a texture");
        let size = blte.len() as u32;

        let (host, server) = crate::cdn::tests::serve_once("206 Partial Content", blte);
        let cache = scratch_dir("streamed-cache");
        let cdn = crate::cdn::CdnFetcher::new(vec![host], "tpr/wow".into(), cache.clone()).unwrap();

        // The archive index entry points at `data.007`, which was never
        // downloaded.
        let load = PreparedLoad {
            storage_dir: Some(dir.clone()),
            archive_index: 7,
            offset: 500,
            size,
            ekey: Md5Hash::default(),
            validate_hashes: false,
            static_container: None,
            mpk: None,
            frostbite: None,
            myp: None,
            unreal: None,
            cdn: Some(Arc::new(cdn)),
            cdn_archive: Some(crate::types::CdnArchiveLocation {
                archive: "c405cf87ca4ac10b3d7ae2d378ec1fd6".into(),
                offset: 500,
                size,
            }),
        };

        assert_eq!(load.execute().unwrap(), b"a texture");
        let head = server.join().unwrap().to_lowercase();
        assert!(
            head.contains("/tpr/wow/data/c4/05/c405cf87ca4ac10b3d7ae2d378ec1fd6 "),
            "{head}"
        );
        assert!(
            head.contains(&format!("range: bytes=500-{}", 500 + size - 1)),
            "{head}"
        );

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&cache);
    }
}

/// Read the MPK entry named by a key from [`root::mpk::key_for`].
fn read_mpk(archive: &MpkArchive, key: &Md5Hash) -> Result<Vec<u8>, CascError> {
    let index =
        root::mpk::entry_index(key).ok_or_else(|| CascError::IndexNotFound(key.to_hex()))?;
    archive.read(index).map_err(mpk_error)
}

/// Read the Frostbite file named by a key from [`root::frostbite::key_for`].
fn read_frostbite(
    store: &root::frostbite::FrostbiteStore,
    key: &Md5Hash,
) -> Result<Vec<u8>, CascError> {
    store
        .read(key)
        .ok_or_else(|| CascError::IndexNotFound(key.to_hex()))?
        .map_err(frostbite_error)
}

/// Read the Unreal file named by a key from [`root::unreal::key_for`].
fn read_unreal(store: &root::unreal::UnrealStore, key: &Md5Hash) -> Result<Vec<u8>, CascError> {
    store
        .read(key)
        .ok_or_else(|| CascError::IndexNotFound(key.to_hex()))?
        .map_err(unreal_error)
}

fn unreal_error(e: rustydemon_unreal::PakError) -> CascError {
    match e {
        rustydemon_unreal::PakError::Io(io) => CascError::Io(io),
        other => CascError::InvalidData(other.to_string()),
    }
}

/// Read the Old Republic file named by a key from [`root::myp::key_for`].
fn read_myp(store: &root::myp::MypStore, key: &Md5Hash) -> Result<Vec<u8>, CascError> {
    store
        .read(key)
        .ok_or_else(|| CascError::IndexNotFound(key.to_hex()))?
        .map_err(myp_error)
}

fn myp_error(e: rustydemon_myp::MypError) -> CascError {
    match e {
        rustydemon_myp::MypError::Io(io) => CascError::Io(io),
        other => CascError::InvalidData(other.to_string()),
    }
}

fn frostbite_error(e: FrostbiteError) -> CascError {
    match e {
        FrostbiteError::Io(io) => CascError::Io(io),
        // Still an I/O failure, with the file's path kept in the message.
        FrostbiteError::DataFile { path, source } => CascError::Io(std::io::Error::new(
            source.kind(),
            format!("could not open {}: {source}", path.display()),
        )),
        other => CascError::InvalidData(other.to_string()),
    }
}

fn mpk_error(e: MpkError) -> CascError {
    match e {
        MpkError::Io(io) => CascError::Io(io),
        // Still an I/O failure, with the archive's path kept in the message.
        MpkError::DataFile { path, source } => CascError::Io(std::io::Error::new(
            source.kind(),
            format!("could not open {}: {source}", path.display()),
        )),
        other => CascError::InvalidData(other.to_string()),
    }
}

#[cfg(test)]
mod listfile_tests {
    use super::*;

    fn names(tree: &CascFolder) -> Vec<String> {
        let mut out = Vec::new();
        fn walk(f: &CascFolder, out: &mut Vec<String>) {
            for file in f.files.values() {
                out.push(file.full_path.clone());
            }
            for sub in f.folders.values() {
                walk(sub, out);
            }
        }
        walk(tree, &mut out);
        out.sort();
        out
    }

    /// Issue #3: the community listfile names files from every WoW product.
    /// Entries whose FileDataID is absent from this build's root must not
    /// appear in the tree, or the user selects files that cannot be exported.
    #[test]
    fn skips_fdids_absent_from_root() {
        let listfile = "\
804067;interface/framexml/bankframe.lua
6188214;interface/addons/blizzard_gamepad/blizzard_gamepad.toc
";
        let mut root = HashMap::new();
        root.insert(6188214u32, 0xABCDu64);

        let (filenames, tree) = prepare_listfile(listfile, &root);

        assert_eq!(filenames.len(), 1);
        assert_eq!(
            filenames.get(&0xABCD).map(String::as_str),
            Some("interface/addons/blizzard_gamepad/blizzard_gamepad.toc")
        );
        assert_eq!(
            names(&tree),
            vec!["interface/addons/blizzard_gamepad/blizzard_gamepad.toc"]
        );
    }

    /// Roots without FileDataIDs (empty snapshot) can't verify anything, so
    /// every entry is kept and resolved by name hash as before.
    #[test]
    fn keeps_everything_when_root_has_no_fdids() {
        let listfile = "804067;interface/framexml/bankframe.lua\n";
        let (filenames, tree) = prepare_listfile(listfile, &HashMap::new());

        assert_eq!(filenames.len(), 1);
        assert_eq!(names(&tree), vec!["interface/framexml/bankframe.lua"]);
    }

    /// Path-only lines carry no FileDataID to check; keep them.
    #[test]
    fn keeps_path_only_lines() {
        let listfile = "world/maps/azeroth/azeroth.wdt\n";
        let mut root = HashMap::new();
        root.insert(1u32, 2u64);

        let (filenames, _) = prepare_listfile(listfile, &root);
        assert_eq!(filenames.len(), 1);
    }
}

#[cfg(test)]
mod mpk_tests {
    use md5::{Digest, Md5};

    use super::*;

    fn mpkinfo(entries: &[(&str, u32, u32, u32)]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&(entries.len() as u32).to_le_bytes());
        for (name, off, size, field) in entries {
            b.extend_from_slice(&(name.len() as u16).to_le_bytes());
            b.extend_from_slice(name.as_bytes());
            b.extend_from_slice(&off.to_le_bytes());
            b.extend_from_slice(&size.to_le_bytes());
            b.extend_from_slice(&field.to_le_bytes());
        }
        let digest = Md5::digest(&b);
        b.extend_from_slice(&digest);
        b
    }

    /// A Diablo Immortal shaped install: an empty CASC skeleton under
    /// `Data/` and the real content under `Package/MPK/`.
    fn immortal_install(tag: &str) -> PathBuf {
        let base = std::env::temp_dir().join(format!("rd-mpk-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let mpk = base.join("Package").join("MPK");
        fs::create_dir_all(&mpk).unwrap();
        fs::create_dir_all(base.join("Data").join("data")).unwrap();
        fs::write(mpk.join("Resources.mpk"), b"hello crab.MESSIAH obj").unwrap();
        fs::write(
            mpk.join("Resources.mpkinfo"),
            mpkinfo(&[
                ("Package/Char/npc/a_drink.anim", 0, 10, 0),
                ("Package/11/11516e65-c5e3-4062-a645-0fee65d13838", 10, 12, 0),
            ]),
        )
        .unwrap();
        base
    }

    /// A registry naming the GUID file as `Char/crab/Mesh_crab.mesh`.
    fn registry() -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&1u32.to_le_bytes());
        b.extend_from_slice(&0u16.to_le_bytes());
        let types = b"Texture2D;ParticleSystem;LodModel;Model;Mesh";
        b.extend_from_slice(&(types.len() as u16).to_le_bytes());
        b.extend_from_slice(types);
        let folders = b"@^_^@;Char/crab";
        b.extend_from_slice(&(folders.len() as u16).to_le_bytes());
        b.extend_from_slice(folders);
        b.extend_from_slice(&[5, 0, 1, 0, 0]);
        b.extend_from_slice(&[
            0x11, 0x51, 0x6e, 0x65, 0xc5, 0xe3, 0x40, 0x62, 0xa6, 0x45, 0x0f, 0xee, 0x65, 0xd1,
            0x38, 0x38,
        ]);
        let name = b"Mesh_crab";
        b.extend_from_slice(&(name.len() as u16).to_le_bytes());
        b.extend_from_slice(name);
        for v in [1u16, 4, 0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b
    }

    #[test]
    fn registry_names_appear_as_readable_paths() {
        let base = immortal_install("registry");
        let mpk = base.join("Package").join("MPK");
        let reg = registry();
        let mut data = fs::read(mpk.join("Resources.mpk")).unwrap();
        let reg_at = data.len() as u32;
        data.extend_from_slice(&reg);
        fs::write(mpk.join("Resources.mpk"), &data).unwrap();
        fs::write(
            mpk.join("Resources.mpkinfo"),
            mpkinfo(&[
                ("Package/Char/npc/a_drink.anim", 0, 10, 0),
                ("Package/11/11516e65-c5e3-4062-a645-0fee65d13838", 10, 12, 0),
                ("Package/resource.repository", reg_at, reg.len() as u32, 0),
            ]),
        )
        .unwrap();

        let mut handler = CascHandler::open_local(&base, "anbs").unwrap();
        assert!(handler.mpk_repository().is_some());
        assert_eq!(
            handler
                .open_file_by_name("Char/crab/Mesh_crab.mesh")
                .unwrap(),
            b".MESSIAH obj"
        );
        handler.load_builtin_paths();
        assert_eq!(handler.filename_count(), 4);
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn opens_an_mpk_install_by_path() {
        let base = immortal_install("open");
        let handler = CascHandler::open_local(&base, "anbs").unwrap();
        assert_eq!(handler.root_type_name(), "MPK");
        assert_eq!(handler.root_count(), 2);
        assert_eq!(
            handler
                .open_file_by_name("Package/Char/npc/a_drink.anim")
                .unwrap(),
            b"hello crab"
        );
        fs::remove_dir_all(&base).unwrap();
    }

    /// A partial copy, or a mount that dropped: the message the app shows
    /// names the archive it could not open.
    #[test]
    fn a_missing_mpk_archive_is_named_in_the_error() {
        let base = immortal_install("missing");
        let handler = CascHandler::open_local(&base, "anbs").unwrap();
        fs::remove_file(base.join("Package").join("MPK").join("Resources.mpk")).unwrap();
        let message = handler
            .open_file_by_name("Package/Char/npc/a_drink.anim")
            .unwrap_err()
            .to_string();
        assert!(message.contains("Resources.mpk"), "{message}");
        assert!(message.starts_with("I/O error"), "{message}");
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn mpk_install_is_detected_as_immortal() {
        let base = immortal_install("detect");
        assert_eq!(CascConfig::detect_products(&base), vec!["anbs".to_owned()]);
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn mpk_paths_build_the_tree_without_a_listfile() {
        let base = immortal_install("tree");
        let mut handler = CascHandler::open_local(&base, "anbs").unwrap();
        assert!(handler.has_builtin_paths());
        handler.load_builtin_paths();
        assert_eq!(handler.filename_count(), 2);
        assert!(handler.root_folder.is_some());
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn mpk_files_load_on_a_background_thread() {
        let base = immortal_install("bg");
        let handler = CascHandler::open_local(&base, "anbs").unwrap();
        let hash = jenkins96("Package/11/11516e65-c5e3-4062-a645-0fee65d13838");
        let ckey = handler.resolve_hash(hash).unwrap();
        let load = handler.prepare_load(&ckey).unwrap();
        let bytes = std::thread::spawn(move || load.execute()).join().unwrap();
        assert_eq!(bytes.unwrap(), b".MESSIAH obj");
        fs::remove_dir_all(&base).unwrap();
    }
}

#[cfg(test)]
mod frostbite_tests {
    use rustydemon_frostbite::fixture::{install, GUID_CHUNK};

    use super::*;

    #[test]
    fn opens_a_frostbite_install_by_path() {
        let inst = install("lib-open");
        let handler = CascHandler::open_local(&inst.root, "dai").unwrap();
        assert_eq!(handler.root_type_name(), "Frostbite");
        assert_eq!(handler.root_count(), 2);
        assert_eq!(
            handler.config.game_type,
            crate::GameType::DragonAgeInquisition
        );
        assert_eq!(
            handler.open_file_by_name("da3/props/staff.ebx").unwrap(),
            rustydemon_frostbite::fixture::ebx_material()
        );
        assert_eq!(
            handler
                .open_file_by_name("da3/props/staff_mesh.MeshSet")
                .unwrap(),
            b"mesh set"
        );
    }

    #[test]
    fn a_frostbite_install_is_detected_as_inquisition() {
        let inst = install("lib-detect");
        assert_eq!(
            CascConfig::detect_products(&inst.root),
            vec!["dai".to_owned()]
        );
    }

    #[test]
    fn frostbite_paths_build_the_tree_without_a_listfile() {
        let inst = install("lib-tree");
        let mut handler = CascHandler::open_local(&inst.root, "dai").unwrap();
        assert!(handler.has_builtin_paths());
        handler.load_builtin_paths();
        assert_eq!(handler.filename_count(), 2);
        assert!(handler.root_folder.is_some());
    }

    #[test]
    fn frostbite_files_load_on_a_background_thread() {
        let inst = install("lib-bg");
        let handler = CascHandler::open_local(&inst.root, "dai").unwrap();
        let ckey = handler
            .resolve_hash(jenkins96("da3/props/staff_mesh.MeshSet"))
            .unwrap();
        let load = handler.prepare_load(&ckey).unwrap();
        let bytes = std::thread::spawn(move || load.execute()).join().unwrap();
        assert_eq!(bytes.unwrap(), b"mesh set");
    }

    /// A mesh or texture keeps its bulk data in a chunk, which has no path.
    #[test]
    fn the_archive_is_at_hand_for_reading_chunks() {
        let inst = install("lib-chunk");
        let handler = CascHandler::open_local(&inst.root, "dai").unwrap();
        let archive = handler.frostbite().unwrap();
        assert_eq!(archive.read_chunk(&GUID_CHUNK).unwrap(), [0u8; 6]);
    }

    /// Previews ask for sibling files by name, so a chunk answers to a
    /// path made from its id though no folder lists it.
    #[test]
    fn a_chunk_opens_by_its_reserved_path() {
        let inst = install("lib-chunk-path");
        let handler = CascHandler::open_local(&inst.root, "dai").unwrap();
        let path = root::frostbite::chunk_path(&GUID_CHUNK);
        assert_eq!(path, "chunks/07070707070707070707070707070707.chunk");
        assert_eq!(handler.open_file_by_name(&path).unwrap(), [0u8; 6]);
        let missing = root::frostbite::chunk_path(&[0xEE; 16]);
        assert!(matches!(
            handler.open_file_by_name(&missing),
            Err(CascError::FileNotFound(_))
        ));
    }

    /// A resource's bundle listing carries sixteen bytes about it, which
    /// a mesh needs to find data kept inline.
    #[test]
    fn a_resources_meta_opens_by_a_reserved_suffix() {
        let inst = install("lib-meta");
        let handler = CascHandler::open_local(&inst.root, "dai").unwrap();
        assert_eq!(
            handler
                .open_file_by_name("da3/props/staff_mesh.MeshSet.resmeta")
                .unwrap(),
            vec![9; 16]
        );
        assert!(matches!(
            handler.open_file_by_name("da3/props/nothing.MeshSet.resmeta"),
            Err(CascError::FileNotFound(_))
        ));
        assert!(handler
            .open_file_by_name("da3/props/staff.ebx.resmeta")
            .is_err());
    }

    /// Finding what a mesh wears needs indexes that take seconds to build
    /// on a whole game, so opening starts them and does not wait.
    #[test]
    fn the_look_indexes_are_built_in_the_background_after_opening() {
        let inst = install("lib-looks");
        let handler = CascHandler::open_local(&inst.root, "dai").unwrap();
        let archive = handler.frostbite().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !archive.looks_indexed() {
            assert!(std::time::Instant::now() < deadline, "never indexed");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(archive.mesh_look("da3/props/staff").unwrap(), None);
    }

    #[test]
    fn a_missing_frostbite_archive_is_named_in_the_error() {
        let inst = install("lib-missing");
        let handler = CascHandler::open_local(&inst.root, "dai").unwrap();
        fs::remove_file(inst.root.join("Data").join("cas_01.cas")).unwrap();
        let message = handler
            .open_file_by_name("da3/props/staff.ebx")
            .unwrap_err()
            .to_string();
        assert!(message.contains("cas_01.cas"), "{message}");
        assert!(message.starts_with("I/O error"), "{message}");
    }
}

#[cfg(test)]
mod myp_tests {
    use rustydemon_myp::fixture::{
        install, ARCHIVES, FILES, MATERIAL_PATH, NAMED_BODY, NAMED_PATH, TEXTURE_BODY,
        TEXTURE_PATH, UNNAMED_BODY, UNNAMED_HASH,
    };

    use super::*;

    fn unnamed() -> String {
        root::myp::unnamed_path(ARCHIVES[1], UNNAMED_HASH)
    }

    #[test]
    fn opens_an_old_republic_install_by_path() {
        let inst = install("lib-open");
        let handler = CascHandler::open_local(&inst.root, "swtor").unwrap();
        assert_eq!(handler.root_type_name(), "MYP");
        assert_eq!(handler.root_count(), FILES);
        assert_eq!(handler.config.game_type, crate::GameType::OldRepublic);
        assert_eq!(handler.open_file_by_name(&unnamed()).unwrap(), UNNAMED_BODY);
    }

    #[test]
    fn an_old_republic_install_is_detected() {
        let inst = install("lib-detect");
        assert_eq!(
            CascConfig::detect_products(&inst.root),
            vec!["swtor".to_owned()]
        );
    }

    /// The archives hold hashes, not names, so a file nobody has named is
    /// listed under its archive by its hash.
    #[test]
    fn every_file_is_in_the_tree_without_a_listfile() {
        let inst = install("lib-tree");
        let mut handler = CascHandler::open_local(&inst.root, "swtor").unwrap();
        assert!(handler.has_builtin_paths());
        handler.load_builtin_paths();
        assert_eq!(handler.filename_count(), FILES);
        assert!(handler.file_exists_by_name("swtor_main_gfx_1/0123456789abcdef"));
    }

    /// The install's manifests name its models and their materials, and
    /// the materials name their textures.  Those files are listed where
    /// the game keeps them, not under their archive.
    #[test]
    fn a_file_the_install_names_is_listed_by_its_path() {
        let inst = install("lib-named");
        let handler = CascHandler::open_local(&inst.root, "swtor").unwrap();
        for path in [NAMED_PATH, MATERIAL_PATH, TEXTURE_PATH] {
            let listed = path.trim_start_matches('/');
            assert!(handler.file_exists_by_name(listed), "{listed}");
        }
        let texture = TEXTURE_PATH.trim_start_matches('/');
        let ckey = handler.resolve_hash(jenkins96(texture)).unwrap();
        assert_eq!(handler.open_by_ckey(&ckey).unwrap(), TEXTURE_BODY);
        let paths: Vec<String> = handler
            .root
            .builtin_paths()
            .into_iter()
            .map(|(_, p)| p)
            .collect();
        assert_eq!(
            paths.iter().filter(|p| p.starts_with(ARCHIVES[0])).count(),
            0,
            "every file of the first archive has a name: {paths:?}"
        );
        assert_eq!(
            paths.iter().filter(|p| p.starts_with(ARCHIVES[1])).count(),
            2
        );
    }

    /// A model names its materials and they name their textures by the
    /// path the game asks for.  Such a path reads whether or not the tree
    /// lists it.
    #[test]
    fn a_file_reads_by_the_path_the_game_asks_for() {
        let inst = install("lib-path");
        let handler = CascHandler::open_local(&inst.root, "swtor").unwrap();
        assert_eq!(handler.open_file_by_name(NAMED_PATH).unwrap(), NAMED_BODY);
        let bare = NAMED_PATH.trim_start_matches('/');
        assert_eq!(handler.open_file_by_name(bare).unwrap(), NAMED_BODY);
        let upper = NAMED_PATH.to_uppercase();
        assert_eq!(handler.open_file_by_name(&upper).unwrap(), NAMED_BODY);
    }

    #[test]
    fn a_path_no_archive_holds_is_not_found() {
        let inst = install("lib-missing-path");
        let handler = CascHandler::open_local(&inst.root, "swtor").unwrap();
        for path in ["/resources/nothing.gr2", "../../etc/passwd", ""] {
            assert!(
                matches!(
                    handler.open_file_by_name(path),
                    Err(CascError::FileNotFound(_))
                ),
                "{path:?}"
            );
        }
    }

    #[test]
    fn old_republic_files_load_on_a_background_thread() {
        let inst = install("lib-bg");
        let handler = CascHandler::open_local(&inst.root, "swtor").unwrap();
        let ckey = handler.resolve_hash(jenkins96(&unnamed())).unwrap();
        let load = handler.prepare_load(&ckey).unwrap();
        let bytes = std::thread::spawn(move || load.execute()).join().unwrap();
        assert_eq!(bytes.unwrap(), UNNAMED_BODY);
    }

    #[test]
    fn an_archive_that_goes_missing_is_an_io_error() {
        let inst = install("lib-gone");
        let handler = CascHandler::open_local(&inst.root, "swtor").unwrap();
        // The archive is held open, so cut it short where it lies.
        let path = inst
            .root
            .join("Assets")
            .join(format!("{}.tor", ARCHIVES[1]));
        fs::OpenOptions::new()
            .write(true)
            .open(&path)
            .unwrap()
            .set_len(8)
            .unwrap();
        assert!(handler.open_file_by_name(&unnamed()).is_err());
    }
}

#[cfg(test)]
mod unreal_tests {
    use rustydemon_unreal::install::fixture::holding;

    use super::*;

    /// A folder under the system's temporary one, removed when dropped.
    struct Scratch(std::path::PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// An install of a pak with two files and a patch with a newer copy
    /// of one of them.
    fn install(name: &str) -> Scratch {
        let root = std::env::temp_dir().join(format!(
            "rustydemon-lib-unreal-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let paks = root.join("Game/Content/Paks");
        std::fs::create_dir_all(&paks).unwrap();
        std::fs::write(
            paks.join("base.pak"),
            holding(&[("a.txt", b"old"), ("b.txt", b"bee")]),
        )
        .unwrap();
        std::fs::create_dir_all(root.join("Saved")).unwrap();
        std::fs::write(
            root.join("Saved/Game_1_P.pak"),
            holding(&[("a.txt", b"new")]),
        )
        .unwrap();
        Scratch(root)
    }

    #[test]
    fn opens_an_unreal_install_by_path() {
        let inst = install("open");
        let handler = CascHandler::open_local(&inst.0, "unreal").unwrap();
        assert_eq!(handler.root_type_name(), "Unreal");
        assert_eq!(handler.root_count(), 2);
        assert_eq!(handler.config.game_type, crate::GameType::Unreal);
        assert_eq!(
            handler.open_file_by_name("Game/Content/b.txt").unwrap(),
            b"bee"
        );
        // The patch's copy is the one read.
        assert_eq!(
            handler.open_file_by_name("Game/Content/a.txt").unwrap(),
            b"new"
        );
        assert!(handler.open_file_by_name("Game/Content/c.txt").is_err());
    }

    #[test]
    fn an_unreal_install_is_detected() {
        let inst = install("detect");
        assert!(CascConfig::is_unreal(&inst.0));
        assert_eq!(
            CascConfig::detect_products(&inst.0),
            vec!["unreal".to_owned()]
        );
    }

    #[test]
    fn every_file_is_in_the_tree_without_a_listfile() {
        let inst = install("tree");
        let mut handler = CascHandler::open_local(&inst.0, "unreal").unwrap();
        assert!(handler.has_builtin_paths());
        handler.load_builtin_paths();
        assert_eq!(handler.filename_count(), 2);
        assert!(handler.file_exists_by_name("Game/Content/a.txt"));
    }

    #[test]
    fn a_file_reads_by_its_key_and_through_a_prepared_load() {
        let inst = install("key");
        let handler = CascHandler::open_local(&inst.0, "unreal").unwrap();
        let ckey = handler
            .resolve_hash(jenkins96("Game/Content/b.txt"))
            .unwrap();
        assert_eq!(handler.open_by_ckey(&ckey).unwrap(), b"bee");
        assert!(handler.open_by_ckey(&root::unreal::key_for(99)).is_err());
    }
}

#[cfg(test)]
mod data_block_tests {
    use super::*;

    /// An index entry may claim any size. One that runs past the end of
    /// its archive is refused before a buffer of that size is made.
    #[test]
    fn a_block_longer_than_its_archive_is_refused_before_it_is_read() {
        let dir = std::env::temp_dir().join(format!("rd-data-block-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("data.000"), vec![0u8; 100]).unwrap();

        let too_long = read_data_block(&dir, 0, 0, 0x4000_0000);
        let past_the_end = read_data_block(&dir, 0, 90, 60);
        let fits = read_data_block(&dir, 0, 0, 100);
        fs::remove_dir_all(&dir).unwrap();

        assert!(
            matches!(too_long, Err(CascError::InvalidData(_))),
            "{too_long:?}"
        );
        assert!(
            matches!(past_the_end, Err(CascError::InvalidData(_))),
            "{past_the_end:?}"
        );
        assert_eq!(fits.unwrap().len(), 70);
    }
}
