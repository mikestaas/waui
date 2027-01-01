// Headless verification of the web host's ABI layer (Node; the same code
// the browser page uses). Exercises each demo's switcher (the dialog, its
// pickers, and the navigate import), the counter's round-trip and diff
// channel, the stopwatch's import side (now + tick), the todo's text
// input (on-text) and structural diff (add, remove, re-parent), and the
// desktop's windowing imports (an empty registry) and its link node,
// against the raw wasm modules.
//
//   node web/selftest.mjs [counter.wasm] [stopwatch.wasm] [todo.wasm]
//                          [desktop.wasm]
//
// The paths default to the Rust components; passing other core modules
// (e.g. the AssemblyScript builds, `make web-test-as`) runs the same checks
// against them — same glue.js, same assertions, a different producer.
//
// The expected views come from ./expect.mjs, shared with the browser suite
// (e2e/): the same node objects, the rendered DOM as a second producer of
// them.

import { readFileSync } from 'node:fs';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { createApp, appImports } from './glue.js';
import { counter, stopwatch, todo, desktop } from './expect.mjs';

// Resolve paths relative to the repository root (this file lives in web/);
// absolute paths (a non-default target) pass through.
const rel = (p) => (p.startsWith('/') ? p : fileURLToPath(new URL(`../${p}`, import.meta.url)));
const [counterPath, stopwatchPath, todoPath, desktopPath] = [
  process.argv[2] ?? 'target/wasm32-unknown-unknown/release/demo_counter.wasm',
  process.argv[3] ?? 'target/wasm32-unknown-unknown/release/demo_stopwatch.wasm',
  process.argv[4] ?? 'target/wasm32-unknown-unknown/release/demo_todo.wasm',
  process.argv[5] ?? 'target/wasm32-unknown-unknown/release/demo_desktop.wasm',
];

// The producer, from the wasm path: the AssemblyScript and WAT builds live
// under target/assembly and target/wat, the Rust builds elsewhere. The title
// line's producer token is the only producer-dependent part of the views.
const producerOf = (p) => (p.includes('/assembly/') ? 'as' : p.includes('/wat/') ? 'wat' : 'rust');
const [counterProd, stopwatchProd, todoProd, desktopProd] = [
  producerOf(counterPath),
  producerOf(stopwatchPath),
  producerOf(todoPath),
  producerOf(desktopPath),
];

// A node into the shared JSON shape: the kind, the id (null when id-less),
// the parent, and the kind's fields. A field at its default value is
// omitted (a key present means non-default) — the same rules the e2e DOM
// serializer applies (e2e/helpers.mjs), so the two suites assert on one
// shared set of expectations (web/expect.mjs). `style` is { color, size }.
function node(n) {
  if (n.kind === 'container') {
    const o = { kind: 'container', id: n.id, parent: n.parent, dir: n.direction, align: n.align };
    if (n.positioned) o.pos = true;
    if (n.x > 0) o.x = n.x;
    if (n.y > 0) o.y = n.y;
    if (n.w > 0) o.w = n.w;
    if (n.h > 0) o.h = n.h;
    if (n.z > 0) o.z = n.z;
    if (n.gap > 0) o.gap = n.gap;
    if (n.padding > 0) o.pad = n.padding;
    if (n.stretch !== 'none') o.stretch = n.stretch;
    if (n.overflow !== 'clip') o.overflow = n.overflow;
    if (n.background !== 'none') o.bg = n.background;
    if (n.border !== 'none') o.border = n.border;
    if (n.radius !== 'none') o.radius = n.radius;
    if (n.shadow !== 'none') o.shadow = n.shadow;
    if (n.cursor !== 'default') o.cursor = n.cursor;
    return o;
  }
  // An image has no style: the `src` and the size (a host default when 0).
  if (n.kind === 'image')
    return {
      kind: 'image',
      id: n.id,
      parent: n.parent,
      src: n.src,
      width: n.width,
      height: n.height,
    };
  // A picker's options as an array (the DOM serializer reads them from the
  // `<option>` elements, e2e/helpers.mjs); a dialog's direction and align,
  // like a container's. Neither has the string slot.
  if (n.kind === 'picker')
    return {
      kind: 'picker',
      id: n.id,
      parent: n.parent,
      options: n.options,
      selected: n.selected,
      style: n.style,
    };
  if (n.kind === 'dialog')
    return { kind: 'dialog', id: n.id, parent: n.parent, dir: n.direction, align: n.align };
  if (n.kind === 'button') {
    // The subtle flag is conditional, like the container's: the key appears
    // only when set, so a filled button's object stays minimal.
    const o = { kind: 'button', id: n.id, parent: n.parent, label: n.label, style: n.style };
    if (n.subtle) o.subtle = true;
    return o;
  }
  if (n.kind === 'input')
    return {
      kind: 'input',
      id: n.id,
      parent: n.parent,
      content: n.content,
      style: n.style,
      width: n.width,
    };
  // A link's target rides with it (the DOM serializer reads the `href`
  // attribute back, e2e/helpers.mjs).
  if (n.kind === 'link')
    return {
      kind: 'link',
      id: n.id,
      parent: n.parent,
      label: n.label,
      href: n.href,
      style: n.style,
    };
  return { kind: 'text', id: n.id, parent: n.parent, content: n.content, style: n.style };
}

