// A todo list, in AssemblyScript — the same component as
// `crates/demo-todo`, same `waui:ui/app` world. See `../README.md` for the
// AS tree layer, the build pipeline, and the memory layout. The structural
// demo: the contract's diff expresses add, remove, and re-parent (see
// `wit/`), and this drives them through a real component.
//
// The footer's "add" button uses the text input: it adds a todo with the
// input's text and clears the field, or — when the field is empty — cycles
// a preset list of labels. The input's text is component state, stored on
// each edit (`on-text`).
//
//   view:     a centered column (1): the "todos" header (2), a left-align
//             wrapper column (3) holding the active grid (4) and the done
//             grid (5), and the footer row (6) with the count (7, small),
//             the input (13), the add button (9, positive), and the clear
//             button (10, negative). The wrapper and the lists are left-
//             align, so every row shares a left edge while the wrapper, the
//             header, and the footer stay centered.
//   on-click: 9 adds a todo with the input's text (the next preset when it
//             is empty) and clears the field; 10 clears the done grid; a
//             row's checkbox (101+4i) moves the todo between the grids;
//             its delete (103+4i) removes it
//   on-text:  13 stores the host's whole buffer
//   on-input-submit: 13 (the input's enter) adds, as the button does
//   changes:  the diff: the new or moved nodes, the count, the input's
//             content, and the removed ids (the whole tree on first contact)
//   on-tick:  nothing (a todo list has no clock)
//
// **The ids.** A todo created i-th gets its row 100+4i while active and
// 500+4i while done; its checkbox, label, and delete keep 101+4i, 102+4i,
// and 103+4i in both lists. The row's id changes with the list, because
// a container move is a subtree removal + re-add (see `wit/`); the
// children's ids do not, so a move re-parents them. The static structure is
// 1 (the outer column), 2 (the header), 3 (the left-align wrapper), 4 and 5
// (the lists), and 6 (the footer); the footer's count, input, add, and clear
// are 7, 13, 9, and 10 (13, not 8: the switcher's trigger takes 8).
//
// **The order.** Both lists are newest-first (a new or moved node lands at
// its index among the parent's children, per `wit/`), so `view()` and the
// retained list agree.
//
// **The pool.** The input's label partition is reserved at 64 bytes, the
// row's label at 16 (see `../README.md` for the pool); the selftest types
// 10 bytes, within the row's partition, so the demos stay byte-parity.
//
// It never calls `schedule` (it changes only on a click or a text edit).
//
// The shared title line omits itself when the component runs inside a
// window (the world's `embedded`): the host's window title bar takes its
// place. The title line's switcher (page-host only) opens a dialog to
// navigate the host to a different host, demo, or producer.

import { cabi_post_changes, cabi_post_view, cabi_realloc } from '../abi/arena';
import {
  ALIGN_START,
  COLOR_ACCENT,
  COLOR_NEUTRAL,
  COLOR_NEGATIVE,
  COLOR_POSITIVE,
  COLOR_WARNING,
  SIZE_LARGE,
  SIZE_MEDIUM,
  SIZE_SMALL,
  STRETCH_BOTH,
  STRETCH_MAIN,
} from '../abi/node';
import { embedded, hasPage, hostName, navigate } from '../abi/root';
import { readUtf8 } from '../abi/utf8';
import { DEMOS, HOSTS, PRODUCERS, dialog, trigger } from '../ui/switcher';
import { title_line } from '../ui/title';
import { button, diffOf, grid, h, input, row, spacer, text, viewOf, Widget } from '../ui/tree';

// The canonical-ABI post functions and the on-text allocator (../abi/arena).
export { cabi_post_changes, cabi_post_view, cabi_realloc };

// Widget ids (the contract's identity convention).
const BOX = 1;
const HEADER = 2;
const WRAPPER = 3; // the left-align wrapper around the two lists
const ACTIVE_GRID = 4;
const DONE_GRID = 5;
const FOOTER = 6;
const COUNT = 7;
const INPUT = 13;
const ADD = 9;
const CLEAR = 10;
// The shared title line: the row (12) and its repo link (11). The row ids
// start at 100, so 11 and 12 are free; the host/producer texts and the
// spacers are id-less.
const TITLE = 12;
const LINK = 11;

// This build's producer: the title line's `host: ... ({producer})` and the
// switcher's producer selection.
const PRODUCER = 'as';

