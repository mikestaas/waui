//! The platform-neutral core of the iced host: the wasmtime `Host` (clock,
//! refresh request, registry, and panels), the tree-to-iced renderer, and
//! the `--dump` render.
//!
//! The renderer and the render are pure functions of the tree, the panels,
//! the canvas size, and the registry, so they are shared by the native
//! binary (a real window, via winit) and the browser module (a canvas, via
//! iced's Web runtime). What differs per platform is only the engine
//! (Cranelift natively, the Pulley interpreter in the browser), the clock,
//! and how a component is loaded. [`render_png`] is the shared byte-parity
//! surface between the two.
//!
//! A windowed host for waui components, rendered with [iced](https://iced.rs).
//!
//! The host bootstraps from `view()` (a full snapshot), then — on every
//! event it forwards to the component — checks the component's `changes()`
//! diff: a content-only diff is applied in place, a structural one
//! re-queries `view()` (the diff cannot carry id-less nodes, so the
//! snapshot is the source of truth), and a rebuild follows either; a tick
//! that changes nothing skips the rebuild.
//!
//! Time-based refresh is component-requested: `schedule` sets the period,
//! and because iced's `time::every` takes a fixed period, the host keeps a
//! coarse 50ms clock and wakes the component only when that period has
//! elapsed (0 = never).
//!
//! `--click <id>` injects clicks on the first tick after startup, so the
//! windowed host can be driven and screenshotted without a pointer; the
//! click takes the same path as a pointer event.
//!
//! Text inputs render as editable fields; each edit forwards the field's
//! whole buffer through `on-text`, and the component's answer (it is the
//! source of truth for the buffer) lands through the diff.
//!
//! `--entry <name=path>` registers an entry the host can run; a non-empty
//! registry lets this host run multi-component apps. An opened entry runs
//! in its own store, and its tree is seated in a slot of the launching
//! component's tree (the slot's id is the entry's handle): the launching
//! component draws the window's chrome and geometry with the contract's
//! tokens and drives them through the pointer channel, and this host
//! forwards presses and held-button movement (`on-pointer-down` /
//! `on-pointer-move` / `on-pointer-up`) and double-activations
//! (`on-double-click`).
//!
//! Keys iced reports (a key no focused widget consumed, so a key into a
//! text input stays the input's) are emitted as `on-key`, the host's key
//! name, so a component that windowing binds to keys (a close on Escape)
//! works here, as on the TUI and the web page. A focused tile is host-local:
//! tab moves a ring over the grid's tiles, and enter or space opens it (a
//! synthesized double-activation); those keys are not forwarded. A tab held
//! with control is the window-switching chord, which is forwarded.
//!
//! `--dump <file.png>` renders one frame to a PNG and exits, headless: the
//! window's own render path with the surface replaced by iced's software
//! (`tiny-skia`) backend, so no window, display, or GPU is needed and the
//! check runs in CI. `--click`, `--double-click`, `--close`, and `--key` apply
//! before the frame, as in the window. `--now <base> <step>` fakes the
//! host clock (each call advances `step` ms), so a `--dump` frame that
//! reads the clock is deterministic.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

// The host clock: wall time natively, `performance.now()` in the browser.
// `web_time` mirrors the `std::time` API, so the one `now_ms` below is
// uniform across platforms.
#[cfg(not(target_arch = "wasm32"))]
use std::time;
#[cfg(target_arch = "wasm32")]
use web_time as time;

use wasmtime::component::*;
use wasmtime::{Engine, Store};

// The world's bindings and the node-list→tree rebuild live in the shared
// host core; this crate is only its renderer.
use host_shared::{
    build_tree, waui, App, AppImports, Entry, EntrySpec, Error, Retained, Tree, ViewportSize,
};

// The contract's style tokens, aliased to avoid clashing with `iced::Color`.
use host_shared::waui::ui::widget::{
    Align as WAlign, Background as WBackground, Border as WBorder, Color as WColor,
    Cursor as WCursor, Direction as WDirection, Radius as WRadius, Shadow as WShadow,
    Size as WSize, Stretch as WStretch, Style as WStyle,
};
use host_shared::ContainerStyle;

// The `Widget` trait and the layout types for the panel's custom widget.
use iced_runtime::core as iced_core;

pub mod theme;
#[cfg(target_arch = "wasm32")]
pub mod web;

/// The component's refresh request, shared between the world-import impl
/// (the writer) and the tick handler (the reader): the period in ms, 0 =
/// no periodic wake, and the last wake.
#[derive(Default)]
pub struct Wake {
    pub rate_ms: u64,
    pub last_wake_ms: u64,
}

/// An open panel: the entry's component running in its own store (the
/// world's imports take the store's data, not a store handle, so a panel
/// gets its own) and its retained tree. The panel has no geometry of its
/// own: the opening component draws the window's chrome and the host seats
/// the panel's tree in the component's content slot (see [`content_rect`]).
pub struct Panel {
    pub handle: u32,
    pub store: Store<Host>,
    pub app: App,
    pub retained: Retained,
    pub tree: Tree,
    pub wake: Arc<Mutex<Wake>>,
    /// Whether the panel's component was driven (a click, a text edit, or a
    /// tick) since the last `changes` call.
    pub pending: bool,
}

/// The host's implementation of the world's imports. The world's imports
/// take the store's data, not a store handle, so a panel this host opens
/// carries its own store and its own copy of the panels it opens.
pub struct Host {
    pub wake: Arc<Mutex<Wake>>,
    /// A fake clock (`--now <base> <step>`): the n-th call to `now` returns
    /// `base + n * step`, so a `--dump` frame that reads the clock shows a
    /// fixed elapsed. `None` = wall time.
    pub fake_now: Option<(u64, u64)>,
    /// The fake clock's call count.
    pub fake_calls: u64,
    pub engine: Engine,
    pub linker: Linker<Host>,
    /// The registry (`--entry`): a non-empty one lets the host run
    /// multi-component apps.
    pub entries: Vec<EntrySpec>,
    /// The entry components' bytes, as the page handed them over (the
    /// browser: `run`'s snapshot, then `components-add` as its background
    /// fetches resolve; the native host keeps it empty and reads from the
    /// filesystem). An arc, shared with the panels' hosts and with the
    /// live-host handle the page's `components-add` export writes through.
    pub components: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    /// The image assets the page provided (the browser; the native host
    /// resolves a `src` against the filesystem instead): path to bytes, for
    /// the registry's icons.
    pub assets: BTreeMap<String, Vec<u8>>,
    /// The open panels, in the order they were opened.
    pub panels: Vec<Panel>,
    /// The next panel handle. The base is above the component's own id
    /// space (a component's fixed ids stay low; its content slot takes the
    /// handle as its id, so the two spaces never collide).
    pub next_handle: u32,
    /// The world's `embedded` import: whether this host runs the component
    /// inside a window it opened.
    pub embedded: bool,
    /// The world's `has-page` import: whether this host runs in a browser
    /// page. The browser build always does; the native host never does,
    /// unless `--page` (the parity selftest's native side).
    pub page: bool,
}

/// The host's engine: the platform default natively (Cranelift for the
/// host's architecture); the shared pulley32 config in the browser, where
/// Cranelift JIT is unavailable and the component runs on the Pulley
/// interpreter.
fn engine_default() -> Engine {
    #[cfg(not(target_arch = "wasm32"))]
    {
        Engine::default()
    }
    #[cfg(target_arch = "wasm32")]
    {
        Engine::new(&host_shared::pulley_config()).expect("failed to create the pulley engine")
    }
}

/// The world's `has-page` default: the browser build runs in a page (a
/// canvas); the native host has no page.
pub fn page_default() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        false
    }
    #[cfg(target_arch = "wasm32")]
    {
        true
    }
}

// The first panel handle: above the component's own ids (its fixed ids and
// its tiles stay in the low range; its content slot takes a handle as its
// id, so the host's handles and the component's ids never collide).
pub const HANDLE_BASE: u32 = 10_000;

impl Default for Host {
    fn default() -> Self {
        let engine = engine_default();
        let linker = Linker::new(&engine);
        Host {
            wake: Arc::new(Mutex::new(Wake::default())),
            fake_now: None,
            fake_calls: 0,
            engine,
            linker,
            entries: Vec::new(),
            components: Arc::new(Mutex::new(BTreeMap::new())),
            assets: BTreeMap::new(),
            panels: Vec::new(),
            next_handle: HANDLE_BASE,
            embedded: false,
            page: page_default(),
        }
    }
}

impl Host {
    /// The host clock: the fake value when set, else wall time.
    pub fn clock(&mut self) -> u64 {
        match self.fake_now {
            Some((base, step)) => {
                let t = base + self.fake_calls * step;
                self.fake_calls += 1;
                t
            }
            None => now_ms(),
        }
    }

    /// The store's data for a panel this host opens: the same engine,
    /// linker, and clock, but an empty registry (a panel runs a demo, not a
    /// multi-component app, so the tile rule never fires in it) and its own
    /// panel list.
    fn window_host(&self) -> Host {
        Host {
            wake: Arc::new(Mutex::new(Wake::default())),
            fake_now: self.fake_now,
            fake_calls: 0,
            engine: self.engine.clone(),
            linker: self.linker.clone(),
            entries: Vec::new(),
            // The same component map (a panel never opens entries itself,
            // but its host stays self-contained).
            components: self.components.clone(),
            // A panel's images (if a demo ever has them) resolve against the
            // same page assets as the app.
            assets: self.assets.clone(),
            panels: Vec::new(),
            next_handle: HANDLE_BASE,
            embedded: true,
            // The same page (a panel runs in the same host).
            page: self.page,
        }
    }
}

impl AppImports for Host {
    fn now(&mut self) -> u64 {
        self.clock()
    }
    fn host_name(&mut self) -> String {
        "iced".to_string()
    }
    fn embedded(&mut self) -> bool {
        self.embedded
    }
    // The host's page, if any: the browser module runs in a page (a canvas);
    // the native host has none, unless `--page` (the parity selftest's
    // native side: the wasm host's compile-time page is what it matches).
    fn has_page(&mut self) -> bool {
        self.page
    }
    fn schedule(&mut self, period: u64) {
        *self.wake.lock().unwrap() = Wake {
            rate_ms: period,
            last_wake_ms: self.clock(),
        };
    }
    // The host's viewport: its canvas, in the host's units (pixels). A
    // component's viewport-dependent math (a drag clamp) uses it.
    fn viewport(&mut self) -> ViewportSize {
        let size = canvas_size(!self.entries.is_empty());
        ViewportSize {
            w: size.width as u32,
            h: size.height as u32,
        }
    }
    fn list_entries(&mut self) -> Vec<Entry> {
        self.entries
            .iter()
            .map(|e| Entry {
                name: e.name.clone(),
                data: e.data.clone(),
            })
            .collect()
    }
    fn open_entry(
        &mut self,
        name: String,
        _x: u32,
        _y: u32,
        _w: u32,
        _h: u32,
    ) -> Result<u32, Error> {
        let Some(spec) = self.entries.iter().find(|e| e.name == name).cloned() else {
            return Err(Error::NotFound);
        };
        let components = self.components.lock().unwrap();
        let component = match load_component(&self.engine, &components, &spec.path) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("open-entry: failed to load {}: {e}", spec.path);
                return Err(Error::NotFound);
            }
        };
        drop(components);
        let mut store = Store::new(&self.engine, self.window_host());
        let app = match App::instantiate(&mut store, &component, &self.linker) {
            Ok(a) => a,
            Err(e) => {
                eprintln!("open-entry: failed to instantiate {}: {e}", spec.name);
                return Err(Error::NotFound);
            }
        };
        let (nodes, _focus) = match app.call_view(&mut store) {
            Ok((n, f)) => (n, f),
            Err(e) => {
                eprintln!("open-entry: view() failed in {}: {e}", spec.name);
                return Err(Error::NotFound);
            }
        };
        let retained = Retained::from_view(nodes);
        let tree = build_tree(retained.nodes());
        let wake = store.data().wake.clone();
        let handle = self.next_handle;
        self.next_handle = self.next_handle.saturating_add(1);
        self.panels.push(Panel {
            handle,
            store,
            app,
            retained,
            tree,
            wake,
            pending: false,
        });
        Ok(handle)
    }
    /// Drop the panel with `handle` (the component closed it): the host frees
    /// the entry's store. Idempotent — an unknown handle is a no-op.
    fn close_entry(&mut self, handle: u32) {
        self.panels.retain(|p| p.handle != handle);
    }
    // The host's side of a page reload: under a page (wasm32) it navigates to
    // the chosen (host, demo, producer); natively there is no page, so the
    // call is a no-op.
    fn navigate(&mut self, host: String, demo: String, producer: String) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let _ = (host, demo, producer);
        }
        #[cfg(target_arch = "wasm32")]
        {
            if let Some(window) = web_sys::window() {
                let location = window.location();
                let here = location.pathname().unwrap_or_default();
                // The host's page path: web is the root, tui/iced are
                // subdirectories.
                let path = match host.as_str() {
                    "web" => "index.html",
                    "tui" => "tui/index.html",
                    "iced" => "iced/index.html",
                    _ => "index.html",
                };
                // Under tui/ or iced/, the path is relative to that
                // subdirectory.
                let mut href = String::new();
                if here.contains("/tui/") || here.contains("/iced/") {
                    href.push_str("../");
                }
                href.push_str(path);
                href.push_str(&format!("?demo={demo}&producer={producer}"));
                let _ = location.set_href(&href);
            }
        }
    }
}

/// Load the entry's component: from the host's component map when it has
/// the bytes (the browser: the page fetches the artifacts and hands them
/// over, in `run` and as its background fetches resolve), else from the
/// filesystem (the native host; the map stays empty there).
fn load_component(
    engine: &Engine,
    components: &BTreeMap<String, Vec<u8>>,
    path: &str,
) -> Result<Component, wasmtime::Error> {
    if let Some(bytes) = components.get(path) {
        return unsafe { Component::deserialize(engine, bytes) };
    }
    #[cfg(not(target_arch = "wasm32"))]
    return Component::from_file(engine, path);
    #[cfg(target_arch = "wasm32")]
    Err(wasmtime::Error::msg(
        "file loading is unavailable in the browser",
    ))
}

// The host clock in ms (wall time, as the world's `now` import promises).
pub fn now_ms() -> u64 {
    time::SystemTime::now()
        .duration_since(time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// The host's side of a link: open `href` where the platform opens URLs. The
// component is not told (the host owns the opening, per the WIT).
#[cfg(not(target_arch = "wasm32"))]
fn open_url(url: &str) {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(url).spawn();
    }
    #[cfg(target_os = "windows")]
    {
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

#[cfg(target_arch = "wasm32")]
fn open_url(url: &str) {
    if let Some(window) = web_sys::window() {
        let _ = window.open_with_url_and_target_and_features(url, "_blank", "noopener");
    }
}

// The `widget` interface is pulled into the world (via `use widget.{node}`),
// so the generated bindings require this empty marker impl.
impl waui::ui::widget::Host for Host {}

pub struct State {
    pub app: App,
    pub store: Store<Host>,
    /// The retained node list, as the diff protocol maintains it.
    pub retained: Retained,
    pub tree: Tree,
    pub wake: Arc<Mutex<Wake>>,
    /// Events from `--click`, `--double-click`, `--close`, and `--key`, in argument
    /// order, applied on the first tick after startup.
    pub pending: Vec<Injected>,
    /// The pointer's last known position, in canvas coordinates (a
    /// full-canvas area reports it on every move; `on_press` carries none).
    pub pointer_pos: (f32, f32),
    /// The press in progress: the surface and node the pointer was pressed
    /// over, and the press position (a release within a few pixels of it is
    /// a click; the held movement drives `on-pointer-move`).
    pub press: Option<(Surface, u32, f32, f32)>,
    /// The focused tab stop (the host's keyboard ring): its id and surface,
    /// `None` until a tab. The ring is host-local (iced's widget focus is
    /// used only to type into a ringed input), so a `--dump` frame (no keys)
    /// never shows it.
    pub focus: Option<(u32, Surface)>,
    /// The stop focused when the newest window opened (the opener). On
    /// close, the ring re-seats on it (if still a valid stop) instead of
    /// resetting to the start of the main ring.
    pub opener: Option<(u32, Surface)>,
    /// The id the component's `view` last reported it wants focused (or
    /// `none` when it directs no focus). The host applies it to the ring only
    /// when it changes (see [`apply_directed_focus`]); the host still owns
    /// user-driven focus (tab, the arrow keys, the mouse).
    pub directed: Option<u32>,
    /// The `directed` id last applied to the ring: the change detector.
    pub last_directed: Option<u32>,
}

/// Which surface an event landed on: the main app, or a panel (by handle).
/// The main app's and a panel's trees are separate components with
/// separate id spaces, so a node id alone does not name its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Main,
    Panel(u32),
}

#[derive(Debug, Clone)]
pub enum Message {
    /// A button with `id` was activated (a press released over it).
    Click(Surface, u32),
    /// The input with `id` now holds `text`: the field's whole buffer,
    /// after the user's latest edit.
    Text(Surface, u32, String),
    /// The input with `id` was submitted (the user pressed enter in it):
    /// the buffer is as the component last saw it through `on-text`.
    InputSubmit(Surface, u32),
    /// The picker with `id` had its option at `index` selected (a click or a
    /// keyboard pick in its open dropdown): the host tells the component
    /// through `on-select`. The picker's `selected` is the component's; this
    /// carries only the user's choice.
    PickerSelect(Surface, u32, u32),
    /// A node of the main app was double-activated (a native double-click,
    /// or `--double-click`).
    DoubleClick(u32),
    /// The pointer was pressed over the node with `id`.
    PointerDown(Surface, u32),
    /// The pointer was released.
    PointerUp,
    /// The pointer moved to `(x, y)`, in canvas coordinates.
    PointerMove(f32, f32),
    /// A link was activated: its surface and node (the node is `None` when
    /// the component gave it no id), and its `href`. The host opens the URL
    /// itself and never tells the component (the host owns the opening, no
    /// `on-click`); the ring moves to the link when it is a stop (an id'd
    /// one).
    OpenUrl(Surface, Option<u32>, String),
    /// A key no focused widget consumed (from `iced::keyboard::listen`):
    /// the key, and the modifiers held. The keyboard ring owns tab (it
    /// moves) and enter/space on a focused stop (they activate it); the rest
    /// is emitted as `on-key`.
    Key(iced::keyboard::Key, iced::keyboard::Modifiers),
    Tick,
}

/// An event injected from the command line, in argument order: the same
/// actions the pointer drives, for a host that can be driven without one.
#[derive(Clone)]
pub enum Injected {
    Click(u32),
    DoubleClick(u32),
    Close(u32),
    Key(String),
}

// The default window size, and the `--dump` canvas, for a host that runs
// no entries.
pub const WINDOW_WIDTH: f32 = 360.0;
pub const WINDOW_HEIGHT: f32 = 340.0;

// The app canvas, for a host that runs entries (a multi-component app):
// the window and the dump render the same size, so a `--dump` frame is the
// window's frame.
pub const APP_WIDTH: f32 = 960.0;
pub const APP_HEIGHT: f32 = 600.0;

/// The window and dump canvas: the app's when the host runs entries, else
/// the standalone default (the existing goldens' size).
pub fn canvas_size(has_registry: bool) -> iced::Size {
    if has_registry {
        iced::Size::new(APP_WIDTH, APP_HEIGHT)
    } else {
        iced::Size::new(WINDOW_WIDTH, WINDOW_HEIGHT)
    }
}

/// A container the host makes double-clickable: one the component marked
/// `cursor: pointer` (the WIT's double-clickable marker, replacing the old
/// id-range hack). The rule applies only when the host runs entries (a
/// non-empty registry): a standalone app's containers are not tiles.
fn is_tile(style: &ContainerStyle) -> bool {
    style.cursor == WCursor::Pointer
}

/// A container with an actionable cursor (a pointer tile, or a grab/resize
/// window chrome) is a keyboard stop when it has an id.
fn is_actionable(style: &ContainerStyle) -> bool {
    matches!(
        style.cursor,
        WCursor::Pointer | WCursor::Grab | WCursor::Resize
    )
}

/// The kind of a tab stop: how a key activates it, and how the ring draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopKind {
    /// A grid tile: enter/space opens its entry (a synthesized
    /// double-activation, the host's input model has no double-click).
    Tile,
    /// A window's chrome (its close marker): enter/space clicks it (a close).
    Clicker,
    /// A window's grab/resize chrome (its title bar, its grip): a tab stop
    /// with a ring; no activation, but arrows move and resize the window (a
    /// synthesized drag).
    Chrome,
    /// A button: enter/space clicks it.
    Button,
    /// A text input: no host activation (the field has the keys); the ring
    /// also moves iced's focus to it, so its keys type into it.
    Input,
    /// A link: enter/space opens its URL (the host owns the opening).
    Link,
    /// A picker: no host activation (the widget owns Enter/Space/arrows/Escape);
    /// the ring also moves iced's focus to it, so its keys drive the menu.
    Picker,
}

/// The context a tab stop belongs to: the main app, a window (by handle), or
/// a dialog (by id). The ring is contained to a context — tabbing wraps
/// within it, not across to the main app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StopContext {
    Main,
    Window(u32),
    Dialog(u32),
}

/// The context a walk carries down the tree: whether the node is in a window
/// (a positioned container, for the tile/closer decision), the window's
/// handle (the ring is contained to it), and the enclosing dialog's id (its
/// modal content contains the ring).
#[derive(Clone, Copy)]
struct RingCtx {
    in_window: bool,
    window: Option<u32>,
    dialog: Option<u32>,
}

impl RingCtx {
    const MAIN: RingCtx = RingCtx {
        in_window: false,
        window: None,
        dialog: None,
    };

