//! The desktop's keyboard ring, driven headlessly through the component's
//! exports. The ring must span the main app and every open window (each
//! window's stops inlined at its content slot), survive a window opening,
//! closing, and a main rebuild, and wrap at both ends.
//!
//! The ring is host-local state (the surface's target list and index), so
//! the test drives the desktop component — `view`, the tile's double-click,
//! the close marker's click — and asserts on the re-seated targets. Rust
//! producer only: the ring is host code, and the three producers' trees are
//! the dump goldens' parity gate.

use host_shared::waui::ui::widget::Cursor as WCursor;
use host_shared::{build_tree, read_manifest, App, Tree};
use host_tui::{active_target, focus_newest_window, reseat, step_focus, Host, Surface};
use wasmtime::component::*;
use wasmtime::Store;
use waui_test::{build_component, component_path, waui_root, RUST_BUILD_LOCK};

/// The ring, re-seated on a fresh `view`: the tree and its targets'
/// (id, owner) pairs, in ring order.
fn ring(store: &mut Store<Host>, app: &App) -> (Tree, Vec<(u32, u32)>) {
    let nodes = app.call_view(&mut *store).expect("view() failed");
    let tree = build_tree(&nodes);
    let mut surf = Surface::default();
    reseat(&tree, true, &store.data().windows, &mut surf);
    let ids = surf.targets.iter().map(|t| (t.id, t.owner)).collect();
    (tree, ids)
}

/// The main app's stops: the menu bar's link, picker, and help trigger, then
/// the nine tiles. The help trigger is a container with a pointer cursor, so
/// it is a stop (a text would not be).
fn main_stops() -> Vec<(u32, u32)> {
    vec![
        (5, 0),
        (8, 0),
        (9, 0),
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

    // Fresh: the link, the picker, and the nine tiles, all the app's.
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
    // The window's chrome, its content's stops (the title line's link first,
    // then the buttons), and the grip.
    want.extend_from_slice(&[
        (210000, 0),
        (410000, 0),
        (5, 10000),
        (2, 10000),
        (4, 10000),
        (510000, 0),
    ]);
    assert_eq!(
        ids, want,
        "the open window's stops should inline at its content slot"
    );

    // The reported bug, end to end: the window takes the ring (its first
    // stop, the title line's link), the user walks it back to the first
    // stop (the link), and steps back once more — it must wrap to the last
    // stop, not an arbitrary one.
    let mut surf = Surface::default();
    {
        let windows = &store.data().windows;
        reseat(&tree, true, windows, &mut surf);
        focus_newest_window(&mut surf, windows);
    }
    assert_eq!(
        active_target(&mut store, &mut surf, 1),
        (5, false, false, true, false, 10000, WCursor::Default),
        "the opened window should take the ring on its first stop"
    );
    let n = surf.targets.len();
    while surf.focus_idx != 0 {
        step_focus(&mut surf, true);
        assert!(surf.focus_idx < n, "a step must keep the index in range");
    }
    step_focus(&mut surf, true);
    assert_eq!(
        surf.focus_idx,
        n - 1,
        "a back step from the first stop must wrap to the last"
    );
    assert_eq!(
        active_target(&mut store, &mut surf, 1),
        (510000, false, false, false, false, 0, WCursor::Resize),
        "the back wrap must land on the frame's last stop (the grip)"
    );
    step_focus(&mut surf, false);
    assert_eq!(
        surf.focus_idx, 0,
        "a forward step from the last stop must wrap to the first"
    );

    // Close the window with the ring on a window stop (the worst case):
    // the main stops stay in the ring, and the index normalizes onto one.
    while active_target(&mut store, &mut surf, 1).5 == 0 {
        step_focus(&mut surf, false);
    }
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
