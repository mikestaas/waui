//! Headless contract test: drive the counter, the stopwatch, and the todo
//! through the same wasmtime host code the real hosts use, and assert on the
//! flat node list `view()` returns, its style, the diff channel (the todo's
//! is structural: add, remove, re-parent), the text event (the todo's
//! input), and the refresh request (`schedule`: a 16ms period while the
//! stopwatch runs, 0 while it pauses; the counter and the todo never call
//! it).
//!
//! Each scenario runs against all three producer languages: the Rust
//! component (cargo + wit-bindgen), its AssemblyScript one (asc + the
//! hand-rolled ABI), and its hand-rolled WAT one (WASM GC + the canonical
//! ABI, lifted the same way). The assertions are shared.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};
use wasmtime::component::*;
use wasmtime::{Engine, Store};
use waui_test::{
    as_toolchain_available, build_component, build_component_as, build_component_wat,
    component_path, component_path_as, component_path_wat, wat_toolchain_available, AS_BUILD_LOCK,
    RUST_BUILD_LOCK, WAT_BUILD_LOCK,
};

wasmtime::component::bindgen!({
    world: "app",
    path: "../../wit",
});

/// Records the component's refresh requests (the world's `schedule`
/// import), for the assertions below.
#[derive(Default)]
struct Host {
    last_period: u64,
    calls: u64,
}

impl AppImports for Host {
    fn now(&mut self) -> u64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0)
    }
    fn host_name(&mut self) -> String {
        "test".to_string()
    }
    // This host runs no entries (see the header): it is always top-level.
    fn embedded(&mut self) -> bool {
        false
    }
    // A native test harness, never a page.
    fn has_page(&mut self) -> bool {
        false
    }
    fn schedule(&mut self, period: u64) {
        self.last_period = period;
        self.calls += 1;
    }
    // This host runs no entries: the registry is empty and opens fail.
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

// The `widget` interface is pulled into the world, so the generated
// bindings require this empty marker impl.
impl waui::ui::widget::Host for Host {}

/// Link and instantiate a component against our world, returning the live
/// binding. The engine and store stay in the caller (the store borrows the
/// engine, so only the owned `App` can be returned).
fn instantiate(engine: &Engine, store: &mut Store<Host>, path: &Path) -> App {
    let component = Component::from_file(engine, path).expect("failed to load component");

    let mut linker = Linker::new(engine);
    App::add_to_linker::<_, HasSelf<_>>(&mut linker, |host| host)
        .expect("failed to link world imports");

    App::instantiate(store, &component, &linker).expect("failed to instantiate component")
}

fn node_id(node: &waui::ui::widget::Node) -> Option<u32> {
    match node {
        waui::ui::widget::Node::Text(t) => t.id,
        waui::ui::widget::Node::Button(b) => b.id,
        waui::ui::widget::Node::Input(i) => i.id,
        waui::ui::widget::Node::Image(i) => i.id,
        waui::ui::widget::Node::Link(l) => l.id,
        waui::ui::widget::Node::Container(c) => c.id,
        waui::ui::widget::Node::Picker(p) => p.id,
        waui::ui::widget::Node::Dialog(d) => d.id,
    }
}

/// Find a node by id and return the content of a text node (if that's what
/// it is).
fn text_with_id(nodes: &[waui::ui::widget::Node], id: u32) -> Option<&str> {
    nodes
        .iter()
        .find(|n| node_id(n) == Some(id))
        .and_then(|n| match n {
            waui::ui::widget::Node::Text(t) => Some(t.content.as_str()),
            _ => None,
        })
}

/// Find a node by id and return the content of an input node (if that's what
/// it is).
fn input_with_id(nodes: &[waui::ui::widget::Node], id: u32) -> Option<&str> {
    nodes
        .iter()
        .find(|n| node_id(n) == Some(id))
        .and_then(|n| match n {
            waui::ui::widget::Node::Input(i) => Some(i.content.as_str()),
            _ => None,
        })
}

/// Find a node by id and return the width of an input node (if that's what
/// it is).
fn input_width(nodes: &[waui::ui::widget::Node], id: u32) -> Option<u32> {
    nodes
        .iter()
        .find(|n| node_id(n) == Some(id))
        .and_then(|n| match n {
            waui::ui::widget::Node::Input(i) => Some(i.width),
            _ => None,
        })
}

