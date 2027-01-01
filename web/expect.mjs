// The demos' expected views, shared by the two suites that assert on them:
//
//   web/selftest.mjs  the Node ABI selftest — serializes the ABI node list
//                     (its `node()`) into node objects, and compares.
//   e2e/              the Playwright suite — serializes the rendered DOM
//                     (e2e/helpers.mjs) into the same objects, and compares
//                     against the same copy.
//
// A node object is the JSON form of the selftest's node string: the kind,
// the widget id (null when id-less), the parent, and the kind's fields. A
// field at its default value is omitted (a key present means non-default),
// so the two serializers and these expectations stay minimal and in sync.
// `style` is { color, size }. The DOM carries the same facts as the ABI
// node: the widget id in data-id, the kind and the style tokens as waui-*
// classes, the content as text or value, and the input's width in
// data-width. The component's output is the source of truth, and the two
// suites compare against the same copy of it.
//
// Each view is a function of the producer (`rust`/`as`/`wat`): the title
// line's host/demo/producer label is the only producer-dependent part, and
// the three producers emit identical node lists otherwise. The host name is
// always "web" here (both suites run the web host).

// The shared title line's bar row. `chrome` adds the desktop menu bar's
// height, z, and border (a plain demo's row has none).
function titleRow(rowId, { h, z, border } = {}) {
  const o = { kind: 'container', id: rowId, parent: 1, dir: 'row', align: 'center' };
  if (h) o.h = h;
  if (z) o.z = z;
  o.gap = 12;
  o.pad = 16;
  o.stretch = 'main';
  o.bg = 'bar';
  if (border) o.border = border;
  return o;
}

// The title line: the bar row, the "waui" wordmark, one dim label naming
// both the host and the demo (`host: web - {demo} ({producer})`), the demo's
// extras (the desktop's window count), then the GitHub link
// last (the row's trailing edge). The producer and host are the only
// variable fields.
function titleLine(producer, demo, rowId, linkId, chrome = {}, extra = []) {
  return [
    titleRow(rowId, chrome),
    {
      kind: 'text',
      id: null,
      parent: rowId,
      content: 'waui',
      style: { color: 'accent', size: 'large' },
    },
    {
      kind: 'text',
      id: null,
      parent: rowId,
      content: `host: web - ${demo} (${producer})`,
      style: { color: 'dim', size: 'small' },
    },
    ...extra,
    {
      kind: 'link',
      id: linkId,
      parent: rowId,
      label: 'GitHub',
      href: 'https://github.com/mikestaas/waui',
      style: { color: 'accent', size: 'small' },
    },
  ];
}

// The id-less stretch spacer that centers a plain demo's content between the
// title line and the root's edges: a row with Stretch::Cross in the root
// column. The root is always id 1, so one node serves all three demos.
const spacer = {
  kind: 'container',
  id: null,
  parent: 1,
  dir: 'row',
  align: 'center',
  stretch: 'cross',
};

// The switcher's trigger (id 8): a subtle button. Web-host only: the other
// hosts have no page to navigate to. A button, not a link: a link's
// activation is the host's, never reported, so it could not open the dialog.
const switcherTrigger = (rowId) => [
  {
    kind: 'button',
    id: 8,
    parent: rowId,
    label: 'switch demo',
    style: { color: 'accent', size: 'small' },
    subtle: true,
  },
];

// The id-less stretch spacer in the title line's extras: a row with
// Stretch::Main that pushes the GitHub link to the row's trailing edge, so the
// line's contents span the bar's full width. The parent is the bar row, whose
// id (the rowId) differs per demo.
const titleSpacer = (rowId) => ({
  kind: 'container',
  id: null,
  parent: rowId,
  dir: 'row',
  align: 'center',
  stretch: 'main',
});

// A single-page demo's title-line extras: the switcher trigger (web-host only)
// and the stretch spacer. The desktop carries its own extras (its window count
// and its own spacer) and does not use this.
const singlePageExtras = (rowId) => [...switcherTrigger(rowId), titleSpacer(rowId)];

