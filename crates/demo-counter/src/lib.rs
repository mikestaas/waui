//! A counter whose UI and logic live entirely in the component.
//!
//! The view is a nested `component-ui` tree (see that crate for the tree,
//! the diff, and the flat-list projection). Only the readout and the
//! switcher dialog depend on state; the handler mutates state only, and the
//! diff reports it.
//!
//! The counter has no input and never calls `schedule` (it changes only on
//! a click).
//!
//! The shared title line omits itself when the component runs inside a
//! window (the world's `embedded`): the host's window title bar takes its
//! place. The title line's switcher (page-host only) opens a dialog to
//! navigate the host to a different host, demo, or producer.

wit_bindgen::generate!({
    world: "app",
    path: "../../wit",
});

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::{Once, OnceLock};
// `Node` and `Mutation` are emitted by `generate!` at this scope; the
// ergonomic tree and its token mirrors come from the shared component-side
// crate, and the generated records/variants live in the package module.
use component_ui::{
    dialog, title_line, trigger, ui, Color, Size, Stretch, Tree, DEMOS, HOSTS, PRODUCERS,
};
use waui::ui::widget as wit;

static VALUE: AtomicI32 = AtomicI32::new(0);

/// This build's producer: the title line's `host: ... ({producer})` and the
/// switcher's producer selection.
const PRODUCER: &str = "rust";

/// The switcher dialog's open state.
static SWITCHER_OPEN: AtomicBool = AtomicBool::new(false);
/// The switcher's host, producer, and demo selections (0-based). The host and
/// producer are initialized once to the current host and producer; the demo
/// starts on the current demo (counter, the first of the four).
static SWITCHER_HOST: AtomicU32 = AtomicU32::new(0);
static SWITCHER_PRODUCER: AtomicU32 = AtomicU32::new(0);
static SWITCHER_DEMO: AtomicU32 = AtomicU32::new(0);
static SWITCHER_INIT: Once = Once::new();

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

/// The readout is the only node that depends on `VALUE`; its color is
/// state (negative below zero).
fn readout(value: i32) -> Tree {
    ui! {
        text content = value.to_string(), id = 3,
            color = if value < 0 { Color::Negative } else { Color::Neutral },
            size = Size::Large,
    }
}

/// The counter's whole UI, nested: the shared title line (omitted when
/// embedded), a spacer, the counter, a spacer, and the switcher dialog (id 30,
/// present only while open — the spacers center the content under the bar).
fn tree(value: i32) -> Tree {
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
            6,
            host_name_cached(),
            "counter",
            PRODUCER,
            5,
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
            button label = "+", id = 2, color = Color::Positive, size = Size::Medium,
            readout(value),
            button label = "-", id = 4, color = Color::Negative, size = Size::Medium,
            Tree::row(Vec::new()).stretch(Stretch::Cross),
            switcher,
        }
    }
}

// Project the ergonomic tree onto this crate's generated types.
component_ui::to_node!(wit);

struct Counter;

impl Guest for Counter {
    fn view() -> (Vec<Node>, Option<u32>) {
        let value = VALUE.load(Ordering::Relaxed);
        let t = tree(value);
        component_ui::note_view(&t);
        // The component directs focus to the + button (id 2) on load; the
        // host applies it once, then owns user-driven focus.
        (component_ui::lower(&t, to_node), Some(2))
    }

    fn changes() -> Vec<Mutation> {
        // Reports the changed readout (the whole tree on first contact).
        component_ui::diff(&tree(VALUE.load(Ordering::Relaxed)), |c| match c {
            component_ui::DiffNode::Changed(node, parent, index) => {
                Mutation::Changed(wit::Changed {
                    node: to_node(node, parent),
                    index,
                })
            }
            component_ui::DiffNode::Removed(id) => Mutation::Removed(id),
        })
    }

    // A single click: the switcher trigger (8) opens its dialog, the dialog
    // (its backdrop, or the host's close mark) closes itself, the apply
    // button (34) navigates to the three current selections; the + and -
    // buttons move the value.
    fn on_click(id: u32) {
        match id {
            8 => {
                SWITCHER_OPEN.store(true, Ordering::SeqCst);
                return;
            }
            30 => {
                SWITCHER_OPEN.store(false, Ordering::SeqCst);
                return;
            }
            34 => {
                let (h, p, d) = switcher_selections();
                navigate(HOSTS[h as usize], DEMOS[d as usize], PRODUCERS[p as usize]);
                return;
            }
            _ => {}
        }
        let delta = match id {
            2 => 1,
            4 => -1,
            _ => 0,
        };
        // State only: the next build re-derives the readout, the diff reports it.
        if delta != 0 {
            VALUE.fetch_add(delta, Ordering::Relaxed);
        }
    }

    // No input, so the buffer is ignored; the `String`'s drop frees it.
    fn on_text(_id: u32, _text: String) {}

    // No input, so a submit is ignored.
    fn on_input_submit(_id: u32) {}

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

export!(Counter);