/// Find a node by id and return its semantic style (text, button, and input
/// nodes carry one; containers do not).
fn style_of(nodes: &[waui::ui::widget::Node], id: u32) -> Option<&waui::ui::widget::Style> {
    nodes
        .iter()
        .find(|n| node_id(n) == Some(id))
        .and_then(|n| match n {
            waui::ui::widget::Node::Text(t) => Some(&t.style),
            waui::ui::widget::Node::Button(b) => Some(&b.style),
            waui::ui::widget::Node::Input(i) => Some(&i.style),
            _ => None,
        })
}

/// The counter's full contract: initial rendering, click-driven content and
/// color changes, and the diff channel.
fn assert_counter_roundtrip(app: &mut App, store: &mut Store<Host>) {
    use waui::ui::widget::{Color, Size};

    // Fresh counter starts at zero: the number is the host's default
    // color at its "large" size, and the buttons ask for their own
    // semantics. The counter directs focus to its + button (id 2).
    let (nodes, focus) = app.call_view(&mut *store).expect("view failed");
    assert_eq!(focus, Some(2), "the counter directs focus to its + button");
    assert_eq!(text_with_id(&nodes, 3), Some("0"));
    let style = style_of(&nodes, 3).expect("text node carries a style");
    assert_eq!(style.color, Color::Neutral);
    assert_eq!(style.size, Size::Large);
    assert_eq!(style_of(&nodes, 2).unwrap().color, Color::Positive);
    assert_eq!(style_of(&nodes, 4).unwrap().color, Color::Negative);

    // + + -
    app.call_on_click(&mut *store, 2).expect("on-click failed");
    app.call_on_click(&mut *store, 2).expect("on-click failed");
    app.call_on_click(&mut *store, 4).expect("on-click failed");

    let (nodes, _focus) = app.call_view(&mut *store).expect("view failed");
    assert_eq!(text_with_id(&nodes, 3), Some("1"));
    // Still non-negative: still the neutral color.
    assert_eq!(style_of(&nodes, 3).unwrap().color, Color::Neutral);

    // - - drives the value to -1: the component asks for the host's
    // "negative" tone, however the host chooses to render it.
    app.call_on_click(&mut *store, 4).expect("on-click failed");
    app.call_on_click(&mut *store, 4).expect("on-click failed");

    let (nodes, _focus) = app.call_view(&mut *store).expect("view failed");
    assert_eq!(text_with_id(&nodes, 3), Some("-1"));
    assert_eq!(style_of(&nodes, 3).unwrap().color, Color::Negative);

    // The `view()` above reset the diff reference, so the next click is the
    // only pending change.
    app.call_on_click(&mut *store, 4).expect("on-click failed"); // 0 -> ...-2
    let mutations = app.call_changes(&mut *store).expect("changes failed");
    assert_eq!(
        mutations.len(),
        1,
        "one click should change exactly one node"
    );
    match &mutations[0] {
        waui::ui::widget::Mutation::Changed(c) => {
            let node = &c.node;
            assert_eq!(node_id(node), Some(3));
            if let waui::ui::widget::Node::Text(t) = node {
                assert_eq!(t.content, "-2");
                assert_eq!(t.style.color, Color::Negative);
                assert_eq!(t.style.size, Size::Large);
            } else {
                panic!("expected the text readout, got another node kind");
            }
        }
        waui::ui::widget::Mutation::Removed(_) => {
            panic!("the counter never removes nodes")
        }
    }

    // No-op events (an unknown click, a tick) produce an empty diff.
    app.call_on_click(&mut *store, 99).expect("on-click failed");
    assert!(
        app.call_changes(&mut *store)
            .expect("changes failed")
            .is_empty(),
        "an unknown click must produce no changes"
    );
    app.call_on_tick(&mut *store).expect("on-tick failed");
    assert!(
        app.call_changes(&mut *store)
            .expect("changes failed")
            .is_empty(),
        "a no-op tick must produce no changes"
    );

    // And climbing back over zero: the color flips with the content, and
    // it is still one mutation — the readout.
    app.call_on_click(&mut *store, 2).expect("on-click failed"); // -2 -> -1
    app.call_on_click(&mut *store, 2).expect("on-click failed"); // -1 -> 0
    let mutations = app.call_changes(&mut *store).expect("changes failed");
    assert_eq!(mutations.len(), 1);
    match &mutations[0] {
        waui::ui::widget::Mutation::Changed(c) => {
            let node = &c.node;
            if let waui::ui::widget::Node::Text(t) = node {
                assert_eq!(t.content, "0");
                assert_eq!(t.style.color, Color::Neutral);
            } else {
                panic!("expected the text readout, got another node kind");
            }
        }
        _ => panic!("expected a changed node"),
    }

    assert_eq!(store.data().calls, 0, "a counter never calls schedule");
}

