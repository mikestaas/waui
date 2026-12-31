//! The platform-neutral core of the TUI host: the wasmtime `Host` (clock,
//! refresh request, registry, and windows), the tree-to-ratatui renderer,
//! the host-local focus ring, and the `--dump` frame printer.
//!
//! The renderer and the focus ring are pure functions of the tree and the
//! host's local state, so they are shared by the native binary (a real
//! terminal, via crossterm) and the browser module (an xterm.js terminal,
//! via the `web` module). What differs per platform is only the I/O: the
//! engine (Cranelift natively, the Pulley interpreter in the browser), the
//! clock, and how a component is loaded. [`dump_frame`] is the shared
//! byte-parity surface between the two.
//!
//! A TUI host for waui components: real terminal layout (ratatui) — rows
//! and columns, framed buttons — plus a host-local focus ring. The
//! component has no focus concept; which button is highlighted is a host
//! concern.
//!
//! With a registry (`--entry name=path`, repeatable) the host is a
//! multi-window interface: a window manager. A double-clicked tile (a
//! container with an id in the tile range, as the web host's `.tile` marks
//! it) opens its entry as a window — the entry's component running in its
//! own store, drawn as an overlapping bordered box. Windows stack in z-order
//! (newest on top) and cascade their placement; tab and shift+tab move the
//! focus ring (as on the iced host) except a tab held with control, and the
//! control+alt+tab window-switching chords forward to the app. Esc is an app
//! key: it closes the frontmost window, a no-op with none open.
//!
//! The loop wakes each component — the app and every window — at the
//! period it requests with `schedule` (0 = never; the 50ms event poll sets
//! the granularity) and, when the `changes` diff is non-empty, refreshes
//! its retained tree — a content-only diff in place, a structural one
//! re-queried from `view` (a diff cannot carry id-less nodes) — and
//! rebuilds; otherwise it redraws.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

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
    build_tree, waui, App, AppImports, ContainerStyle, Entry, EntrySpec, Error, Retained, Tree,
    ViewportSize,
};

// The contract's style tokens, aliased to avoid clashing with ratatui's
// `Color` and `Style`.
use host_shared::waui::ui::widget::{
    Align as WAlign, Background as WBackground, Color as WColor, Cursor as WCursor,
    Direction as WDirection, Size as WSize, Stretch as WStretch, Style as WStyle,
};

use ratatui::{
    backend::TestBackend,
    buffer::{Buffer, CellDiffOption},
    layout::{Alignment, Margin, Position, Rect, Size},
    style::{Color, Modifier, Style},
    text::Line,
    widgets::{Block, Borders, Clear, Paragraph},
    Frame, Terminal,
};
// The halfblocks image encoder: the vendored copy of ratatui-image's
// pure-Rust halfblocks path, for the `--dump` frame (both builds: a dump
// must not emit a terminal graphics protocol, and the path is the
// byte-parity surface with the other host's dump).
mod halfblocks;
// The sixel image encoder, for the browser's live terminal (the page's
// xterm.js image addon renders it). The encoder is icy_sixel, the same
// crate ratatui-image uses natively (ratatui-image itself does not compile
// for wasm32-unknown-unknown, its encoder does).
#[cfg(target_arch = "wasm32")]
mod sixel;

// The decoded images and their rasters: the `image` crate's type. `FilterType`
// is the resize filter the native protocol path uses (the halfblocks encoder
// carries its own, in `halfblocks.rs`), so it is native-only.
#[cfg(not(target_arch = "wasm32"))]
use image::imageops::FilterType;
use image::DynamicImage;

/// The component's refresh request, shared between the world-import impl
/// (the writer) and the loop (the reader): the period in ms, 0 = no
/// periodic wake, and the last wake.
#[derive(Default)]
pub struct Wake {
    pub rate_ms: u64,
    pub last_wake_ms: u64,
}

/// One surface's focus ring: its targets (in pre-order), the ring's
/// position among them, and the focused id.
#[derive(Default, Clone)]
pub struct Surface {
    pub focus_idx: usize,
    pub targets: Vec<FocusTarget>,
    pub focus: Option<u32>,
    /// The stop focused when the newest window opened (the opener). On
    /// close, the ring re-seats on it (if still a valid target) instead of
    /// wrapping to an arbitrary stop.
    pub opener: Option<u32>,
}

/// An open window: the entry's component running in its own store (the
/// world's imports take the store's data, not a store handle, so a window
/// gets its own), its retained tree, and its ring. The window's chrome and
/// placement are the app's (the component draws them); the host only seats
/// this component's tree in the app's content slot (the container whose id
/// is the handle).
pub struct Window {
    pub handle: u32,
    pub store: Store<Host>,
    pub app: App,
    pub retained: Retained,
    pub tree: Tree,
    pub wake: Arc<Mutex<Wake>>,
    /// Whether the window's component was driven (a click, a text edit, or a
    /// tick) since the last `changes` call.
    pub pending: bool,
    pub surface: Surface,
}

/// The host's implementation of the world's imports. The world's imports
/// take the store's data, not a store handle, so a window this host opens
/// carries its own store and its own copy of the windows it opens.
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
    /// The registry (`--entry`): a non-empty one makes this host a
    /// multi-window host.
    pub entries: Vec<EntrySpec>,
    /// The entry components' bytes, as the page handed them over (the
    /// browser: `run`'s snapshot, then `components-add` as its background
    /// fetches resolve; the native host keeps it empty and reads from the
    /// filesystem). An arc, shared with the windows' hosts and with the
    /// live-host handle the page's `components-add` export writes through.
    pub components: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    /// The image state: the draw mode, the page's assets, and the decoded
    /// images (the registry's icons, keyed by `src`).
    pub image: ImageState,
    /// The open windows, in z-order (last = topmost).
    pub windows: Vec<Window>,
    /// The next window handle (the host's flat id, from [`HANDLE_BASE`]).
    pub next_handle: u32,
    /// The app area in pixels (the terminal's): what the world's `viewport`
    /// import reports, and the space a pointer cell maps into. `(0, 0)` on a
    /// dump (the unknown size: a component skips viewport-dependent math on
    /// it) and until a driver sets it.
    pub viewport: (u32, u32),
    /// The world's `embedded` import: whether this host runs the component
    /// inside a window it opened.
    pub embedded: bool,
    /// The world's `has-page` import: whether this host runs in a browser
    /// page. The browser build always does; the native host never does,
    /// unless `--page` (the parity selftest's native side).
    pub page: bool,
}

/// The first window handle. The app uses a window's handle as the id of the
/// content slot it seats the opened component's tree in, so the base is the
/// world's handle base (the component's `open-entry` returns it).
const HANDLE_BASE: u32 = 10_000;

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
            image: ImageState::default(),
            windows: Vec::new(),
            next_handle: HANDLE_BASE,
            viewport: (0, 0),
            embedded: false,
            page: page_default(),
        }
    }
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
/// terminal); the native host has no page.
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

    /// The host for a window this host opens: the same engine, linker, and
    /// clock, but an empty registry (a window runs a demo, not a window
    /// manager, so the tile rule never fires in it) and its own window list.
    fn window_host(&self) -> Host {
        Host {
            wake: Arc::new(Mutex::new(Wake::default())),
            fake_now: self.fake_now,
            fake_calls: 0,
            engine: self.engine.clone(),
            linker: self.linker.clone(),
            entries: Vec::new(),
            // The same component map (a window never opens entries itself,
            // but its host stays self-contained).
            components: self.components.clone(),
            // The same draw mode (a window's images, if a demo ever has
            // them, render like the app's); a fresh cache and no assets.
            image: ImageState {
                mode: self.image.mode.clone(),
                ..ImageState::default()
            },
            windows: Vec::new(),
            next_handle: HANDLE_BASE,
            // The same size: a window's clamps are against the same terminal.
            viewport: self.viewport,
            embedded: true,
            // The same page (a window runs in the same host).
            page: self.page,
        }
    }
}

