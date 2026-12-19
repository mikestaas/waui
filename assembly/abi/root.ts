// The world's `import` side, in raw canonical-ABI form.
//
// The `waui:ui/app` world imports four host functions here: `now` (a clock
// in milliseconds), `schedule` (a refresh-period request, in ms; 0 = no
// periodic wake), `host-name` (the host's name, a string), and `embedded`
// (whether the host runs the component inside a window it opened, a bool).
// At the core-module level a world-level import lives in the pseudo-module
// `$root`, so each is exactly one `@external`.
//
// `now` and `schedule` are a plain i64 in / i64 out; `embedded` is a single
// i32 out (the canonical-ABI bool). `host-name` returns a string, which the
// canonical ABI hands back as an 8-byte {ptr, len} descriptor written to a
// caller-supplied pointer: the guest allocates the slot, the host fills it
// (the string's bytes land in the guest's memory, allocated through the
// guest's `cabi_realloc`), and the guest reads and frees. `hostName()` wraps
// that.
//
// (The counter calls only `hostName` and `embedded`; `now` and `schedule`
// are tree-shaken when unused, as rustc drops the Rust side's unused
// generated import.)

import { arenaAlloc, cabi_realloc } from './arena';
import { readUtf8 } from './utf8';


@external('$root', 'now')
declare function now(): i64;


@external('$root', 'schedule')
declare function schedule(period: i64): void;

// The raw import: a single i32, the pointer to the 8-byte {ptr, len} slot
// the host writes the string descriptor to.
@external('$root', 'host-name')
declare function host_name_raw(retPtr: i32): void;

/// The host's name, a string the host chooses (`"web"`, `"iced"`, ...). The
/// canonical-ABI string return: allocate an 8-byte slot, let the host write
/// the {ptr, len} descriptor to it, read the bytes, and free the host's
/// buffer (it was allocated in the guest's scratch region through
/// `cabi_realloc`, so the guest owns the free).
export function hostName(): string {
  const slot = arenaAlloc(8);
  host_name_raw(slot);
  const ptr = load<i32>(slot);
  const len = load<i32>(slot + 4);
  const s = readUtf8(ptr, len);
  cabi_realloc(ptr, len, 1, 0);
  return s;
}

// The raw import: a single i32 (the canonical-ABI bool).
@external('$root', 'embedded')
declare function embedded_raw(): i32;

/// Whether the host runs this component inside a window it opened. A window
/// host reports `true`; a top-level host, `false`. The host draws a window's
/// title bar, so an embedded component omits its own shared title line.
export function embedded(): bool {
  return embedded_raw() != 0;
}

export { now, schedule };
