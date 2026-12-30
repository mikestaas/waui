# waui

### WebAssembly User Interface types

A WIT world for UI components. The component owns all UI state and logic; it
exports its widget tree, and any host renders it. Adding a host requires no
component changes.

> **Slop warning:** this code was written by Qwen 3.8 27B (LM Studio) running in OpenCode on macOS. It had web search, a browser, and shell access while doing it. Read it before shipping.

## The contract (`wit/`, package `waui:ui`)

- **`widget` interface** — a minimal, renderer-agnostic widget tree: `text`,
  `button`, `input`, `image`, `link`, and `container` (row/column) records,
  a `node` variant, a semantic `style` (a color and a size token), and a
  `mutation` variant (`changed`, `removed`). The tree crosses the ABI as a
  flat, pre-ordered node list; the rules for the list, node identity, and
  the diff are documented in [`widget.wit`](wit/widget.wit).
- **`app` world** — the one component/host protocol: the component exports
  `view` (the current tree) and `changes` (the diff), and the host calls
  `on-click`, `on-text`, `on-input-submit`, `on-tick`, the pointer channels
  (`on-pointer-down`, `on-pointer-move`, `on-pointer-up`), and `on-key`; the
  component imports
  `now` (a clock), `schedule` (a refresh request), and `viewport` (the host's
  size). The multi-component functions are for a component that runs *other*
  components — a window manager: the component imports `list-entries` (the
  host's registry: each entry is a `name` and a `data`, a JSON object of
  host-defined metadata, in the wasi:filesystem `readdir` shape), `open-entry`
  (an open by name, its `open-at`), and `close-entry`, and the host calls
  `on-double-click` and `on-window-close`. A host that cannot run other
  components returns an empty registry and an error; a component that manages
  no windows ignores the windowing events, and a component that cannot parse
  an entry's `data` renders the name only. The protocol rules are documented
  in [`app.wit`](wit/app.wit). Hosts may ignore parts of the contract (host-cli
  ignores `style`, `align`, `changes`, `schedule`, and the windowing
  functions); components cannot, because the node layout is part of the ABI.

**Authoring.** Component authors write a nested tree and project it onto the
flat list. Rust uses the [`component-ui`](crates/component-ui/) crate;
AssemblyScript uses [`assembly/ui/tree`](assembly/ui/tree.ts), documented in
[`assembly/README.md`](assembly/README.md).

## Layout

