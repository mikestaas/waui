//! The browser TUI host: the same renderer and focus ring as the native
//! binary (the crate's library), drawn to an xterm.js terminal through a
//! hand-rolled SGR backend (no crossterm). The component is precompiled
//! natively for pulley32 (the `host-precompile` tool) and deserialized here
//! to run on the Pulley interpreter — Cranelift JIT is unavailable in wasm
//! (no executable memory), so the browser never compiles: it only
//! interprets.
//!
//! The page owns the xterm.js terminal (`window.term`); `run` reads it,
//! deserializes the component, and wires the keyboard. `key` and `tick`
//! drive it; `dump` is the headless byte-parity surface (it renders a frame
//! to text, independent of the live terminal, so the Node selftest can
//! compare it against the native `host-tui --dump`).

use std::cell::{Cell, RefCell};
use std::io;
use std::sync::{Arc, Mutex};

use js_sys::{Array, Function, Object, Reflect};
use ratatui::backend::{Backend, ClearType, WindowSize};
use ratatui::buffer::{Cell as RatatuiCell, CellWidth};
use ratatui::layout::{Position, Rect, Size};
use ratatui::style::{Color, Modifier, Style};
use ratatui::Terminal;
use wasm_bindgen::prelude::*;

use host_shared::waui::ui::widget::Cursor as WCursor;
use host_shared::{build_tree, App, Retained, Tree};
use wasmtime::component::*;
use wasmtime::{Engine, Store};

use crate::{
    active_app, active_surface, active_target, active_tree, derive_active, draw, dropdown_rect,
    dump_frame, focus_newest_window, focused_context, hit_test, input_content, is_double_click,
    link_href, mark_active_pending, now_ms, open_url, owner_index, picker_state, pointer_pixels,
    report_input, report_input_submit, report_select, reseat, reseat_active,
    reseat_opener_if_stale, step_focus, target_rect, viewport_size, Host, ImageMode, PickerCapture,
    Surface, Wake,
};

// --------------------------------------------------------------------------
// The xterm.js backend
// --------------------------------------------------------------------------

/// An xterm.js `Terminal`, reached through `window.term`.
///
/// The backend is a dumb printer: ratatui's `Terminal` owns the double
/// buffer and hands over only the changed cells, in row-major order. The
/// backend moves the cursor (CUP) when a cell is not adjacent to the last
/// one written, resets and re-sets SGR when the style changes, and prints
/// the symbol. Everything is written in one `term.write` per pass.
#[derive(Debug)]
struct XtermBackend {
    term: Object,
    /// Last size read from xterm. `size()` refreshes it on every call
    /// (`Terminal::autoresize` calls it on each draw).
    size: Cell<Size>,
    /// The terminal cursor position as tracked by the backend.
    cursor: Position,
    /// Where the next character will land. `None` forces a CUP before the
    /// next write.
    pen: Option<Position>,
    /// The SGR style in effect on the terminal (what the last reset+set
    /// sequence produced).
    active_style: Style,
}

impl XtermBackend {
    fn new(term: Object, cols: u16, rows: u16) -> Self {
        XtermBackend {
            term,
            size: Cell::new(Size {
                width: cols,
                height: rows,
            }),
            cursor: Position { x: 0, y: 0 },
            pen: Some(Position { x: 0, y: 0 }),
            active_style: Style::default(),
        }
    }

    fn write(&self, text: &str) {
        let f = match Reflect::get(&self.term, &JsValue::from_str("write")) {
            Ok(f) => f,
            Err(_) => return,
        };
        let f: Function = f.unchecked_into();
        let args = Array::from_iter([JsValue::from_str(text)]);
        let _ = Reflect::apply(&f, &self.term, &args);
    }

    /// Read the live size from xterm and cache it.
    fn read_size(&self) -> Size {
        let cols = Reflect::get(&self.term, &JsValue::from_str("cols"))
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(self.size.get().width as f64) as u16;
        let rows = Reflect::get(&self.term, &JsValue::from_str("rows"))
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(self.size.get().height as f64) as u16;
        let size = Size {
            width: cols,
            height: rows,
        };
        self.size.set(size);
        size
    }
}

/// A cell's fields as an absolute `Style` (a cell stores `Color` with
/// `Reset` for "unset", while `Style` uses `Option<Color>`).
fn style_from_cell(cell: &RatatuiCell) -> Style {
    fn opt(c: Color) -> Option<Color> {
        (c != Color::Reset).then_some(c)
    }
    Style {
        fg: opt(cell.fg),
        bg: opt(cell.bg),
        underline_color: opt(cell.underline_color),
        add_modifier: cell.modifier,
        sub_modifier: Modifier::empty(),
    }
}

/// SGR for a color in the given class: 38 (fg), 48 (bg), 58 (underline).
fn sgr_color(c: Color, class: u16) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("{class};2;{r};{g};{b}"),
        Color::Indexed(n) => format!("{class};5;{n}"),
        Color::Black => format!("{}", class - 8),
        Color::Red => format!("{}", class - 7),
        Color::Green => format!("{}", class - 6),
        Color::Yellow => format!("{}", class - 5),
        Color::Blue => format!("{}", class - 4),
        Color::Magenta => format!("{}", class - 3),
        Color::Cyan => format!("{}", class - 2),
        Color::Gray => format!("{}", class - 1),
        Color::DarkGray => format!("{class};0"),
        Color::LightRed => format!("{class};1"),
        Color::LightGreen => format!("{class};2"),
        Color::LightYellow => format!("{class};3"),
        Color::LightBlue => format!("{class};4"),
        Color::LightMagenta => format!("{class};5"),
        Color::LightCyan => format!("{class};6"),
        Color::White => format!("{class};7"),
        Color::Reset => "0".to_string(),
    }
}

/// Emit a full style: reset, then color and modifiers.
fn emit_style(out: &mut String, style: &Style) {
    out.push_str("\x1b[0m");
    if let Some(fg) = style.fg {
        out.push_str(&format!("\x1b[{}m", sgr_color(fg, 38)));
    }
    if let Some(bg) = style.bg {
        out.push_str(&format!("\x1b[{}m", sgr_color(bg, 48)));
    }
    if style.add_modifier.contains(Modifier::UNDERLINED) {
        // 16-color underline has no SGR code; only 256/truecolor do.
        if let Some(uc) = style.underline_color {
            if !matches!(uc, Color::Reset) {
                out.push_str(&format!("\x1b[{}m", sgr_color(uc, 58)));
            }
        }
        out.push_str("\x1b[4m");
    }
    for (bit, code) in [
        (Modifier::BOLD, "1"),
        (Modifier::DIM, "2"),
        (Modifier::ITALIC, "3"),
        (Modifier::SLOW_BLINK, "5"),
        (Modifier::RAPID_BLINK, "6"),
        (Modifier::REVERSED, "7"),
        (Modifier::HIDDEN, "8"),
        (Modifier::CROSSED_OUT, "9"),
    ] {
        if style.add_modifier.contains(bit) {
            out.push_str(&format!("\x1b[{code}m"));
        }
    }
}

