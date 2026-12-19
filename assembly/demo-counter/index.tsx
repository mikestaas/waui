// The counter, in AssemblyScript — the same component as
// `crates/demo-counter`, same `waui:ui/app` world. See `../README.md` for
// the AS tree layer, the build pipeline, and the memory layout.
//
//   view:     a column (id 1) with the "+" button (id 2, positive), the
//             readout (id 3; its color is state — negative below zero), and
//             the "-" button (id 4, negative)
//   on-click: 2 increments, 4 decrements
//   on-text:  nothing (a counter has no input)
//   changes:  the changed readout (the whole tree on first contact)
//   on-tick:  nothing (a counter has no clock)
//
// The shared title line omits itself when the component runs inside a
// window (the world's `embedded`): the host's window title bar takes its
// place.

import { cabi_post_changes, cabi_post_view, cabi_realloc } from '../abi/arena';
import {
  COLOR_NEGATIVE,
  COLOR_NEUTRAL,
  COLOR_POSITIVE,
  SIZE_LARGE,
  SIZE_MEDIUM,
  STRETCH_BOTH,
} from '../abi/node';
import { embedded, hostName } from '../abi/root';
import { title_line } from '../ui/title';
import { Widget, diffOf, h, spacer, text, viewOf } from '../ui/tree';

// The canonical-ABI post functions and the on-text allocator (../abi/arena).
export { cabi_post_changes, cabi_post_view, cabi_realloc };

// Widget ids (the contract's identity convention). The shared title line is
// the row (6) and its repo link (5); the host/producer texts and the spacers
// are id-less.
const BOX = 1;
const INC = 2;
const READOUT = 3;
const DEC = 4;
const TITLE = 6;
const LINK = 5;

var value: i32 = 0;
/// The readout, the only state-dependent node. A module global, so it
/// survives between exports; the box and buttons are local to the call.
var readout = text('', COLOR_NEUTRAL, SIZE_LARGE).id(READOUT);
readout.reserve(16); // "-2147483648" is 11 bytes

/// The readout's label and color, derived from `value` (negative below zero).
function applyReadout(v: i32): void {
  readout.label(`${v}`).style(v < 0 ? COLOR_NEGATIVE : COLOR_NEUTRAL, SIZE_LARGE);
}

/// The shared title line, the column's first child: omitted when the host
/// reports `embedded` (the window's title bar takes its place).
function titleKids(): Widget[] {
  const kids: Widget[] = [];
  if (!embedded()) {
    kids.push(title_line(TITLE, hostName(), 'counter', 'as', LINK, []));
  }
  return kids;
}

/// The counter's whole UI, nested: the shared title line (omitted when
/// embedded), a spacer, the counter, and a spacer (the spacers center the
/// content under the bar). The structure is rebuilt, the readout is the
/// persistent leaf.
function tree(v: i32): Widget {
  applyReadout(v);
  return (
    <column id={BOX} stretch={STRETCH_BOTH} gap={8}>
      {titleKids()}
      {spacer()}
      <button id={INC} label="+" color={COLOR_POSITIVE} size={SIZE_MEDIUM} />
      {readout}
      <button id={DEC} label="-" color={COLOR_NEGATIVE} size={SIZE_MEDIUM} />
      {spacer()}
    </column>
  );
}

export function view(): i32 {
  return viewOf(tree(value));
}

export function changes(): i32 {
  return diffOf(tree(value));
}

export function onclick(id: i32): void {
  // → `on-click` after the export rename
  const delta = id == INC ? 1 : id == DEC ? -1 : 0;
  // State only: the next build re-derives the readout, the diff reports it.
  if (delta != 0) {
    value += delta;
  }
}

// → `on-text` after the export rename. The counter has no input, so the
// buffer is unused; it is freed (../abi/arena).
export function ontext(_id: i32, _ptr: i32, _len: i32): void {
  cabi_realloc(_ptr, _len, 1, 0);
}

// → `on-input-submit` after the export rename. No input, so ignored.
export function oninputsubmit(_id: i32): void {}

// → `on-select` after the export rename. No picker, so ignored.
export function onselect(_id: i32, _index: i32): void {}

export function ontick(): void {} // → `on-tick` after the export rename

// → `on-double-click`/`on-window-close` after the export rename. This demo
// opens no windows, so both are ignored.
export function ondoubleclick(_id: i32): void {}
export function onwindowclose(_window: i32): void {}

// → `on-pointer-down`/`on-pointer-move`/`on-pointer-up`/`on-key` after the
// export rename. This demo manages no pointer-driven or key-driven UI, so all
// four are ignored. `on-key` takes a string in the module's memory (the host
// allocates it), so the buffer is freed (../abi/arena).
export function onpointerdown(_id: i32, _x: i32, _y: i32): void {}
export function onpointermove(_x: i32, _y: i32): void {}
export function onpointerup(_x: i32, _y: i32): void {}
export function onkey(_ptr: i32, _len: i32): void {
  cabi_realloc(_ptr, _len, 1, 0);
}
