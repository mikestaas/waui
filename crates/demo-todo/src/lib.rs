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
//! wrapper holding the active and done grids (two columns each), and a
//! footer (the count, the input, the add button, the clear button). The
//! wrapper and the lists are left-align; the wrapper, the header, and the
//! footer stay centered. Each todo row is a row with a checkbox, a label,
//! and a delete button.
//!
//! **The ids.** A todo created i-th gets its row 100+4i while active and
//! 500+4i while done; its checkbox, label, and delete keep 101+4i, 102+4i,
//! and 103+4i in both lists. The row's id changes with the list, because
//! a container move is a subtree removal + re-add (see `wit/`); the
//! children's ids do not, so a move re-parents them. The static structure is
//! 1 (the outer column), 2 (the header), 3 (the left-align wrapper), 4 and 5
//! (the lists), and 6 (the footer); the footer's count, input, add, and clear
//! are 7, 13, 9, and 10 (13, not 8: the switcher's trigger takes 8). The
//! shared title line (a bar row) is 12, its repo link 11.
//!
//! **The order.** Both lists are newest-first (a new or moved node lands at
//! its index among the parent's children, per `wit/`), so `view()` and the
//! retained list agree.
//!
//! It never calls `schedule` (it changes only on a click or a text edit).
//!
//! The shared title line omits itself when the component runs inside a
//! window (the world's `embedded`): the host's window title bar takes its
//! place. The title line's switcher (page-host only) opens a dialog to
//! navigate the host to a different host, demo, or producer.

wit_bindgen::generate!({
    world: "app",
    path: "../../wit",
});

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Mutex, Once, OnceLock};
// `Node` and `Mutation` are emitted by `generate!` at this scope; the
// ergonomic tree and its token mirrors come from the shared component-side
// crate, and the generated records/variants live in the package module.
use component_ui::{
    dialog, title_line, trigger, ui, Align, Color, Size, Stretch, Tree, DEMOS, HOSTS, PRODUCERS,
};
use waui::ui::widget as wit;

/// This build's producer: the title line's `host: ... ({producer})` and the
/// switcher's producer selection.
const PRODUCER: &str = "rust";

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

/// Whether this component runs in a page the host can navigate (the world's
/// `has-page`), fetched once: it is constant for the session.
fn has_page_cached() -> bool {
    static HAS_PAGE: OnceLock<bool> = OnceLock::new();
    *HAS_PAGE.get_or_init(has_page)
}

/// The switcher's three current selections (host, producer, demo), as 0-based
/// indices. The host and producer are initialized once to the current host and
/// producer; the demo is `SWITCHER_DEMO`.
fn switcher_selections() -> (u32, u32, u32) {
    SWITCHER_INIT.call_once(|| {
        let h = host_name_cached();
        let host = if h == "web" {
            0
        } else if h == "tui" {
            1
        } else if h == "iced" {
            2
        } else {
            0
        };
        SWITCHER_HOST.store(host, Ordering::SeqCst);
        let producer = match PRODUCER {
            "rust" => 0,
            "as" => 1,
            _ => 2,
        };
        SWITCHER_PRODUCER.store(producer, Ordering::SeqCst);
    });
    (
        SWITCHER_HOST.load(Ordering::SeqCst),
        SWITCHER_PRODUCER.load(Ordering::SeqCst),
        SWITCHER_DEMO.load(Ordering::SeqCst),
    )
}

/// One todo. `idx` is its creation index, the source of its node ids (never
/// reused); `label` is the typed text or a preset; `done` picks its list and
/// its row's style.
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

/// The switcher dialog's open state.
static SWITCHER_OPEN: AtomicBool = AtomicBool::new(false);
/// The switcher's host, producer, and demo selections (0-based). The host and
/// producer are initialized once to the current host and producer; the demo
/// starts on the current demo (todo, the third of the four).
static SWITCHER_HOST: AtomicU32 = AtomicU32::new(0);
static SWITCHER_PRODUCER: AtomicU32 = AtomicU32::new(0);
static SWITCHER_DEMO: AtomicU32 = AtomicU32::new(2);
static SWITCHER_INIT: Once = Once::new();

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
/// id changes with the list (100+4i / 500+4i); the children's do not.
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
            input content = input, id = 13, size = Size::Medium, width = 12,
            button label = "add", id = 9, color = Color::Positive, size = Size::Medium,
            button label = "clear done", id = 10, color = Color::Negative, size = Size::Medium,
        }
    }
}

