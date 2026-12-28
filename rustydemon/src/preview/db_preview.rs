//! World of Warcraft's data tables in the details panel, and where the
//! definitions that name their columns are kept.

#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)
)]

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock, RwLock};

use rustydemon_lib::{key_service, CascHandler};

use super::db_defs::{Definitions, FILE_NAME, MAX_FILE};
use super::db_table::{Grid, Names, TableView, SPELL_NAMES};
use super::{ExportAction, PreviewOutput, PreviewPlugin, SiblingFetcher};

/// Where the community publishes the definitions.
pub const DOWNLOAD: &str = "https://github.com/wowdev/WoWDBDefs/releases/latest/download/all.bdbd";

type Shared = RwLock<Option<Arc<Definitions>>>;

fn shared() -> &'static Shared {
    static DEFS: OnceLock<Shared> = OnceLock::new();
    DEFS.get_or_init(|| {
        RwLock::new(
            saved_path()
                .and_then(|p| read(&p).ok())
                .map(|r| Arc::new(r.1)),
        )
    })
}

/// The definitions in use: those kept from an earlier run, until others
/// are loaded.
pub fn definitions() -> Option<Arc<Definitions>> {
    shared().read().ok()?.clone()
}

/// The settings folder's copy, whether or not it is there.
pub fn saved_path() -> Option<PathBuf> {
    // The key file can be moved by a variable of its own, which says
    // nothing about where settings go.
    let var = |k: &str| (k != key_service::KEY_FILE_ENV).then(|| std::env::var(k).ok())?;
    let keys = key_service::user_key_file_from_env(
        &var,
        cfg!(target_os = "windows"),
        cfg!(target_os = "macos"),
    )?;
    Some(keys.with_file_name(FILE_NAME))
}

fn read(path: &Path) -> Result<(Vec<u8>, Definitions), String> {
    let mut data = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_FILE.saturating_add(1)).read_to_end(&mut data))
        .map_err(|e| format!("Could not read {}: {e}", path.display()))?;
    if u64::try_from(data.len()).map_or(true, |n| n > MAX_FILE) {
        return Err(format!("{} is too large", path.display()));
    }
    let defs = Definitions::parse(&data)?;
    Ok((data, defs))
}

/// Copies the definitions at `from` to `keep` once they are known to read.
fn keep(from: &Path, keep: &Path) -> Result<Definitions, String> {
    let (data, defs) = read(from)?;
    let part = keep.with_extension("part");
    keep.parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|()| std::fs::write(&part, &data))
        .and_then(|()| std::fs::rename(&part, keep))
        .map_err(|e| format!("Could not save {}: {e}", keep.display()))?;
    Ok(defs)
}

/// Uses the definitions in this file, now and in later runs. Returns how
/// many tables they name.
pub fn load(from: &Path) -> Result<usize, String> {
    let to = saved_path().ok_or("There is no settings folder to keep them in")?;
    let defs = keep(from, &to)?;
    let count = defs.len();
    *shared().write().map_err(|e| e.to_string())? = Some(Arc::new(defs));
    Ok(count)
}

/// The open archive's spell names, read on first use.
pub type Cache = std::cell::OnceCell<Option<Names>>;

/// Names the spells in a preview's table and offers the table as CSV.
pub fn finish(preview: &mut PreviewOutput, cache: &Cache, handler: Option<&CascHandler>) {
    let Some(view) = &mut preview.table else {
        return;
    };
    if view.grid.has_spells() {
        let names = cache.get_or_init(|| {
            let file = handler?.open_text_file_by_fdid_partial(SPELL_NAMES).ok()?;
            let grid = Grid::read(&file.data, definitions().as_deref()).ok()?;
            Some(Arc::new(grid.names()))
        });
        if let (Some(names), Some(grid)) = (names, Arc::get_mut(&mut view.grid)) {
            grid.name_spells(Arc::clone(names));
            *view.state.get_mut() = view.grid.fresh_state();
        }
    }
    let grid = Arc::clone(&view.grid);
    preview.extra_exports.push(ExportAction {
        label: "Export As CSV",
        default_extension: "csv",
        filter_name: "CSV table",
        build: Arc::new(move |_, _| grid.csv()),
    });
}