// A mutation into its JSON form: the ABI's own shape, with the changed node
// serialized as above.
function mutation(m) {
  return m.kind === 'removed'
    ? { kind: 'removed', id: m.id }
    : { kind: 'changed', node: node(m.node), index: m.index };
}

// ---------------------------------------------------------------- counter

{
  const navigated = [];
  const app = await createApp(readFileSync(rel(counterPath)), {
    onNavigate: (h, d, p) => navigated.push([h, d, p]),
  });
  const expect = (want) => {
    assert.deepEqual(
      app.view().map(node),
      want,
      `counter view mismatch (memory pages: ${app.memoryPages()})`,
    );
  };

  expect(counter.zero(counterProd));

  // The switcher: the trigger (8) opens the dialog (30 and its pickers). A
  // picker selection updates that picker only; the apply button (34)
  // navigates to the three current values (the WIT's host, demo, producer
  // order). The backdrop (30) closes it (as does the host's close mark).
  app.click(8);
  expect(counter.switcherOpen(counterProd));

  app.select(32, 1); // producer: as
  assert.deepEqual(navigated, []);
  expect(counter.switcherOpen(counterProd, { producer: 1 }));

  app.select(33, 1); // demo: stopwatch
  assert.deepEqual(navigated, []);
  expect(counter.switcherOpen(counterProd, { producer: 1, demo: 1 }));

  app.select(31, 1); // host: tui
  assert.deepEqual(navigated, []);
  expect(counter.switcherOpen(counterProd, { host: 1, producer: 1, demo: 1 }));

  app.click(34);
  assert.deepEqual(navigated, [['tui', 'stopwatch', 'as']]);
  expect(counter.switcherOpen(counterProd, { host: 1, producer: 1, demo: 1 }));

  app.click(30);
  expect(counter.zero(counterProd));

  // The diff channel: a click dirties exactly the readout — never the
  // whole tree.
  app.click(2);
  assert.deepEqual(
    app.changes().map(mutation),
    [
      {
        kind: 'changed',
        node: {
          kind: 'text',
          id: 3,
          parent: 1,
          content: '1',
          style: { color: 'neutral', size: 'large' },
        },
        index: 3,
      },
    ],
    'one click should report exactly the changed readout',
  );

  // Re-querying with nothing new reports an empty diff.
  assert.deepEqual(app.changes(), []);

  // An unknown widget id is the component's own no-op branch: no diff.
  app.click(99);
  assert.deepEqual(app.changes(), []);

  // The pointer and key channels (the windowing side of the contract): a
  // plain demo has no pointer-driven or key-driven UI, so the events are the
  // component's no-op branches: no diff.
  app.pointerDown(2, 10, 10);
  app.pointerMove(12, 12);
  app.pointerUp(13, 13);
  app.key('Escape');
  app.key('Tab');
  assert.deepEqual(app.changes(), [], 'pointer and key events must be no-ops for a plain demo');

  // Two decrements: the number's content *and* color change (one
  // mutation), and view() is still the full truth.
  app.click(4);
  app.click(4);
  assert.deepEqual(app.changes().map(mutation), [
    {
      kind: 'changed',
      node: {
        kind: 'text',
        id: 3,
        parent: 1,
        content: '-1',
        style: { color: 'negative', size: 'large' },
      },
      index: 3,
    },
  ]);
  expect(counter.minusOne(counterProd));

  // The WIT bootstrap rule: the whole tree's id'd nodes (the title line
  // adds the row and the link, the switcher its trigger).
  const app2 = await createApp(readFileSync(rel(counterPath)));
  assert.equal(app2.changes().length, 7, 'first-ever changes() should export the whole tree');

  // The embedded path (the world's `embedded`): the host draws the window's
  // title bar, so the component omits its own shared title line.
  const appEmb = await createApp(readFileSync(rel(counterPath)), { embedded: true });
  assert.deepEqual(
    appEmb.view().map(node),
    counter.embeddedZero(counterProd),
    'embedded counter should omit the shared title line',
  );

  // No unbounded growth: 60 more view() and 60 changes() calls must not
  // grow memory (both return guest-allocated buffers the host posts back).
  const before = app.memoryPages();
  for (let i = 0; i < 60; i++) {
    app.view();
    app.changes();
  }
  assert.ok(
    app.memoryPages() - before < 4,
    `view()/changes() leaked memory: ${before} -> ${app.memoryPages()} pages`,
  );
  console.log('counter: ok (round-trip + diff + embedded + leak check)');
}