impl Backend for XtermBackend {
    type Error = io::Error;

    fn draw<'a, I>(&mut self, content: I) -> io::Result<()>
    where
        I: Iterator<Item = (u16, u16, &'a RatatuiCell)>,
    {
        let mut out = String::new();
        for (x, y, cell) in content {
            let symbol = cell.symbol();
            let width = cell.cell_width().max(1);
            let style = style_from_cell(cell);

            if self.pen != Some(Position { x, y }) {
                out.push_str(&format!("\x1b[{};{}H", y + 1, x + 1));
            }
            if style != self.active_style {
                emit_style(&mut out, &style);
                self.active_style = style;
            }
            out.push_str(symbol);

            if symbol.contains('\x1b') {
                // A protocol sequence (a sixel image) moves the terminal
                // cursor by its own rules (a sixel leaves it below the
                // image), which the pen cannot track: invalidate it, so
                // the next cell writes from an absolute CUP.
                self.pen = None;
                self.cursor = Position { x, y };
            } else {
                // Writing into the last column wraps the pen to the next row.
                let pen = if x.saturating_add(width) >= self.size.get().width {
                    Position {
                        x: 0,
                        y: y.saturating_add(1),
                    }
                } else {
                    Position { x: x + width, y }
                };
                self.pen = Some(pen);
                self.cursor = pen;
            }
        }
        if !out.is_empty() {
            self.write(&out);
        }
        Ok(())
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        self.write("\x1b[?25l");
        Ok(())
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        self.write("\x1b[?25h");
        Ok(())
    }

    fn get_cursor_position(&mut self) -> io::Result<Position> {
        Ok(self.cursor)
    }

    fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        let p = position.into();
        self.write(&format!("\x1b[{};{}H", p.y + 1, p.x + 1));
        self.pen = Some(p);
        self.cursor = p;
        Ok(())
    }

    fn clear(&mut self) -> io::Result<()> {
        self.write("\x1b[2J\x1b[H");
        self.pen = Some(Position { x: 0, y: 0 });
        self.cursor = Position { x: 0, y: 0 };
        Ok(())
    }

    fn clear_region(&mut self, clear_type: ClearType) -> io::Result<()> {
        let seq = match clear_type {
            ClearType::All => "\x1b[2J\x1b[H",
            ClearType::AfterCursor => "\x1b[J",
            ClearType::BeforeCursor => "\x1b[1J",
            ClearType::CurrentLine => "\x1b[2K",
            ClearType::UntilNewLine => "\x1b[K",
        };
        self.write(seq);
        if matches!(clear_type, ClearType::All) {
            self.pen = Some(Position { x: 0, y: 0 });
            self.cursor = Position { x: 0, y: 0 };
        }
        Ok(())
    }

    fn size(&self) -> io::Result<Size> {
        Ok(self.read_size())
    }

    fn window_size(&mut self) -> io::Result<WindowSize> {
        let size = self.read_size();
        // xterm.js does not expose its pixel size through a stable API.
        Ok(WindowSize {
            columns_rows: size,
            pixels: Size {
                width: 0,
                height: 0,
            },
        })
    }

    fn flush(&mut self) -> io::Result<()> {
        // Writes go straight to xterm; nothing is buffered here.
        Ok(())
    }
}

// --------------------------------------------------------------------------
// The host
// --------------------------------------------------------------------------

/// The browser host's state: the component (its store, app, retained tree),
/// the live xterm terminal, and the interactive loop's local state.
struct WebHost {
    store: Store<Host>,
    app: App,
    retained: Retained,
    tree: Tree,
    wake: Arc<Mutex<Wake>>,
    has_registry: bool,
    terminal: Option<Terminal<XtermBackend>>,
    /// The active surface: 0 = the app, 1.. = a window's z-order index,
    /// derived from the focused target's owner (the ring is unified).
    active: usize,
    app_surf: Surface,
    /// A tile just opened a window: focus its first focusable (so it is the
    /// active surface) on the next re-seat, once its content is in the ring.
    focus_newest_pending: bool,
    /// Whether the app's component was driven since the last `changes`.
    pending: bool,
    click_pending: bool,
    double_click_pending: bool,
    /// The focused input's buffer (the component owns the field, per the
    /// WIT): re-synced from the active surface's tree each pass.
    input_buf: String,
    /// The tracked left-button press (id, owner, press pixel, press cell,
    /// whether the node is a link, whether it is a tile): a motion forwards
    /// while it is set, a release closes it (a click on the same cell).
    press: Option<(u32, u32, u32, u32, u16, u16, bool, bool)>,
    /// The focused picker's dropdown (its rect and options), captured during
    /// the last draw: a click within its box selects the option under the
    /// cursor (the dropdown is a host overlay, not in the tree).
    dropdown: Option<PickerCapture>,
    /// A press within the focused picker's dropdown (cell, option index): a
    /// release on the same cell commits the selection.
    dropdown_press: Option<(u16, u16, u32)>,
    /// The last synthesized click (id, time, cell): the double-click rule's
    /// `last`. Updated on every click; a drag (a release off the cell)
    /// records nothing.
    last_click: Option<(u32, u64, u16, u16)>,
}

// A web page is single-threaded, so a thread-local is a plain global. It
// sidesteps the `Send`/`Sync` bounds a `static OnceLock<Mutex<_>>` would
// require of the wasmtime `Store`/`App`.
thread_local! {
    static HOST: RefCell<Option<WebHost>> = const { RefCell::new(None) };
    /// The live host's component map, as a handle the page's
    /// `components-add` export writes through (the map itself lives in the
    /// host's store data; this is a clone of its arc).
    static COMPONENTS: RefCell<Option<Arc<Mutex<std::collections::BTreeMap<String, Vec<u8>>>>>> =
        const { RefCell::new(None) };
}

/// Run `f` with the live host, if `run` has been called.
fn with_host<R>(f: impl FnOnce(&mut WebHost) -> R) -> Option<R> {
    HOST.with(|h| {
        let mut slot = h.borrow_mut();
        let host = slot.as_mut()?;
        Some(f(host))
    })
}