/// One todo. `idx` is its creation index, the source of its node ids (never
/// reused); `label` is the typed text or a preset; `done` picks its list and
/// its row's style.
class Todo {
  idx: i32 = 0;
  label: string = '';
  done: i32 = 0;
}

/// The labels the "add" button cycles when the input is empty.
const PRESETS: string[] = [
  'buy milk',
  'walk the dog',
  'water plants',
  'write code',
  'ship the demo',
  'take a break',
];

// The two lists, newest first (see the header, *The order*). Module
// globals, so their todos survive between exports; the row structure is
// rebuilt local to each export.
var active: Todo[] = new Array<Todo>();
var done: Todo[] = new Array<Todo>();
var inited: i32 = 0;
/// The next creation index; the seeded todos take the first three.
var nextIdx: i32 = 3;
/// The next preset label for the add button; the seed consumed the first
/// three.
var presetIdx: i32 = 3;
/// The input's text: the component's copy of the buffer the host reports
/// through `on-text`; the add button consumes it (and clears the field).
var inputText = '';

/// The count, derived from the active list on every build. A module global,
/// so it survives between exports.
var count = text('', COLOR_NEUTRAL, SIZE_SMALL).id(COUNT);
count.reserve(16); // "100 left" is 8 bytes
// The footer's buttons are static; the input is persistent (see the header,
// *The pool*).
var addBtn = button('add', COLOR_POSITIVE, SIZE_MEDIUM).id(ADD);
var clearBtn = button('clear done', COLOR_NEGATIVE, SIZE_MEDIUM).id(CLEAR);
var inputField = input('').id(INPUT);
inputField.reserve(64);
inputField.width(12);

// The switcher dialog's open state.
var switcherOpen: i32 = 0;
// The switcher's host, producer, and demo selections (0-based). The host and
// producer are initialized once to the current host and producer; the demo
// starts on the current demo (todo, the third of the four).
var switcherHost: i32 = 0;
var switcherProducer: i32 = 0;
var switcherDemo: i32 = 2;
var switcherInited: i32 = 0; // whether the selections are initialized

/// Seed the lists once: the first three presets, the last one done, added
/// in index order (so the newest, 1, sits at the front of the active list).
function seed(): void {
  if (inited != 0) return;
  inited = 1;
  const t0 = new Todo();
  t0.idx = 0;
  t0.label = PRESETS[0];
  const t1 = new Todo();
  t1.idx = 1;
  t1.label = PRESETS[1];
  const t2 = new Todo();
  t2.idx = 2;
  t2.label = PRESETS[2];
  t2.done = 1;
  active.push(t1);
  active.push(t0);
  done.push(t2);
}

/// The count's content, derived from the active list on every build.
function applyCount(n: i32): void {
  count.label(`${n} left`).style(COLOR_NEUTRAL, SIZE_SMALL);
}

/// One todo's row: the checkbox, the label, and the delete button. The row's
/// id changes with the list (100+4i / 500+4i); the children's do not.
function todoRow(t: Todo): Widget {
  const base = t.idx * 4;
  const isDone = t.done != 0;
  return (
    <row id={base + (isDone ? 500 : 100)} gap={8}>
      <button
        id={101 + base}
        label={isDone ? '✓' : '○'}
        color={isDone ? COLOR_POSITIVE : COLOR_NEUTRAL}
        size={SIZE_MEDIUM}
        reserve={8}
      />
      <text
        id={102 + base}
        label={t.label}
        color={isDone ? COLOR_WARNING : COLOR_NEUTRAL}
        size={SIZE_MEDIUM}
        reserve={16}
      />
      <button id={103 + base} label="✕" color={COLOR_NEGATIVE} size={SIZE_MEDIUM} reserve={8} />
    </row>
  );
}

/// A list's rows, in the list's order (newest first).
function rows(list: Todo[]): Widget[] {
  const out: Widget[] = new Array<Widget>();
  for (let i = 0; i < list.length; i++) out.push(todoRow(list[i]));
  return out;
}

/// `list` with `t` at the front, as a fresh array (the old one is reclaimed;
/// `splice` in this stdlib version deletes but does not insert).
function withFront(list: Todo[], t: Todo): Todo[] {
  const out: Todo[] = new Array<Todo>();
  out.push(t);
  for (let i = 0; i < list.length; i++) out.push(list[i]);
  return out;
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
    kids.push(title_line(TITLE, host, 'todo', PRODUCER, LINK, extra));
  }
  return kids;
}

