//! The app's executable. Everything it does is in the library beside it,
//! where the fuzz targets can reach the file readers too.

// On Windows, the MSVC linker defaults to the "console" subsystem, which
// makes the OS allocate a console window on launch (the stray command
// window). Switch to the GUI subsystem for release builds. Debug builds
// keep the console so stderr / eprintln diagnostics stay visible.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() -> eframe::Result {
    rustydemon::run()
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
