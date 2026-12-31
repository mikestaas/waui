//! A minimal terminal host for waui components: renders `view()` as an
//! ASCII tree and forwards events read from standard input: a numeric
//! line clicks the widget with that id, any other non-empty line is the
//! whole buffer of the first text input in pre-order (`on-text`) plus a
//! submit of it, and an empty line is a submit without a buffer.
//!
//! Ignores the diff channel — it re-queries `view()` after every event,
//! which stays correct because `view()` is always the full tree — and
//! ignores `style` (plain ASCII has no palette), `align` (an indented list
//! has no cross axis to place on), the input's `width` (a line has no box
//! to size), and the container's chrome and geometry tokens (a line has no
//! box to place or style). Images have no pixels in a terminal: they render
//! as their `src`, prefixed with `@`. A picker renders its selected option;
//! a dialog marks its box and indents its children. Treats `schedule` as
//! advisory too: it
//! has no timer, so a time-based readout advances only when a click
//! re-queries `view()`. Runs no entries: the registry is empty and
//! `open-entry` fails, so a registry-driven component renders an empty grid.
//! Reports no viewport: `viewport` returns `(0, 0)`, the unknown size.

use std::io::{self, BufRead, Write};
use std::time::{SystemTime, UNIX_EPOCH};
use wasmtime::component::*;
use wasmtime::{Engine, Store};

// The world's bindings and the node-list→tree rebuild live in the shared
// host core; this crate is only its renderer.
use host_shared::{build_tree, waui, App, AppImports, Entry, Error, Tree, ViewportSize};

/// The host's implementation of the world's imports.
struct Host;

