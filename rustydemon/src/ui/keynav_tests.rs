//! The whole window, drawn headless over a small made-up archive and driven
//! with key presses.

use crate::app::CascExplorerApp;
use crate::ui::a11y::testing::{frame_in, sized};
use crate::ui::listing_tests::app_with;
use egui::accesskit::{Node, TreeUpdate};
use egui::{Event, Key, Modifiers};
use rustydemon_lib::{CascFile, CascFolder};

struct Window {
    ctx: egui::Context,
    app: CascExplorerApp,
    last: TreeUpdate,
}

fn file(name: &str, hash: u64) -> CascFile {
    CascFile {
        name: name.into(),
        full_path: format!("{hash}/{name}"),
        hash,
        file_data_id: None,
    }
}

fn folder(name: &str, folders: Vec<CascFolder>, files: Vec<CascFile>) -> CascFolder {
    let mut f = CascFolder::new(name);
    f.folders = folders.into_iter().map(|c| (c.name.clone(), c)).collect();
    f.files = files.into_iter().map(|c| (c.name.clone(), c)).collect();
    f
}

/// art/{sub/{deep.txt}, a.txt, b.txt, c.txt}, long/{150 files}, readme.txt
fn tree() -> CascFolder {
    let sub = folder("sub", vec![], vec![file("deep.txt", 1)]);
    let art = folder(
        "art",
        vec![sub],
        vec![file("a.txt", 2), file("b.txt", 3), file("c.txt", 4)],
    );
    let many = (0..150).map(|i| file(&format!("f{i:03}.txt"), 1000 + i));
    let long = folder("long", vec![], many.collect());
    folder("", vec![art, long], vec![file("readme.txt", 5)])
}

fn key(key: Key, pressed: bool, modifiers: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }
}

impl Window {
    fn new(tag: &str) -> Self {
        let (ctx, app) = app_with(&format!("keys-{tag}"), tree());
        let last = frame_in(&ctx, sized([1000.0, 500.0]), |_| {});
        let mut w = Self { ctx, app, last };
        w.frame(vec![], Modifiers::NONE);
        w
    }

    fn frame(&mut self, mut events: Vec<Event>, modifiers: Modifiers) {
        events.insert(0, Event::ModifiersChanged(modifiers));
        let input = egui::RawInput {
            events,
            ..sized([1000.0, 500.0])
        };
        let app = &mut self.app;
        self.last = frame_in(&self.ctx, input, |ui| {
            crate::ui::draw(ui, app);
        });
    }

    /// Press and release, then let the window settle.
    fn press_with(&mut self, k: Key, modifiers: Modifiers) {
        self.frame(vec![key(k, true, modifiers)], modifiers);
        self.frame(vec![key(k, false, modifiers)], modifiers);
        self.frame(vec![], Modifiers::NONE);
    }

    fn press(&mut self, keys: &[Key]) {
        for k in keys {
            self.press_with(*k, Modifiers::NONE);
        }
    }

    fn focused(&self) -> &Node {
        self.node(|id, _| id == self.last.focus).unwrap()
    }

    fn node(&self, want: impl Fn(egui::accesskit::NodeId, &Node) -> bool) -> Option<&Node> {
        self.last
            .nodes
            .iter()
            .find(|(id, n)| want(*id, n))
            .map(|(_, n)| n)
    }

    /// Name of the focused row, after the column it is in. Only rows of the
    /// middle column carry a description.
    fn at(&self) -> String {
        let n = self.focused();
        let column = if n.description().is_some() {
            "files"
        } else {
            "tree"
        };
        format!("{column}: {}", n.label().unwrap_or("?"))
    }

    fn click(&mut self, label: &str) {
        let b = self
            .node(|_, n| n.label() == Some(label))
            .and_then(Node::bounds)
            .unwrap();
        let pos = egui::pos2((b.x0 + b.x1) as f32 / 2.0, (b.y0 + b.y1) as f32 / 2.0);
        self.frame(vec![Event::PointerMoved(pos)], Modifiers::NONE);
        for pressed in [true, false] {
            let press = Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            };
            self.frame(vec![press], Modifiers::NONE);
        }
        self.frame(vec![], Modifiers::NONE);
    }

    fn previewed(&self) -> Option<u64> {
        self.app.selected.as_ref().map(|s| s.result.hash)
    }

    fn marked(&self) -> Vec<u64> {
        let mut all: Vec<u64> = self.app.multi_selected.iter().copied().collect();
        all.sort_unstable();
        all
    }
}

use Key::{ArrowDown as Down, ArrowLeft as Left, ArrowRight as Right, ArrowUp as Up};

#[test]
fn arrows_walk_the_tree_one_row_at_a_time() {
    let mut w = Window::new("walk");
    w.press(&[Down]);
    assert_eq!(w.at(), "tree: Game Root");
    w.press(&[Down]);
    assert_eq!(w.at(), "tree: art");
    w.press(&[Down]);
    assert_eq!(w.at(), "tree: long");
    w.press(&[Up, Up, Up]);
    assert_eq!(w.at(), "tree: Game Root");
}