// The counter (crates/demo-counter, assembly/demo-counter).
export const counter = {
  // The initial view: the readout at zero.
  zero: (producer) => [
    {
      kind: 'container',
      id: 1,
      parent: null,
      dir: 'column',
      align: 'center',
      gap: 8,
      stretch: 'both',
    },
    ...titleLine(producer, 'counter', 6, 5, {}, singlePageExtras(6)),
    spacer,
    { kind: 'button', id: 2, parent: 1, label: '+', style: { color: 'positive', size: 'medium' } },
    { kind: 'text', id: 3, parent: 1, content: '0', style: { color: 'neutral', size: 'large' } },
    { kind: 'button', id: 4, parent: 1, label: '-', style: { color: 'negative', size: 'medium' } },
    spacer,
  ],
  // After two decrements: the readout's content and color both change.
  minusOne: (producer) => [
    {
      kind: 'container',
      id: 1,
      parent: null,
      dir: 'column',
      align: 'center',
      gap: 8,
      stretch: 'both',
    },
    ...titleLine(producer, 'counter', 6, 5, {}, singlePageExtras(6)),
    spacer,
    { kind: 'button', id: 2, parent: 1, label: '+', style: { color: 'positive', size: 'medium' } },
    { kind: 'text', id: 3, parent: 1, content: '-1', style: { color: 'negative', size: 'large' } },
    { kind: 'button', id: 4, parent: 1, label: '-', style: { color: 'negative', size: 'medium' } },
    spacer,
  ],
  // The same view the host draws inside a window (the world's `embedded`):
  // the shared title line is omitted, the host's title bar taking its place.
  embeddedZero: (producer) => [
    {
      kind: 'container',
      id: 1,
      parent: null,
      dir: 'column',
      align: 'center',
      gap: 8,
      stretch: 'both',
    },
    spacer,
    { kind: 'button', id: 2, parent: 1, label: '+', style: { color: 'positive', size: 'medium' } },
    { kind: 'text', id: 3, parent: 1, content: '0', style: { color: 'neutral', size: 'large' } },
    { kind: 'button', id: 4, parent: 1, label: '-', style: { color: 'negative', size: 'medium' } },
    spacer,
  ],
  // The switcher dialog open (a click on the trigger, id 8): the content
  // unchanged, the dialog (id 30) and its children appended to the root.
  switcherOpen: (producer, sel = {}) => [
    {
      kind: 'container',
      id: 1,
      parent: null,
      dir: 'column',
      align: 'center',
      gap: 8,
      stretch: 'both',
    },
    ...titleLine(producer, 'counter', 6, 5, {}, singlePageExtras(6)),
    spacer,
    { kind: 'button', id: 2, parent: 1, label: '+', style: { color: 'positive', size: 'medium' } },
    { kind: 'text', id: 3, parent: 1, content: '0', style: { color: 'neutral', size: 'large' } },
    { kind: 'button', id: 4, parent: 1, label: '-', style: { color: 'negative', size: 'medium' } },
    spacer,
    ...switcherDialog(producer, 0, sel),
  ],
};

// The stopwatch (crates/demo-stopwatch, assembly/demo-stopwatch).
export const stopwatch = {
  // The initial view: stopped at zero.
  idle: (producer) => [
    {
      kind: 'container',
      id: 1,
      parent: null,
      dir: 'column',
      align: 'center',
      gap: 8,
      stretch: 'both',
    },
    ...titleLine(producer, 'stopwatch', 6, 5, {}, singlePageExtras(6)),
    spacer,
    { kind: 'text', id: 2, parent: 1, content: '0 ms', style: { color: 'neutral', size: 'large' } },
    {
      kind: 'button',
      id: 3,
      parent: 1,
      label: 'start',
      style: { color: 'positive', size: 'medium' },
    },
    spacer,
  ],
  // The same view the host draws inside a window (the world's `embedded`):
  // the shared title line is omitted, the host's title bar taking its place.
  embeddedIdle: (producer) => [
    {
      kind: 'container',
      id: 1,
      parent: null,
      dir: 'column',
      align: 'center',
      gap: 8,
      stretch: 'both',
    },
    spacer,
    { kind: 'text', id: 2, parent: 1, content: '0 ms', style: { color: 'neutral', size: 'large' } },
    {
      kind: 'button',
      id: 3,
      parent: 1,
      label: 'start',
      style: { color: 'positive', size: 'medium' },
    },
    spacer,
  ],
  // The switcher dialog open (a click on the trigger, id 8): the content
  // unchanged, the dialog (id 30) and its children appended to the root.
  switcherOpen: (producer, sel = {}) => [
    {
      kind: 'container',
      id: 1,
      parent: null,
      dir: 'column',
      align: 'center',
      gap: 8,
      stretch: 'both',
    },
    ...titleLine(producer, 'stopwatch', 6, 5, {}, singlePageExtras(6)),
    spacer,
    { kind: 'text', id: 2, parent: 1, content: '0 ms', style: { color: 'neutral', size: 'large' } },
    {
      kind: 'button',
      id: 3,
      parent: 1,
      label: 'start',
      style: { color: 'positive', size: 'medium' },
    },
    spacer,
    ...switcherDialog(producer, 1, sel),
  ],
};

