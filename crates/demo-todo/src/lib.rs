//! A todo list — the structural demo: the contract's diff expresses add,
//! remove, and re-parent (see `wit/`), and this drives them through a real
//! component.
//!
//! The footer's "add" button uses the text input: it adds a todo with the
//! input's text and clears the field, or — when the field is empty — cycles
//! a preset list of labels. The input's text is component state, stored on
//! each edit (`on-text`).
//!
//! The layout: a centered column with the "todos" header, a left-align
//! wrapper holding the active and done columns, and a footer (the count, the
//! input, the add button, the clear button). The wrapper and the lists are
//! left-align, so every row shares a left edge while the wrapper, the header,
//! and the footer stay centered. Each todo row is a row with a checkbox, a
//! label, and a delete button.
//!
//! **The ids.** A todo created i-th gets its row 100+4i while active and
//! 500+4i while done; its checkbox, label, and delete keep 101+4i, 102+4i,
//! and 103+4i in both columns. The row's id changes with the column, because
//! a container move is a subtree removal + re-add (see `wit/`); the
//! children's ids do not, so a move re-parents them. The static structure is
//! 1 (the outer column), 2 (the header), 3 (the left-align wrapper), 4 and 5
//! (the lists), and 6 (the footer); the footer's count, input, add, and clear
//! are 7, 8, 9, and 10. The shared title line (a bar row) is 12, its repo link
//! 11.
//!
//! **The order.** Both columns are newest-first (a new or moved node lands at
//! its index among the parent's children, per `wit/`), so `view()` and the
//! retained list agree.
//!
//! It never calls `schedule` (it changes only on a click or a text edit).
//!
//! The shared title line omits itself when the component runs inside a
//! window (the world's `embedded`): the host's window title bar takes its
//! place.

wit_bindgen::generate!({
    world: "app",
    path: "../../wit",
});

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
// `Node` and `Mutation` are emitted by `generate!` at this scope; the
// ergonomic tree and its token mirrors come from the shared component-side
// crate, and the generated records/variants live in the package module.
use component_ui::{title_line, ui, Align, Color, Size, Stretch, Tree};
use waui::ui::widget as wit;

/// The host's name (the world's `host-name`), fetched once: it is constant
/// for the session, so the title line re-derives it from the cache.
fn host_name_cached() -> &'static str {
    static NAME: OnceLock<String> = OnceLock::new();
    NAME.get_or_init(host_name).as_str()
}

/// Whether this component runs inside a window the host opened (the world's
/// `embedded`), fetched once: it is constant for the session.
fn embedded_cached() -> bool {
    static EMBEDDED: OnceLock<bool> = OnceLock::new();
    *EMBEDDED.get_or_init(embedded)
}

/// One todo. `idx` is its creation index, the source of its node ids (never
/// reused); `label` is the typed text or a preset; `done` picks its column
/// and its row's style.
#[derive(Clone)]
struct Todo {
    idx: u32,
    label: String,
    done: bool,
}

/// The labels the "add" button cycles when the input is empty.
const PRESETS: &[&str] = &[
    "buy milk",
    "walk the dog",
    "water plants",
    "write code",
    "ship the demo",
    "take a break",
];

/// The two lists, newest first (see the module docs, *The order*).
static ACTIVE: Mutex<Vec<Todo>> = Mutex::new(Vec::new());
static DONE: Mutex<Vec<Todo>> = Mutex::new(Vec::new());
static INITED: AtomicBool = AtomicBool::new(false);
/// The next creation index; the seeded todos take the first three.
static NEXT: AtomicU32 = AtomicU32::new(3);
/// The next preset label for the add button; the seed consumed the first
/// three.
static PRESET: AtomicUsize = AtomicUsize::new(3);
/// The input's text: the component's copy of the buffer the host reports
/// through `on-text`.
static INPUT: Mutex<String> = Mutex::new(String::new());

/// Seed the lists once: the first three presets, the last one done, added in
/// index order (so the newest, 1, sits at the front of the active list).
fn seed(active: &mut Vec<Todo>, done: &mut Vec<Todo>) {
    if INITED.load(Ordering::Relaxed) {
        return;
    }
    active.push(Todo {
        idx: 1,
        label: PRESETS[1].to_string(),
        done: false,
    });
    active.push(Todo {
        idx: 0,
        label: PRESETS[0].to_string(),
        done: false,
    });
    done.push(Todo {
        idx: 2,
        label: PRESETS[2].to_string(),
        done: true,
    });
    INITED.store(true, Ordering::Relaxed);
}

/// Copies of the lists and the input's text, seeding on first use.
fn snapshot() -> (Vec<Todo>, Vec<Todo>, String) {
    let mut active = ACTIVE.lock().unwrap();
    let mut done = DONE.lock().unwrap();
    seed(&mut active, &mut done);
    let input = INPUT.lock().unwrap().clone();
    (active.clone(), done.clone(), input)
}

/// One todo's row: the checkbox, the label, and the delete button. The row's
/// id changes with the column (100+4i / 500+4i); the children's do not.
fn row(t: &Todo) -> Tree {
    let base = t.idx * 4;
    ui! {
        row id = base + if t.done { 500 } else { 100 }, gap = 8, {
            button label = if t.done { "✓" } else { "○" },
                   id = 101 + base,
                   color = if t.done { Color::Positive } else { Color::Neutral },
                   size = Size::Medium,
            text content = t.label.clone(),
                 id = 102 + base,
                 color = if t.done { Color::Warning } else { Color::Neutral },
                 size = Size::Medium,
            button label = "✕", id = 103 + base, color = Color::Negative, size = Size::Medium,
        }
    }
}

