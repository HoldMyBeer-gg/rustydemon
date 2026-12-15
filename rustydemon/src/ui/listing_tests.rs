//! The whole window drawn headless over an archive with very large folders.

use crate::app::CascExplorerApp;
use crate::ui::a11y::testing::{frame_in, sized};
use rustydemon_lib::{CascFile, CascFolder, CascHandler};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A folder of `n` files named `<prefix>00000.blp` and up.
fn folder(name: &str, prefix: &str, n: u64) -> CascFolder {
    let mut f = CascFolder::new(name);
    for i in 0..n {
        let file = CascFile {
            name: format!("{prefix}{i:05}.blp"),
            full_path: format!("{name}/{prefix}{i:05}.blp"),
            hash: i + 1,
            file_data_id: None,
        };
        f.files.insert(file.name.clone(), file);
    }
    f
}

fn root(child: CascFolder) -> CascFolder {
    let mut root = CascFolder::new("");
    root.folders.insert(child.name.clone(), child);
    root
}

/// The app with an archive open that holds `tree`. The archive itself is a
/// Diablo Immortal install with nothing in it.
pub(super) fn app_with(tag: &str, tree: CascFolder) -> (egui::Context, CascExplorerApp) {
    let base = std::env::temp_dir().join(format!("rd-listing-{tag}-{}", std::process::id()));
    let mpk = base.join("Package").join("MPK");
    std::fs::create_dir_all(&mpk).unwrap();
    std::fs::write(mpk.join("Resources.mpk"), b"").unwrap();
    // Version 1, no entries, and the MD5 of those eight bytes.
    let index = b"\x01\0\0\0\0\0\0\0\
        \x33\xcd\xec\xcc\xce\xbe\x80\x32\x9f\x1f\xdb\xee\x7f\x58\x74\xcb";
    std::fs::write(mpk.join("Resources.mpkinfo"), index).unwrap();
    let handler = CascHandler::open_local(&base, "anbs");
    std::fs::remove_dir_all(&base).unwrap();
    let mut handler = handler.unwrap();
    handler.root_folder = Some(tree);

    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let mut app = CascExplorerApp::new(&eframe::CreationContext::_new_kittest(ctx.clone()));
    app.handler = Some(Arc::new(handler));
    (ctx, app)
}

/// Names on screen after one frame.
fn names(ctx: &egui::Context, app: &mut CascExplorerApp) -> Vec<String> {
    frame_in(ctx, sized([1000.0, 500.0]), |ui| {
        crate::ui::draw(ui, app);
    })
    .nodes
    .iter()
    .filter_map(|(_, n)| n.label().map(str::to_owned))
    .collect()
}

/// Time for ten frames, once the window has settled.
fn ten_frames(ctx: &egui::Context, app: &mut CascExplorerApp) -> Duration {
    names(ctx, app);
    let start = Instant::now();
    for _ in 0..10 {
        names(ctx, app);
    }
    start.elapsed()
}

/// Drawing the row of a closed folder must not read what is inside it.
#[test]
fn a_large_closed_folder_does_not_slow_the_window() {
    let (ctx, mut app) = app_with("closed", root(folder("huge", "f", 80_000)));
    let took = ten_frames(&ctx, &mut app);
    assert!(took < Duration::from_secs(1), "ten frames took {took:?}");
}

/// Nor must an open one be read and sorted again for every frame.
#[test]
fn a_large_open_folder_is_not_sorted_every_frame() {
    let (ctx, mut app) = app_with("open", root(folder("huge", "f", 80_000)));
    app.expanded.insert("huge".into());
    let took = ten_frames(&ctx, &mut app);
    assert!(took < Duration::from_secs(1), "ten frames took {took:?}");
}

/// The middle column stops at 2,000 files. They are the first by name, not
/// whichever the folder happened to hand over first.
#[test]
fn a_cut_short_folder_shows_its_first_files() {
    let (ctx, mut app) = app_with("first", root(folder("huge", "f", 10_000)));
    app.browsed_folder = Some("huge".into());
    let mut shown: Vec<String> = names(&ctx, &mut app)
        .into_iter()
        .filter(|n| n.ends_with(".blp"))
        .collect();
    shown.sort_unstable();
    let first: Vec<String> = (0..2000).map(|i| format!("f{i:05}.blp")).collect();
    assert!(
        shown == first,
        "{} files, from {:?}",
        shown.len(),
        shown.first()
    );
}

/// Loading a listfile replaces the tree under an archive that stays open.
#[test]
fn a_new_tree_is_shown_at_once() {
    let (ctx, mut app) = app_with("swap", root(folder("art", "old", 3)));
    app.expanded.insert("art".into());
    app.browsed_folder = Some("art".into());
    let before = names(&ctx, &mut app);
    assert!(before.iter().any(|n| n == "old00000.blp"), "{before:?}");

    let list = std::env::temp_dir().join(format!("rd-listing-{}.csv", std::process::id()));
    std::fs::write(&list, "art/new00000.blp\n").unwrap();
    app.load_listfile(list.clone());
    while app.loading {
        app.poll_background(&ctx);
        std::thread::yield_now();
    }
    std::fs::remove_file(&list).unwrap();
    let after = names(&ctx, &mut app);
    assert!(after.iter().any(|n| n == "new00000.blp"), "{after:?}");
    assert!(!after.iter().any(|n| n == "old00000.blp"), "{after:?}");
}