// -------------------------------------------------------------- stopwatch

{
  const navigated = [];
  const app = await createApp(readFileSync(rel(stopwatchPath)), {
    onNavigate: (h, d, p) => navigated.push([h, d, p]),
  });
  const view = () => app.view().map(node);

  assert.deepEqual(view(), stopwatch.idle(stopwatchProd));

  // The switcher: the trigger (8) opens the dialog (30 and its pickers). A
  // picker selection updates that picker only; the apply button (34)
  // navigates to the three current values (the WIT's host, demo, producer
  // order). The backdrop (30) closes it (as does the host's close mark).
  app.click(8);
  assert.deepEqual(view(), stopwatch.switcherOpen(stopwatchProd));

  app.select(32, 1); // producer: as
  assert.deepEqual(navigated, []);
  assert.deepEqual(view(), stopwatch.switcherOpen(stopwatchProd, { producer: 1 }));

  app.select(33, 2); // demo: todo
  assert.deepEqual(navigated, []);
  assert.deepEqual(view(), stopwatch.switcherOpen(stopwatchProd, { producer: 1, demo: 2 }));

  app.select(31, 1); // host: tui
  assert.deepEqual(navigated, []);
  assert.deepEqual(
    view(),
    stopwatch.switcherOpen(stopwatchProd, { host: 1, producer: 1, demo: 2 }),
  );

  app.click(34);
  assert.deepEqual(navigated, [['tui', 'todo', 'as']]);
  assert.deepEqual(
    view(),
    stopwatch.switcherOpen(stopwatchProd, { host: 1, producer: 1, demo: 2 }),
  );

  app.click(30);
  assert.deepEqual(view(), stopwatch.idle(stopwatchProd));

  // Start: both the readout (its color) and the button (label + color)
  // change — two mutations.
  app.click(3);
  let muts = app.changes().map(mutation);
  assert.equal(muts.length, 2);
  assert.equal(muts[0].kind, 'changed');
  assert.equal(muts[0].node.kind, 'text');
  assert.match(muts[0].node.content, /^\d+ ms$/);
  assert.deepEqual(muts[0].node.style, { color: 'accent', size: 'large' });
  assert.equal(muts[0].index, 2);
  assert.deepEqual(muts[1], {
    kind: 'changed',
    node: {
      kind: 'button',
      id: 3,
      parent: 1,
      label: 'pause',
      style: { color: 'warning', size: 'medium' },
    },
    index: 3,
  });

  // Let real time pass, tick: while running, only the readout changes.
  await new Promise((r) => setTimeout(r, 400));
  app.tick();
  muts = app.changes().map(mutation);
  assert.equal(muts.length, 1);
  const ms = Number(muts[0].node.content.match(/(-?\d+) ms/)[1]);
  assert.ok(ms >= 200 && ms < 2000, `unexpected elapsed time: ${ms} ms`);
  assert.deepEqual(muts[0].node.style, { color: 'accent', size: 'large' });
  assert.equal(muts[0].index, 2);

  // Pause: the readout and the button change again...
  app.click(3);
  muts = app.changes().map(mutation);
  assert.equal(muts.length, 2);
  assert.equal(muts[0].kind, 'changed');
  assert.equal(muts[0].node.kind, 'text');
  assert.match(muts[0].node.content, /^\d+ ms$/);
  assert.deepEqual(muts[0].node.style, { color: 'neutral', size: 'large' });
  assert.equal(muts[0].index, 2);
  assert.deepEqual(muts[1], {
    kind: 'changed',
    node: {
      kind: 'button',
      id: 3,
      parent: 1,
      label: 'start',
      style: { color: 'positive', size: 'medium' },
    },
    index: 3,
  });

  // ...and a further tick while paused reports an *empty* diff: the
  // paused stopwatch generates zero diff traffic.
  await new Promise((r) => setTimeout(r, 300));
  app.tick();
  assert.deepEqual(app.changes(), [], 'paused stopwatch must report no changes');

  // view() is still the full truth, and the reading is frozen. The readout
  // is the ninth node (after the title line — now with its stretch spacer —
  // and the body spacer).
  const text = view()[8];
  assert.deepEqual(text.style, { color: 'neutral', size: 'large' });
  const frozenMs = Number(text.content.match(/(-?\d+) ms/)[1]);
  await new Promise((r) => setTimeout(r, 300));
  app.tick();
  assert.deepEqual(app.changes(), []);
  assert.equal(
    Number(view()[8].content.match(/(-?\d+) ms/)[1]),
    frozenMs,
    'paused stopwatch kept advancing',
  );

  // The embedded path (the world's `embedded`): the host draws the window's
  // title bar, so the component omits its own shared title line.
  const appEmb = await createApp(readFileSync(rel(stopwatchPath)), { embedded: true });
  assert.deepEqual(
    appEmb.view().map(node),
    stopwatch.embeddedIdle(stopwatchProd),
    'embedded stopwatch should omit the shared title line',
  );

  console.log(`stopwatch: ok (ran ${ms} ms of real time, ${frozenMs} ms frozen, embedded)`);
}