pub struct Db2Preview;

impl PreviewPlugin for Db2Preview {
    fn name(&self) -> &str {
        "WoW data table"
    }

    fn can_preview(&self, _filename: &str, data: &[u8]) -> bool {
        data.starts_with(b"WDC5")
    }

    fn build(
        &self,
        _filename: &str,
        data: &[u8],
        _ctx: &egui::Context,
        _siblings: &SiblingFetcher<'_>,
    ) -> PreviewOutput {
        match Grid::read(data, definitions().as_deref()) {
            Ok(grid) => PreviewOutput {
                table: Some(TableView::new(grid)),
                ..PreviewOutput::new()
            },
            Err(e) => PreviewOutput {
                text: Some(format!("This table could not be shown: {e}.")),
                ..PreviewOutput::new()
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preview::db_defs::tests::{Col, Writer};

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rustydemon-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn good_definitions_are_kept_and_bad_ones_leave_the_old_alone() {
        let dir = folder("defs");
        let (from, to) = (dir.join("new.bdbd"), dir.join("settings").join(FILE_NAME));
        let col = Col {
            kind: 0,
            name: "ID",
            refers_to: "",
        };
        let good = Writer::default()
            .table(1, "T", &[col], &[(&[2], &[(0, 32, 0)])])
            .done();
        std::fs::write(&from, &good).unwrap();
        assert_eq!(keep(&from, &to).unwrap().len(), 1);
        assert_eq!(std::fs::read(&to).unwrap(), good);

        std::fs::write(&from, &good[..good.len() - 1]).unwrap();
        assert!(keep(&from, &to).is_err());
        assert_eq!(std::fs::read(&to).unwrap(), good);
        assert!(keep(&dir.join("missing"), &to).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_data_tables_are_claimed() {
        assert!(Db2Preview.can_preview("x", b"WDC5...."));
        assert!(!Db2Preview.can_preview("x.db2", b"WDC4...."));
        assert!(!Db2Preview.can_preview("x.db2", b""));
    }

    /// The spell tables of a real install, written out as CSV beside the
    /// definitions, when a game folder and an output folder are given.
    #[test]
    fn a_real_install_gives_its_spell_tables() {
        let var = |n| std::env::var_os(n).map(PathBuf::from);
        let (Some(game), Some(defs), Some(out)) = (
            var("RUSTYDEMON_GAME"),
            var("RUSTYDEMON_BDBD"),
            var("RUSTYDEMON_OUT"),
        ) else {
            return;
        };
        let defs = read(&defs).unwrap().1;
        let casc = CascHandler::open_local(&game, "wowf").unwrap();
        let table = |id| {
            let start = std::time::Instant::now();
            let file = casc
                .open_text_file_by_fdid_partial(id)
                .map_err(|e| e.to_string())?;
            let opened = start.elapsed();
            let grid = Grid::read(&file.data, Some(&defs))?;
            println!(
                "{}: {} rows, {} locked, {:?}, open {opened:?}, with reading {:?}",
                grid.name,
                grid.len(),
                grid.locked(),
                grid.note,
                start.elapsed()
            );
            Ok::<_, String>(grid)
        };
        let names = Arc::new(table(SPELL_NAMES).unwrap().names());
        for id in [1140088, 982806, 1140089] {
            match table(id) {
                Ok(mut grid) => {
                    grid.name_spells(Arc::clone(&names));
                    let path = out.join(format!("{}.csv", grid.name));
                    std::fs::write(path, grid.csv().unwrap()).unwrap();
                }
                Err(e) => println!("{id}: {e}"),
            }
        }
    }
}
