// The web host's ABI layer.
//
// Browsers instantiate core wasm *modules*, not components, so this host
// runs the pre-lift module — the same rustc artifact that `make components`
// lifts for the wasmtime hosts — and speaks the calling convention
// wit-bindgen 0.63 emits for wasm32-unknown-unknown:
//
//   view() -> list<node>     : `view() -> i32`, a pointer to an 8-byte
//                              little-endian {ptr, len} descriptor; the
//                              items are a contiguous run of 64-byte
//                              nodes. The result is guest-allocated and
//                              must be returned to the guest with
//                              `cabi_post_view(desc)`.
//   changes() -> list<mut.>  : same shape; the items are 72-byte
//                              mutations and the buffer is returned with
//                              `cabi_post_changes(desc)`.
//   on-click(id: u32)        : `on-click(i32)` — passes directly.
//   on-text(id: u32, text)   : `on-text(i32, i32, i32)` — the id, then the
//                              string's pointer + length, in the *guest's*
//                              memory (the canonical ABI). The host has no
//                              memory of its own, so `text()` allocates the
//                              buffer through the guest's `cabi_realloc` and
//                              writes to it (see the `text` doc for why the
//                              buffer must come from the guest's allocator).
//   on-input-submit(id: u32) : `on-input-submit(i32)` — passes directly.
//   on-tick()                : `on-tick()`.
//   on-double-click(id: u32) : `on-double-click(i32)` — passes directly.
//   on-window-close(w: u32)  : `on-window-close(i32)` — passes directly.
//   on-pointer-down(id, x, y): `on-pointer-down(i32, i32, i32)` — the node
//                              under the press, then the position in the
//                              host's units (pixels on this host).
//   on-pointer-move(x, y)    : `on-pointer-move(i32, i32)`.
//   on-pointer-up(x, y)      : `on-pointer-up(i32, i32)`.
//   on-key(key: string)      : `on-key(i32, i32)` — the key name's pointer
//                              + length in the guest's memory, like `text`.
//   schedule(p: u64)         : `$root"."schedule"`, `(i64)` — the
//                              component's refresh request in ms (0 = no
//                              periodic wake). Delivered to the
//                              `onSchedule` hook, if `createApp` was
//                              passed one; a no-op without it.
//   now() -> u64             : imported as `$root"."now"`, `() -> i64`
//                              (JS BigInt). Provided unconditionally; the
//                              counter never calls it.
//   embedded() -> bool       : `$root"."embedded"`, `() -> i32` — 1 when
//                              this app runs inside a window the host
//                              opened (the host draws the title bar, so the
//                              app omits its own shared title line); 0 for
//                              a top-level app. From the `embedded` hook;
//                              0 without it.
//   viewport() -> viewport-size
//                              : `$root"."viewport"`, `(i32 retPtr)` — the
//                              guest passes a return pointer; the host
//                              writes the 8-byte record {w, h} (the
//                              viewport's size in the host's units) to it.
//                              The values come from the `viewport` hook
//                              (a function, so a resize is seen); `(0, 0)`
//                              (unknown) without it.
//   list-entries() -> list<entry>
//                              : `$root"."list-entries"`, `(i32 retPtr)` —
//                              the guest passes a return pointer; the host
//                              writes the 8-byte {ptr, len} descriptor to
//                              it, with the entry records in the guest's
//                              memory. Each record is 16 bytes: two
//                              (ptr, len) strings (the name, the data).
//                              The registry comes from the `registry` hook;
//                              empty without it.
//   open-entry(name, x, y,
//              w, h) -> result<u32, error>
//                              : `$root"."open-entry"`, the name's pointer
//                              + length (in the guest's memory), the four
//                              u32s, then the return pointer. The result is
//                              an 8-byte variant written to it: byte 0 is
//                              the case (0 = Ok, 1 = Err), and the u32 at
//                              byte 4 is the handle (Ok) or the error tag
//                              (Err). Delivered to the `onOpenWindow` hook;
//                              without it the result is `not-found`.
//   close-entry(handle: u32) : `$root"."close-entry"`, `(i32)` — the
//                              component closed a window it opened.
//                              Delivered to the `onCloseWindow` hook; a
//                              no-op without it (idempotent, per the WIT).
//
// The 64-byte node (all little-endian):
//   bytes [0]       variant tag: 0 = text, 1 = button, 2 = container,
//                   3 = input, 4 = image, 5 = link, 6 = picker, 7 = dialog
//                   (the WIT case order in waui:ui/widget)
//   bytes [1..4]    padding
//   bytes [4]       id option flag: 0 = none (an unaddressable node)
//   bytes [5..8]    padding
//   bytes [8..12]   id: u32 (valid only when the flag is set)
//   bytes [12]      parent option flag: 0 = none
//   bytes [13..16]  padding
//   bytes [16..20]  parent id: u32 (valid only when the flag is set)
//   bytes [20]      container: direction (u8, 0 = row, 1 = column, 2 = grid)
//   bytes [21]      container: align (u8, 0 = start, 1 = center, 2 = end)
//   bytes [22]      container: positioned (u8, 0 = in flow, 1 = at (x, y))
//   bytes [23]      padding
//   bytes [24..28]  container: x (u32, host units, relative to the parent)
//   bytes [28..32]  container: y (u32)
//   bytes [32..36]  container: w (u32; 0 = the host's default)
//   bytes [36..40]  container: h (u32; 0 = the host's default)
//   bytes [40..44]  container: z (u32, stacking order; 0 = none)
//   bytes [44..48]  container: gap (u32, host units; 0 = no gap)
//   bytes [48..52]  container: padding (u32; 0 = none)
//   bytes [52]      container: stretch (u8: 0 = none, 1 = main, 2 = cross,
//                   3 = both)
//   bytes [53]      container: overflow (u8: 0 = clip, 1 = scroll)
//   bytes [54]      container: background (u8: 0 = none, 1 = panel,
//                   2 = bar, 3 = accent)
//   bytes [55]      container: border (u8: 0 = none, 1 = line, 2 = ring)
//   bytes [56]      container: radius (u8: 0 = none, 1 = small, 2 = large)
//   bytes [57]      container: shadow (u8: 0 = none, 1 = raised)
//   bytes [58]      container: cursor (u8: 0 = default, 1 = pointer,
//                   2 = grab, 3 = grabbing, 4 = resize)
//   bytes [59]      padding
//   bytes [60..64]  container: columns (u32; grid: columns per row;
//                   0 = the host's default; inert on a row or column)
//   bytes [20..24]  text/button/input/image/link: string pointer (a link's
//                   is its label)
//   bytes [24..28]  text/button/input/image/link: string length (UTF-8 bytes)
//   bytes [28]      text/button/input: style.color (u8, WIT case order in
//                   waui:ui/widget: 0 = neutral, 1 = accent, 2 = positive,
//                   3 = negative, 4 = warning, 5 = dim)
//   bytes [29]      text/button/input: style.size (u8: 0 = small,
//                   1 = medium, 2 = large)
//   bytes [30]      button: subtle (u8: 0 = filled, 1 = link-like; padding
//                   for a text or input — read it for a button only)
//   bytes [31]      padding (text/button/input)
//   bytes [28..32]  image: width (u32, host units; 0 = the host's default)
//   bytes [32..36]  input: width (u32, characters; 0 = the host's default)
//                   image: height (u32, host units; 0 = the host's default)
//                   link: href length (UTF-8 bytes)
//   bytes [28..32]  link: href pointer
//   bytes [36]      link: style.color (the same tokens as above)
//   bytes [37]      link: style.size (the same tokens as above)
//   bytes [20..24]  picker: options item-buffer pointer (a contiguous run of
//                   8-byte {ptr, len} string descriptors, in option order)
//   bytes [24..28]  picker: options count
//   bytes [28..32]  picker: selected (u32, the 0-based option index)
//   bytes [32]      picker: style.color (the same tokens as above)
//   bytes [33]      picker: style.size (the same tokens as above)
//   bytes [20]      dialog: direction (u8, 0 = row, 1 = column)
//   bytes [21]      dialog: align (u8, 0 = start, 1 = center, 2 = end)
//
// The 72-byte mutation (a variant with a record- or u32-sized payload):
//   bytes [0]       tag: 0 = changed, 1 = removed (one byte, like the node
//                   tag — the canonical ABI sizes a variant's discriminant
//                   to the case count: u8 for 256 or fewer cases)
//   bytes [1..4]    padding
//   changed   : the 64-byte node above at byte 4, then the node's index
//               (a u32, its 0-based position among its parent's children)
//               at byte 68
//   removed   : the node id, u32 at byte 4
//
// The tag is read as a single byte, not a word: the padding bytes are not
// written by the producer, so a word read would pick up stale heap data and
// misread a `removed` (tag 1) as a `changed`.
//
// Note: a WIT enum lowers to a single byte in the canonical ABI when it has
// 256 or fewer variants (wasmtime's generated bindings assert SIZE32 = 1),
// so the container's semantic tokens pack into adjacent bytes.
//
// This module is written to run in both a browser and Node so the same code
// can be exercised headlessly (see selftest.mjs).