/// The WIT bootstrap rule: a first `changes()` exports the whole tree.
fn assert_changes_bootstrap(app: &mut App, store: &mut Store<Host>) {
    let mutations = app.call_changes(&mut *store).expect("changes failed");
    assert_eq!(
        mutations.len(),
        6,
        "first-ever changes() should export the whole tree: the counter's four \
         nodes plus the title line's row and link (the id-less texts and \
         spacers do not enter the diff)"
    );
    assert!(
        mutations
            .iter()
            .all(|m| matches!(m, waui::ui::widget::Mutation::Changed(_))),
        "bootstrap mutations should all be `changed`"
    );

    // A second call, with nothing changed, is empty.
    assert!(
        app.call_changes(&mut *store)
            .expect("changes failed")
            .is_empty(),
        "second changes() with no events should be empty"
    );
}

/// The stopwatch's contract: the refresh request — a 16ms period while
/// running, cancelled on pause — and the wake behavior it drives.
fn assert_stopwatch_roundtrip(app: &mut App, store: &mut Store<Host>) {
    use std::thread::sleep;
    use std::time::Duration;
    use waui::ui::widget::Color;

    // Fresh: paused, reading 0 ms, and no refresh requested.
    let (nodes, _focus) = app.call_view(&mut *store).expect("view failed");
    assert_eq!(text_with_id(&nodes, 2), Some("0 ms"));
    assert_eq!(
        store.data().calls,
        0,
        "a paused stopwatch requests no refresh"
    );

    // Start: the component requests the 16ms refresh.
    app.call_on_click(&mut *store, 3).expect("on-click failed");
    app.call_changes(&mut *store).expect("changes failed");
    assert_eq!(
        store.data().last_period,
        16,
        "a running stopwatch requests a 16ms refresh"
    );

    // The host-side consequence: time passing shows up, on a wake, as the
    // one changed node — the readout.
    sleep(Duration::from_millis(400));
    app.call_on_tick(&mut *store).expect("on-tick failed");
    let mutations = app.call_changes(&mut *store).expect("changes failed");
    assert_eq!(
        mutations.len(),
        1,
        "a running wake should report the readout only"
    );
    match &mutations[0] {
        waui::ui::widget::Mutation::Changed(c) => {
            let node = &c.node;
            if let waui::ui::widget::Node::Text(t) = node {
                let ms = t
                    .content
                    .strip_suffix(" ms")
                    .unwrap()
                    .parse::<u64>()
                    .unwrap();
                assert!(ms >= 200 && ms < 2000, "unexpected elapsed time: {ms} ms");
                assert_eq!(t.style.color, Color::Accent);
            } else {
                panic!("expected the text readout, got another node kind");
            }
        }
        _ => panic!("expected a changed node"),
    }

    // Pause: the readout and the button change, and the refresh is
    // cancelled...
    app.call_on_click(&mut *store, 3).expect("on-click failed");
    let mutations = app.call_changes(&mut *store).expect("changes failed");
    assert_eq!(
        mutations.len(),
        2,
        "pausing changes the readout and the button"
    );
    assert_eq!(
        store.data().last_period,
        0,
        "a paused stopwatch cancels the refresh"
    );

    // ...and a further wake is empty (zero diff traffic).
    app.call_on_tick(&mut *store).expect("on-tick failed");
    assert!(
        app.call_changes(&mut *store)
            .expect("changes failed")
            .is_empty(),
        "a paused stopwatch must produce no changes"
    );
}