// -------------------------------------------------------------------- todo

{
  const navigated = [];
  const app = await createApp(readFileSync(rel(todoPath)), {
    onNavigate: (h, d, p) => navigated.push([h, d, p]),
  });
  const view = () => app.view().map(node);

  // Seeded: two active (newest first), one done, "2 left".
  assert.deepEqual(view(), todo.seeded(todoProd));

  // The switcher: the trigger (8) opens the dialog (30 and its pickers). A
  // picker selection updates that picker only; the apply button (34)
  // navigates to the three current values (the WIT's host, demo, producer
  // order). The backdrop (30) closes it (as does the host's close mark).
  app.click(8);
  assert.deepEqual(view(), todo.switcherOpen(todoProd));

  app.select(32, 1); // producer: as
  assert.deepEqual(navigated, []);
  assert.deepEqual(view(), todo.switcherOpen(todoProd, { producer: 1 }));

  app.select(33, 0); // demo: counter
  assert.deepEqual(navigated, []);
  assert.deepEqual(view(), todo.switcherOpen(todoProd, { producer: 1, demo: 0 }));

  app.select(31, 1); // host: tui
  assert.deepEqual(navigated, []);
  assert.deepEqual(view(), todo.switcherOpen(todoProd, { host: 1, producer: 1, demo: 0 }));

  app.click(34);
  assert.deepEqual(navigated, [['tui', 'counter', 'as']]);
  assert.deepEqual(view(), todo.switcherOpen(todoProd, { host: 1, producer: 1, demo: 0 }));

  app.click(30);
  assert.deepEqual(view(), todo.seeded(todoProd));

  // Type one char at a time: the host reports the whole buffer on each
  // keystroke, so each is a fresh buffer the guest owns, and the previous
  // one is freed as the new is stored. The field's content re-derives — one
  // mutation for the whole edit.
  let buf = '';
  for (const ch of 'buy coffee') {
    buf += ch;
    app.text(13, buf);
  }
  assert.deepEqual(app.changes().map(mutation), [
    {
      kind: 'changed',
      node: {
        kind: 'input',
        id: 13,
        parent: 6,
        content: 'buy coffee',
        style: { color: 'neutral', size: 'medium' },
        width: 12,
      },
      index: 1,
    },
  ]);

  // Add with the typed text: the new row and its three children, the count,
  // and the cleared field. The row lands at the top of the active column.
  app.click(9);
  assert.deepEqual(app.changes().map(mutation), [
    {
      kind: 'changed',
      node: { kind: 'container', id: 112, parent: 4, dir: 'row', align: 'center', gap: 8 },
      index: 0,
    },
    {
      kind: 'changed',
      node: {
        kind: 'button',
        id: 113,
        parent: 112,
        label: '○',
        style: { color: 'neutral', size: 'medium' },
      },
      index: 0,
    },
    {
      kind: 'changed',
      node: {
        kind: 'text',
        id: 114,
        parent: 112,
        content: 'buy coffee',
        style: { color: 'neutral', size: 'medium' },
      },
      index: 1,
    },
    {
      kind: 'changed',
      node: {
        kind: 'button',
        id: 115,
        parent: 112,
        label: '✕',
        style: { color: 'negative', size: 'medium' },
      },
      index: 2,
    },
    {
      kind: 'changed',
      node: {
        kind: 'text',
        id: 7,
        parent: 6,
        content: '3 left',
        style: { color: 'neutral', size: 'small' },
      },
      index: 0,
    },
    {
      kind: 'changed',
      node: {
        kind: 'input',
        id: 13,
        parent: 6,
        content: '',
        style: { color: 'neutral', size: 'medium' },
        width: 12,
      },
      index: 1,
    },
  ]);

  // Toggle: the row is re-added under a new id (504), its children are
  // re-parented (same id, new parent), the count changes, and the old row is
  // removed. Six mutations.
  app.click(105);
  assert.deepEqual(app.changes().map(mutation), [
    {
      kind: 'changed',
      node: { kind: 'container', id: 504, parent: 5, dir: 'row', align: 'center', gap: 8 },
      index: 0,
    },
    {
      kind: 'changed',
      node: {
        kind: 'button',
        id: 105,
        parent: 504,
        label: '✓',
        style: { color: 'positive', size: 'medium' },
      },
      index: 0,
    },
    {
      kind: 'changed',
      node: {
        kind: 'text',
        id: 106,
        parent: 504,
        content: 'walk the dog',
        style: { color: 'warning', size: 'medium' },
      },
      index: 1,
    },
    {
      kind: 'changed',
      node: {
        kind: 'button',
        id: 107,
        parent: 504,
        label: '✕',
        style: { color: 'negative', size: 'medium' },
      },
      index: 2,
    },
    {
      kind: 'changed',
      node: {
        kind: 'text',
        id: 7,
        parent: 6,
        content: '2 left',
        style: { color: 'neutral', size: 'small' },
      },
      index: 0,
    },
    { kind: 'removed', id: 104 },
  ]);

  // view() is the full truth, and it is what the diff application yields:
  // the moved row at the top of the done column, newest first.
  assert.deepEqual(view(), todo.afterToggle(todoProd));

  // Delete: the count, then the row and its children. Five mutations.
  app.click(103);
  assert.deepEqual(app.changes().map(mutation), [
    {
      kind: 'changed',
      node: {
        kind: 'text',
        id: 7,
        parent: 6,
        content: '1 left',
        style: { color: 'neutral', size: 'small' },
      },
      index: 0,
    },
    { kind: 'removed', id: 100 },
    { kind: 'removed', id: 101 },
    { kind: 'removed', id: 102 },
    { kind: 'removed', id: 103 },
  ]);

  // Clear done: only the removed rows — the count (the active list) is
  // unchanged, so it is not reported.
  app.click(10);
  assert.deepEqual(app.changes().map(mutation), [
    { kind: 'removed', id: 504 },
    { kind: 'removed', id: 105 },
    { kind: 'removed', id: 106 },
    { kind: 'removed', id: 107 },
    { kind: 'removed', id: 508 },
    { kind: 'removed', id: 109 },
    { kind: 'removed', id: 110 },
    { kind: 'removed', id: 111 },
  ]);

  // Add with the input's enter (`on-input-submit`): the same add the button
  // runs — the new row and its three children, the count, and the cleared
  // field. The row lands at the top of the active column.
  buf = '';
  for (const ch of 'call mom') {
    buf += ch;
    app.text(13, buf);
  }
  assert.deepEqual(app.changes().map(mutation), [
    {
      kind: 'changed',
      node: {
        kind: 'input',
        id: 13,
        parent: 6,
        content: 'call mom',
        style: { color: 'neutral', size: 'medium' },
        width: 12,
      },
      index: 1,
    },
  ]);
  app.inputSubmit(13);
  assert.deepEqual(app.changes().map(mutation), [
    {
      kind: 'changed',
      node: { kind: 'container', id: 116, parent: 4, dir: 'row', align: 'center', gap: 8 },
      index: 0,
    },
    {
      kind: 'changed',
      node: {
        kind: 'button',
        id: 117,
        parent: 116,
        label: '○',
        style: { color: 'neutral', size: 'medium' },
      },
      index: 0,
    },
    {
      kind: 'changed',
      node: {
        kind: 'text',
        id: 118,
        parent: 116,
        content: 'call mom',
        style: { color: 'neutral', size: 'medium' },
      },
      index: 1,
    },
    {
      kind: 'changed',
      node: {
        kind: 'button',
        id: 119,
        parent: 116,
        label: '✕',
        style: { color: 'negative', size: 'medium' },
      },
      index: 2,
    },
    {
      kind: 'changed',
      node: {
        kind: 'text',
        id: 7,
        parent: 6,
        content: '2 left',
        style: { color: 'neutral', size: 'small' },
      },
      index: 0,
    },
    {
      kind: 'changed',
      node: {
        kind: 'input',
        id: 13,
        parent: 6,
        content: '',
        style: { color: 'neutral', size: 'medium' },
        width: 12,
      },
      index: 1,
    },
  ]);

  // No-op events: an unknown click, a tick.
  app.click(99);
  assert.deepEqual(app.changes(), []);
  app.tick();
  assert.deepEqual(app.changes(), []);

  // The WIT bootstrap rule: the whole tree's id'd nodes (the title line
  // adds the row and the link, the switcher its trigger).
  const app2 = await createApp(readFileSync(rel(todoPath)));
  assert.equal(app2.changes().length, 25, 'first-ever changes() should export the whole tree');

  // The embedded path (the world's `embedded`): the host draws the window's
  // title bar, so the component omits its own shared title line.
  const appEmb = await createApp(readFileSync(rel(todoPath)), { embedded: true });
  assert.deepEqual(
    appEmb.view().map(node),
    todo.embeddedSeeded(todoProd),
    'embedded todo should omit the shared title line',
  );

  // No unbounded growth: 60 more view() and 60 changes() calls must not
  // grow memory (both return guest-allocated buffers the host posts back).
  const before = app.memoryPages();
  for (let i = 0; i < 60; i++) {
    app.view();
    app.changes();
  }
  assert.ok(
    app.memoryPages() - before < 4,
    `view()/changes() leaked memory: ${before} -> ${app.memoryPages()} pages`,
  );
  console.log('todo: ok (text input + structural add/remove/re-parent + embedded + leak check)');
}