// The world's imports (now, schedule, viewport, list-entries, open-entry,
// close-entry), as the pre-lift module expects. A module that uses none of
// them imports none, and the extras here are ignored. `hooks.onSchedule`
// arms the host's wake loop (see app.js); a no-op without it.
// `hooks.viewport` is a function returning [w, h] in the host's units (a
// function, so a resize is seen); `(0, 0)` (unknown) without it.
// `hooks.registry` is the entry registry `list-entries` returns, each
// `{ name, data }`; empty without it.
// `hooks.onOpenWindow(name, x, y, w, h)` opens a window and returns its
// handle; `null` (or its absence) reports `not-found`.
// `hooks.onCloseWindow(handle)` closes one; a no-op without it.
// `hooks.embedded` is `true` when this app runs inside a window the host
// opened (the host draws the title bar; the app omits its own shared title
// line); `false` (or its absence) for a top-level app.
//
// `getInstance` yields the instance once it exists: the import functions
// run only after instantiation, but the import object is built before it,
// so the instance is fetched lazily, not captured at construction.
export function appImports(hooks = {}, getInstance) {
  const enc = new TextEncoder();
  const dec = new TextDecoder();
  const registry = hooks.registry ?? [];
  return {
    $root: {
      // The world's `now: func() -> u64` import, in host milliseconds.
      now: () => BigInt(Date.now()),
      // The world's `schedule: func(u64)` import: the component's refresh
      // request, in ms; 0 = no periodic wake.
      schedule: (p) => {
        if (hooks.onSchedule) hooks.onSchedule(Number(p));
      },
      // The world's `host-name: func() -> string` import: this host's name,
      // the title line's host token. The guest passes a return pointer; the
      // host allocates the name in the guest's memory and writes the {ptr,
      // len} descriptor to it.
      'host-name': (retPtr) => {
        const ex = getInstance().exports;
        const b = enc.encode(hooks.hostName ?? 'web');
        const ptr = ex.cabi_realloc(0, 0, 1, b.length);
        new Uint8Array(ex.memory.buffer).set(b, ptr);
        const i32 = new Int32Array(ex.memory.buffer);
        i32[retPtr >> 2] = ptr;
        i32[(retPtr + 4) >> 2] = b.length;
      },
      // The world's `embedded: func() -> bool` import: 1 when this app runs
      // inside a window the host opened (the host draws the window's title
      // bar, so the app omits its own shared title line); 0 for a
      // top-level app. From the `embedded` hook; 0 without it.
      embedded: () => (hooks.embedded ? 1 : 0),
      // The world's `has-page: func() -> bool` import: always 1 — the web
      // host runs in a page (the app renders its demo switcher).
      'has-page': () => 1,
      // The world's `list-entries: func() -> list<entry>` import. The
      // guest passes a return pointer; the host writes the 8-byte {ptr,
      // len} descriptor to it, with the entry records in the guest's
      // memory. Each record is 16 bytes: two (ptr, len) strings (the name,
      // the data).
      'list-entries': (retPtr) => {
        const ex = getInstance().exports;
        const allocString = (s) => {
          const b = enc.encode(s);
          // `cabi_realloc(old_ptr, old_len, align, new_len)`: the align comes
          // before the new length in the 0.63 ABI. A fresh alloc is
          // (0, 0, align, len) — passing (0, 0, len, align) would size the
          // block by the alignment and overflow it.
          const ptr = ex.cabi_realloc(0, 0, 1, b.length);
          const u8 = new Uint8Array(ex.memory.buffer);
          u8.set(b, ptr);
          return [ptr, b.length];
        };
        const n = registry.length;
        // The record array: 16 bytes each, 4-aligned. Same (align, len) order.
        const arrPtr = ex.cabi_realloc(0, 0, 4, n * 16);
        for (let k = 0; k < n; k++) {
          const e = registry[k];
          const [nameP, nameL] = allocString(e.name);
          const [dataP, dataL] = allocString(e.data);
          // The string allocs may have grown the memory: rebuild the view.
          const i32 = new Int32Array(ex.memory.buffer);
          const o = arrPtr + k * 16;
          i32[o >> 2] = nameP;
          i32[(o + 4) >> 2] = nameL;
          i32[(o + 8) >> 2] = dataP;
          i32[(o + 12) >> 2] = dataL;
        }
        const i32 = new Int32Array(ex.memory.buffer);
        i32[retPtr >> 2] = arrPtr;
        i32[(retPtr + 4) >> 2] = n;
      },
      // The world's `open-entry: func(name, x, y, w, h) ->
      // result<u32, error>` import. The name is in the guest's memory.
      // The result is an 8-byte variant (a discriminant byte, then a u32)
      // written to the return pointer: byte 0 is the case (0 = Ok, 1 =
      // Err), and the u32 at byte 4 is the handle (Ok) or the error tag
      // (Err).
      'open-entry': (namePtr, nameLen, x, y, w, h, retPtr) => {
        const ex = getInstance().exports;
        const u8 = new Uint8Array(ex.memory.buffer);
        const name = dec.decode(u8.subarray(namePtr, namePtr + nameLen));
        // The windowing layer opens the window; it returns the handle, or
        // null if it cannot run the entry.
        const handle = hooks.onOpenWindow ? hooks.onOpenWindow(name, x, y, w, h) : null;
        const i32 = new Int32Array(ex.memory.buffer);
        if (handle === null || handle === undefined) {
          u8[retPtr] = 1; // Err
          i32[(retPtr + 4) >> 2] = 0; // not-found
        } else {
          u8[retPtr] = 0; // Ok
          i32[(retPtr + 4) >> 2] = handle;
        }
      },
      // The world's `viewport: func() -> viewport-size` import: the guest
      // passes a return pointer; the host writes the 8-byte record {w, h}
      // to it. The values come from the `viewport` hook (a function, so a
      // resize is seen); `(0, 0)` (unknown) without it.
      viewport: (retPtr) => {
        const [w, h] = hooks.viewport ? hooks.viewport() : [0, 0];
        const i32 = new Int32Array(getInstance().exports.memory.buffer);
        i32[retPtr >> 2] = w;
        i32[(retPtr + 4) >> 2] = h;
      },
      // The world's `close-entry: func(handle: u32)` import: the component
      // closed a window it opened. Idempotent, per the WIT.
      'close-entry': (handle) => {
        if (hooks.onCloseWindow) hooks.onCloseWindow(handle);
      },
      // The world's `navigate: func(host, demo, producer)` import: three
      // strings in the guest's memory, (ptr, len) each, in declaration
      // order. The host reloads the page (web) or ignores (native).
      navigate: (hostPtr, hostLen, demoPtr, demoLen, prodPtr, prodLen) => {
        if (!hooks.onNavigate) return;
        const u8 = new Uint8Array(getInstance().exports.memory.buffer);
        const host = dec.decode(u8.subarray(hostPtr, hostPtr + hostLen));
        const demo = dec.decode(u8.subarray(demoPtr, demoPtr + demoLen));
        const producer = dec.decode(u8.subarray(prodPtr, prodPtr + prodLen));
        hooks.onNavigate(host, demo, producer);
      },
    },
  };
}