#[test]
fn counter_roundtrip() {
    let engine = Engine::default();
    let mut store = Store::new(&engine, Host::default());
    let mut app = {
        let _guard = RUST_BUILD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        build_component("demo-counter");
        instantiate(&engine, &mut store, &component_path("demo-counter"))
    };
    assert_counter_roundtrip(&mut app, &mut store);
}

#[test]
fn changes_bootstraps_without_view() {
    let engine = Engine::default();
    let mut store = Store::new(&engine, Host::default());
    let mut app = {
        let _guard = RUST_BUILD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        build_component("demo-counter");
        instantiate(&engine, &mut store, &component_path("demo-counter"))
    };
    assert_changes_bootstrap(&mut app, &mut store);
}

// The same two contracts, against the AssemblyScript clone of the counter.

#[test]
fn counter_roundtrip_as() {
    if !as_toolchain_available() {
        eprintln!("skipping: AssemblyScript toolchain not installed (run `npm install`)");
        return;
    }
    let engine = Engine::default();
    let mut store = Store::new(&engine, Host::default());
    let mut app = {
        let _guard = AS_BUILD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        build_component_as("demo-counter");
        instantiate(&engine, &mut store, &component_path_as("demo-counter"))
    };
    assert_counter_roundtrip(&mut app, &mut store);
}

#[test]
fn changes_bootstraps_without_view_as() {
    if !as_toolchain_available() {
        eprintln!("skipping: AssemblyScript toolchain not installed (run `npm install`)");
        return;
    }
    let engine = Engine::default();
    let mut store = Store::new(&engine, Host::default());
    let mut app = {
        let _guard = AS_BUILD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        build_component_as("demo-counter");
        instantiate(&engine, &mut store, &component_path_as("demo-counter"))
    };
    assert_changes_bootstrap(&mut app, &mut store);
}

// The same two contracts, against the hand-rolled WAT clone of the counter.

#[test]
fn counter_roundtrip_wat() {
    if !wat_toolchain_available() {
        eprintln!("skipping: wasm-tools not on the PATH");
        return;
    }
    let engine = Engine::default();
    let mut store = Store::new(&engine, Host::default());
    let mut app = {
        let _guard = WAT_BUILD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        build_component_wat("demo-counter");
        instantiate(&engine, &mut store, &component_path_wat("demo-counter"))
    };
    assert_counter_roundtrip(&mut app, &mut store);
}

#[test]
fn changes_bootstraps_without_view_wat() {
    if !wat_toolchain_available() {
        eprintln!("skipping: wasm-tools not on the PATH");
        return;
    }
    let engine = Engine::default();
    let mut store = Store::new(&engine, Host::default());
    let mut app = {
        let _guard = WAT_BUILD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        build_component_wat("demo-counter");
        instantiate(&engine, &mut store, &component_path_wat("demo-counter"))
    };
    assert_changes_bootstrap(&mut app, &mut store);
}