/// The live xterm terminal, read from `window.term`.
fn open_terminal() -> Result<Terminal<XtermBackend>, String> {
    let window = web_sys::window().ok_or_else(|| "no window".to_string())?;
    let term = Reflect::get(&window.into(), &JsValue::from_str("term"))
        .map_err(|e| format!("no window.term: {e:?}"))?;
    let term: Object = term.unchecked_into();
    let cols = Reflect::get(&term, &JsValue::from_str("cols"))
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(80.0) as u16;
    let rows = Reflect::get(&term, &JsValue::from_str("rows"))
        .ok()
        .and_then(|v| v.as_f64())
        .unwrap_or(24.0) as u16;
    let backend = XtermBackend::new(term, cols, rows);
    Terminal::new(backend).map_err(|e| format!("terminal: {e}"))
}

/// The key names `handle_key` matches, from xterm's `onKey` write-string.
/// xterm reports the bytes the key writes to a terminal (`"\r"` for enter,
/// `"\u001b[B"` for down-arrow, `"\u001b[Z"` for shift+tab); the native host
/// gets the same keys parsed into names by crossterm, so the web host parses
/// them the same way here.
fn key_name(key: &str) -> &str {
    match key {
        "\r" => "Enter",
        "\u{1b}" => "Escape",
        "\u{1b}[A" => "ArrowUp",
        "\u{1b}[B" => "ArrowDown",
        "\u{1b}[C" => "ArrowRight",
        "\u{1b}[D" => "ArrowLeft",
        // A modified arrow: xterm writes the CSI modifier form (`1;2` is
        // shift: the mask is the base 1 plus the modifier bits). Map it back
        // to the base arrow name; the modifier state comes from `domEvent`,
        // so `handle_key` takes the larger step. Without this a shift+arrow
        // falls through as its raw bytes and never matches the arrow arms.
        "\u{1b}[1;2A" => "ArrowUp",
        "\u{1b}[1;2B" => "ArrowDown",
        "\u{1b}[1;2C" => "ArrowRight",
        "\u{1b}[1;2D" => "ArrowLeft",
        "\t" => "Tab",
        "\u{1b}[Z" => "Shift+Tab",
        "\u{7f}" => "Backspace",
        other => other,
    }
}

/// The world's `on-key` name for a key: the base name with its modifiers
/// prefixed in the order Control, Alt, Shift, joined with `+`. A key whose
/// name already carries its shift (`Shift+Tab`) or a character key (upper
/// case) does not prefix the shift key again.
fn compose(base: &str, ctrl: bool, alt: bool, shift: bool) -> String {
    let shift_in_name = base == "Shift+Tab" || base.chars().count() == 1;
    let shift_prefix = shift && !shift_in_name;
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
    if shift_prefix {
        if !prefix.is_empty() {
            prefix.push('+');
        }
        prefix.push_str("Shift");
    }
    if prefix.is_empty() {
        base.to_string()
    } else {
        format!("{prefix}+{base}")
    }
}

/// One SGR mouse sequence from xterm's `onData` (`\x1b[<code;col;row M|m`,
/// 1-based coordinates; the `M`/`m` is press/motion vs release), if the data
/// is exactly one: the button state and the 0-based cell. Keys reach the
/// host through `onKey`; the mouse reaches it only through this (the page
/// enables xterm's SGR mouse reporting, which routes it here).
fn sgr_mouse(data: &str) -> Option<(bool, bool, bool, u16, u16)> {
    let rest = data.strip_prefix("\x1b[<")?;
    let (params, is_release_seq) = match rest.as_bytes().last()? {
        b'm' => (&rest[..rest.len() - 1], true),
        b'M' => (&rest[..rest.len() - 1], false),
        _ => return None,
    };
    let mut parts = params.split(';');
    let code = parts.next()?.parse::<u32>().ok()?;
    let col = parts.next()?.parse::<u16>().ok()?;
    let row = parts.next()?.parse::<u16>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    let button = code & 3;
    let is_press = !is_release_seq && button == 0 && (code & 32) == 0 && (code & 64) == 0;
    let is_motion = !is_release_seq && button == 0 && (code & 32) != 0 && (code & 64) == 0;
    // A release is the same button as the press (a left release is code 0,
    // not 3): it is distinguished from press and motion by the `m`.
    let is_release = is_release_seq && button == 0 && (code & 32) == 0;
    Some((
        is_press,
        is_motion,
        is_release,
        col.saturating_sub(1),
        row.saturating_sub(1),
    ))
}

impl WebHost {
    /// The page's 50ms tick: wake the components whose refresh period has
    /// elapsed, apply the diffs, re-seat, fire activations, and redraw.
    fn tick(&mut self) {
        let now = now_ms();
        {
            let mut w = self.wake.lock().unwrap();
            if w.rate_ms > 0 && now >= w.last_wake_ms + w.rate_ms {
                w.last_wake_ms = now;
                self.app
                    .call_on_tick(&mut self.store)
                    .expect("on-tick() failed");
                self.pending = true;
            }
        }
        for win in self.store.data_mut().windows.iter_mut() {
            let mut w = win.wake.lock().unwrap();
            if w.rate_ms > 0 && now >= w.last_wake_ms + w.rate_ms {
                w.last_wake_ms = now;
                win.app
                    .call_on_tick(&mut win.store)
                    .expect("on-tick() failed");
                win.pending = true;
            }
        }
        self.run_pipeline();
    }