#[test]
fn right_and_left_open_and_close_folders() {
    let mut w = Window::new("expand");
    w.press(&[Down, Down]);
    assert_eq!(w.focused().is_expanded(), Some(false));
    w.press(&[Right]);
    assert_eq!(w.at(), "tree: art");
    assert_eq!(w.focused().is_expanded(), Some(true));
    w.press(&[Right]);
    assert_eq!(w.at(), "tree: sub");
    w.press(&[Down, Left]);
    assert_eq!(w.at(), "tree: art");
    w.press(&[Left]);
    assert_eq!(w.at(), "tree: art");
    assert!(!w.app.expanded.contains("art"));
}

#[test]
fn enter_opens_a_folder_and_moves_into_it() {
    let mut w = Window::new("enter");
    w.press(&[Down, Down, Key::Enter]);
    assert_eq!(w.app.browsed_folder.as_deref(), Some("art"));
    assert_eq!(w.at(), "files: sub");
    w.press(&[Down, Key::Enter]);
    assert_eq!(w.at(), "files: a.txt");
    assert_eq!(w.marked(), [2]);
    w.press(&[Down, Key::Enter]);
    assert_eq!(w.marked(), [3]);
}

#[test]
fn enter_and_backspace_go_down_and_up_in_the_middle_column() {
    let mut w = Window::new("updown");
    w.press(&[Down, Down, Key::Enter, Key::Enter]);
    assert_eq!(w.app.browsed_folder.as_deref(), Some("art/sub"));
    assert_eq!(w.at(), "files: deep.txt");
    w.press(&[Key::Backspace]);
    assert_eq!(w.app.browsed_folder.as_deref(), Some("art"));
    assert_eq!(w.at(), "files: sub");
    w.press(&[Key::Backspace]);
    assert_eq!(w.app.browsed_folder.as_deref(), Some(""));
    assert_eq!(w.at(), "files: art");
    w.press(&[Key::Backspace]);
    assert_eq!(w.app.browsed_folder.as_deref(), Some(""));
}

#[test]
fn opening_a_folder_previews_the_file_it_lands_on() {
    let mut w = Window::new("landing");
    w.press(&[Down, Down, Key::Enter]);
    assert_eq!((w.at().as_str(), w.marked()), ("files: sub", vec![]));
    w.press(&[Key::Enter]);
    // The test archive holds no data to preview, so see what was picked.
    assert_eq!((w.at().as_str(), w.marked()), ("files: deep.txt", vec![1]));
}

#[test]
fn clicking_a_folder_previews_nothing() {
    let mut w = Window::new("click-folder");
    w.press(&[Down, Down, Key::Enter]);
    w.click("sub");
    assert_eq!(w.app.browsed_folder.as_deref(), Some("art/sub"));
    assert_eq!((w.at().as_str(), w.marked()), ("files: deep.txt", vec![]));
}

/// Going to the tree and back must not undo a marked set of files.
#[test]
fn crossing_back_keeps_the_marked_files() {
    let mut w = Window::new("keep-marks");
    w.press(&[Down, Down, Key::Enter, Down, Key::Enter]);
    w.app.multi_selected.insert(3);
    w.press(&[Left, Down, Down, Right]);
    assert_eq!(w.at(), "files: a.txt");
    assert_eq!(w.marked(), [2, 3]);
}

#[test]
fn left_and_right_cross_between_the_columns() {
    let mut w = Window::new("cross");
    w.press(&[Down, Down, Key::Enter, Down, Left]);
    assert_eq!(w.at(), "tree: art");
    w.press(&[Down, Down]);
    assert_eq!(w.at(), "tree: readme.txt");
    w.press(&[Right]);
    assert_eq!(w.at(), "files: a.txt");
}

/// Right from the tree has nowhere to go while the middle column is empty,
/// and must not wait there and take the keyboard once it fills.
#[test]
fn an_empty_middle_column_is_not_entered_later() {
    let mut w = Window::new("empty");
    w.press(&[Down, Down, Down, Down, Right]);
    assert_eq!(w.at(), "tree: readme.txt");
    w.app.browsed_folder = Some("art".into());
    w.press(&[Up]);
    assert_eq!(w.at(), "tree: long");
}

/// Holding an arrow runs past files without loading any, even where it
/// stops: Enter opens the one it stopped on.
#[test]
fn a_held_arrow_opens_nothing() {
    let mut w = Window::new("held");
    w.press(&[Down, Down, Key::Enter]);
    let none = Modifiers::NONE;
    for _ in 0..3 {
        w.frame(vec![key(Down, true, none)], none);
    }
    w.frame(vec![key(Down, false, none)], none);
    assert_eq!(w.at(), "files: c.txt");
    assert_eq!(w.marked(), Vec::<u64>::new());
    w.press(&[Key::Enter]);
    assert_eq!(w.marked(), [4]);
}

