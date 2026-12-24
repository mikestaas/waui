//! The desktop's keyboard ring, driven headlessly through the component's
//! exports. The ring spans the main app and every open window (each window's
//! stops inlined at its content slot), and is contained to a context: a tab
//! wraps within the main app, within a window, or within a dialog — never
//! across to the main app. It must survive a window opening, closing, and a
//! main rebuild, and wrap at both ends of its context.
//!
//! The ring is host-local state (the surface's target list and index), so
//! the test drives the desktop component — `view`, the tile's double-click,
//! the close marker's click — and asserts on the re-seated targets. Rust
//! producer only: the ring is host code, and the three producers' trees are
//! the dump goldens' parity gate.

use host_shared::waui::ui::widget::Cursor as WCursor;
use host_shared::{build_tree, read_manifest, App, Tree};
use host_tui::{
    active_target, focus_newest_window, reseat, step_focus, Host, StopContext, Surface,
};
use wasmtime::component::*;
use wasmtime::Store;
use waui_test::{build_component, component_path, waui_root, RUST_BUILD_LOCK};

/// The ring, re-seated on a fresh `view`: the tree and its targets'
/// (id, owner) pairs, in ring order.
fn ring(store: &mut Store<Host>, app: &App) -> (Tree, Vec<(u32, u32)>) {
    let (nodes, _focus) = app.call_view(&mut *store).expect("view() failed");
    let tree = build_tree(&nodes);
    let mut surf = Surface::default();
    reseat(&tree, true, &store.data().windows, &mut surf);
    let ids = surf.targets.iter().map(|t| (t.id, t.owner)).collect();
    (tree, ids)
}

/// The main app's stops: the menu bar's help trigger and link, then the nine
/// tiles. The switcher's trigger (8) is web-host only, so it is not in the
/// tui host's tree. The help trigger is a container with a pointer cursor, so
/// it is a stop (a text would not be).
fn main_stops() -> Vec<(u32, u32)> {
    vec![
        (9, 0),
        (5, 0),
        (100, 0),
        (101, 0),
        (102, 0),
        (103, 0),
        (104, 0),
        (105, 0),
        (106, 0),
        (107, 0),
        (108, 0),
    ]
}

#[test]
fn the_ring_spans_main_and_windows() {
    let _guard = RUST_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    build_component("demo-desktop");
    build_component("demo-counter");

    // The registry's paths are relative to the repo root (an opened entry
    // loads its component from one).
    let root = waui_root();
    std::env::set_current_dir(&root).expect("failed to change to the repo root");

    let mut host = Host::default();
    host.entries = read_manifest(root.join("registry.json").to_str().unwrap())
        .expect("failed to read the registry manifest");
    let engine = host.engine.clone();
    let mut linker = host.linker.clone();
    App::add_to_linker::<_, HasSelf<_>>(&mut linker, |h| h).expect("failed to link world imports");
    // open_entry instantiates a sub-app with the host's own linker, so the
    // world's imports must be on the host, not only on this copy.
    host.linker = linker.clone();
    let component = Component::from_file(&engine, component_path("demo-desktop").to_str().unwrap())
        .expect("failed to load the desktop component");
    let mut store = Store::new(&engine, host);
    let app = App::instantiate(&mut store, &component, &linker)
        .expect("failed to instantiate the desktop");

    // Fresh: the help trigger, the link, and the nine tiles, all the app's.
    let (_tree, ids) = ring(&mut store, &app);
    assert_eq!(
        ids,
        main_stops(),
        "the fresh ring should be the main app's stops"
    );

    // Open the counter (tile 100): the window's chrome and content join the
    // ring — the title bar, the close marker, and the grip are all in the
    // app's tree, so the app owns them; the buttons are the window's.
    app.call_on_double_click(&mut store, 100)
        .expect("double-click() failed");
    let (tree, ids) = ring(&mut store, &app);
    let mut want = main_stops();
    // The window's chrome, its content's stops (the buttons: the shared title
    // line is omitted in a window), and the grip.
    want.extend_from_slice(&[
        (210000, 0),
        (410000, 0),
        (2, 10000),
        (4, 10000),
        (510000, 0),
    ]);
    assert_eq!(
        ids, want,
        "the open window's stops should inline at its content slot"
    );

    // The window takes the ring on its first owned stop (the counter's "+":
    // the shared title line is omitted in a window). The ring is contained to
    // the window: a tab wraps within the window's stops (its chrome and its
    // content), not across to the main app.
    let mut surf = Surface::default();
    {
        let windows = &store.data().windows;
        reseat(&tree, true, windows, &mut surf);
        focus_newest_window(&mut surf, windows);
    }
    assert_eq!(
        active_target(&mut store, &mut surf, 1),
        (2, false, false, false, false, 10000, WCursor::Default),
        "the opened window should take the ring on its first owned stop"
    );
    // The window's stops, in ring order: its chrome (the title bar, the close
    // marker), its content (the buttons), and the grip. The first is the title
    // bar; the last is the grip.
    let win_first = surf
        .targets
        .iter()
        .position(|t| matches!(t.context, StopContext::Window(10000)))
        .expect("the window's stops should be in the ring");
    let win_last = surf
        .targets
        .iter()
        .rposition(|t| matches!(t.context, StopContext::Window(10000)))
        .expect("the window's stops should be in the ring");
    assert_eq!(
        surf.targets[win_first].id, 210000,
        "the window's first stop is its title bar"
    );
    assert_eq!(
        surf.targets[win_last].id, 510000,
        "the window's last stop is its grip"
    );
    // A back step from the window's first stop wraps to the window's last,
    // not to the main app's last stop.
    surf.focus_idx = win_first;
    step_focus(&mut surf, true);
    assert_eq!(
        surf.focus_idx, win_last,
        "a back step from the window's first stop must wrap to the window's last"
    );
    assert_eq!(
        active_target(&mut store, &mut surf, 1),
        (510000, false, false, false, false, 0, WCursor::Resize),
        "the back wrap must land on the window's last stop (the grip)"
    );
    // A forward step from the window's last wraps to the window's first, not
    // to the main app.
    step_focus(&mut surf, false);
    assert_eq!(
        surf.focus_idx, win_first,
        "a forward step from the window's last must wrap to the window's first"
    );

    // Close the window with the ring on a window content stop (the worst
    // case): the main stops stay in the ring, and the saved index
    // normalizes onto a main one (the window's stops are gone).
    surf.focus_idx = surf
        .targets
        .iter()
        .position(|t| matches!(t.context, StopContext::Window(10000)) && t.owner != 0)
        .expect("a window content stop should be in the ring");
    app.call_on_click(&mut store, 410000)
        .expect("on-click() failed");
    let (tree, ids) = ring(&mut store, &app);
    assert_eq!(ids, main_stops(), "the main stops must survive the close");
    {
        let windows = &store.data().windows;
        reseat(&tree, true, windows, &mut surf);
    }
    let (id, _is_input, _is_tile, _is_link, _is_picker, owner, _cursor) =
        active_target(&mut store, &mut surf, 0);
    assert_eq!(
        owner, 0,
        "after the close the ring must land on a main stop, not a stale window stop ({id})"
    );
}