| path                     | what it is                                                                                          |
| ------------------------ | --------------------------------------------------------------------------------------------------- |
| `wit/`                   | the WIT contract (`widget` + `app`)                                                                 |
| `registry.json`          | the desktop's entry registry (the nine demos, three languages): the hosts' `--registry` file, the web build's manifest, and the round-trip test's input; each entry's `data` carries the icon (in the demo's source tree), the label, and the window's default size |
| `crates/host-shared`     | wasmtime host core: the bindings, the list→tree rebuild, the retained tree diffs apply against; the registry manifest parser (both targets), and the browser's asset decode (wasm) |
| `crates/host-iced`       | windowed host (iced): a real text input; style → palette colors + point sizes; image → iced's `svg` (the file natively, the page's asset bytes in the browser); applies diffs, skips rebuild on empty diff; `--entry <name=path>` registers an entry, `--registry <manifest.json>` reads them from a file (the desktop's is `registry.json`) — a non-empty registry lets it run multi-component apps: `cursor: pointer` containers are double-clickable tiles, and an opened entry runs in its own store, seated in the launching component's content slot (it draws the window's chrome and geometry); keys no focused widget consumed emit `on-key` (tab and shift+tab move the focus ring instead, except a tab held with control, and enter/space activate the focused stop); `--click <id>`, `--double-click <id>`, `--close <handle>`, and `--key <name>` inject those events, `--dump <file>` renders a headless PNG, `--now <base> <step>` fakes the clock (test-only) |
| `crates/host-tui`        | terminal host (ratatui): real layout, framed buttons, an editable input, a host-local focus ring; style → ANSI colors + weight; image → ratatui-image (sixel/kitty/iterm2 in a supporting terminal, halfblocks otherwise); the browser renders sixel (the page's xterm.js image addon draws it) with `icy_sixel`, the crate's own encoder — ratatui-image does not compile for wasm, its encoder does; the `--dump` frame uses the vendored halfblocks encoder in both builds (a dump must not emit a terminal graphics protocol); `--entry <name=path>` registers an entry, `--registry <manifest.json>` reads them from a file (the desktop's is `registry.json`) — a non-empty registry makes it a multi-window host: framed double-clickable tiles, and framed overlapping windows (the component draws the title bar and close; Tab/Shift+Tab move the focus ring, Esc closes the frontmost, and the control+alt+tab chords cycle the windows' z-order); the mouse drives the component's pointer channels (a title-bar drag moves a window, a click on the close marker closes it), and arrows nudge a window from its title bar or resize it from the grip (shift+arrow does the larger step); `--click <id>`, `--double-click <id>`, `--close <handle>`, and `--key <name>` inject those events (Enter on a tile synthesizes a double-click), `--dump` prints one frame, `--width <n>` sizes the dump buffer, `--now <base> <step>` fakes the clock (test-only) |
| `crates/host-cli`        | terminal host, ASCII tree, clicks and text lines via stdin; ignores `style`, `align`, the diff channel, and `schedule` |
| `web/`                   | web host: one self-contained HTML page per component (`glue.js` + `app.js` + base64 wasm), or a page that fetches the `.wasm` file when `--url` is passed, or one selected by `?demo=`/`?producer=` when `--url-params` is passed (the site's index, `make site`); the `demo-desktop` pages (the same pair, with the entry registry) run the windowing side, one per producer; `expect.mjs` holds the expected views, shared with the selftest and the browser suite; the `tui/` and `iced/` subdirectories are the two wasmtime hosts in the browser (the host as wasm on the Pulley interpreter: `index.html` the page, `selftest.mjs` the byte-parity gate; the iced page's canvas and the tui page's terminal fill the viewport, the tui page focusing its terminal on load so keys reach the host without a click) |
| `e2e/`                   | the Playwright browser suite: the site's index page — the nine demos, each walking its states, in a 360x340 viewport (the iced window size), and the desktop (the `demo-desktop` component in its three source languages, the index page's default demo) — and the two browser host pages (their nine demos, and the desktop, whose window opens from a double-clicked tile), in chromium; the screenshot goldens are CI-only, the pixel-level producer parity runs everywhere |
| `crates/demo-counter`    | the counter: only the readout depends on state, so a click reports one mutation; it never requests a refresh (the host never wakes it) |
| `crates/demo-stopwatch`  | the stopwatch: polls `now()` and requests a 16ms refresh while running; a running wake reports one mutation |
| `crates/demo-todo`       | the todo list: the structural demo — the diff's add, remove, and re-parent through a real component; the footer's input takes typed text, and "add" uses it (a preset label when it is empty) |
| `crates/demo-desktop`    | the desktop: the icon grid (built from the host's entry registry), the menu bar, and the set of open windows (the control+alt+tab chords cycle their z-order; shift reverses) — the multi-component host's component, on the windowing side of the `app` world |
| `assembly/`              | the same four demos in AssemblyScript: hand-rolled ABI (`abi/`), object tree layer (`ui/`)         |
| `wat/`                   | the same four demos in hand-rolled WAT: the WASM GC holds the state, the canonical ABI is written by hand, one self-contained file per demo |

The three wasmtime hosts load the same component file. The web host runs the
*pre-lift* core module instead (browsers instantiate core wasm, not components)
through a hand-rolled JS layer over the same ABI.

## Screenshots

Each demo, on each host, in each of the three source languages.

### Web

| Rust | AssemblyScript | WAT |
| :---: | :---: | :---: |
| <img src="e2e/screenshots/visual.spec.mjs/counter-1-chromium.png" width="180" alt="counter"> | <img src="e2e/screenshots/visual.spec.mjs/counter-as-1-chromium.png" width="180" alt="counter"> | <img src="e2e/screenshots/visual.spec.mjs/counter-wat-1-chromium.png" width="180" alt="counter"> |
| <img src="e2e/screenshots/visual.spec.mjs/stopwatch-running-chromium.png" width="180" alt="stopwatch"> | <img src="e2e/screenshots/visual.spec.mjs/stopwatch-as-running-chromium.png" width="180" alt="stopwatch"> | <img src="e2e/screenshots/visual.spec.mjs/stopwatch-wat-running-chromium.png" width="180" alt="stopwatch"> |
| <img src="e2e/screenshots/visual.spec.mjs/todo-added-chromium.png" width="180" alt="todo"> | <img src="e2e/screenshots/visual.spec.mjs/todo-as-added-chromium.png" width="180" alt="todo"> | <img src="e2e/screenshots/visual.spec.mjs/todo-wat-added-chromium.png" width="180" alt="todo"> |

### Iced

| Rust | AssemblyScript | WAT |
| :---: | :---: | :---: |
| <img src="crates/host-iced/tests/goldens/counter-1.png" width="180" alt="counter"> | <img src="crates/host-iced/tests/goldens/counter-1-as.png" width="180" alt="counter"> | <img src="crates/host-iced/tests/goldens/counter-1-wat.png" width="180" alt="counter"> |
| <img src="crates/host-iced/tests/goldens/stopwatch-running.png" width="180" alt="stopwatch"> | <img src="crates/host-iced/tests/goldens/stopwatch-running-as.png" width="180" alt="stopwatch"> | <img src="crates/host-iced/tests/goldens/stopwatch-running-wat.png" width="180" alt="stopwatch"> |
| <img src="crates/host-iced/tests/goldens/todo-added.png" width="180" alt="todo"> | <img src="crates/host-iced/tests/goldens/todo-added-as.png" width="180" alt="todo"> | <img src="crates/host-iced/tests/goldens/todo-added-wat.png" width="180" alt="todo"> |

### TUI

| Rust | AssemblyScript | WAT |
| :---: | :---: | :---: |
| <img src="docs/screenshots/counter-tui.png" width="360" alt="counter"> | <img src="docs/screenshots/counter-tui-as.png" width="360" alt="counter"> | <img src="docs/screenshots/counter-tui-wat.png" width="360" alt="counter"> |
| <img src="docs/screenshots/stopwatch-tui.png" width="360" alt="stopwatch"> | <img src="docs/screenshots/stopwatch-tui-as.png" width="360" alt="stopwatch"> | <img src="docs/screenshots/stopwatch-tui-wat.png" width="360" alt="stopwatch"> |
| <img src="docs/screenshots/todo-tui.png" width="360" alt="todo"> | <img src="docs/screenshots/todo-tui-as.png" width="360" alt="todo"> | <img src="docs/screenshots/todo-tui-wat.png" width="360" alt="todo"> |

## Quick start

Prerequisites: stable Rust with the `wasm32-unknown-unknown` target
(`rustup target add wasm32-unknown-unknown`), `wasm-tools` on the PATH,
Node.js with `npm install` run (AS demos), and wabt (AS builds).

```sh
make components           # build the demos, lift them into target/components/
make run-cli              # counter, ASCII terminal host
make run-tui              # counter, TUI host
make run-iced             # counter, window
make run-stop-tui         # stopwatch, TUI host
make run-stop-iced        # stopwatch, window
make run-todo-cli         # todo, ASCII terminal host
make run-todo-tui         # todo, TUI host
make run-todo-iced        # todo, window
make run-desktop-tui      # desktop, TUI host (framed tiles, windows)
make run-desktop-iced     # desktop, window (floating panels)
make web                  # self-contained HTML pages in target/web/
make site                 # the demo site in target/site/ (GitHub Pages)
make web-test             # headless (Node) check of the web host's ABI layer
make e2e                  # the Playwright browser suite (needs `npx playwright install chromium`)
make goldens              # dispatch CI to regenerate the goldens on the runner; the run commits them
make test                 # cargo test, all crates
make fmt                  # format all sources (rustfmt + prettier)
make hooks                # point git at .githooks (the pre-commit gate)

make components-as      # build the AS demos, lift them
make run-tui-as         # counter from the AS component
make run-todo-tui-as    # todo from the AS component
make run-desktop-tui-as # desktop from the AS component
make web-as             # HTML pages for the AS components
make web-test-as        # the web selftest against the AS modules
make ui-test            # the tree layer's structural diff, run via Node

make components-wat     # build the WAT demos, lift them
make run-tui-wat        # counter from the WAT component
make run-todo-tui-wat   # todo from the WAT component
make run-desktop-tui-wat # desktop from the WAT component
make web-wat            # HTML pages for the WAT components
make web-test-wat       # the web selftest against the WAT modules
```

`make web` inlines the wasm module as base64 into one HTML file per component;
it runs from disk with no server and no network.

## GitHub Pages

`make site` assembles the demo site in `target/site/`: one index page, the
twelve `.wasm` modules it fetches, the nine icons (the demos' own files,
copied to the site's root `icons/` set), and the two browser host pages —
`target/site/tui/` (the tui host, its xterm.js page, and the host module)
and `target/site/iced/` (the iced host, its canvas page, and the host
module) — with the twelve precompiled pulley32 artifacts they fetch (the
shared `target/site/components/` directory: the artifacts are
host-independent) and the desktop's `registry.json` at the root (one copy).
The index page takes `?demo=` and `?producer=` —
`counter|stopwatch|todo|desktop` and `rust|as|wat`, as on the iced and tui
host pages — the default demo the desktop: the `demo-desktop` component in
the selected source language, its windows embedding the demo *components*,
rendered in place. The other demos run standalone, as their self-contained
`make web` pages do. Each host page runs the desktop and the nine demos,
fetched by `?demo=` and `?producer=` (the precompiled pulley32 artifacts:
the browser has no JIT, so it only interprets). The desktop page fetches
the manifest, the icons, and the nine entry artifacts and hands them to the
host — the browser has no filesystem — the manifest and the icons up front
(the grid's first frame carries its icons), the artifacts in the background:
the host adds each as its fetch resolves, so a double-clicked tile opens
its window once the fetch has landed, and one that lands before it does
fails until the next. The iced page's canvas and the tui page's terminal
fill the viewport. Everything on the site fetches (the index page its
`.wasm` file, the host pages their artifacts), so the site needs a server
(GitHub Pages, or `python3 -m http.server`). It is deployed to GitHub Pages
by `.github/workflows/site.yml` on every push to main. Enabling it needs one
manual step: repository Settings → Pages → Source: *GitHub Actions*.

## Tests

- `cargo test`: `component-ui` unit tests (lowering pre-order and parent
  links), `host-shared` tests (diff application: in-place replace, subtree
  removal, re-parenting, insertion, id-less skip), and the round-trip test
  (`crates/host-cli/tests/roundtrip.rs`), which drives the counter, the
  stopwatch, and the todo through the same wasmtime host code the real hosts
  use and asserts on the node content, the style, the diff channel (the
  todo's is structural: add, remove, re-parent), the text event (the todo's
  input), and the refresh request (`schedule`). It runs against the Rust
  component, as `*_as` against the AssemblyScript one (skipped when
  `node_modules` is missing), and as `*_wat` against the hand-rolled WAT one
  (skipped when `wasm-tools` is missing). The desktop's round-trip
  (`crates/demo-desktop/tests/roundtrip.rs`) covers the windowing side of
  the same host: the nine-entry registry into its grid, the open/close
  round-trip (a double-click opens a window by the entry's name and default
  size, a close drops it, the count follows), and the not-found path —
  against all three producers, with the same skips.
- The hosts' headless render checks, also under `cargo test`: `host-tui`
  `tests/dump.rs` runs the binary with `--dump` (one frame into ratatui's
  test backend) and asserts on the layout, the semantic colors, and the
  focus ring; `host-iced` `tests/dump.rs` runs it with `--dump` (one frame
  through iced's software `tiny-skia` renderer into a PNG) and asserts on the
  background, the button chrome, the semantic colors, and the centered
  layout. Each also runs the desktop scenario against `demo-desktop` (a
  `--double-click` opens a window, a second cascades, a `--close` drops one):
  the tui frame's windows and its icons as halfblock pixels, and the iced frame's panel chrome and icons on the desktop's
  larger canvas. Each runs against the Rust component, as `*_as` the
  AssemblyScript one (skipped when `node_modules` is missing), and as `*_wat`
  the WAT one (skipped when `wasm-tools` is missing). The iced render is
  headless — no window, display, or GPU — so it runs in CI.
- The dumps' goldens, the visual regression layer: each scenario's whole
  frame — the tui's text (with the SGR codes) and the iced's PNG — is
  byte-exact against `crates/host-{tui,iced}/tests/goldens/`, shared by the
  three producers (they must render identically, so the shared golden is
  also the parity check). The scenarios are the counter, the running
  stopwatch, the todo after an add, and the desktop (one window, two, and
  after a close). The tui frame is text, so its goldens are
  platform-stable. The iced render is bundled-font software rasterization:
  the dump prunes the font database to the bundled fonts (Fira Sans plus a
  small symbol font covering the glyphs Fira lacks), so the iced goldens
  are platform-stable too. The stopwatch's running state reads the clock,
  so it runs on a fake one that advances (`--now <base> <step>`). A
  mismatch writes the actual frame next to the golden (`.actual`).
  `UPDATE_GOLDENS=1 cargo test` regenerates the goldens; the cargo ones
  are platform-stable, so any machine's render matches. The e2e
  screenshots are chromium-rendered and platform-specific, so they must
  render on the runner — the workflow's `update_snapshots` input (or
  `make goldens`, the dispatch) regenerates them on the CI platform (and
  the cargo goldens with them) and commits the changed ones to the branch.
- `make web-test` (and `-as`, `-wat`): the same assertions from Node, against
  the core modules, through the same `glue.js` the browser page uses: the
  views, the mutations, the text events, and the pointer and key channels
  (no-ops for a plain demo).
- `make host-tui-wasm-test` and `make host-iced-wasm-test`: the byte-parity
  gate for the two browser hosts, from Node: the wasm host's `dump` — the
  tui's text frame, the iced's PNG — must be byte-identical to the native
  host's `--dump`, per demo, the component on the Pulley interpreter against
  Cranelift. The scenarios mirror the native golden tests, plus the desktop
  (the registry, the icons, and the nine entry components handed over as
  text, the browser's only source for them; a double-clicked tile opens a
  window, as the live page does once its background fetch has landed).
- `make ui-test`: the tree layer's diff channel, as a standalone module run
  via Node: the structural cases (add, remove, re-parent) plus the bootstrap,
  id-less, and input rules — the AS twin of the `component-ui` unit tests.
- `make e2e`: the Playwright browser suite (chromium) against the built
  site: the site's index page — the nine demos and the desktop (the
  `demo-desktop` component in its three source languages), by `?demo=` and
  `?producer=` — in a real browser: the rendered DOM against the same
  expectations as the web selftest (`web/expect.mjs`), the computed styles,
  the in-place-vs-rebuild behavior, and the window management (open, raise,
  switch, drag, resize, close) — plus the two browser host pages
  (`browser-hosts.spec.mjs`): their nine demos, and the desktop, whose
  window opens from a double-clicked tile (the tui's by its menu bar's
  window count, the iced's by the pixels the window draws where the
  background was).
  Screenshot goldens compare in CI only (font rendering is
  platform-specific): each demo's states — the counter at 0, 1, and -3, the
  stopwatch paused and running, the todo seeded and after an add — in a
  360x340 viewport (the iced window size), plus the desktop at 1280x720.
  The parity spec (`e2e/parity.spec.mjs`) asserts the pixel-level twin of
  the DOM parity: the three producers of each demo render each state
  identically, and the three desktops do the same (the grid, the window
  count, and the open windows) — within one browser, so it runs locally and
  in CI. Locally a one-time `npx playwright install chromium` is needed.
- `make fmt-check`: all sources are formatter-clean (`cargo fmt --check`
  for the Rust crates, prettier for the assembly/ and web/ trees). A
  pre-commit hook runs it on every commit (`make hooks` installs it);
  `make fmt` writes the formatting.

## TODO

In priority order: regressions, interaction bugs, host polish, windowing,
the site chrome, the demos, and the contract gaps.

- [x] The resize grip is gone on the iced and web hosts' sub-app windows.
  The component's grip node is unchanged; the regression is host-side.
- [x] The main app's tab stops are lost after focus moves to a window.
- [x] q quits the tui host. On the web build it clears the terminal and
  blanks the page; make it a no-op there.
- [x] Enter on the todo input adds an entry. No host forwards an input's
  enter, and the contract has no input-submit event.
- [x] The web host's focus ring is janky while tabbing.
- [x] Remove the badge from the web index and the tui host's web page, and
  all references to it.
- [x] The iced host's canvas is a tab stop on its web page; it should not be.
- [x] The tui host draws a box around a window's close marker. It is a
  close, not a tile.
- [x] A line under the title bar on the tui host's sub-app windows.
- [x] A space between the window icon and title on the tui host. The tui's
  default gap is 0; the web and iced hosts use 8.
- [x] The tui host's hint line is a key legend. It is an app concern, not
  the host's.
- [x] An accented background on the focused window's title bar. The
  frontmost window is the focused one; demo-desktop can accent its bar.
- [x] Move and resize sub-app windows on the tui host. The host synthesizes
  pointer events from its own mouse and keyboard; a title-bar drag moves a
  window, and arrows nudge it (or resize it on the grip).
- [x] A host-name import on the app world. The title line needs it; a
  component cannot know its host.
- [x] A shared title line on every demo: waui, a combined label naming the
  host, the demo, and the producer, and the GitHub link.
- [x] A modal dialog widget in the contract, rendered by every host.
- [x] A select / picker widget in the contract, rendered by every host.
- [x] A demo switcher in the title line, on the picker widget.
- [x] A help menu in the title line, on the dialog widget.
- [x] The web host's resize grip shows the default arrow. `cursor: resize`
  is not a valid CSS keyword, so the declaration is dropped. Map the
  `resize` token to `nwse-resize`.
- [x] The help trigger does nothing on the iced and tui hosts (an id'd
  text node is display-only there) and is not a tab stop on the web host.
  Make it an id'd container with a pointer cursor — the close-marker
  pattern — so it is a click target and a tab stop on every host.
- [x] Tab stops should be contained to their context: a focused window
  wraps from the grip back to the title bar, and a dialog's content does
  the same, instead of falling through to the main app.
- [x] Selecting a tile on the desktop sets the current tab stop; tabbing
  moves the ring to the next focusable.
- [x] Returning to the desktop from an app or a dialog, the tab stop
  continues from where it was (the opener).
- [x] A click in a window's content should bring the window to the front.
  The web and iced hosts route the press to the panel only; they should
  also report it to the main app with the handle's id (the desktop raises
  on any press of its window). The tui host already switches the active
  window on a press.
- [x] The tui host's picker does not show its options when triggered: the
  widget renders only the selected label (arrow keys step the selection;
  the options are never drawn).
- [x] When the title bar or the close marker is tabbed to, it should
  indicate focus: the web host's title bar is not a tab stop, the tui
  grip has no border to ring, and the iced host does not stop on grab
  or resize containers.
- [x] The resize handle's hit area on the tui host's windows should
  include the bottom corner.
- [x] On the tui host, clicking a link or double-clicking a tile should
  activate it: every interactable element should have sensible pointer
  behaviour.
- [x] Esc on the tui host exits the app when no windows are open. Make it
  a no-op on every host: Esc is an app key (the desktop closes the
  frontmost window), not a host key.
- [x] The help dialog's content should render a background box so the text
  is legible. The web host is a 60% backdrop with no panel and the tui
  host's panel is transparent; the iced host already has one.
- [x] The resize handle's hatch should run NE/SW, perpendicular to the
  `nwse-resize` cursor: a 90° rotation (the web host's 45deg gradient
  becomes 135deg; the iced host's grip marker matches).
- [x] Every host should show a plain dim "loading" text before the first
  frame, removed on the first frame. The web and iced pages are blank
  today; the tui page shows only xterm's blinking cursor.
- [x] On the iced host, a window's title-bar background is not clipped by
  the window's border radius: the host clips overflowing content to a
  rectangle.
- [x] There should be less padding to the left of a window's title-bar
  icon (the demo's 8px spacer).
- [x] There should be no gap between a window's title bar and its content
  (the window column inherits the host's default gap on the web and iced
  hosts).
- [x] Remove the title / hint line from the tui host: the app now draws
  the common title line, and the host's "waui (tui)" duplicates it. The
  arrow-keys doc moves to the desktop's help dialog.
- [x] The GitHub link in the title line should be on the far right (it is
  the second child).
- [x] The host and the producer in the title line should have an indicator
  of what they refer to (two bare dim words).
- [x] The demo switcher should be a link to a dialog with pickers for
  host, source language, and demo (including desktop); applying one
  reloads the window. The switcher is web-host only — the demo reads its
  host via `host-name` — and is hidden on the native hosts.
- [x] There should be no UI hints in the desktop's title line — the key
  legend belongs in the help dialog.
- [x] The stopwatch demo's poll interval should be ~16ms (it is 16ms in
  all three producers).
- [x] The stopwatch goldens should all show the same time: standardize on
  1000 ms (the cargo goldens read 100 ms; the e2e screenshots already
  read 1000 ms).
- [x] **Embedded signal.** A component running in a window has no signal
  that it is embedded, so sub-apps draw the common title bar under the
  window's own. A new app-world import; ripples to every host and all
  three demo languages.
- [x] **Host navigate.** The switcher dialog's host and source-language
  pickers need a navigate capability on the app world: the web host
  reloads the page with new `?demo=` / `?producer=` params; the native
  hosts have no page, and the switcher is hidden there.
- [x] the title bar should be across the top of the screen on all (non-embedded) demos - the main content should remain centered
- [x] demo switcher trigger should say something like “switch demo”
- [x] demo switcher should appear on all demos with a title bar
- [x] demo switcher should appear on the iced and tui web versions
- [x] demo switcher should be triggered by enter key
- [x] demo switcher dialog should have a title
- [x] demo switcher dialog pickers should have labels
- [x] arrow keys should move / resize windows when the grip is focussed on web / iced
- [x] help dialog doesn’t trigger on iced
- [x] **Component-directed focus.** The host owns focus (arrow keys, the
  mouse); a component can direct the ring: `view` returns a `focus` id (the
  node to focus, or none) alongside the tree, and the host moves its keyboard
  ring there (a change in the id re-seats the ring; the host still owns
  user-driven focus). The counter directs it to its `+` button.
- [x] **Grid layout.** A container's `direction` is `row`, `column`, or
  `grid`; a grid places its children on two axes at once, `columns` tracks
  per row. The desktop's 3×3 app grid is one.
- [x] todos items and their buttons should be layed out in a grid
- [x] single-page demos shouldn't have padding around the title bar / main contents
- [x] single-page demos' title bar contents should stretch to fill the full width
- [x] the subtle text in the title bar is unreadable in the dark theme on the desktop demo - perhaps an a11y audit on the theme contrast
- [ ] the line on the title bar in tui should be under the contents not above them
- [ ] demo switcher should have a CTA button to apply the selections, not just switch on individual picker selection
- [x] demo switcher pickers and their labels should be arranged in a grid
- [x] dialogs should have a space between content and action buttons
- [x] dialob background in iced is transparent - it should match web
- [x] perhaps dialogs should have an [x] button top right rather than a [close] button - thoughts?
- [x] in tui the borders on the dialog don't draw over the sixels that should be behind them
- [x] shift+arrow doesn't do the larger move / resize on tui
- [x] demo switcher isn't actionable on single-page tui demos
- [ ] demo switcher and help "buttons" on tui should probably have link appearance - making them actionable based on cursor style is a smell perhaps button could have a subtle / link appearance - or link could have onclick as well as (optional) href?
- [ ] the makefile is getting unweildy - perhaps a local crate / cargo binary could do the grunt-work. also some kind of interactive menu would be nice - it's hard to remember all the targets
- [ ] test expectations should probably be JSON rather than "node strings"
- [ ] **Sibling size ratios.** `align` places children on both axes, and a
  child's `stretch` fills the space the container gives it (filling siblings
  share it equally), but the contract has no per-child weight; a host that
  weights siblings differently is applying its own layout, not the contract's.
- [ ] **Images, as a WIT `resource`.** The contract's `image` node carries a
  `src`: a path the host resolves to a file natively, or a key into the
  page's assets in the browser. A component that supplies the image's bytes
  over the ABI — a `resource` — is not implemented. Substantial ABI work,
  worst on the hand-rolled AS side.

## Known limitations

- **Rust heap fragmentation under text input.** Each `on-text` and `changes`
  round-trip allocates short-lived buffers of varying size, which fragment
  the Rust heap (dlmalloc). The Rust web todo demo traps after a few adds.
  The AssemblyScript and WAT demos are immune: their string buffers come from
  a bump arena that resets on free (AssemblyScript) or from the WASM GC
  (WAT), and the result arena is a fixed region that resets on every post
  call. The selftest (the byte-parity gate) stays below the threshold, so it
  passes for all three.