impl AppImports for Host {
    fn now(&mut self) -> u64 {
        self.clock()
    }
    fn host_name(&mut self) -> String {
        "tui".to_string()
    }
    fn embedded(&mut self) -> bool {
        self.embedded
    }
    // The host's page, if any: the browser module runs in a page (a terminal);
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
    fn list_entries(&mut self) -> Vec<Entry> {
        self.entries
            .iter()
            .map(|e| Entry {
                name: e.name.clone(),
                data: e.data.clone(),
            })
            .collect()
    }
    // The app area in pixels, as the driver set it (the terminal's). `(0, 0)`
    // on a dump and until a driver sets it: the unknown size (see the WIT
    // note), which a component skips viewport-dependent math (a drag clamp)
    // on.
    fn viewport(&mut self) -> ViewportSize {
        let (w, h) = self.viewport;
        ViewportSize { w, h }
    }
    /// Open a window running the entry with `name`: the entry's component
    /// in a new store, seated in the app's content slot (the container whose
    /// id is the returned handle). The placement and size are the app's (the
    /// component draws the window); the geometry arguments are the
    /// component's request and are ignored here.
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
        self.windows.push(Window {
            handle,
            store,
            app,
            retained,
            tree,
            wake,
            pending: false,
            surface: Surface::default(),
        });
        Ok(handle)
    }
    /// Drop the window with `handle` (the component closed it): the host
    /// frees the entry's store. Idempotent — an unknown handle is a no-op.
    fn close_entry(&mut self, handle: u32) {
        self.windows.retain(|w| w.handle != handle);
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

// The `widget` interface is pulled into the world (via `use widget.{node}`),
// so the generated bindings require this empty marker impl.
impl waui::ui::widget::Host for Host {}

// --------------------------------------------------------------------------
// --------------------------------------------------------------------------
// Layout sizing: how much terminal space a tree needs.

/// A container the app makes double-clickable: one the component marked
/// `cursor: pointer` (the WIT's double-clickable marker, replacing the old
/// id-range hack). Callers apply the host restriction (a registry host,
/// outside a window): a standalone demo's pointer containers are not tiles.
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

/// A window's grip: a positioned container the component marked
/// `cursor: resize` (the resize affordance).
fn is_grip(node: &Tree) -> bool {
    matches!(
        node,
        Tree::Row(_, _, s, _) | Tree::Column(_, _, s, _) | Tree::Grid(_, _, s, _)
            if s.positioned && s.cursor == WCursor::Resize
    )
}

// --------------------------------------------------------------------------
// Images: the registry's icons, decoded per `src` and drawn per surface.

/// How an image node is drawn.
#[derive(Clone)]
pub enum ImageMode {
    /// The native live terminal: ratatui-image, the terminal's graphics
    /// protocol (sixel, kitty, iterm2) or its halfblocks fallback.
    #[cfg(not(target_arch = "wasm32"))]
    Protocol(ratatui_image::picker::Picker),
    /// The browser's live terminal: sixel, rendered by the page's xterm.js
    /// image addon (the encoder is icy_sixel, ratatui-image's own).
    #[cfg(target_arch = "wasm32")]
    Sixel,
    /// The `--dump` frame (both builds): a dump must not emit a terminal
    /// graphics protocol.
    Halfblocks,
}

impl Default for ImageMode {
    fn default() -> Self {
        ImageMode::Halfblocks
    }
}

/// One decoded image, ready to draw at a cell size: the encoded halfblocks
/// (the `--dump` frame, both builds), the built protocol (the native live
/// terminal), or the sixel sequence (the browser's live terminal).
enum ImageData {
    Halfblocks {
        data: Vec<halfblocks::HalfBlock>,
        size: Size,
    },
    #[cfg(not(target_arch = "wasm32"))]
    Protocol(ratatui_image::protocol::Protocol),
    #[cfg(target_arch = "wasm32")]
    Sixel { data: String, size: Size },
}

/// The host's image state: the draw mode, the asset bytes the page provided
/// (the browser; the native host resolves a `src` against the working
/// directory instead), and the decoded images, keyed by `src` and cell size.
/// The decoded result is a pure function of the `src` bytes and the size, so
/// caching it keeps the frame a pure function of the tree.
pub struct ImageState {
    pub mode: ImageMode,
    pub assets: BTreeMap<String, Vec<u8>>,
    rasters: BTreeMap<String, Option<DynamicImage>>,
    data: BTreeMap<(String, u16, u16), Option<ImageData>>,
}

impl Default for ImageState {
    fn default() -> Self {
        Self {
            mode: ImageMode::default(),
            assets: BTreeMap::new(),
            rasters: BTreeMap::new(),
            data: BTreeMap::new(),
        }
    }
}

impl ImageState {
    /// The image's bytes: the page's assets first (the browser), else the
    /// file at `src` (the native host; the registry's icon paths are
    /// relative to the working directory).
    fn bytes(&self, src: &str) -> Option<Vec<u8>> {
        if let Some(bytes) = self.assets.get(src) {
            return Some(bytes.clone());
        }
        // The browser has no filesystem, so only the page's assets.
        #[cfg(not(target_arch = "wasm32"))]
        {
            std::fs::read(src).ok()
        }
        #[cfg(target_arch = "wasm32")]
        {
            None
        }
    }

    /// The decoded image at its intrinsic size, cached per `src`: the
    /// registry's icons are SVG, which the `image` crate cannot decode, so
    /// resvg rasterizes them; the other formats go through `image`. A failed
    /// decode is cached, so a bad `src` costs one attempt.
    fn raster(&mut self, src: &str) -> Option<DynamicImage> {
        if let Some(img) = self.rasters.get(src) {
            return img.clone();
        }
        let img = self.bytes(src).and_then(|bytes| {
            if src.ends_with(".svg") {
                rasterize_svg(&bytes)
            } else {
                image::load_from_memory(&bytes).ok()
            }
        });
        self.rasters.insert(src.to_string(), img.clone());
        img
    }

    /// The image drawn at `size` cells, built once per (`src`, size).
    fn image(&mut self, src: &str, size: Size) -> Option<&ImageData> {
        let key = (src.to_string(), size.width, size.height);
        if !self.data.contains_key(&key) {
            let built = self.raster(src).and_then(|img| match &self.mode {
                ImageMode::Halfblocks => Some(ImageData::Halfblocks {
                    data: halfblocks::encode(&img, size),
                    size,
                }),
                #[cfg(not(target_arch = "wasm32"))]
                ImageMode::Protocol(picker) => picker
                    .new_protocol(
                        img,
                        size,
                        ratatui_image::Resize::Fit(Some(FilterType::Triangle)),
                    )
                    .ok()
                    .map(ImageData::Protocol),
                #[cfg(target_arch = "wasm32")]
                ImageMode::Sixel => {
                    sixel::encode(&img, size).map(|data| ImageData::Sixel { data, size })
                }
            });
            self.data.insert(key.clone(), built);
        }
        self.data.get(&key)?.as_ref()
    }
}

/// An SVG at its own size, as RGBA: usvg parses it and resvg rasterizes it.
/// The registry's icons are viewBoxes without a size, so their size is the
/// viewBox's.
fn rasterize_svg(bytes: &[u8]) -> Option<DynamicImage> {
    let options = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(bytes, &options).ok()?;
    let size = tree.size();
    let w = size.width() as u32;
    let h = size.height() as u32;
    if w == 0 || h == 0 {
        return None;
    }
    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(
        &tree,
        tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    let rgba = pixmap.data().to_vec();
    Some(image::RgbaImage::from_raw(w, h, rgba)?.into())
}

// The tui's geometry scale: the component's pixel geometry (a positioned
// container's `x`/`y`/`w`/`h`, an image's size) mapped onto the terminal's
// character cells — 8px wide, 16px tall, the cell's aspect. `0` leaves a
// dimension to the host's default. The input's width is in characters and
// stays 1:1 (a cell is a character).
const CELL_W: u32 = 8;
const CELL_H: u32 = 16;

/// An image's cell size: its pixel size scaled to the cell metric, or the
/// host's default when a dimension is 0.
fn image_width(width: u32) -> u16 {
    if width > 0 {
        (width / CELL_W).max(1) as u16
    } else {
        8
    }
}

/// An image's cell height: its pixel height scaled to the cell metric, or
/// the host's default when it is 0.
fn image_height(height: u32) -> u16 {
    if height > 0 {
        (height / CELL_H).max(1) as u16
    } else {
        3
    }
}

/// An image's slot in cells.
fn image_slot(width: u32, height: u32) -> Size {
    Size::new(image_width(width), image_height(height))
}

/// A container's box, if it has one: a positioned container (a window) or a
/// tile (the component's `cursor: pointer` marker, in-flow) is a bordered
/// box; the rest flow without a box. A pointer container in a window's
/// content (`in_window`) is window chrome (a close marker), not a grid tile,
/// so it takes no box: the tile chrome is a registry-host concern, and a
/// window's content is seated with the registry off.
fn is_box(style: &ContainerStyle, has_registry: bool, in_window: bool) -> bool {
    style.positioned || (has_registry && !in_window && is_tile(style))
}

pub fn width_of(node: &Tree, has_registry: bool, in_window: bool) -> u16 {
    match node {
        Tree::Text(content, _) => content.chars().count() as u16,
        // A link is its label: the href is the host's, not the layout's.
        Tree::Link(_, label, _, _) => label.chars().count() as u16,
        // A subtle button is frameless; a normal button adds its two border
        // columns.
        Tree::Button(_, label, _, subtle) => {
            let borders = if *subtle { 0 } else { 2 };
            label.chars().count() as u16 + borders
        }
        // Framed like a button: the field's width — the component's
        // character count, or the content's when it is `0` — plus its two
        // border columns. Content past the width clips, like a field.
        Tree::Input(_, content, width, _) => {
            let inner = if *width > 0 {
                *width as u16
            } else {
                content.chars().count() as u16
            };
            inner + 2
        }
        // A decoded image fills its slot; the placeholder, when the `src`
        // does not resolve, is framed within it.
        Tree::Image(_, _, width, _) => image_width(*width),
        // A picker is its selected option's label, framed like a button; an
        // out-of-range selection is an empty field.
        Tree::Picker(_, options, selected, _) => {
            options
                .get(*selected as usize)
                .map(|o| o.chars().count() as u16)
                .unwrap_or(0)
                + 2
        }
        // A dialog is a modal overlay (centered in the app area); it takes
        // no in-flow space.
        Tree::Dialog(..) => 0,
        // A bordered box (a tile or a window): a positioned box with an
        // explicit width uses it (scaled); the rest size to their widest
        // child plus the two border columns and the padding (the component's
        // pixel padding scaled to cells).
        Tree::Row(_, _, style, children)
        | Tree::Column(_, _, style, children)
        | Tree::Grid(_, _, style, children)
            if is_box(style, has_registry, in_window) =>
        {
            let in_window = in_window || style.positioned;
            if style.positioned && style.w > 0 {
                (style.w / CELL_W).max(1) as u16
            } else {
                let pad = (style.padding / CELL_W) as u16;
                children
                    .iter()
                    .map(|c| width_of(c, false, in_window))
                    .max()
                    .unwrap_or(0)
                    + 2
                    + 2 * pad
            }
        }
        // In-flow: a positioned child (a window) is out of flow, so it takes
        // no space in the row/column's extent. The extent includes the gaps
        // the render places between the children, or the row overflows its
        // parent and clips the last child. The padding is counted only when
        // the container has no explicit width: with one, the padding sits
        // inside it.
        Tree::Row(_, _, style, children) => {
            let in_window = in_window || style.positioned;
            let in_flow: Vec<_> = children.iter().filter(|c| !is_positioned(c)).collect();
            let content = in_flow
                .iter()
                .map(|c| width_of(*c, has_registry, in_window))
                .sum::<u16>()
                + ((style.gap / CELL_W) as u16)
                    .saturating_mul((in_flow.len().saturating_sub(1)) as u16);
            if style.w > 0 {
                content
            } else {
                let pad = (style.padding / CELL_W) as u16;
                content + 2 * pad
            }
        }
        Tree::Column(_, _, style, children) => {
            let in_window = in_window || style.positioned;
            let content = children
                .iter()
                .filter(|c| !is_positioned(c))
                .map(|c| width_of(c, has_registry, in_window))
                .max()
                .unwrap_or(0);
            if style.w > 0 {
                content
            } else {
                let pad = (style.padding / CELL_W) as u16;
                content + 2 * pad
            }
        }
        // In-flow grid: a positioned child (a window) is out of flow. The
        // width is the widest row (its cells' widths and the gaps between
        // them), or the grid overflows its parent and clips. The padding is
        // counted only when the grid has no explicit width.
        Tree::Grid(_, _, style, children) => {
            let in_window = in_window || style.positioned;
            let gap = (style.gap / CELL_W) as u16;
            let content = grid_rows(children, style)
                .iter()
                .map(|row| {
                    let w = row
                        .iter()
                        .map(|&i| width_of(&children[i], has_registry, in_window))
                        .sum::<u16>();
                    w.saturating_add(gap.saturating_mul((row.len().saturating_sub(1)) as u16))
                })
                .max()
                .unwrap_or(0);
            if style.w > 0 {
                content
            } else {
                let pad = (style.padding / CELL_W) as u16;
                content + 2 * pad
            }
        }
    }
}

pub fn height_of(node: &Tree, has_registry: bool, in_window: bool) -> u16 {
    match node {
        Tree::Text(..) => 1,
        Tree::Link(..) => 1,
        Tree::Button(.., subtle) => {
            if *subtle {
                1
            } else {
                3
            }
        } // frameless vs. framed
        Tree::Input(..) => 3, // border top, content, border bottom
        // A decoded image fills its slot; the placeholder, when the `src`
        // does not resolve, is framed within it.
        Tree::Image(_, _, _, height) => image_height(*height),
        Tree::Picker(..) => 3, // border top, label, border bottom
        // A dialog is a modal overlay; it takes no in-flow space.
        Tree::Dialog(..) => 0,
        // A bordered box (a tile or a window): a positioned box with an
        // explicit height uses it (scaled); the rest size to their tallest
        // child plus the two border rows and the padding (the component's
        // pixel padding scaled to cells).
        Tree::Row(_, _, style, children)
        | Tree::Column(_, _, style, children)
        | Tree::Grid(_, _, style, children)
            if is_box(style, has_registry, in_window) =>
        {
            let in_window = in_window || style.positioned;
            if style.positioned && style.h > 0 {
                (style.h / CELL_H).max(1) as u16
            } else {
                let pad = (style.padding / CELL_H) as u16;
                children
                    .iter()
                    .map(|c| height_of(c, false, in_window))
                    .max()
                    .unwrap_or(0)
                    + 2
                    + 2 * pad
            }
        }
        // In-flow: a positioned child (a window) is out of flow, so it takes
        // no space in the row/column's extent. The padding is counted only
        // when the container has no explicit height: with one, the padding
        // sits inside it.
        Tree::Row(_, _, style, children) => {
            let in_window = in_window || style.positioned;
            let content = children
                .iter()
                .filter(|c| !is_positioned(c))
                .map(|c| height_of(c, has_registry, in_window))
                .max()
                .unwrap_or(0);
            if style.h > 0 {
                content
            } else {
                let pad = (style.padding / CELL_H) as u16;
                content + 2 * pad
            }
        }
        // The column's extent includes the gaps the render places between the
        // children, or the column overflows its parent. The padding is
        // counted only when the column has no explicit height.
        Tree::Column(_, _, style, children) => {
            let in_window = in_window || style.positioned;
            let in_flow: Vec<_> = children.iter().filter(|c| !is_positioned(c)).collect();
            let content = in_flow
                .iter()
                .map(|c| height_of(*c, has_registry, in_window))
                .sum::<u16>()
                + ((style.gap / CELL_H) as u16)
                    .saturating_mul((in_flow.len().saturating_sub(1)) as u16);
            if style.h > 0 {
                content
            } else {
                let pad = (style.padding / CELL_H) as u16;
                content + 2 * pad
            }
        }
        // In-flow grid: a positioned child (a window) is out of flow. The
        // height is the rows' heights and the gaps between them, or the grid
        // overflows its parent. The padding is counted only when the grid has
        // no explicit height.
        Tree::Grid(_, _, style, children) => {
            let in_window = in_window || style.positioned;
            let gap = (style.gap / CELL_H) as u16;
            let rows = grid_rows(children, style);
            let content = rows
                .iter()
                .map(|row| {
                    row.iter()
                        .map(|&i| height_of(&children[i], has_registry, in_window))
                        .max()
                        .unwrap_or(0)
                })
                .sum::<u16>()
                + gap.saturating_mul((rows.len().saturating_sub(1)) as u16);
            if style.h > 0 {
                content
            } else {
                let pad = (style.padding / CELL_H) as u16;
                content + 2 * pad
            }
        }
    }
}

// --------------------------------------------------------------------------
// Styling: the component's semantic tokens, mapped onto terminal primitives.

/// A semantic color as a terminal color.
fn tint(c: WColor) -> Color {
    match c {
        WColor::Neutral => Color::White,
        WColor::Accent => Color::Cyan,
        WColor::Positive => Color::Green,
        WColor::Negative => Color::Red,
        WColor::Warning => Color::Yellow,
        WColor::Dim => Color::DarkGray,
    }
}

/// A node's style as a ratatui style: the semantic color, with the
/// semantic size faked as weight (a monospace terminal has no glyph scale).
fn node_style(s: &WStyle) -> Style {
    Style::default()
        .fg(tint(s.color))
        .add_modifier(match s.size {
            WSize::Small => Modifier::DIM,
            WSize::Medium => Modifier::empty(),
            WSize::Large => Modifier::BOLD,
        })
}

/// A child's cross-axis offset within the container's cross extent: the
/// token's start/center/end. The extent is the container's content size
/// along that axis (the widest/tallest child), so `center` reproduces the
/// old full-width-rect behavior and `start`/`end` shift the child.
fn cross_offset(align: WAlign, extent: u16, child: u16) -> u16 {
    match align {
        WAlign::Start => 0,
        WAlign::Center => extent.saturating_sub(child) / 2,
        WAlign::End => extent.saturating_sub(child),
    }
}

/// The stack's main-axis offset within the container's main extent: the
/// token's start/center/end. `occupied` is the main space the whole stack
/// takes (the children and their gaps), so `start` reproduces the old flush
/// layout and `center`/`end` place a stack that does not fill the axis.
fn main_offset(align: WAlign, extent: u16, occupied: u16) -> u16 {
    match align {
        WAlign::Start => 0,
        WAlign::Center => extent.saturating_sub(occupied) / 2,
        WAlign::End => extent.saturating_sub(occupied),
    }
}

/// A node's stretch token (containers only; a leaf never stretches).
fn stretch_of(node: &Tree) -> WStretch {
    match node {
        Tree::Row(_, _, style, _) | Tree::Column(_, _, style, _) | Tree::Grid(_, _, style, _) => {
            style.stretch
        }
        _ => WStretch::None,
    }
}

/// A node's positioned flag (containers only; a leaf is never positioned).
fn is_positioned(node: &Tree) -> bool {
    matches!(
        node,
        Tree::Row(_, _, s, _) | Tree::Column(_, _, s, _) | Tree::Grid(_, _, s, _)
            if s.positioned
    )
}

/// A positioned container's origin in cells (its pixel position scaled).
fn pos_x(node: &Tree) -> u16 {
    match node {
        Tree::Row(_, _, s, _) | Tree::Column(_, _, s, _) | Tree::Grid(_, _, s, _) => {
            (s.x / CELL_W) as u16
        }
        _ => 0,
    }
}

/// A positioned container's y in cells (its pixel position scaled).
fn pos_y(node: &Tree) -> u16 {
    match node {
        Tree::Row(_, _, s, _) | Tree::Column(_, _, s, _) | Tree::Grid(_, _, s, _) => {
            (s.y / CELL_H) as u16
        }
        _ => 0,
    }
}

/// A node's stacking order (a positioned container's `z`; `0` for the rest).
fn z_of(node: &Tree) -> u32 {
    match node {
        Tree::Row(_, _, s, _) | Tree::Column(_, _, s, _) | Tree::Grid(_, _, s, _) => s.z,
        _ => 0,
    }
}

/// A container's explicit size in cells (its pixel `w`/`h` scaled); `(0, 0)`
/// for a dimension left to content, and for a leaf (which has no size).
fn explicit_wh(node: &Tree) -> (u16, u16) {
    match node {
        Tree::Row(_, _, s, _) | Tree::Column(_, _, s, _) | Tree::Grid(_, _, s, _) => {
            let w = if s.w > 0 {
                (s.w / CELL_W).max(1) as u16
            } else {
                0
            };
            let h = if s.h > 0 {
                (s.h / CELL_H).max(1) as u16
            } else {
                0
            };
            (w, h)
        }
        _ => (0, 0),
    }
}

/// A child's explicit `(main, cross)` size in cells, per the container's
/// direction; `0` leaves a dimension open. The main axis is the `direction`
/// axis: width for a row, height for a column.
fn explicit_main_cross(node: &Tree, row: bool) -> (u16, u16) {
    let (w, h) = explicit_wh(node);
    if row {
        (w, h)
    } else {
        (h, w)
    }
}

/// Whether a child stretches the main axis.
fn stretches_main(node: &Tree) -> bool {
    matches!(stretch_of(node), WStretch::Main | WStretch::Both)
}

/// Whether a child stretches the cross axis.
fn stretches_cross(node: &Tree) -> bool {
    matches!(stretch_of(node), WStretch::Cross | WStretch::Both)
}

/// Whether a child's main axis is the container's cross axis: the child's
/// `direction` is orthogonal to the container's. A leaf never stretches.
fn orthogonal(node: &Tree, row: bool) -> bool {
    match node {
        Tree::Row(..) => !row,
        Tree::Column(..) => row,
        // A grid's main axis is horizontal, so it is orthogonal to a column,
        // as a row is.
        Tree::Grid(..) => !row,
        _ => false,
    }
}

/// Whether a child fills the container's main axis. The WIT's axes are the
/// child's own (`main` is its `direction` axis): a same-direction child's
/// `main` stretch, or an orthogonal child's `cross` stretch, is the
/// container's main.
fn fills_main(node: &Tree, row: bool) -> bool {
    if orthogonal(node, row) {
        stretches_cross(node)
    } else {
        stretches_main(node)
    }
}

/// Whether a child fills the container's cross axis (the other case).
fn fills_cross(node: &Tree, row: bool) -> bool {
    if orthogonal(node, row) {
        stretches_main(node)
    } else {
        stretches_cross(node)
    }
}

/// A child's content size along the main / cross axes, per the container's
/// direction.
fn content_main_cross(node: &Tree, row: bool, has_registry: bool, in_window: bool) -> (u16, u16) {
    let (w, h) = (
        width_of(node, has_registry, in_window),
        height_of(node, has_registry, in_window),
    );
    if row {
        (w, h)
    } else {
        (h, w)
    }
}

/// A grid's rows: its in-flow children's indices, `columns` per row (`0` =
/// the host's default of one). A positioned child (a window) is out of flow,
/// so it takes no cell.
fn grid_rows(children: &[Tree], style: &ContainerStyle) -> Vec<Vec<usize>> {
    let in_flow: Vec<usize> = (0..children.len())
        .filter(|&i| !is_positioned(&children[i]))
        .collect();
    let columns = style.columns.max(1) as usize;
    in_flow.chunks(columns).map(|c| c.to_vec()).collect()
}

/// Each child's rect, in draw order: the in-flow children first (stacked in
/// order along the main axis with the container's `gap`, placed per `align`
/// on both axes), then the positioned children (at their `x`/`y`, scaled
/// to cells) sorted by `z` — the later drawn wins, so a higher `z` sits on
/// top. The container's `padding` insets the whole layout.
///
/// A child's size: its explicit size when set (an explicit size wins over a
/// stretch, as in the web host's flexbox), else the space it fills along a
/// filled axis, else its content size. Children that fill the main axis
/// share its leftover space equally (the menubar's spacer). `0` gap and
/// padding reproduce the old flush layout.
fn child_rects(
    area: Rect,
    align: WAlign,
    row: bool,
    style: &ContainerStyle,
    children: &[Tree],
    has_registry: bool,
    in_window: bool,
) -> Vec<(usize, Rect)> {
    // The children's window context: a positioned container (a window) puts
    // its children in a window, whatever the container's own context.
    let in_window = in_window || style.positioned;
    // The content area, inset by the container's padding (the component's
    // pixel padding scaled to cells along each axis).
    let pad_x = (style.padding / CELL_W) as u16;
    let pad_y = (style.padding / CELL_H) as u16;
    let inner = Rect::new(
        area.x + pad_x,
        area.y + pad_y,
        area.width.saturating_sub(pad_x * 2),
        area.height.saturating_sub(pad_y * 2),
    );
    let main_size = if row { inner.width } else { inner.height };
    let cross_size = if row { inner.height } else { inner.width };
    // The gap between children, in cells (the component's pixel gap scaled
    // along the main axis).
    let gap = if row {
        (style.gap / CELL_W) as u16
    } else {
        (style.gap / CELL_H) as u16
    };

    let in_flow: Vec<usize> = (0..children.len())
        .filter(|&i| !is_positioned(&children[i]))
        .collect();

    // Pass 1: the main-axis space the non-filling children and the gaps
    // take, so the main-filling children can share what is left.
    let fixed_main: u16 = in_flow
        .iter()
        .map(|&i| {
            let child = &children[i];
            let (ex_main, _) = explicit_main_cross(child, row);
            if ex_main > 0 {
                ex_main
            } else if fills_main(child, row) {
                0
            } else {
                content_main_cross(child, row, has_registry, in_window).0
            }
        })
        .sum::<u16>()
        + gap.saturating_mul((in_flow.len().saturating_sub(1)) as u16);
    let remaining = main_size.saturating_sub(fixed_main);
    let n_stretch = in_flow
        .iter()
        .filter(|&&i| {
            let (ex_main, _) = explicit_main_cross(&children[i], row);
            ex_main == 0 && fills_main(&children[i], row)
        })
        .count() as u16;
    let stretch_share = if n_stretch > 0 {
        remaining / n_stretch
    } else {
        0
    };
    // The main space the whole stack takes: the fixed children and the gaps,
    // plus the stretch shares. The `align` token places the stack within the
    // container's main extent on that axis.
    let total_main = fixed_main + stretch_share * n_stretch;

    // Pass 2: place the in-flow children in order, the stack offset per
    // `align` on the main axis.
    let mut out = Vec::with_capacity(children.len());
    let mut main = main_offset(align, main_size, total_main);
    let mut placed_any = false;
    for &i in &in_flow {
        let child = &children[i];
        if placed_any && gap > 0 {
            main += gap;
        }
        placed_any = true;
        let (ex_main, ex_cross) = explicit_main_cross(child, row);
        let (c_main, c_cross) = content_main_cross(child, row, has_registry, in_window);
        let main_sz = if ex_main > 0 {
            ex_main
        } else if fills_main(child, row) {
            stretch_share
        } else {
            c_main
        };
        let cross_sz = if ex_cross > 0 {
            ex_cross
        } else if fills_cross(child, row) {
            cross_size
        } else {
            c_cross
        };
        let (w, h) = if row {
            (main_sz, cross_sz)
        } else {
            (cross_sz, main_sz)
        };
        let (x, y) = if row {
            (inner.x + main, inner.y + cross_offset(align, cross_size, h))
        } else {
            (inner.x + cross_offset(align, cross_size, w), inner.y + main)
        };
        main += main_sz;
        out.push((i, Rect::new(x, y, w, h)));
    }

    // The positioned children, sorted by `z` (stable, so equal `z` keeps the
    // component's order); the later drawn wins.
    let mut positioned: Vec<usize> = (0..children.len())
        .filter(|&i| is_positioned(&children[i]))
        .collect();
    positioned.sort_by_key(|&i| z_of(&children[i]));
    for i in positioned {
        let child = &children[i];
        let (w, h) = (
            width_of(child, has_registry, in_window),
            height_of(child, has_registry, in_window),
        );
        let x = inner.x + pos_x(child).min(inner.width.saturating_sub(w.max(1)));
        let y = inner.y + pos_y(child).min(inner.height.saturating_sub(h.max(1)));
        out.push((i, Rect::new(x, y, w, h)));
    }
    out
}

/// Each child's rect for a grid, in draw order: the in-flow children
/// chunked into rows of `columns` (the container's `columns` token, `0` =
/// the host's default of one), the rows stacked as a column with the
/// container's `gap` between them, each row's cells laid out as a row with
/// the container's `gap` between them, the whole placed per `align` on both
/// axes, then the positioned children (at their `x`/`y`, scaled to cells)
/// sorted by `z` — the later drawn wins, so a higher `z` sits on top. The
/// container's `padding` insets the whole layout.
///
/// A cell's size: its explicit size when set, else its content size — a
/// grid cell takes no share of a row's leftover space (the columns are the
/// layout, not a stretch).
fn grid_rects(
    area: Rect,
    align: WAlign,
    style: &ContainerStyle,
    children: &[Tree],
    has_registry: bool,
    in_window: bool,
) -> Vec<(usize, Rect)> {
    // The children's window context: a positioned container (a window) puts
    // its children in a window, whatever the container's own context.
    let in_window = in_window || style.positioned;
    // The content area, inset by the container's padding (the component's
    // pixel padding scaled to cells along each axis).
    let pad_x = (style.padding / CELL_W) as u16;
    let pad_y = (style.padding / CELL_H) as u16;
    let inner = Rect::new(
        area.x + pad_x,
        area.y + pad_y,
        area.width.saturating_sub(pad_x * 2),
        area.height.saturating_sub(pad_y * 2),
    );
    let gap_x = (style.gap / CELL_W) as u16;
    let gap_y = (style.gap / CELL_H) as u16;

    let rows = grid_rows(children, style);
    // A cell's size: its explicit size when set, else its content size.
    let cell_size = |i: usize| -> (u16, u16) {
        let (ex_w, ex_h) = explicit_wh(&children[i]);
        let (w, h) = content_main_cross(&children[i], true, has_registry, in_window);
        (
            if ex_w > 0 { ex_w } else { w },
            if ex_h > 0 { ex_h } else { h },
        )
    };
    let sizes: Vec<Vec<(u16, u16)>> = rows
        .iter()
        .map(|row| row.iter().map(|&i| cell_size(i)).collect())
        .collect();
    // A row's extent: its cells and the gaps between them; the grid's: its
    // widest row, its rows and the gaps between them.
    let row_widths: Vec<u16> = sizes
        .iter()
        .map(|row| {
            let w = row.iter().map(|&(cw, _)| cw).sum::<u16>();
            w.saturating_add(gap_x.saturating_mul((row.len().saturating_sub(1)) as u16))
        })
        .collect();
    let row_heights: Vec<u16> = sizes
        .iter()
        .map(|row| row.iter().map(|&(_, ch)| ch).max().unwrap_or(0))
        .collect();
    let total_w = row_widths.iter().copied().max().unwrap_or(0);
    let total_h = row_heights.iter().sum::<u16>()
        + gap_y.saturating_mul((row_heights.len().saturating_sub(1)) as u16);

    // The block's place in the content area, per `align` on both axes (the
    // token's start/center/end, as in `child_rects`).
    let block_x = inner.x + main_offset(align, inner.width, total_w);
    let block_y = inner.y + cross_offset(align, inner.height, total_h);

    let mut out = Vec::with_capacity(children.len());
    let mut y = block_y;
    for (r, row) in rows.iter().enumerate() {
        let row_h = row_heights[r];
        let mut x = block_x;
        for (c, &i) in row.iter().enumerate() {
            if c > 0 {
                x = x.saturating_add(gap_x);
            }
            let (w, h) = sizes[r][c];
            out.push((i, Rect::new(x, y + cross_offset(align, row_h, h), w, h)));
            x = x.saturating_add(w);
        }
        y = y.saturating_add(row_h);
        if r + 1 < rows.len() {
            y = y.saturating_add(gap_y);
        }
    }

    // The positioned children, sorted by `z` (stable, so equal `z` keeps the
    // component's order); the later drawn wins.
    let mut positioned: Vec<usize> = (0..children.len())
        .filter(|&i| is_positioned(&children[i]))
        .collect();
    positioned.sort_by_key(|&i| z_of(&children[i]));
    for i in positioned {
        let child = &children[i];
        let (w, h) = (
            width_of(child, has_registry, in_window),
            height_of(child, has_registry, in_window),
        );
        let x = inner.x + pos_x(child).min(inner.width.saturating_sub(w.max(1)));
        let y = inner.y + pos_y(child).min(inner.height.saturating_sub(h.max(1)));
        out.push((i, Rect::new(x, y, w, h)));
    }
    out
}

/// Whether a node draws anything on an absolute buffer row: a leaf (and a
/// box, whose border and clear span its whole rect) covers its rect; a plain
/// container covers only what its children cover. A content slot (a seated
/// window) covers its rect.
fn covers_row(
    node: &Tree,
    rect: Rect,
    row: u16,
    has_registry: bool,
    in_window: bool,
    windows: &[Window],
) -> bool {
    if rect.y > row || rect.y + rect.height <= row {
        return false;
    }
    match node {
        Tree::Text(..)
        | Tree::Link(..)
        | Tree::Button(..)
        | Tree::Input(..)
        | Tree::Image(..)
        | Tree::Picker(..) => true,
        // A dialog draws its panel as a modal overlay, not in flow.
        Tree::Dialog(..) => false,
        Tree::Row(id, align, style, children)
        | Tree::Column(id, align, style, children)
        | Tree::Grid(id, align, style, children) => {
            if is_box(style, has_registry, in_window) {
                return true;
            }
            // A content slot seats a window's tree, which fills the slot.
            if let Some(i) = *id {
                if windows.iter().any(|w| w.handle == i) {
                    return true;
                }
            }
            let placed = if matches!(node, Tree::Grid(..)) {
                grid_rects(rect, *align, style, children, has_registry, in_window)
            } else {
                let row_dir = matches!(node, Tree::Row(..));
                child_rects(
                    rect,
                    *align,
                    row_dir,
                    style,
                    children,
                    has_registry,
                    in_window,
                )
            };
            placed
                .iter()
                .any(|(i, r)| covers_row(&children[*i], *r, row, has_registry, in_window, windows))
        }
    }
}

// --------------------------------------------------------------------------
// Rendering: the tree as ratatui widgets.

/// The `bar` and `accent` background tokens in a terminal: no pixels for a
/// fill, so a non-box container with either draws a bottom line on its last
/// row, when that row is free of child content (a container whose last row is
/// occupied gets none). `bar` takes the line color; `accent` takes the accent.
fn bar_bottom_line(
    frame: &mut Frame,
    style: &ContainerStyle,
    node: &Tree,
    area: Rect,
    has_registry: bool,
    in_window: bool,
    windows: &[Window],
) {
    let color = match style.background {
        WBackground::Bar => Color::DarkGray,
        WBackground::Accent => tint(WColor::Accent),
        WBackground::None | WBackground::Panel => return,
    };
    if area.height == 0 {
        return;
    }
    let row = area.y + area.height - 1;
    if covers_row(node, area, row, has_registry, in_window, windows) {
        return;
    }
    let line = Line::from("\u{2500}".repeat(area.width as usize)).style(Style::default().fg(color));
    frame.buffer_mut().set_line(area.x, row, &line, area.width);
}

/// The focused picker's rendered rect and options, captured during the
/// render so the host can draw its options (a dropdown) below it, after the
/// tree, on top. `None` when no picker is focused.
pub struct PickerCapture {
    pub id: Option<u32>,
    pub area: Rect,
    pub options: Vec<String>,
    pub selected: u32,
}

/// Map a node to a widget and render it into `area`. `has_registry` enables
/// the tile chrome (a bordered box) on the app's tiles. `in_window` marks a
/// node in a window's content: its pointer containers are window chrome (a
/// close marker), not grid tiles, so they take no box. A content slot (a
/// container whose id is a window's handle) seats the opened component's
/// tree there, centered in the slot's area.
fn render(
    frame: &mut Frame,
    node: &Tree,
    area: Rect,
    focus: Option<u32>,
    has_registry: bool,
    in_window: bool,
    windows: &[Window],
    images: &mut ImageState,
    pickers: &mut Option<PickerCapture>,
) {
    // A content slot: seat the opened component's tree here (centered). The
    // slot is empty in the app's tree; the window's tree fills it, in a
    // window (its pointer containers are chrome, not tiles).
    if let Some(i) = match node {
        Tree::Row(id, ..) | Tree::Column(id, ..) | Tree::Grid(id, ..) => *id,
        _ => None,
    } {
        if let Some(win) = windows.iter().find(|w| w.handle == i) {
            let (cw, ch) = (
                width_of(&win.tree, false, true),
                height_of(&win.tree, false, true),
            );
            let cw = cw.min(area.width);
            let ch = ch.min(area.height);
            if cw > 0 && ch > 0 {
                let x = area.x + (area.width - cw) / 2;
                let y = area.y + (area.height - ch) / 2;
                render(
                    frame,
                    &win.tree,
                    Rect::new(x, y, cw, ch),
                    focus,
                    false,
                    true,
                    windows,
                    images,
                    pickers,
                );
            }
            return;
        }
    }
    match node {
        Tree::Text(content, style) => {
            frame.render_widget(
                Paragraph::new(content.clone())
                    .style(node_style(style))
                    .alignment(Alignment::Center),
                area,
            );
        }
        Tree::Button(id, label, style, subtle) => {
            // A display-only button (no id) can never be focused.
            let focused = *id == focus;
            // The component's semantic color is the button's base; the
            // host's focus ring (its own concern) overrides with its accent.
            let style = if focused {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                node_style(style)
            };
            // A subtle button is frameless (a link-like label); a normal
            // button takes its border box.
            let mut para = Paragraph::new(label.clone())
                .style(style)
                .alignment(Alignment::Center);
            if !*subtle {
                para = para.block(Block::default().borders(Borders::ALL).border_style(style));
            }
            frame.render_widget(para, area);
        }
        Tree::Input(id, content, _, style) => {
            // A display-only field (no id) can never be focused. The
            // content is the component's copy of the buffer, so it is
            // left-aligned, like a text field.
            let focused = *id == focus;
            let style = if focused {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                node_style(style)
            };
            let block = Block::default().borders(Borders::ALL).border_style(style);
            frame.render_widget(
                Paragraph::new(content.clone()).style(style).block(block),
                area,
            );
        }
        // The registry's icons: the decoded image in its slot, or the
        // placeholder when the `src` does not resolve (a display-only dim
        // marker).
        Tree::Image(_, src, width, height) => {
            let size = image_slot(*width, *height);
            match images.image(src, size) {
                Some(ImageData::Halfblocks { data, size }) => {
                    halfblocks::render(data, *size, area, frame.buffer_mut());
                }
                #[cfg(not(target_arch = "wasm32"))]
                Some(ImageData::Protocol(protocol)) => {
                    // A protocol image that no longer fits (a shrunken
                    // terminal) leaves the placeholder in its place.
                    if let Some(ph) = protocol.needs_placeholder(area) {
                        render_image_placeholder(frame, ph);
                    } else {
                        frame.render_widget(
                            ratatui_image::Image::new(protocol).allow_clipping(true),
                            area,
                        );
                    }
                }
                #[cfg(target_arch = "wasm32")]
                Some(ImageData::Sixel { data, size }) => {
                    // A sixel that no longer fits (a shrunken terminal)
                    // leaves the placeholder in its place, like the
                    // native sixel path.
                    if size.width > area.width || size.height > area.height {
                        let mut ph = area;
                        ph.width = ph.width.min(size.width);
                        ph.height = ph.height.min(size.height);
                        render_image_placeholder(frame, ph);
                    } else {
                        sixel::render(data, *size, area, frame.buffer_mut());
                    }
                }
                None => render_image_placeholder(frame, area),
            }
        }
        // A link: its label, underlined (the host's marker for a URL). The
        // host owns the opening; the ring highlights it as it does a
        // button.
        Tree::Link(id, label, _, style) => {
            // A display-only link (no id) can never be focused.
            let focused = *id == focus;
            let style = if focused {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                node_style(style).add_modifier(Modifier::UNDERLINED)
            };
            frame.render_widget(
                Paragraph::new(label.clone())
                    .style(style)
                    .alignment(Alignment::Center),
                area,
            );
        }
        // A picker: its selected option's label, framed like a button (an
        // out-of-range selection is an empty field). The focus ring
        // highlights it as it does a button.
        Tree::Picker(id, options, selected, style) => {
            let focused = *id == focus;
            // A focused picker shows its options: capture its rect and
            // options so the dropdown can be drawn below it, after the tree.
            if focused {
                *pickers = Some(PickerCapture {
                    id: *id,
                    area,
                    options: options.to_vec(),
                    selected: *selected,
                });
            }
            let style = if focused {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                node_style(style)
            };
            let label = options.get(*selected as usize).cloned().unwrap_or_default();
            let block = Block::default().borders(Borders::ALL).border_style(style);
            frame.render_widget(
                Paragraph::new(label)
                    .style(style)
                    .alignment(Alignment::Center)
                    .block(block),
                area,
            );
        }
        // A dialog: zero footprint in flow; its panel is the modal overlay
        // the frame draws after the tree.
        Tree::Dialog(..) => {}
        // A box (a tile or a window): a bordered box around its children,
        // the focus ring on the border when a focused tile.
        Tree::Row(id, align, style, children) if is_box(style, has_registry, in_window) => {
            render_box(
                frame,
                id,
                *align,
                style,
                true,
                false,
                children,
                area,
                focus,
                has_registry,
                in_window,
                windows,
                images,
                pickers,
            );
        }
        Tree::Column(id, align, style, children) if is_box(style, has_registry, in_window) => {
            render_box(
                frame,
                id,
                *align,
                style,
                false,
                false,
                children,
                area,
                focus,
                has_registry,
                in_window,
                windows,
                images,
                pickers,
            );
        }
        Tree::Grid(id, align, style, children) if is_box(style, has_registry, in_window) => {
            render_box(
                frame,
                id,
                *align,
                style,
                true,
                true,
                children,
                area,
                focus,
                has_registry,
                in_window,
                windows,
                images,
                pickers,
            );
        }
        Tree::Row(id, align, style, children) => {
            bar_bottom_line(frame, style, node, area, has_registry, in_window, windows);
            // A focused chrome container (a title bar, a close marker) is not a
            // box, so it has no border to ring: draw a frame. The frame is drawn
            // before the children so the content (the label, the close glyph)
            // renders on top and stays readable: a full border on a 2-cell-tall
            // bar would otherwise overwrite its only content row.
            if id.is_some() && *id == focus && is_actionable(style) {
                render_chrome_ring(frame, area);
            }
            let placed = child_rects(area, *align, true, style, children, has_registry, in_window);
            for (i, child_area) in placed {
                render(
                    frame,
                    &children[i],
                    child_area,
                    focus,
                    has_registry,
                    in_window,
                    windows,
                    images,
                    pickers,
                );
            }
        }
        Tree::Column(id, align, style, children) => {
            bar_bottom_line(frame, style, node, area, has_registry, in_window, windows);
            // A focused chrome container (a title bar, a close marker) is not a
            // box, so it has no border to ring: draw a frame. The frame is drawn
            // before the children so the content renders on top and stays
            // readable: a full border on a 2-cell-tall bar would otherwise
            // overwrite its only content row.
            if id.is_some() && *id == focus && is_actionable(style) {
                render_chrome_ring(frame, area);
            }
            let placed = child_rects(
                area,
                *align,
                false,
                style,
                children,
                has_registry,
                in_window,
            );
            for (i, child_area) in placed {
                render(
                    frame,
                    &children[i],
                    child_area,
                    focus,
                    has_registry,
                    in_window,
                    windows,
                    images,
                    pickers,
                );
            }
        }
        Tree::Grid(id, align, style, children) => {
            bar_bottom_line(frame, style, node, area, has_registry, in_window, windows);
            if id.is_some() && *id == focus && is_actionable(style) {
                render_chrome_ring(frame, area);
            }
            let placed = grid_rects(area, *align, style, children, has_registry, in_window);
            for (i, child_area) in placed {
                render(
                    frame,
                    &children[i],
                    child_area,
                    focus,
                    has_registry,
                    in_window,
                    windows,
                    images,
                    pickers,
                );
            }
        }
    }
}

/// A bordered box (a tile or a window): its border (a focus ring in the
/// accent when a focused tile, dim otherwise), its children laid out inside.
/// A terminal has no pixels for the component's background token, so the
/// interior is the terminal default; it is cleared before the children, so a
/// window covers the grid (or a lower window) behind it.
fn render_box(
    frame: &mut Frame,
    id: &Option<u32>,
    align: WAlign,
    style: &ContainerStyle,
    row: bool,
    grid: bool,
    children: &[Tree],
    area: Rect,
    focus: Option<u32>,
    has_registry: bool,
    in_window: bool,
    windows: &[Window],
    images: &mut ImageState,
    pickers: &mut Option<PickerCapture>,
) {
    // A window is never the focus target (its content is), so its border is
    // dim; a focused tile takes the ring.
    let focused = *id == focus;
    let border_style = if focused {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::DarkGray)
    };
    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style);
    frame.render_widget(Paragraph::new("").block(block), area);
    // The children inside the border, laid out per the container.
    let inner = area.inner(Margin {
        horizontal: 1,
        vertical: 1,
    });
    // A terminal cell keeps whatever was last drawn in it, so a positioned
    // box (a window) must clear its interior to cover what is behind it.
    frame.render_widget(Clear, inner);
    // The children's window context: a positioned box (a window) puts its
    // children in a window, whatever the box's own context.
    let in_window = in_window || style.positioned;
    // `grid` marks a grid box: it lays its children in a column of rows
    // (`style.columns` per row, one at `0`), the rest on one axis.
    let placed = if grid {
        grid_rects(inner, align, style, children, has_registry, in_window)
    } else {
        child_rects(inner, align, row, style, children, has_registry, in_window)
    };
    for (i, child_area) in placed {
        render(
            frame,
            &children[i],
            child_area,
            focus,
            has_registry,
            in_window,
            windows,
            images,
            pickers,
        );
    }
}