    /// The context a stop at this point in the walk belongs to: a dialog (its
    /// modal content) over a window over the main app.
    fn stop_context(&self) -> StopContext {
        match self.dialog {
            Some(d) => StopContext::Dialog(d),
            None => match self.window {
                Some(h) => StopContext::Window(h),
                None => StopContext::Main,
            },
        }
    }
}

/// One widget the keyboard ring can move to: its id, the surface it belongs
/// to (the main app's and a panel's id spaces overlap, so the surface is
/// part of the identity), its kind, and the context the ring is contained to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FocusStop {
    id: u32,
    owner: Surface,
    kind: StopKind,
    context: StopContext,
}

/// The window handle of a positioned container: the id of a content slot in
/// its subtree (a container whose id is an opened entry's handle). `None` if
/// the container holds no open entry (a positioned container that is not a
/// window).
fn window_handle(node: &Tree, panels: &[(u32, &Tree)]) -> Option<u32> {
    match node {
        Tree::Row(id, _, _, children)
        | Tree::Column(id, _, _, children)
        | Tree::Grid(id, _, _, children) => {
            if let Some(i) = id {
                if panels.iter().any(|(h, _)| *h == *i) {
                    return Some(*i);
                }
            }
            children.iter().find_map(|c| window_handle(c, panels))
        }
        _ => None,
    }
}

/// The open entries' handles and trees: what the ring's walk needs from a
/// panel (the handle for content-slot detection, the tree to inline).
fn panel_refs(panels: &[Panel]) -> Vec<(u32, &Tree)> {
    panels.iter().map(|p| (p.handle, &p.tree)).collect()
}

/// The tree's tab stops, in pre-order: every actionable widget — a button,
/// an input, a link, a picker, a dialog's content, and an actionable
/// container (a grid tile, or a window's title bar, close marker, or grip).
/// A content slot (a container whose id is an opened entry's handle) inlines
/// that panel's stops in its place, owned by the panel. A positioned container
/// and everything under it is a window. Each stop is tagged with the context
/// the ring is contained to: the main app, a window (by handle), or a dialog
/// (by id). A widget the component gave no id is unaddressable (the WIT
/// identity note), so it is not a stop.
fn focus_stops(
    node: &Tree,
    surface: Surface,
    has_registry: bool,
    ctx: &RingCtx,
    panels: &[(u32, &Tree)],
    out: &mut Vec<FocusStop>,
) {
    match node {
        Tree::Button(id, ..) => {
            if let Some(i) = id {
                out.push(FocusStop {
                    id: *i,
                    owner: surface,
                    kind: StopKind::Button,
                    context: ctx.stop_context(),
                });
            }
        }
        Tree::Input(id, ..) => {
            if let Some(i) = id {
                out.push(FocusStop {
                    id: *i,
                    owner: surface,
                    kind: StopKind::Input,
                    context: ctx.stop_context(),
                });
            }
        }
        Tree::Link(id, ..) => {
            if let Some(i) = id {
                out.push(FocusStop {
                    id: *i,
                    owner: surface,
                    kind: StopKind::Link,
                    context: ctx.stop_context(),
                });
            }
        }
        Tree::Row(id, _, style, children)
        | Tree::Column(id, _, style, children)
        | Tree::Grid(id, _, style, children) => {
            // A content slot (id = an opened entry's handle): inline that
            // panel's stops in its place, owned by the panel. A panel runs a
            // demo, not a multi-component app, so its tree seats no panels.
            // The slot's ring context carries over (its stops are the
            // window's, not the main app's).
            if let Some(i) = id {
                if let Some((handle, tree)) = panels.iter().find(|(h, _)| *h == *i) {
                    focus_stops(tree, Surface::Panel(*handle), false, ctx, &[], out);
                    return;
                }
            }
            // An actionable container with an id is a stop. A pointer grid
            // tile (a registry host, outside a window): enter opens its
            // entry. A pointer container in a window (its close marker):
            // enter clicks it (a close). A grab/resize container (a window's
            // title bar, its grip): a stop with a ring; no activation, but
            // arrows move and resize the window.
            if let Some(i) = id {
                if is_actionable(style) {
                    let kind = if is_tile(style) {
                        if has_registry && !ctx.in_window {
                            StopKind::Tile
                        } else {
                            StopKind::Clicker
                        }
                    } else {
                        StopKind::Chrome
                    };
                    out.push(FocusStop {
                        id: *i,
                        owner: surface,
                        kind,
                        context: ctx.stop_context(),
                    });
                }
            }
            // A positioned container is a window root: its handle is a
            // content slot in its subtree. Everything under it (and the
            // slot's inlined content) is in the window's context.
            let in_window = ctx.in_window || style.positioned;
            let window = if style.positioned && ctx.window.is_none() {
                window_handle(node, panels)
            } else {
                ctx.window
            };
            let child = RingCtx {
                in_window,
                window,
                dialog: ctx.dialog,
            };
            for c in children {
                focus_stops(c, surface, has_registry, &child, panels, out);
            }
        }
        // Text and images are display-only.
        Tree::Text(..) | Tree::Image(..) => {}
        Tree::Picker(id, ..) => {
            if let Some(i) = id {
                out.push(FocusStop {
                    id: *i,
                    owner: surface,
                    kind: StopKind::Picker,
                    context: ctx.stop_context(),
                });
            }
        }
        // A dialog's content is modal: its stops belong to the dialog's
        // context, and the ring wraps within it. An id-less dialog inherits
        // the enclosing context (it has no identity to contain to).
        Tree::Dialog(id, _, _, children) => {
            let dialog = match id {
                Some(d) => Some(*d),
                None => ctx.dialog,
            };
            let child = RingCtx { dialog, ..*ctx };
            for c in children {
                focus_stops(c, surface, has_registry, &child, panels, out);
            }
        }
    }
}

/// The context the ring is in: a dialog (modal — its content contains the
/// ring even when the ring was last on the main-app stop that opened it),
/// else the focused stop's context (a window's, or the main app's when the
/// ring is not on a stop).
fn active_context(stops: &[FocusStop], focused: Option<(u32, Surface)>) -> StopContext {
    if let Some(s) = stops
        .iter()
        .find(|s| matches!(s.context, StopContext::Dialog(_)))
    {
        return s.context;
    }
    match focused.and_then(|f| stops.iter().find(|s| (s.id, s.owner) == f)) {
        Some(s) => s.context,
        None => StopContext::Main,
    }
}

/// The ring's next target: the neighbor of `focused` within its context
/// (wrapping at both ends; `shift` goes back), or the context's first stop
/// (or its last, with shift) when the ring is not on one of the context's
/// stops (a stale focus is dropped with it, and a dialog is entered from
/// anywhere). `None` when the context holds no stops.
fn ring_next(
    stops: &[FocusStop],
    focused: Option<(u32, Surface)>,
    shift: bool,
) -> Option<(u32, Surface)> {
    if stops.is_empty() {
        return None;
    }
    let ctx = active_context(stops, focused);
    let ctx_stops: Vec<&FocusStop> = stops.iter().filter(|s| s.context == ctx).collect();
    let n = ctx_stops.len();
    if n == 0 {
        return None;
    }
    let pos = focused.and_then(|f| ctx_stops.iter().position(|s| (s.id, s.owner) == f));
    let idx = match pos {
        Some(i) => (i + if shift { n - 1 } else { 1 }) % n,
        None => {
            if shift {
                n - 1
            } else {
                0
            }
        }
    };
    let s = &ctx_stops[idx];
    Some((s.id, s.owner))
}

/// The iced widget id of the input on `surface` with `id`: a surface-
/// qualified name, so the main app's and a panel's id spaces do not collide
/// (and `operation::focus` targets one field, not both).
fn input_iced_id(surface: Surface, id: u32) -> iced::widget::Id {
    iced::widget::Id::from(match surface {
        Surface::Main => format!("waui:input:{id}"),
        Surface::Panel(handle) => format!("waui:input:{handle}:{id}"),
    })
}

fn picker_iced_id(surface: Surface, id: u32) -> iced::widget::Id {
    iced::widget::Id::from(match surface {
        Surface::Main => format!("waui:picker:{id}"),
        Surface::Panel(handle) => format!("waui:picker:{handle}:{id}"),
    })
}

/// The href of the link with `id`, wherever it sits in `tree` (a single
/// component's tree; the caller resolves the surface).
fn link_href_in(node: &Tree, id: u32) -> Option<&str> {
    match node {
        Tree::Link(lid, _, href, _) if *lid == Some(id) => Some(href.as_str()),
        Tree::Row(_, _, _, children)
        | Tree::Column(_, _, _, children)
        | Tree::Grid(_, _, _, children) => children.iter().find_map(|c| link_href_in(c, id)),
        _ => None,
    }
}

/// Whether the keyboard ring is on the node with `id` on `surface`. The main
/// app's and a panel's id spaces overlap, so the surface is part of the match
/// (both trees are mapped with the same focus; only its owner draws the
/// ring).
fn focused_here(focus: Option<(u32, Surface)>, surface: Surface, id: u32) -> bool {
    focus == Some((id, surface))
}

/// Whether the node with `id` on `surface` is one of the tree's tab stops
/// (a button, an input, a link, or an actionable container). A press is a
/// focus, so the ring follows it.
fn is_stop(state: &State, surface: Surface, id: u32) -> bool {
    let host = state.store.data();
    let has_registry = !host.entries.is_empty();
    let mut stops = Vec::new();
    match surface {
        Surface::Main => {
            focus_stops(
                &state.tree,
                Surface::Main,
                has_registry,
                &RingCtx::MAIN,
                &panel_refs(&host.panels),
                &mut stops,
            );
        }
        Surface::Panel(handle) => {
            // The panel is a window's content: its actionable containers are
            // stops. The context does not affect the id/owner match.
            let ctx = RingCtx {
                in_window: true,
                ..RingCtx::MAIN
            };
            if let Some(panel) = host.panels.iter().find(|p| p.handle == handle) {
                focus_stops(
                    &panel.tree,
                    Surface::Panel(handle),
                    false,
                    &ctx,
                    &[],
                    &mut stops,
                );
            }
        }
    }
    stops.iter().any(|s| s.id == id && s.owner == surface)
}

/// The app's open-entry import added a window: move the ring into it (its
/// first content stop — the window's chrome is the app's, not the panel's,
/// so the close marker is not the target), as the web and TUI hosts seat
/// their focus. iced's own focus follows the ring: to the field when it
/// lands on one (the keys type into it), cleared otherwise (a stale field
/// would keep them).
fn seat_ring_into_new_window(state: &mut State, before: usize, task: &mut iced::Task<Message>) {
    if state.store.data().panels.len() <= before {
        return;
    }
    let Some(panel) = state.store.data().panels.last() else {
        return;
    };
    let mut stops = Vec::new();
    let ctx = RingCtx {
        in_window: true,
        ..RingCtx::MAIN
    };
    focus_stops(
        &panel.tree,
        Surface::Panel(panel.handle),
        false,
        &ctx,
        &[],
        &mut stops,
    );
    let Some(s) = stops.first() else {
        return;
    };
    // Record the opener: the stop focused when the window opened. On close,
    // the ring re-seats on it (if still a valid stop).
    state.opener = state.focus;
    state.focus = Some((s.id, s.owner));
    *task = match s.kind {
        StopKind::Input => iced::widget::operation::focus(input_iced_id(s.owner, s.id)),
        StopKind::Picker => iced::widget::operation::focus(picker_iced_id(s.owner, s.id)),
        _ => iced::widget::operation::focus(RING_CLEAR_ID),
    };
}

/// The component's focus directive (a node id from `view`): when it changes,
/// move the ring to the stop it names. The host still owns user-driven focus
/// (tab, the arrow keys, the mouse); this only seeds or redirects the ring.
/// A directive of `none` (the component dropped it) leaves the ring where the
/// user put it. `task` moves iced's own focus to follow the ring (to the field
/// when it lands on one, cleared otherwise).
fn apply_directed_focus(state: &mut State, task: &mut iced::Task<Message>) {
    if state.directed == state.last_directed {
        return;
    }
    state.last_directed = state.directed;
    let Some(id) = state.directed else {
        return;
    };
    // The directive comes from the main component, whose id space is the main
    // surface (a panel's id space is separate and its directive is not read
    // here). Find the stop it names; a rebuild that dropped it is a no-op.
    let host = state.store.data();
    let has_registry = !host.entries.is_empty();
    let mut stops = Vec::new();
    focus_stops(
        &state.tree,
        Surface::Main,
        has_registry,
        &RingCtx::MAIN,
        &panel_refs(&host.panels),
        &mut stops,
    );
    let Some(s) = stops
        .iter()
        .find(|s| s.id == id && s.owner == Surface::Main)
    else {
        return;
    };
    state.focus = Some((s.id, s.owner));
    *task = match s.kind {
        StopKind::Input => iced::widget::operation::focus(input_iced_id(s.owner, s.id)),
        StopKind::Picker => iced::widget::operation::focus(picker_iced_id(s.owner, s.id)),
        _ => iced::widget::operation::focus(RING_CLEAR_ID),
    };
}

/// A stop's kind on its surface, if the stop is still there: the main tree
/// (the windows' content inlined at their slots) or the window's own tree.
/// `None` when the stop is gone (its window closed, or a rebuild dropped it).
fn stop_on_surface(state: &State, id: u32, surface: Surface) -> Option<StopKind> {
    let host = state.store.data();
    let has_registry = !host.entries.is_empty();
    let mut stops = Vec::new();
    match surface {
        Surface::Main => focus_stops(
            &state.tree,
            Surface::Main,
            has_registry,
            &RingCtx::MAIN,
            &panel_refs(&host.panels),
            &mut stops,
        ),
        Surface::Panel(handle) => {
            let ctx = RingCtx {
                in_window: true,
                ..RingCtx::MAIN
            };
            if let Some(panel) = host.panels.iter().find(|p| p.handle == handle) {
                focus_stops(
                    &panel.tree,
                    Surface::Panel(handle),
                    false,
                    &ctx,
                    &[],
                    &mut stops,
                );
            }
        }
    }
    stops
        .into_iter()
        .find(|s| s.id == id && s.owner == surface)
        .map(|s| s.kind)
}

/// Re-seat the ring on the opener after a window closes: the ring returns
/// to the stop it was on when that window opened, instead of resetting to
/// the start of the main ring. A stop that survived the close keeps the
/// ring: only a window that had the ring loses it. A stale opener (a stop
/// inside a closed window) drops the ring, as a stale focus does on a tab.
/// iced's own focus follows the ring, as a tab does: to the field when the
/// ring lands on one, cleared otherwise. The trees must be current (a close
/// can restructure the main tree): call this after the diffs.
fn reseat_after_close(state: &mut State, before: usize, task: &mut iced::Task<Message>) {
    if state.store.data().panels.len() >= before {
        return; // no window closed
    }
    // The ring's own stop, validated on the current trees: it survived the
    // close, so the ring stays where it is.
    let focus = state.focus;
    if focus.is_some_and(|(id, surface)| stop_on_surface(state, id, surface).is_some()) {
        return;
    }
    let Some((id, surface)) = state.opener.take() else {
        state.focus = None;
        *task = iced::widget::operation::focus(RING_CLEAR_ID);
        return;
    };
    let Some(kind) = stop_on_surface(state, id, surface) else {
        state.focus = None;
        *task = iced::widget::operation::focus(RING_CLEAR_ID);
        return;
    };
    state.focus = Some((id, surface));
    *task = match kind {
        StopKind::Input => iced::widget::operation::focus(input_iced_id(surface, id)),
        StopKind::Picker => iced::widget::operation::focus(picker_iced_id(surface, id)),
        _ => iced::widget::operation::focus(RING_CLEAR_ID),
    };
}

/// Whether a node is a positioned container (a window).
fn is_positioned(node: &Tree) -> bool {
    matches!(
        node,
        Tree::Row(_, _, s, _) | Tree::Column(_, _, s, _) | Tree::Grid(_, _, s, _)
            if s.positioned
    )
}

/// A node's stacking order (a positioned container's `z`; `0` for the rest).
fn z_of(node: &Tree) -> u32 {
    match node {
        Tree::Row(_, _, s, _) | Tree::Column(_, _, s, _) | Tree::Grid(_, _, s, _) => s.z,
        _ => 0,
    }
}

/// Instantiate the component and build the initial retained node list and
/// widget tree from its `view()` snapshot. `page` is read by the first
/// `view()` (the component caches the `has-page` result), so it must be the
/// host's final value here, not patched in afterwards.
pub fn new_state(
    engine: &Engine,
    component: &Component,
    entries: Vec<EntrySpec>,
    injected: Vec<Injected>,
    fake_now: Option<(u64, u64)>,
    assets: BTreeMap<String, Vec<u8>>,
    components: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    page: bool,
) -> State {
    let mut linker = Linker::new(engine);
    App::add_to_linker::<_, HasSelf<_>>(&mut linker, |host| host)
        .expect("failed to link world imports");

    let wake = Arc::new(Mutex::new(Wake::default()));
    let mut store = Store::new(
        engine,
        Host {
            wake: wake.clone(),
            fake_now,
            fake_calls: 0,
            engine: engine.clone(),
            linker: linker.clone(),
            entries,
            components,
            assets,
            panels: Vec::new(),
            next_handle: HANDLE_BASE,
            embedded: false,
            page,
        },
    );
    let app =
        App::instantiate(&mut store, component, &linker).expect("failed to instantiate component");

    let (nodes, focus) = app
        .call_view(&mut store)
        .expect("failed to get initial view");
    let retained = Retained::from_view(nodes);
    let tree = build_tree(retained.nodes());

    let mut state = State {
        app,
        store,
        retained,
        tree,
        wake,
        pending: injected,
        pointer_pos: (0.0, 0.0),
        press: None,
        focus: None,
        opener: None,
        directed: focus,
        last_directed: None,
    };
    // Seed the ring on the stop the component named, so the first frame shows
    // it. No iced focus move here (no task at bootstrap): a button needs none,
    // and an input's is set on the first update.
    apply_directed_focus(&mut state, &mut iced::Task::none());
    state
}

/// Apply the `--click`, `--double-click`, `--close`, and `--key` injections, in
/// argument order, and the components' resulting diffs, rebuilding the
/// trees that changed. The windowed host does this on the first tick; the
/// dump path does it before rendering. The startup snapshot precedes it
/// (a multi-component app fetches its registry on first view, so a
/// double-click looks up the registry that view fetched).
pub fn apply_pending(state: &mut State, task: &mut iced::Task<Message>) {
    if state.pending.is_empty() {
        return;
    }
    let injections = std::mem::take(&mut state.pending);
    for inj in injections {
        let before = state.store.data().panels.len();
        match inj {
            Injected::Click(id) => {
                state
                    .app
                    .call_on_click(&mut state.store, id)
                    .expect("on-click() failed");
            }
            Injected::DoubleClick(id) => {
                state
                    .app
                    .call_on_double_click(&mut state.store, id)
                    .expect("on-double-click() failed");
                seat_ring_into_new_window(state, before, task);
            }
            Injected::Close(handle) => {
                state.store.data_mut().panels.retain(|p| p.handle != handle);
                state
                    .app
                    .call_on_window_close(&mut state.store, handle)
                    .expect("on-window-close() failed");
            }
            Injected::Key(name) => {
                // Routes to the app, as the keyboard forward does (the window
                // manager is the main component).
                state
                    .app
                    .call_on_key(&mut state.store, &name)
                    .expect("on-key() failed");
            }
        }
        // The refresh the event caused (a close restructures the main tree),
        // then the close's re-seat on the opener, on the current trees.
        diff_main(state);
        diff_panels(state);
        reseat_after_close(state, before, task);
    }
}

/// The main app's refresh: rebuild its tree when the component reports a
/// change (an empty diff skips the rebuild).
///
/// A content-only diff is applied in place; a structural diff re-queries
/// `view`. The split follows the WIT identity note: a diff cannot carry
/// id-less nodes, so a structural change (which may add or move one — a
/// window's title-bar label) must come from the snapshot, which is always
/// the full tree (the WIT's re-query fallback).
fn diff_main(state: &mut State) {
    let mutations = state
        .app
        .call_changes(&mut state.store)
        .expect("changes() failed");
    if mutations.is_empty() {
        return;
    }
    if state.retained.is_content_only(&mutations) {
        // The diff carries no focus id: the directive is unchanged, so the
        // host's ring keeps whatever the user (or a prior directive) set.
        state.retained.apply(&mutations);
    } else {
        let (nodes, focus) = state
            .app
            .call_view(&mut state.store)
            .expect("view() failed");
        state.directed = focus;
        state.retained = Retained::from_view(nodes);
    }
    state.tree = build_tree(state.retained.nodes());
}

/// The panels' refresh: rebuild each panel that was driven, with the same
/// content-only/structural split as [`diff_main`].
fn diff_panels(state: &mut State) {
    let driven = state
        .store
        .data()
        .panels
        .iter()
        .map(|p| p.pending)
        .collect::<Vec<_>>();
    if driven.iter().any(|&d| d) {
        let panels = &mut state.store.data_mut().panels;
        for (p, &d) in panels.iter_mut().zip(&driven) {
            if !d {
                continue;
            }
            p.pending = false;
            let mutations = p.app.call_changes(&mut p.store).expect("changes() failed");
            if mutations.is_empty() {
                continue;
            }
            if p.retained.is_content_only(&mutations) {
                p.retained.apply(&mutations);
            } else {
                let (nodes, _focus) = p.app.call_view(&mut p.store).expect("view() failed");
                p.retained = Retained::from_view(nodes);
            }
            p.tree = build_tree(p.retained.nodes());
        }
    }
}