// The todo list (crates/demo-todo, assembly/demo-todo). The states follow
// the selftest's sequence: seed, type, add, toggle, remove, clear done.
// Each is the same content (the "todos" heading, the active and done
// grids, the input row) with different rows and count; the root, the
// title line, and the spacers are added by the views.
const todoContent = {
  seeded: [
    { kind: 'text', id: 2, parent: 1, content: 'todos', style: { color: 'accent', size: 'large' } },
    { kind: 'container', id: 3, parent: 1, dir: 'column', align: 'start', gap: 8 },
    { kind: 'container', id: 4, parent: 3, dir: 'grid', align: 'start', gap: 8 },
    { kind: 'container', id: 104, parent: 4, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'button',
      id: 105,
      parent: 104,
      label: '○',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'text',
      id: 106,
      parent: 104,
      content: 'walk the dog',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'button',
      id: 107,
      parent: 104,
      label: '✕',
      style: { color: 'negative', size: 'medium' },
    },
    { kind: 'container', id: 100, parent: 4, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'button',
      id: 101,
      parent: 100,
      label: '○',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'text',
      id: 102,
      parent: 100,
      content: 'buy milk',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'button',
      id: 103,
      parent: 100,
      label: '✕',
      style: { color: 'negative', size: 'medium' },
    },
    { kind: 'container', id: 5, parent: 3, dir: 'grid', align: 'start', gap: 8 },
    { kind: 'container', id: 508, parent: 5, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'button',
      id: 109,
      parent: 508,
      label: '✓',
      style: { color: 'positive', size: 'medium' },
    },
    {
      kind: 'text',
      id: 110,
      parent: 508,
      content: 'water plants',
      style: { color: 'warning', size: 'medium' },
    },
    {
      kind: 'button',
      id: 111,
      parent: 508,
      label: '✕',
      style: { color: 'negative', size: 'medium' },
    },
    { kind: 'container', id: 6, parent: 1, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'text',
      id: 7,
      parent: 6,
      content: '2 left',
      style: { color: 'neutral', size: 'small' },
    },
    {
      kind: 'input',
      id: 13,
      parent: 6,
      content: '',
      style: { color: 'neutral', size: 'medium' },
      width: 12,
    },
    {
      kind: 'button',
      id: 9,
      parent: 6,
      label: 'add',
      style: { color: 'positive', size: 'medium' },
    },
    {
      kind: 'button',
      id: 10,
      parent: 6,
      label: 'clear done',
      style: { color: 'negative', size: 'medium' },
    },
  ],
  added: [
    { kind: 'text', id: 2, parent: 1, content: 'todos', style: { color: 'accent', size: 'large' } },
    { kind: 'container', id: 3, parent: 1, dir: 'column', align: 'start', gap: 8 },
    { kind: 'container', id: 4, parent: 3, dir: 'grid', align: 'start', gap: 8 },
    { kind: 'container', id: 112, parent: 4, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'button',
      id: 113,
      parent: 112,
      label: '○',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'text',
      id: 114,
      parent: 112,
      content: 'buy coffee',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'button',
      id: 115,
      parent: 112,
      label: '✕',
      style: { color: 'negative', size: 'medium' },
    },
    { kind: 'container', id: 104, parent: 4, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'button',
      id: 105,
      parent: 104,
      label: '○',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'text',
      id: 106,
      parent: 104,
      content: 'walk the dog',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'button',
      id: 107,
      parent: 104,
      label: '✕',
      style: { color: 'negative', size: 'medium' },
    },
    { kind: 'container', id: 100, parent: 4, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'button',
      id: 101,
      parent: 100,
      label: '○',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'text',
      id: 102,
      parent: 100,
      content: 'buy milk',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'button',
      id: 103,
      parent: 100,
      label: '✕',
      style: { color: 'negative', size: 'medium' },
    },
    { kind: 'container', id: 5, parent: 3, dir: 'grid', align: 'start', gap: 8 },
    { kind: 'container', id: 508, parent: 5, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'button',
      id: 109,
      parent: 508,
      label: '✓',
      style: { color: 'positive', size: 'medium' },
    },
    {
      kind: 'text',
      id: 110,
      parent: 508,
      content: 'water plants',
      style: { color: 'warning', size: 'medium' },
    },
    {
      kind: 'button',
      id: 111,
      parent: 508,
      label: '✕',
      style: { color: 'negative', size: 'medium' },
    },
    { kind: 'container', id: 6, parent: 1, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'text',
      id: 7,
      parent: 6,
      content: '3 left',
      style: { color: 'neutral', size: 'small' },
    },
    {
      kind: 'input',
      id: 13,
      parent: 6,
      content: '',
      style: { color: 'neutral', size: 'medium' },
      width: 12,
    },
    {
      kind: 'button',
      id: 9,
      parent: 6,
      label: 'add',
      style: { color: 'positive', size: 'medium' },
    },
    {
      kind: 'button',
      id: 10,
      parent: 6,
      label: 'clear done',
      style: { color: 'negative', size: 'medium' },
    },
  ],
  afterToggle: [
    { kind: 'text', id: 2, parent: 1, content: 'todos', style: { color: 'accent', size: 'large' } },
    { kind: 'container', id: 3, parent: 1, dir: 'column', align: 'start', gap: 8 },
    { kind: 'container', id: 4, parent: 3, dir: 'grid', align: 'start', gap: 8 },
    { kind: 'container', id: 112, parent: 4, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'button',
      id: 113,
      parent: 112,
      label: '○',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'text',
      id: 114,
      parent: 112,
      content: 'buy coffee',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'button',
      id: 115,
      parent: 112,
      label: '✕',
      style: { color: 'negative', size: 'medium' },
    },
    { kind: 'container', id: 100, parent: 4, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'button',
      id: 101,
      parent: 100,
      label: '○',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'text',
      id: 102,
      parent: 100,
      content: 'buy milk',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'button',
      id: 103,
      parent: 100,
      label: '✕',
      style: { color: 'negative', size: 'medium' },
    },
    { kind: 'container', id: 5, parent: 3, dir: 'grid', align: 'start', gap: 8 },
    { kind: 'container', id: 504, parent: 5, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'button',
      id: 105,
      parent: 504,
      label: '✓',
      style: { color: 'positive', size: 'medium' },
    },
    {
      kind: 'text',
      id: 106,
      parent: 504,
      content: 'walk the dog',
      style: { color: 'warning', size: 'medium' },
    },
    {
      kind: 'button',
      id: 107,
      parent: 504,
      label: '✕',
      style: { color: 'negative', size: 'medium' },
    },
    { kind: 'container', id: 508, parent: 5, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'button',
      id: 109,
      parent: 508,
      label: '✓',
      style: { color: 'positive', size: 'medium' },
    },
    {
      kind: 'text',
      id: 110,
      parent: 508,
      content: 'water plants',
      style: { color: 'warning', size: 'medium' },
    },
    {
      kind: 'button',
      id: 111,
      parent: 508,
      label: '✕',
      style: { color: 'negative', size: 'medium' },
    },
    { kind: 'container', id: 6, parent: 1, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'text',
      id: 7,
      parent: 6,
      content: '2 left',
      style: { color: 'neutral', size: 'small' },
    },
    {
      kind: 'input',
      id: 13,
      parent: 6,
      content: '',
      style: { color: 'neutral', size: 'medium' },
      width: 12,
    },
    {
      kind: 'button',
      id: 9,
      parent: 6,
      label: 'add',
      style: { color: 'positive', size: 'medium' },
    },
    {
      kind: 'button',
      id: 10,
      parent: 6,
      label: 'clear done',
      style: { color: 'negative', size: 'medium' },
    },
  ],
  afterRemove: [
    { kind: 'text', id: 2, parent: 1, content: 'todos', style: { color: 'accent', size: 'large' } },
    { kind: 'container', id: 3, parent: 1, dir: 'column', align: 'start', gap: 8 },
    { kind: 'container', id: 4, parent: 3, dir: 'grid', align: 'start', gap: 8 },
    { kind: 'container', id: 112, parent: 4, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'button',
      id: 113,
      parent: 112,
      label: '○',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'text',
      id: 114,
      parent: 112,
      content: 'buy coffee',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'button',
      id: 115,
      parent: 112,
      label: '✕',
      style: { color: 'negative', size: 'medium' },
    },
    { kind: 'container', id: 5, parent: 3, dir: 'grid', align: 'start', gap: 8 },
    { kind: 'container', id: 504, parent: 5, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'button',
      id: 105,
      parent: 504,
      label: '✓',
      style: { color: 'positive', size: 'medium' },
    },
    {
      kind: 'text',
      id: 106,
      parent: 504,
      content: 'walk the dog',
      style: { color: 'warning', size: 'medium' },
    },
    {
      kind: 'button',
      id: 107,
      parent: 504,
      label: '✕',
      style: { color: 'negative', size: 'medium' },
    },
    { kind: 'container', id: 508, parent: 5, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'button',
      id: 109,
      parent: 508,
      label: '✓',
      style: { color: 'positive', size: 'medium' },
    },
    {
      kind: 'text',
      id: 110,
      parent: 508,
      content: 'water plants',
      style: { color: 'warning', size: 'medium' },
    },
    {
      kind: 'button',
      id: 111,
      parent: 508,
      label: '✕',
      style: { color: 'negative', size: 'medium' },
    },
    { kind: 'container', id: 6, parent: 1, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'text',
      id: 7,
      parent: 6,
      content: '1 left',
      style: { color: 'neutral', size: 'small' },
    },
    {
      kind: 'input',
      id: 13,
      parent: 6,
      content: '',
      style: { color: 'neutral', size: 'medium' },
      width: 12,
    },
    {
      kind: 'button',
      id: 9,
      parent: 6,
      label: 'add',
      style: { color: 'positive', size: 'medium' },
    },
    {
      kind: 'button',
      id: 10,
      parent: 6,
      label: 'clear done',
      style: { color: 'negative', size: 'medium' },
    },
  ],
  afterClear: [
    { kind: 'text', id: 2, parent: 1, content: 'todos', style: { color: 'accent', size: 'large' } },
    { kind: 'container', id: 3, parent: 1, dir: 'column', align: 'start', gap: 8 },
    { kind: 'container', id: 4, parent: 3, dir: 'grid', align: 'start', gap: 8 },
    { kind: 'container', id: 112, parent: 4, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'button',
      id: 113,
      parent: 112,
      label: '○',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'text',
      id: 114,
      parent: 112,
      content: 'buy coffee',
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'button',
      id: 115,
      parent: 112,
      label: '✕',
      style: { color: 'negative', size: 'medium' },
    },
    { kind: 'container', id: 5, parent: 3, dir: 'grid', align: 'start', gap: 8 },
    { kind: 'container', id: 6, parent: 1, dir: 'row', align: 'center', gap: 8 },
    {
      kind: 'text',
      id: 7,
      parent: 6,
      content: '1 left',
      style: { color: 'neutral', size: 'small' },
    },
    {
      kind: 'input',
      id: 13,
      parent: 6,
      content: '',
      style: { color: 'neutral', size: 'medium' },
      width: 12,
    },
    {
      kind: 'button',
      id: 9,
      parent: 6,
      label: 'add',
      style: { color: 'positive', size: 'medium' },
    },
    {
      kind: 'button',
      id: 10,
      parent: 6,
      label: 'clear done',
      style: { color: 'negative', size: 'medium' },
    },
  ],
};