/// A focus ring for a focused container that is not a box (the window's
/// chrome — a title bar, a close marker): a bordered accent frame around its
/// rect, drawn before its children so the content (the label, the close glyph)
/// renders on top and stays readable — a full border on a 2-cell-tall bar
/// would otherwise overwrite its only content row. A box (a tile or a window)
/// rings its own border instead (see [`render_box`]).
fn render_chrome_ring(frame: &mut Frame, area: Rect) {
    if area.width < 2 || area.height < 2 {
        return;
    }
    let block = Block::default().borders(Borders::ALL).border_style(
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    );
    frame.render_widget(block, area);
}

/// The marker for an image whose `src` does not resolve: a dim framed box,
/// the node's size. An image is display-only, so the marker is dim.
fn render_image_placeholder(frame: &mut Frame, area: Rect) {
    let style = Style::default().fg(Color::DarkGray);
    let block = Block::default().borders(Borders::ALL).border_style(style);
    frame.render_widget(
        Paragraph::new("image")
            .style(style)
            .alignment(Alignment::Center)
            .block(block),
        area,
    );
}

// --------------------------------------------------------------------------
// Pointer geometry: the app fills the whole terminal (the shared title line
// is the app's, so the host draws nothing of its own above it).

/// The app area in pixels (the world's `viewport`): the terminal's, at the
/// cell's pixel size. A component clamps a drag or resize against it.
pub fn viewport_size(area: Rect) -> (u32, u32) {
    (area.width as u32 * CELL_W, area.height as u32 * CELL_H)
}