/// The todo list's whole UI, nested: the shared title line (omitted when
/// embedded), a spacer, the lists, the footer, and a spacer (the spacers
/// center the content under the bar). The structure is rebuilt, the count,
/// the input, and the footer's buttons are the persistent leaves.
function tree(): Widget {
  applyCount(active.length);
  inputField.label(inputText);
  return (
    <column id={BOX} stretch={STRETCH_BOTH} gap={8}>
      {titleKids()}
      {spacer()}
      <text id={HEADER} label="todos" color={COLOR_ACCENT} size={SIZE_LARGE} />
      <column id={WRAPPER} align={ALIGN_START} gap={8}>
        {grid(rows(active), 2).id(ACTIVE_GRID).align(ALIGN_START).gap(8)}
        {grid(rows(done), 2).id(DONE_GRID).align(ALIGN_START).gap(8)}
      </column>
      <row id={FOOTER} gap={8}>
        {count}
        {inputField}
        {addBtn}
        {clearBtn}
      </row>
      {spacer()}
      {switcherKids()}
    </column>
  );
}

export function view(): i32 {
  seed();
  return viewOf(tree());
}

export function changes(): i32 {
  seed();
  return diffOf(tree());
}

/// The add action (the button and the input's enter): the input's text if
/// the user typed any, else the next preset; newest first.
function addEntry(): void {
  const t = new Todo();
  t.idx = nextIdx;
  nextIdx += 1;
  if (inputText.length != 0) {
    t.label = inputText;
    inputText = '';
  } else {
    t.label = PRESETS[presetIdx];
    presetIdx = (presetIdx + 1) % PRESETS.length;
  }
  active = withFront(active, t);
}

export function onclick(id: i32): void {
  // → `on-click` after the export rename
  // The switcher: the trigger (8) opens its dialog, the dialog (its backdrop,
  // or the host's close mark) closes itself, the apply button (34) navigates
  // to the three current selections; the pickers (31, 32, 33) report through
  // `on-select` — the arms keep a click on one out of the row-children logic
  // below.
  if (id == 8) {
    switcherOpen = 1;
    return;
  }
  if (id == 30) {
    switcherOpen = 0;
    return;
  }
  if (id == 31 || id == 32 || id == 33) return;
  if (id == 34) {
    navigate(HOSTS[switcherHost], DEMOS[switcherDemo], PRODUCERS[switcherProducer]);
    return;
  }
  if (id == ADD) {
    addEntry();
    return;
  }
  if (id == CLEAR) {
    done.length = 0;
    return;
  }
  // A row's checkbox (101+4i) or delete (103+4i).
  const m = id % 4;
  let idx: i32;
  let remove: i32;
  if (m == 1) {
    idx = (id - 101) / 4;
    remove = 0;
  } else if (m == 3) {
    idx = (id - 103) / 4;
    remove = 1;
  } else {
    return;
  }
  let pos = -1;
  let inActive = 0;
  for (let i = 0; i < active.length; i++) {
    if (active[i].idx == idx) {
      pos = i;
      inActive = 1;
      break;
    }
  }
  if (pos < 0) {
    for (let i = 0; i < done.length; i++) {
      if (done[i].idx == idx) {
        pos = i;
        inActive = 0;
        break;
      }
    }
  }
  if (pos < 0) return; // a stale click: the todo is gone
  const t = inActive != 0 ? active.splice(pos, 1)[0] : done.splice(pos, 1)[0];
  if (remove != 0) return;
  t.done = inActive != 0 ? 1 : 0;
  // Newest first in the list it joins.
  if (inActive != 0) {
    done = withFront(done, t);
  } else {
    active = withFront(active, t);
  }
}

// → `on-text` after the export rename.
export function ontext(id: i32, ptr: i32, len: i32): void {
  if (id == INPUT) {
    inputText = readUtf8(ptr, len);
  }
  // Free the buffer (../abi/arena).
  cabi_realloc(ptr, len, 1, 0);
}

// → `on-input-submit` after the export rename. The input's enter: the same
// add the button runs.
export function oninputsubmit(id: i32): void {
  if (id == INPUT) {
    addEntry();
  }
}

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

// → `on-tick` after the export rename.
export function ontick(): void {}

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