// The todo's seeded view, the base the other states derive from.
const todoSeeded = (producer) => [
  {
    kind: 'container',
    id: 1,
    parent: null,
    dir: 'column',
    align: 'center',
    gap: 8,
    stretch: 'both',
  },
  ...titleLine(producer, 'todo', 12, 11, {}, singlePageExtras(12)),
  spacer,
  ...todoContent.seeded,
  spacer,
];

export const todo = {
  // Seeded: two active (newest first), one done, "2 left".
  seeded: todoSeeded,
  // The seeded view the host draws inside a window (the world's `embedded`):
  // the shared title line is omitted, the host's title bar taking its place.
  embeddedSeeded: (producer) => [
    {
      kind: 'container',
      id: 1,
      parent: null,
      dir: 'column',
      align: 'center',
      gap: 8,
      stretch: 'both',
    },
    spacer,
    ...todoContent.seeded,
    spacer,
  ],
  // The typed buffer, echoed into the field.
  typed: (producer) =>
    todoSeeded(producer).map((n) =>
      n.kind === 'input' && n.id === 13 ? { ...n, content: 'buy coffee' } : n,
    ),
  // "add" with the typed text: the new row at the top of the active column,
  // the count, the cleared field.
  added: (producer) => [
    {
      kind: 'container',
      id: 1,
      parent: null,
      dir: 'column',
      align: 'center',
      gap: 8,
      stretch: 'both',
    },
    ...titleLine(producer, 'todo', 12, 11, {}, singlePageExtras(12)),
    spacer,
    ...todoContent.added,
    spacer,
  ],
  // "walk the dog" toggled: re-added under a new id (504) in the done
  // column, its children re-parented, the count, the old row removed.
  afterToggle: (producer) => [
    {
      kind: 'container',
      id: 1,
      parent: null,
      dir: 'column',
      align: 'center',
      gap: 8,
      stretch: 'both',
    },
    ...titleLine(producer, 'todo', 12, 11, {}, singlePageExtras(12)),
    spacer,
    ...todoContent.afterToggle,
    spacer,
  ],
  // "buy milk" removed: the count, then the row and its children.
  afterRemove: (producer) => [
    {
      kind: 'container',
      id: 1,
      parent: null,
      dir: 'column',
      align: 'center',
      gap: 8,
      stretch: 'both',
    },
    ...titleLine(producer, 'todo', 12, 11, {}, singlePageExtras(12)),
    spacer,
    ...todoContent.afterRemove,
    spacer,
  ],
  // "clear done": only the done rows — the count (the active list) is
  // unchanged, so it is not reported.
  afterClear: (producer) => [
    {
      kind: 'container',
      id: 1,
      parent: null,
      dir: 'column',
      align: 'center',
      gap: 8,
      stretch: 'both',
    },
    ...titleLine(producer, 'todo', 12, 11, {}, singlePageExtras(12)),
    spacer,
    ...todoContent.afterClear,
    spacer,
  ],
  // The switcher dialog open (a click on the trigger, id 8): the content
  // unchanged, the dialog (id 30) and its children appended to the root.
  switcherOpen: (producer, sel = {}) => [
    {
      kind: 'container',
      id: 1,
      parent: null,
      dir: 'column',
      align: 'center',
      gap: 8,
      stretch: 'both',
    },
    ...titleLine(producer, 'todo', 12, 11, {}, singlePageExtras(12)),
    spacer,
    ...todoContent.seeded,
    spacer,
    ...switcherDialog(producer, 2, sel),
  ],
};