/// A terminal cell's pointer position in pixels, or `None` for a cell past
/// the terminal's edge.
pub fn pointer_pixels(col: u16, row: u16, terminal: Rect) -> Option<(u32, u32)> {
    if row >= terminal.height || col >= terminal.width {
        return None;
    }
    Some((col as u32 * CELL_W, row as u32 * CELL_H))
}

/// The root's area within `area`: it fills the space along a stretched axis
/// (a `stretch: both` root fills the terminal) and is centered along the
/// rest; a non-stretched root is centered at its content size.
fn root_area(root: &Tree, area: Rect, has_registry: bool) -> Rect {
    let (w, h) = match root {
        Tree::Row(_, _, style, _) | Tree::Grid(_, _, style, _) => {
            // A row or a grid: main = width, cross = height.
            let w = match style.stretch {
                WStretch::Main | WStretch::Both => area.width,
                _ => width_of(root, has_registry, false).min(area.width),
            };
            let h = match style.stretch {
                WStretch::Cross | WStretch::Both => area.height,
                _ => height_of(root, has_registry, false).min(area.height),
            };
            (w, h)
        }
        Tree::Column(_, _, style, _) => {
            // A column: main = height, cross = width.
            let w = match style.stretch {
                WStretch::Cross | WStretch::Both => area.width,
                _ => width_of(root, has_registry, false).min(area.width),
            };
            let h = match style.stretch {
                WStretch::Main | WStretch::Both => area.height,
                _ => height_of(root, has_registry, false).min(area.height),
            };
            (w, h)
        }
        // A leaf root (a single widget) is centered at its content size.
        _ => (
            width_of(root, has_registry, false).min(area.width),
            height_of(root, has_registry, false).min(area.height),
        ),
    };
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

/// Draw one full frame: the app. The open windows are the app's own
/// positioned children (the component draws their chrome and placement); the
/// host seats each in its content slot. `has_registry` marks a multi-window
/// host (the tile chrome applies to its tiles whether or not a window is
/// open). The ring's focus highlights its target wherever it sits (the app
/// or a seated window). `dropdown` draws a focused picker's options below it,
/// on top: a live, interaction-dependent overlay, off in a `--dump` snapshot
/// (a resting layout, where the dropdown's geometry is not part of the frame).
pub fn draw(
    frame: &mut Frame,
    app: &Tree,
    app_focus: Option<u32>,
    windows: &[Window],
    _active: usize,
    has_registry: bool,
    images: &mut ImageState,
    dropdown: bool,
    pickers: &mut Option<PickerCapture>,
) {
    let area = frame.area();
    // The app: its root fills the space along a stretched axis (the app's
    // root is `stretch: both`) and is centered along the rest. The app's
    // root is not in a window, so its pointer containers are tiles, not
    // window chrome.
    let root_area = root_area(app, area, has_registry);
    if root_area.width > 0 && root_area.height > 0 {
        render(
            frame,
            app,
            root_area,
            app_focus,
            has_registry,
            false,
            windows,
            images,
            pickers,
        );
    }
    // A dialog: a modal overlay over the app area (the screen dimmed, a
    // centered bordered panel). It is drawn after the tree, so it sits on
    // top.
    if let Some((dialog, in_window, _owner)) = find_dialog(app, false, 0, windows) {
        render_dialog(
            frame,
            dialog,
            area,
            app_focus,
            has_registry,
            in_window,
            windows,
            images,
            pickers,
        );
    }
    // A focused picker's options: a dropdown below the picker, drawn after
    // the tree (and any dialog) so it sits on top. A live overlay: off in a
    // `--dump` snapshot (a resting layout, not an interaction).
    if dropdown {
        if let Some(ref pc) = *pickers {
            render_picker_dropdown(frame, pc, area);
        }
    }
}

/// The topmost dialog in `node`'s subtree (the last one in pre-order),
/// with its window context and its owner (0 = the app, else a window's
/// handle); the window's trees are inlined through their content slots, as
/// the render and hit-test walks do.
fn find_dialog<'a>(
    node: &'a Tree,
    in_window: bool,
    owner: u32,
    windows: &'a [Window],
) -> Option<(&'a Tree, bool, u32)> {
    // A content slot seats the window's tree (in a window), as the walks do.
    if let Some(i) = match node {
        Tree::Row(id, ..) | Tree::Column(id, ..) | Tree::Grid(id, ..) => *id,
        _ => None,
    } {
        if let Some(win) = windows.iter().find(|w| w.handle == i) {
            return find_dialog(&win.tree, true, i, windows);
        }
    }
    match node {
        Tree::Dialog(..) => Some((node, in_window, owner)),
        Tree::Row(_, _, style, children)
        | Tree::Column(_, _, style, children)
        | Tree::Grid(_, _, style, children) => {
            let in_window = in_window || style.positioned;
            children
                .iter()
                .rev()
                .find_map(|c| find_dialog(c, in_window, owner, windows))
        }
        _ => None,
    }
}