/// Load the symbol font into the global font database, once per process.
///
/// The bundled Fira Sans lacks the todo's ○, ✓, and ✕, so those glyphs come
/// from here. Natively the live window instead falls back to a system font;
/// the browser loads no system fonts, so its live window needs this. The
/// bytes are bundled, which keeps the render platform-stable.
fn load_symbol_font() {
    static LOADED: Once = Once::new();
    LOADED.call_once(|| {
        let mut system = iced_graphics::text::font_system()
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        system
            .raw()
            .db_mut()
            .load_font_source(fontdb::Source::Binary(std::sync::Arc::new(
                include_bytes!("../fonts/waui-symbols.ttf").to_vec(),
            )));
    });
}

/// The dump must render identically on every machine. Iced's font database
/// holds the system fonts too, and the bundled Fira Sans lacks the todo's
/// checkbox and delete symbols, so those glyphs would fall back to a system
/// font that differs per platform. Prune the database to the bundled fonts,
/// then load the symbol font that covers the glyphs Fira lacks.
///
/// On wasm32 the prune is a no-op (fontdb loads no system fonts there).
fn pin_dump_fonts() {
    // Scope the prune so its write lock is dropped before
    // `load_symbol_font` re-acquires it; an `RwLock` is not reentrant.
    {
        let mut system = iced_graphics::text::font_system()
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let db = system.raw().db_mut();
        // Keep only the bundled fonts (loaded from bytes); drop the system
        // fonts (loaded from files).
        let drop: Vec<fontdb::ID> = db
            .faces()
            .filter(|face| !matches!(face.source, fontdb::Source::Binary(_)))
            .map(|face| face.id)
            .collect();
        for id in drop {
            db.remove_face(id);
        }
    }
    load_symbol_font();
}

/// The headless renderer: the window's own `Renderer` with the surface
/// replaced by iced's software (`tiny-skia`) backend, so no window,
/// display, or GPU is needed.
fn create_headless_renderer() -> Option<iced::Renderer> {
    use iced_core::renderer::Headless;

    // The `Headless` `new`, fully qualified: the single-backend
    // `iced_tiny_skia::Renderer` (the wasm32 build) also has an inherent
    // 2-argument `new`, which would otherwise shadow it. The trait's `new`
    // is an `async fn` that resolves to `Option<Self>` on every backend,
    // so one `block_on` drives it.
    let renderer = <iced::Renderer as Headless>::new(
        iced::Font::with_name("Fira Sans"),
        16.0.into(),
        Some("tiny-skia"),
    );
    #[cfg(not(target_arch = "wasm32"))]
    {
        // The executor blocks on the renderer's creation (synchronous with
        // the tiny-skia backend; no GPU is touched).
        use iced::executor::Executor;
        let executor = iced::executor::Default::new().expect("failed to create an executor");
        executor.block_on(renderer)
    }
    #[cfg(target_arch = "wasm32")]
    {
        // The `Executor` trait has no `block_on` on wasm32 (it would need
        // an event loop); the tiny-skia backend is a synchronous
        // constructor, so a plain one drives it to completion.
        futures::executor::block_on(renderer)
    }
}

/// Render the current view to a PNG, headless: no window, no display, no
/// GPU.
///
/// Text renders with the bundled Fira Sans (the `fira-sans` feature)
/// rather than a system font: a CI machine may have none, and the dump
/// must be stable to be a useful check. `pin_dump_fonts` prunes the font
/// database so the few glyphs Fira lacks also come from bundled bytes;
/// the window keeps the system fonts.
///
/// The render is the window's own path with the surface replaced by iced's
/// `Headless` renderer: the same `UserInterface` layout and draw, then
/// `screenshot` rasterizes the recorded layers into a pixel buffer. The
/// buffer is unpremultiplied RGBA at the canvas's logical size, 1x.
pub fn render_png(state: &State) -> (u32, u32, Vec<u8>) {
    let size = canvas_size(!state.store.data().entries.is_empty());
    let (width, height, rgba) = render_rgba(view(state), size);

    let mut png = Vec::new();
    let mut encoder = png::Encoder::new(&mut png, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut frame = encoder
        .write_header()
        .expect("failed to write the PNG header");
    frame
        .write_image_data(&rgba)
        .expect("failed to write the PNG");
    drop(frame);
    (width, height, png)
}

/// The frame's pixels (RGBA) for a built element at `size`: the layout,
/// update, and draw path `render_png` runs, without the PNG encoding. The
/// `update` (no events) collects any overlay: a dialog renders exclusively
/// through its overlay, never in flow, and `build` alone leaves it unset, so
/// a dialog would be missing from the frame.
fn render_rgba(element: iced::Element<'_, Message>, size: iced::Size) -> (u32, u32, Vec<u8>) {
    use iced_core::renderer::Headless;

    pin_dump_fonts();

    let mut renderer = create_headless_renderer().expect("no headless renderer");

    let mut ui = iced_runtime::user_interface::UserInterface::build(
        element,
        size,
        iced_runtime::user_interface::Cache::new(),
        &mut renderer,
    );
    let mut clipboard = iced_core::clipboard::Null;
    let mut messages = Vec::new();
    ui.update(
        &[],
        iced::mouse::Cursor::Unavailable,
        &mut renderer,
        &mut clipboard,
        &mut messages,
    );
    let style = theme::style();
    ui.draw(
        &mut renderer,
        &theme::theme(),
        &iced_runtime::core::renderer::Style {
            text_color: style.text_color,
        },
        iced::mouse::Cursor::Unavailable,
    );

    let width = size.width as u32;
    let height = size.height as u32;
    let rgba = renderer.screenshot(iced::Size::new(width, height), 1.0, style.background_color);
    (width, height, rgba)
}

/// Drive the component of `surface` (the main app, or the panel with
/// `handle`); a panel it drives is marked for a diff.
fn drive_app(state: &mut State, surface: Surface, drive: impl Fn(&mut App, &mut Store<Host>)) {
    match surface {
        Surface::Main => drive(&mut state.app, &mut state.store),
        Surface::Panel(handle) => {
            let panels = &mut state.store.data_mut().panels;
            if let Some(p) = panels.iter_mut().find(|p| p.handle == handle) {
                drive(&mut p.app, &mut p.store);
                p.pending = true;
            }
        }
    }
}

/// A key as the world's `on-key` takes it (the host's key name): the TUI
/// host's names, so a component sees the same key from both. Modifiers are
/// prefixed in the order Control, Alt, Shift, joined with `+`
/// (`"Shift+Tab"`, `"Control+Alt+Tab"`); a character key's shift is its upper
/// case, not a prefix. An empty string for a key the host has no name for,
/// which is dropped.
fn key_name(key: iced::keyboard::Key, modifiers: iced::keyboard::Modifiers) -> String {
    use iced::keyboard::key::Named;
    let ctrl = modifiers.contains(iced::keyboard::Modifiers::CTRL);
    let alt = modifiers.contains(iced::keyboard::Modifiers::ALT);
    let shift = modifiers.contains(iced::keyboard::Modifiers::SHIFT);
    match key.as_ref() {
        iced::keyboard::Key::Named(named) => {
            let base = match named {
                Named::Escape => "Escape",
                Named::Enter => "Enter",
                Named::Backspace => "Backspace",
                Named::Tab => "Tab",
                Named::ArrowUp => "ArrowUp",
                Named::ArrowDown => "ArrowDown",
                Named::ArrowLeft => "ArrowLeft",
                Named::ArrowRight => "ArrowRight",
                Named::Delete => "Delete",
                Named::Insert => "Insert",
                Named::Home => "Home",
                Named::End => "End",
                Named::PageUp => "PageUp",
                Named::PageDown => "PageDown",
                // Space is a character: its shift is a no-op, not a prefix.
                Named::Space => return combine(" ".to_string(), ctrl, alt, false),
                _ => return String::new(),
            };
            combine(base.to_string(), ctrl, alt, shift)
        }
        // A character key's shift is its upper case, not a prefix.
        iced::keyboard::Key::Character(c) => {
            let c = c.chars().next().unwrap_or_default();
            let c = if shift && c.is_ascii() {
                c.to_ascii_uppercase()
            } else {
                c
            };
            combine(c.to_string(), ctrl, alt, false)
        }
        iced::keyboard::Key::Unidentified => String::new(),
    }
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

/// An iced widget id that matches no widget: the host assigns no iced
/// ids, so a `focus` to it unfocuses every focusable widget (the
/// operation's contract for a non-matching target). A moved ring leaves
/// any iced focus (a clicked input): a key follows the ring, not a stale
/// caret.
const RING_CLEAR_ID: &str = "waui:tile-ring";

pub fn update(state: &mut State, message: Message) -> iced::Task<Message> {
    // An event always wakes the component it landed on. A tick wakes a
    // component only when its requested period has elapsed (0 = never);
    // iced's own clock is coarse (50ms), so the gate, not the timer, sets
    // the cadence.
    let mut main_woke = false;
    let mut task = iced::Task::none();

    // `--click`, `--double-click`, `--close`, and `--key` injections take the same
    // path as the pointer: applied on the first tick.
    apply_pending(state, &mut task);
    // The panel count before this message: a window the message closes re-seats
    // the ring on the opener, after the refresh (the close can restructure
    // the main tree, and the opener must be validated on the current trees).
    let before = state.store.data().panels.len();
    match message {
        Message::Click(surface, id) => {
            // A click on a button is a focus (the web host's click does the
            // same): the ring moves to it. iced's own focus (a text
            // input's) clears with it — a button is not focusable, so a
            // focused field would otherwise keep the keys.
            state.focus = Some((id, surface));
            task = iced::widget::operation::focus(RING_CLEAR_ID);
            // A click inside a window's content also raises the window: a
            // button captures its press (the canvas never sees it), so the
            // click is the press. Report it to the main app with the slot's
            // id (the handle) before the click, as the web host's mousedown
            // precedes its click, and let the component raise its window.
            if let Surface::Panel(handle) = surface {
                let (x, y) = state.pointer_pos;
                drive_app(state, Surface::Main, |app, store| {
                    app.call_on_pointer_down(store, handle, x as u32, y as u32)
                        .expect("on-pointer-down() failed");
                });
                main_woke = true;
            }
            drive_app(state, surface, |app, store| {
                app.call_on_click(store, id).expect("on-click() failed");
            });
            main_woke |= surface == Surface::Main;
            // A button captures its release, so the canvas never sees it:
            // end any tracked press here, or the component's drag state
            // outlives the button.
            if let Some((s, _, _, _)) = state.press.take() {
                let (x, y) = state.pointer_pos;
                drive_app(state, s, |app, store| {
                    app.call_on_pointer_up(store, x as u32, y as u32)
                        .expect("on-pointer-up() failed");
                });
                main_woke |= s == Surface::Main;
            }
        }
        // An edit always wakes the component: it re-derives the field's
        // content from the buffer it stores, and the diff carries it. A
        // typed character proves iced's focus is on the field: the ring
        // moves to it (a click on a second field, or a rebuild, may have
        // left it elsewhere).
        Message::Text(surface, id, text) => {
            state.focus = Some((id, surface));
            drive_app(state, surface, |app, store| {
                app.call_on_text(store, id, &text)
                    .expect("on-text() failed");
            });
            main_woke |= surface == Surface::Main;
        }
        // A focused input's enter: the world's `on-input-submit`. The buffer
        // is as the component last saw it through `on-text`; the component
        // decides what a submit does.
        Message::InputSubmit(surface, id) => {
            drive_app(state, surface, |app, store| {
                app.call_on_input_submit(store, id)
                    .expect("on-input-submit() failed");
            });
            main_woke |= surface == Surface::Main;
        }
        // A picker selection: the host tells the component through
        // `on-select`. The picker's `selected` is the component's; this
        // carries only the user's choice.
        Message::PickerSelect(surface, id, index) => {
            let before = state.store.data().panels.len();
            drive_app(state, surface, |app, store| {
                app.call_on_select(store, id, index)
                    .expect("on-select() failed");
            });
            main_woke |= surface == Surface::Main;
            // The selection opened a window (a panel): seat the ring into it,
            // as a tile double-click does.
            seat_ring_into_new_window(state, before, &mut task);
        }
        // A node of the main app was double-activated: the app opens the
        // entry's panel through the open-entry import.
        Message::DoubleClick(id) => {
            let before = state.store.data().panels.len();
            state
                .app
                .call_on_double_click(&mut state.store, id)
                .expect("on-double-click() failed");
            main_woke = true;
            seat_ring_into_new_window(state, before, &mut task);
        }
        // A press over a node: report it (the component raises a window and
        // starts a drag or resize) and track it for the release. A press is
        // a focus (the web host's mousedown does the same): the ring moves
        // to the node when it is a stop, and clears otherwise; iced's own
        // focus (a text input's) clears with it (a container is not
        // focusable).
        Message::PointerDown(surface, id) => {
            let (x, y) = state.pointer_pos;
            state.press = Some((surface, id, x, y));
            state.focus = if is_stop(state, surface, id) {
                Some((id, surface))
            } else {
                None
            };
            task = iced::widget::operation::focus(RING_CLEAR_ID);
            drive_app(state, surface, |app, store| {
                app.call_on_pointer_down(store, id, x as u32, y as u32)
                    .expect("on-pointer-down() failed");
            });
            main_woke |= surface == Surface::Main;
            // A press inside a window's content also raises the window: the
            // slot is the main app's node (id = the handle), so report the
            // press to the main app with it, and let the component raise its
            // window.
            if let Surface::Panel(handle) = surface {
                drive_app(state, Surface::Main, |app, store| {
                    app.call_on_pointer_down(store, handle, x as u32, y as u32)
                        .expect("on-pointer-down() failed");
                });
                main_woke = true;
            }
        }
        // A held-button movement: the pointer's position, to the surface
        // that owns the press (a window drag or resize).
        Message::PointerMove(x, y) => {
            state.pointer_pos = (x, y);
            if let Some((surface, _, _, _)) = state.press {
                drive_app(state, surface, |app, store| {
                    app.call_on_pointer_move(store, x as u32, y as u32)
                        .expect("on-pointer-move() failed");
                });
                main_woke |= surface == Surface::Main;
            }
        }
        // A release: end the tracked press; a press released where it
        // started (within a few pixels) is a click, a drag is not.
        Message::PointerUp => {
            if let Some((surface, id, px, py)) = state.press.take() {
                let (x, y) = state.pointer_pos;
                drive_app(state, surface, |app, store| {
                    app.call_on_pointer_up(store, x as u32, y as u32)
                        .expect("on-pointer-up() failed");
                });
                main_woke |= surface == Surface::Main;
                if (x - px).abs() + (y - py).abs() <= 4.0 {
                    drive_app(state, surface, |app, store| {
                        app.call_on_click(store, id).expect("on-click() failed");
                    });
                    main_woke |= surface == Surface::Main;
                }
            }
        }
        // A link activation: the host opens the URL itself and never tells
        // the component (the host owns the opening), so no wake, no diff.
        // A click is a focus: the ring moves to the link when it is a stop
        // (an id'd one), and clears otherwise.
        Message::OpenUrl(surface, id, url) => {
            state.focus = id.map(|id| (id, surface));
            open_url(&url);
        }
        // A key no focused widget consumed (`listen` filters it): a key
        // into a focused text input is the input's, so it never gets here.
        Message::Key(key, modifiers) => {
            use iced::keyboard::key::Named;
            let shift = modifiers.contains(iced::keyboard::Modifiers::SHIFT);
            let ctrl = modifiers.contains(iced::keyboard::Modifiers::CTRL);
            let is_tab = matches!(key.as_ref(), iced::keyboard::Key::Named(Named::Tab));
            let is_activate = matches!(
                key.as_ref(),
                iced::keyboard::Key::Named(Named::Enter | Named::Space)
            );
            let is_arrow = matches!(
                key.as_ref(),
                iced::keyboard::Key::Named(
                    Named::ArrowUp | Named::ArrowDown | Named::ArrowLeft | Named::ArrowRight
                )
            );
            let has_registry = !state.store.data().entries.is_empty();
            let mut stops = Vec::new();
            focus_stops(
                &state.tree,
                Surface::Main,
                has_registry,
                &RingCtx::MAIN,
                &panel_refs(&state.store.data().panels),
                &mut stops,
            );
            let focused = state.focus;
            // A focused stop still in the tree: the ring owns the key (tab
            // moves it, enter/space activate it); it is not forwarded.
            let in_ring = focused.is_some_and(|f| stops.iter().any(|s| (s.id, s.owner) == f));
            // The focused stop's kind: how an activation key drives it, and
            // whether an arrow moves or resizes it.
            let kind = focused
                .and_then(|f| stops.iter().find(|s| (s.id, s.owner) == f))
                .map(|s| s.kind);
            // A tab held with control is the window-switching chord, which
            // the component owns, so it does not move the ring.
            if is_tab && !stops.is_empty() && !ctrl {
                // Move the ring (wrapping; shift goes back), or start it
                // when it is not on a stop yet (a stale focus is dropped
                // with it). The ring is host-local: iced's own focus (a
                // text input's) is cleared with it, except when the ring
                // lands on the input — then iced's focus goes to the field,
                // so its keys type into it.
                state.focus = ring_next(&stops, focused, shift);
                let kind = state
                    .focus
                    .and_then(|f| stops.iter().find(|s| (s.id, s.owner) == f))
                    .map(|s| s.kind);
                task = match kind {
                    Some(StopKind::Input) => {
                        let (id, owner) = state.focus.unwrap();
                        iced::widget::operation::focus(input_iced_id(owner, id))
                    }
                    Some(StopKind::Picker) => {
                        let (id, owner) = state.focus.unwrap();
                        iced::widget::operation::focus(picker_iced_id(owner, id))
                    }
                    _ => iced::widget::operation::focus(RING_CLEAR_ID),
                };
            } else if is_activate && in_ring {
                // Activate the focused stop per its kind: a tile opens its
                // entry (a double-activation), a button and a window's
                // close marker are clicked, a link opens its URL (the host
                // owns the opening); an input has no activation (a focused
                // field's keys are the field's, so it never gets here).
                let (id, owner) = focused.unwrap();
                match kind {
                    Some(StopKind::Tile) => {
                        state
                            .app
                            .call_on_double_click(&mut state.store, id)
                            .expect("on-double-click() failed");
                        main_woke = true;
                        seat_ring_into_new_window(state, before, &mut task);
                    }
                    Some(StopKind::Button) | Some(StopKind::Clicker) => {
                        drive_app(state, owner, |app, store| {
                            app.call_on_click(store, id).expect("on-click() failed");
                        });
                        main_woke |= owner == Surface::Main;
                    }
                    Some(StopKind::Link) => {
                        let href = match owner {
                            Surface::Main => link_href_in(&state.tree, id),
                            Surface::Panel(handle) => state
                                .store
                                .data()
                                .panels
                                .iter()
                                .find(|p| p.handle == handle)
                                .and_then(|p| link_href_in(&p.tree, id)),
                        };
                        if let Some(href) = href {
                            open_url(href);
                        }
                    }
                    // An input or a picker the ring is on but iced has not
                    // focused (a click left the keys elsewhere): no host
                    // action. A focused input's or picker's keys are its
                    // own (the widget captures them), so they never get
                    // here.
                    _ => {}
                }
            } else if is_arrow && in_ring && kind == Some(StopKind::Chrome) {
                // An arrow on a window's grab/resize chrome (its title bar,
                // its grip): move or resize the window. The host synthesizes a
                // pointer drag (down at the canvas center, move by the step,
                // up); the id picks move (title bar) vs resize (grip), and only
                // the delta matters, so the press point is the center. Not
                // forwarded to `on-key`; the ring stays (the key is the ring's,
                // not the component's).
                let (id, owner) = focused.unwrap();
                let size = canvas_size(has_registry);
                let (cx, cy) = (size.width / 2.0, size.height / 2.0);
                let step = if shift { 32.0 } else { 8.0 };
                let (dx, dy) = match key.as_ref() {
                    iced::keyboard::Key::Named(Named::ArrowUp) => (0.0, -step),
                    iced::keyboard::Key::Named(Named::ArrowDown) => (0.0, step),
                    iced::keyboard::Key::Named(Named::ArrowLeft) => (-step, 0.0),
                    iced::keyboard::Key::Named(Named::ArrowRight) => (step, 0.0),
                    _ => (0.0, 0.0),
                };
                drive_app(state, owner, |app, store| {
                    app.call_on_pointer_down(&mut *store, id, cx as u32, cy as u32)
                        .expect("on-pointer-down() failed");
                    app.call_on_pointer_move(&mut *store, (cx + dx) as u32, (cy + dy) as u32)
                        .expect("on-pointer-move() failed");
                    app.call_on_pointer_up(&mut *store, (cx + dx) as u32, (cy + dy) as u32)
                        .expect("on-pointer-up() failed");
                });
                main_woke = true;
            } else {
                // A key the host has a name for is the component's (a window
                // manager closes on Escape, and a tab with no stops raises
                // its frontmost window, as the web host forwards it): the
                // ring clears with it (a key to the component is not a key
                // to the ring). A key with no name (a bare modifier: the
                // first half of a chord like shift+tab) is dropped, the ring
                // kept — a shift keydown precedes the tab it modifies.
                let name = key_name(key, modifiers);
                if !name.is_empty() {
                    state.focus = None;
                    state
                        .app
                        .call_on_key(&mut state.store, &name)
                        .expect("on-key() failed");
                    main_woke = true;
                }
            }
        }
        Message::Tick => {
            let mut w = state.wake.lock().unwrap();
            let due = w.rate_ms > 0 && now_ms() >= w.last_wake_ms + w.rate_ms;
            if due {
                w.last_wake_ms = now_ms();
            }
            if due {
                state
                    .app
                    .call_on_tick(&mut state.store)
                    .expect("on-tick() failed");
            }
            main_woke |= due;
            // Each panel: its component's own requested period (a running
            // stopwatch), gated the same way.
            for p in state.store.data_mut().panels.iter_mut() {
                let mut w = p.wake.lock().unwrap();
                let due = w.rate_ms > 0 && now_ms() >= w.last_wake_ms + w.rate_ms;
                if due {
                    w.last_wake_ms = now_ms();
                }
                if due {
                    p.app.call_on_tick(&mut p.store).expect("on-tick() failed");
                    p.pending = true;
                }
            }
        }
    }
    // A window the message closed can restructure the main tree: refresh
    // before the re-seat validates the opener on the current trees.
    if main_woke || state.store.data().panels.len() < before {
        diff_main(state);
    }
    diff_panels(state);
    reseat_after_close(state, before, &mut task);
    // The component's focus directive, applied last so a changed one wins over
    // a window-close re-seat. A no-op while the directive is unchanged.
    apply_directed_focus(state, &mut task);
    task
}

/// Whether the main app's tree has a content slot for `handle` (a container
/// the app gave the id): the panel seats there when it does.
fn slot_in_tree(node: &Tree, handle: u32) -> bool {
    match node {
        Tree::Row(id, _, _, children)
        | Tree::Column(id, _, _, children)
        | Tree::Grid(id, _, _, children) => {
            *id == Some(handle) || children.iter().any(|c| slot_in_tree(c, handle))
        }
        _ => false,
    }
}

pub fn view(state: &State) -> iced::Element<'_, Message> {
    let host = state.store.data();
    view_tree(
        &state.tree,
        !host.entries.is_empty(),
        &host.panels,
        &host.assets,
        state.focus,
    )
}

/// The canvas for one component tree, independent of the app's state: the
/// tree, the registry flag (the tile rule), the panels, the image assets,
/// and the focused tab stop (the keyboard ring, as its id and surface;
/// `None` when the ring is not on this tree — a panel's tree is mapped with
/// the same focus, and only its owner draws the ring). `view` feeds it the
/// state's copy; the cursor test feeds it a hand-built tree.
fn view_tree<'a>(
    tree: &'a Tree,
    has_registry: bool,
    panels: &'a [Panel],
    assets: &'a BTreeMap<String, Vec<u8>>,
    focus: Option<(u32, Surface)>,
) -> iced::Element<'a, Message> {
    use iced::alignment;
    use iced::widget;
    use iced::Length;
    // Fill the canvas and center the app. No padding: a standalone app's
    // title bar and contents reach the canvas edges, and `viewport` (the
    // canvas) is what the component's clamping math expects.
    let main = widget::container(map_tree(
        tree,
        Surface::Main,
        has_registry,
        panels,
        assets,
        focus,
        false,
        WRadius::None,
    ))
    .width(Length::Fill)
    .height(Length::Fill)
    .align_x(alignment::Horizontal::Center)
    .align_y(alignment::Vertical::Center);
    // A full-canvas area: the pointer's position on every move (a press
    // carries none), and the release that no node below reports (a button
    // captures its own).
    let main = widget::MouseArea::new(main)
        .on_move(|p| Message::PointerMove(p.x, p.y))
        .on_release(Message::PointerUp);
    let mut layers = vec![main.into()];
    // A panel the app did not seat (a host-chrome component, which leaves
    // the window's chrome to the host): centered, without chrome. The panel
    // is a window: opaque to the mouse, the rule `map_container` applies to
    // the component's own windows.
    for panel in panels {
        if !slot_in_tree(tree, panel.handle) {
            let content = widget::container(map_tree(
                &panel.tree,
                Surface::Panel(panel.handle),
                false,
                &EMPTY_PANELS,
                assets,
                focus,
                false,
                WRadius::None,
            ))
            .width(Length::Fill)
            .height(Length::Fill)
            .align_x(alignment::Horizontal::Center)
            .align_y(alignment::Vertical::Center);
            layers.push(widget::opaque(widget::stack(vec![content.into()])));
        }
    }
    // A host with no panels is the standalone view of today: the stack with
    // its single layer draws the layer alone.
    widget::stack(layers).into()
}

