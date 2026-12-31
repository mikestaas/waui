// A stopwatch, in AssemblyScript — the same component as
// `crates/demo-stopwatch`, same `waui:ui/app` world. See `../README.md` for
// the AS tree layer, the build pipeline, and the memory layout.
//
// Exercises the world's import side: the component polls `now()` (a host
// clock) and renders elapsed time; it requests its own refresh —
// `schedule` at 16ms while running, 0 while paused — so the host wakes it
// only while running.
//
// Its diff is state-dependent: while running, the readout changes with the
// clock, so each `changes` reports it; while paused, it reports nothing.
// The readout and the button are the state-dependent nodes.
//
// The elapsed reading is sampled once, so one exported list never mixes two
// clock readings.
//
// The shared title line omits itself when the component runs inside a
// window (the world's `embedded`): the host's window title bar takes its
// place. The title line's switcher (page-host only) opens a dialog to
// navigate the host to a different host, demo, or producer.

import { cabi_post_changes, cabi_post_view, cabi_realloc } from '../abi/arena';
import {
  COLOR_ACCENT,
  COLOR_NEUTRAL,
  COLOR_POSITIVE,
  COLOR_WARNING,
  SIZE_LARGE,
  SIZE_MEDIUM,
  STRETCH_BOTH,
  STRETCH_MAIN,
} from '../abi/node';
import { embedded, hasPage, hostName, navigate, now, schedule } from '../abi/root';
import { readUtf8 } from '../abi/utf8';
import { DEMOS, HOSTS, PRODUCERS, dialog, trigger } from '../ui/switcher';
import { title_line } from '../ui/title';
import { Widget, button, diffOf, h, row, spacer, text, viewOf } from '../ui/tree';

// The canonical-ABI post functions and the on-text allocator (../abi/arena).
export { cabi_post_changes, cabi_post_view, cabi_realloc };

// Widget ids (the contract's identity convention). The shared title line is
// the row (6) and its repo link (5); the host/producer texts and the spacers
// are id-less.
const BOX = 1;
const READOUT = 2;
const BUTTON = 3;
const TITLE = 6;
const LINK = 5;

// This build's producer: the title line's `host: ... ({producer})` and the
// switcher's producer selection.
const PRODUCER = 'as';

/// The requested refresh period while running, in ms.
const REFRESH_PERIOD: i64 = 16;

// Host milliseconds of the start of the current run; 0 = not running (a
// host clock starts far above 0, so it doubles as the sentinel).
var start: i64 = 0;
/// Elapsed milliseconds at the last pause.
var frozen: i64 = 0;
var running: i32 = 0;

/// The two state-dependent nodes. Module globals, so they survive between
/// exports; the box is local to the call.
var readout = text('', COLOR_NEUTRAL, SIZE_LARGE).id(READOUT);
var control = button('start', COLOR_POSITIVE, SIZE_MEDIUM).id(BUTTON);
readout.reserve(24); // "18446744073709551615 ms" is 23 bytes

// The switcher dialog's open state.
var switcherOpen: i32 = 0;
// The switcher's host, producer, and demo selections (0-based). The host and
// producer are initialized once to the current host and producer; the demo
// starts on the current demo (stopwatch, the second of the four).
var switcherHost: i32 = 0;
var switcherProducer: i32 = 0;
var switcherDemo: i32 = 1;
var switcherInited: i32 = 0; // whether the selections are initialized

/// The elapsed milliseconds, as the component currently sees it.
function elapsed(): i64 {
  if (running != 0) {
    if (start == 0) return 0;
    const d = now() - start;
    return d < 0 ? 0 : d; // saturating
  }
  return frozen;
}

/// The readout takes the host's accent color while running; the button's
/// label and color name the action.
function apply(e: i64, r: i32): void {
  readout.label(`${e} ms`).style(r != 0 ? COLOR_ACCENT : COLOR_NEUTRAL, SIZE_LARGE);
  control
    .label(r != 0 ? 'pause' : 'start')
    .style(r != 0 ? COLOR_WARNING : COLOR_POSITIVE, SIZE_MEDIUM);
}

/// Initialize the switcher's host and producer selections once, to the current
/// host and producer (the demo selection is the static `switcherDemo`). The
/// host is constant for the session, so the first call wins.
function switcherInitedOnce(): void {
  if (switcherInited == 1) return;
  switcherInited = 1;
  const host = hostName();
  switcherHost = host == 'web' ? 0 : host == 'tui' ? 1 : host == 'iced' ? 2 : 0;
  switcherProducer = PRODUCER == 'rust' ? 0 : PRODUCER == 'as' ? 1 : 2;
}