/// The dialog's modal panel: its children's extent (stacked flush, per the
/// dialog's direction) plus one cell of padding and the border, centered in
/// the app area. The render's overlay and the hit-test's walk share this, so
/// a cell maps to what the render drew.
fn dialog_panel_rect(
    direction: WDirection,
    children: &[Tree],
    app: Rect,
    has_registry: bool,
    in_window: bool,
) -> Rect {
    let (cw, ch) = if direction == WDirection::Column {
        let w = children
            .iter()
            .map(|c| width_of(c, has_registry, in_window))
            .max()
            .unwrap_or(0);
        let h = children
            .iter()
            .map(|c| height_of(c, has_registry, in_window))
            .sum::<u16>();
        (w, h)
    } else {
        let w = children
            .iter()
            .map(|c| width_of(c, has_registry, in_window))
            .sum::<u16>();
        let h = children
            .iter()
            .map(|c| height_of(c, has_registry, in_window))
            .max()
            .unwrap_or(0);
        (w, h)
    };
    // One cell of padding on each side, then the border.
    let pw = (cw + 4).min(app.width);
    let ph = (ch + 4).min(app.height);
    Rect::new(
        app.x + (app.width - pw) / 2,
        app.y + (app.height - ph) / 2,
        pw,
        ph,
    )
}

/// Reset the diff option of every cell in `area` to the default (`None`), so
/// the frame's diff writes them. A live image (a sixel or protocol raster)
/// marks its footprint cells `Skip` so the buffer does not write over the
/// raster; a modal panel drawn over that footprint must clear the `Skip`, or
/// its border and background would never be written and the image would show
/// through. The cells hold the panel's own symbols after the panel draws, so a
/// `None` width is correct.
fn reset_diff_options(buf: &mut Buffer, area: Rect) {
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let Some(cell) = buf.cell_mut((x, y)) {
                cell.set_diff_option(CellDiffOption::None);
            }
        }
    }
}

/// The dialog's modal overlay: the app area dimmed (a terminal has no
/// translucency; the dim is the cells' dim modifier), and a centered
/// bordered panel with the dialog's children.
fn render_dialog(
    frame: &mut Frame,
    dialog: &Tree,
    app: Rect,
    focus: Option<u32>,
    has_registry: bool,
    in_window: bool,
    windows: &[Window],
    images: &mut ImageState,
    pickers: &mut Option<PickerCapture>,
) {
    let (id, direction, align, children) = match dialog {
        Tree::Dialog(id, direction, align, children) => (id, direction, align, children),
        _ => unreachable!("find_dialog returned a non-dialog"),
    };
    // Dim the app area (the backdrop): the dim modifier over the cells the
    // tree drew, which keeps their colors (the modifier darkens them).
    frame
        .buffer_mut()
        .set_style(app, Style::default().add_modifier(Modifier::DIM));
    // The panel: a bordered box, its children laid out in the interior.
    let panel = dialog_panel_rect(*direction, children, app, has_registry, in_window);
    if panel.width > 0 && panel.height > 0 {
        // A live image behind the panel marks its footprint cells `Skip`;
        // clear that so the panel's border and background emit over it.
        reset_diff_options(frame.buffer_mut(), panel);
        let focused = *id == focus;
        let border_style = if focused {
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::DarkGray)
        };
        let block = Block::default()
            .borders(Borders::ALL)
            .border_style(border_style);
        frame.render_widget(Paragraph::new("").block(block), panel);
        // A terminal cell keeps whatever was last drawn in it, so the panel
        // must clear its interior to cover what is behind it.
        let inner = panel.inner(Margin {
            horizontal: 1,
            vertical: 1,
        });
        frame.render_widget(Clear, inner);
        // Paint the background fill over the whole panel (border + interior)
        // so the dim backdrop does not show through; the border and the
        // children draw on top of it. `set_style` preserves each cell's symbol
        // and fg, so only the background changes.
        frame
            .buffer_mut()
            .set_style(panel, Style::default().bg(Color::Rgb(0x1a, 0x1b, 0x26)));
        // The contract's dialog carries no gap; the host defaults it (one
        // line) so the action button clears the content. `CELL_H` because a
        // sub-cell gap (the web/iced 8px) would round to zero cells.
        let style = ContainerStyle {
            gap: CELL_H,
            ..ContainerStyle::default()
        };
        // A grid direction is row-like (a dialog has no `columns`, so its
        // children flow on one axis without wrapping).
        let placed = child_rects(
            inner,
            *align,
            *direction != WDirection::Column,
            &style,
            children,
            has_registry,
            in_window,
        );
        for (i, child_area) in placed {
            render(
                frame,
                &children[i],
                child_area,
                focus,
                has_registry,
                in_window,
                windows,
                images,
                pickers,
            );
        }
        // The host's close mark: a ✕ in the panel's top-right corner (host
        // chrome, not a child). A click on it closes the dialog, like a
        // backdrop click.
        if inner.width >= 2 && inner.height >= 2 {
            let mark = Rect {
                x: inner.x + inner.width - 2,
                y: inner.y + 1,
                width: 1,
                height: 1,
            };
            frame.render_widget(
                Paragraph::new(Line::from("\u{2715}"))
                    .style(Style::default().fg(Color::Rgb(0x56, 0x5f, 0x89))),
                mark,
            );
        }
    }
}

/// The focused picker's dropdown box, as rendered: its options in a bordered
/// box below the picker, clamped to the terminal. `None` when the box would
/// be too small to hold an option line.
pub fn dropdown_rect(pc: &PickerCapture, terminal: Rect) -> Option<Rect> {
    if pc.options.is_empty() {
        return None;
    }
    let max_w = pc
        .options
        .iter()
        .map(|o| o.chars().count() as u16)
        .max()
        .unwrap_or(0);
    let mut dw = (max_w + 4).min(terminal.width);
    let mut dh = ((pc.options.len() + 2) as u16).min(terminal.height);
    let mut x = pc.area.x;
    let mut y = pc.area.y + pc.area.height;
    if x + dw > terminal.x + terminal.width {
        x = terminal.x + terminal.width - dw;
    }
    if y + dh > terminal.y + terminal.height {
        y = terminal.y + terminal.height - dh;
    }
    x = x.max(terminal.x);
    y = y.max(terminal.y);
    if x + dw > terminal.x + terminal.width {
        dw = terminal.x + terminal.width - x;
    }
    if y + dh > terminal.y + terminal.height {
        dh = terminal.y + terminal.height - y;
    }
    if dw < 2 || dh < 2 {
        return None;
    }
    Some(Rect::new(x, y, dw, dh))
}

/// The focused picker's options as a dropdown: a bordered box below the
/// picker, one line per option, the selected one in the accent. Drawn after
/// the tree (and any dialog) in [`draw`], so it sits on top. The box is
/// clamped to the terminal: it shifts up or left if it would run past the
/// bottom or right edge.
fn render_picker_dropdown(frame: &mut Frame, pc: &PickerCapture, terminal: Rect) {
    let Some(area) = dropdown_rect(pc, terminal) else {
        return;
    };
    // The border in the accent (the picker is focused); the interior cleared
    // so the dropdown covers whatever the tree drew behind it.
    let block = Block::default().borders(Borders::ALL).border_style(
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD),
    );
    frame.render_widget(Paragraph::new("").block(block), area);
    let inner = area.inner(Margin {
        horizontal: 1,
        vertical: 1,
    });
    frame.render_widget(Clear, inner);
    // The options, one per line; the selected one in the accent, the rest
    // default. Left-aligned, like a text field.
    let lines: Vec<Line> = pc
        .options
        .iter()
        .enumerate()
        .map(|(i, o)| {
            let style = if (i as u32) == pc.selected {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            Line::from(o.as_str()).style(style)
        })
        .collect();
    frame.render_widget(Paragraph::new(lines).alignment(Alignment::Left), inner);
}

// --------------------------------------------------------------------------
// Hit-testing: the node under a terminal cell, for the pointer events the
// host synthesizes from its own mouse. The walk mirrors the render pass
// exactly (the same `root_area`, `child_rects`, and content-slot seating),
// so a cell maps to the node the render drew there.

/// One id'd node's rect in the walk: its id, the surface it belongs to
/// (0 = the app, else a window's handle — the content slot's, when the node
/// is seated in a window), and its area.
type Hit = (u32, u32, Rect);

/// Push every id'd node in `node`'s subtree, in draw order (parents before
/// children, positioned children in `z` order), with the rect the render
/// pass draws it in. Mirrors [`render`]: a content slot descends into the
/// seated window's tree (centered in the slot); a box insets its border; a
/// plain container lays its children out in place. `in_window` and `owner`
/// carry down as the render's do.
fn node_rects(
    node: &Tree,
    area: Rect,
    has_registry: bool,
    in_window: bool,
    windows: &[Window],
    owner: u32,
    out: &mut Vec<Hit>,
) {
    // A content slot (id = a window's handle): seat the opened component's
    // tree here, centered in the slot — the render's math, exactly. The
    // slot's own rect is not pushed (the render draws the tree, not the
    // slot); the seated nodes are owned by the window.
    if let Some(i) = match node {
        Tree::Row(id, ..) | Tree::Column(id, ..) | Tree::Grid(id, ..) => *id,
        _ => None,
    } {
        if let Some(win) = windows.iter().find(|w| w.handle == i) {
            let (cw, ch) = (
                width_of(&win.tree, false, true),
                height_of(&win.tree, false, true),
            );
            let cw = cw.min(area.width);
            let ch = ch.min(area.height);
            if cw > 0 && ch > 0 {
                let x = area.x + (area.width - cw) / 2;
                let y = area.y + (area.height - ch) / 2;
                node_rects(
                    &win.tree,
                    Rect::new(x, y, cw, ch),
                    has_registry,
                    true,
                    windows,
                    i,
                    out,
                );
            }
            return;
        }
    }
    match node {
        // Text is display-only and has no id; it is never hit.
        Tree::Text(..) => {}
        // A leaf the component gave an id: hit in its whole rect. A picker
        // is a leaf too (its framed box).
        Tree::Button(id, ..)
        | Tree::Input(id, ..)
        | Tree::Image(id, ..)
        | Tree::Link(id, ..)
        | Tree::Picker(id, ..) => {
            if let Some(i) = id {
                out.push((*i, owner, area));
            }
        }
        // A dialog is a modal overlay, not in flow: it takes no rect here.
        // The hit-test appends its backdrop and panel after the tree walk.
        Tree::Dialog(..) => {}
        Tree::Row(id, align, style, children)
        | Tree::Column(id, align, style, children)
        | Tree::Grid(id, align, style, children) => {
            if let Some(i) = id {
                out.push((*i, owner, area));
            }
            let row = matches!(node, Tree::Row(..) | Tree::Grid(..));
            // A positioned box (a window) puts its children in a window.
            let in_window = in_window || style.positioned;
            // A box insets its border, like the render; a plain container
            // lays its children out in its whole area.
            let inner = if is_box(style, has_registry, in_window) {
                area.inner(Margin {
                    horizontal: 1,
                    vertical: 1,
                })
            } else {
                area
            };
            let placed = if matches!(node, Tree::Grid(..)) {
                grid_rects(inner, *align, style, children, has_registry, in_window)
            } else {
                child_rects(inner, *align, row, style, children, has_registry, in_window)
            };
            for (i, mut child_area) in placed {
                // A window's grip sits one cell short of the window's
                // bottom-right corner (the border corner), so a press on the
                // corner hits the window root, not the grip, and a corner drag
                // would not resize. The branch is the window root, so its corner
                // cell is the window's; grow the grip's rect to reach it. The
                // growth is at the bottom-right, leaving the render (the grip's
                // own cell) and the nudge (its top-left) unchanged.
                if style.positioned && is_grip(&children[i]) {
                    child_area = child_area.union(Rect::new(
                        area.x + area.width.saturating_sub(1),
                        area.y + area.height.saturating_sub(1),
                        1,
                        1,
                    ));
                }
                node_rects(
                    &children[i],
                    child_area,
                    has_registry,
                    in_window,
                    windows,
                    owner,
                    out,
                );
            }
        }
    }
}

