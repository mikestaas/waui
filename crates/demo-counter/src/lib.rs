//! A counter whose UI and logic live entirely in the component.
//!
//! The view is a nested `component-ui` tree (see that crate for the tree,
//! the diff, and the flat-list projection). Only the readout depends on
//! state; the handler mutates state only, and the diff reports it.
//!
//! The counter has no input and never calls `schedule` (it changes only on
//! a click).
//!
//! The shared title line omits itself when the component runs inside a
//! window (the world's `embedded`): the host's window title bar takes its
//! place.

wit_bindgen::generate!({
    world: "app",
    path: "../../wit",
});

use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::OnceLock;
// `Node` and `Mutation` are emitted by `generate!` at this scope; the
// ergonomic tree and its token mirrors come from the shared component-side
// crate, and the generated records/variants live in the package module.
use component_ui::{title_line, ui, Color, Size, Stretch, Tree};
use waui::ui::widget as wit;

static VALUE: AtomicI32 = AtomicI32::new(0);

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
/// embedded), a spacer, the counter, and a spacer (the spacers center the
/// content under the bar).
fn tree(value: i32) -> Tree {
    let title: Vec<Tree> = if embedded_cached() {
        Vec::new()
    } else {
        vec![title_line(
            6,
            host_name_cached(),
            "counter",
            "rust",
            5,
            Vec::new(),
        )]
    };
    ui! {
        column id = 1, stretch = Stretch::Both, gap = 8, {
            title,
            Tree::row(Vec::new()).stretch(Stretch::Cross),
            button label = "+", id = 2, color = Color::Positive, size = Size::Medium,
            readout(value),
            button label = "-", id = 4, color = Color::Negative, size = Size::Medium,
            Tree::row(Vec::new()).stretch(Stretch::Cross),
        }
    }
}

// Project the ergonomic tree onto this crate's generated types.
component_ui::to_node!(wit);

struct Counter;

impl Guest for Counter {
    fn view() -> Vec<Node> {
        let value = VALUE.load(Ordering::Relaxed);
        let t = tree(value);
        component_ui::note_view(&t);
        component_ui::lower(&t, to_node)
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

    fn on_click(id: u32) {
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

export!(Counter);