/// A positioned container at a fixed position on the canvas: its content
/// laid out at `(x, y)`, clamped to the canvas. The stack sizes to its base
/// layer (the app), so the positioned container's size only places it;
/// everything else delegates to the content.
struct PanelWidget<'a, Message> {
    content: iced::Element<'a, Message>,
    x: f32,
    y: f32,
}

impl<'a, Message> iced_core::Widget<Message, iced::Theme, iced::Renderer>
    for PanelWidget<'a, Message>
where
    Message: 'a,
{
    fn size(&self) -> iced_core::Size<iced_core::Length> {
        self.content.as_widget().size()
    }

    fn size_hint(&self) -> iced_core::Size<iced_core::Length> {
        self.content.as_widget().size_hint()
    }

    fn layout(
        &mut self,
        tree: &mut iced_core::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced_core::layout::Limits,
    ) -> iced_core::layout::Node {
        let mut node = self.content.as_widget_mut().layout(tree, renderer, limits);
        // Place the panel at its cascade position, clamped to the canvas
        // (a panel wider than the canvas lands at the left edge).
        let max = limits.max();
        let x = self
            .x
            .max(0.0)
            .min((max.width - node.size().width).max(0.0));
        let y = self
            .y
            .max(0.0)
            .min((max.height - node.size().height).max(0.0));
        node.move_to_mut(iced_core::Point::new(x, y));
        node
    }

    fn draw(
        &self,
        tree: &iced_core::widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &iced_core::renderer::Style,
        layout: iced_core::Layout<'_>,
        cursor: iced_core::mouse::Cursor,
        viewport: &iced_core::Rectangle,
    ) {
        self.content
            .as_widget()
            .draw(tree, renderer, theme, style, layout, cursor, viewport);
    }

    fn tag(&self) -> iced_core::widget::tree::Tag {
        self.content.as_widget().tag()
    }

    fn state(&self) -> iced_core::widget::tree::State {
        self.content.as_widget().state()
    }

    fn children(&self) -> Vec<iced_core::widget::Tree> {
        self.content.as_widget().children()
    }

    fn diff(&self, tree: &mut iced_core::widget::Tree) {
        self.content.as_widget().diff(tree);
    }

    fn operate(
        &mut self,
        tree: &mut iced_core::widget::Tree,
        layout: iced_core::Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn iced_core::widget::Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(tree, layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut iced_core::widget::Tree,
        event: &iced_core::Event,
        layout: iced_core::Layout<'_>,
        cursor: iced_core::mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced_core::Clipboard,
        shell: &mut iced_core::Shell<'_, Message>,
        viewport: &iced_core::Rectangle,
    ) {
        self.content.as_widget_mut().update(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &iced_core::widget::Tree,
        layout: iced_core::Layout<'_>,
        cursor: iced_core::mouse::Cursor,
        viewport: &iced_core::Rectangle,
        renderer: &iced::Renderer,
    ) -> iced_core::mouse::Interaction {
        self.content
            .as_widget()
            .mouse_interaction(tree, layout, cursor, viewport, renderer)
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut iced_core::widget::Tree,
        layout: iced_core::Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &iced_core::Rectangle,
        translation: iced_core::Vector,
    ) -> Option<iced_core::overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        self.content
            .as_widget_mut()
            .overlay(tree, layout, renderer, viewport, translation)
    }
}

// ---------------------------------------------------------------------------
// Picker
// ---------------------------------------------------------------------------

use iced_core::text::paragraph::Plain;
use iced_core::text::Renderer as _;
use iced_core::text::{self, Text};
use iced_core::widget::operation;
use iced_core::widget::tree as wtree;
use iced_core::Renderer as _;

/// The renderer's paragraph type (the associated type of the text renderer).
type Para = <iced::Renderer as iced_core::text::Renderer>::Paragraph;

/// The picker's widget state, stored in the iced widget tree.
#[derive(Debug, Default)]
struct PickerState {
    is_open: bool,
    is_focused: bool,
    hovered: Option<usize>,
    is_hovered: bool,
    paragraph: Plain<Para>,
    option_paragraphs: Vec<Plain<Para>>,
}

impl operation::Focusable for PickerState {
    fn is_focused(&self) -> bool {
        self.is_focused
    }

    fn focus(&mut self) {
        self.is_focused = true;
    }

    fn unfocus(&mut self) {
        self.is_focused = false;
        self.is_open = false;
    }
}

/// A picker button: the selected option's label, a caret, and a dropdown
/// menu (an overlay) on click or keyboard.
struct PickerWidget<'a, Message> {
    id: Option<u32>,
    surface: Surface,
    options: Vec<String>,
    selected: u32,
    style: WStyle,
    on_select: std::boxed::Box<dyn Fn(u32, u32) -> Message + 'a>,
}

impl<'a, Message> iced_core::Widget<Message, iced::Theme, iced::Renderer>
    for PickerWidget<'a, Message>