/// The todo's contract: the structural diff — add (a new row and its
/// children), remove (a row and its children), and re-parent (a moved row's
/// children keep their ids, new parent) — plus the count. `input_id` is the
/// input field's id: 13 (the switcher's trigger takes 8, so the input moved
/// from 8 to 13 when it landed).
fn assert_todo_roundtrip(app: &mut App, store: &mut Store<Host>, input_id: u32) {
    use waui::ui::widget::{Color, Size};

    // Seeded: two active (newest first), one done, "2 left".
    let (nodes, _focus) = app.call_view(&mut *store).expect("view failed");
    assert_eq!(text_with_id(&nodes, 2), Some("todos"));
    assert_eq!(style_of(&nodes, 2).unwrap().color, Color::Accent);
    assert_eq!(style_of(&nodes, 2).unwrap().size, Size::Large);
    assert_eq!(text_with_id(&nodes, 7), Some("2 left"));
    assert_eq!(style_of(&nodes, 7).unwrap().size, Size::Small);
    // The input: empty, the host's default color, the row's size, and its
    // 12-character width (all three producers emit the same record).
    assert_eq!(input_with_id(&nodes, input_id), Some(""));
    assert_eq!(style_of(&nodes, input_id).unwrap().color, Color::Neutral);
    assert_eq!(style_of(&nodes, input_id).unwrap().size, Size::Medium);
    assert_eq!(input_width(&nodes, input_id), Some(12));
    // The rows: the moved-to-done row's id is 500+4i, the active's 100+4i;
    // the children keep their ids in both columns.
    assert_eq!(text_with_id(&nodes, 106), Some("walk the dog"));
    assert_eq!(style_of(&nodes, 106).unwrap().color, Color::Neutral);
    assert_eq!(text_with_id(&nodes, 102), Some("buy milk"));
    assert_eq!(text_with_id(&nodes, 110), Some("water plants"));
    assert_eq!(style_of(&nodes, 110).unwrap().color, Color::Warning);
    assert_eq!(style_of(&nodes, 109).unwrap().color, Color::Positive);
    assert_eq!(style_of(&nodes, 111).unwrap().color, Color::Negative);
    assert_eq!(
        nodes.len(),
        29,
        "the seeded tree: the 24 id'd nodes plus the title line's wordmark and \
         dim label, and its three id-less spacers"
    );

    // Type: the component stores the buffer.
    app.call_on_text(&mut *store, input_id, "buy coffee")
        .expect("on-text failed");
    let mutations = app.call_changes(&mut *store).expect("changes failed");
    assert_eq!(
        mutations.iter().map(mutation_id).collect::<Vec<_>>(),
        vec![input_id],
        "on-text: the input's content only"
    );

    // Add: the typed entry becomes the new todo; the field clears. Six
    // mutations — the new row and its three children, the count, the input.
    app.call_on_click(&mut *store, 9).expect("on-click failed");
    let mutations = app.call_changes(&mut *store).expect("changes failed");
    assert_eq!(
        mutations.iter().map(mutation_id).collect::<Vec<_>>(),
        vec![112, 113, 114, 115, 7, input_id],
        "add: the new row, its children, the count, the cleared input"
    );
    let (nodes, _focus) = app.call_view(&mut *store).expect("view failed");
    assert_eq!(text_with_id(&nodes, 114), Some("buy coffee"));
    assert_eq!(input_with_id(&nodes, input_id), Some(""));
    assert_eq!(text_with_id(&nodes, 7), Some("3 left"));

    // Toggle: the row is re-added under a new id (504), its children are
    // re-parented (same id, new parent), the count changes, and the old row
    // is removed. Six mutations.
    app.call_on_click(&mut *store, 105)
        .expect("on-click failed");
    let mutations = app.call_changes(&mut *store).expect("changes failed");
    assert_eq!(
        mutations.iter().map(mutation_id).collect::<Vec<_>>(),
        vec![504, 105, 106, 107, 7, 104],
        "toggle: the moved row, its re-parented children, the count, the old row"
    );
    let (nodes, _focus) = app.call_view(&mut *store).expect("view failed");
    // The moved row is at the top of the done column, newest first.
    assert_eq!(
        nodes.iter().map(node_id).collect::<Vec<_>>(),
        vec![
            Some(1),
            Some(12),
            None,
            None,
            None,
            Some(11),
            None,
            Some(2),
            Some(3),
            Some(4),
            Some(112),
            Some(113),
            Some(114),
            Some(115),
            Some(100),
            Some(101),
            Some(102),
            Some(103),
            Some(5),
            Some(504),
            Some(105),
            Some(106),
            Some(107),
            Some(508),
            Some(109),
            Some(110),
            Some(111),
            Some(6),
            Some(7),
            Some(input_id),
            Some(9),
            Some(10),
            None
        ],
        "view() must be what the diff application yields"
    );
    // The move changed the row's style with its column.
    assert_eq!(style_of(&nodes, 105).unwrap().color, Color::Positive);
    assert_eq!(style_of(&nodes, 106).unwrap().color, Color::Warning);
    assert_eq!(text_with_id(&nodes, 7), Some("2 left"));

    // Delete: the count, then the row and its children. Five mutations.
    app.call_on_click(&mut *store, 103)
        .expect("on-click failed");
    let mutations = app.call_changes(&mut *store).expect("changes failed");
    assert_eq!(
        mutations.iter().map(mutation_id).collect::<Vec<_>>(),
        vec![7, 100, 101, 102, 103],
        "delete: the count and the row's subtree"
    );

    // Clear done: only the removed rows — the count (the active list) is
    // unchanged, so it is not reported.
    app.call_on_click(&mut *store, 10).expect("on-click failed");
    let mutations = app.call_changes(&mut *store).expect("changes failed");
    assert_eq!(
        mutations.iter().map(mutation_id).collect::<Vec<_>>(),
        vec![504, 105, 106, 107, 508, 109, 110, 111],
        "clear done: the done rows and their children, nothing else"
    );

    // No-op events: an unknown click, a tick.
    app.call_on_click(&mut *store, 99).expect("on-click failed");
    assert!(
        app.call_changes(&mut *store)
            .expect("changes failed")
            .is_empty(),
        "an unknown click must produce no changes"
    );
    app.call_on_tick(&mut *store).expect("on-tick failed");
    assert!(
        app.call_changes(&mut *store)
            .expect("changes failed")
            .is_empty(),
        "a no-op tick must produce no changes"
    );

    assert_eq!(store.data().calls, 0, "a todo list never calls schedule");
}