// ------------------------------------------------------------------ desktop

{
  const navigated = [];
  const app = await createApp(readFileSync(rel(desktopPath)), {
    // An empty registry: the grid stays empty, so the view is the menu bar
    // and the empty grid area. The windowing hooks are wired as the browser
    // page wires them; the empty registry never opens a window.
    registry: [],
    onOpenWindow: () => 10000,
    onNavigate: (h, d, p) => navigated.push([h, d, p]),
  });
  const view = () => app.view().map(node);

  // The menu bar (the shared title line): the name, the host and producer
  // names, the switcher trigger, the help trigger, a spacer, the window
  // count, and the repo link last.
  assert.deepEqual(view(), desktop.initial(desktopProd));

  // The diff channel never carries the id-less nodes (the WIT's identity
  // rule): a first-ever changes() exports the nine id'd ones.
  const app2 = await createApp(readFileSync(rel(desktopPath)), { registry: [] });
  assert.equal(app2.changes().length, 9, "first-ever changes() should export the id'd nodes");

  // view() resets the diff baseline: nothing new since.
  assert.deepEqual(app.changes(), []);

  // The link is the host's, not the component's: the host opens the href,
  // and the component is never told (the WIT). An unknown id is the
  // component's no-op branch: no diff.
  app.click(99);
  assert.deepEqual(app.changes(), []);

  // No unbounded growth: 60 more view() and 60 changes() calls must not
  // grow memory (both return guest-allocated buffers the host posts back).
  const before = app.memoryPages();
  for (let i = 0; i < 60; i++) {
    app.view();
    app.changes();
  }
  assert.ok(
    app.memoryPages() - before < 4,
    `view()/changes() leaked memory: ${before} -> ${app.memoryPages()} pages`,
  );

  // The switcher: the trigger (8) opens the dialog (30 and its pickers). A
  // picker selection updates that picker only; the apply button (34)
  // navigates to the three current values (the WIT's host, demo, producer
  // order). The backdrop (30) closes it (as does the host's close mark).
  app.click(8);
  assert.deepEqual(view(), desktop.switcherOpen(desktopProd));

  app.select(32, 1); // producer: as
  assert.deepEqual(navigated, []);
  assert.deepEqual(view(), desktop.switcherOpen(desktopProd, { producer: 1 }));

  app.select(33, 0); // demo: counter
  assert.deepEqual(navigated, []);
  assert.deepEqual(view(), desktop.switcherOpen(desktopProd, { producer: 1, demo: 0 }));

  app.select(31, 1); // host: tui
  assert.deepEqual(navigated, []);
  assert.deepEqual(view(), desktop.switcherOpen(desktopProd, { host: 1, producer: 1, demo: 0 }));

  app.click(34);
  assert.deepEqual(navigated, [['tui', 'counter', 'as']]);
  assert.deepEqual(view(), desktop.switcherOpen(desktopProd, { host: 1, producer: 1, demo: 0 }));

  app.click(30);
  assert.deepEqual(view(), desktop.initial(desktopProd));
  console.log('desktop: ok (menu bar + switcher + link node + empty grid)');
}