where
    Message: 'a,
{
    fn tag(&self) -> wtree::Tag {
        wtree::Tag::of::<PickerState>()
    }

    fn state(&self) -> wtree::State {
        wtree::State::new(PickerState::default())
    }

    fn size(&self) -> iced_core::Size<iced_core::Length> {
        iced_core::Size {
            width: iced_core::Length::Shrink,
            height: iced_core::Length::Shrink,
        }
    }

    fn size_hint(&self) -> iced_core::Size<iced_core::Length> {
        self.size()
    }

    fn layout(
        &mut self,
        tree: &mut iced_core::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced_core::layout::Limits,
    ) -> iced_core::layout::Node {
        let state = tree.state.downcast_mut::<PickerState>();
        let font = renderer.default_font();
        let text_size = iced_core::Pixels(size_pt(self.style.size));
        let line_height = text::LineHeight::default();
        let padding = iced::Padding {
            top: 6.0,
            right: 16.0,
            bottom: 6.0,
            left: 16.0,
        };
        let lh_px = line_height.to_absolute(text_size).0;

        // Shape the selected label.
        let label = self
            .options
            .get(self.selected as usize)
            .map(|s| s.as_str())
            .unwrap_or("");
        let _ = state.paragraph.update(Text {
            content: label,
            bounds: iced_core::Size::new(f32::INFINITY, lh_px),
            size: text_size,
            line_height,
            font,
            align_x: text::Alignment::Default,
            align_y: iced_core::alignment::Vertical::Center,
            shaping: text::Shaping::default(),
            wrapping: text::Wrapping::default(),
        });

        // Shape the menu options.
        state
            .option_paragraphs
            .resize_with(self.options.len(), Default::default);
        for (opt, para) in self.options.iter().zip(state.option_paragraphs.iter_mut()) {
            let _ = para.update(Text {
                content: opt.as_str(),
                bounds: iced_core::Size::new(f32::INFINITY, lh_px),
                size: text_size,
                line_height,
                font,
                align_x: text::Alignment::Default,
                align_y: iced_core::alignment::Vertical::Center,
                shaping: text::Shaping::default(),
                wrapping: text::Wrapping::default(),
            });
        }

        let max_option_width = state
            .option_paragraphs
            .iter()
            .fold(0.0f32, |w, p| w.max(p.min_width()));
        let label_width = state.paragraph.min_width();
        let caret_width = text_size.0;
        let max_width = max_option_width.max(label_width);

        let intrinsic = iced_core::Size::new(max_width + caret_width + padding.x(), lh_px);
        let size = limits
            .width(iced_core::Length::Shrink)
            .shrink(padding)
            .resolve(
                iced_core::Length::Shrink,
                iced_core::Length::Shrink,
                intrinsic,
            )
            .expand(padding);
        iced_core::layout::Node::new(size)
    }

    fn update(
        &mut self,
        tree: &mut iced_core::widget::Tree,
        event: &iced_core::Event,
        layout: iced_core::Layout<'_>,
        cursor: iced_core::mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn iced_core::Clipboard,
        shell: &mut iced_core::Shell<'_, Message>,
        _viewport: &iced_core::Rectangle,
    ) {
        let state = tree.state.downcast_mut::<PickerState>();
        let bounds = layout.bounds();

        match event {
            iced_core::Event::Mouse(iced_core::mouse::Event::ButtonPressed(
                iced_core::mouse::Button::Left,
            )) => {
                if cursor.position_over(bounds).is_some() {
                    state.is_open = !state.is_open;
                    state.hovered = None;
                    shell.capture_event();
                    shell.request_redraw();
                }
            }
            iced_core::Event::Mouse(iced_core::mouse::Event::CursorEntered) => {
                state.is_hovered = true;
                shell.request_redraw();
            }
            iced_core::Event::Mouse(iced_core::mouse::Event::CursorLeft) => {
                state.is_hovered = false;
                shell.request_redraw();
            }
            iced_core::Event::Keyboard(iced_core::keyboard::Event::KeyPressed {
                key,
                text,
                ..
            }) => {
                if !state.is_focused {
                    return;
                }
                use iced::keyboard::key::Named;
                match key.as_ref() {
                    iced::keyboard::Key::Named(Named::Enter | Named::Space) => {
                        state.is_open = !state.is_open;
                        state.hovered = None;
                        shell.capture_event();
                        shell.request_redraw();
                    }
                    iced::keyboard::Key::Named(Named::Escape) => {
                        if state.is_open {
                            state.is_open = false;
                            shell.capture_event();
                            shell.request_redraw();
                        }
                    }
                    iced::keyboard::Key::Named(Named::ArrowUp | Named::ArrowDown)
                        if state.is_open =>
                    {
                        let dir =
                            if matches!(key.as_ref(), iced::keyboard::Key::Named(Named::ArrowDown))
                            {
                                1
                            } else {
                                -1
                            };
                        let len = self.options.len() as i32;
                        if len > 0 {
                            let cur = state.hovered.unwrap_or(self.selected as usize) as i32;
                            state.hovered = Some(((cur + dir).rem_euclid(len)) as usize);
                            shell.capture_event();
                            shell.request_redraw();
                        }
                    }
                    iced::keyboard::Key::Named(Named::ArrowUp | Named::ArrowDown) => {
                        let dir =
                            if matches!(key.as_ref(), iced::keyboard::Key::Named(Named::ArrowDown))
                            {
                                1
                            } else {
                                -1
                            };
                        let len = self.options.len() as i32;
                        if len > 0 {
                            let new = ((self.selected as i32) + dir).rem_euclid(len) as u32;
                            if let Some(id) = self.id {
                                shell.publish((self.on_select)(id, new));
                            }
                            shell.capture_event();
                            shell.request_redraw();
                        }
                    }
                    _ if text.as_ref().is_some_and(|t| !t.is_empty()) => {
                        let ch = text.as_ref().unwrap().chars().next().unwrap();
                        let ch_lower = ch.to_ascii_lowercase();
                        let start = self.selected as usize;
                        for i in 1..=self.options.len() {
                            let idx = (start + i) % self.options.len();
                            if self.options[idx]
                                .chars()
                                .next()
                                .is_some_and(|c| c.to_ascii_lowercase() == ch_lower)
                            {
                                if let Some(id) = self.id {
                                    shell.publish((self.on_select)(id, idx as u32));
                                }
                                shell.capture_event();
                                shell.request_redraw();
                                break;
                            }
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _tree: &iced_core::widget::Tree,
        layout: iced_core::Layout<'_>,
        cursor: iced_core::mouse::Cursor,
        _viewport: &iced_core::Rectangle,
        _renderer: &iced::Renderer,
    ) -> iced_core::mouse::Interaction {
        if cursor.position_over(layout.bounds()).is_some() {
            iced_core::mouse::Interaction::Pointer
        } else {
            iced_core::mouse::Interaction::None
        }
    }

    fn draw(
        &self,
        tree: &iced_core::widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        _style: &iced_core::renderer::Style,
        layout: iced_core::Layout<'_>,
        _cursor: iced_core::mouse::Cursor,
        viewport: &iced_core::Rectangle,
    ) {
        let state = tree.state.downcast_ref::<PickerState>();
        let bounds = layout.bounds();
        let padding = iced::Padding {
            top: 6.0,
            right: 16.0,
            bottom: 6.0,
            left: 16.0,
        };
        let text_size = iced_core::Pixels(size_pt(self.style.size));
        let font = renderer.default_font();
        let line_height = text::LineHeight::default();
        let lh_px = line_height.to_absolute(text_size).0;

        let background = if state.is_hovered || state.is_focused {
            iced::Color::from_rgb8(0x2f, 0x35, 0x49)
        } else {
            iced::Color::from_rgb8(0x24, 0x28, 0x3b)
        };
        let border_color = if state.is_focused {
            iced::Color::from_rgb8(0x7a, 0xa2, 0xf7)
        } else {
            iced::Color::from_rgb8(0x41, 0x48, 0x68)
        };
        let border_width = if state.is_focused { 2.0 } else { 1.0 };
        renderer.fill_quad(
            iced_core::renderer::Quad {
                bounds,
                border: iced::Border {
                    color: border_color,
                    width: border_width,
                    radius: iced::border::radius(6.0),
                },
                ..iced_core::renderer::Quad::default()
            },
            iced::Background::Color(background),
        );

        let label = self
            .options
            .get(self.selected as usize)
            .map(|s| s.clone())
            .unwrap_or_default();
        let text_color = iced_color(self.style.color).unwrap_or_else(|| theme.palette().text);
        renderer.fill_text(
            Text {
                content: label,
                bounds: iced_core::Size::new(bounds.width - padding.x() - text_size.0, lh_px),
                size: text_size,
                line_height,
                font,
                align_x: text::Alignment::Default,
                align_y: iced_core::alignment::Vertical::Center,
                shaping: text::Shaping::default(),
                wrapping: text::Wrapping::default(),
            },
            iced_core::Point::new(bounds.x + padding.left, bounds.center_y()),
            text_color,
            *viewport,
        );

        renderer.fill_text(
            Text {
                content: iced::Renderer::ARROW_DOWN_ICON.to_string(),
                bounds: iced_core::Size::new(text_size.0, lh_px),
                size: text_size,
                line_height,
                font: iced::Renderer::ICON_FONT,
                align_x: text::Alignment::Right,
                align_y: iced_core::alignment::Vertical::Center,
                shaping: text::Shaping::Basic,
                wrapping: text::Wrapping::default(),
            },
            iced_core::Point::new(bounds.x + bounds.width - padding.right, bounds.center_y()),
            text_color,
            *viewport,
        );
    }

    fn operate(
        &mut self,
        tree: &mut iced_core::widget::Tree,
        layout: iced_core::Layout<'_>,
        _renderer: &iced::Renderer,
        operation: &mut dyn iced_core::widget::Operation,
    ) {
        if let Some(id) = &self.id {
            let iced_id = picker_iced_id(self.surface, *id);
            let state = tree.state.downcast_mut::<PickerState>();
            operation.focusable(Some(&iced_id), layout.bounds(), state);
        }
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut iced_core::widget::Tree,
        layout: iced_core::Layout<'b>,
        _renderer: &iced::Renderer,
        viewport: &iced_core::Rectangle,
        _translation: iced_core::Vector,
    ) -> Option<iced_core::overlay::Element<'b, Message, iced::Theme, iced::Renderer>>
    where
        Message: 'a,
    {
        let state = tree.state.downcast_mut::<PickerState>();
        if !state.is_open {
            return None;
        }
        let bounds = layout.bounds();
        let text_size = iced_core::Pixels(size_pt(self.style.size));
        let lh_px = text::LineHeight::default().to_absolute(text_size).0;
        let menu_height = (self.options.len() as f32).max(1.0) * lh_px;
        let space_below = viewport.height - (bounds.y + bounds.height);
        let space_above = bounds.y;
        let y = if space_below > space_above {
            bounds.y + bounds.height
        } else {
            bounds.y - menu_height
        };
        Some(iced_core::overlay::Element::new(std::boxed::Box::new(
            PickerMenu {
                state,
                options: &self.options,
                selected: self.selected,
                on_select: &self.on_select,
                id: self.id,
                width: bounds.width,
                x: bounds.x,
                y,
                text_size,
            },
        )))
    }
}

/// The picker's dropdown menu: an overlay positioned below (or above) the
/// button, showing the option list.
struct PickerMenu<'a, Message> {
    state: &'a mut PickerState,
    options: &'a [String],
    selected: u32,
    on_select: &'a dyn Fn(u32, u32) -> Message,
    id: Option<u32>,
    width: f32,
    x: f32,
    y: f32,
    text_size: iced_core::Pixels,
}

impl<'a, Message> iced_core::Overlay<Message, iced::Theme, iced::Renderer>
    for PickerMenu<'a, Message>
where
    Message: 'a,
{
    fn layout(
        &mut self,
        _renderer: &iced::Renderer,
        _bounds: iced_core::Size,
    ) -> iced_core::layout::Node {
        let lh_px = text::LineHeight::default().to_absolute(self.text_size).0;
        let height = (self.options.len() as f32).max(1.0) * lh_px;
        iced_core::layout::Node::new(iced_core::Size::new(self.width, height))
            .move_to(iced_core::Point::new(self.x, self.y))
    }

    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        _style: &iced_core::renderer::Style,
        layout: iced_core::Layout<'_>,
        _cursor: iced_core::mouse::Cursor,
    ) {
        let bounds = layout.bounds();
        renderer.fill_quad(
            iced_core::renderer::Quad {
                bounds,
                border: iced::Border {
                    color: iced::Color::from_rgb8(0x41, 0x48, 0x68),
                    width: 1.0,
                    radius: iced::border::radius(6.0),
                },
                ..iced_core::renderer::Quad::default()
            },
            iced::Background::Color(iced::Color::from_rgb8(0x24, 0x28, 0x3b)),
        );

        let font = renderer.default_font();
        let line_height = text::LineHeight::default();
        let lh_px = line_height.to_absolute(self.text_size).0;
        let pad_l = 16.0f32;
        let pad_t = 6.0f32;
        let text_color = theme.palette().text;

        for (i, opt) in self.options.iter().enumerate() {
            let opt_y = bounds.y + pad_t + i as f32 * lh_px;
            let opt_h = lh_px;
            let opt_bounds = iced_core::Rectangle::new(
                iced_core::Point::new(bounds.x, opt_y),
                iced_core::Size::new(bounds.width, opt_h),
            );
            let is_hl = self.state.hovered == Some(i) || i as u32 == self.selected;
            if is_hl {
                renderer.fill_quad(
                    iced_core::renderer::Quad {
                        bounds: opt_bounds,
                        ..iced_core::renderer::Quad::default()
                    },
                    iced::Background::Color(iced::Color::from_rgb8(0x2f, 0x35, 0x49)),
                );
            }
            renderer.fill_text(
                Text {
                    content: opt.clone(),
                    bounds: iced_core::Size::new(bounds.width - 2.0 * pad_l, opt_h),
                    size: self.text_size,
                    line_height,
                    font,
                    align_x: text::Alignment::Default,
                    align_y: iced_core::alignment::Vertical::Center,
                    shaping: text::Shaping::default(),
                    wrapping: text::Wrapping::default(),
                },
                iced_core::Point::new(bounds.x + pad_l, opt_y + opt_h / 2.0),
                text_color,
                bounds,
            );
        }
    }

    fn update(
        &mut self,
        event: &iced_core::Event,
        layout: iced_core::Layout<'_>,
        cursor: iced_core::mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn iced_core::Clipboard,
        shell: &mut iced_core::Shell<'_, Message>,
    ) {
        let bounds = layout.bounds();
        let lh_px = text::LineHeight::default().to_absolute(self.text_size).0;
        let pad_t = 6.0f32;

        match event {
            iced_core::Event::Mouse(iced_core::mouse::Event::ButtonPressed(
                iced_core::mouse::Button::Left,
            )) => {
                if let Some(pos) = cursor.position() {
                    if bounds.contains(pos) {
                        let idx = ((pos.y - bounds.y - pad_t) / lh_px) as usize;
                        if idx < self.options.len() {
                            self.state.hovered = Some(idx);
                            if let Some(id) = self.id {
                                shell.publish((self.on_select)(id, idx as u32));
                            }
                            self.state.is_open = false;
                        }
                    } else {
                        self.state.is_open = false;
                    }
                } else {
                    self.state.is_open = false;
                }
                shell.capture_event();
                shell.request_redraw();
            }
            iced_core::Event::Mouse(iced_core::mouse::Event::CursorMoved { position }) => {
                if bounds.contains(*position) {
                    let idx = ((position.y - bounds.y - pad_t) / lh_px) as usize;
                    let new = if idx < self.options.len() {
                        Some(idx)
                    } else {
                        None
                    };
                    if self.state.hovered != new {
                        self.state.hovered = new;
                        shell.request_redraw();
                    }
                } else if self.state.hovered.is_some() {
                    self.state.hovered = None;
                    shell.request_redraw();
                }
            }
            // Keys pass through so the host's keyboard handler (the ring)
            // and the base widget (the picker) see them.
            iced_core::Event::Keyboard(_) => {}
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _layout: iced_core::Layout<'_>,
        _cursor: iced_core::mouse::Cursor,
        _renderer: &iced::Renderer,
    ) -> iced_core::mouse::Interaction {
        // Non-None outside the menu: the base widgets get `Cursor::Unavailable`
        // so they don't receive the pointer (the menu closes on outside click).
        iced_core::mouse::Interaction::Pointer
    }
}

// ---------------------------------------------------------------------------
// Dialog
// ---------------------------------------------------------------------------

/// A dialog: a zero-footprint in-flow widget that produces a full-viewport
/// modal overlay (a dim backdrop + a centered panel with its children).
/// The dialog closes when the component removes it from the tree; a
/// backdrop click reports `on-click` on the dialog's id.
struct DialogWidget<'a, Message> {
    id: Option<u32>,
    direction: WDirection,
    align: WAlign,
    children: Vec<iced::Element<'a, Message>>,
    on_click: std::boxed::Box<dyn Fn(u32) -> Message + 'a>,
}

impl<'a, Message> iced_core::Widget<Message, iced::Theme, iced::Renderer>
    for DialogWidget<'a, Message>
where
    Message: 'a + 'static,
{
    fn tag(&self) -> wtree::Tag {
        wtree::Tag::of::<()>()
    }

    fn state(&self) -> wtree::State {
        wtree::State::new(())
    }

    // The children's state trees are built here and reconciled in `diff` —
    // the same contract as iced's containers. The overlay lays the children
    // out against these trees, so a stateless placeholder would panic the
    // first text downcast.
    fn children(&self) -> Vec<wtree::Tree> {
        self.children.iter().map(wtree::Tree::new).collect()
    }

    fn diff(&self, tree: &mut wtree::Tree) {
        tree.diff_children(&self.children);
    }

    fn size(&self) -> iced_core::Size<iced_core::Length> {
        iced_core::Size {
            width: iced_core::Length::Fixed(0.0),
            height: iced_core::Length::Fixed(0.0),
        }
    }

    fn size_hint(&self) -> iced_core::Size<iced_core::Length> {
        self.size()
    }

    fn layout(
        &mut self,
        _tree: &mut iced_core::widget::Tree,
        _renderer: &iced::Renderer,
        _limits: &iced_core::layout::Limits,
    ) -> iced_core::layout::Node {
        // The overlay lays out the children; the widget's node is zero-size.
        iced_core::layout::Node::new(iced_core::Size::ZERO)
    }

    fn update(
        &mut self,
        _tree: &mut iced_core::widget::Tree,
        _event: &iced_core::Event,
        _layout: iced_core::Layout<'_>,
        _cursor: iced_core::mouse::Cursor,
        _renderer: &iced::Renderer,
        _clipboard: &mut dyn iced_core::Clipboard,
        _shell: &mut iced_core::Shell<'_, Message>,
        _viewport: &iced_core::Rectangle,
    ) {
        // The overlay handles all events; the base widget is zero-footprint.
    }

    fn mouse_interaction(
        &self,
        _tree: &iced_core::widget::Tree,
        _layout: iced_core::Layout<'_>,
        _cursor: iced_core::mouse::Cursor,
        _viewport: &iced_core::Rectangle,
        _renderer: &iced::Renderer,
    ) -> iced_core::mouse::Interaction {
        iced_core::mouse::Interaction::None
    }

    fn draw(
        &self,
        _tree: &iced_core::widget::Tree,
        _renderer: &mut iced::Renderer,
        _theme: &iced::Theme,
        _style: &iced_core::renderer::Style,
        _layout: iced_core::Layout<'_>,
        _cursor: iced_core::mouse::Cursor,
        _viewport: &iced_core::Rectangle,
    ) {
        // The overlay draws the dialog; the base widget is invisible.
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut iced_core::widget::Tree,
        _layout: iced_core::Layout<'b>,
        _renderer: &iced::Renderer,
        _viewport: &iced_core::Rectangle,
        _translation: iced_core::Vector,
    ) -> Option<iced_core::overlay::Element<'b, Message, iced::Theme, iced::Renderer>>
    where
        Message: 'a,
    {
        Some(iced_core::overlay::Element::new(std::boxed::Box::new(
            DialogOverlay {
                children: self.children.as_mut_slice(),
                child_trees: tree.children.as_mut_slice(),
                direction: self.direction,
                align: self.align,
                id: self.id,
                on_click: &self.on_click,
            },
        )))
    }
}

/// The dialog's full-viewport modal overlay: a dim backdrop + a centered
/// panel. A backdrop click fires `on-click` on the dialog's id (the
/// component closes the dialog). The overlay swallows the pointer so the
/// base widgets don't receive events (modal).
struct DialogOverlay<'a, 'b, Message> {
    children: &'b mut [iced::Element<'a, Message>],
    child_trees: &'b mut [iced_core::widget::Tree],
    direction: WDirection,
    align: WAlign,
    id: Option<u32>,
    on_click: &'b (dyn Fn(u32) -> Message + 'a),
}

impl<Message> DialogOverlay<'_, '_, Message> {
    /// The panel's bounds: the laid-out children's bounding box, inset by the
    /// padding. Recomputed here rather than read from a field because iced
    /// runs `layout` and `draw`/`update` on separate overlay instances, so a
    /// field set in `layout` never reaches them.
    fn panel_bounds(layout: &iced_core::Layout<'_>) -> iced_core::Rectangle {
        let pad = 16.0f32;
        let (mut min_x, mut min_y) = (f32::INFINITY, f32::INFINITY);
        let (mut max_x, mut max_y) = (f32::NEG_INFINITY, f32::NEG_INFINITY);
        for child in layout.children() {
            let b = child.bounds();
            min_x = min_x.min(b.x);
            min_y = min_y.min(b.y);
            max_x = max_x.max(b.x + b.width);
            max_y = max_y.max(b.y + b.height);
        }
        if min_x >= max_x || min_y >= max_y {
            return iced_core::Rectangle::default();
        }
        iced_core::Rectangle::new(
            iced_core::Point::new(min_x - pad, min_y - pad),
            iced_core::Size::new((max_x - min_x) + 2.0 * pad, (max_y - min_y) + 2.0 * pad),
        )
    }

    /// The close mark's bounds: a small square in the panel's top-right
    /// corner, inset from the edges. Shared by `draw` (where the ✕ is
    /// painted) and `update` (where a click on it closes the dialog), so the
    /// painted glyph and its hit area agree.
    fn close_mark_rect(panel: &iced_core::Rectangle) -> iced_core::Rectangle {
        let size = 16.0f32;
        let off = 8.0f32;
        iced_core::Rectangle::new(
            iced_core::Point::new(panel.x + panel.width - off - size, panel.y + off),
            iced_core::Size::new(size, size),
        )
    }
}

impl<Message> iced_core::Overlay<Message, iced::Theme, iced::Renderer>
    for DialogOverlay<'_, '_, Message>
where
    Message: 'static,
{
    fn layout(
        &mut self,
        renderer: &iced::Renderer,
        bounds: iced_core::Size,
    ) -> iced_core::layout::Node {
        let pad = 16.0f32;
        let gap = 8.0f32;
        let shrink_limits = iced_core::layout::Limits::new(
            iced_core::Size::ZERO,
            iced_core::Size::new(f32::INFINITY, f32::INFINITY),
        );
        // Lay out each child at its content size.
        let mut child_nodes = Vec::new();
        for (child, ctree) in self.children.iter_mut().zip(self.child_trees.iter_mut()) {
            let node = child
                .as_widget_mut()
                .layout(ctree, renderer, &shrink_limits);
            child_nodes.push(node);
        }
        // The panel: the content's extent, the inter-child gap, and padding.
        let (content_w, content_h) = if self.direction == WDirection::Column {
            let w = child_nodes
                .iter()
                .fold(0.0f32, |m, n| m.max(n.size().width));
            let h = child_nodes.iter().fold(0.0f32, |a, n| a + n.size().height)
                + gap * (child_nodes.len().saturating_sub(1)) as f32;
            (w, h)
        } else {
            let w = child_nodes.iter().fold(0.0f32, |a, n| a + n.size().width)
                + gap * (child_nodes.len().saturating_sub(1)) as f32;
            let h = child_nodes
                .iter()
                .fold(0.0f32, |m, n| m.max(n.size().height));
            (w, h)
        };
        let panel_w = content_w + 2.0 * pad;
        let panel_h = content_h + 2.0 * pad;
        // Center the panel in the viewport.
        let cx = ((bounds.width - panel_w) / 2.0).max(0.0);
        let cy = ((bounds.height - panel_h) / 2.0).max(0.0);
        // Position each child: the panel origin + cross-axis align + offset.
        let mut positioned = Vec::new();
        let mut offset = 0.0f32;
        for node in child_nodes {
            let (dx, dy) = if self.direction == WDirection::Column {
                let nx = match self.align {
                    WAlign::Start => pad,
                    WAlign::Center => pad + (content_w - node.size().width) / 2.0,
                    WAlign::End => pad + content_w - node.size().width,
                };
                (nx, pad + offset)
            } else {
                let ny = match self.align {
                    WAlign::Start => pad,
                    WAlign::Center => pad + (content_h - node.size().height) / 2.0,
                    WAlign::End => pad + content_h - node.size().height,
                };
                (pad + offset, ny)
            };
            let nsize = node.size();
            positioned.push(node.move_to(iced_core::Point::new(cx + dx, cy + dy)));
            offset += if self.direction == WDirection::Column {
                nsize.height + gap
            } else {
                nsize.width + gap
            };
        }
        // The overlay node is the full viewport.
        iced_core::layout::Node::with_children(
            iced_core::Size::new(bounds.width, bounds.height),
            positioned,
        )
    }

    fn draw(
        &self,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &iced_core::renderer::Style,
        layout: iced_core::Layout<'_>,
        cursor: iced_core::mouse::Cursor,
    ) {
        let bounds = layout.bounds();
        // Dim backdrop: 60% black over the full viewport.
        renderer.fill_quad(
            iced_core::renderer::Quad {
                bounds,
                ..iced_core::renderer::Quad::default()
            },
            iced::Background::Color(iced::Color::from_rgba(0.0, 0.0, 0.0, 0.6)),
        );
        // The panel chrome.
        renderer.fill_quad(
            iced_core::renderer::Quad {
                bounds: Self::panel_bounds(&layout),
                border: iced::Border {
                    color: iced::Color::from_rgb8(0x41, 0x48, 0x68),
                    width: 1.0,
                    radius: iced::border::radius(8.0),
                },
                ..iced_core::renderer::Quad::default()
            },
            iced::Background::Color(iced::Color::from_rgb8(0x1a, 0x1b, 0x26)),
        );
        // The children.
        for (i, child) in self.children.iter().enumerate() {
            if let (Some(ctree), Some(child_layout)) =
                (self.child_trees.get(i), layout.children().nth(i))
            {
                child.as_widget().draw(
                    ctree,
                    renderer,
                    theme,
                    style,
                    child_layout,
                    cursor,
                    &bounds,
                );
            }
        }
        // The host's close mark: a ✕ in the panel's top-right corner (host
        // chrome, not a child). A click on it closes the dialog, like a
        // backdrop click.
        let panel = Self::panel_bounds(&layout);
        if panel.width > 0.0 && panel.height > 0.0 {
            let mark = Self::close_mark_rect(&panel);
            let font = renderer.default_font();
            let line_height = text::LineHeight::default();
            let text_size = iced_core::Pixels(13.0);
            renderer.fill_text(
                Text {
                    content: "\u{2715}".to_string(),
                    bounds: iced_core::Size::new(mark.width, mark.height),
                    size: text_size,
                    line_height,
                    font,
                    align_x: text::Alignment::Center,
                    align_y: iced_core::alignment::Vertical::Center,
                    shaping: text::Shaping::default(),
                    wrapping: text::Wrapping::default(),
                },
                iced_core::Point::new(mark.x + mark.width / 2.0, mark.y + mark.height / 2.0),
                iced::Color::from_rgb8(0x8f, 0x9b, 0xc0),
                panel,
            );
        }
    }

    fn update(
        &mut self,
        event: &iced_core::Event,
        layout: iced_core::Layout<'_>,
        cursor: iced_core::mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced_core::Clipboard,
        shell: &mut iced_core::Shell<'_, Message>,
    ) {
        let bounds = layout.bounds();

        match event {
            iced_core::Event::Mouse(iced_core::mouse::Event::ButtonPressed(
                iced_core::mouse::Button::Left,
            )) => {
                if let Some(pos) = cursor.position() {
                    let panel = Self::panel_bounds(&layout);
                    let on_mark = Self::close_mark_rect(&panel).contains(pos);
                    if on_mark || !panel.contains(pos) {
                        // Close mark or backdrop click: close the dialog.
                        if let Some(id) = self.id {
                            shell.publish((self.on_click)(id));
                        }
                    } else {
                        // Panel click: forward to the child under the cursor.
                        self.forward_children(
                            event, pos, layout, cursor, renderer, clipboard, shell, bounds,
                        );
                    }
                }
                shell.capture_event();
                shell.request_redraw();
            }
            // Forward other mouse events to the panel's children.
            iced_core::Event::Mouse(_) => {
                if let Some(pos) = cursor.position() {
                    if Self::panel_bounds(&layout).contains(pos) {
                        self.forward_children(
                            event, pos, layout, cursor, renderer, clipboard, shell, bounds,
                        );
                    }
                }
                shell.capture_event();
            }
            // Forward keyboard events to the children; capture so the host's
            // keyboard handler doesn't see them (modal).
            iced_core::Event::Keyboard(_) => {
                for (i, child) in self.children.iter_mut().enumerate() {
                    if let (Some(ctree), Some(child_layout)) =
                        (self.child_trees.get_mut(i), layout.children().nth(i))
                    {
                        child.as_widget_mut().update(
                            ctree,
                            event,
                            child_layout,
                            cursor,
                            renderer,
                            clipboard,
                            shell,
                            &bounds,
                        );
                    }
                }
                shell.capture_event();
            }
            _ => {}
        }
    }

    fn mouse_interaction(
        &self,
        _layout: iced_core::Layout<'_>,
        _cursor: iced_core::mouse::Cursor,
        _renderer: &iced::Renderer,
    ) -> iced_core::mouse::Interaction {
        // Non-None: the base widgets get `Cursor::Unavailable` (modal).
        iced_core::mouse::Interaction::Pointer
    }
}

impl<'a, 'b, Message> DialogOverlay<'a, 'b, Message> {
    /// Forwards the event to the children whose bounds contain the cursor.
    fn forward_children(
        &mut self,
        event: &iced_core::Event,
        pos: iced_core::Point,
        layout: iced_core::Layout<'_>,
        cursor: iced_core::mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced_core::Clipboard,
        shell: &mut iced_core::Shell<'_, Message>,
        bounds: iced_core::Rectangle,
    ) {
        for (i, child) in self.children.iter_mut().enumerate() {
            if let (Some(ctree), Some(child_layout)) =
                (self.child_trees.get_mut(i), layout.children().nth(i))
            {
                if child_layout.bounds().contains(pos) {
                    child.as_widget_mut().update(
                        ctree,
                        event,
                        child_layout,
                        cursor,
                        renderer,
                        clipboard,
                        shell,
                        &bounds,
                    );
                }
            }
        }
    }
}

/// The host's subscriptions: the coarse 50ms clock (the component's
/// requested period gates the wake; see the tick arm of `update`), and the
/// keys no focused widget consumed (the tile ring and `on-key`).
pub fn subscription(_state: &State) -> iced::Subscription<Message> {
    iced::Subscription::batch([
        iced::time::every(Duration::from_millis(50)).map(|_| Message::Tick),
        iced::keyboard::listen().filter_map(|event| match event {
            iced_core::keyboard::Event::KeyPressed { key, modifiers, .. } => {
                Some(Message::Key(key, modifiers))
            }
            // A key a focused widget consumed (a key into a text input) is
            // the widget's, not the host's.
            _ => None,
        }),
    ])
}

/// A semantic color in this host's palette (the web page's Tokyo Night
/// values, from `theme.rs`). `neutral` maps to nothing: iced's own theme
/// color is the default foreground.
fn iced_color(c: WColor) -> Option<iced::Color> {
    Some(match c {
        WColor::Neutral => return None,
        WColor::Accent => iced::Color::from_rgb8(0x7a, 0xa2, 0xf7),
        WColor::Positive => iced::Color::from_rgb8(0x9e, 0xce, 0x6a),
        WColor::Negative => iced::Color::from_rgb8(0xf7, 0x76, 0x8e),
        WColor::Warning => iced::Color::from_rgb8(0xe0, 0xaf, 0x68),
        WColor::Dim => iced::Color::from_rgb8(0x8f, 0x9b, 0xc0),
    })
}

/// A semantic size on iced's point scale.
fn size_pt(s: WSize) -> f32 {
    match s {
        WSize::Small => 13.0,
        WSize::Medium => 17.0,
        WSize::Large => 30.0,
    }
}

/// A semantic background in this host's palette (the web page's values, from
/// `theme.rs`). `none` maps to nothing: the host's own background shows
/// through.
fn iced_background(b: WBackground) -> Option<iced::Background> {
    Some(match b {
        WBackground::None => return None,
        WBackground::Panel => iced::Background::Color(iced::Color::from_rgb8(0x24, 0x28, 0x3b)),
        WBackground::Bar => iced::Background::Color(iced::Color::from_rgb8(0x1e, 0x21, 0x30)),
        WBackground::Accent => iced::Background::Color(iced::Color::from_rgb8(0x7a, 0xa2, 0xf7)),
    })
}

/// A corner radius in this host's pixels.
fn iced_radius(r: WRadius) -> iced::border::Radius {
    match r {
        WRadius::None => iced::border::radius(0.0),
        WRadius::Small => iced::border::radius(6.0),
        WRadius::Large => iced::border::radius(10.0),
    }
}

/// A semantic border in this host's palette; `none` is a zero-width
/// (invisible) border.
fn iced_border(b: WBorder, radius: WRadius) -> iced::Border {
    match b {
        WBorder::None => iced::Border {
            color: iced::Color::TRANSPARENT,
            width: 0.0,
            radius: iced_radius(radius),
        },
        WBorder::Line => iced::Border {
            color: iced::Color::from_rgb8(0x41, 0x48, 0x68),
            width: 1.0,
            radius: iced_radius(radius),
        },
        WBorder::Ring => iced::Border {
            color: iced::Color::from_rgb8(0x7a, 0xa2, 0xf7),
            width: 2.0,
            radius: iced_radius(radius),
        },
    }
}

/// A semantic shadow; `none` is iced's default (no shadow).
fn iced_shadow(s: WShadow) -> iced::Shadow {
    match s {
        WShadow::None => iced::Shadow::default(),
        WShadow::Raised => iced::Shadow {
            color: iced::Color::from_rgba(0.0, 0.0, 0.0, 0.5),
            offset: iced::Vector::new(0.0, 18.0),
            blur_radius: 50.0,
        },
    }
}

/// A cursor token as iced's cursor shape; `default` maps to nothing (the
/// content's own shape shows through). Iced has no generic resize shape, so
/// `resize` takes the corner-grip one (a drag that grows both axes).
fn iced_cursor(c: WCursor) -> Option<iced::mouse::Interaction> {
    Some(match c {
        WCursor::Default => return None,
        WCursor::Pointer => iced::mouse::Interaction::Pointer,
        WCursor::Grab => iced::mouse::Interaction::Grab,
        WCursor::Grabbing => iced::mouse::Interaction::Grabbing,
        WCursor::Resize => iced::mouse::Interaction::ResizingDiagonallyDown,
    })
}

/// A container's chrome as a iced container style (its background, border,
/// radius, and shadow).
fn container_style(style: &ContainerStyle) -> iced::widget::container::Style {
    iced::widget::container::Style {
        text_color: None,
        background: iced_background(style.background),
        border: iced_border(style.border, style.radius),
        shadow: iced_shadow(style.shadow),
        snap: false,
    }
}

/// The contract's cross-axis token on a column's (horizontal) axis.
fn column_align(a: WAlign) -> iced::alignment::Horizontal {
    match a {
        WAlign::Start => iced::alignment::Horizontal::Left,
        WAlign::Center => iced::alignment::Horizontal::Center,
        WAlign::End => iced::alignment::Horizontal::Right,
    }
}

/// The contract's cross-axis token on a row's (vertical) axis.
fn row_align(a: WAlign) -> iced::alignment::Vertical {
    match a {
        WAlign::Start => iced::alignment::Vertical::Top,
        WAlign::Center => iced::alignment::Vertical::Center,
        WAlign::End => iced::alignment::Vertical::Bottom,
    }
}

/// A container's id (`None` for a container the component did not give one).
/// `map_tree` threads the `surface` (the component a node belongs to — the
/// main app's and a panel's id spaces overlap) and the `panels` (a content
/// slot seats the panel its id names) through to the container.
fn id_of(node: &Tree) -> Option<u32> {
    match node {
        Tree::Row(id, _, _, _) | Tree::Column(id, _, _, _) | Tree::Grid(id, _, _, _) => *id,
        _ => None,
    }
}

/// Whether a node is a row container.
fn is_row(node: &Tree) -> bool {
    matches!(node, Tree::Row(..))
}

/// A container's size as iced lengths, per axis: the explicit `w`/`h` (its
/// pixels, 1:1 on this host) when set, else the stretch (a `Fill` axis), else
/// content (`Shrink`). An explicit size wins on the same axis (a container
/// that sets both is sized, not filled). The stretch is per axis (`main` and
/// `cross`, relative to `direction`); the explicit `w`/`h` are always
/// width/height.
fn container_lengths(node: &Tree) -> (iced::Length, iced::Length) {
    let (row, style) = match node {
        Tree::Row(_, _, s, _) => (true, *s),
        Tree::Column(_, _, s, _) => (false, *s),
        // A grid's main axis is horizontal, so its stretch maps as a row's.
        Tree::Grid(_, _, s, _) => (true, *s),
        _ => unreachable!("a container is a row, a column, or a grid"),
    };
    let mut w = iced::Length::Shrink;
    let mut h = iced::Length::Shrink;
    if row {
        if matches!(style.stretch, WStretch::Main | WStretch::Both) {
            w = iced::Length::Fill;
        }
        if matches!(style.stretch, WStretch::Cross | WStretch::Both) {
            h = iced::Length::Fill;
        }
    } else {
        if matches!(style.stretch, WStretch::Main | WStretch::Both) {
            h = iced::Length::Fill;
        }
        if matches!(style.stretch, WStretch::Cross | WStretch::Both) {
            w = iced::Length::Fill;
        }
    }
    if style.w > 0 {
        w = iced::Length::Fixed(style.w as f32);
    }
    if style.h > 0 {
        h = iced::Length::Fixed(style.h as f32);
    }
    (w, h)
}

/// Whether an in-flow child is `Fill` on an axis (its width or its height).
/// Only a container can fill; a leaf is always content-sized.
fn child_fills(node: &Tree, width: bool) -> bool {
    let (w, h) = match node {
        Tree::Row(..) | Tree::Column(..) | Tree::Grid(..) => container_lengths(node),
        _ => return false,
    };
    let len = if width { w } else { h };
    len.is_fill()
}

/// A container as the web host's border-box: the box is the component's
/// `w`/`h` (or its stretch), the children sit in its `padding` with its
/// `gap`, placed by its `align` token on both axes, and the chrome is the
/// contract's tokens.
///
/// The content keeps its natural size when it exceeds the box's content area
/// (overflowing past it, clipped at the box's padding edge on draw) — the
/// CSS box model. Iced's `container`+`row` instead clamps a content-sized
/// child to the content area: a 34px bar with 16px padding leaves a 2px
/// area, so a 16px label squashes to 2px (its hit area with it) and a 30px
/// label spills past the bar's bottom edge.
struct Box<'a, Message> {
    /// The flow axis: `true` for a row (children flow left to right).
    row: bool,
    children: Vec<iced::Element<'a, Message>>,
    /// Per child, per axis (width, height): whether it fills the axis. A
    /// filling child takes the content area; the rest keep their natural
    /// size and overflow it.
    fills: Vec<(bool, bool)>,
    gap: f32,
    padding: f32,
    width: iced::Length,
    height: iced::Length,
    align_x: iced::alignment::Horizontal,
    align_y: iced::alignment::Vertical,
    style: iced::widget::container::Style,
}