/// A mutation's id: the node's id for a `changed`, the removed id for a
/// `removed`.
fn mutation_id(m: &waui::ui::widget::Mutation) -> u32 {
    match m {
        waui::ui::widget::Mutation::Changed(c) => {
            let node = &c.node;
            node_id(node).expect("a reported node has an id")
        }
        waui::ui::widget::Mutation::Removed(id) => *id,
    }
}

/// A one-line rendering of a mutation, for failure messages.
fn mutation_summary(m: &waui::ui::widget::Mutation) -> String {
    match m {
        waui::ui::widget::Mutation::Changed(c) => {
            let node = &c.node;
            let id = node_id(node).unwrap_or(0);
            match node {
                waui::ui::widget::Node::Text(t) => {
                    format!("changed text {id} {t:?}")
                }
                waui::ui::widget::Node::Button(b) => {
                    format!("changed button {id} {b:?}")
                }
                waui::ui::widget::Node::Input(i) => {
                    format!("changed input {id} {i:?}")
                }
                waui::ui::widget::Node::Image(i) => {
                    format!("changed image {id} {i:?}")
                }
                waui::ui::widget::Node::Link(l) => {
                    format!("changed link {id} {l:?}")
                }
                waui::ui::widget::Node::Container(c) => {
                    format!("changed container {id} parent {:?} {c:?}", c.parent)
                }
                waui::ui::widget::Node::Picker(p) => {
                    format!("changed picker {id} {p:?}")
                }
                waui::ui::widget::Node::Dialog(d) => {
                    format!("changed dialog {id} {d:?}")
                }
            }
        }
        waui::ui::widget::Mutation::Removed(id) => format!("removed {id}"),
    }
}

/// The WIT bootstrap rule: a first `changes()` exports the whole tree.
fn assert_todo_bootstrap(app: &mut App, store: &mut Store<Host>) {
    let mutations = app.call_changes(&mut *store).expect("changes failed");
    assert_eq!(
        mutations.len(),
        24,
        "first-ever changes() should export the whole tree (the 22 id'd nodes \
         plus the title line's row and link): {}",
        mutations
            .iter()
            .map(mutation_summary)
            .collect::<Vec<_>>()
            .join(", ")
    );
    assert!(
        mutations
            .iter()
            .all(|m| matches!(m, waui::ui::widget::Mutation::Changed(_))),
        "bootstrap mutations should all be `changed`"
    );

    // A second call, with nothing changed, is empty.
    assert!(
        app.call_changes(&mut *store)
            .expect("changes failed")
            .is_empty(),
        "second changes() with no events should be empty"
    );
}

// And the todo's structural diff, both languages.

#[test]
fn todo_roundtrip() {
    let engine = Engine::default();
    let mut store = Store::new(&engine, Host::default());
    let mut app = {
        let _guard = RUST_BUILD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        build_component("demo-todo");
        instantiate(&engine, &mut store, &component_path("demo-todo"))
    };
    assert_todo_roundtrip(&mut app, &mut store, 13);
}