// The desktop (crates/demo-desktop, assembly/demo-desktop, wat/demo-desktop),
// with an empty registry. The menu bar is the shared title line plus the demo
// switcher (id 8, web-host only), the help trigger (id 9), and the window
// count; the grid area is empty. Both triggers are subtle buttons.
const menuExtras = [
  ...switcherTrigger(2),
  {
    kind: 'button',
    id: 9,
    parent: 2,
    label: '?',
    style: { color: 'accent', size: 'small' },
    subtle: true,
  },
  { kind: 'container', id: 3, parent: 2, dir: 'row', align: 'center', stretch: 'main' },
  { kind: 'text', id: 4, parent: 2, content: '0 windows', style: { color: 'dim', size: 'small' } },
];

// Each producer pre-selects itself in the producer picker; the host (always
// "web" here) selection is constant across producers. `demoIdx` is the demo
// the view belongs to: the demo picker's default selection. `sel` overrides
// the three selections (a picker's on-select updates its own).
const producerIdx = { rust: 0, as: 1, wat: 2 };
const switcherDialog = (producer, demoIdx, sel = {}) => {
  const host = sel.host ?? 0;
  const producerSel = sel.producer ?? producerIdx[producer];
  const demo = sel.demo ?? demoIdx;
  return [
    { kind: 'dialog', id: 30, parent: 1, dir: 'column', align: 'center' },
    {
      kind: 'text',
      id: null,
      parent: 30,
      content: 'switch demo',
      style: { color: 'accent', size: 'large' },
    },
    { kind: 'container', id: 35, parent: 30, dir: 'grid', align: 'center', gap: 8 },
    { kind: 'container', id: 36, parent: 35, dir: 'column', align: 'center' },
    { kind: 'text', id: null, parent: 36, content: 'host', style: { color: 'dim', size: 'small' } },
    {
      kind: 'picker',
      id: 31,
      parent: 36,
      options: ['web', 'tui', 'iced'],
      selected: host,
      style: { color: 'neutral', size: 'medium' },
    },
    { kind: 'container', id: 37, parent: 35, dir: 'column', align: 'center' },
    {
      kind: 'text',
      id: null,
      parent: 37,
      content: 'producer',
      style: { color: 'dim', size: 'small' },
    },
    {
      kind: 'picker',
      id: 32,
      parent: 37,
      options: ['rust', 'as', 'wat'],
      selected: producerSel,
      style: { color: 'neutral', size: 'medium' },
    },
    { kind: 'container', id: 38, parent: 35, dir: 'column', align: 'center' },
    { kind: 'text', id: null, parent: 38, content: 'demo', style: { color: 'dim', size: 'small' } },
    {
      kind: 'picker',
      id: 33,
      parent: 38,
      options: ['counter', 'stopwatch', 'todo', 'desktop'],
      selected: demo,
      style: { color: 'neutral', size: 'medium' },
    },
    {
      kind: 'button',
      id: 34,
      parent: 30,
      label: 'apply',
      style: { color: 'accent', size: 'medium' },
    },
  ];
};

