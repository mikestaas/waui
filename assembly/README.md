# AssemblyScript components

The three demos in AssemblyScript: the same components as
[`crates/demo-counter`](../crates/demo-counter/),
[`crates/demo-stopwatch`](../crates/demo-stopwatch/), and
[`crates/demo-todo`](../crates/demo-todo/), the same
[`waui:ui/app`](../wit/app.wit) world, the same four hosts.

There is no `wit-bindgen` for AssemblyScript, so the canonical ABI is
hand-rolled against the WIT (`abi/`), and the lift is typed by an explicit
`wasm-tools component embed wit/` step. The WIT file is the only shared spec.

## Build pipeline

```
assembly/<demo>/index.tsx
  │  node assembly/jsx.mjs   (babel: JSX → h() calls; asc has no JSX parser)
  ▼
assembly/<demo>/index.gen.ts
  │  asc  -O --noAssert --runtime incremental --memoryBase 65536 --initialMemory 2
  ▼
target/assembly/<demo>.raw.wasm        exports onclick/ontext/ontick; imports env.abort
  │  node assembly/patch-env-abort.mjs
  ▼
target/assembly/<demo>.core.wasm
  │  node assembly/rename-exports.mjs ... onclick=on-click ontext=on-text ontick=on-tick
  ▼
target/assembly/<demo>-as.wasm         (the web host runs this one)
  │  wasm-tools component embed wit/  →  wasm-tools component new
  ▼
target/components/<demo>-as.component.wasm
```

- **`jsx.mjs`** lowers the JSX to calls on the tree layer's `h` factory
  (`@babel/plugin-transform-react-jsx`, classic runtime). The `typescript`
  parser plugin keeps the `i32`/`i64` annotations, so the output is plain
  AssemblyScript. The generated `index.gen.ts` is written in place (git- and
  prettier-ignored) so the source's relative imports resolve unchanged.
- **`asc`** compiles the generated sources. In 0.28.20 only two runtime names
  resolve against the installed package: `stub` (no runtime, no heap) and
  `incremental` (in-module TLSF allocator + conservative GC, one import:
  `env.abort`, its OOM path). `static` and `full` fail with "runtime not
  found". The tree needs a heap, so `incremental` is the one that works.
  Also: asc hardcodes `.ts` as the source extension; `--memoryBase 65536`
  moves static data to page 1, leaving page 0 for the arena and pool below.