#[test]
fn todo_bootstrap() {
    let engine = Engine::default();
    let mut store = Store::new(&engine, Host::default());
    let mut app = {
        let _guard = RUST_BUILD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        build_component("demo-todo");
        instantiate(&engine, &mut store, &component_path("demo-todo"))
    };
    assert_todo_bootstrap(&mut app, &mut store);
}

#[test]
fn todo_roundtrip_as() {
    if !as_toolchain_available() {
        eprintln!("skipping: AssemblyScript toolchain not installed (run `npm install`)");
        return;
    }
    let engine = Engine::default();
    let mut store = Store::new(&engine, Host::default());
    let mut app = {
        let _guard = AS_BUILD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        build_component_as("demo-todo");
        instantiate(&engine, &mut store, &component_path_as("demo-todo"))
    };
    assert_todo_roundtrip(&mut app, &mut store, 13);
}

#[test]
fn todo_bootstrap_as() {
    if !as_toolchain_available() {
        eprintln!("skipping: AssemblyScript toolchain not installed (run `npm install`)");
        return;
    }
    let engine = Engine::default();
    let mut store = Store::new(&engine, Host::default());
    let mut app = {
        let _guard = AS_BUILD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        build_component_as("demo-todo");
        instantiate(&engine, &mut store, &component_path_as("demo-todo"))
    };
    assert_todo_bootstrap(&mut app, &mut store);
}

// And the todo's structural diff, in hand-rolled WAT.

#[test]
fn todo_roundtrip_wat() {
    if !wat_toolchain_available() {
        eprintln!("skipping: wasm-tools not on the PATH");
        return;
    }
    let engine = Engine::default();
    let mut store = Store::new(&engine, Host::default());
    let mut app = {
        let _guard = WAT_BUILD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        build_component_wat("demo-todo");
        instantiate(&engine, &mut store, &component_path_wat("demo-todo"))
    };
    assert_todo_roundtrip(&mut app, &mut store, 13);
}

#[test]
fn todo_bootstrap_wat() {
    if !wat_toolchain_available() {
        eprintln!("skipping: wasm-tools not on the PATH");
        return;
    }
    let engine = Engine::default();
    let mut store = Store::new(&engine, Host::default());
    let mut app = {
        let _guard = WAT_BUILD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        build_component_wat("demo-todo");
        instantiate(&engine, &mut store, &component_path_wat("demo-todo"))
    };
    assert_todo_bootstrap(&mut app, &mut store);
}

// And the stopwatch's refresh-request contract, both languages.

#[test]
fn stopwatch_roundtrip() {
    let engine = Engine::default();
    let mut store = Store::new(&engine, Host::default());
    let mut app = {
        let _guard = RUST_BUILD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        build_component("demo-stopwatch");
        instantiate(&engine, &mut store, &component_path("demo-stopwatch"))
    };
    assert_stopwatch_roundtrip(&mut app, &mut store);
}

#[test]
fn stopwatch_roundtrip_as() {
    if !as_toolchain_available() {
        eprintln!("skipping: AssemblyScript toolchain not installed (run `npm install`)");
        return;
    }
    let engine = Engine::default();
    let mut store = Store::new(&engine, Host::default());
    let mut app = {
        let _guard = AS_BUILD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        build_component_as("demo-stopwatch");
        instantiate(&engine, &mut store, &component_path_as("demo-stopwatch"))
    };
    assert_stopwatch_roundtrip(&mut app, &mut store);
}

#[test]
fn stopwatch_roundtrip_wat() {
    if !wat_toolchain_available() {
        eprintln!("skipping: wasm-tools not on the PATH");
        return;
    }
    let engine = Engine::default();
    let mut store = Store::new(&engine, Host::default());
    let mut app = {
        let _guard = WAT_BUILD_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        build_component_wat("demo-stopwatch");
        instantiate(&engine, &mut store, &component_path_wat("demo-stopwatch"))
    };
    assert_stopwatch_roundtrip(&mut app, &mut store);
}
