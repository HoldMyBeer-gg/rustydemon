// On Windows, the MSVC linker defaults to the "console" subsystem, which
// makes the OS allocate a console window on launch (the stray command
// window). Switch to the GUI subsystem for release builds. Debug builds
// keep the console so stderr / eprintln diagnostics stay visible.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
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

use app::CascExplorerApp;

/// The main window. The app id is what a Wayland desktop matches against
/// installed desktop entries to find the icon; the icon given here only
/// reaches X11 and Windows.
fn viewport() -> egui::ViewportBuilder {
    egui::ViewportBuilder::default()
        .with_title(app::APP_TITLE)
        .with_app_id(app::APP_ID)
        .with_inner_size([1100.0, 700.0])
        .with_min_inner_size([800.0, 500.0])
        .with_icon(
            eframe::icon_data::from_png_bytes(include_bytes!("../icon.png")).unwrap_or_default(),
        )
}

fn main() -> eframe::Result {
    // `rustydemon [GAME_DIR] [--listfile FILE]`, both optional.  Relative
    // paths (including `.`) are resolved against the current directory.
    let args = launch_args::parse(std::env::args().skip(1));
    let open_path = args.game_dir.map(launch_args::absolute);
    let listfile = args.listfile.map(launch_args::absolute);
    let problem = args.problem;

    let native_options = eframe::NativeOptions {
        viewport: viewport(),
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

/// The window icon is set at run time, which Windows only shows while the
/// app is running. Explorer, the Start menu and pinned shortcuts read the
/// icon stored in the executable itself.
#[cfg(all(test, windows))]
mod exe_icon_tests {
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(name: *const u16) -> *mut core::ffi::c_void;
        fn FindResourceW(
            module: *mut core::ffi::c_void,
            name: *const u16,
            kind: *const u16,
        ) -> *mut core::ffi::c_void;
    }

    #[test]
    fn the_executable_carries_an_icon() {
        // Windows takes a small integer in place of a name pointer for
        // numbered resources (MAKEINTRESOURCE).  `without_provenance` says
        // exactly that: an address that is a number, never dereferenced.
        let id = |n: usize| core::ptr::without_provenance::<u16>(n);
        const ICON_ID: usize = 1;
        const RT_GROUP_ICON: usize = 14;
        // SAFETY: a null name asks for this executable; nothing here is
        // dereferenced.
        let found = unsafe {
            let exe = GetModuleHandleW(core::ptr::null());
            FindResourceW(exe, id(ICON_ID), id(RT_GROUP_ICON))
        };
        assert!(!found.is_null(), "no icon group resource in the executable");
    }
}

#[cfg(test)]
mod app_id_tests {
    /// A Wayland desktop finds a window's icon by looking up a desktop
    /// entry named after its app id. Left unset, the id was the window
    /// title, no entry matched, and KDE drew its stand-in icon.
    #[test]
    fn the_window_is_identified_by_the_name_of_its_desktop_entry() {
        assert_eq!(
            super::viewport().app_id.as_deref(),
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
            super::viewport().title.as_deref(),
            Some(crate::app::APP_TITLE)
        );
    }
}