/// The add action (the add button and the input's enter): the input's text
/// if the user typed any, else the next preset; inserted newest first.
fn add_entry() {
    let mut active = ACTIVE.lock().unwrap();
    let mut done = DONE.lock().unwrap();
    seed(&mut active, &mut done);
    let idx = NEXT.fetch_add(1, Ordering::Relaxed);
    let label = {
        let mut input = INPUT.lock().unwrap();
        if input.is_empty() {
            let p = PRESET.fetch_add(1, Ordering::Relaxed);
            PRESETS[p % PRESETS.len()].to_string()
        } else {
            std::mem::take(&mut *input)
        }
    };
    active.insert(
        0,
        Todo {
            idx,
            label,
            done: false,
        },
    );
}

/// The footer: the count, the input, the add button, and the clear button.
fn footer(left: usize, input: &str) -> Tree {
    ui! {
        row id = 6, gap = 8, {
            text content = format!("{left} left"), id = 7, size = Size::Small,
            input content = input, id = 8, size = Size::Medium, width = 12,
            button label = "add", id = 9, color = Color::Positive, size = Size::Medium,
            button label = "clear done", id = 10, color = Color::Negative, size = Size::Medium,
        }
    }
}

/// The todo list's whole UI, nested. The two lists sit in a left-align
/// wrapper column, so their rows share a left edge while the wrapper (and
/// the header and footer) stay centered by the outer column. The columns'
/// rows are spliced into the columns' children (a list child, not one child
/// per row).
fn tree(active: &[Todo], done: &[Todo], input: &str) -> Tree {
    let title: Vec<Tree> = if embedded_cached() {
        Vec::new()
    } else {
        vec![title_line(
            12,
            host_name_cached(),
            "todo",
            "rust",
            11,
            Vec::new(),
        )]
    };
    ui! {
        column id = 1, stretch = Stretch::Both, gap = 8, {
            title,
            Tree::row(Vec::new()).stretch(Stretch::Cross),
            text content = "todos", id = 2, color = Color::Accent, size = Size::Large,
            column id = 3, align = Align::Start, gap = 8, {
                column id = 4, align = Align::Start, gap = 8, { active.iter().map(row) }
                column id = 5, align = Align::Start, gap = 8, { done.iter().map(row) }
            }
            footer(active.len(), input),
            Tree::row(Vec::new()).stretch(Stretch::Cross),
        }
    }
}

// Project the ergonomic tree onto this crate's generated types.
component_ui::to_node!(wit);

struct TodoList;

impl Guest for TodoList {
    fn view() -> Vec<Node> {
        let (active, done, input) = snapshot();
        let t = tree(&active, &done, &input);
        component_ui::note_view(&t);
        component_ui::lower(&t, to_node)
    }

    fn changes() -> Vec<Mutation> {
        // The diff (the structural cases: add, remove, re-parent).
        let (active, done, input) = snapshot();
        component_ui::diff(&tree(&active, &done, &input), |c| match c {
            component_ui::DiffNode::Changed(node, parent, index) => {
                Mutation::Changed(wit::Changed {
                    node: to_node(node, parent),
                    index,
                })
            }
            component_ui::DiffNode::Removed(id) => Mutation::Removed(id),
        })
    }

    fn on_click(id: u32) {
        // The add button: the shared add action (also the input's enter). It
        // takes the locks itself, so it runs before they are held here.
        if id == 9 {
            add_entry();
            return;
        }
        let mut active = ACTIVE.lock().unwrap();
        let mut done = DONE.lock().unwrap();
        seed(&mut active, &mut done);
        match id {
            // The clear button: the done column empties.
            10 => done.clear(),
            // A row's checkbox (101+4i) or delete (103+4i).
            _ => {
                let (idx, remove) = match id % 4 {
                    1 => ((id - 101) / 4, false),
                    3 => ((id - 103) / 4, true),
                    _ => return,
                };
                // The todo in whichever list holds it; `None` if it is gone
                // (a stale click) or deleted.
                let moved = if let Some(pos) = active.iter().position(|t| t.idx == idx) {
                    let mut t = active.remove(pos);
                    if remove {
                        None
                    } else {
                        t.done = true;
                        Some(t)
                    }
                } else if let Some(pos) = done.iter().position(|t| t.idx == idx) {
                    let mut t = done.remove(pos);
                    if remove {
                        None
                    } else {
                        t.done = false;
                        Some(t)
                    }
                } else {
                    None
                };
                if let Some(t) = moved {
                    // Newest first in the column it joins.
                    if t.done {
                        done.insert(0, t);
                    } else {
                        active.insert(0, t);
                    }
                }
            }
        }
    }

    // The input (8): the component stores the buffer; the input node's
    // content re-derives from it. The `String`'s drop frees the buffer.
    fn on_text(id: u32, text: String) {
        if id == 8 {
            *INPUT.lock().unwrap() = text;
        }
    }

    // The input (8) was submitted (the user pressed enter in it): the same
    // add the button runs.
    fn on_input_submit(id: u32) {
        if id == 8 {
            add_entry();
        }
    }

    // No picker, so a selection is ignored.
    fn on_select(_id: u32, _index: u32) {}

    fn on_tick() {}

    // The windowing events (see the `app` world): this demo opens no
    // windows, so both are ignored.
    fn on_double_click(_id: u32) {}

    fn on_window_close(_window: u32) {}

    // The pointer and key channels (see the `app` world): this demo has no
    // pointer-driven UI and no keys, so all four are ignored.
    fn on_pointer_down(_id: u32, _x: u32, _y: u32) {}

    fn on_pointer_move(_x: u32, _y: u32) {}

    fn on_pointer_up(_x: u32, _y: u32) {}

    fn on_key(_key: String) {}
}

export!(TodoList);