impl<'a, Message> iced_core::Widget<Message, iced::Theme, iced::Renderer> for Box<'a, Message>
where
    Message: 'a,
{
    fn size(&self) -> iced_core::Size<iced_core::Length> {
        iced_core::Size {
            width: self.width,
            height: self.height,
        }
    }

    fn layout(
        &mut self,
        tree: &mut iced_core::widget::Tree,
        renderer: &iced::Renderer,
        limits: &iced_core::layout::Limits,
    ) -> iced_core::layout::Node {
        use iced_core::layout::{Limits, Node};
        use iced_core::{Length, Point, Size};

        let row = self.row;
        let gap = self.gap;
        let padding = self.padding;
        let width = self.width;
        let height = self.height;
        let align_x = self.align_x;
        let align_y = self.align_y;

        let limits = limits.width(width).height(height);
        let max = limits.max();
        let (main_max, cross_max) = if row {
            (max.width, max.height)
        } else {
            (max.height, max.width)
        };
        let (len_main, len_cross) = if row {
            (width, height)
        } else {
            (height, width)
        };
        // A child size as (main, cross) extents, on the flow axis.
        let main_cross = |s: Size| -> (f32, f32) {
            if row {
                (s.width, s.height)
            } else {
                (s.height, s.width)
            }
        };
        // The box's size per axis, given the content's extent per axis.
        // `Fixed` and `Fill` resolve as iced's `resolve` does; `Shrink`
        // sizes to the content (plus the padding) and overflows the limits
        // when the content does — a content-sized box overflows its parent
        // in the web host's CSS, it is not squashed.
        let box_len = |len: Length, content: f32, parent: f32| -> f32 {
            match len {
                Length::Fixed(n) => n.min(parent),
                Length::Fill | Length::FillPortion(_) => parent,
                Length::Shrink => content + 2.0 * padding,
            }
        };
        // The content area per axis: the box minus the padding, floored at
        // 0. In a content-sized box the area is the parent's available space
        // (minus the padding): a filling child grows to fill the parent, as
        // in the web host's flex.
        let area = |len: Length, size: f32, parent: f32| -> f32 {
            let source = if matches!(len, Length::Shrink) {
                parent
            } else {
                size
            };
            (source - 2.0 * padding).max(0.0)
        };

        // A definite axis resolves its box size without the content.
        let definite = |len: Length| !matches!(len, Length::Shrink);
        let box_main = if definite(len_main) {
            box_len(len_main, 0.0, main_max)
        } else {
            0.0
        };
        let box_cross = if definite(len_cross) {
            box_len(len_cross, 0.0, cross_max)
        } else {
            0.0
        };

        let n = self.children.len();
        let total_spacing = gap * (n as f32 - 1.0).max(0.0);
        // The main space a filling child may still take: the content area
        // minus the laid-out children and the gaps.
        let mut available = area(len_main, box_main, main_max) - total_spacing;
        let mut main_sum: f32 = 0.0;
        let mut cross: f32 = 0.0;

        let mut nodes: Vec<Node> = Vec::with_capacity(n);
        nodes.resize(n, Node::default());

        // The children that do not fill the main axis. They are laid out
        // unbounded on the main axis (a content-sized child keeps its
        // natural size and overflows the content area); on the cross axis a
        // filling child takes the content area, the rest stay unbounded.
        for (i, (child, child_tree)) in self
            .children
            .iter_mut()
            .zip(tree.children.iter_mut())
            .enumerate()
        {
            let (fill_w, fill_h) = self.fills[i];
            let (fill_main, fill_cross) = if row {
                (fill_w, fill_h)
            } else {
                (fill_h, fill_w)
            };
            if fill_main {
                continue;
            }
            let max_cross = if fill_cross {
                area(len_cross, box_cross, cross_max)
            } else {
                f32::INFINITY
            };
            let max_size = if row {
                Size::new(f32::INFINITY, max_cross)
            } else {
                Size::new(max_cross, f32::INFINITY)
            };
            let node = child.as_widget_mut().layout(
                child_tree,
                renderer,
                &Limits::new(Size::ZERO, max_size),
            );
            let (m, c) = main_cross(node.size());
            available -= m;
            main_sum += m;
            cross = cross.max(c);
            nodes[i] = node;
        }

        // The children that fill the main axis share the remaining main
        // space (the content area minus the laid-out children and the gaps,
        // floored at 0: an overflowing group leaves them nothing).
        let n_fill = self
            .fills
            .iter()
            .filter(|(fw, fh)| if row { *fw } else { *fh })
            .count();
        if n_fill > 0 {
            let share = available.max(0.0) / n_fill as f32;
            for (i, (child, child_tree)) in self
                .children
                .iter_mut()
                .zip(tree.children.iter_mut())
                .enumerate()
            {
                let (fill_w, fill_h) = self.fills[i];
                let (fill_main, fill_cross) = if row {
                    (fill_w, fill_h)
                } else {
                    (fill_h, fill_w)
                };
                if !fill_main {
                    continue;
                }
                let max_cross = if fill_cross {
                    area(len_cross, box_cross, cross_max)
                } else {
                    f32::INFINITY
                };
                let (min_size, max_size) = if row {
                    (Size::new(share, 0.0), Size::new(share, max_cross))
                } else {
                    (Size::new(0.0, share), Size::new(max_cross, share))
                };
                let node = child.as_widget_mut().layout(
                    child_tree,
                    renderer,
                    &Limits::new(min_size, max_size),
                );
                let (m, c) = main_cross(node.size());
                main_sum += m;
                cross = cross.max(c);
                nodes[i] = node;
            }
        }

        // The box's size: the content's extent plus the padding on a
        // content-sized axis, the resolved size on a definite one.
        let flow = main_sum + total_spacing;
        let box_main = box_len(len_main, flow, main_max);
        let box_cross = box_len(len_cross, cross, cross_max);

        // The content area of the final box (the alignment space): the box
        // minus the padding, floored at 0. It may be smaller than the
        // content (an overflow): the children keep their size and the box
        // clips them on draw.
        let main_area = (box_main - 2.0 * padding).max(0.0);
        let cross_area = (box_cross - 2.0 * padding).max(0.0);
        let main_factor = if row {
            align_factor_h(align_x)
        } else {
            align_factor_v(align_y)
        };
        let cross_factor = if row {
            align_factor_v(align_y)
        } else {
            align_factor_h(align_x)
        };

        // The main flow, aligned as a group within the content area (a
        // centered overflow spills on both sides, as `justify-content:
        // center` does); each child, aligned on the cross axis.
        let mut cursor = padding + (main_area - flow) * main_factor;
        for node in &mut nodes {
            let (m, c) = main_cross(node.size());
            let cross_pos = padding + (cross_area - c) * cross_factor;
            let (x, y) = if row {
                (cursor, cross_pos)
            } else {
                (cross_pos, cursor)
            };
            node.move_to_mut(Point::new(x, y));
            cursor += m + gap;
        }

        let size = if row {
            Size::new(box_main, box_cross)
        } else {
            Size::new(box_cross, box_main)
        };
        Node::with_children(size, nodes)
    }

    fn children(&self) -> Vec<iced_core::widget::Tree> {
        self.children
            .iter()
            .map(iced_core::widget::Tree::new)
            .collect()
    }

    fn diff(&self, tree: &mut iced_core::widget::Tree) {
        tree.diff_children(&self.children);
    }

    fn draw(
        &self,
        tree: &iced_core::widget::Tree,
        renderer: &mut iced::Renderer,
        theme: &iced::Theme,
        style: &iced_core::renderer::Style,
        layout: iced_core::Layout<'_>,
        cursor: iced_core::mouse::Cursor,
        viewport: &iced_core::Rectangle,
    ) {
        use iced_core::Renderer;
        let bounds = layout.bounds();
        if bounds.intersection(viewport).is_none() {
            return;
        }
        iced::widget::container::draw_background(renderer, &self.style, bounds);
        // The web host clips every container at its padding box (the border
        // stays crisp on top of the content); iced draws unclipped, so the
        // overflowing content is clipped here.
        let b = self.style.border.width;
        let clip = iced_core::Rectangle {
            x: bounds.x + b,
            y: bounds.y + b,
            width: (bounds.width - 2.0 * b).max(0.0),
            height: (bounds.height - 2.0 * b).max(0.0),
        };
        if clip.width > 0.0 && clip.height > 0.0 {
            renderer.with_layer(clip, |renderer| {
                for ((child, child_tree), child_layout) in self
                    .children
                    .iter()
                    .zip(&tree.children)
                    .zip(layout.children())
                {
                    if child_layout.bounds().intersects(viewport) {
                        child.as_widget().draw(
                            child_tree,
                            renderer,
                            theme,
                            style,
                            child_layout,
                            cursor,
                            viewport,
                        );
                    }
                }
            });
        }
    }

    fn operate(
        &mut self,
        tree: &mut iced_core::widget::Tree,
        layout: iced_core::Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn iced_core::widget::Operation,
    ) {
        operation.container(None, layout.bounds());
        operation.traverse(&mut |operation| {
            self.children
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
                .for_each(|((child, state), child_layout)| {
                    child
                        .as_widget_mut()
                        .operate(state, child_layout, renderer, operation);
                });
        });
    }

    fn update(
        &mut self,
        tree: &mut iced_core::widget::Tree,
        event: &iced_core::Event,
        layout: iced_core::Layout<'_>,
        cursor: iced_core::mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn iced_core::Clipboard,
        shell: &mut iced_core::Shell<'_, Message>,
        viewport: &iced_core::Rectangle,
    ) {
        for ((child, child_tree), child_layout) in self
            .children
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            child.as_widget_mut().update(
                child_tree,
                event,
                child_layout,
                cursor,
                renderer,
                clipboard,
                shell,
                viewport,
            );
        }
    }

    fn mouse_interaction(
        &self,
        tree: &iced_core::widget::Tree,
        layout: iced_core::Layout<'_>,
        cursor: iced_core::mouse::Cursor,
        viewport: &iced_core::Rectangle,
        renderer: &iced::Renderer,
    ) -> iced_core::mouse::Interaction {
        self.children
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .map(|((child, child_tree), child_layout)| {
                child.as_widget().mouse_interaction(
                    child_tree,
                    child_layout,
                    cursor,
                    viewport,
                    renderer,
                )
            })
            .max()
            .unwrap_or_default()
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut iced_core::widget::Tree,
        layout: iced_core::Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &iced_core::Rectangle,
        translation: iced_core::Vector,
    ) -> Option<iced_core::overlay::Element<'b, Message, iced::Theme, iced::Renderer>> {
        iced_core::overlay::from_children(
            &mut self.children,
            tree,
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

/// The contract's placement token on a horizontal axis, as a 0..1 factor
/// (the child's position within the alignment space).
fn align_factor_h(a: iced::alignment::Horizontal) -> f32 {
    match a {
        iced::alignment::Horizontal::Left => 0.0,
        iced::alignment::Horizontal::Center => 0.5,
        iced::alignment::Horizontal::Right => 1.0,
    }
}

/// The contract's placement token on a vertical axis, as a 0..1 factor.
fn align_factor_v(a: iced::alignment::Vertical) -> f32 {
    match a {
        iced::alignment::Vertical::Top => 0.0,
        iced::alignment::Vertical::Center => 0.5,
        iced::alignment::Vertical::Bottom => 1.0,
    }
}

/// The host's visible resize grip: a `cursor: resize` container is the
/// component's chrome-less grip node, and the host draws the marker (as it
/// draws the focus ring). Three diagonal lines in the node's bottom-right
/// corner, the palette's dim, each fading toward the top-left — the web
/// host's hatch.
struct GripMarker {
    width: f32,
    height: f32,
}

impl<Message> iced::widget::canvas::Program<Message> for GripMarker {
    type State = ();

    fn draw(
        &self,
        _state: &(),
        renderer: &iced::Renderer,
        _theme: &iced::Theme,
        bounds: iced_core::Rectangle,
        _cursor: iced_core::mouse::Cursor,
    ) -> Vec<iced::widget::canvas::Geometry> {
        let mut frame = iced::widget::canvas::Frame::new(renderer, bounds.size());
        let dim = iced::Color::from_rgb8(0x8f, 0x9b, 0xc0);
        // The lines, as fractions of the node's box (the grip is 14x14):
        // NE/SW bands, perpendicular to the `nwse-resize` cursor, each from
        // its fade point toward the corner, per the web host's mask (opaque
        // at the corner, gone 75% of the way across).
        let lines = [
            ((0.6, 1.0), (0.9, 0.7)),
            ((0.4, 1.0), (0.8, 0.6)),
            ((0.2, 1.0), (0.7, 0.5)),
        ];
        for ((x0, y0), (x1, y1)) in lines {
            let a = iced_core::Point::new(x0 * self.width, y0 * self.height);
            let b = iced_core::Point::new(x1 * self.width, y1 * self.height);
            // Three segments per line; the alpha rises toward the corner.
            for (j, alpha) in [0.18, 0.54, 0.8].into_iter().enumerate() {
                let t0 = j as f32 / 3.0;
                let t1 = (j + 1) as f32 / 3.0;
                let p0 = iced_core::Point::new(a.x + (b.x - a.x) * t0, a.y + (b.y - a.y) * t0);
                let p1 = iced_core::Point::new(a.x + (b.x - a.x) * t1, a.y + (b.y - a.y) * t1);
                let stroke = iced::widget::canvas::Stroke::default()
                    .with_color(iced::Color { a: alpha, ..dim })
                    .with_width(1.0);
                frame.stroke(&iced::widget::canvas::Path::line(p0, p1), stroke);
            }
        }
        vec![frame.into_geometry()]
    }
}

/// The grip marker as a canvas over the node's box. The program reports no
/// mouse interaction, so the node's own cursor and press events reach it.
fn grip_marker(w: f32, h: f32) -> iced::Element<'static, Message> {
    use iced::widget;
    widget::Canvas::new(GripMarker {
        width: w,
        height: h,
    })
    .width(iced::Length::Fixed(w))
    .height(iced::Length::Fixed(h))
    .into()
}