// The world's ABI layer over an instance's exports: the `view`/`changes`
// decoders and the event callers. Shared by `createApp` (async, from bytes)
// and `instantiateApp` (sync, from a pre-compiled module).
// The semantic tokens each host maps onto its own palette, in the WIT case
// order of waui:ui/widget (unknown values degrade safely).
const COLORS = ['neutral', 'accent', 'positive', 'negative', 'warning', 'dim'];
const SIZES = ['small', 'medium', 'large'];
const ALIGNS = ['start', 'center', 'end'];
const STRETCHES = ['none', 'main', 'cross', 'both'];
const OVERFLOWS = ['clip', 'scroll'];
const BACKGROUNDS = ['none', 'panel', 'bar', 'accent'];
const BORDERS = ['none', 'line', 'ring'];
const RADII = ['none', 'small', 'large'];
const SHADOWS = ['none', 'raised'];
const CURSORS = ['default', 'pointer', 'grab', 'grabbing', 'resize'];

// Decode one 64-byte node record at byte offset `o`.
function decodeNode(i32, u8, o) {
  const id = u8[o + 4] !== 0 ? i32[(o + 8) >> 2] : null;
  const parent = u8[o + 12] !== 0 ? i32[(o + 16) >> 2] : null;
  const tag = u8[o];
  if (tag === 2) {
    return {
      kind: 'container',
      id,
      parent,
      direction: u8[o + 20] === 1 ? 'column' : u8[o + 20] === 2 ? 'grid' : 'row',
      align: ALIGNS[u8[o + 21]] ?? 'center',
      positioned: u8[o + 22] !== 0,
      x: i32[(o + 24) >> 2],
      y: i32[(o + 28) >> 2],
      w: i32[(o + 32) >> 2],
      h: i32[(o + 36) >> 2],
      z: i32[(o + 40) >> 2],
      gap: i32[(o + 44) >> 2],
      padding: i32[(o + 48) >> 2],
      stretch: STRETCHES[u8[o + 52]] ?? 'none',
      overflow: OVERFLOWS[u8[o + 53]] ?? 'clip',
      background: BACKGROUNDS[u8[o + 54]] ?? 'none',
      border: BORDERS[u8[o + 55]] ?? 'none',
      radius: RADII[u8[o + 56]] ?? 'none',
      shadow: SHADOWS[u8[o + 57]] ?? 'none',
      cursor: CURSORS[u8[o + 58]] ?? 'default',
      columns: i32[(o + 60) >> 2],
    };
  }
  // A picker's [20..28) is its options list descriptor, not a string: a
  // pointer to a run of 8-byte {ptr, len} string descriptors plus a count.
  if (tag === 6) {
    const optionsPtr = i32[(o + 20) >> 2];
    const optionsLen = i32[(o + 24) >> 2];
    const options = [];
    for (let i = 0; i < optionsLen; i++) {
      const sp = i32[(optionsPtr + i * 8) >> 2];
      const sl = i32[(optionsPtr + i * 8 + 4) >> 2];
      options.push(new TextDecoder().decode(u8.subarray(sp, sp + sl)));
    }
    return {
      kind: 'picker',
      id,
      parent,
      options,
      selected: i32[(o + 28) >> 2],
      style: {
        color: COLORS[u8[o + 32]] ?? 'neutral',
        size: SIZES[u8[o + 33]] ?? 'medium',
      },
    };
  }
  // A dialog's [20]/[21] are its direction and align, not a string.
  if (tag === 7) {
    return {
      kind: 'dialog',
      id,
      parent,
      direction: u8[o + 20] === 1 ? 'column' : 'row',
      align: ALIGNS[u8[o + 21]] ?? 'center',
    };
  }
  const sp = i32[(o + 20) >> 2];
  const sl = i32[(o + 24) >> 2];
  const s = new TextDecoder().decode(u8.subarray(sp, sp + sl));
  // An image has no style: its [28..36) is width + height, not the style
  // bytes, so it branches before the style read. The string slot is `src`.
  if (tag === 4) {
    return {
      kind: 'image',
      id,
      parent,
      src: s,
      width: i32[(o + 28) >> 2],
      height: i32[(o + 32) >> 2],
    };
  }
  // A link's [28..36) is its href, not the style bytes (as with an image),
  // so it branches there too; its style sits at [36]/[37]. The string slot
  // is the label.
  if (tag === 5) {
    const hp = i32[(o + 28) >> 2];
    const hl = i32[(o + 32) >> 2];
    const href = new TextDecoder().decode(u8.subarray(hp, hp + hl));
    return {
      kind: 'link',
      id,
      parent,
      label: s,
      href,
      style: {
        color: COLORS[u8[o + 36]] ?? 'neutral',
        size: SIZES[u8[o + 37]] ?? 'medium',
      },
    };
  }
  const style = {
    color: COLORS[u8[o + 28]] ?? 'neutral',
    size: SIZES[u8[o + 29]] ?? 'medium',
  };
  if (tag === 1) {
    // A button's subtle flag lives at [30]; a text or input carries no such
    // byte (it is padding there), so read it for buttons only.
    return { kind: 'button', id, parent, label: s, style, subtle: u8[o + 30] === 1 };
  }
  return tag === 3
    ? { kind: 'input', id, parent, content: s, style, width: i32[(o + 32) >> 2] }
    : { kind: 'text', id, parent, content: s, style };
}