#[test]
fn several_presses_in_one_frame_all_count() {
    let mut w = Window::new("burst");
    let none = Modifiers::NONE;
    let tap = [key(Down, true, none), key(Down, false, none)];
    w.frame([tap.clone(), tap.clone(), tap].concat(), none);
    w.frame(vec![], none);
    assert_eq!(w.at(), "tree: long");
}

#[test]
fn end_home_and_paging_keep_the_row_on_screen() {
    let mut w = Window::new("scroll");
    w.press(&[Down, Down, Down, Key::Enter, Key::End]);
    assert_eq!(w.at(), "files: f149.txt");
    for _ in 0..60 {
        w.frame(vec![], Modifiers::NONE);
    }
    let b = w.focused().bounds().unwrap();
    assert!(b.y0 >= 0.0 && b.y1 <= 500.0, "{b:?}");
    w.press(&[Key::PageUp]);
    let name = w.at();
    assert!(
        ("files: f120.txt".."files: f149.txt").contains(&name.as_str()),
        "{name}"
    );
    w.press(&[Key::Home]);
    assert_eq!(w.at(), "files: f000.txt");
}

/// One Tab leaves a column, however many rows it has.
#[test]
fn tab_does_not_stop_at_every_row() {
    let mut w = Window::new("tab");
    w.press(&[Down, Down]);
    w.press(&[Key::Tab]);
    assert_ne!(w.at(), "tree: long");
    w.press_with(Key::Tab, Modifiers::SHIFT);
    assert_eq!(w.at(), "tree: art");
}

#[test]
fn arrows_carry_on_from_a_clicked_row() {
    let mut w = Window::new("click");
    w.click("long");
    assert_eq!(w.app.browsed_folder.as_deref(), Some("long"));
    assert_eq!(w.at(), "tree: long");
    w.press(&[Down]);
    assert_eq!(w.at(), "tree: readme.txt");
}

#[test]
fn select_all_still_works_with_a_row_focused() {
    let mut w = Window::new("all");
    w.press(&[Down, Down, Key::Enter, Down]);
    w.press_with(Key::A, Modifiers::COMMAND);
    assert_eq!(w.marked(), [2, 3, 4]);
}

#[test]
fn ctrl_arrows_and_space_mark_several_files() {
    let mut w = Window::new("mark");
    w.press(&[Down, Down, Key::Enter, Down, Key::Enter]);
    w.press_with(Down, Modifiers::CTRL);
    w.press_with(Down, Modifiers::CTRL);
    assert_eq!(w.marked(), [2]);
    w.press_with(Key::Space, Modifiers::CTRL);
    assert_eq!(w.marked(), [2, 4]);
}

/// Arrows typed into the search box belong to the search box.
#[test]
fn the_search_box_keeps_its_keys() {
    let mut w = Window::new("search");
    w.click("Search files");
    w.press(&[Left, Key::Backspace, Key::Home]);
    assert_eq!(w.focused().label(), Some("Search files"));
}

/// Enter in the search box, then Down, goes to the first result. One file
/// can be found more than once, and each is its own row.
#[test]
fn down_after_a_search_enters_the_results() {
    let mut w = Window::new("results");
    w.click("Search files");
    w.press(&[Key::Enter]);
    let found = |name: &str, hash| rustydemon_lib::SearchResult {
        hash,
        filename: Some(name.into()),
        file_data_id: None,
        locale: rustydemon_lib::LocaleFlags::ALL,
        content: rustydemon_lib::ContentFlags::NONE,
        ckey: rustydemon_lib::Md5Hash::default(),
    };
    w.app.search_results = vec![found("x/one", 1), found("x/one", 1), found("x/two", 2)];
    w.frame(vec![], Modifiers::NONE);
    w.press(&[Down]);
    assert_eq!(w.at(), "files: one");
    w.press(&[Down]);
    assert_eq!(w.at(), "files: one");
    w.press(&[Down]);
    assert_eq!(w.at(), "files: two");
}

/// Up and down only move the outline. Nothing opens until Enter or a
/// click, so a clicked row keeps its highlight while the arrows wander.
#[test]
fn arrows_in_the_middle_column_only_move_the_outline() {
    let mut w = Window::new("outline-files");
    w.press(&[Down, Down, Key::Enter]);
    w.press(&[Down]);
    assert_eq!(w.at(), "files: a.txt");
    assert_eq!(w.marked(), Vec::<u64>::new());
    assert_eq!(w.previewed(), None);
    w.press(&[Key::Enter]);
    assert_eq!(w.marked(), [2]);
    w.press(&[Down]);
    assert_eq!(w.at(), "files: b.txt");
    assert_eq!(w.marked(), [2], "the row Enter opened stays the one shown");
}

#[test]
fn arrows_in_the_tree_only_move_the_outline() {
    let mut w = Window::new("outline-tree");
    w.press(&[Down, Down, Down, Down]);
    assert_eq!(w.at(), "tree: readme.txt");
    assert_eq!(w.previewed(), None);
    w.press(&[Key::Enter]);
    assert_eq!(w.previewed(), Some(5));
}