/// The node under a terminal cell: the deepest id'd node the render drew
/// there. The walk is in draw order (parents before children, later `z`
/// after earlier), so the last entry containing the cell is the topmost
/// node — the one a pointer press lands on. A cell past the terminal's edge
/// hits nothing.
pub fn hit_test(
    tree: &Tree,
    col: u16,
    row: u16,
    terminal: Rect,
    has_registry: bool,
    windows: &[Window],
) -> Option<Hit> {
    if !terminal.contains(Position { x: col, y: row }) {
        return None;
    }
    let root = root_area(tree, terminal, has_registry);
    let mut table = Vec::new();
    node_rects(tree, root, has_registry, false, windows, 0, &mut table);
    // An open dialog is a modal overlay drawn on top: its backdrop covers
    // the app area, its panel and children sit above it. Appended after the
    // tree walk, so a cell maps to the dialog (or a child in its panel),
    // never a node the overlay covers.
    if let Some((dialog, in_window, owner)) = find_dialog(tree, false, 0, windows) {
        let (id, direction, align, children) = match dialog {
            Tree::Dialog(id, direction, align, children) => (*id, *direction, *align, children),
            _ => unreachable!("find_dialog returned a non-dialog"),
        };
        if let Some(id) = id {
            table.push((id, owner, terminal));
            let panel = dialog_panel_rect(direction, children, terminal, has_registry, in_window);
            if panel.width > 0 && panel.height > 0 {
                table.push((id, owner, panel));
                let inner = panel.inner(Margin {
                    horizontal: 1,
                    vertical: 1,
                });
                let style = ContainerStyle::default();
                // A grid direction is row-like (a dialog has no `columns`, so
                // its children flow on one axis without wrapping).
                let placed = child_rects(
                    inner,
                    align,
                    direction != WDirection::Column,
                    &style,
                    children,
                    has_registry,
                    in_window,
                );
                for (i, child_area) in placed {
                    node_rects(
                        &children[i],
                        child_area,
                        has_registry,
                        in_window,
                        windows,
                        owner,
                        &mut table,
                    );
                }
                // The host's close mark: a cell in the panel's top-right
                // corner. Pushed after the children, so a click on it closes
                // the dialog (never a child drawn under it).
                if inner.width >= 2 && inner.height >= 2 {
                    table.push((
                        id,
                        owner,
                        Rect {
                            x: inner.x + inner.width - 2,
                            y: inner.y + 1,
                            width: 1,
                            height: 1,
                        },
                    ));
                }
            }
        }
    }
    // The last entry containing the cell is the topmost (drawn last).
    let p = Position { x: col, y: row };
    table.iter().rev().find(|(_, _, r)| r.contains(p)).copied()
}

/// The rect of the node with `id` (the hit-test table's entry for it): the
/// keyboard nudge synthesizes a press at its top-left corner.
pub fn target_rect(
    tree: &Tree,
    id: u32,
    terminal: Rect,
    has_registry: bool,
    windows: &[Window],
) -> Option<(u32, Rect)> {
    let root = root_area(tree, terminal, has_registry);
    let mut table = Vec::new();
    node_rects(tree, root, has_registry, false, windows, 0, &mut table);
    table
        .iter()
        .find(|(i, _, _)| *i == id)
        .map(|(i, _, r)| (*i, *r))
}

// --------------------------------------------------------------------------
// Focus: a host-local ring over a surface's actionable widgets — buttons,
// inputs, links, and (on a multi-window host) tiles and the windows' close
// markers — in pre-order.

/// The context a tab stop belongs to: the main app, a window (by handle), or
/// a dialog (by id). The ring is contained to a context — tabbing wraps
/// within it, not across to the main app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopContext {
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

/// One widget the focus ring can move to: its id, whether it is a text
/// input (printable keys type into it; enter/space does not activate it),
/// whether it is a tile (enter opens its entry, not a click), whether it is
/// a link (enter opens its URL, the host's action), whether it is a picker
/// (arrows step its selection, enter/space commit it, the host's action),
/// the surface it belongs to (0 = the app, else a window's handle) — events
/// activate the owning surface's component — the context the ring is
/// contained to, and the node's cursor (a `grab` or `resize` cursor marks
/// window chrome the arrow keys move, a nudge).
#[derive(Clone, Copy)]
pub struct FocusTarget {
    pub id: u32,
    pub is_input: bool,
    pub is_tile: bool,
    pub is_link: bool,
    pub is_picker: bool,
    pub owner: u32,
    pub context: StopContext,
    pub cursor: WCursor,
}

/// The window handle of a positioned container: the id of a content slot in
/// its subtree (a container whose id is an open window's handle). `None` if
/// the container holds no open window (a positioned container that is not a
/// window).
fn window_handle(node: &Tree, windows: &[Window]) -> Option<u32> {
    match node {
        Tree::Row(id, _, _, children)
        | Tree::Column(id, _, _, children)
        | Tree::Grid(id, _, _, children) => {
            if let Some(i) = id {
                if windows.iter().any(|w| w.handle == *i) {
                    return Some(*i);
                }
            }
            children.iter().find_map(|c| window_handle(c, windows))
        }
        _ => None,
    }
}

/// The ring's targets in pre-order: every actionable widget — a button, an
/// input, a link, a picker, a dialog's content, and an actionable container
/// (a grid tile, or a window's title bar, close marker, or grip). A content
/// slot (a container whose id is a window's handle) inlines that window's
/// focusables in its place, so one ring spans the app and every open window.
/// A positioned container and everything under it is a window. Each stop is
/// tagged with the context the ring is contained to: the main app, a window
/// (by handle), or a dialog (by id). `in_window` marks a node under a
/// positioned container (a window) or in a window's content: its pointer
/// containers are window chrome (a close), not grid tiles.
fn focusables(
    node: &Tree,
    out: &mut Vec<FocusTarget>,
    has_registry: bool,
    ctx: &RingCtx,
    windows: &[Window],
    owner: u32,
) {
    match node {
        // A button the component gave no id cannot be clicked, so it is
        // not focusable.
        Tree::Button(id, ..) => {
            if let Some(i) = id {
                out.push(FocusTarget {
                    id: *i,
                    is_input: false,
                    is_tile: false,
                    is_link: false,
                    is_picker: false,
                    owner,
                    context: ctx.stop_context(),
                    cursor: WCursor::Default,
                });
            }
        }
        // An id-less input is unaddressable (the WIT identity note), so it
        // is not focusable either.
        Tree::Input(id, ..) => {
            if let Some(i) = id {
                out.push(FocusTarget {
                    id: *i,
                    is_input: true,
                    is_tile: false,
                    is_link: false,
                    is_picker: false,
                    owner,
                    context: ctx.stop_context(),
                    cursor: WCursor::Default,
                });
            }
        }
        // A link the component gave an id: enter opens its URL (the host
        // owns the opening, so the component is not told). Id-less links
        // are unaddressable (the WIT identity note).
        Tree::Link(id, ..) => {
            if let Some(i) = id {
                out.push(FocusTarget {
                    id: *i,
                    is_input: false,
                    is_tile: false,
                    is_link: true,
                    is_picker: false,
                    owner,
                    context: ctx.stop_context(),
                    cursor: WCursor::Default,
                });
            }
        }
        Tree::Row(id, _, style, children)
        | Tree::Column(id, _, style, children)
        | Tree::Grid(id, _, style, children) => {
            // A content slot (id = a window's handle): inline that window's
            // focusables in its place, owned by the window. The slot's ring
            // context carries over (its stops are the window's, not the main
            // app's).
            if let Some(i) = id {
                if let Some(win) = windows.iter().find(|w| w.handle == *i) {
                    focusables(&win.tree, out, false, ctx, windows, *i);
                    return;
                }
            }
            // A container with an id and an actionable cursor is a stop. A
            // pointer container: a grid tile (a registry host, outside a
            // window) opens its entry on enter (a synthesized
            // double-click); one in a window (its close marker) clicks on
            // enter (a close). A `grab` or `resize` container is window
            // chrome (a title bar, a grip): enter clicks it (a no-op on the
            // desktop), and the arrow keys nudge it (a move or resize).
            if let Some(i) = id {
                let actionable = is_actionable(style);
                if actionable {
                    out.push(FocusTarget {
                        id: *i,
                        is_input: false,
                        // The tile's double-click-open is for pointer
                        // containers only; a grab/resize chrome gets a
                        // click, never an open.
                        is_tile: has_registry && !ctx.in_window && is_tile(style),
                        is_link: false,
                        is_picker: false,
                        owner,
                        context: ctx.stop_context(),
                        cursor: style.cursor,
                    });
                }
            }
            // A positioned container is a window root: its handle is a
            // content slot in its subtree. Everything under it (and the
            // slot's inlined content) is in the window's context.
            let in_window = ctx.in_window || style.positioned;
            let window = if style.positioned && ctx.window.is_none() {
                window_handle(node, windows)
            } else {
                ctx.window
            };
            let child = RingCtx {
                in_window,
                window,
                dialog: ctx.dialog,
            };
            for c in children {
                focusables(c, out, has_registry, &child, windows, owner);
            }
        }
        // A picker the component gave an id is a stop: the arrows step its
        // selection, enter/space commit it (the host's action). An id-less
        // picker is unaddressable (the WIT identity note).
        Tree::Picker(id, ..) => {
            if let Some(i) = id {
                out.push(FocusTarget {
                    id: *i,
                    is_input: false,
                    is_tile: false,
                    is_link: false,
                    is_picker: true,
                    owner,
                    context: ctx.stop_context(),
                    cursor: WCursor::Default,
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
                focusables(c, out, has_registry, &child, windows, owner);
            }
        }
        // Text and images are display-only.
        Tree::Text(..) | Tree::Image(..) => {}
    }
}

/// The content of the input with `id`, wherever it sits in the tree.
pub fn input_content(node: &Tree, id: u32) -> Option<&str> {
    match node {
        Tree::Input(iid, content, _, _) if *iid == Some(id) => Some(content),
        Tree::Row(_, _, _, children)
        | Tree::Column(_, _, _, children)
        | Tree::Grid(_, _, _, children) => children.iter().find_map(|c| input_content(c, id)),
        _ => None,
    }
}

/// The href of the link with `id`, wherever it sits in the tree.
pub fn link_href(node: &Tree, id: u32) -> Option<&str> {
    match node {
        Tree::Link(iid, _, href, _) if *iid == Some(id) => Some(href),
        Tree::Row(_, _, _, children)
        | Tree::Column(_, _, _, children)
        | Tree::Grid(_, _, _, children) => children.iter().find_map(|c| link_href(c, id)),
        _ => None,
    }
}

/// The picker with `id`, wherever it sits in the tree: its option labels and
/// its selected index. Walks into dialogs (a picker in a form dialog), as the
/// other lookups walk their containers.
pub fn picker_state(node: &Tree, id: u32) -> Option<(&[String], u32)> {
    match node {
        Tree::Picker(pid, options, selected, _) if *pid == Some(id) => {
            Some((options.as_slice(), *selected))
        }
        Tree::Row(_, _, _, children)
        | Tree::Column(_, _, _, children)
        | Tree::Grid(_, _, _, children)
        | Tree::Dialog(_, _, _, children) => children.iter().find_map(|c| picker_state(c, id)),
        _ => None,
    }
}

/// The host owns the opening of a link (the WIT note): the operating
/// system's default handler, the browser's new tab on the page. The
/// component is not told.
pub fn open_url(url: &str) {
    #[cfg(not(target_arch = "wasm32"))]
    {
        #[cfg(target_os = "macos")]
        let _ = std::process::Command::new("open").arg(url).spawn();
        #[cfg(target_os = "windows")]
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn();
        #[cfg(all(unix, not(target_os = "macos")))]
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
    #[cfg(target_arch = "wasm32")]
    {
        if let Some(window) = web_sys::window() {
            let _ = window.open_with_url_and_target_and_features(url, "_blank", "noopener");
        }
    }
}

/// The double-click rule (a cell-granular pointer host): a second click on
/// the same node, within the window, on the same cell, is a double-activation.
/// `last` is the previous click's (id, time, cell); `id`, `now`, and the cell
/// are this click's. The web host's pixel rule (≤8px) has no cell-granular
/// twin, so a same-cell release is the spatial match.
pub fn is_double_click(
    last: Option<(u32, u64, u16, u16)>,
    id: u32,
    now: u64,
    col: u16,
    row: u16,
) -> bool {
    matches!(
        last,
        Some((lid, lt, lcol, lrow))
            if lid == id && lcol == col && lrow == row && lt <= now && now - lt < 500
    )
}

/// Re-seat the app's ring on its (possibly rebuilt) tree: recompute the
/// targets (the open windows' focusables inlined at their content slots),
/// and the focused id. A list that shrank (a closed window) wraps the saved
/// index into range; the movement and the newest-window seat keep it in
/// range otherwise.
pub fn reseat(tree: &Tree, has_registry: bool, windows: &[Window], surf: &mut Surface) {
    surf.targets.clear();
    focusables(
        tree,
        &mut surf.targets,
        has_registry,
        &RingCtx::MAIN,
        windows,
        0,
    );
    if surf.targets.is_empty() {
        surf.focus_idx = 0;
        surf.focus = None;
    } else {
        let n = surf.targets.len();
        surf.focus_idx %= n;
        surf.focus = surf.targets.get(surf.focus_idx).map(|t| t.id);
    }
}

/// The context the ring is in: a dialog (modal — its content contains the
/// ring even when the ring was last on the main-app stop that opened it),
/// else the focused stop's context (a window's, or the main app's when the
/// ring is not on a stop).
fn active_context(targets: &[FocusTarget], focus_idx: usize) -> StopContext {
    if let Some(t) = targets
        .iter()
        .find(|t| matches!(t.context, StopContext::Dialog(_)))
    {
        return t.context;
    }
    targets
        .get(focus_idx % targets.len())
        .map(|t| t.context)
        .unwrap_or(StopContext::Main)
}

/// Move the ring to its neighbor stop within its context: `back` for the
/// previous, wrapping to the context's last; else the next, wrapping to the
/// context's first. The ring is contained to a context (the main app, a
/// window, or a dialog) — tabbing wraps within it, not across to the main
/// app. A stale focus (the focused stop left its context, a closed window)
/// drops to the context's first stop (or its last, with shift). The index is
/// always left in range: a raw wrap would leave it out of range, and the next
/// re-seat's `%= n` maps the overflow to an arbitrary stop, not the neighbor.
pub fn step_focus(surf: &mut Surface, back: bool) {
    let n = surf.targets.len();
    if n == 0 {
        return;
    }
    let i = surf.focus_idx % n;
    let ctx = active_context(&surf.targets, i);
    // The context's stops, as positions in the full list (pre-order).
    let ctx_idx: Vec<usize> = (0..n).filter(|&k| surf.targets[k].context == ctx).collect();
    let m = ctx_idx.len();
    if m == 0 {
        return;
    }
    let pos = ctx_idx.iter().position(|&k| k == i);
    surf.focus_idx = match pos {
        Some(p) => ctx_idx[(p + if back { m - 1 } else { 1 }) % m],
        None => ctx_idx[if back { m - 1 } else { 0 }],
    };
}

/// The active surface's ring: always the app's. The ring is unified — it
/// spans the app and every open window (each window's focusables inlined at
/// its content slot) — so there is one ring, not one per surface.
pub fn active_surface<'a>(
    _store: &'a mut Store<Host>,
    app: &'a mut Surface,
    _active: usize,
) -> &'a mut Surface {
    app
}

/// Re-derive `active` from the focused target's `owner` without a full
/// re-seat: 0 for the app, else the owning window's 1-based z-order index.
/// A handle with no open window (it was closed) resolves to the app.
pub fn derive_active(store: &Store<Host>, app: &Surface, active: &mut usize) {
    let owner = app.targets.get(app.focus_idx).map(|t| t.owner).unwrap_or(0);
    *active = if owner == 0 {
        0
    } else {
        store
            .data()
            .windows
            .iter()
            .position(|w| w.handle == owner)
            .map(|i| i + 1)
            .unwrap_or(0)
    };
}

/// Move the ring's focus to the first focusable owned by the newest window
/// (after a tile opens it), so the new window is the active surface. Returns
/// whether it moved (a window with no focusables leaves the focus where it
/// was).
pub fn focus_newest_window(app: &mut Surface, windows: &[Window]) -> bool {
    let Some(newest) = windows.last() else {
        return false;
    };
    let handle = newest.handle;
    // Record the opener: the stop focused when the window opened. On close,
    // the ring re-seats on it (if still a valid target).
    app.opener = app.focus;
    app.targets
        .iter()
        .position(|t| t.owner == handle)
        .map(|idx| {
            app.focus_idx = idx;
            app.focus = Some(app.targets[idx].id);
        })
        .is_some()
}

/// Re-seat the app's ring on its (possibly rebuilt) tree — the windows'
/// focusables inlined at their content slots — and re-derive `active` from
/// the focused target's owner.
pub fn reseat_active(
    store: &mut Store<Host>,
    tree: &Tree,
    has_registry: bool,
    active: &mut usize,
    app: &mut Surface,
) {
    {
        let windows = &store.data().windows;
        reseat(tree, has_registry, windows, app);
    }
    derive_active(store, app, active);
}

/// The focused stop's context (the main app's if the ring has no stop).
pub fn focused_context(app: &Surface) -> StopContext {
    app.targets
        .get(app.focus_idx)
        .map(|t| t.context)
        .unwrap_or(StopContext::Main)
}

/// Re-seat the ring on the opener when a window the ring was in closed this
/// pass: the re-seat's wrap left the ring on an arbitrary stop, and the
/// opener (the stop focused when that window opened) is where the ring
/// returns. `pre_ctx` is the focused stop's context before the re-seat (the
/// re-seat rebuilds the targets, so it must be captured first). A ring on
/// the main app, or in a window that is still open, is left where the
/// re-seat put it.
pub fn reseat_opener_if_stale(
    store: &mut Store<Host>,
    active: &mut usize,
    app: &mut Surface,
    pre_ctx: StopContext,
) {
    let StopContext::Window(handle) = pre_ctx else {
        return;
    };
    if store.data().windows.iter().any(|w| w.handle == handle) {
        return;
    }
    let Some(opener_id) = app.opener.take() else {
        return;
    };
    if let Some(idx) = app.targets.iter().position(|t| t.id == opener_id) {
        app.focus_idx = idx;
        app.focus = Some(opener_id);
        derive_active(store, app, active);
    }
}

/// The active surface's component and store: the app, or the window's.
pub fn active_app<'a>(
    store: &'a mut Store<Host>,
    app: &'a App,
    active: usize,
) -> (&'a App, &'a mut Store<Host>) {
    if active == 0 {
        (app, store)
    } else {
        let win = &mut store.data_mut().windows[active - 1];
        (&win.app, &mut win.store)
    }
}