// Decode a `list` result: an 8-byte {ptr, len} descriptor, then `len` items
// of `stride` bytes, then hand the guest-allocated buffer back. `mem` is the
// host's view of the guest's linear memory (a function, so it re-reads after
// a grow).
function readList(mem, call, post, stride, item) {
  const desc = call();
  const i32 = new Int32Array(mem());
  const u8 = new Uint8Array(mem());
  const ptr = i32[desc >> 2];
  const len = i32[(desc + 4) >> 2];
  const out = new Array(len);
  for (let k = 0; k < len; k++) {
    out[k] = item(i32, u8, ptr + k * stride);
  }
  post(desc);
  return out;
}

function makeAppApi(ex) {
  // `memory.grow` detaches the previous ArrayBuffer, so typed views are
  // created fresh inside each call, after the guest has settled.
  const mem = () => ex.memory.buffer;
  const enc = new TextEncoder();
  // The AssemblyScript scratch region's capacity (the top 4 KiB of page 0,
  // a bump allocator through `cabi_realloc`). `text()` clamps an over-long
  // buffer to it so the AssemblyScript demo (bounded region) and the Rust
  // demo (unbounded heap) stay byte-parity.
  const SCRATCH_CAP = 4096;

  return {
    /// Decode `view()`'s result into a flat list of node objects.
    view: () => readList(mem, ex.view, ex.cabi_post_view, 64, decodeNode),

    /// Decode `changes()`'s result into a list of mutation objects:
    /// { kind: 'changed', node, index } or { kind: 'removed', id }.
    changes: () =>
      readList(mem, ex.changes, ex.cabi_post_changes, 72, (i32, u8, o) => {
        // The tag is one byte (see the layout note above); the padding after
        // it is unwritten, so it must not be read as part of the tag.
        return u8[o] === 1
          ? { kind: 'removed', id: i32[(o + 4) >> 2] }
          : {
              kind: 'changed',
              node: decodeNode(i32, u8, o + 4),
              index: i32[(o + 68) >> 2],
            };
      }),

    click: (id) => ex['on-click'](id),
    tick: () => ex['on-tick'](),

    /// The world's `on-double-click` export: the node with `id` was
    /// double-activated.
    doubleClick: (id) => ex['on-double-click'](id),

    /// The world's `on-window-close` export: the window with `handle` was
    /// closed by the user.
    windowClose: (handle) => ex['on-window-close'](handle),

    /// The world's `on-pointer-down` export: the pointer was pressed over
    /// the node with `id`, at (x, y) in the host's units.
    pointerDown: (id, x, y) => ex['on-pointer-down'](id, x, y),

    /// The world's `on-pointer-move` export: the pointer moved to (x, y)
    /// while a button is held.
    pointerMove: (x, y) => ex['on-pointer-move'](x, y),

    /// The world's `on-pointer-up` export: the pointer was released at
    /// (x, y) after a press.
    pointerUp: (x, y) => ex['on-pointer-up'](x, y),

    /// The world's `on-key` export: a key was pressed, by the host's name
    /// (the host's convention: modifiers prefixed in the order Control, Alt,
    /// Shift, joined with `+` — `"Shift+Tab"`, `"Control+Alt+Tab"`).
    /// Like `text`, the string goes through the guest's allocator; the key
    /// names are host-bounded, so no over-long clamp.
    key: (name) => {
      const bytes = enc.encode(name);
      if (bytes.length === 0) {
        ex['on-key'](0, 0);
        return;
      }
      const ptr = ex.cabi_realloc(0, 0, 1, bytes.length);
      // The allocation may have grown the guest's memory, detaching the
      // previous ArrayBuffer: build the view after it.
      const u8 = new Uint8Array(mem());
      u8.set(bytes, ptr);
      ex['on-key'](ptr, bytes.length);
    },

    /// The world's `on-text` export: the input with `id` now holds `text`
    /// (the host's whole current buffer). The canonical ABI wants the string
    /// in the guest's memory, so the buffer is allocated through the guest's
    /// `cabi_realloc` (the canonical allocator) and written there. The buffer
    /// is a live allocation the callee owns — a Rust component wraps it into
    /// a String and frees it on drop — so it must come from the guest's
    /// allocator, not a fixed region. An over-long buffer is clamped to the
    /// AssemblyScript scratch region's 4 KiB, at a UTF-8 character boundary,
    /// so the two demos stay byte-parity (the Rust heap is unbounded).
    text: (id, text) => {
      let s = text;
      for (;;) {
        const bytes = enc.encode(s);
        if (bytes.length <= SCRATCH_CAP) {
          if (bytes.length === 0) {
            // An empty buffer needs no allocation: (0, 0) is a null,
            // zero-length string the callee can wrap or read safely.
            ex['on-text'](id, 0, 0);
            return;
          }
          // `cabi_realloc(old_ptr, old_len, align, new_len)`: the align comes
          // before the new length in the 0.63 ABI, so a fresh alloc is
          // (0, 0, 1, len).
          const ptr = ex.cabi_realloc(0, 0, 1, bytes.length);
          // The allocation may have grown the guest's memory, detaching the
          // previous ArrayBuffer: build the view after it.
          const u8 = new Uint8Array(mem());
          u8.set(bytes, ptr);
          ex['on-text'](id, ptr, bytes.length);
          return;
        }
        // Drop the last code point (a surrogate pair, if any).
        const last = s.charCodeAt(s.length - 1);
        const units = last >= 0xdc00 && last <= 0xdfff ? 2 : 1;
        s = s.slice(0, s.length - units);
      }
    },

    /// The world's `on-input-submit` export: the text input with `id` was
    /// submitted (the user pressed enter in it). The buffer is as the
    /// component last saw it through `text`; a single i32, no memory.
    inputSubmit: (id) => ex['on-input-submit'](id),

    /// The world's `on-select` export: the picker with `id` now has `index`
    /// selected (the 0-based option index). Two i32s, no memory.
    select: (id, index) => ex['on-select'](id, index),

    /// The guest's linear memory, in 64 KiB pages (for leak checks).
    memoryPages: () => ex.memory.buffer.byteLength / 65536,
  };
}

