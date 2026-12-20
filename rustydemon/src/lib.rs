//! The rustydemon app: a window for looking through game archives.
//!
//! It is a library so that the executable stays a few lines and the fuzz
//! targets can reach the file readers. Nothing here is an interface for
//! other crates to build on.

// The file readers take every number from a file: no index or sum goes
// unchecked. A reader that opens with an allow for these two is not
// converted yet. Next, smallest first: the short ones under preview, then
// text_preview, vid_preview, tex_preview and pow_preview.
#![cfg_attr(
    not(test),
    deny(clippy::indexing_slicing, clippy::arithmetic_side_effects)
)]

// The window and its drawing work on numbers of their own making.
#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod app;
#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod audio;
mod deep_search;
mod gamescope;
mod installs;
mod launch_args;
pub mod pow_preview;
mod preview;
pub mod tex_preview;
pub mod text_preview;
#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod ui;
pub mod vid_preview;
#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod viewport3d;

#[doc(hidden)]
pub mod fuzz;

use app::CascExplorerApp;

/// The main window. The app id is what a Wayland desktop matches against
/// installed desktop entries to find the icon; the icon given here only
/// reaches X11 and Windows.
///
/// Under gamescope it fills the screen: there is no window chrome there to
/// maximise it with.
fn viewport(fullscreen: bool) -> egui::ViewportBuilder {
    let builder = egui::ViewportBuilder::default()
        .with_title(app::APP_TITLE)
        .with_app_id(app::APP_ID)
        .with_inner_size([1100.0, 700.0])
        .with_min_inner_size([800.0, 500.0])
        .with_icon(
            eframe::icon_data::from_png_bytes(include_bytes!("../icon.png")).unwrap_or_default(),
        );
    if fullscreen {
        builder.with_fullscreen(true)
    } else {
        builder
    }
}

/// Open the window and run until it is closed.
pub fn run() -> eframe::Result {
    // `rustydemon [GAME_DIR] [--listfile FILE]`, both optional.  Relative
    // paths (including `.`) are resolved against the current directory.
    let args = launch_args::parse(std::env::args().skip(1));
    let open_path = args.game_dir.map(launch_args::absolute);
    let listfile = args.listfile.map(launch_args::absolute);
    let problem = args.problem;

    let native_options = eframe::NativeOptions {
        viewport: viewport(gamescope::here()),
        ..Default::default()
    };

    eframe::run_native(
        app::APP_TITLE,
        native_options,
        Box::new(move |cc| {
            let mut app = CascExplorerApp::new(cc);
            app.pending_listfile = listfile;
            if let Some(path) = open_path {
                app.open_game_dir(path);
            } else if let Some(listfile) = &app.pending_listfile {
                app.status = format!(
                    "Listfile {} will load when an archive is opened.",
                    listfile.display()
                );
            }
            if let Some(problem) = problem {
                app.status = problem;
            }
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod app_id_tests {
    /// A Wayland desktop finds a window's icon by looking up a desktop
    /// entry named after its app id. Left unset, the id was the window
    /// title, no entry matched, and KDE drew its stand-in icon.
    #[test]
    fn the_window_is_identified_by_the_name_of_its_desktop_entry() {
        assert_eq!(
            super::viewport(false).app_id.as_deref(),
            Some(crate::app::APP_ID)
        );
        let entry = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../packaging/aur/rustydemon-bin")
            .join(format!("{}.desktop", crate::app::APP_ID));
        assert!(entry.is_file(), "no desktop entry at {}", entry.display());
    }

    #[test]
    fn the_window_keeps_its_title() {
        assert_eq!(
            super::viewport(false).title.as_deref(),
            Some(crate::app::APP_TITLE)
        );
    }
}