/// A container: a [`Box`] (its size, its `align` token on both axes, its
/// chrome, its in-flow children) with its positioned children (a window's
/// grip) stacked on top at their `(x, y)`. A content slot (a container an
/// opened entry's handle is the id of) seats the entry's tree. An id'd
/// container is addressable (a press over it is a pointer event; a tile,
/// `cursor: pointer`, is double-clickable).
///
/// The `align` token places the children on both axes within the box's
/// content area (the web host's `justify-content`/`align-items`). The style
/// is always set (transparent for a chrome-less container), so a theme
/// default never shows through.
///
/// A positioned container (a window) is *not* wrapped here: [`map_tree`]
/// wraps it in the host's fixed-position widget.
fn map_container<'a>(
    node: &'a Tree,
    surface: Surface,
    has_registry: bool,
    row: bool,
    panels: &'a [Panel],
    assets: &'a BTreeMap<String, Vec<u8>>,
    focus: Option<(u32, Surface)>,
    in_grab: bool,
    top_radius: WRadius,
) -> iced::Element<'a, Message> {
    use iced::widget;
    let style = match node {
        Tree::Row(_, _, s, _) | Tree::Column(_, _, s, _) => *s,
        _ => unreachable!("a container is a row or a column"),
    };
    let align = match node {
        Tree::Row(_, a, _, _) | Tree::Column(_, a, _, _) => *a,
        _ => unreachable!(),
    };
    let children = match node {
        Tree::Row(_, _, _, c) | Tree::Column(_, _, _, c) => c,
        _ => unreachable!(),
    };

    // The content slot (a container the app gave an opened entry's handle as
    // its id): the entry's tree seats there, in the slot's place. The
    // keyboard ring reaches in with it (only the owning panel draws it).
    let slot = id_of(node).and_then(|id| panels.iter().find(|p| p.handle == id));

    // Whether the children are inside a title bar (a `grab` container): a
    // pointer child that is (the close marker) rings in the foreground, not
    // the accent, so the ring is visible on the accent-filled bar.
    let in_grab_for_children = in_grab || style.cursor == WCursor::Grab;

    // The radius a child title bar rounds its top corners to: a window
    // (positioned) passes its own, so the bar matches its rounded top; any
    // other container passes none (its children are not a title bar).
    let top_radius_for_children = if style.positioned {
        style.radius
    } else {
        WRadius::None
    };

    // The in-flow children, in order (the positioned ones — a window's grip —
    // stack on top, below). The component's `gap` (its pixels, 1:1 on this
    // host; `0` = no gap) and its `padding` when set. The nodes are kept for
    // the box's per-child fill detection.
    let (in_flow, in_flow_nodes) = if let Some(panel) = slot {
        (
            vec![map_tree(
                &panel.tree,
                Surface::Panel(panel.handle),
                false,
                &EMPTY_PANELS,
                assets,
                focus,
                in_grab_for_children,
                WRadius::None,
            )],
            vec![&panel.tree],
        )
    } else {
        let nodes: Vec<&Tree> = children.iter().filter(|c| !is_positioned(c)).collect();
        let els = nodes
            .iter()
            .map(|c| {
                map_tree(
                    c,
                    surface,
                    has_registry,
                    panels,
                    assets,
                    focus,
                    in_grab_for_children,
                    top_radius_for_children,
                )
            })
            .collect();
        (els, nodes)
    };
    let spacing = style.gap as f32;
    let padding = if style.padding > 0 {
        style.padding as f32
    } else {
        0.0
    };
    // The box's size (see [`container_lengths`]) and its `align` token on
    // both axes. Per child, whether it fills each axis: a filling child
    // takes the content area, the rest keep their natural size (see [`Box`]).
    let (w_len, h_len) = container_lengths(node);
    let fills = in_flow_nodes
        .iter()
        .map(|c| (child_fills(c, true), child_fills(c, false)))
        .collect();

    // The chrome, with the keyboard ring over it: a focused actionable
    // container (a tile, or a window's title bar, its close marker, its grip)
    // takes a ring in place of its own border. The window's chrome (the title
    // bar, the close marker in it) rings in the foreground, not the accent:
    // a front window's title bar is filled with the accent, so an accent ring
    // would be invisible on it. A tile or a grip keeps the accent. The ring
    // only ever sits on a stop, so the match is the whole gate.
    let mut iced_style = container_style(&style);
    if is_actionable(&style) && id_of(node).is_some_and(|id| focused_here(focus, surface, id)) {
        let color =
            if style.cursor == WCursor::Grab || (style.cursor == WCursor::Pointer && in_grab) {
                iced::Color::from_rgb8(0xc0, 0xca, 0xf5)
            } else {
                iced::Color::from_rgb8(0x7a, 0xa2, 0xf7)
            };
        iced_style.border = iced::Border {
            color,
            width: 2.0,
            radius: iced_radius(style.radius),
        };
    }
    // The title bar (a `grab` container) is a window's top child. Iced clips
    // a container's children to a rectangle, so the bar's square top corners
    // would overhang the window's rounded ones; round the bar's own top
    // corners to the window's radius instead (the web host's `overflow:
    // hidden` does the clipping there).
    if style.cursor == WCursor::Grab && top_radius != WRadius::None {
        iced_style.border.radius = iced::border::top(iced_radius(top_radius).top_left);
    }

    let mut base: iced::Element<'_, Message> = iced::Element::new(Box {
        row,
        children: in_flow,
        fills,
        gap: spacing,
        padding,
        width: w_len,
        height: h_len,
        align_x: column_align(align),
        align_y: row_align(align),
        style: iced_style,
    });

    // A node with an id is addressable: a press over it is reported
    // (`on-pointer-down`, the component raises a window and starts a drag or
    // resize), a release ends the press (and, near the press, is a click),
    // and a tile (`cursor: pointer`) is double-clickable. The cursor token
    // sets the shape.
    if let Some(id) = id_of(node) {
        let mut area = widget::MouseArea::new(base)
            .on_press(Message::PointerDown(surface, id))
            .on_release(Message::PointerUp);
        if has_registry && is_tile(&style) {
            area = area.on_double_click(Message::DoubleClick(id));
        }
        if let Some(cursor) = iced_cursor(style.cursor) {
            area = area.interaction(cursor);
        }
        base = area.into();
    }

    // The resize affordance: a `cursor: resize` container is the component's
    // chrome-less grip node; the host draws the marker (as it draws the
    // focus ring). The marker is transparent to the mouse (its program
    // reports no interaction), so the node's cursor and press events are
    // untouched.
    if style.cursor == WCursor::Resize {
        base = widget::stack(vec![base, grip_marker(style.w as f32, style.h as f32)]).into();
    }

    // The positioned children (a window, a grip): stacked on top at their
    // `(x, y)`. The stack sizes to its base layer (the box, already sized),
    // so the positioned children place without resizing it.
    let positioned: Vec<&Tree> = children.iter().filter(|c| is_positioned(c)).collect();
    if positioned.is_empty() {
        return base;
    }
    let mut layers = vec![base];
    let mut pos: Vec<(u32, &Tree)> = positioned.iter().map(|c| (z_of(c), *c)).collect();
    pos.sort_by_key(|&(z, _)| z);
    for (_, c) in pos {
        // A positioned container is a window: opaque to the mouse, as the
        // web host's div is. Iced's stack passes a `None` layer to the
        // layers below, so without this a window with no cursor token (its
        // body) would leak the tile's pointer through it.
        // A positioned child is a window or a grip, never a title bar, so it
        // takes no top radius.
        layers.push(widget::opaque(map_tree(
            c,
            surface,
            has_registry,
            panels,
            assets,
            focus,
            in_grab_for_children,
            WRadius::None,
        )));
    }
    widget::stack(layers).into()
}

/// A grid as the web host's box: its children chunked into rows of
/// `columns` (`0` = the host's default of one), the rows a column with the
/// grid's `gap` between them, each row a row with the grid's `gap` between
/// its cells, the `align` token on both axes, and the same chrome, ring,
/// press, and positioned children as a row or column.
///
/// The grid is a box of boxes: its rows are row boxes (the grid's `gap` and
/// `align`, no chrome of their own), the grid is a column box of the rows
/// (its own `gap`, `align`, size, and chrome). A cell with a `Fill` axis
/// takes its row's space on that axis, the rest keep their natural size —
/// the box's flex, per axis.
fn map_grid<'a>(
    node: &'a Tree,
    surface: Surface,
    has_registry: bool,
    panels: &'a [Panel],
    assets: &'a BTreeMap<String, Vec<u8>>,
    focus: Option<(u32, Surface)>,
    in_grab: bool,
    top_radius: WRadius,
) -> iced::Element<'a, Message> {
    use iced::widget;
    let (align, style, children) = match node {
        Tree::Grid(_, align, style, children) => (*align, *style, children),
        _ => unreachable!("a grid is a grid"),
    };

    // The content slot (a container the app gave an opened entry's handle as
    // its id): the entry's tree seats there, in the slot's place. The
    // keyboard ring reaches in with it (only the owning panel draws it).
    let slot = id_of(node).and_then(|id| panels.iter().find(|p| p.handle == id));

    // Whether the children are inside a title bar (a `grab` container): a
    // pointer child that is (the close marker) rings in the foreground, not
    // the accent, so the ring is visible on the accent-filled bar.
    let in_grab_for_children = in_grab || style.cursor == WCursor::Grab;

    // The radius a child title bar rounds its top corners to: a window
    // (positioned) passes its own, so the bar matches its rounded top; any
    // other container passes none (its children are not a title bar).
    let top_radius_for_children = if style.positioned {
        style.radius
    } else {
        WRadius::None
    };

    // The in-flow children, in order (the positioned ones — a window's grip —
    // stack on top, below). The nodes are kept for the rows' per-cell fill
    // detection.
    let (in_flow, in_flow_nodes) = if let Some(panel) = slot {
        (
            vec![map_tree(
                &panel.tree,
                Surface::Panel(panel.handle),
                false,
                &EMPTY_PANELS,
                assets,
                focus,
                in_grab_for_children,
                WRadius::None,
            )],
            vec![&panel.tree],
        )
    } else {
        let nodes: Vec<&Tree> = children.iter().filter(|c| !is_positioned(c)).collect();
        let els = nodes
            .iter()
            .map(|c| {
                map_tree(
                    c,
                    surface,
                    has_registry,
                    panels,
                    assets,
                    focus,
                    in_grab_for_children,
                    top_radius_for_children,
                )
            })
            .collect();
        (els, nodes)
    };
    let spacing = style.gap as f32;
    let padding = if style.padding > 0 {
        style.padding as f32
    } else {
        0.0
    };
    // The grid's size (see [`container_lengths`]) and its `align` token on
    // both axes.
    let (w_len, h_len) = container_lengths(node);

    // The chrome, with the keyboard ring over it: a focused actionable
    // container (a tile, or a window's title bar, its close marker, its grip)
    // takes a ring in place of its own border. The window's chrome (the title
    // bar, the close marker in it) rings in the foreground, not the accent:
    // a front window's title bar is filled with the accent, so an accent ring
    // would be invisible on it. A tile or a grip keeps the accent. The ring
    // only ever sits on a stop, so the match is the whole gate.
    let mut iced_style = container_style(&style);
    if is_actionable(&style) && id_of(node).is_some_and(|id| focused_here(focus, surface, id)) {
        let color =
            if style.cursor == WCursor::Grab || (style.cursor == WCursor::Pointer && in_grab) {
                iced::Color::from_rgb8(0xc0, 0xca, 0xf5)
            } else {
                iced::Color::from_rgb8(0x7a, 0xa2, 0xf7)
            };
        iced_style.border = iced::Border {
            color,
            width: 2.0,
            radius: iced_radius(style.radius),
        };
    }
    // The title bar (a `grab` container) is a window's top child. Iced clips
    // a container's children to a rectangle, so the bar's square top corners
    // would overhang the window's rounded ones; round the bar's own top
    // corners to the window's radius instead (the web host's `overflow:
    // hidden` does the clipping there).
    if style.cursor == WCursor::Grab && top_radius != WRadius::None {
        iced_style.border.radius = iced::border::top(iced_radius(top_radius).top_left);
    }

    // The cells' rows, `columns` per row (`0` = one). A row takes no chrome
    // of its own (the grid's is the box's) and sizes to its cells; the box
    // sizes per the grid's tokens. A row that holds a cell filling an axis is
    // marked filling on it, so the box gives it the axis's space (a filling
    // cell takes it) instead of an unbounded limit.
    let columns = style.columns.max(1) as usize;
    let mut rows: Vec<iced::Element<'a, Message>> = Vec::new();
    let mut row_fills: Vec<(bool, bool)> = Vec::new();
    let (mut els, mut nodes) = (in_flow.into_iter(), in_flow_nodes.into_iter());
    while let (Some(first_el), Some(first_node)) = (els.next(), nodes.next()) {
        let mut row_els = vec![first_el];
        let mut row_nodes = vec![first_node];
        for _ in 0..columns.saturating_sub(1) {
            match (els.next(), nodes.next()) {
                (Some(el), Some(node)) => {
                    row_els.push(el);
                    row_nodes.push(node);
                }
                _ => break,
            }
        }
        let fills = row_nodes
            .iter()
            .map(|c| (child_fills(c, true), child_fills(c, false)))
            .collect::<Vec<_>>();
        row_fills.push((fills.iter().any(|(w, _)| *w), fills.iter().any(|(_, h)| *h)));
        rows.push(iced::Element::new(Box {
            row: true,
            children: row_els,
            fills,
            gap: spacing,
            padding: 0.0,
            width: iced::Length::Shrink,
            height: iced::Length::Shrink,
            align_x: column_align(align),
            align_y: row_align(align),
            style: iced::widget::container::Style::default(),
        }));
    }

    let mut base: iced::Element<'_, Message> = iced::Element::new(Box {
        row: false,
        children: rows,
        fills: row_fills,
        gap: spacing,
        padding,
        width: w_len,
        height: h_len,
        align_x: column_align(align),
        align_y: row_align(align),
        style: iced_style,
    });

    // A node with an id is addressable: a press over it is reported
    // (`on-pointer-down`, the component raises a window and starts a drag or
    // resize), a release ends the press (and, near the press, is a click),
    // and a tile (`cursor: pointer`) is double-clickable. The cursor token
    // sets the shape.
    if let Some(id) = id_of(node) {
        let mut area = widget::MouseArea::new(base)
            .on_press(Message::PointerDown(surface, id))
            .on_release(Message::PointerUp);
        if has_registry && is_tile(&style) {
            area = area.on_double_click(Message::DoubleClick(id));
        }
        if let Some(cursor) = iced_cursor(style.cursor) {
            area = area.interaction(cursor);
        }
        base = area.into();
    }

    // The resize affordance: a `cursor: resize` container is the component's
    // chrome-less grip node; the host draws the marker (as it draws the
    // focus ring). The marker is transparent to the mouse (its program
    // reports no interaction), so the node's cursor and press events are
    // untouched.
    if style.cursor == WCursor::Resize {
        base = widget::stack(vec![base, grip_marker(style.w as f32, style.h as f32)]).into();
    }

    // The positioned children (a window, a grip): stacked on top at their
    // `(x, y)`. The stack sizes to its base layer (the grid, already sized),
    // so the positioned children place without resizing it.
    let positioned: Vec<&Tree> = children.iter().filter(|c| is_positioned(c)).collect();
    if positioned.is_empty() {
        return base;
    }
    let mut layers = vec![base];
    let mut pos: Vec<(u32, &Tree)> = positioned.iter().map(|c| (z_of(c), *c)).collect();
    pos.sort_by_key(|&(z, _)| z);
    for (_, c) in pos {
        // A positioned container is a window: opaque to the mouse, as the
        // web host's div is. Iced's stack passes a `None` layer to the
        // layers below, so without this a window with no cursor token (its
        // body) would leak the tile's pointer through it.
        // A positioned child is a window or a grip, never a title bar, so it
        // takes no top radius.
        layers.push(widget::opaque(map_tree(
            c,
            surface,
            has_registry,
            panels,
            assets,
            focus,
            in_grab_for_children,
            WRadius::None,
        )));
    }
    widget::stack(layers).into()
}

/// A positioned container (a window): its content (its base and its own
/// positioned children) at its `(x, y)`, clamped to the canvas — the host's
/// fixed-position widget, reused for the component's own windows.
fn positioned_element<'a>(
    node: &'a Tree,
    surface: Surface,
    has_registry: bool,
    panels: &'a [Panel],
    assets: &'a BTreeMap<String, Vec<u8>>,
    focus: Option<(u32, Surface)>,
    in_grab: bool,
) -> iced::Element<'a, Message> {
    let (x, y) = match node {
        Tree::Row(_, _, s, _) | Tree::Column(_, _, s, _) | Tree::Grid(_, _, s, _) => {
            (s.x as f32, s.y as f32)
        }
        _ => (0.0, 0.0),
    };
    // A positioned container is a window or a grip, never a title bar.
    let content = if matches!(node, Tree::Grid(..)) {
        map_grid(
            node,
            surface,
            has_registry,
            panels,
            assets,
            focus,
            in_grab,
            WRadius::None,
        )
    } else {
        map_container(
            node,
            surface,
            has_registry,
            is_row(node),
            panels,
            assets,
            focus,
            in_grab,
            WRadius::None,
        )
    };
    iced::Element::new(PanelWidget { content, x, y })
}

/// No panel: a panel's tree seats nothing (a panel runs a demo, not a
/// multi-component app). A `static` so the empty slice outlives the element
/// it feeds.
static EMPTY_PANELS: [Panel; 0] = [];

/// The placeholder for an image the host cannot draw (the browser module, or
/// a native `src` with no file): a box, the node's size (a host default when
/// it is 0), a dim marker, the host's standard border.
fn image_placeholder(w: f32, h: f32) -> iced::Element<'static, Message> {
    use iced::widget;
    let marker = widget::text("image")
        .size(14.0)
        .color(iced::Color::from_rgb8(0x8f, 0x9b, 0xc0));
    widget::container(marker)
        .center_x(iced::Length::Fixed(w))
        .center_y(iced::Length::Fixed(h))
        .style(|_: &iced::Theme| iced::widget::container::Style {
            text_color: None,
            background: None,
            border: iced::Border {
                color: iced::Color::from_rgb8(0x41, 0x48, 0x68),
                width: 1.0,
                radius: iced::border::radius(6.0),
            },
            shadow: iced::Shadow::default(),
            snap: false,
        })
        .into()
}

/// Map the tree onto iced widgets. `surface` names the component a node
/// belongs to (the main app's and a panel's id spaces overlap), `panels`
/// seats a panel whose handle is a content slot's id, `focus` is the focused
/// tab stop (the keyboard ring, as its id and surface; only its owner draws
/// the ring), and `top_radius` is the window radius a title bar child rounds
/// its top corners to (none outside a window).
fn map_tree<'a>(
    node: &'a Tree,
    surface: Surface,
    has_registry: bool,
    panels: &'a [Panel],
    assets: &'a BTreeMap<String, Vec<u8>>,
    focus: Option<(u32, Surface)>,
    in_grab: bool,
    top_radius: WRadius,
) -> iced::Element<'a, Message> {
    use iced::widget;
    match node {
        Tree::Text(content, style) => {
            let mut text = widget::text(content.as_str()).size(size_pt(style.size));
            if let Some(color) = iced_color(style.color) {
                text = text.color(color);
            }
            text.into()
        }
        Tree::Button(id, label, style, subtle) => {
            // The label carries the component's style; the button chrome
            // matches the web page (theme.rs) — a host concern, like the
            // TUI's focus ring. The page's 6px/16px padding.
            let mut label = widget::text(label.as_str()).size(size_pt(style.size));
            if let Some(color) = iced_color(style.color) {
                label = label.color(color);
            }
            // A focused button takes the keyboard ring: the accent border
            // in place of its own (the page's `:focus-visible` does the
            // same). A button with no id is display-only, so it is never
            // focused.
            let ringed = id.is_some_and(|id| focused_here(focus, surface, id));
            // A subtle button is link-like: no fill, no frame, no padding.
            let mut button = widget::button(label).style(if *subtle {
                if ringed {
                    theme::button_style_subtle_ringed
                } else {
                    theme::button_style_subtle
                }
            } else if ringed {
                theme::button_style_ringed
            } else {
                theme::button_style
            });
            if !*subtle {
                button = button.padding(iced::Padding {
                    top: 6.0,
                    right: 16.0,
                    bottom: 6.0,
                    left: 16.0,
                });
            }
            // A button with no id is display-only.
            if let Some(id) = id {
                button = button.on_press(Message::Click(surface, *id));
            }
            button.into()
        }
        Tree::Input(id, content, width, style) => {
            // The field's chrome matches the web page (theme.rs), as the
            // button's does; the field's text takes the node's semantic
            // color (the page's style class does the same).
            let value = iced_color(style.color).unwrap_or_else(|| theme::style().text_color);
            // A fixed field width: the component's character count on the
            // field's font scale (a character is about half an em), or the
            // host's own default when it is `0`. Content past it scrolls (a
            // host concern, like the button's chrome).
            let px = if *width > 0 {
                *width as f32 * size_pt(style.size) * 0.5
            } else {
                80.0
            };
            // A focused field takes the keyboard ring (the accent border —
            // the page's `:focus-visible` does the same), and it has a real
            // iced id (surface-qualified, so the main app's and a panel's
            // id spaces do not collide): `operation::focus` targets it when
            // the ring moves there, so the keys type into it.
            let ringed = id.is_some_and(|id| focused_here(focus, surface, id));
            let mut input = widget::text_input("", content.as_str())
                .width(iced::Length::Fixed(px))
                .padding(iced::Padding {
                    top: 6.0,
                    right: 16.0,
                    bottom: 6.0,
                    left: 16.0,
                })
                .size(size_pt(style.size))
                .style(theme::input_style(value, ringed));
            // iced disables a text input without an `on_input`; a field
            // with no id is unaddressable (the WIT identity note), so that
            // is exactly the right rendering for it.
            if let Some(id) = id {
                input = input
                    .id(input_iced_id(surface, *id))
                    .on_input(move |text| Message::Text(surface, *id, text))
                    // Enter on a focused field: iced captures it (a submit)
                    // and never delivers it to the keyboard ring or
                    // `on-key` — a field's enter is not a tile's. The buffer
                    // is already the component's through `on-text`, so the
                    // submit carries only the field's id.
                    .on_submit(Message::InputSubmit(surface, *id));
            }
            input.into()
        }
        // An image node: the host's rendering of the `src`. Natively iced's
        // `svg` rasterizes the file on demand (the `--dump` path does so
        // synchronously), and a missing file falls back to the placeholder
        // box. In the browser there is no filesystem: the page's assets (the
        // registry's icons, base64) are rasterized from memory, and a `src`
        // with no asset falls back to the placeholder.
        Tree::Image(_, src, width, height) => {
            let w = if *width > 0 { *width as f32 } else { 64.0 };
            let h = if *height > 0 { *height as f32 } else { 64.0 };
            #[cfg(not(target_arch = "wasm32"))]
            {
                if std::path::Path::new(src).is_file() {
                    widget::svg(iced_core::svg::Handle::from_path(src.as_str()))
                        .width(iced::Length::Fixed(w))
                        .height(iced::Length::Fixed(h))
                        .into()
                } else {
                    image_placeholder(w, h)
                }
            }
            #[cfg(target_arch = "wasm32")]
            {
                match assets.get(src) {
                    Some(bytes) => widget::svg(iced_core::svg::Handle::from_memory(bytes.clone()))
                        .width(iced::Length::Fixed(w))
                        .height(iced::Length::Fixed(h))
                        .into(),
                    None => image_placeholder(w, h),
                }
            }
        }
        // A link: no decoration at rest, an underline on hover (the web
        // host's `.waui-link`), a pointer cursor. Iced's `Rich` link opens
        // the `href` on a press released over it, and captures the press so
        // it stays off the component's pointer channel. A focused link
        // takes the keyboard ring as a bordered wrapper (a `Rich` span has
        // no style hook): the accent line, drawn in its bounds.
        Tree::Link(id, label, href, style) => {
            let color = iced_color(style.color).unwrap_or_else(|| theme::style().text_color);
            let span: widget::text::Span<'_, String, iced::Font> =
                widget::text::Span::new(label.as_str())
                    .size(size_pt(style.size))
                    .color(color)
                    .link(href.clone());
            let text = widget::rich_text(vec![span])
                .on_link_click(move |href| Message::OpenUrl(surface, *id, href));
            // A link with no id is display-only (the WIT identity note), so
            // it is never focused.
            if id.is_some_and(|id| focused_here(focus, surface, id)) {
                widget::container(text)
                    .style(|_: &iced::Theme| iced::widget::container::Style {
                        text_color: None,
                        background: None,
                        border: iced::Border {
                            color: iced::Color::from_rgb8(0x7a, 0xa2, 0xf7),
                            width: 2.0,
                            radius: iced::border::radius(6.0),
                        },
                        shadow: iced::Shadow::default(),
                        snap: false,
                    })
                    .into()
            } else {
                text.into()
            }
        }
        Tree::Picker(id, options, selected, style) => {
            let picker = PickerWidget {
                id: *id,
                surface,
                options: options.clone(),
                selected: *selected,
                style: *style,
                on_select: std::boxed::Box::new(move |pid, index| {
                    Message::PickerSelect(surface, pid, index)
                }),
            };
            iced::Element::new(picker)
        }
        Tree::Dialog(id, direction, align, children) => {
            // A dialog's children are its own content, not a window's title
            // bar, so they take no top radius.
            let child_elements: Vec<_> = children
                .iter()
                .map(|c| {
                    map_tree(
                        c,
                        surface,
                        has_registry,
                        panels,
                        assets,
                        focus,
                        in_grab,
                        WRadius::None,
                    )
                })
                .collect();
            let dialog = DialogWidget {
                id: *id,
                direction: *direction,
                align: *align,
                children: child_elements,
                on_click: std::boxed::Box::new(move |did| Message::Click(surface, did)),
            };
            iced::Element::new(dialog)
        }
        // A container: its in-flow children, its chrome, and its positioned
        // children (see `map_container`). A positioned one (a window) is the
        // host's fixed-position widget at its `(x, y)`.
        Tree::Row(..) | Tree::Column(..) | Tree::Grid(..) => {
            if is_positioned(node) {
                positioned_element(node, surface, has_registry, panels, assets, focus, in_grab)
            } else if matches!(node, Tree::Grid(..)) {
                map_grid(
                    node,
                    surface,
                    has_registry,
                    panels,
                    assets,
                    focus,
                    in_grab,
                    top_radius,
                )
            } else {
                map_container(
                    node,
                    surface,
                    has_registry,
                    is_row(node),
                    panels,
                    assets,
                    focus,
                    in_grab,
                    top_radius,
                )
            }
        }
    }
}

