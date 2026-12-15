//! Moving through the file browser and the middle column from the keyboard.
//!
//! The focused row has egui's own keyboard focus, so screen readers follow
//! along and Enter or Space act on it like a click. Only one row of each
//! column is a Tab stop: a column can hold thousands.
//!
//! A column calls [`Rows::begin`], then for every row [`Rows::place`] before
//! it is drawn and [`Rows::placed`] after, then [`Rows::end`]. Keys are
//! acted on at the start of a frame against the rows of the frame before.

use super::theme::rd;
use egui::{Context, Event, Id, Key, Sense};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Column {
    /// The file browser on the left.
    Tree,
    /// The folder or search results in the middle.
    Files,
}

impl Column {
    fn other(self) -> Self {
        match self {
            Self::Tree => Self::Files,
            Self::Files => Self::Tree,
        }
    }

    fn state_id(self) -> Id {
        Id::unique(("keynav", self))
    }

    /// Id of the row for `key`. It must not depend on where the row is
    /// drawn, or scrolling would lose the focus.
    pub fn row_id(self, key: impl std::hash::Hash + std::fmt::Debug) -> Id {
        Id::unique(("keynav row", self, key))
    }
}

/// A row the keyboard should go to once it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Goal {
    First,
    /// The first row, as if the arrows had landed on it.
    Open,
    /// This row, or the first when there is no such row.
    Row(Id),
}

#[derive(Clone, Copy)]
struct Row {
    id: Id,
    depth: i32,
    /// For a folder that opens in place: whether it is open.
    open: Option<bool>,
}

#[derive(Clone, Default)]
struct State {
    rows: Vec<Row>,
    /// The row Tab stops at: the last one to have the focus.
    stop: Option<Id>,
    goal: Option<Goal>,
    /// A row the arrows landed on that has not been told yet.
    owed: Option<Id>,
    /// Rows that fit on screen.
    page: usize,
}

/// What the keyboard asks of a row, and how it must sense input.
pub struct Placed {
    pub sense: Sense,
    /// The arrows landed here: a file should be previewed.
    pub arrived: bool,
    /// Open the folder in place if it is closed, close it if it is open.
    pub toggle: bool,
}

pub struct Rows {
    column: Column,
    state: State,
    toggle: Option<Id>,
    /// Tell the owed row now, even though a key is still down.
    settled: bool,
    key_held: bool,
    up: bool,
    next_goal: Option<Goal>,
}

const KEYS: [Key; 8] = [
    Key::ArrowUp,
    Key::ArrowDown,
    Key::ArrowLeft,
    Key::ArrowRight,
    Key::Home,
    Key::End,
    Key::PageUp,
    Key::PageDown,
];

fn current_id() -> Id {
    Id::unique("keynav current column")
}

/// Make `column` the one the arrows enter while nothing has the focus.
pub fn prefer(ctx: &Context, column: Column) {
    ctx.data_mut(|d| d.insert_temp(current_id(), column));
}

/// Move the keyboard to a row of `column`.
pub fn enter(ctx: &Context, column: Column, goal: Goal) {
    ctx.data_mut(|d| {
        d.get_temp_mut_or_default::<State>(column.state_id()).goal = Some(goal);
    });
    ctx.request_repaint();
}

/// Move the keyboard to the row of `column` it was last on.
fn cross_to(ctx: &Context, column: Column) {
    let stop = ctx.data(|d| d.get_temp::<State>(column.state_id()).and_then(|s| s.stop));
    enter(ctx, column, stop.map_or(Goal::First, Goal::Row));
}

/// Whether the arrows should enter `column`, with nothing focused.
fn enters(ctx: &Context, column: Column) -> bool {
    if egui::Popup::is_any_open(ctx) {
        return false;
    }
    let current = ctx.data(|d| d.get_temp(current_id()).unwrap_or(Column::Tree));
    let files_empty = || {
        ctx.data(|d| {
            d.get_temp::<State>(Column::Files.state_id())
                .is_none_or(|s| s.rows.is_empty())
        })
    };
    current == column || (column == Column::Tree && files_empty())
}

impl Rows {
    pub fn begin(ctx: &Context, column: Column) -> Self {
        let state = ctx
            .data_mut(|d| d.remove_temp::<State>(column.state_id()))
            .unwrap_or_default();
        let mut rows = Self {
            column,
            state,
            toggle: None,
            settled: false,
            key_held: ctx.input(|i| KEYS.iter().any(|k| i.key_down(*k))),
            up: false,
            next_goal: None,
        };
        let before = std::mem::take(&mut rows.state.rows);
        rows.read_keys(ctx, &before);
        rows
    }

