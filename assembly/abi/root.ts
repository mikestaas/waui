// The world's `import` side, in raw canonical-ABI form.
//
// The `waui:ui/app` world imports five host functions here: `now` (a clock
// in milliseconds), `schedule` (a refresh-period request, in ms; 0 = no
// periodic wake), `host-name` (the host's name, a string), `embedded`
// (whether the host runs the component inside a window it opened, a bool),
// and `has-page` (a bool: whether the host runs the component in a page it
// can navigate).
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
import { readUtf8, writeUtf8 } from './utf8';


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

// The raw import: a single i32 (the canonical-ABI bool).
@external('$root', 'has-page')
declare function has_page_raw(): i32;

/// Whether the host runs this component in a page it can navigate: true on
/// the web host and on the iced/tui hosts under wasm32, false on native
/// hosts. The switcher triggers a page navigation, so it renders only here.
export function hasPage(): bool {
  return has_page_raw() != 0;
}

// The raw import: three strings, (ptr, len) each, in declaration order
// (host, demo, producer). The guest allocates each in its own memory (the
// host reads them during the call).
@external('$root', 'navigate')
declare function navigate_raw(
  hostPtr: i32,
  hostLen: i32,
  demoPtr: i32,
  demoLen: i32,
  producerPtr: i32,
  producerLen: i32,
): void;

/// Direct the host to navigate to a different (host, demo, producer). The web
/// host and the iced/tui hosts (under wasm32) reload the page; native hosts
/// ignore it. The buffers are arena-allocated and die with the next post.
export function navigate(host: string, demo: string, producer: string): void {
  const hCap = host.length * 4; // a UTF-16 char is at most 4 UTF-8 bytes
  const dCap = demo.length * 4;
  const pCap = producer.length * 4;
  const hBuf = arenaAlloc(hCap);
  const dBuf = arenaAlloc(dCap);
  const pBuf = arenaAlloc(pCap);
  const hLen = writeUtf8(hBuf, host, hBuf + hCap) - hBuf;
  const dLen = writeUtf8(dBuf, demo, dBuf + dCap) - dBuf;
  const pLen = writeUtf8(pBuf, producer, pBuf + pCap) - pBuf;
  navigate_raw(hBuf, hLen, dBuf, dLen, pBuf, pLen);
}

export { now, schedule };