#[cfg(test)]
mod cursor_tests {
    //! The cursor is the topmost widget's shape. A window over a tile shows
    //! the window's (default), not the tile's (pointer). The dump renders
    //! with an unavailable cursor, so the check drives the window's own
    //! update path (the one the runtime's cursor follows) with an available
    //! one and reads the interaction back.

    use super::*;
    use host_shared::waui::ui::widget::Style as WStyle;
    use iced_core::mouse;

    /// The desktop's occlusion, hand-built: a tile (`pointer`) under a
    /// window (`default`) that covers its middle, the window's title bar
    /// (`grab`) and grip (`resize`). No registry entry, no panel: the
    /// content slot is empty.
    fn occlusion_tree() -> Tree {
        let titlebar = Tree::Row(
            Some(100_200),
            WAlign::Center,
            ContainerStyle {
                h: 36,
                stretch: WStretch::Main,
                background: WBackground::Bar,
                cursor: WCursor::Grab,
                ..ContainerStyle::default()
            },
            vec![Tree::Text(
                "win".to_string(),
                WStyle {
                    color: WColor::Neutral,
                    size: WSize::Medium,
                },
            )],
        );
        let content = Tree::Row(
            Some(10_000),
            WAlign::Center,
            ContainerStyle {
                stretch: WStretch::Both,
                ..ContainerStyle::default()
            },
            Vec::new(),
        );
        let grip = Tree::Row(
            Some(100_500),
            WAlign::Center,
            ContainerStyle {
                positioned: true,
                x: 183,
                y: 183,
                w: 14,
                h: 14,
                cursor: WCursor::Resize,
                ..ContainerStyle::default()
            },
            Vec::new(),
        );
        let window = Tree::Column(
            Some(100_000),
            WAlign::Start,
            ContainerStyle {
                positioned: true,
                x: 150,
                y: 150,
                w: 200,
                h: 200,
                z: 10,
                background: WBackground::Panel,
                ..ContainerStyle::default()
            },
            vec![titlebar, content, grip],
        );
        let tile = Tree::Column(
            Some(100),
            WAlign::Center,
            ContainerStyle {
                positioned: true,
                x: 100,
                y: 100,
                w: 300,
                h: 300,
                background: WBackground::Panel,
                cursor: WCursor::Pointer,
                ..ContainerStyle::default()
            },
            vec![Tree::Text(
                "tile".to_string(),
                WStyle {
                    color: WColor::Neutral,
                    size: WSize::Medium,
                },
            )],
        );
        Tree::Column(
            Some(1),
            WAlign::Start,
            ContainerStyle {
                stretch: WStretch::Both,
                ..ContainerStyle::default()
            },
            vec![tile, window],
        )
    }

    /// The interaction the canvas reports at `(x, y)`: the window's own
    /// update path (the one the runtime's cursor follows), with the cursor
    /// available at the point.
    fn interaction_at(tree: &Tree, x: u32, y: u32) -> mouse::Interaction {
        pin_dump_fonts();
        let mut renderer = create_headless_renderer().expect("no headless renderer");
        let size = iced::Size::new(960.0, 600.0);
        let assets = BTreeMap::new();
        let element = view_tree(tree, true, &[], &assets, None);
        let mut ui = iced_runtime::user_interface::UserInterface::build(
            element,
            size,
            iced_runtime::user_interface::Cache::new(),
            &mut renderer,
        );
        let position = iced_core::Point::new(x as f32, y as f32);
        let event = iced_core::Event::Mouse(mouse::Event::CursorMoved { position });
        let mut clipboard = iced_core::clipboard::Null;
        let mut messages = Vec::new();
        let (state, _) = ui.update(
            std::slice::from_ref(&event),
            mouse::Cursor::Available(position),
            &mut renderer,
            &mut clipboard,
            &mut messages,
        );
        match state {
            iced_runtime::user_interface::State::Updated {
                mouse_interaction, ..
            } => mouse_interaction,
            iced_runtime::user_interface::State::Outdated => {
                panic!("the interface went outdated during update")
            }
        }
    }

    /// A dialog renders in a `render_png` frame: the dim backdrop over the
    /// full viewport, and the centered panel (its border and text) over the
    /// dimmed content. `build` alone leaves the overlay unset (the dialog
    /// renders exclusively through it, never in flow), so without the
    /// overlay-collecting `update` the frame is uniform background.
    #[test]
    fn render_png_shows_an_open_dialog() {
        let dialog = Tree::Dialog(
            Some(10),
            WDirection::Column,
            WAlign::Center,
            vec![
                Tree::Text(
                    "waui".to_string(),
                    WStyle {
                        color: WColor::Accent,
                        size: WSize::Large,
                    },
                ),
                Tree::Text(
                    "a window manager for web components".to_string(),
                    WStyle {
                        color: WColor::Dim,
                        size: WSize::Small,
                    },
                ),
                Tree::Button(
                    Some(11),
                    "close".to_string(),
                    WStyle {
                        color: WColor::Neutral,
                        size: WSize::Medium,
                    },
                    false,
                ),
            ],
        );
        let root = Tree::Column(
            Some(1),
            WAlign::Start,
            ContainerStyle {
                stretch: WStretch::Both,
                ..ContainerStyle::default()
            },
            vec![dialog],
        );
        let size = iced::Size::new(800.0, 600.0);
        let assets = BTreeMap::new();
        let element = view_tree(&root, false, &[], &assets, None);
        let (w, h, rgba) = render_rgba(element, size);
        assert_eq!((w, h), (800, 600));

        // The canvas background (RGB); the screenshot is RGBA, row-major.
        let px = |x: u32, y: u32| -> [u8; 3] {
            let i = (y * w + x) as usize * 4;
            [rgba[i], rgba[i + 1], rgba[i + 2]]
        };
        let max_channel = |c: [u8; 3]| c.iter().copied().max().unwrap();

        // The backdrop (60% black) dims a corner far from the centered panel
        // well below the plain background (max channel 38).
        let corner = px(20, 20);
        assert!(
            max_channel(corner) < 20,
            "expected a dimmed backdrop at the corner, got {corner:?}"
        );
        // The panel's border and text rise above the background and the
        // backdrop: at least one pixel is clearly brighter.
        let saw_panel = (0..h).flat_map(|y| (0..w).map(move |x| px(x, y))).any(|c| {
            let m = max_channel(c);
            m > 60
        });
        assert!(saw_panel, "expected the panel's border or text to render");
        // The panel is opaque: a point in its padding band (inside the panel,
        // outside the children) is the panel background (#1a1b26), not the dim
        // backdrop. A transparent panel would show the dimmed backdrop here.
        let interior = px(275, 240);
        let near_bg = (interior[0] as i32 - 26).abs()
            + (interior[1] as i32 - 27).abs()
            + (interior[2] as i32 - 38).abs()
            < 12;
        assert!(
            near_bg,
            "expected the panel background (#1a1b26) at the interior, got {interior:?}"
        );
    }

    #[test]
    fn topmost_widget_sets_the_cursor() {
        let tree = occlusion_tree();
        // The window's body, over the tile: the window (no token) wins —
        // the tile's pointer must not leak through the occluding window.
        assert_eq!(interaction_at(&tree, 250, 250), mouse::Interaction::Idle);
        // The tile, outside the window: the tile's pointer.
        assert_eq!(interaction_at(&tree, 120, 120), mouse::Interaction::Pointer);
        // The window's title bar, over the tile: the bar's grab.
        assert_eq!(interaction_at(&tree, 250, 160), mouse::Interaction::Grab);
        // The window's grip, over the tile: the grip's resize.
        assert_eq!(
            interaction_at(&tree, 340, 340),
            mouse::Interaction::ResizingDiagonallyDown
        );
    }
}

#[cfg(test)]
mod focus_tests {
    //! The keyboard ring: the actionable widgets as tab stops, the ring's
    //! movement, and the key names the host reports.

    use super::*;
    use host_shared::waui::ui::widget::{
        Align as WAlign, Cursor as WCursor, Direction as WDirection, Style as WStyle,
    };

    /// A tile: a pointer container with an id.
    fn tile(id: u32) -> Tree {
        Tree::Column(
            Some(id),
            WAlign::Center,
            ContainerStyle {
                cursor: WCursor::Pointer,
                ..ContainerStyle::default()
            },
            vec![Tree::Text(
                "tile".to_string(),
                WStyle {
                    color: WColor::Neutral,
                    size: WSize::Medium,
                },
            )],
        )
    }

    /// A window (positioned) holding its chrome and content.
    fn window(children: Vec<Tree>) -> Tree {
        Tree::Column(
            Some(10_000),
            WAlign::Start,
            ContainerStyle {
                positioned: true,
                ..ContainerStyle::default()
            },
            children,
        )
    }

    fn button(id: u32) -> Tree {
        Tree::Button(
            Some(id),
            "button".to_string(),
            WStyle {
                color: WColor::Neutral,
                size: WSize::Medium,
            },
            false,
        )
    }

    fn input(id: u32) -> Tree {
        Tree::Input(
            Some(id),
            "input".to_string(),
            0,
            WStyle {
                color: WColor::Neutral,
                size: WSize::Medium,
            },
        )
    }

    fn link(id: u32) -> Tree {
        Tree::Link(
            Some(id),
            "link".to_string(),
            "https://example.com".to_string(),
            WStyle {
                color: WColor::Neutral,
                size: WSize::Medium,
            },
        )
    }

    /// A stop with `id`, on the main surface, of `kind`, in the main
    /// context (for the ring's movement tests).
    fn stop(id: u32, kind: StopKind) -> FocusStop {
        FocusStop {
            id,
            owner: Surface::Main,
            kind,
            context: StopContext::Main,
        }
    }

    #[test]
    fn actionable_widgets_are_the_tab_stops() {
        // Two grid tiles, a button, an input, and a link, then a window
        // (positioned) holding its close marker (a pointer container —
        // chrome, a clicker), a button, an input, and a link.
        let tree = Tree::Column(
            Some(1),
            WAlign::Start,
            ContainerStyle::default(),
            vec![
                tile(100),
                tile(101),
                button(2),
                input(8),
                link(3),
                window(vec![tile(77), button(78), input(79), link(80)]),
            ],
        );
        let mut stops = Vec::new();
        focus_stops(&tree, Surface::Main, true, &RingCtx::MAIN, &[], &mut stops);
        assert_eq!(
            stops,
            vec![
                stop(100, StopKind::Tile),
                stop(101, StopKind::Tile),
                stop(2, StopKind::Button),
                stop(8, StopKind::Input),
                stop(3, StopKind::Link),
                stop(77, StopKind::Clicker),
                stop(78, StopKind::Button),
                stop(79, StopKind::Input),
                stop(80, StopKind::Link),
            ]
        );
        // A standalone host has no tiles: the pointer containers (the two
        // grid tiles, the window's close marker) are clickers.
        let mut stops = Vec::new();
        focus_stops(&tree, Surface::Main, false, &RingCtx::MAIN, &[], &mut stops);
        assert_eq!(
            stops
                .iter()
                .map(|s| s.kind)
                .filter(|k| matches!(k, StopKind::Tile))
                .count(),
            0
        );
        assert_eq!(
            stops
                .iter()
                .map(|s| s.kind)
                .filter(|k| matches!(k, StopKind::Clicker))
                .count(),
            3
        );
    }

    #[test]
    fn unaddressable_widgets_are_not_stops() {
        // A button, an input, a link, and a pointer container the component
        // gave no id: none of them is addressable, so none is a stop.
        let tree = Tree::Column(
            None,
            WAlign::Start,
            ContainerStyle::default(),
            vec![
                Tree::Button(
                    None,
                    "button".to_string(),
                    WStyle {
                        color: WColor::Neutral,
                        size: WSize::Medium,
                    },
                    false,
                ),
                Tree::Input(
                    None,
                    "input".to_string(),
                    0,
                    WStyle {
                        color: WColor::Neutral,
                        size: WSize::Medium,
                    },
                ),
                Tree::Link(
                    None,
                    "link".to_string(),
                    "https://example.com".to_string(),
                    WStyle {
                        color: WColor::Neutral,
                        size: WSize::Medium,
                    },
                ),
                Tree::Column(
                    None,
                    WAlign::Center,
                    ContainerStyle {
                        cursor: WCursor::Pointer,
                        ..ContainerStyle::default()
                    },
                    Vec::new(),
                ),
            ],
        );
        let mut stops = Vec::new();
        focus_stops(&tree, Surface::Main, true, &RingCtx::MAIN, &[], &mut stops);
        assert!(stops.is_empty());
    }

    #[test]
    fn the_ring_moves_wraps_and_starts() {
        let stops = vec![
            stop(1, StopKind::Tile),
            stop(2, StopKind::Button),
            stop(3, StopKind::Input),
        ];
        assert_eq!(ring_next(&stops, None, false), Some((1, Surface::Main)));
        assert_eq!(ring_next(&stops, None, true), Some((3, Surface::Main)));
        assert_eq!(
            ring_next(&stops, Some((1, Surface::Main)), false),
            Some((2, Surface::Main))
        );
        assert_eq!(
            ring_next(&stops, Some((3, Surface::Main)), false),
            Some((1, Surface::Main))
        );
        assert_eq!(
            ring_next(&stops, Some((3, Surface::Main)), true),
            Some((2, Surface::Main))
        );
        assert_eq!(
            ring_next(&stops, Some((1, Surface::Main)), true),
            Some((3, Surface::Main))
        );
        // A stale focus (a widget a diff removed) starts the ring.
        assert_eq!(
            ring_next(&stops, Some((99, Surface::Main)), false),
            Some((1, Surface::Main))
        );
        assert_eq!(
            ring_next(&stops, Some((99, Surface::Main)), true),
            Some((3, Surface::Main))
        );
        // The same id on another surface is a different stop (the id spaces
        // overlap).
        let stops = vec![
            stop(1, StopKind::Tile),
            FocusStop {
                id: 1,
                owner: Surface::Panel(10_000),
                kind: StopKind::Button,
                context: StopContext::Main,
            },
        ];
        assert_eq!(
            ring_next(&stops, Some((1, Surface::Main)), false),
            Some((1, Surface::Panel(10_000)))
        );
        // No stops: nowhere to move.
        assert_eq!(ring_next(&[], None, false), None);
        assert_eq!(ring_next(&[], Some((1, Surface::Main)), true), None);
    }

    #[test]
    fn the_ring_is_contained_to_a_window() {
        // A main button, then a window (positioned) whose content slot (id
        // 5) inlines a panel holding a button and an input. The window's
        // stops are in the window's context; the main button is in the main
        // context.
        let content_slot = Tree::Row(
            Some(5),
            WAlign::Center,
            ContainerStyle::default(),
            Vec::new(),
        );
        let tree = Tree::Column(
            Some(1),
            WAlign::Start,
            ContainerStyle::default(),
            vec![button(2), window(vec![content_slot])],
        );
        let panel_tree = Tree::Column(
            None,
            WAlign::Start,
            ContainerStyle::default(),
            vec![button(78), input(79)],
        );
        let panels = vec![(5u32, &panel_tree)];
        let mut stops = Vec::new();
        focus_stops(
            &tree,
            Surface::Main,
            true,
            &RingCtx::MAIN,
            &panels,
            &mut stops,
        );
        // The main button is in the main context; the window's inlined stops
        // are in the window's context.
        assert_eq!(stops[0].context, StopContext::Main);
        assert_eq!(stops[1].context, StopContext::Window(5));
        assert_eq!(stops[2].context, StopContext::Window(5));
        // Tabbing from the lone main stop wraps to itself (it does not fall
        // through to the window).
        assert_eq!(
            ring_next(&stops, Some((2, Surface::Main)), false),
            Some((2, Surface::Main))
        );
        // Tabbing from a window stop wraps within the window.
        assert_eq!(
            ring_next(&stops, Some((78, Surface::Panel(5))), false),
            Some((79, Surface::Panel(5)))
        );
        assert_eq!(
            ring_next(&stops, Some((79, Surface::Panel(5))), false),
            Some((78, Surface::Panel(5)))
        );
        // Shift+tab from a window stop wraps back within the window.
        assert_eq!(
            ring_next(&stops, Some((78, Surface::Panel(5))), true),
            Some((79, Surface::Panel(5)))
        );
    }

    #[test]
    fn the_ring_is_contained_to_a_dialog() {
        // A main button, then a dialog (id 10) holding a button. The dialog
        // is modal: its stop is in the dialog's context, and the ring wraps
        // within it (and enters it from the main stop).
        let dialog = Tree::Dialog(
            Some(10),
            WDirection::Column,
            WAlign::Center,
            vec![button(11)],
        );
        let tree = Tree::Column(
            Some(1),
            WAlign::Start,
            ContainerStyle::default(),
            vec![button(2), dialog],
        );
        let mut stops = Vec::new();
        focus_stops(&tree, Surface::Main, true, &RingCtx::MAIN, &[], &mut stops);
        // The main button is in the main context; the dialog's button is in
        // the dialog's context.
        assert_eq!(stops[0].context, StopContext::Main);
        assert_eq!(stops[1].context, StopContext::Dialog(10));
        // The dialog is modal: tabbing from the main stop enters it.
        assert_eq!(
            ring_next(&stops, Some((2, Surface::Main)), false),
            Some((11, Surface::Main))
        );
        // And the ring wraps within the dialog (its lone stop wraps to
        // itself).
        assert_eq!(
            ring_next(&stops, Some((11, Surface::Main)), false),
            Some((11, Surface::Main))
        );
    }

    #[test]
    fn input_ids_are_surface_qualified() {
        // The main app's and a panel's id spaces overlap, so the iced ids
        // must not.
        assert_ne!(
            input_iced_id(Surface::Main, 8),
            input_iced_id(Surface::Panel(10_000), 8)
        );
        // And the same input keeps the same id across a rebuild (a stable
        // string, not a fresh allocation's address).
        assert_eq!(
            input_iced_id(Surface::Main, 8),
            input_iced_id(Surface::Main, 8)
        );
    }

    #[test]
    fn key_names_match_the_tui_host() {
        use iced::keyboard::key::Named;
        let none = iced::keyboard::Modifiers::NONE;
        let shift = iced::keyboard::Modifiers::SHIFT;
        let ctrl_alt = iced::keyboard::Modifiers::CTRL.union(iced::keyboard::Modifiers::ALT);
        let named = |n: Named| iced::keyboard::Key::Named(n);
        assert_eq!(key_name(named(Named::Escape), none), "Escape");
        assert_eq!(key_name(named(Named::Enter), none), "Enter");
        assert_eq!(key_name(named(Named::Tab), none), "Tab");
        assert_eq!(key_name(named(Named::Tab), shift), "Shift+Tab");
        assert_eq!(key_name(named(Named::Space), none), " ");
        assert_eq!(
            key_name(iced::keyboard::Key::Character("a".into()), none),
            "a"
        );
        assert_eq!(
            key_name(iced::keyboard::Key::Character("a".into()), shift),
            "A"
        );
        assert_eq!(key_name(iced::keyboard::Key::Unidentified, none), "");
        // The window-switching chords: the modifiers prefix the tab.
        assert_eq!(key_name(named(Named::Tab), ctrl_alt), "Control+Alt+Tab");
        assert_eq!(
            key_name(named(Named::Tab), ctrl_alt.union(shift)),
            "Control+Alt+Shift+Tab"
        );
    }
}
