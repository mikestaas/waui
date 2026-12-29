//! The native TUI host binary: a real terminal (crossterm) running a waui
//! component on the platform's default engine (Cranelift). The renderer,
//! focus ring, and `--dump` frame live in the crate's library (shared with
//! the browser module); this binary is only the argument parsing, the
//! component load, and the interactive event loop.
//!
//! With a registry (`--entry name=path`, repeatable) the host is a window
//! manager: a multi-document interface of overlapping windows (see the
//! library docs).
//!
//! Controls: tab, shift+tab, up/down (or j/k) move the app's focus ring (one
//! ring spans the app and every open window) — but a tab held with control
//! does not move the ring. Enter/space activates the focused widget (enter on
//! a tile opens its entry, enter on a link opens its URL), printable keys type
//! into the focused text input, and q quits. Esc, a tab with no stops, and
//! the control+alt+tab window-switching chords are forwarded to the app, the
//! window manager, as on the iced host.
//! `--dump` renders one frame with ANSI color and prints it, for headless
//! verification of the tree-to-UI mapping; `--width <n>` sizes the `--dump`
//! buffer to n columns;
//! `--click <id>`, `--double-click <id>`, `--close <handle>`, and
//! `--key <name>` inject events before the frame or the interactive loop;
//! `--now <base> <step>`
//! fakes the host clock (each call advances `step` ms), so a `--dump` frame
//! that reads the clock is deterministic. `--page` makes the host report a
//! page (the browser's parity selftest runs the native side with it, to
//! match the wasm host's compile-time one).

use std::io::{self, stdout};
use std::time::Duration;

use wasmtime::component::*;
use wasmtime::{Engine, Store};

// The world's bindings and the node-list→tree rebuild live in the shared
// host core; this crate is only its renderer.
use host_shared::{build_tree, App, Retained, Tree};
// The renderer, focus ring, and `--dump` frame, shared with the browser
// module.
use host_shared::waui::ui::widget::Cursor as WCursor;
use host_shared::EntrySpec;
use host_tui::{
    active_app, active_surface, active_target, active_tree, derive_active, draw, dump_frame,
    focus_newest_window, focused_context, hit_test, input_content, is_double_click, link_href,
    mark_active_pending, now_ms, open_url, owner_index, page_default, picker_state, pointer_pixels,
    report_input, report_input_submit, report_select, reseat_active, reseat_opener_if_stale,
    step_focus, target_rect, viewport_size, Host, ImageMode, Surface,
};
use ratatui_image::picker::Picker;

use crossterm::{
    event::{
        self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers,
        MouseButton, MouseEvent, MouseEventKind,
    },
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use ratatui::Terminal;

/// Restores the terminal on drop (including on panic).
struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = execute!(
            io::stdout(),
            LeaveAlternateScreen,
            crossterm::cursor::Show,
            DisableMouseCapture
        );
    }
}

/// A key as the world's `on-key` takes it (the host's key name). Modifiers
/// are prefixed in the order Control, Alt, Shift, joined with `+`
/// (`"Shift+Tab"`, `"Control+Alt+Tab"`); a character key's shift is its upper
/// case, not a prefix, and `BackTab` names its shift in the base. An empty
/// string for a key the host has no name for, which is not forwarded.
fn key_name(code: KeyCode, ctrl: bool, alt: bool, shift: bool) -> String {
    // `shift_in_name`: the key's name already carries its shift (`BackTab` is
    // `Shift+Tab`; a character key's shift is its upper case), so the shift
    // key is not prefixed again.
    let (base, shift_in_name) = match code {
        KeyCode::Esc => ("Escape", false),
        KeyCode::Enter => ("Enter", false),
        KeyCode::Backspace => ("Backspace", false),
        KeyCode::Tab => ("Tab", false),
        KeyCode::BackTab => ("Shift+Tab", true),
        KeyCode::Up => ("ArrowUp", false),
        KeyCode::Down => ("ArrowDown", false),
        KeyCode::Left => ("ArrowLeft", false),
        KeyCode::Right => ("ArrowRight", false),
        KeyCode::Delete => ("Delete", false),
        KeyCode::Insert => ("Insert", false),
        KeyCode::Home => ("Home", false),
        KeyCode::End => ("End", false),
        KeyCode::PageUp => ("PageUp", false),
        KeyCode::PageDown => ("PageDown", false),
        KeyCode::Char(c) => {
            let c = if shift && c.is_ascii() {
                c.to_ascii_uppercase()
            } else {
                c
            };
            return combine(c.to_string(), ctrl, alt, false);
        }
        _ => return String::new(),
    };
    combine(base.to_string(), ctrl, alt, shift && !shift_in_name)
}

/// The key name with its modifiers prefixed in the order Control, Alt, Shift
/// (the world's `on-key` convention), joined with `+`.
fn combine(base: String, ctrl: bool, alt: bool, shift: bool) -> String {
    let mut prefix = String::new();
    if ctrl {
        prefix.push_str("Control");
    }
    if alt {
        if !prefix.is_empty() {
            prefix.push('+');
        }
        prefix.push_str("Alt");
    }
    if shift {
        if !prefix.is_empty() {
            prefix.push('+');
        }
        prefix.push_str("Shift");
    }
    if prefix.is_empty() {
        base
    } else {
        format!("{prefix}+{base}")
    }
}