    /// One key (a key name, and the modifier states): mutate the focus ring,
    /// the input buffer, and the windows, then run the pipeline and redraw.
    fn handle_key(&mut self, key: &str, ctrl: bool, alt: bool, shift: bool) {
        // Whether the ring moved for this key: it decides the forward below
        // (a moved ring consumes the tab).
        let mut ring_moved = false;
        // Whether an arrow nudged the window chrome (a synthesized pointer
        // drag): it consumes the key.
        let mut nudged = false;
        // The app's ring target (the ring is unified), from the last
        // re-seat: it decides what the key does (a 'q' typed into the input
        // types; outside it a page has no action for it; a `grab`/`resize`
        // cursor makes the arrows nudge the window).
        let (t_id, t_is_input, t_is_tile, t_is_link, t_is_picker, _t_owner, t_cursor) =
            active_target(&mut self.store, &mut self.app_surf, self.active);
        match key {
            // An arrow on window chrome (a `grab` title bar, a `resize`
            // grip) nudges it: a synthesized press at the target's top-left
            // cell, a move by the key's delta, and a release. The delta is
            // one cell (8px wide, 16px tall) times four with shift; the
            // desktop does the move or resize in pixel space, so the window
            // shifts by the delta in cells. The guard fails on a `pointer`
            // close marker, a tile, or plain content, and the key falls
            // through to the ring step below.
            "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight"
                if matches!(t_cursor, WCursor::Grab | WCursor::Resize) =>
            {
                nudged = true;
                let step: i32 = if shift { 4 } else { 1 };
                let (sx, sy) = match key {
                    "ArrowUp" => (0, -1),
                    "ArrowDown" => (0, 1),
                    "ArrowLeft" => (-1, 0),
                    "ArrowRight" => (1, 0),
                    _ => unreachable!(),
                };
                // The press pixel and delta are computed before the mutable
                // borrow below. The press is the target's top-left cell, in
                // app-area pixels; the move is the press plus the key's
                // delta.
                let (px, py, dx, dy) = {
                    let windows = &self.store.data().windows;
                    let mut out = (0u32, 0u32, 0i32, 0i32);
                    if let Some(terminal) = self.terminal.as_ref() {
                        if let Ok(size) = terminal.size() {
                            let term = Rect::new(0, 0, size.width, size.height);
                            if let Some((_, rect)) =
                                target_rect(&self.tree, t_id, term, self.has_registry, windows)
                            {
                                if let Some((px, py)) = pointer_pixels(rect.x, rect.y, term) {
                                    out = (px, py, sx * 8 * step, sy * 16 * step);
                                }
                            }
                        }
                    }
                    out
                };
                let mx = (px as i32 + dx).max(0) as u32;
                let my = (py as i32 + dy).max(0) as u32;
                let (a, s) = active_app(&mut self.store, &self.app, 0);
                a.call_on_pointer_down(&mut *s, t_id, px, py)
                    .expect("on-pointer-down() failed");
                a.call_on_pointer_move(&mut *s, mx, my)
                    .expect("on-pointer-move() failed");
                a.call_on_pointer_up(&mut *s, mx, my)
                    .expect("on-pointer-up() failed");
                mark_active_pending(&mut self.store, 0, &mut self.pending);
            }
            // An arrow on a focused picker steps its selection (wrapping) and
            // fires `on-select`: the component commits the new option. The ring
            // does not move (a tab does); if the selection opened a window the
            // ring seats into it (as a tile double-click does); the key is
            // consumed below.
            "ArrowUp" | "ArrowDown" if t_is_picker => {
                let new_index = {
                    let atree = active_tree(&self.store, &self.tree, self.active);
                    picker_state(atree, t_id).and_then(|(options, selected)| {
                        let len = options.len() as u32;
                        (len > 0).then(|| match key {
                            "ArrowDown" => (selected + 1) % len,
                            "ArrowUp" => {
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
                    let before = self.store.data().windows.len();
                    let (a, s) = active_app(&mut self.store, &self.app, self.active);
                    report_select(a, s, t_id, new_index);
                    mark_active_pending(&mut self.store, self.active, &mut self.pending);
                    if self.store.data().windows.len() > before {
                        self.focus_newest_pending = true;
                    }
                }
            }
            // Move the focus ring to the previous/next focusable widget
            // (wrapping). Tab and shift+tab move it as on the iced host;
            // with no stops there is nothing to move, so the key falls
            // through to the forward below. The ring is unified (the
            // app's), so it spans the app and every open window; `active`
            // follows the focused target's owner. A tab held with control
            // is the window-switching chord, which the app owns, so it does
            // not move the ring.
            "ArrowUp" | "k" | "Shift+Tab" => {
                if !self.app_surf.targets.is_empty() && (!ctrl || !matches!(key, "Shift+Tab")) {
                    step_focus(&mut self.app_surf, true);
                    derive_active(&self.store, &self.app_surf, &mut self.active);
                    ring_moved = true;
                }
            }
            "ArrowDown" | "ArrowLeft" | "ArrowRight" | "j" | "Tab" => {
                if !self.app_surf.targets.is_empty() && (!ctrl || !matches!(key, "Tab")) {
                    step_focus(&mut self.app_surf, false);
                    derive_active(&self.store, &self.app_surf, &mut self.active);
                    ring_moved = true;
                }
            }
            // Enter/space activates the focused widget: a picker commits its
            // selection (`on-select`), a tile opens its entry (a synthesized
            // double-activation, the host's input model has no double-click),
            // a button is clicked, a link opens its URL (the host owns the
            // opening), and enter on a focused input submits it (a space on it
            // does not).
            "Enter" | " " => {
                if t_is_picker {
                    // Commit the picker's current selection.
                    let index = {
                        let atree = active_tree(&self.store, &self.tree, self.active);
                        picker_state(atree, t_id).map(|(_, selected)| selected)
                    };
                    if let Some(index) = index {
                        let before = self.store.data().windows.len();
                        let (a, s) = active_app(&mut self.store, &self.app, self.active);
                        report_select(a, s, t_id, index);
                        mark_active_pending(&mut self.store, self.active, &mut self.pending);
                        // The selection opened a window: focus it (so it is the
                        // active surface) on the next re-seat, as a tile
                        // double-click does.
                        if self.store.data().windows.len() > before {
                            self.focus_newest_pending = true;
                        }
                    }
                } else if t_is_tile {
                    self.double_click_pending = true;
                } else if t_is_link {
                    if let Some(href) =
                        link_href(active_tree(&self.store, &self.tree, self.active), t_id)
                    {
                        open_url(href);
                    }
                } else if t_is_input && key == "Enter" {
                    // Enter on a focused input is a submit; the buffer is as
                    // the component last saw it through `on-text`.
                    let (a, s) = active_app(&mut self.store, &self.app, self.active);
                    report_input_submit(a, s, t_id);
                    mark_active_pending(&mut self.store, self.active, &mut self.pending);
                } else if !t_is_input {
                    self.click_pending = true;
                }
            }
            // The focused input's buffer: edited here, reported whole through
            // `on-text`, and re-synced from the tree after the component
            // answers.
            "Backspace" => {
                if t_is_input {
                    self.input_buf.pop();
                    let (a, s) = active_app(&mut self.store, &self.app, self.active);
                    report_input(a, s, t_id, &self.input_buf);
                    mark_active_pending(&mut self.store, self.active, &mut self.pending);
                }
            }
            // A printable key: typed into the focused input. Outside it, 'q'
            // is a host key (quit on the native host); a page cannot quit,
            // so it has no action (consumed below, not forwarded).
            _ if key.len() == 1 => {
                if t_is_input {
                    if let Some(c) = key.chars().next() {
                        self.input_buf.push(c);
                    }
                    let (a, s) = active_app(&mut self.store, &self.app, self.active);
                    report_input(a, s, t_id, &self.input_buf);
                    mark_active_pending(&mut self.store, self.active, &mut self.pending);
                }
            }
            // A key the ring does not own: forwarded to the component below
            // (window management is the app's job).
            _ => {}
        }
        // Forward the key to the component (`on-key`), unless a text input is
        // focused (its keys go to `on-text`, per the WIT), a link consumed
        // it (enter/space open the URL, the host's action), an arrow nudged
        // the window chrome (it synthesized pointer events, not a key), a
        // tab moved the ring, or 'q' (a host key, quit on the native host;
        // no action on a page). A tab held with control does not move the
        // ring, so the
        // window-switching chord reaches the app. It always routes to the
        // main component: the window manager on a multi-window host (esc
        // closes the frontmost; a tab with no stops raises it), the demo
        // itself standalone. A component that manages no key-driven UI
        // ignores it.
        let consumed = t_is_input
            || nudged
            || (t_is_link && (key == "Enter" || key == " "))
            || (t_is_picker
                && (key == "ArrowUp" || key == "ArrowDown" || key == "Enter" || key == " "))
            || key == "q"
            || (key == "Tab" || key == "Shift+Tab") && ring_moved;
        if !consumed {
            let name = compose(key, ctrl, alt, shift);
            let (a, s) = active_app(&mut self.store, &self.app, 0);
            a.call_on_key(s, &name).expect("on-key() failed");
            self.pending = true;
        }
        self.run_pipeline();
    }

    /// One left-button mouse event (a press, a motion, or a release, and the
    /// cell): drive the component's pointer handlers, mirroring the iced
    /// host. A press hit-tests the cell to the deepest id'd node and opens a
    /// press on its surface (the app, or the window whose content slot holds
    /// the node); a motion forwards while a press is tracked, to the same
    /// surface; a release closes it (a click on the same cell). A click on a
    /// link opens its URL (the host's action, the component is not told); a
    /// double-click on a tile opens its entry. After an event that drove the
    /// component, the pipeline runs.
    fn handle_mouse(
        &mut self,
        is_press: bool,
        is_motion: bool,
        is_release: bool,
        col: u16,
        row: u16,
    ) {
        let Some(terminal) = self.terminal.as_ref() else {
            return;
        };
        let Ok(size) = terminal.size() else {
            return;
        };
        let term = Rect::new(0, 0, size.width, size.height);
        let px_py = pointer_pixels(col, row, term);
        // A press within the focused picker's dropdown: the dropdown is a
        // host overlay (not in the tree), so the hit-test would map the cell
        // to whatever is behind it. Track it separately; a release on the
        // same cell commits the selection.
        if is_press {
            if let Some(ref pc) = self.dropdown {
                if let Some(drect) = dropdown_rect(pc, term) {
                    if drect.contains(Position { x: col, y: row }) {
                        let inner_y = drect.y + 1;
                        let idx = (row as usize).saturating_sub(inner_y as usize);
                        if idx < pc.options.len() {
                            self.dropdown_press = Some((col, row, idx as u32));
                            self.press = None;
                            return;
                        }
                    }
                }
            }
            self.dropdown_press = None;
        } else if is_release {
            if let Some((pcol, prow, opt_idx)) = self.dropdown_press.take() {
                if (col, row) == (pcol, prow) {
                    let picker_id = self.dropdown.as_ref().and_then(|pc| pc.id);
                    if let Some(id) = picker_id {
                        let (a, s) = active_app(&mut self.store, &self.app, self.active);
                        a.call_on_select(&mut *s, id, opt_idx)
                            .expect("on-select() failed");
                        mark_active_pending(&mut self.store, self.active, &mut self.pending);
                        self.run_pipeline();
                    }
                }
                return;
            }
        }
        // The surface this event drives, by its owner: a press hit-tests the
        // cell to the node under it; a motion or release continues the press
        // on the surface it began on (the iced host drives one app with a
        // whole press — the pointer may move over other nodes, and the tree
        // may not have re-rendered to the window's new position yet, so the
        // cell would hit the wrong node).
        let (hit, surf_idx) = if is_press {
            let hit = {
                let windows = &self.store.data().windows;
                hit_test(&self.tree, col, row, term, self.has_registry, windows)
            };
            let owner = hit.map(|(_, o, _)| o).unwrap_or(0);
            (hit, owner_index(&self.store, owner))
        } else {
            let owner = self.press.map(|(_, o, _, _, _, _, _, _)| o).unwrap_or(0);
            (None, owner_index(&self.store, owner))
        };
        // Whether the event drove the component (a call to a pointer
        // handler): the pipeline runs only then (a hover motion, or a
        // motion past the terminal's edge, drives nothing).
        let mut drove = false;
        if is_press {
            if let (Some((id, owner, _)), Some((px, py))) = (hit, px_py) {
                // The ring moves to the pressed node iff it is a stop (a
                // focusable target); else it clears (a press on plain
                // content, a window's background) — as on the iced host.
                let stop_idx = self.app_surf.targets.iter().position(|t| t.id == id);
                // The target's link/tile flags, for the release: a link click
                // opens its URL (the host's action), a tile double-click opens
                // its entry.
                let (is_link, is_tile) = stop_idx
                    .and_then(|i| self.app_surf.targets.get(i))
                    .map(|t| (t.is_link, t.is_tile))
                    .unwrap_or((false, false));
                self.press = Some((id, owner, px, py, col, row, is_link, is_tile));
                match stop_idx {
                    Some(idx) => {
                        self.app_surf.focus_idx = idx;
                        self.app_surf.focus = Some(id);
                        derive_active(&self.store, &self.app_surf, &mut self.active);
                    }
                    None => self.app_surf.focus = None,
                }
                let (a, s) = active_app(&mut self.store, &self.app, surf_idx);
                a.call_on_pointer_down(&mut *s, id, px, py)
                    .expect("on-pointer-down() failed");
                mark_active_pending(&mut self.store, surf_idx, &mut self.pending);
                drove = true;
            } else {
                // A press past the terminal's edge has no pixel: the host
                // ignores it.
                self.press = None;
            }
        } else if is_motion {
            if self.press.is_some() {
                if let Some((px, py)) = px_py {
                    let (a, s) = active_app(&mut self.store, &self.app, surf_idx);
                    a.call_on_pointer_move(&mut *s, px, py)
                        .expect("on-pointer-move() failed");
                    mark_active_pending(&mut self.store, surf_idx, &mut self.pending);
                    drove = true;
                }
            }
        } else if is_release {
            if let Some((id, _, _, _, pcol, prow, is_link, is_tile)) = self.press {
                self.press = None;
                // A link is the host's: the host opens the `href`, and the
                // component is never told (the WIT). Looked up on the press's
                // surface's tree (the tree may have re-rendered since the
                // press; a missing href is a no-op). Read before the mutable
                // store borrow below.
                let href = if is_link {
                    link_href(active_tree(&self.store, &self.tree, surf_idx), id)
                        .map(|h| h.to_string())
                } else {
                    None
                };
                let (a, s) = active_app(&mut self.store, &self.app, surf_idx);
                let mut called = false;
                if let Some((px, py)) = px_py {
                    a.call_on_pointer_up(&mut *s, px, py)
                        .expect("on-pointer-up() failed");
                    called = true;
                }
                // A click: the release on the same cell as the press (the
                // cell-granular equivalent of the iced host's ≤4px rule).
                if (col, row) == (pcol, prow) {
                    if let Some(href) = &href {
                        open_url(href);
                    } else {
                        a.call_on_click(&mut *s, id).expect("on-click() failed");
                    }
                    called = true;
                }
                if called {
                    mark_active_pending(&mut self.store, surf_idx, &mut self.pending);
                    drove = true;
                }
                // A double-click: a second click on the same tile, within the
                // window, on the same cell, opens its entry. A drag (a release
                // off the cell) is not a click, so it records nothing.
                if (col, row) == (pcol, prow) {
                    let now = now_ms();
                    if is_tile && is_double_click(self.last_click, id, now, col, row) {
                        let before = self.store.data().windows.len();
                        self.app
                            .call_on_double_click(&mut self.store, id)
                            .expect("on-double-click() failed");
                        self.pending = true;
                        // The tile's entry opened a window: focus it (so it is
                        // the active surface) on the next re-seat, once its
                        // content is in the ring.
                        if self.store.data().windows.len() > before {
                            self.focus_newest_pending = true;
                        }
                    }
                    self.last_click = Some((id, now, col, row));
                }
            }
        }
        if drove {
            self.run_pipeline();
        }
    }

    /// Fire the pending activation, apply the diffs, re-seat the active ring
    /// (returning to the opener if its window closed), re-sync the focused
    /// input, and redraw.
    fn run_pipeline(&mut self) {
        // Fire the pending activations (a key-driven click on a button, a
        // key-driven double-click on a tile) before the refresh: the ring is
        // on the target the key handler saw, and a close or open the
        // activation drives is in the tree the re-seat below sees.
        {
            let (n, t_id, t_is_input, t_is_tile, t_is_link) = {
                let surf = active_surface(&mut self.store, &mut self.app_surf, self.active);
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
                self.click_pending = false;
                self.double_click_pending = false;
            } else {
                if self.click_pending {
                    self.click_pending = false;
                    // An input has no activation (a link's is the host's
                    // URL opening); only a button is clicked.
                    if !t_is_input && !t_is_link {
                        let (a, s) = active_app(&mut self.store, &self.app, self.active);
                        a.call_on_click(s, t_id).expect("on-click() failed");
                        mark_active_pending(&mut self.store, self.active, &mut self.pending);
                    }
                }
                if self.double_click_pending {
                    self.double_click_pending = false;
                    if t_is_tile {
                        let before = self.store.data().windows.len();
                        self.app
                            .call_on_double_click(&mut self.store, t_id)
                            .expect("on-double-click() failed");
                        self.pending = true;
                        // The tile's entry opened a window: focus it (so it
                        // is the active surface) on the next re-seat, once
                        // its content is in the ring.
                        if self.store.data().windows.len() > before {
                            self.focus_newest_pending = true;
                        }
                    }
                }
            }
        }

        // Refresh the retained trees when the components report a change
        // (an empty diff skips the rebuild). A content-only diff is applied
        // in place; a structural one re-queries `view` (the diff cannot
        // carry id-less nodes, so the snapshot is the source of truth).
        if self.pending {
            self.pending = false;
            let mutations = self
                .app
                .call_changes(&mut self.store)
                .expect("changes() failed");
            if !mutations.is_empty() {
                if self.retained.is_content_only(&mutations) {
                    self.retained.apply(&mutations);
                } else {
                    let (nodes, _focus) =
                        self.app.call_view(&mut self.store).expect("view() failed");
                    self.retained = Retained::from_view(nodes);
                }
                self.tree = build_tree(self.retained.nodes());
            }
        }
        for win in self.store.data_mut().windows.iter_mut() {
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
        let pre_ctx = focused_context(&self.app_surf);
        reseat_active(
            &mut self.store,
            &self.tree,
            self.has_registry,
            &mut self.active,
            &mut self.app_surf,
        );
        // A window the ring was in closed this pass: the wrap above left the
        // ring on an arbitrary stop; the opener (the stop focused when that
        // window opened) takes it back if it is still a target.
        reseat_opener_if_stale(
            &mut self.store,
            &mut self.active,
            &mut self.app_surf,
            pre_ctx,
        );
        // A tile opened a window this pass: now that its content is in the
        // ring, focus its first focusable (so it is the active surface).
        if self.focus_newest_pending {
            self.focus_newest_pending = false;
            let focused = {
                let wins = &self.store.data().windows;
                focus_newest_window(&mut self.app_surf, wins)
            };
            if focused {
                derive_active(&self.store, &self.app_surf, &mut self.active);
            }
        }
        // Re-sync the focused input from the refreshed tree: the component
        // may have transformed the text the key handler reported.
        {
            let (t_id, t_is_input) = {
                let surf = active_surface(&mut self.store, &mut self.app_surf, self.active);
                (
                    surf.targets.get(surf.focus_idx).map(|t| t.id).unwrap_or(0),
                    surf.targets
                        .get(surf.focus_idx)
                        .map(|t| t.is_input)
                        .unwrap_or(false),
                )
            };
            if t_is_input {
                if let Some(content) =
                    input_content(active_tree(&self.store, &self.tree, self.active), t_id)
                {
                    self.input_buf = content.to_string();
                }
            }
        }

        self.redraw();
    }

    /// Draw the current frame to the live terminal.
    fn redraw(&mut self) {
        let Some(term) = self.terminal.as_mut() else {
            return;
        };
        let tree = &self.tree;
        let focus = self.app_surf.focus;
        let active = self.active;
        let has_registry = self.has_registry;
        let mut pickers = self.dropdown.take();
        let _ = term.draw(|f| {
            let data = self.store.data_mut();
            draw(
                f,
                tree,
                focus,
                &data.windows,
                active,
                has_registry,
                &mut data.image,
                true,
                &mut pickers,
            )
        });
        self.dropdown = pickers;
    }
}

// --------------------------------------------------------------------------
// The wasm-bindgen exports
// --------------------------------------------------------------------------

/// Apply the page's registry (the desktop): the manifest's entries, the icon
/// bytes, and the entry components' bytes. All are `None` for the
/// non-desktop demos, which carry no registry, no images, and no entries to
/// open.
fn apply_registry(
    host: &mut Host,
    manifest: Option<&str>,
    assets: Option<&str>,
    components: Option<&str>,
) -> Result<(), JsValue> {
    if let Some(text) = manifest {
        host.entries = host_shared::parse_manifest("the page's manifest", text)
            .map_err(|e| JsValue::from_str(&e))?;
    }
    if let Some(json) = assets {
        host.image.assets = host_shared::decode_assets(json).map_err(|e| JsValue::from_str(&e))?;
    }
    if let Some(json) = components {
        let decoded = host_shared::decode_components(json).map_err(|e| JsValue::from_str(&e))?;
        *host.components.lock().unwrap() = decoded;
    }
    Ok(())
}

/// Start the host: deserialize the precompiled component, instantiate it,
/// open the xterm terminal, wire the keyboard, and draw the first frame.
/// `bytes` is the artifact the `host-precompile` tool wrote. `manifest` (the
/// desktop's registry JSON), `assets` (the icons, base64), and `components`
/// (the entry artifacts, base64, keyed by the manifest's `path`) are `None`
/// for the non-desktop demos; the desktop passes `null` for `components` and
/// adds them with [`components_add`] as its background fetches resolve, so
/// the grid's first frame never waits for them.
#[wasm_bindgen]
pub fn run(
    bytes: &[u8],
    manifest: Option<String>,
    assets: Option<String>,
    components: Option<String>,
) -> Result<(), JsValue> {
    let engine = Engine::new(&host_shared::pulley_config())
        .map_err(|e| JsValue::from_str(&format!("engine: {e}")))?;
    let component = unsafe { Component::deserialize(&engine, bytes) }
        .map_err(|e| JsValue::from_str(&format!("deserialize: {e}")))?;
    let mut linker = Linker::new(&engine);
    if let Err(e) = App::add_to_linker::<_, HasSelf<Host>>(&mut linker, |host| host) {
        return Err(JsValue::from_str(&format!("link: {e}")));
    }
    let mut host = Host::default();
    host.engine = engine.clone();
    host.linker = linker.clone();
    apply_registry(
        &mut host,
        manifest.as_deref(),
        assets.as_deref(),
        components.as_deref(),
    )?;
    // The page's `components-add` handle on the live host's component map.
    COMPONENTS.with(|c| *c.borrow_mut() = Some(host.components.clone()));
    let mut store = Store::new(&engine, host);
    // The live terminal renders images with the sixel protocol (the page's
    // xterm.js image addon draws it); a dump stays halfblocks (the
    // byte-parity surface with the native host's dump).
    store.data_mut().image.mode = ImageMode::Sixel;
    let app = App::instantiate(&mut store, &component, &linker)
        .map_err(|e| JsValue::from_str(&format!("instantiate: {e}")))?;
    let wake = store.data().wake.clone();
    let has_registry = !store.data().entries.is_empty();
    // The startup snapshot (the WIT bootstrap).
    let (nodes, _focus) = app
        .call_view(&mut store)
        .map_err(|e| JsValue::from_str(&format!("view: {e}")))?;
    let retained = Retained::from_view(nodes);
    let tree = build_tree(retained.nodes());
    let terminal = open_terminal().map_err(|e| JsValue::from_str(&e))?;
    // The app area in pixels (the terminal's): the world's `viewport`,
    // refreshed on a resize. A component clamps a drag or resize against it.
    if let Ok(size) = terminal.size() {
        store.data_mut().viewport = viewport_size(Rect::new(0, 0, size.width, size.height));
    }

    let mut web_host = WebHost {
        store,
        app,
        retained,
        tree,
        wake,
        has_registry,
        terminal: Some(terminal),
        active: 0,
        app_surf: Surface::default(),
        focus_newest_pending: false,
        pending: false,
        click_pending: false,
        double_click_pending: false,
        input_buf: String::new(),
        press: None,
        dropdown: None,
        dropdown_press: None,
        last_click: None,
    };
    // The first frame: the app's ring on its first focusable.
    reseat(
        &web_host.tree,
        web_host.has_registry,
        &web_host.store.data().windows,
        &mut web_host.app_surf,
    );
    web_host.redraw();
    HOST.with(|h| *h.borrow_mut() = Some(web_host));

    // Wire the keyboard and resize to xterm. The closures read the host
    // back through the thread-local; xterm owns the JS functions, so the
    // Rust `Closure`s are handed over, not kept.
    let on_key = Closure::wrap(Box::new(|ev: JsValue| {
        with_host(|host| {
            let obj = ev.unchecked_ref::<Object>();
            // xterm's `onKey` passes the bytes the key writes, not a key
            // name; parse them into the names the host matches.
            let key = Reflect::get(obj, &JsValue::from_str("key"))
                .ok()
                .and_then(|v| v.as_string())
                .unwrap_or_default();
            let key = key_name(&key);
            // The modifier states, from the key event xterm wraps in
            // `domEvent` (the write-string alone cannot carry them).
            let (ctrl, alt, shift) = Reflect::get(obj, &JsValue::from_str("domEvent"))
                .ok()
                .and_then(|d| {
                    d.dyn_ref::<web_sys::KeyboardEvent>()
                        .map(|e| (e.ctrl_key(), e.alt_key(), e.shift_key()))
                })
                .unwrap_or((false, false, false));
            host.handle_key(key, ctrl, alt, shift);
        });
    }) as Box<dyn FnMut(JsValue)>);
    let on_data = Closure::wrap(Box::new(|ev: JsValue| {
        with_host(|host| {
            // xterm's `onData` passes the data string directly (the keyboard
            // comes through `onKey`, which passes an object); the host's own
            // mouse arrives as SGR sequences through this.
            let data = ev.as_string().unwrap_or_default().to_string();
            if let Some((is_press, is_motion, is_release, col, row)) = sgr_mouse(&data) {
                if is_press || is_motion || is_release {
                    host.handle_mouse(is_press, is_motion, is_release, col, row);
                }
            }
        });
    }) as Box<dyn FnMut(JsValue)>);
    let on_resize = Closure::wrap(Box::new(|_ev: JsValue| {
        with_host(|host| {
            // The backend reads the live size on each draw; a redraw applies
            // it. The viewport (the app area in pixels) refreshes with it.
            if let Some(terminal) = host.terminal.as_ref() {
                if let Ok(size) = terminal.size() {
                    host.store.data_mut().viewport =
                        viewport_size(Rect::new(0, 0, size.width, size.height));
                }
            }
            host.redraw();
        });
    }) as Box<dyn FnMut(JsValue)>);
    let term = HOST.with(|h| {
        h.borrow()
            .as_ref()
            .and_then(|host| host.terminal.as_ref())
            .map(|t| t.backend().term.clone())
    });
    if let Some(term) = term {
        if let Ok(f) = Reflect::get(&term, &JsValue::from_str("onKey")) {
            let f: Function = f.unchecked_into();
            let _ = Reflect::apply(&f, &term, &Array::from_iter([on_key.into_js_value()]));
        }
        if let Ok(f) = Reflect::get(&term, &JsValue::from_str("onData")) {
            let f: Function = f.unchecked_into();
            let _ = Reflect::apply(&f, &term, &Array::from_iter([on_data.into_js_value()]));
        }
        if let Ok(f) = Reflect::get(&term, &JsValue::from_str("onResize")) {
            let f: Function = f.unchecked_into();
            let _ = Reflect::apply(&f, &term, &Array::from_iter([on_resize.into_js_value()]));
        }
        // The host's own mouse drives the component's pointer handlers (a
        // title-bar drag, a grip resize, a close click): enable xterm's SGR
        // mouse reporting (button events, drag, SGR coordinates for a grid
        // past 223 columns).
        if let Ok(f) = Reflect::get(&term, &JsValue::from_str("write")) {
            let f: Function = f.unchecked_into();
            let seq = "\u{1b}[?1000h\u{1b}[?1002h\u{1b}[?1006h";
            let _ = Reflect::apply(&f, &term, &Array::from_iter([JsValue::from_str(seq)]));
        }
    }
    Ok(())
}

/// One key, from the page: `key` is a key name (`"Enter"`, `"ArrowUp"`,
/// `"a"`; xterm's write-strings are parsed into names by the `onKey`
/// wiring, not by this export), and the modifier states.
#[wasm_bindgen]
pub fn key(key: &str, ctrl: bool, alt: bool, shift: bool) {
    with_host(|host| host.handle_key(key, ctrl, alt, shift));
}

/// The page's 50ms tick: wake the components whose refresh period has
/// elapsed, apply the diffs, and redraw.
#[wasm_bindgen]
pub fn tick() {
    with_host(|host| host.tick());
}

/// One entry component's bytes, from the page's background fetch: `path` is
/// the manifest's `path` (what `open-entry` looks up), `b64` the
/// base64-encoded precompiled artifact. The live host's component map grows
/// as the fetches resolve; a double-click that lands before its fetch does
/// fails as a missing file does natively.
#[wasm_bindgen]
pub fn components_add(path: &str, b64: &str) -> Result<(), JsValue> {
    let bytes = host_shared::decode_b64("components", path, b64)?;
    let map = COMPONENTS
        .with(|c| c.borrow().clone())
        .ok_or_else(|| JsValue::from_str("components-add: run first"))?;
    map.lock().unwrap().insert(path.to_string(), bytes);
    Ok(())
}

/// The headless byte-parity surface: a fresh host (so the fake-clock call
/// sequence matches the native `--dump`), the component deserialized from
/// the precompiled artifact, the clicks and double-clicks applied, and one
/// frame rendered to text. `width` sizes the buffer like a terminal of that
/// width; `now_base` and `now_step` fake the host clock (the n-th `now`
/// call returns `now_base + n * now_step`); `clicks` and `double_clicks`
/// are widget ids, in order (a double-clicked tile opens its entry);
/// `components` is the entry artifacts' base64 map, for a desktop that
/// opens one.
#[wasm_bindgen]
pub fn dump(
    bytes: &[u8],
    width: Option<u16>,
    now_base: Option<u64>,
    now_step: Option<u64>,
    clicks: &[u32],
    double_clicks: &[u32],
    manifest: Option<String>,
    assets: Option<String>,
    components: Option<String>,
) -> Result<String, JsValue> {
    let engine = Engine::new(&host_shared::pulley_config())
        .map_err(|e| JsValue::from_str(&format!("engine: {e}")))?;
    let component = unsafe { Component::deserialize(&engine, bytes) }
        .map_err(|e| JsValue::from_str(&format!("deserialize: {e}")))?;
    let mut linker = Linker::new(&engine);
    if let Err(e) = App::add_to_linker::<_, HasSelf<Host>>(&mut linker, |host| host) {
        return Err(JsValue::from_str(&format!("link: {e}")));
    }
    let mut host = Host::default();
    host.engine = engine.clone();
    host.linker = linker.clone();
    host.fake_now = match (now_base, now_step) {
        (Some(base), Some(step)) => Some((base, step)),
        _ => None,
    };
    apply_registry(
        &mut host,
        manifest.as_deref(),
        assets.as_deref(),
        components.as_deref(),
    )?;
    let mut store = Store::new(&engine, host);
    let app = App::instantiate(&mut store, &component, &linker)
        .map_err(|e| JsValue::from_str(&format!("instantiate: {e}")))?;
    let has_registry = !store.data().entries.is_empty();
    // The startup snapshot (the WIT bootstrap).
    let (nodes, _focus) = app
        .call_view(&mut store)
        .map_err(|e| JsValue::from_str(&format!("view: {e}")))?;
    let mut retained = Retained::from_view(nodes);
    let mut tree = build_tree(retained.nodes());
    // The clicks and double-clicks, in order, like a pointer would drive
    // them (a double-clicked tile opens its entry as a window).
    for id in clicks {
        app.call_on_click(&mut store, *id)
            .map_err(|e| JsValue::from_str(&format!("on-click: {e}")))?;
    }
    for id in double_clicks {
        app.call_on_double_click(&mut store, *id)
            .map_err(|e| JsValue::from_str(&format!("on-double-click: {e}")))?;
    }
    // The events may have changed the component's state: re-query the full
    // snapshot, as the native `--dump` does after its injected events.
    if !clicks.is_empty() || !double_clicks.is_empty() {
        let (nodes, _focus) = app
            .call_view(&mut store)
            .map_err(|e| JsValue::from_str(&format!("view: {e}")))?;
        retained = Retained::from_view(nodes);
        tree = build_tree(retained.nodes());
    }
    let data = store.data_mut();
    Ok(dump_frame(
        &tree,
        &data.windows,
        width,
        has_registry,
        &mut data.image,
    ))
}