// Instantiate a component from its bytes: the standalone demo pages, the
// windowing page, and the Node selftest boot this way. `wasmBytes` may be a
// promise of the bytes (the site's fetch boot); awaiting a non-promise is the
// identity, so the inlined form works too. The hooks are as in
// `appImports`; the windowing ones (`registry`, `onOpenWindow`,
// `onCloseWindow`) and `viewport` are used by a windowing page, ignored by
// the plain demos.
export async function createApp(wasmBytes, hooks = {}) {
  const bytes = await wasmBytes;
  let instance;
  const imports = appImports(hooks, () => instance);
  ({ instance } = await WebAssembly.instantiate(bytes, imports));
  return makeAppApi(instance.exports);
}

// A synchronous instantiation of a component from an already compiled module.
// The windowing host pre-compiles its demos at startup, then opens a window
// with this: the `open-entry` import is a sync wasm call, so the
// instantiation must be sync too (`WebAssembly.instantiate` is not).
export function instantiateApp(compiledModule, hooks = {}) {
  // `new WebAssembly.Instance` returns the instance directly (unlike the async
  // `WebAssembly.instantiate`, which resolves to { module, instance }).
  let instance;
  const imports = appImports(hooks, () => instance);
  instance = new WebAssembly.Instance(compiledModule, imports);
  return makeAppApi(instance.exports);
}