    fn read_keys(&mut self, ctx: &Context, before: &[Row]) {
        let focused = ctx.memory(|m| m.focused());
        if self.state.owed != focused {
            self.state.owed = None;
        }
        let place_of = |id: Id| before.iter().position(|r| r.id == id);
        let mut at = focused.and_then(place_of);
        if before.is_empty() || (at.is_none() && (focused.is_some() || !enters(ctx, self.column))) {
            return;
        }
        self.up = at.is_some() && ctx.input(|i| i.key_pressed(Key::Backspace));

        let presses: Vec<(Key, bool, egui::Modifiers)> = ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    Event::Key {
                        key,
                        pressed: true,
                        repeat,
                        modifiers,
                        ..
                    } if KEYS.contains(key) && !modifiers.shift && !modifiers.alt => {
                        Some((*key, *repeat, *modifiers))
                    }
                    _ => None,
                })
                .collect()
        });
        if presses.is_empty() {
            return;
        }

        let last = before.len() - 1;
        let page = self.state.page.max(1);
        let start = at;
        for (key, repeat, modifiers) in presses {
            let to = match at {
                None if matches!(key, Key::ArrowUp | Key::ArrowDown) => {
                    self.state.stop.and_then(place_of).unwrap_or(0)
                }
                None => continue,
                Some(i) => match key {
                    Key::ArrowUp => i.saturating_sub(1),
                    Key::ArrowDown => (i + 1).min(last),
                    Key::PageUp => i.saturating_sub(page),
                    Key::PageDown => (i + page).min(last),
                    Key::Home => 0,
                    Key::End => last,
                    Key::ArrowLeft | Key::ArrowRight => {
                        match self.sideways(ctx, before, i, key == Key::ArrowRight) {
                            Some(to) => to,
                            None => break,
                        }
                    }
                    _ => i,
                },
            };
            if at != Some(to) {
                at = Some(to);
                // With Ctrl held the arrows only move, so that Ctrl+Space
                // can mark files one by one.
                let marking = modifiers.ctrl || modifiers.command;
                self.state.owed = (!marking).then_some(before[to].id);
                self.settled = !repeat;
            }
        }
        if let Some(i) = at.filter(|_| at != start) {
            ctx.memory_mut(|m| m.request_focus(before[i].id));
        }
        // egui would also move the focus, to whatever widget is nearest.
        ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None));
    }

    /// Left or Right on row `i`: the row to go to, or `None` when the key
    /// did something else.
    fn sideways(&mut self, ctx: &Context, before: &[Row], i: usize, right: bool) -> Option<usize> {
        let row = before[i];
        match (self.column, right) {
            (Column::Tree, true) => match row.open {
                Some(false) => self.toggle = Some(row.id),
                Some(true) => {
                    let child = before.get(i + 1).is_some_and(|r| r.depth > row.depth);
                    return Some(if child { i + 1 } else { i });
                }
                None => cross_to(ctx, self.column.other()),
            },
            (Column::Tree, false) => {
                if row.open == Some(true) {
                    self.toggle = Some(row.id);
                } else {
                    let parent = before[..i].iter().rposition(|r| r.depth < row.depth);
                    return Some(parent.unwrap_or(i));
                }
            }
            (Column::Files, true) => return Some(i),
            (Column::Files, false) => cross_to(ctx, self.column.other()),
        }
        None
    }

    /// Whether Backspace was pressed on a row.
    pub fn go_up(&self) -> bool {
        self.up
    }

    /// Put the keyboard on a row drawn this frame.
    pub fn go_now(&mut self, goal: Goal) {
        self.state.goal = Some(goal);
    }

    /// Put the keyboard on a row of the next frame.
    pub fn go_next(&mut self, goal: Goal) {
        self.next_goal = Some(goal);
    }

    /// Call before drawing the row `id`.
    pub fn place(&mut self, ctx: &Context, id: Id) -> Placed {
        let is_goal = match self.state.goal {
            Some(Goal::First | Goal::Open) => self.state.rows.is_empty(),
            Some(Goal::Row(goal)) => goal == id,
            None => false,
        };
        // Rows that are not the Tab stop are unknown to egui's own handling
        // of a screen reader asking to focus one.
        let asked =
            ctx.input(|i| i.has_accesskit_action_request(id, egui::accesskit::Action::Focus));
        let opened = is_goal && self.state.goal == Some(Goal::Open);
        if is_goal || asked {
            self.state.goal = None;
            ctx.memory_mut(|m| m.request_focus(id));
        }
        let focused = ctx.memory(|m| m.has_focus(id));
        let arrived = opened || (self.state.owed == Some(id) && (self.settled || !self.key_held));
        if arrived {
            self.state.owed = None;
        }
        Placed {
            sense: if focused || self.state.stop == Some(id) {
                Sense::click()
            } else {
                Sense::CLICK
            },
            arrived,
            toggle: self.toggle == Some(id),
        }
    }

    /// Call after drawing the row, with its whole `rect`. `open` is whether
    /// a folder that opens in place is open.
    pub fn placed(
        &mut self,
        ui: &egui::Ui,
        rect: egui::Rect,
        resp: &egui::Response,
        depth: i32,
        open: Option<bool>,
    ) {
        let id = resp.id;
        self.state.rows.push(Row { id, depth, open });
        ui.ctx().accesskit_node_builder(id, |node| {
            node.add_action(egui::accesskit::Action::Focus);
            if let Some(open) = open {
                node.set_expanded(open);
            }
        });
        if resp.clicked() {
            resp.request_focus();
        }
        if !resp.has_focus() {
            return;
        }
        self.state.stop = Some(id);
        self.state.page = (ui.clip_rect().height() / rect.height()) as usize;
        prefer(ui.ctx(), self.column);
        if resp.gained_focus() {
            ui.scroll_to_rect(rect, None);
        }
        ui.painter().rect_stroke(
            rect.shrink(1.0),
            2.0,
            egui::Stroke::new(1.5_f32, rd::RUNE_400),
            egui::StrokeKind::Inside,
        );
    }

    pub fn end(mut self, ctx: &Context) {
        let state = &mut self.state;
        let Some(first) = state.rows.first().map(|r| r.id) else {
            // Nothing to go to. Forget it, or the keyboard would jump here
            // whenever the column next fills.
            state.goal = self.next_goal;
            ctx.data_mut(|d| d.insert_temp(self.column.state_id(), self.state));
            return;
        };
        if !state.rows.iter().any(|r| Some(r.id) == state.stop) {
            state.stop = Some(first);
        }
        let missed = state.goal.map(|_| Goal::First);
        state.goal = self.next_goal.or(missed);
        if state.goal.is_some() {
            ctx.request_repaint();
        }
        ctx.data_mut(|d| d.insert_temp(self.column.state_id(), self.state));
    }
}