// A non-empty registry: the grid has tiles, and a double-clicked tile opens a
// window. The window-switching chords cycle the z-order — the desktop's
// windowing, driven by the key channel.
{
  let nextHandle = 10000;
  const app = await createApp(readFileSync(rel(desktopPath)), {
    registry: [
      { name: 'counter', data: '{}' },
      { name: 'stopwatch', data: '{}' },
    ],
    onOpenWindow: () => nextHandle++,
  });
  const zOf = (id) => app.view().find((n) => n.id === id)?.z ?? -1;
  const counter = 110000; // handle 10000 + the window node's offset
  const stop = 110001; // handle 10001 + the window node's offset

  // The bootstrap `view()` fetches the registry, so the tiles can open.
  app.view();
  // Two windows: the counter (tile 100) and the stopwatch (tile 101). The
  // last opened sits on top (a higher z).
  app.doubleClick(100);
  app.doubleClick(101);
  assert.ok(zOf(stop) > zOf(counter), 'the last-opened window is frontmost');

  // Control+alt+tab: the frontmost drops below the rest, so the other comes
  // forward.
  app.key('Control+Alt+Tab');
  assert.ok(zOf(counter) > zOf(stop), 'forward: the other window is frontmost');

  // Control+alt+shift+tab: the backmost rises to the front, undoing the
  // forward switch.
  app.key('Control+Alt+Shift+Tab');
  assert.ok(zOf(stop) > zOf(counter), 'reverse: the first frontmost is back');

  console.log('desktop: ok (windowing + the control+alt+tab switch chords)');
}

// The navigate import: the glue decodes three strings from guest memory and
// fires the hook. The desktop block covers the demo-side path (the switcher's
// apply button); this exercises the glue directly with a fake instance.
{
  const navigated = [];
  const hooks = { onNavigate: (h, d, p) => navigated.push([h, d, p]) };
  // A minimal fake instance: the glue reads strings from its memory.
  const mem = new WebAssembly.Memory({ initial: 1 });
  const u8 = new Uint8Array(mem.buffer);
  const enc = new TextEncoder();
  const writeStr = (s, off) => {
    const b = enc.encode(s);
    u8.set(b, off);
    return [off, b.length];
  };
  const [hp, hl] = writeStr('tui', 0);
  const [dp, dl] = writeStr('counter', 16);
  const [pp, pl] = writeStr('rust', 32);
  const fakeInstance = { exports: { memory: mem } };
  const { $root } = appImports(hooks, () => fakeInstance);
  $root.navigate(hp, hl, dp, dl, pp, pl);
  assert.deepEqual(navigated, [['tui', 'counter', 'rust']]);
  console.log('navigate: ok (glue decodes three strings, fires the hook)');
}

console.log('web selftest: all checks passed');