/// The switcher dialog (id 30), with the current selections.
function switcherDialog(): Widget {
  switcherInitedOnce();
  return dialog(switcherHost, switcherProducer, switcherDemo);
}

/// The switcher dialog, as the root's trailing child: a list, so it splices in
/// nothing while closed.
function switcherKids(): Widget[] {
  if (switcherOpen == 1) {
    return [switcherDialog()];
  }
  return [];
}

/// The shared title line, the column's first child: omitted when the host
/// reports `embedded` (the window's title bar takes its place). The switcher
/// trigger (id 8) renders only on a host with a page (web, or iced/tui in the
/// browser); a native host has no page to navigate to.
function titleKids(): Widget[] {
  const kids: Widget[] = [];
  if (!embedded()) {
    const host = hostName();
    const extra: Widget[] = [];
    if (hasPage()) {
      extra.push(trigger());
    }
    // A stretch spacer: the link's trailing edge spans the bar's full width.
    extra.push(row([]).stretch(STRETCH_MAIN));
    kids.push(title_line(TITLE, host, 'stopwatch', PRODUCER, LINK, extra));
  }
  return kids;
}

/// The stopwatch's whole UI, nested: the shared title line (omitted when
/// embedded), a spacer, the stopwatch, and a spacer (the spacers center the
/// content under the bar). The structure is rebuilt, the readout and the
/// button are the persistent leaves.
function tree(e: i64, r: i32): Widget {
  apply(e, r);
  return (
    <column id={BOX} stretch={STRETCH_BOTH} gap={8}>
      {titleKids()}
      {spacer()}
      {readout}
      {control}
      {spacer()}
      {switcherKids()}
    </column>
  );
}

export function view(): i32 {
  return viewOf(tree(elapsed(), running));
}

export function changes(): i32 {
  return diffOf(tree(elapsed(), running));
}

export function onclick(id: i32): void {
  // → `on-click` after the export rename
  // The switcher: the trigger (8) opens its dialog, the dialog (its backdrop,
  // or the host's close mark) closes itself, the apply button (34) navigates
  // to the three current selections.
  if (id == 8) {
    switcherOpen = 1;
    return;
  }
  if (id == 30) {
    switcherOpen = 0;
    return;
  }
  if (id == 34) {
    navigate(HOSTS[switcherHost], DEMOS[switcherDemo], PRODUCERS[switcherProducer]);
    return;
  }
  if (id != BUTTON) return;
  const t = now();
  if (running != 0) {
    running = 0;
    if (start != 0) {
      const d = t - start;
      frozen = d < 0 ? 0 : d;
    }
  } else {
    start = t;
    running = 1;
  }
  schedule(running != 0 ? REFRESH_PERIOD : 0);
}

// → `on-tick` after the export rename.
export function ontick(): void {}

// → `on-text` after the export rename. The stopwatch has no input, so the
// buffer is unused; it is freed (../abi/arena).
export function ontext(_id: i32, _ptr: i32, _len: i32): void {
  cabi_realloc(_ptr, _len, 1, 0);
}

// → `on-input-submit` after the export rename. No input, so ignored.
export function oninputsubmit(_id: i32): void {}

// → `on-select` after the export rename. The switcher's pickers (host 31,
// producer 32, demo 33): update the tracked selection; the apply button (34)
// navigates.
export function onselect(id: i32, index: i32): void {
  if (id == 31) {
    switcherHost = index;
  } else if (id == 32) {
    switcherProducer = index;
  } else if (id == 33) {
    switcherDemo = index;
  } else {
    return;
  }
}

// → `on-double-click` after the export rename. A double-click on the switcher
// trigger (8) opens its dialog, as a single click does (the web host
// synthesizes a double-click for enter and space on the trigger).
export function ondoubleclick(id: i32): void {
  if (id == 8) {
    switcherOpen = 1;
  }
}
// → `on-window-close` after the export rename. The demo opens no windows, so
// a window close is ignored.
export function onwindowclose(_window: i32): void {}

// → `on-pointer-down`/`on-pointer-move`/`on-pointer-up`/`on-key` after the
// export rename. The pointer events are ignored (this demo manages no
// pointer-driven UI). `on-key` takes a string in the module's memory (the
// host allocates it), so the buffer is freed (../abi/arena); Escape closes
// the switcher dialog.
export function onpointerdown(_id: i32, _x: i32, _y: i32): void {}
export function onpointermove(_x: i32, _y: i32): void {}
export function onpointerup(_x: i32, _y: i32): void {}
export function onkey(ptr: i32, len: i32): void {
  const key = readUtf8(ptr, len);
  cabi_realloc(ptr, len, 1, 0);
  // Escape closes the switcher dialog.
  if (key == 'Escape') {
    switcherOpen = 0;
  }
}