/// The active surface's tree: the app's, or the window's.
pub fn active_tree<'a>(store: &'a Store<Host>, tree: &'a Tree, active: usize) -> &'a Tree {
    if active == 0 {
        tree
    } else {
        &store.data().windows[active - 1].tree
    }
}

/// The active surface's ring target, as values (a key handler that also
/// needs the store cannot hold a borrow of the surface): the id, whether it
/// is a text input, whether it is a tile, whether it is a link, whether it
/// is a picker, its owner (0 = the app, else a window's handle), and the
/// node's cursor (a `grab` or `resize` marks window chrome the arrow keys
/// nudge). The ring is the app's (unified), so the target is read from it
/// regardless of `active`.
pub fn active_target(
    _store: &mut Store<Host>,
    app: &mut Surface,
    _active: usize,
) -> (u32, bool, bool, bool, bool, u32, WCursor) {
    app.targets
        .get(app.focus_idx)
        .map(|t| {
            (
                t.id,
                t.is_input,
                t.is_tile,
                t.is_link,
                t.is_picker,
                t.owner,
                t.cursor,
            )
        })
        .unwrap_or((0, false, false, false, false, 0, WCursor::Default))
}

/// A window handle's 1-based z-order index: 0 for the app (handle 0), and 0
/// when the window is gone (a stale press then drives the app, whose window
/// manager ignores pointer events for a closed window).
pub fn owner_index(store: &Store<Host>, owner: u32) -> usize {
    if owner == 0 {
        0
    } else {
        store
            .data()
            .windows
            .iter()
            .position(|w| w.handle == owner)
            .map(|i| i + 1)
            .unwrap_or(0)
    }
}

/// Mark the active surface's component as driven since the last `changes`
/// call: the app's flag, or the owning window's. A stale window index (the
/// window closed since the last re-seat) resolves to the app.
pub fn mark_active_pending(store: &mut Store<Host>, active: usize, app_pending: &mut bool) {
    if active == 0 {
        *app_pending = true;
    } else if let Some(win) = store.data_mut().windows.get_mut(active - 1) {
        win.pending = true;
    }
}

/// Report the focused input's whole buffer to the component (`on-text`):
/// the component re-derives the field's content from what it stored, and the
/// next `changes` carries it back. The caller marks the active surface
/// pending ([`mark_active_pending`]).
pub fn report_input(app: &App, store: &mut Store<Host>, id: u32, buf: &str) {
    app.call_on_text(store, id, buf).expect("on-text() failed");
}

/// Report a submit of the input with `id` to the component
/// (`on-input-submit`): the user pressed enter in it. The buffer is as the
/// component last saw it through `on-text`; the component decides what a
/// submit does. The caller marks the active surface pending
/// ([`mark_active_pending`]).
pub fn report_input_submit(app: &App, store: &mut Store<Host>, id: u32) {
    app.call_on_input_submit(store, id)
        .expect("on-input-submit() failed");
}

/// Report a picker selection to the component (`on-select`): the user chose
/// option `index` of the picker with `id`. The component decides what a
/// selection does (it may close a dialog, or update state). The caller marks
/// the active surface pending ([`mark_active_pending`]).
pub fn report_select(app: &App, store: &mut Store<Host>, id: u32, index: u32) {
    app.call_on_select(store, id, index)
        .expect("on-select() failed");
}

// --------------------------------------------------------------------------
// The `--dump` frame: the byte-parity surface.

/// A terminal color as an ANSI SGR foreground code, for the dump. Returns
/// A cell's foreground as an SGR code: the sixteen colors by their codes,
/// truecolor by `38;2`, and `None` for a reset (the terminal default) and
/// indexed (a plain text dump has no palette to index into).
fn sgr_fg(c: Color) -> Option<String> {
    Some(match c {
        Color::Black => "\x1b[30m".into(),
        Color::Red => "\x1b[31m".into(),
        Color::Green => "\x1b[32m".into(),
        Color::Yellow => "\x1b[33m".into(),
        Color::Blue => "\x1b[34m".into(),
        Color::Magenta => "\x1b[35m".into(),
        Color::Cyan => "\x1b[36m".into(),
        Color::Gray => "\x1b[37m".into(),
        Color::DarkGray => "\x1b[90m".into(),
        Color::LightRed => "\x1b[91m".into(),
        Color::LightGreen => "\x1b[92m".into(),
        Color::LightYellow => "\x1b[93m".into(),
        Color::LightBlue => "\x1b[94m".into(),
        Color::LightMagenta => "\x1b[95m".into(),
        Color::LightCyan => "\x1b[96m".into(),
        Color::White => "\x1b[97m".into(),
        Color::Reset | Color::Indexed(_) => return None,
        Color::Rgb(r, g, b) => format!("\x1b[38;2;{r};{g};{b}m"),
    })
}

/// A cell's background as an SGR code: the halfblocks cells carry a
/// truecolor background (the lower half of each cell), and most cells have
/// none (`Reset`), so `None`.
fn sgr_bg(c: Color) -> Option<String> {
    Some(match c {
        Color::Black => "\x1b[40m".into(),
        Color::Red => "\x1b[41m".into(),
        Color::Green => "\x1b[42m".into(),
        Color::Yellow => "\x1b[43m".into(),
        Color::Blue => "\x1b[44m".into(),
        Color::Magenta => "\x1b[45m".into(),
        Color::Cyan => "\x1b[46m".into(),
        Color::Gray => "\x1b[47m".into(),
        Color::DarkGray => "\x1b[100m".into(),
        Color::LightRed => "\x1b[101m".into(),
        Color::LightGreen => "\x1b[102m".into(),
        Color::LightYellow => "\x1b[103m".into(),
        Color::LightBlue => "\x1b[104m".into(),
        Color::LightMagenta => "\x1b[105m".into(),
        Color::LightCyan => "\x1b[106m".into(),
        Color::White => "\x1b[107m".into(),
        Color::Reset | Color::Indexed(_) => return None,
        Color::Rgb(r, g, b) => format!("\x1b[48;2;{r};{g};{b}m"),
    })
}

/// The rightmost and bottommost edge (in cells) of any positioned
/// descendant: the dump buffer must fit the app's windows, which sit at
/// their (pixel) positions and sizes, scaled to cells.
fn positioned_extent(node: &Tree) -> (u16, u16) {
    fn walk(node: &Tree, max_x: &mut u16, max_y: &mut u16) {
        match node {
            Tree::Row(_, _, s, children)
            | Tree::Column(_, _, s, children)
            | Tree::Grid(_, _, s, children) => {
                if s.positioned {
                    let x = (s.x / CELL_W) as u16;
                    let y = (s.y / CELL_H) as u16;
                    let w = if s.w > 0 {
                        (s.w / CELL_W).max(1) as u16
                    } else {
                        0
                    };
                    let h = if s.h > 0 {
                        (s.h / CELL_H).max(1) as u16
                    } else {
                        0
                    };
                    *max_x = (*max_x).max(x.saturating_add(w));
                    *max_y = (*max_y).max(y.saturating_add(h));
                }
                for c in children {
                    walk(c, max_x, max_y);
                }
            }
            _ => {}
        }
    }
    let (mut max_x, mut max_y) = (0u16, 0u16);
    walk(node, &mut max_x, &mut max_y);
    (max_x, max_y)
}