- **`patch-env-abort.mjs`** turns the `env.abort` import into an in-module
  `unreachable` definition at the same function index, and renumbers every
  later function reference. (Imports and defined functions share one index
  space; deleting the import would renumber everything after it and corrupt
  `call` sites in a way `WebAssembly.validate` cannot catch.) It round-trips
  through WAT (wabt's `wasm2wat`/`wat2wasm`) and checks the result: valid,
  no `env` imports, same export set. Both old and new bodies trap on OOM, so
  behavior is unchanged. After the patch: the counter and the todo are
  import-free; the stopwatch keeps only the world's own `$root.now` and
  `$root.schedule`.
- **`rename-exports.mjs`** rewrites the world's ten exports: the world spells
  them with hyphens (`on-click`, `on-text`, `on-tick`, `on-input-submit`,
  `on-double-click`, `on-window-close`, `on-pointer-down`, `on-pointer-move`,
  `on-pointer-up`, `on-key`), which WIT uses verbatim as wasm export names,
  and AssemblyScript identifiers cannot contain hyphens, so the demos export
  the hyphen-less forms (`onclick`, `ontext`, `ontick`, `oninputsubmit`,
  `ondoubleclick`, `onwindowclose`, `onpointerdown`, `onpointermove`,
  `onpointerup`, `onkey`) and are renamed after compilation.
- **`component embed` + `new`** is the stand-in for Rust's `generate!`: the
  WIT world is embedded into the core module as component-type metadata, and
  the lift is typed against it.
- **The hosts** are unchanged: the web host runs the renamed core module
  through `glue.js`; the wasmtime hosts run the lifted component through
  `host-shared`.

`make components-as` runs all of it. Requires Node + `npm install` (asc,
babel) and wabt on the PATH (the patch step).

`make fmt` formats these files and the ones in `web/` with prettier (the
config is `.prettierrc` at the repo root); the `assemblyscript-prettier`
plugin parses the `@external` imports that plain prettier rejects.
`make fmt-check` checks without writing.

## The tree layer (`ui/tree`)

Nodes are `Widget` **objects on the incremental runtime heap**, nested through
their `children` arrays — the same shape as the Rust
`Tree::column(vec![...])`. Tree size is limited only by the heap.

The counter's shape: the box and both buttons are static, the readout is the
only state-dependent node, so it is a persistent object.

```tsx
var readout = text('', COLOR_NEUTRAL, SIZE_LARGE).id(READOUT);
readout.reserve(16); // "-2147483648" is 11 bytes

/// The readout's label and color, derived from state on every build.
function applyReadout(v: i32): void {
  readout
    .label(`${v}`)
    .style(v < 0 ? COLOR_NEGATIVE : COLOR_NEUTRAL, SIZE_LARGE);
}

function tree(v: i32): Widget {
  applyReadout(v);
  return (
    <column id={BOX}>
      <button id={INC} label="+" color={COLOR_POSITIVE} size={SIZE_MEDIUM} />
      {readout}
      <button id={DEC} label="-" color={COLOR_NEGATIVE} size={SIZE_MEDIUM} />
    </column>
  );
}
```

The structure is JSX (lowered to `h` calls by `../jsx.mjs`); the persistent
state-dependent nodes are still created with the builders, outside the
element. `{readout}` embeds the persistent leaf by reference.

API:

- constructors: `text(content, color, size)`, `button(label, color, size)`,
  `input(content, color, size)`, `image(src, width, height)`,
  `link(label, href, color, size)`, `row(children)`, `column(children)`
- chainable: `.id(n)`, `.label(s)`, `.href(s)` (links), `.reserve(bytes)`,
  `.style(color, size)`,
  `.width(n)` (inputs and images), `.height(n)` (images only).
  AssemblyScript cannot name a field and a method alike the way Rust can, so
  the id's, width's, and height's storage is `_id`, `_width`, and `_height`,
  set with `.id()`, `.width()`, and `.height()`
- plain fields: `children`
- JSX: `h(tag, props, ...children)` — the factory `../jsx.mjs` emits; `tag`
  is `text`/`button`/`input`/`image`/`link`/`row`/`column`/`container`,
  `props` is the `Props` class
  (a bag of `id`, `label`, `href`, `color`, `size`, `reserve`, `direction`,
  `width`, `height` — `direction` honored only by `container`, `width` by
  `input` and `image`, `height` by `image`, `href` by `link`, `align` by the
  containers; for an `image` the `label` is its `src`), null when the element
  has no attributes. Each child
  is a `Widget` or a `Widget[]` — a dynamic list, spliced into the children:
  a rest argument is one value and AssemblyScript has no union types, so the
  rest is Object[] and the factory discriminates each child.
- projection: `viewOf(root)`, `diffOf(root)`, `count(w)`

Behavior:

- The demos rebuild the tree's *structure* from state on every export, as the
  Rust demos do; the structural `Widget` objects are local to the call and the
  conservative GC reclaims them when the export returns. The state-dependent
  nodes (the counter's readout; the stopwatch's readout and button; the todo's
  two lists, count, input, and footer buttons) are the exception: module
  globals, kept for the module's lifetime. A few bytes each; the todo's lists
  grow one object per add.
- **Labels** (and an image's `src`) are kept as UTF-16 source and written as
  UTF-8 at projection, into one of two regions by the node's id:
  - An *id'd* node takes a static **label pool** partition (raw linear memory;
    the GC never scans it), keyed by the node's id. A partition is allocated
    at the id's first build (sized by `reserve`), never moves or grows, and
    later content overwrites it in place, clamped to fit — a stable address
    for a stable node.
  - An *id-less* node allocates from the **result arena**, fresh each build,
    and is freed with the rest of the result when the host posts it
    (`cabi_post_*`). This is the per-build lifetime the Rust layer gives its
    id-less strings, and it keeps a changing id-less label from growing the
    pool until it is exhausted.
  An exhausted pool or arena renders an empty label rather than corrupt
  memory.
- **The diff is a record comparison against the retained last export** (the
  AS twin of the Rust `component-ui`'s retained `LAST_EXPORTED`). The last
  export is kept as a flat list of records; `changes` calls `diffOf(root)`,
  which reports every id'd node whose record — kind, parent, label, style,
  width, or direction — differs from it as `changed` (in depth-first
  pre-order, each carrying the node's index among its parent's children), and
  every id it no longer contains as `removed` (in the last export's
  pre-order). `viewOf`
  records the full snapshot as the next reference, so a diff after a view
  sees nothing. Before the first export, `diffOf` reports every id'd node
  (the WIT bootstrap rule). This expresses the contract's add, remove, and
  re-parent, as the Rust diff does.

The diff is checked by a standalone module (`make ui-test`): it drives
`viewOf`/`diffOf` through the structural cases and decodes the result from
the arena, the AS twin of the Rust `component-ui` unit tests.

## Memory layout

```
[0 ......... RESULT_END = 32 KiB)   result arena (the results + the id-less
                                     labels), reset by cabi_post_*
[RESULT_END ... 60 KiB)             the label pool (the id'd nodes' partitions)
[60 KiB ... 64 KiB)                 the host's scratch region (the on-text buffer)
[64 KiB ...)                        static data + runtime heap, from page 1
```

Every byte of a result comes from the arena, so one pointer reset in
`cabi_post_*` is the whole free. The counter's pool holds 40 bytes after its
first build (16 + 12 + 12); the module stays at its 2 initial pages across
hundreds of rebuilds — the selftest's leak check allows <4 pages of growth
over 120 calls. The demos' persistent state-dependent nodes and the retained
last-export snapshot (the diff's reference, replaced on every export) add a
small amount of retained heap: constant for the counter and stopwatch, growing
with the number of todos for the todo — all within the leak check's allowance.

The scratch region is a fixed 4 KiB that neither the arena nor the pool
allocates. `cabi_realloc` is its only consumer: the canonical ABI puts a
`string` parameter in the callee's memory, so both hosts (the web host,
running the pre-lift core module, and the wasmtime hosts, running the
lifted component) bump-allocate the `on-text` buffer from it. The callee
owns the buffer and frees it, so one buffer is live at a time and a free
returns the region to its base.

## The ABI layer (`abi/`)

| file        | what it is                                                                                                                                     |
| ----------- | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| `arena.ts`  | the page-0 bump arena (capped at `RESULT_END`) + the world's `cabi_post_view`/`cabi_post_changes` (both reset it) + `cabi_realloc` (a bump allocator over the top-4 KiB scratch region) |
| `utf8.ts`   | `writeUtf8` (surrogate pairs; stops at a whole character at the `end` bound), `readUtf8` (a UTF-8 byte run into an AS string; stops at a whole character), and `writeInt32`/`writeInt64` (a number that would not fit whole is not written) |
| `node.ts`   | emitters for the ABI encodings: the 60-byte `node` record (text/button/input/image/link/container), the 68-byte `mutation` record, the `{ptr,len}` list descriptor (`makeList`) |
| `root.ts`   | the world's import side: `now` and `schedule` as `@external('$root', ...)`                                                                        |

AS strings are UTF-16; the ABI's are UTF-8 bytes, converted at write time.
The demos' output is byte-identical to the Rust demos' — the selftest asserts
it.

## Things that will bite you (asc 0.28.20; the `.tsx` sources)

- **In a `.tsx` source, `<u32>x` is a JSX tag, not a cast.** The
  angle-bracket type-assertion form is reserved for JSX in `.tsx`, so use the
  `as` form (`x as u32`) there. A generic *call* like `load<i8>(…)` is fine —
  only a `<type>` leading an expression is ambiguous.
- **`Map.get` on an absent key throws** (the stdlib cannot represent
  `undefined`), and a throw in wasm is an `abort` trap. Always
  `has(key) ? get(key) : …`.
- **The conservative GC keeps anything a module global references** for the
  module's lifetime. That is how the pool registry keeps partitions stable
  across rebuilds, and how the demos' persistent state-dependent nodes
  survive: park only the leaves. A whole tree parked in a global would pin
  its whole subtree forever, so the structure stays local to the call.
- **Precedence is JavaScript's**: `!=` binds tighter than `&` (so
  `d & BIT != 0` tests the constant — parenthesize), and `<` binds tighter
  than `?:` (so an unparenthesized `… != 0 ? 44 : 36` parses as a ternary *as*
  the condition, which never terminates a loop). Compute such values into
  locals first, as `lower` does.
- **String `==` compares contents** (unlike JavaScript's reference semantics
  for constructed strings): two independently built strings with the same
  content are equal. The diff's label comparison relies on this.
- **No `undefined`** (use `null`), **no flow narrowing** (a nullable variable
  assigned inside an `if` is still nullable after it; end branches in scalars).
- **`static` is a class-field keyword** at module scope; module globals are
  `var`.
- **`var x = <non-literal expression>`** compiles to a zeroed global plus a
  start-section init thunk; the value is final only after the start runs. The
  demos use it for their persistent nodes; in a component the start runs at
  instantiation, before the host calls anything, so the globals are ready by
  the first export.
- **String literals are UTF-16** in the data segment (page 1 up, via
  `--memoryBase 65536`); the `utf8.ts` emitters convert at write time.