impl AppImports for Host {
    fn now(&mut self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
    fn host_name(&mut self) -> String {
        "cli".to_string()
    }
    // This host runs no entries (see the header): it is always top-level.
    fn embedded(&mut self) -> bool {
        false
    }
    // This host is a terminal, never a page: no switcher, no reload.
    fn has_page(&mut self) -> bool {
        false
    }
    // This host has no timer: the request is ignored (see the header).
    fn schedule(&mut self, _period: u64) {}
    // This host runs no entries (see the header).
    fn list_entries(&mut self) -> Vec<Entry> {
        Vec::new()
    }
    fn open_entry(
        &mut self,
        _name: String,
        _x: u32,
        _y: u32,
        _w: u32,
        _h: u32,
    ) -> Result<u32, Error> {
        Err(Error::NotFound)
    }
    // This host runs no entries (see the header), so there is nothing to close.
    fn close_entry(&mut self, _handle: u32) {}
    // This host has no viewport: the unknown size (see the WIT note).
    fn viewport(&mut self) -> ViewportSize {
        ViewportSize { w: 0, h: 0 }
    }
    fn navigate(&mut self, _host: String, _demo: String, _producer: String) {}
}

// The `widget` interface is pulled into the world (via `use widget.{...}`),
// so the generated bindings require this empty marker impl.
impl waui::ui::widget::Host for Host {}

fn main() {
    let path = match std::env::args().nth(1) {
        Some(p) => p,
        None => {
            eprintln!("usage: host-cli <component.wasm>");
            std::process::exit(2);
        }
    };

    let engine = Engine::default();
    let component = Component::from_file(&engine, &path).expect("failed to load component");

    let mut linker = Linker::new(&engine);
    App::add_to_linker::<_, HasSelf<_>>(&mut linker, |host| host)
        .expect("failed to link world imports");

    let mut store = Store::new(&engine, Host);
    let app =
        App::instantiate(&mut store, &component, &linker).expect("failed to instantiate component");

    println!("waui (terminal host) rendering: {path}");
    println!("type the id of a widget to click it, text to fill and submit the first input, or q to quit");

    let stdin = io::stdin();
    loop {
        // No keyboard ring: the component's focus directive is consumed and
        // ignored.
        let (nodes, _focus) = app.call_view(&mut store).expect("view() failed");
        let tree = build_tree(&nodes);
        let mut out = String::new();
        render(&tree, 0, &mut out);
        print!("\n{out}");
        print!("> ");
        io::stdout().flush().expect("failed to flush stdout");

        let mut line = String::new();
        if stdin.lock().read_line(&mut line).unwrap_or(0) == 0 {
            break;
        }
        let line = line.trim();
        if line == "q" {
            break;
        }
        if let Ok(id) = line.parse::<u32>() {
            app.call_on_click(&mut store, id)
                .expect("on-click() failed");
        } else if !line.is_empty() {
            // A non-numeric line is the whole buffer of the first text
            // input (in pre-order), as `on-text` takes it, then a submit
            // of it.
            if let Some(id) = first_input(&tree) {
                app.call_on_text(&mut store, id, line)
                    .expect("on-text() failed");
                app.call_on_input_submit(&mut store, id)
                    .expect("on-input-submit() failed");
            }
        } else {
            // A bare enter: a submit without a buffer — the field holds
            // whatever the component last saw.
            if let Some(id) = first_input(&tree) {
                app.call_on_input_submit(&mut store, id)
                    .expect("on-input-submit() failed");
            }
        }
    }
}

/// The first text input with an id, in depth-first pre-order — the
/// target of a typed (non-numeric) line.
fn first_input(node: &Tree) -> Option<u32> {
    match node {
        Tree::Input(id, _, _, _) => *id,
        Tree::Row(_, _, _, children)
        | Tree::Column(_, _, _, children)
        | Tree::Grid(_, _, _, children)
        | Tree::Dialog(_, _, _, children) => children.iter().find_map(first_input),
        _ => None,
    }
}

/// Render the tree as indented ASCII, ignoring the nodes' `style` (plain
/// ASCII has no palette).
fn render(node: &Tree, depth: usize, out: &mut String) {
    let indent = "  ".repeat(depth);
    match node {
        Tree::Text(content, _) => {
            out.push_str(&format!("{indent}\"{content}\"\n"));
        }
        Tree::Button(id, label, _, subtle) => {
            // A button with no id is display-only; no id prefix. A subtle
            // button is frameless: no brackets.
            let id = id.map_or_else(String::new, |i| format!("{i}: "));
            if *subtle {
                out.push_str(&format!("{indent}{id}{label}\n"));
            } else {
                out.push_str(&format!("{indent}[{id}{label}]\n"));
            }
        }
        Tree::Input(id, content, _, _) => {
            // The quotes mark an editable field (a button's label has none);
            // a field with no id is display-only, like an id-less button.
            let id = id.map_or_else(String::new, |i| format!("{i}: "));
            out.push_str(&format!("{indent}[{id}\"{content}\"]\n"));
        }
        // Plain ASCII cannot draw pixels; the `@` marks the image's `src`.
        Tree::Image(id, src, _, _) => {
            let id = id.map_or_else(String::new, |i| format!("{i}: "));
            out.push_str(&format!("{indent}@{id}{src}\n"));
        }
        // A link is its label and the URL the host opens; the `→` marks the
        // target.
        Tree::Link(id, label, href, _) => {
            let id = id.map_or_else(String::new, |i| format!("{i}: "));
            out.push_str(&format!("{indent}[{id}{label} → {href}]\n"));
        }
        // A picker is a dropdown; plain ASCII shows the selected option, like
        // a button shows its label. An out-of-range index shows empty.
        Tree::Picker(id, options, selected, _) => {
            let id = id.map_or_else(String::new, |i| format!("{i}: "));
            let selected = options
                .get(*selected as usize)
                .map(|s| s.as_str())
                .unwrap_or("");
            out.push_str(&format!("{indent}[{id}{selected}]\n"));
        }
        // A dialog is a child-bearing box; plain ASCII marks it and indents
        // its children, like a container.
        Tree::Dialog(_, _, _, children) => {
            out.push_str(&format!("{indent}dialog:\n"));
            for child in children {
                render(child, depth + 1, out);
            }
        }
        Tree::Row(_, _, _, children) => {
            out.push_str(&format!("{indent}row:\n"));
            for child in children {
                render(child, depth + 1, out);
            }
        }
        Tree::Column(_, _, _, children) => {
            out.push_str(&format!("{indent}column:\n"));
            for child in children {
                render(child, depth + 1, out);
            }
        }
        Tree::Grid(_, _, _, children) => {
            out.push_str(&format!("{indent}grid:\n"));
            for child in children {
                render(child, depth + 1, out);
            }
        }
    }
}