/// One full frame as text: rendered into a memory buffer (`TestBackend`)
/// and serialized with ANSI SGR codes for the styled cells, trailing
/// spaces trimmed per row — the same bytes the `--dump` flag prints.
///
/// The buffer fits the app whole (plus one cell of margin each side) and the
/// windows' extent, or `width` columns when given. The windows are the app's
/// positioned children, so their extent comes from the app's tree, not from
/// the host. A dump has no pointer to raise a window: the ring seats on the
/// app's first target, and the windows' content is inlined at their content
/// slots.
///
/// This is the byte-parity surface between the native and the browser
/// host: a pure function of the tree, the windows, the width, whether a
/// registry is present, and the image state (its mode and the decoded
/// images, which are pure functions of the asset bytes), so the two must
/// render identically.
pub fn dump_frame(
    tree: &Tree,
    windows: &[Window],
    width: Option<u16>,
    has_registry: bool,
    images: &mut ImageState,
) -> String {
    // The buffer fits the app whole, plus one cell of margin each side; it
    // also widens and grows until the app's positioned windows fit.
    let (pos_x, pos_y) = positioned_extent(tree);
    let w = width.unwrap_or_else(|| {
        let base = width_of(tree, has_registry, false) + 2;
        base.max(pos_x)
    });
    // The app with one margin row above and below, and the windows' extent.
    let h = height_of(tree, has_registry, false)
        .max(pos_y)
        .saturating_add(2);
    let mut terminal = Terminal::new(TestBackend::new(w, h)).expect("failed to create terminal");
    // The ring seats on the app's first target (a link, a button, or a
    // tile); the first target is an app one, so the app is active. The live
    // picker dropdown is off: a snapshot is a resting layout, and the
    // dropdown (a focused picker's options) is an interaction overlay.
    let mut app_surf = Surface::default();
    reseat(tree, has_registry, windows, &mut app_surf);
    let mut pickers = None;
    let completed = terminal
        .draw(|f| {
            draw(
                f,
                tree,
                app_surf.focus,
                windows,
                0,
                has_registry,
                images,
                false,
                &mut pickers,
            )
        })
        .expect("draw failed");
    let buf = completed.buffer;
    let area = buf.area();
    // Print the buffer as text, prefixed with ANSI escapes for styled
    // cells, so the frame shows the component's semantic styling — the
    // same colors and weight the live terminal would render.
    let mut out = String::new();
    for y in 0..area.height {
        let mut line = String::new();
        let mut styled = false;
        // The SGR state persists across a row's cells, so a cell with no
        // background clears the one the previous cell set — a stale
        // halfblocks background would otherwise paint the row's tail.
        let mut bg_set = false;
        for x in 0..area.width {
            let (sym, fg, bg, modifier) = match buf.cell((x, y)) {
                Some(c) => (c.symbol(), c.fg, c.bg, c.modifier),
                None => (" ", Color::Reset, Color::Reset, Modifier::empty()),
            };
            if let Some(code) = sgr_fg(fg) {
                line.push_str(&code);
                styled = true;
            }
            let bg_code = sgr_bg(bg);
            if let Some(code) = &bg_code {
                line.push_str(code);
                styled = true;
            } else if bg_set {
                line.push_str("\x1b[49m");
                styled = true;
            }
            bg_set = bg_code.is_some();
            if modifier.intersects(Modifier::BOLD | Modifier::DIM) {
                line.push_str(if modifier.contains(Modifier::BOLD) {
                    "\x1b[1m"
                } else {
                    "\x1b[2m"
                });
                styled = true;
            }
            line.push_str(sym);
        }
        if styled {
            line.push_str("\x1b[0m");
        }
        // Trim trailing spaces so the frame reads like terminal output.
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

// The browser module (the xterm.js backend and the wasm-bindgen exports).
// It is part of this crate, so it reaches the private renderer above.
#[cfg(target_arch = "wasm32")]
pub mod web;

#[cfg(test)]
mod tests {
    //! The frame is a pure function of (tree, focus, windows, terminal
    //! size), so a `TestBackend` pins the host-local behavior the component
    //! goldens do not reach: the ring, the hit test, and the focus stepping.

    use super::*;

    /// A ring of `n` targets, all in the main app's context, the ring on
    /// index `idx`.
    fn surf(n: usize, idx: usize) -> Surface {
        Surface {
            focus_idx: idx,
            targets: (0..n as u32)
                .map(|id| FocusTarget {
                    id,
                    is_input: false,
                    is_tile: false,
                    is_link: false,
                    is_picker: false,
                    owner: 0,
                    context: StopContext::Main,
                    cursor: WCursor::Default,
                })
                .collect(),
            ..Surface::default()
        }
    }

    /// A ring of two contexts: `main` main-app stops, then `win` window stops
    /// (the window's handle). The ring on index `idx`.
    fn surf_ctx(main: usize, win: usize, idx: usize) -> Surface {
        Surface {
            focus_idx: idx,
            targets: (0..(main + win) as u32)
                .map(|id| FocusTarget {
                    id,
                    is_input: false,
                    is_tile: false,
                    is_link: false,
                    is_picker: false,
                    owner: if (id as usize) < main { 0 } else { 10000 },
                    context: if (id as usize) < main {
                        StopContext::Main
                    } else {
                        StopContext::Window(10000)
                    },
                    cursor: WCursor::Default,
                })
                .collect(),
            ..Surface::default()
        }
    }

    /// A back step from the first stop wraps to the last, and a forward step
    /// from the last wraps to the first. The modulo, not a raw wrap: a raw
    /// `wrapping_sub` from 0 leaves the index out of range, and the next
    /// re-seat's `%= n` maps it to an arbitrary stop.
    #[test]
    fn step_focus_wraps_at_both_ends() {
        let n = 10;
        let mut s = surf(n, 0);
        step_focus(&mut s, true);
        assert_eq!(
            s.focus_idx,
            n - 1,
            "a back step from the first stop wraps to the last"
        );
        let mut s = surf(n, n - 1);
        step_focus(&mut s, false);
        assert_eq!(
            s.focus_idx, 0,
            "a forward step from the last stop wraps to the first"
        );
    }

    /// A step moves to the neighbor: forward +1, back -1, in the middle.
    #[test]
    fn step_focus_moves_to_the_neighbor() {
        let mut s = surf(10, 3);
        step_focus(&mut s, false);
        assert_eq!(s.focus_idx, 4, "a forward step moves to the next stop");
        step_focus(&mut s, true);
        assert_eq!(s.focus_idx, 3, "a back step moves to the previous stop");
    }

    /// An empty ring is a no-op: a step leaves the index where it is.
    #[test]
    fn step_focus_is_a_noop_on_an_empty_ring() {
        let mut s = surf(0, 0);
        step_focus(&mut s, true);
        step_focus(&mut s, false);
        assert_eq!(s.focus_idx, 0);
    }

    /// The step always lands on a valid stop, in range. In range it moves to
    /// the neighbor; out of range (a list that shrank, a closed window) the
    /// modulo normalizes it first, so the step still lands in range — never
    /// an overflow that a later `%= n` would map to an arbitrary stop.
    #[test]
    fn step_focus_keeps_the_index_in_range() {
        for idx in 0..10usize {
            for &back in &[false, true] {
                let mut s = surf(10, idx);
                step_focus(&mut s, back);
                assert!(
                    s.focus_idx < 10,
                    "a step from {idx} must stay in range (got {})",
                    s.focus_idx
                );
            }
        }
        for idx in [10usize, 11, usize::MAX] {
            for &back in &[false, true] {
                let mut s = surf(10, idx);
                step_focus(&mut s, back);
                assert!(
                    s.focus_idx < 10,
                    "an out-of-range index must normalize into range (got {})",
                    s.focus_idx
                );
            }
        }
    }

    /// A window's stops are contained: a back step from the window's first
    /// stop wraps to the window's last, not to the main app's last stop. The
    /// main app and the window are separate contexts; the ring never crosses
    /// from one to the other on a tab.
    #[test]
    fn the_ring_is_contained_to_a_window() {
        // main stops [0, 1, 2], window stops [3, 4, 5] (handle 10000).
        // The ring on the window's first stop (3).
        let mut s = surf_ctx(3, 3, 3);
        step_focus(&mut s, true);
        assert_eq!(
            s.focus_idx, 5,
            "a back step from the window's first stop wraps to the window's last"
        );
        // A forward step from the window's last wraps to the window's first,
        // not to a main stop.
        let mut s = surf_ctx(3, 3, 5);
        step_focus(&mut s, false);
        assert_eq!(
            s.focus_idx, 3,
            "a forward step from the window's last wraps to the window's first"
        );
        // The main app is likewise contained: a forward step from its last
        // stop wraps to its first, not into the window.
        let mut s = surf_ctx(3, 3, 2);
        step_focus(&mut s, false);
        assert_eq!(
            s.focus_idx, 0,
            "a forward step from the main app's last wraps to the main app's first"
        );
    }

    /// A dialog's stops trap the ring: a dialog present in the list wins over
    /// the focused stop's context, so a tab wraps within the dialog even when
    /// the ring was last on a main-app stop (the one that opened it).
    #[test]
    fn the_ring_is_contained_to_a_dialog() {
        // main stops [0, 1], dialog stops [2, 3] (id 10). The ring on a main
        // stop (0) — but the dialog is open, so the trap engages.
        let mut s = Surface {
            focus_idx: 0,
            targets: vec![
                FocusTarget {
                    id: 0,
                    is_input: false,
                    is_tile: false,
                    is_link: false,
                    is_picker: false,
                    owner: 0,
                    context: StopContext::Main,
                    cursor: WCursor::Default,
                },
                FocusTarget {
                    id: 1,
                    is_input: false,
                    is_tile: false,
                    is_link: false,
                    is_picker: false,
                    owner: 0,
                    context: StopContext::Main,
                    cursor: WCursor::Default,
                },
                FocusTarget {
                    id: 2,
                    is_input: false,
                    is_tile: false,
                    is_link: false,
                    is_picker: false,
                    owner: 0,
                    context: StopContext::Dialog(10),
                    cursor: WCursor::Default,
                },
                FocusTarget {
                    id: 3,
                    is_input: false,
                    is_tile: false,
                    is_link: false,
                    is_picker: false,
                    owner: 0,
                    context: StopContext::Dialog(10),
                    cursor: WCursor::Default,
                },
            ],
            ..Surface::default()
        };
        // The dialog is present: the ring enters it (its first stop), not the
        // main app's next.
        step_focus(&mut s, false);
        assert_eq!(
            s.focus_idx, 2,
            "with a dialog open, a forward step enters the dialog's first stop"
        );
        // And it wraps within the dialog: from the dialog's last back to its
        // first, never to the main app.
        let mut s = Surface {
            focus_idx: 3,
            targets: s.targets.clone(),
            ..Surface::default()
        };
        step_focus(&mut s, true);
        assert_eq!(
            s.focus_idx, 2,
            "a back step from the dialog's last wraps to the dialog's first"
        );
    }

    /// A window's grip sits one cell short of the window's bottom-right corner
    /// (the border corner), so without the hit-rect extension a press on the
    /// corner hits the window root, not the grip, and a corner drag would not
    /// resize. The extension makes the corner hit the grip; a cell outside the
    /// window still hits nothing, and the nudge (the grip's rect top-left) is
    /// unchanged.
    #[test]
    fn a_press_on_the_window_corner_hits_the_grip() {
        // A 10x6-cell window (a positioned, bordered column) with a grip (a
        // positioned resize row) at its content's bottom-right. The grip's
        // large `x`/`y` clamp it to the content's bottom-right, one cell short
        // of the window's corner.
        let grip = Tree::Row(
            Some(2),
            WAlign::Center,
            ContainerStyle {
                positioned: true,
                x: 1000,
                y: 1000,
                w: 14,
                h: 14,
                cursor: WCursor::Resize,
                ..ContainerStyle::default()
            },
            Vec::new(),
        );
        let window = Tree::Column(
            Some(1),
            WAlign::Start,
            ContainerStyle {
                positioned: true,
                w: 80, // 10 cells
                h: 96, // 6 cells
                ..ContainerStyle::default()
            },
            vec![grip],
        );
        let terminal = Rect::new(0, 0, 40, 20);
        let root = root_area(&window, terminal, false);
        let (cx, cy) = (root.x + root.width - 1, root.y + root.height - 1);
        // The corner cell hits the grip (the extension), not the window root.
        let hit =
            hit_test(&window, cx, cy, terminal, false, &[]).expect("the corner hits the grip");
        assert_eq!(
            hit.0, 2,
            "the corner cell hits the grip, not the window root"
        );
        // A cell in the app area but outside the window hits nothing.
        assert!(
            hit_test(&window, 0, cy, terminal, false, &[]).is_none(),
            "a cell outside the window hits nothing"
        );
        // The keyboard nudge presses the grip's rect top-left: the extension is
        // at the bottom-right, so the top-left is the grip's own cell (one cell
        // in from the corner), not the corner.
        let (_, rect) = target_rect(&window, 2, terminal, false, &[]).expect("the grip has a rect");
        assert_eq!(
            (rect.x, rect.y),
            (root.x + root.width - 2, root.y + root.height - 2),
            "the nudge presses the grip's own top-left, unchanged by the extension"
        );
    }

    /// A second click on the same node, within 500 ms, on the same cell is a
    /// double-activation; anything else is not.
    #[test]
    fn the_double_click_rule_is_same_node_within_window_on_same_cell() {
        // Within the window, same node, same cell: a double-click.
        assert!(is_double_click(Some((7, 1000, 3, 4)), 7, 1499, 3, 4));
        // Exactly 500 ms is past the window.
        assert!(!is_double_click(Some((7, 1000, 3, 4)), 7, 1500, 3, 4));
        // A different node, or a different cell: not one.
        assert!(!is_double_click(Some((7, 1000, 3, 4)), 8, 1499, 3, 4));
        assert!(!is_double_click(Some((7, 1000, 3, 4)), 7, 1499, 3, 5));
        // The first click (no previous): not one.
        assert!(!is_double_click(None, 7, 1499, 3, 4));
        // A clock that stepped back is not one.
        assert!(!is_double_click(Some((7, 1000, 3, 4)), 7, 900, 3, 4));
    }

    /// `reset_diff_options` clears a live image's `Skip` on the cells it
    /// covers: a panel drawn over the image emits (its border and background
    /// overdraw the raster), while a footprint cell outside the panel keeps
    /// its `Skip` (the image shows there).
    #[test]
    fn reset_diff_options_clears_only_the_panel() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 20, 20));
        // A sixel footprint: a block of `Skip` cells (as `sixel::render`
        // marks them).
        for y in 3..17 {
            for x in 3..17 {
                buf.cell_mut((x, y))
                    .unwrap()
                    .set_diff_option(CellDiffOption::Skip);
            }
        }
        // A panel over the middle of it.
        reset_diff_options(&mut buf, Rect::new(8, 8, 4, 4));
        // The panel's cells are `None` (they emit over the image).
        for y in 8..12 {
            for x in 8..12 {
                assert_eq!(buf.cell((x, y)).unwrap().diff_option, CellDiffOption::None);
            }
        }
        // A footprint cell outside the panel keeps its `Skip`.
        assert_eq!(buf.cell((3, 3)).unwrap().diff_option, CellDiffOption::Skip);
    }

    /// The dialog's panel emits over a live image behind it. A sixel (or
    /// protocol raster) marks its footprint `Skip` so the buffer never writes
    /// over the raster; the panel must clear that, or its border would not be
    /// written and the image would show through.
    #[test]
    fn dialog_panel_emits_over_an_image_behind_it() {
        let mut terminal = Terminal::new(TestBackend::new(60, 30)).expect("a test terminal");
        terminal
            .draw(|f| {
                let area = f.area();
                let panel = dialog_panel_rect(WDirection::Column, &[], area, false, false);
                // An image exactly behind the panel: `Skip` on its footprint.
                for y in panel.top()..panel.bottom() {
                    for x in panel.left()..panel.right() {
                        f.buffer_mut()
                            .cell_mut((x, y))
                            .unwrap()
                            .set_diff_option(CellDiffOption::Skip);
                    }
                }
                let dialog = Tree::Dialog(Some(1), WDirection::Column, WAlign::Center, vec![]);
                render_dialog(
                    f,
                    &dialog,
                    area,
                    None,
                    false,
                    false,
                    &[],
                    &mut ImageState::default(),
                    &mut None,
                );
                // The panel's top-left border cell must emit (not `Skip`): the
                // border overdraws the image behind it.
                assert_eq!(
                    f.buffer_mut().cell((panel.x, panel.y)).unwrap().diff_option,
                    CellDiffOption::None,
                    "the panel's border must emit over the image behind it"
                );
            })
            .expect("draw");
    }
}