/// The todo list's whole UI, nested. The two lists (two-column grids,
/// start-align) sit in a left-align wrapper column, while the wrapper, the
/// header, and the footer stay centered by the outer column. The `ui!` grid
/// tag takes no `columns` attribute, so the lists are builder expressions.
fn tree(active: &[Todo], done: &[Todo], input: &str) -> Tree {
    let title: Vec<Tree> = if embedded_cached() {
        Vec::new()
    } else {
        let mut extra: Vec<Tree> = Vec::new();
        // The switcher trigger (id 8). Only on a host with a page (web, or
        // iced/tui in the browser); a native host has no page to navigate to.
        if has_page_cached() {
            extra.push(trigger());
        }
        // A stretch spacer: the link's trailing edge spans the bar's full width.
        extra.push(Tree::row(Vec::new()).stretch(Stretch::Main));
        vec![title_line(
            12,
            host_name_cached(),
            "todo",
            PRODUCER,
            11,
            extra,
        )]
    };
    let switcher: Vec<Tree> = if SWITCHER_OPEN.load(Ordering::SeqCst) {
        let (h, p, d) = switcher_selections();
        vec![dialog(h, p, d)]
    } else {
        Vec::new()
    };
    ui! {
        column id = 1, stretch = Stretch::Both, gap = 8, {
            title,
            Tree::row(Vec::new()).stretch(Stretch::Cross),
            text content = "todos", id = 2, color = Color::Accent, size = Size::Large,
            column id = 3, align = Align::Start, gap = 8, {
                Tree::grid(active.iter().map(row).collect()).id(4).align(Align::Start).gap(8).columns(2),
                Tree::grid(done.iter().map(row).collect()).id(5).align(Align::Start).gap(8).columns(2),
            }
            footer(active.len(), input),
            Tree::row(Vec::new()).stretch(Stretch::Cross),
            switcher,
        }
    }
}

// Project the ergonomic tree onto this crate's generated types.
component_ui::to_node!(wit);

struct TodoList;

impl Guest for TodoList {
    fn view() -> (Vec<Node>, Option<u32>) {
        let (active, done, input) = snapshot();
        let t = tree(&active, &done, &input);
        component_ui::note_view(&t);
        // The todo directs no focus (the host seeds its own ring).
        (component_ui::lower(&t, to_node), None)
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
        // The switcher: the trigger (8) opens its dialog, the dialog (its
        // backdrop, or the host's close mark) closes itself, the apply button
        // (34) navigates to the three current selections, and the pickers
        // (31-33) report their choice through `on-select` (a no-op here —
        // without the arms, 31 and 33 would hit the row-children logic below
        // and underflow).
        match id {
            8 => {
                SWITCHER_OPEN.store(true, Ordering::SeqCst);
                return;
            }
            30 => {
                SWITCHER_OPEN.store(false, Ordering::SeqCst);
                return;
            }
            31 | 32 | 33 => return,
            34 => {
                let (h, p, d) = switcher_selections();
                navigate(HOSTS[h as usize], DEMOS[d as usize], PRODUCERS[p as usize]);
                return;
            }
            _ => {}
        }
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
            // The clear button: the done list empties.
            10 => done.clear(),
            // The input (13) is not a row child: a no-op.
            13 => {}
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
                    // Newest first in the list it joins.
                    if t.done {
                        done.insert(0, t);
                    } else {
                        active.insert(0, t);
                    }
                }
            }
        }
    }

    // The input (13): the component stores the buffer; the input node's
    // content re-derives from it. The `String`'s drop frees the buffer.
    fn on_text(id: u32, text: String) {
        if id == 13 {
            *INPUT.lock().unwrap() = text;
        }
    }

    // The input (13) was submitted (the user pressed enter in it): the same
    // add the button runs.
    fn on_input_submit(id: u32) {
        if id == 13 {
            add_entry();
        }
    }

    // The switcher's pickers (host 31, producer 32, demo 33): update the
    // tracked selection; the apply button (34) navigates.
    fn on_select(id: u32, index: u32) {
        match id {
            31 => SWITCHER_HOST.store(index, Ordering::SeqCst),
            32 => SWITCHER_PRODUCER.store(index, Ordering::SeqCst),
            33 => SWITCHER_DEMO.store(index, Ordering::SeqCst),
            _ => return,
        }
    }

    fn on_tick() {}

    // A double-click on the switcher trigger (8) opens its dialog, as a
    // single click does (the web host synthesizes a double-click for enter
    // and space on the trigger).
    fn on_double_click(id: u32) {
        if id == 8 {
            SWITCHER_OPEN.store(true, Ordering::SeqCst);
        }
    }

    // The demo opens no windows, so a window close is ignored.
    fn on_window_close(_window: u32) {}

    // The pointer channels (see the `app` world): this demo has no
    // pointer-driven UI, so all three are ignored.
    fn on_pointer_down(_id: u32, _x: u32, _y: u32) {}

    fn on_pointer_move(_x: u32, _y: u32) {}

    fn on_pointer_up(_x: u32, _y: u32) {}

    // Escape closes the switcher dialog.
    fn on_key(key: String) {
        if key == "Escape" {
            SWITCHER_OPEN.store(false, Ordering::SeqCst);
        }
    }
}

export!(TodoList);