/// The app area in pixels, as the terminal reports it (the terminal's): the
/// world's `viewport`. A component clamps a drag or resize against it.
fn set_viewport(store: &mut Store<Host>, terminal: &Terminal<CrosstermBackend<io::Stdout>>) {
    if let Ok(size) = terminal.size() {
        store.data_mut().viewport = viewport_size(Rect::new(0, 0, size.width, size.height));
    }
}

/// One left-button mouse event, as the world's pointer events. A press
/// hit-tests the cell to the deepest id'd node and opens a press on its
/// surface (the app, or the window whose content slot holds the node); a
/// motion forwards while a press is tracked; a release closes it (a click on
/// the same cell). The host's own mouse drives the component's pointer
/// handlers, mirroring the iced host. A click on a link opens its URL (the
/// host's action, the component is not told); a double-click on a tile opens
/// its entry. `press` is the driver's tracked press (id, owner, press pixel,
/// press cell, link/tile flags); `last_click` is the double-click rule's
/// previous click; `focus_newest_pending` and `pending` mark the driven
/// surface.
fn handle_mouse(
    store: &mut Store<Host>,
    app: &App,
    app_surf: &mut Surface,
    active: &mut usize,
    tree: &Tree,
    has_registry: bool,
    press: &mut Option<(u32, u32, u32, u32, u16, u16, bool, bool)>,
    last_click: &mut Option<(u32, u64, u16, u16)>,
    focus_newest_pending: &mut bool,
    pending: &mut bool,
    term: Rect,
    ev: MouseEvent,
) {
    // Only left-button events drive the pointer; the wheel, the other
    // buttons, and hover motion are ignored.
    let (is_press, is_move, is_release) = match ev.kind {
        MouseEventKind::Down(MouseButton::Left) => (true, false, false),
        MouseEventKind::Up(MouseButton::Left) => (false, false, true),
        MouseEventKind::Drag(MouseButton::Left) => (false, true, false),
        _ => return,
    };
    let (col, row) = (ev.column, ev.row);
    let px_py = pointer_pixels(col, row, term);
    // The surface this event drives, by its owner (the app, or the window
    // whose content slot holds the node): a press hit-tests the cell to the
    // node under it; a motion or release continues the press on the surface
    // it began on (the iced host drives one app with a whole press — the
    // pointer may move over other nodes, and the tree may not have re-rendered
    // to the window's new position yet, so the cell would hit the wrong node).
    let (hit, surf_idx) = if is_press {
        let hit = {
            let windows = &store.data().windows;
            hit_test(tree, col, row, term, has_registry, windows)
        };
        let owner = hit.map(|(_, o, _)| o).unwrap_or(0);
        (hit, owner_index(store, owner))
    } else {
        let owner = press.map(|(_, o, _, _, _, _, _, _)| o).unwrap_or(0);
        (None, owner_index(store, owner))
    };
    if is_press {
        if let (Some((id, owner, _)), Some((px, py))) = (hit, px_py) {
            // The ring moves to the pressed node iff it is a stop (a
            // focusable target); else it clears (a press on plain content, a
            // window's background).
            let stop_idx = app_surf.targets.iter().position(|t| t.id == id);
            // The target's link/tile flags, for the release: a link click
            // opens its URL (the host's action), a tile double-click opens
            // its entry.
            let (is_link, is_tile) = stop_idx
                .and_then(|i| app_surf.targets.get(i))
                .map(|t| (t.is_link, t.is_tile))
                .unwrap_or((false, false));
            *press = Some((id, owner, px, py, col, row, is_link, is_tile));
            match stop_idx {
                Some(idx) => {
                    app_surf.focus_idx = idx;
                    app_surf.focus = Some(id);
                    derive_active(store, app_surf, active);
                }
                None => app_surf.focus = None,
            }
            {
                let (a, s) = active_app(store, app, surf_idx);
                a.call_on_pointer_down(s, id, px, py)
                    .expect("on-pointer-down() failed");
            }
            // A press in a window's content also raises the window: report it
            // to the main app with the window's handle (the content slot's
            // id), so the desktop bumps its z. Chrome is owned by the app
            // (owner 0), so this fires only for content.
            if owner != 0 {
                {
                    let (a, s) = active_app(store, app, 0);
                    a.call_on_pointer_down(s, owner, px, py)
                        .expect("on-pointer-down() failed");
                }
                mark_active_pending(store, 0, pending);
            }
        } else {
            *press = None;
        }
        mark_active_pending(store, surf_idx, pending);
    } else if is_move {
        if press.is_some() {
            if let Some((px, py)) = px_py {
                let (a, s) = active_app(store, app, surf_idx);
                a.call_on_pointer_move(s, px, py)
                    .expect("on-pointer-move() failed");
            }
            mark_active_pending(store, surf_idx, pending);
        }
    } else if is_release {
        if let Some((id, _, _, _, pcol, prow, is_link, is_tile)) = *press {
            *press = None;
            // A link is the host's: the host opens the `href`, and the
            // component is never told (the WIT). Looked up on the press's
            // surface's tree (the tree may have re-rendered since the press;
            // a missing href is a no-op). Read before the mutable store
            // borrow below.
            let href = if is_link {
                link_href(active_tree(store, tree, surf_idx), id).map(|h| h.to_string())
            } else {
                None
            };
            {
                let (a, s) = active_app(store, app, surf_idx);
                if let Some((px, py)) = px_py {
                    a.call_on_pointer_up(&mut *s, px, py)
                        .expect("on-pointer-up() failed");
                }
                // A click: the release on the same cell as the press (the
                // cell-granular equivalent of the iced host's ≤4px rule).
                if (col, row) == (pcol, prow) {
                    if let Some(href) = &href {
                        open_url(href);
                    } else {
                        a.call_on_click(&mut *s, id).expect("on-click() failed");
                    }
                }
            }
            mark_active_pending(store, surf_idx, pending);
            // A double-click: a second click on the same tile, within the
            // window, on the same cell, opens its entry. A drag (a release
            // off the cell) is not a click, so it records nothing.
            if (col, row) == (pcol, prow) {
                let now = now_ms();
                if is_tile && is_double_click(*last_click, id, now, col, row) {
                    let before = store.data().windows.len();
                    app.call_on_double_click(&mut *store, id)
                        .expect("on-double-click() failed");
                    *pending = true;
                    // The tile's entry opened a window: focus it (so it is the
                    // active surface) on the next re-seat, once its content is
                    // in the ring.
                    if store.data().windows.len() > before {
                        *focus_newest_pending = true;
                    }
                }
                *last_click = Some((id, now, col, row));
            }
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dump = args.iter().any(|a| a == "--dump");
    let mut width: Option<u16> = None;
    let mut page = page_default();
    // Events injected before the frame or the interactive loop, in argument
    // order, like a pointer and keyboard would drive them.
    enum Injected {
        Click(u32),
        DoubleClick(u32),
        Close(u32),
        Key(String),
    }
    let mut injected: Vec<Injected> = Vec::new();
    let mut entries: Vec<EntrySpec> = Vec::new();
    let mut fake_now: Option<(u64, u64)> = None;
    let mut path: Option<String> = None;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dump" => {}
            "--page" => {
                page = true;
            }
            "--width" => {
                if let Some(v) = args.get(i + 1) {
                    let w: u16 = v.parse().expect("--width takes a numeric column count");
                    if w == 0 {
                        eprintln!("--width must be at least 1");
                        std::process::exit(2);
                    }
                    width = Some(w);
                    i += 1;
                } else {
                    eprintln!("--width takes a numeric column count");
                    std::process::exit(2);
                }
            }
            "--click" => {
                if let Some(v) = args.get(i + 1) {
                    injected.push(Injected::Click(
                        v.parse().expect("--click takes a numeric widget id"),
                    ));
                    i += 1;
                } else {
                    eprintln!("--click takes a numeric widget id");
                    std::process::exit(2);
                }
            }
            "--double-click" => {
                if let Some(v) = args.get(i + 1) {
                    injected.push(Injected::DoubleClick(
                        v.parse().expect("--double-click takes a numeric widget id"),
                    ));
                    i += 1;
                } else {
                    eprintln!("--double-click takes a numeric widget id");
                    std::process::exit(2);
                }
            }
            "--close" => {
                if let Some(v) = args.get(i + 1) {
                    injected.push(Injected::Close(
                        v.parse().expect("--close takes a numeric window handle"),
                    ));
                    i += 1;
                } else {
                    eprintln!("--close takes a numeric window handle");
                    std::process::exit(2);
                }
            }
            "--key" => {
                if let Some(v) = args.get(i + 1) {
                    injected.push(Injected::Key(v.clone()));
                    i += 1;
                } else {
                    eprintln!("--key takes a key name (e.g. Control+Alt+Tab)");
                    std::process::exit(2);
                }
            }
            "--entry" => {
                // `name=path`: a registry entry (the name is the tile's
                // label fallback; the path is the component to open). The
                // `data` blob is empty: a `--entry` carries no metadata.
                match args.get(i + 1) {
                    Some(v) if v.contains('=') => {
                        let (name, p) = v.split_once('=').unwrap();
                        if !name.is_empty() && !p.is_empty() {
                            entries.push(EntrySpec {
                                name: name.to_string(),
                                path: p.to_string(),
                                data: "{}".to_string(),
                            });
                            i += 1;
                        } else {
                            eprintln!("--entry takes name=path");
                            std::process::exit(2);
                        }
                    }
                    _ => {
                        eprintln!("--entry takes name=path");
                        std::process::exit(2);
                    }
                }
            }
            // The registry manifest (the desktop's entries): a JSON file
            // with each entry's name, path, and `data` blob. Replaces the
            // `--entry` repetition for the desktop.
            "--registry" => match args.get(i + 1) {
                Some(v) => {
                    match host_shared::read_manifest(v) {
                        Ok(mut read) => entries.append(&mut read),
                        Err(e) => {
                            eprintln!("--registry: {e}");
                            std::process::exit(2);
                        }
                    }
                    i += 1;
                }
                _ => {
                    eprintln!("--registry takes a manifest path");
                    std::process::exit(2);
                }
            },
            "--now" => {
                let (b, s) = (args.get(i + 1), args.get(i + 2));
                match (b, s) {
                    (Some(b), Some(s)) => {
                        fake_now = Some((
                            b.parse().expect("--now takes a numeric base and step"),
                            s.parse().expect("--now takes a numeric base and step"),
                        ));
                        i += 2;
                    }
                    _ => {
                        eprintln!("--now takes a numeric base and step (milliseconds)");
                        std::process::exit(2);
                    }
                }
            }
            other => {
                if !other.starts_with('-') {
                    path = Some(other.to_string());
                }
            }
        }
        i += 1;
    }
    let path = match path {
        Some(p) => p,
        None => {
            eprintln!(
                "usage: host-tui [--dump] [--page] [--width <n>] [--entry name=path] [--registry <manifest.json>] [--click <id>] [--double-click <id>] [--close <handle>] [--now <base> <step>] <component.wasm>"
            );
            std::process::exit(2);
        }
    };

    let engine = Engine::default();
    let component = Component::from_file(&engine, &path).expect("failed to load component");

    let mut linker = Linker::new(&engine);
    App::add_to_linker::<_, HasSelf<_>>(&mut linker, |host| host)
        .expect("failed to link world imports");

    let mut host = Host::default();
    host.engine = engine.clone();
    host.linker = linker.clone();
    host.entries = entries;
    host.fake_now = fake_now;
    host.page = page;
    let mut store = Store::new(&engine, host);
    let app =
        App::instantiate(&mut store, &component, &linker).expect("failed to instantiate component");
    // The loop's handle on the component's refresh request.
    let wake = store.data().wake.clone();
    // A non-empty registry makes this host a multi-window host: the tile
    // rule and the windowing keys apply.
    let has_registry = !store.data().entries.is_empty();

    // The startup snapshot (the WIT bootstrap): the host builds its
    // retained tree from view. The app fetches its registry on first
    // view, so this precedes the injected events — a double-click on a
    // tile looks up the registry the first view fetched.
    let (nodes, _focus) = app.call_view(&mut store).expect("view() failed");
    let mut retained = Retained::from_view(nodes);
    let mut tree = build_tree(retained.nodes());

    // The injected events, in argument order, like a pointer and keyboard
    // would drive them. A close drops the window and tells the component
    // (it drops the handle and updates the count).
    for inj in &injected {
        match inj {
            Injected::Click(id) => {
                // A link activation is the host's (it opens the URL); the
                // component is never told (the WIT note).
                match link_href(&tree, *id) {
                    Some(href) => open_url(href),
                    None => {
                        app.call_on_click(&mut store, *id)
                            .expect("on-click() failed");
                    }
                }
            }
            Injected::DoubleClick(id) => {
                app.call_on_double_click(&mut store, *id)
                    .expect("on-double-click() failed");
            }
            Injected::Close(handle) => {
                let w = store.data_mut();
                w.windows.retain(|win| win.handle != *handle);
                app.call_on_window_close(&mut store, *handle)
                    .expect("on-window-close() failed");
            }
            Injected::Key(name) => {
                // Routes to the app, as the interactive forward does (the
                // window manager is the main component).
                app.call_on_key(&mut store, name).expect("on-key() failed");
            }
        }
    }
    // The events may have changed the component's state (a double-click
    // opens a window, a click changes a readout): re-query the full
    // snapshot. view is always the whole tree, so this stays correct; the
    // diff is an optimization the interactive loop uses instead.
    if !injected.is_empty() {
        let (nodes, _focus) = app.call_view(&mut store).expect("view() failed");
        retained = Retained::from_view(nodes);
        tree = build_tree(retained.nodes());
    }

    if dump {
        // Headless: render one frame into a memory buffer and print it.
        // `--width` sizes the buffer like a terminal of that width; by
        // default it fits the app whole and the windows' cascade. The image
        // state stays in its default (halfblocks) mode: a dump must not emit
        // a terminal graphics protocol, and the halfblocks path is the
        // byte-parity surface with the browser's dump.
        let data = store.data_mut();
        print!(
            "{}",
            dump_frame(&tree, &data.windows, width, has_registry, &mut data.image)
        );
        return;
    }

    // Interactive.
    enable_raw_mode().expect("failed to enable raw mode");
    let _guard = TerminalGuard;
    let mut stdout = stdout();
    execute!(stdout, EnterAlternateScreen).expect("failed to enter alt screen");
    let mut terminal =
        Terminal::new(CrosstermBackend::new(stdout)).expect("failed to create terminal");

    // The image draw mode: ask the terminal which graphics protocol it
    // supports (sixel, kitty, iterm2) and its font size, falling back to
    // halfblocks. The query writes to and reads from the terminal, so it
    // runs after the alt screen is entered and before the event loop reads
    // it. A dump never reaches here (it returns above in halfblocks mode).
    let picker = Picker::from_query_stdio().unwrap_or_else(|_| Picker::halfblocks());
    store.data_mut().image.mode = ImageMode::Protocol(picker);
    // The app area in pixels (the terminal's): the world's `viewport`. The
    // component clamps a drag or resize against it; it is refreshed on a
    // terminal resize.
    set_viewport(&mut store, &terminal);
    // The host's own mouse drives the component's pointer handlers (a title
    // bar drag, a grip resize, a close click). Mouse capture is on for the
    // whole loop and off on drop (the guard).
    let _ = execute!(io::stdout(), EnableMouseCapture);

    let poll = Duration::from_millis(50);
    // `retained` and `tree` are the startup snapshot above, as the loop
    // maintains them: content-only diffs applied in place, structural
    // diffs re-queried from `view` (the diff cannot carry id-less nodes).
    // The active surface: 0 = the app, 1.. = a window's z-order index,
    // derived from the focused target's owner (the ring is unified).
    let mut active = 0usize;
    let mut app_surf = Surface::default();
    // A tile just opened a window: focus its first focusable (so it is the
    // active surface) on the next re-seat, once its content is in the ring.
    let mut focus_newest_pending = false;
    // Whether the app's component was driven (a click, a double-click, a
    // forwarded key, or a tick) since the last `changes` call.
    let mut pending = false;
    // The active surface's activation, fired after the targets re-seat.
    let mut click_pending = false;
    let mut double_click_pending = false;
    let mut quit = false;
    // The host's copy of the focused input's buffer (the component owns the
    // field, per the WIT): re-synced from the active surface's tree each
    // iteration; only the keystrokes between syncs are local.
    let mut input_buf = String::new();
    // The tracked left-button press (id, owner, press pixel, press cell,
    // link/tile flags): a motion forwards while it is set, a release closes
    // it (a click on the same cell).
    let mut press: Option<(u32, u32, u32, u32, u16, u16, bool, bool)> = None;
    // The last synthesized click (id, time, cell): the double-click rule's
    // `last`. Updated on every click; a drag records nothing.
    let mut last_click: Option<(u32, u64, u16, u16)> = None;

    while !quit {
        // Read every pending event before acting on them.
        if event::poll(poll).expect("failed to poll events") {
            while event::poll(Duration::ZERO).expect("failed to poll events") {
                match event::read().expect("failed to read event") {
                    Event::Key(key) if key.kind == KeyEventKind::Press => {
                        let shift = key.modifiers.intersects(KeyModifiers::SHIFT);
                        let ctrl = key.modifiers.intersects(KeyModifiers::CONTROL);
                        let alt = key.modifiers.intersects(KeyModifiers::ALT);
                        // Whether the ring moved for this key: it decides the
                        // forward below (a moved ring consumes the tab).
                        let mut ring_moved = false;
                        // Whether an arrow nudged the window chrome (a
                        // synthesized pointer drag): it consumes the key.
                        let mut nudged = false;
                        // The app's ring target (the ring is unified),
                        // from the last re-seat: it decides what the key
                        // does (a 'q' typed into the input types; only
                        // outside it quits; a `grab`/`resize` cursor makes
                        // the arrows nudge the window).
                        let (
                            t_id,
                            t_is_input,
                            t_is_tile,
                            t_is_link,
                            t_is_picker,
                            _t_owner,
                            t_cursor,
                        ) = active_target(&mut store, &mut app_surf, active);
                        match key.code {
                            // An arrow on window chrome (a `grab` title bar,
                            // a `resize` grip) nudges it: a synthesized press
                            // at the target's top-left cell, a move by the
                            // key's delta, and a release. The delta is one
                            // cell (8px wide, 16px tall) times four with
                            // shift; the desktop does the move or resize in
                            // pixel space, so the window shifts by the delta
                            // in cells. The guard fails on a `pointer` close
                            // marker, a tile, or plain content, and the key
                            // falls through to the ring step below.
                            KeyCode::Up | KeyCode::Down | KeyCode::Left | KeyCode::Right
                                if matches!(t_cursor, WCursor::Grab | WCursor::Resize) =>
                            {
                                nudged = true;
                                let step: i32 = if shift { 4 } else { 1 };
                                let (sx, sy) = match key.code {
                                    KeyCode::Up => (0, -1),
                                    KeyCode::Down => (0, 1),
                                    KeyCode::Left => (-1, 0),
                                    KeyCode::Right => (1, 0),
                                    _ => unreachable!(),
                                };
                                // The press pixel and delta are computed
                                // before `active_app` borrows the store
                                // mutably. The press is the target's top-left
                                // cell, in app-area pixels; the move is the
                                // press plus the key's delta.
                                let (px, py, dx, dy) = {
                                    let windows = &store.data().windows;
                                    let mut out = (0u32, 0u32, 0i32, 0i32);
                                    if let Ok(size) = terminal.size() {
                                        let term = Rect::new(0, 0, size.width, size.height);
                                        if let Some((_, rect)) =
                                            target_rect(&tree, t_id, term, has_registry, windows)
                                        {
                                            if let Some((px, py)) =
                                                pointer_pixels(rect.x, rect.y, term)
                                            {
                                                out = (px, py, sx * 8 * step, sy * 16 * step);
                                            }
                                        }
                                    }
                                    out
                                };
                                let mx = (px as i32 + dx).max(0) as u32;
                                let my = (py as i32 + dy).max(0) as u32;
                                let (a, s) = active_app(&mut store, &app, 0);
                                a.call_on_pointer_down(&mut *s, t_id, px, py)
                                    .expect("on-pointer-down() failed");
                                a.call_on_pointer_move(&mut *s, mx, my)
                                    .expect("on-pointer-move() failed");
                                a.call_on_pointer_up(&mut *s, mx, my)
                                    .expect("on-pointer-up() failed");
                                mark_active_pending(&mut store, 0, &mut pending);
                            }
                            // An arrow on a focused picker steps its selection
                            // (wrapping) and fires `on-select`: the component
                            // commits the new option. The ring does not move
                            // (a tab does); if the selection opened a window the
                            // ring seats into it (as a tile double-click does);
                            // the key is consumed below.
                            KeyCode::Up | KeyCode::Down if t_is_picker => {
                                let new_index = {
                                    let atree = active_tree(&store, &tree, active);
                                    picker_state(atree, t_id).and_then(|(options, selected)| {
                                        let len = options.len() as u32;
                                        (len > 0).then(|| match key.code {
                                            KeyCode::Down => (selected + 1) % len,
                                            KeyCode::Up => {
                                                if selected == 0 {
                                                    len - 1
                                                } else {
                                                    selected - 1
                                                }
                                            }
                                            _ => unreachable!(),
                                        })
                                    })
                                };
                                if let Some(new_index) = new_index {
                                    let before = store.data().windows.len();
                                    let (a, s) = active_app(&mut store, &app, active);
                                    report_select(a, s, t_id, new_index);
                                    mark_active_pending(&mut store, active, &mut pending);
                                    if store.data().windows.len() > before {
                                        focus_newest_pending = true;
                                    }
                                }
                            }
                            // Move the focus ring to the previous/next
                            // focusable widget, wrapping within the
                            // focused stop's context (the main app, or the
                            // window or dialog that owns the stop) — the
                            // ring never crosses from one context to
                            // another. Tab and shift+tab move it as on the
                            // iced host; with no stops there is nothing to
                            // move, so the key falls through to the forward
                            // below. `active` follows the focused target's
                            // owner. A tab held with control is the
                            // window-switching chord, which the app owns, so
                            // it does not move the ring.
                            KeyCode::Up | KeyCode::Char('k') | KeyCode::BackTab => {
                                if !app_surf.targets.is_empty()
                                    && (!ctrl
                                        || matches!(key.code, KeyCode::Up | KeyCode::Char('k')))
                                {
                                    step_focus(&mut app_surf, true);
                                    derive_active(&store, &app_surf, &mut active);
                                    ring_moved = true;
                                }
                            }
                            KeyCode::Down
                            | KeyCode::Left
                            | KeyCode::Right
                            | KeyCode::Char('j')
                            | KeyCode::Tab => {
                                if !app_surf.targets.is_empty()
                                    && (!ctrl
                                        || matches!(
                                            key.code,
                                            KeyCode::Down
                                                | KeyCode::Left
                                                | KeyCode::Right
                                                | KeyCode::Char('j')
                                        ))
                                {
                                    step_focus(&mut app_surf, false);
                                    derive_active(&store, &app_surf, &mut active);
                                    ring_moved = true;
                                }
                            }
                            // Enter/space activates the focused widget: a
                            // picker commits its selection (`on-select`), a
                            // tile opens its entry (a synthesized
                            // double-activation, the host's input model has
                            // no double-click), a button is clicked, a link
                            // opens its URL (the host owns the opening), and
                            // enter on a focused input submits it (a space on
                            // it does not).
                            KeyCode::Enter | KeyCode::Char(' ') => {
                                if t_is_picker {
                                    // Commit the picker's current selection.
                                    let index = {
                                        let atree = active_tree(&store, &tree, active);
                                        picker_state(atree, t_id).map(|(_, selected)| selected)
                                    };
                                    if let Some(index) = index {
                                        let before = store.data().windows.len();
                                        let (a, s) = active_app(&mut store, &app, active);
                                        report_select(a, s, t_id, index);
                                        mark_active_pending(&mut store, active, &mut pending);
                                        // The selection opened a window: focus it
                                        // (so it is the active surface) on the next
                                        // re-seat, as a tile double-click does.
                                        if store.data().windows.len() > before {
                                            focus_newest_pending = true;
                                        }
                                    }
                                } else if t_is_tile {
                                    double_click_pending = true;
                                } else if t_is_link {
                                    if let Some(href) =
                                        link_href(active_tree(&store, &tree, active), t_id)
                                    {
                                        open_url(href);
                                    }
                                } else if t_is_input && key.code == KeyCode::Enter {
                                    // Enter on a focused input is a submit;
                                    // the buffer is as the component last
                                    // saw it through `on-text`.
                                    let (a, s) = active_app(&mut store, &app, active);
                                    report_input_submit(a, s, t_id);
                                    mark_active_pending(&mut store, active, &mut pending);
                                } else if !t_is_input {
                                    click_pending = true;
                                }
                            }
                            // The focused input's buffer: edited here,
                            // reported whole through `on-text`, and
                            // re-synced from the tree after the component
                            // answers.
                            KeyCode::Backspace => {
                                if t_is_input {
                                    input_buf.pop();
                                    let (a, s) = active_app(&mut store, &app, active);
                                    report_input(a, s, t_id, &input_buf);
                                    mark_active_pending(&mut store, active, &mut pending);
                                }
                            }
                            KeyCode::Char(c) => {
                                if t_is_input {
                                    input_buf.push(c);
                                    let (a, s) = active_app(&mut store, &app, active);
                                    report_input(a, s, t_id, &input_buf);
                                    mark_active_pending(&mut store, active, &mut pending);
                                } else if c == 'q' {
                                    quit = true;
                                }
                            }
                            // A key the ring does not own: forwarded to the
                            // component below (window management is the
                            // app's job).
                            _ => {}
                        }
                        // Forward the key to the component (`on-key`), unless
                        // a text input is focused (its keys go to `on-text`,
                        // per the WIT), a link consumed it (enter/space open
                        // the URL, the host's action), a picker consumed it
                        // (arrows step its selection, enter/space commit it),
                        // an arrow nudged the window chrome (it synthesized
                        // pointer events, not a key), a tab moved the ring, or
                        // the host is quitting.
                        // A tab held with control does not move the ring, so
                        // the window-switching chord reaches the app. It always
                        // routes to the main component: when it is a window
                        // manager (esc closes the frontmost; a tab with no
                        // stops raises it); on a standalone demo it is the demo
                        // itself. A component that manages no key-driven UI
                        // ignores it.
                        let consumed = t_is_input
                            || nudged
                            || (t_is_link
                                && matches!(key.code, KeyCode::Enter | KeyCode::Char(' ')))
                            || (t_is_picker
                                && matches!(
                                    key.code,
                                    KeyCode::Up
                                        | KeyCode::Down
                                        | KeyCode::Enter
                                        | KeyCode::Char(' ')
                                ))
                            || matches!(key.code, KeyCode::Tab | KeyCode::BackTab) && ring_moved;
                        let name = key_name(key.code, ctrl, alt, shift);
                        if !name.is_empty() && !consumed && !quit {
                            let (a, s) = active_app(&mut store, &app, 0);
                            a.call_on_key(s, &name).expect("on-key() failed");
                            pending = true;
                        }
                    }
                    // The host's own mouse drives the component's pointer
                    // handlers: a title-bar drag, a grip resize, a close
                    // click. The cell is the terminal's (the hit-test and the
                    // pointer pixels are in that space).
                    Event::Mouse(ev) => {
                        if let Ok(size) = terminal.size() {
                            handle_mouse(
                                &mut store,
                                &app,
                                &mut app_surf,
                                &mut active,
                                &tree,
                                has_registry,
                                &mut press,
                                &mut last_click,
                                &mut focus_newest_pending,
                                &mut pending,
                                Rect::new(0, 0, size.width, size.height),
                                ev,
                            );
                        }
                    }
                    // A terminal resize: grow the buffer and refresh the
                    // viewport (the component clamps a drag or resize against
                    // it).
                    Event::Resize(w, h) => {
                        let _ = terminal.resize(Rect::new(0, 0, w, h));
                        set_viewport(&mut store, &terminal);
                    }
                    _ => {}
                }
            }
        }

        // The components' refresh requests (0 = never): wake when the
        // period has elapsed; each `schedule` call restarts it.
        let now = now_ms();
        {
            let mut w = wake.lock().unwrap();
            if w.rate_ms > 0 && now >= w.last_wake_ms + w.rate_ms {
                w.last_wake_ms = now;
                app.call_on_tick(&mut store).expect("on-tick() failed");
                pending = true;
            }
        }
        for win in store.data_mut().windows.iter_mut() {
            let mut w = win.wake.lock().unwrap();
            if w.rate_ms > 0 && now >= w.last_wake_ms + w.rate_ms {
                w.last_wake_ms = now;
                win.app
                    .call_on_tick(&mut win.store)
                    .expect("on-tick() failed");
                win.pending = true;
            }
        }

        // Fire the pending activations (a key-driven click on a button, a
        // key-driven double-click on a tile) before the refresh: the ring is
        // on the target the key handler saw, and a close or open the
        // activation drives is in the tree the re-seat below sees.
        {
            let (n, t_id, t_is_input, t_is_tile, t_is_link) = {
                let surf = active_surface(&mut store, &mut app_surf, active);
                (
                    surf.targets.len(),
                    surf.targets.get(surf.focus_idx).map(|t| t.id).unwrap_or(0),
                    surf.targets
                        .get(surf.focus_idx)
                        .map(|t| t.is_input)
                        .unwrap_or(false),
                    surf.targets
                        .get(surf.focus_idx)
                        .map(|t| t.is_tile)
                        .unwrap_or(false),
                    surf.targets
                        .get(surf.focus_idx)
                        .map(|t| t.is_link)
                        .unwrap_or(false),
                )
            };
            if n == 0 {
                click_pending = false;
                double_click_pending = false;
            } else {
                if click_pending {
                    click_pending = false;
                    // An input has no activation (a link's is the host's
                    // URL opening); only a button is clicked.
                    if !t_is_input && !t_is_link {
                        let (a, s) = active_app(&mut store, &app, active);
                        a.call_on_click(s, t_id).expect("on-click() failed");
                        mark_active_pending(&mut store, active, &mut pending);
                    }
                }
                if double_click_pending {
                    double_click_pending = false;
                    if t_is_tile {
                        let before = store.data().windows.len();
                        app.call_on_double_click(&mut store, t_id)
                            .expect("on-double-click() failed");
                        pending = true;
                        // The tile's entry opened a window: focus it (so it
                        // is the active surface) on the next re-seat, once
                        // its content is in the ring.
                        if store.data().windows.len() > before {
                            focus_newest_pending = true;
                        }
                    }
                }
            }
        }

        // Refresh the retained trees when the components report a change
        // (an empty diff skips the rebuild). A content-only diff is applied
        // in place; a structural one re-queries `view` (the diff cannot
        // carry id-less nodes, so the snapshot is the source of truth).
        if pending {
            pending = false;
            let mutations = app.call_changes(&mut store).expect("changes() failed");
            if !mutations.is_empty() {
                if retained.is_content_only(&mutations) {
                    retained.apply(&mutations);
                } else {
                    let (nodes, _focus) = app.call_view(&mut store).expect("view() failed");
                    retained = Retained::from_view(nodes);
                }
                tree = build_tree(retained.nodes());
            }
        }
        for win in store.data_mut().windows.iter_mut() {
            if win.pending {
                win.pending = false;
                let mutations = win
                    .app
                    .call_changes(&mut win.store)
                    .expect("changes() failed");
                if !mutations.is_empty() {
                    if win.retained.is_content_only(&mutations) {
                        win.retained.apply(&mutations);
                    } else {
                        let (nodes, _focus) =
                            win.app.call_view(&mut win.store).expect("view() failed");
                        win.retained = Retained::from_view(nodes);
                    }
                    win.tree = build_tree(win.retained.nodes());
                }
            }
        }

        // Re-seat the app's ring (a rebuilt tree moves its widgets, and a
        // window that just opened has its content inlined), and re-derive
        // `active` from the focused target's owner.
        let pre_ctx = focused_context(&app_surf);
        reseat_active(&mut store, &tree, has_registry, &mut active, &mut app_surf);
        // A window the ring was in closed this pass: the wrap above left the
        // ring on an arbitrary stop; the opener (the stop focused when that
        // window opened) takes it back if it is still a target.
        reseat_opener_if_stale(&mut store, &mut active, &mut app_surf, pre_ctx);
        // A tile opened a window this pass: now that its content is in the
        // ring, focus its first focusable (so it is the active surface).
        if focus_newest_pending {
            focus_newest_pending = false;
            let focused = {
                let wins = &store.data().windows;
                focus_newest_window(&mut app_surf, wins)
            };
            if focused {
                derive_active(&store, &app_surf, &mut active);
            }
        }
        // Re-sync the focused input from the refreshed tree: the component
        // may have transformed the text the key handler reported.
        {
            let (t_id, t_is_input) = {
                let surf = active_surface(&mut store, &mut app_surf, active);
                (
                    surf.targets.get(surf.focus_idx).map(|t| t.id).unwrap_or(0),
                    surf.targets
                        .get(surf.focus_idx)
                        .map(|t| t.is_input)
                        .unwrap_or(false),
                )
            };
            if t_is_input {
                if let Some(content) = input_content(active_tree(&store, &tree, active), t_id) {
                    input_buf = content.to_string();
                }
            }
        }

        let mut pickers = None;
        let _ = terminal
            .draw(|f| {
                let data = store.data_mut();
                draw(
                    f,
                    &tree,
                    app_surf.focus,
                    &data.windows,
                    active,
                    has_registry,
                    &mut data.image,
                    true,
                    &mut pickers,
                )
            })
            .expect("failed to draw");
    }

    let _ = terminal.show_cursor().expect("failed to show cursor");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_names_match_the_iced_host() {
        assert_eq!(key_name(KeyCode::Esc, false, false, false), "Escape");
        assert_eq!(key_name(KeyCode::Enter, false, false, false), "Enter");
        assert_eq!(key_name(KeyCode::Tab, false, false, false), "Tab");
        // crossterm reports shift+tab as `BackTab`; the shift is in the name.
        assert_eq!(key_name(KeyCode::BackTab, false, false, true), "Shift+Tab");
        assert_eq!(key_name(KeyCode::Char('a'), false, false, false), "a");
        assert_eq!(key_name(KeyCode::Char('a'), false, false, true), "A");
        assert_eq!(key_name(KeyCode::F(13), false, false, false), "");
        // The window-switching chords: the modifiers prefix the tab.
        assert_eq!(key_name(KeyCode::Tab, true, true, false), "Control+Alt+Tab");
        assert_eq!(
            key_name(KeyCode::BackTab, true, true, true),
            "Control+Alt+Shift+Tab"
        );
    }
}