export const desktop = {
  initial: (producer) => [
    {
      kind: 'container',
      id: 1,
      parent: null,
      dir: 'column',
      align: 'start',
      gap: 8,
      stretch: 'both',
    },
    ...titleLine(producer, 'desktop', 2, 5, { h: 34, z: 1000, border: 'line' }, menuExtras),
    { kind: 'container', id: 6, parent: 1, dir: 'row', align: 'center', stretch: 'both' },
    {
      kind: 'container',
      id: 7,
      parent: 6,
      dir: 'grid',
      align: 'center',
      gap: 28,
      stretch: 'cross',
    },
  ],
  // The switcher dialog open (a click on the trigger, id 8): the menu bar and
  // grid unchanged, the dialog (id 30) and its title, its picker grid (35)
  // with its three columns, appended to the root.
  switcherOpen: (producer, sel = {}) => [
    {
      kind: 'container',
      id: 1,
      parent: null,
      dir: 'column',
      align: 'start',
      gap: 8,
      stretch: 'both',
    },
    ...titleLine(producer, 'desktop', 2, 5, { h: 34, z: 1000, border: 'line' }, menuExtras),
    { kind: 'container', id: 6, parent: 1, dir: 'row', align: 'center', stretch: 'both' },
    {
      kind: 'container',
      id: 7,
      parent: 6,
      dir: 'grid',
      align: 'center',
      gap: 28,
      stretch: 'cross',
    },
    ...switcherDialog(producer, 3, sel),
  ],
};
