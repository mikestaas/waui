// The demos' expected node strings, shared by the two browser-side and
// Node-side suites that assert on them:
//
//   web/selftest.mjs  the Node ABI selftest — serializes the ABI node list
//                     (its `node()`), against these strings.
//   e2e/              the Playwright suite — serializes the rendered DOM
//                     (e2e/helpers.mjs), against the same strings.
//
// The DOM carries the same facts as the ABI node: the widget id in
// data-id, the kind and the style tokens as waui-* classes, the content as
// text or value, and the input's width in data-width. Both serializers
// produce the selftest's string format, so the expectations live here once:
// the component's output is the source of truth, and the two suites compare
// against the same copy of it.
//
// Each view is a function of the producer (`rust`/`as`/`wat`): the title
// line's host/demo/producer label is the only producer-dependent part, and
// the three producers emit identical node lists otherwise. The host name is
// always "web" here (both suites run the web host).

// The shared title line's bar row. `chrome` adds the desktop menu bar's
// height, z, and border (a plain demo's row has none).
function titleRow(rowId, { h, z, border } = {}) {
  const parts = [`id:${rowId}`, 'parent:1', 'dir:row', 'align:center'];
  if (h) parts.push(`h:${h}`);
  if (z) parts.push(`z:${z}`);
  parts.push('gap:12', 'pad:16', 'stretch:main', 'bg:bar');
  if (border) parts.push(`border:${border}`);
  return `container{${parts.join(',')}}`;
}

// The title line: the bar row, the "waui" wordmark, one dim label naming
// both the host and the demo (`host: web - {demo} ({producer})`), the demo's
// extras (the desktop's window count), then the GitHub link
// last (the row's trailing edge). The producer and host are the only
// variable tokens.
function titleLine(producer, demo, rowId, linkId, chrome = {}, extra = []) {
  return [
    titleRow(rowId, chrome),
    `text{id:null,parent:${rowId},content:"waui",style:accent:large}`,
    `text{id:null,parent:${rowId},content:"host: web - ${demo} (${producer})",style:dim:small}`,
    ...extra,
    `link{id:${linkId},parent:${rowId},label:"GitHub",href:"https://github.com/mikestaas/waui",style:accent:small}`,
  ];
}

// The id-less stretch spacer that centers a plain demo's content between the
// title line and the root's edges: a row with Stretch::Cross in the root
// column. The root is always id 1, so one token serves all three demos.
const spacer = 'container{id:null,parent:1,dir:row,align:center,stretch:cross}';

// The switcher's trigger (id 8): a container (the id, the hit area) around
// an id-less "switch demo" label, with a pointer cursor. Web-host only: the
// other hosts have no page to navigate to. A container, not a link: a link's
// activation is the host's, never reported, so it could not open the dialog.
const switcherTrigger = (rowId) => [
  `container{id:8,parent:${rowId},dir:row,align:center,cursor:pointer}`,
  'text{id:null,parent:8,content:"switch demo",style:dim:small}',
];

// The id-less stretch spacer in the title line's extras: a row with
// Stretch::Main that pushes the GitHub link to the row's trailing edge, so the
// line's contents span the bar's full width. The parent is the bar row, whose
// id (the rowId) differs per demo.
const titleSpacer = (rowId) =>
  `container{id:null,parent:${rowId},dir:row,align:center,stretch:main}`;

// A single-page demo's title-line extras: the switcher trigger (web-host only)
// and the stretch spacer. The desktop carries its own extras (its window count
// and its own spacer) and does not use this.
const singlePageExtras = (rowId) => [...switcherTrigger(rowId), titleSpacer(rowId)];

// The counter (crates/demo-counter, assembly/demo-counter).
export const counter = {
  // The initial view: the readout at zero.
  zero: (producer) => [
    'container{id:1,parent:null,dir:column,align:center,gap:8,stretch:both}',
    ...titleLine(producer, 'counter', 6, 5, {}, singlePageExtras(6)),
    spacer,
    'button{id:2,parent:1,label:"+",style:positive:medium}',
    'text{id:3,parent:1,content:"0",style:neutral:large}',
    'button{id:4,parent:1,label:"-",style:negative:medium}',
    spacer,
  ],
  // After two decrements: the readout's content and color both change.
  minusOne: (producer) => [
    'container{id:1,parent:null,dir:column,align:center,gap:8,stretch:both}',
    ...titleLine(producer, 'counter', 6, 5, {}, singlePageExtras(6)),
    spacer,
    'button{id:2,parent:1,label:"+",style:positive:medium}',
    'text{id:3,parent:1,content:"-1",style:negative:large}',
    'button{id:4,parent:1,label:"-",style:negative:medium}',
    spacer,
  ],
  // The same view the host draws inside a window (the world's `embedded`):
  // the shared title line is omitted, the host's title bar taking its place.
  embeddedZero: (producer) => [
    'container{id:1,parent:null,dir:column,align:center,gap:8,stretch:both}',
    spacer,
    'button{id:2,parent:1,label:"+",style:positive:medium}',
    'text{id:3,parent:1,content:"0",style:neutral:large}',
    'button{id:4,parent:1,label:"-",style:negative:medium}',
    spacer,
  ],
  // The switcher dialog open (a click on the trigger, id 8): the content
  // unchanged, the dialog (id 30) and its children appended to the root.
  switcherOpen: (producer, sel = {}) => [
    'container{id:1,parent:null,dir:column,align:center,gap:8,stretch:both}',
    ...titleLine(producer, 'counter', 6, 5, {}, singlePageExtras(6)),
    spacer,
    'button{id:2,parent:1,label:"+",style:positive:medium}',
    'text{id:3,parent:1,content:"0",style:neutral:large}',
    'button{id:4,parent:1,label:"-",style:negative:medium}',
    spacer,
    ...switcherDialog(producer, 0, sel),
  ],
};

// The stopwatch (crates/demo-stopwatch, assembly/demo-stopwatch).
export const stopwatch = {
  // The initial view: stopped at zero.
  idle: (producer) => [
    'container{id:1,parent:null,dir:column,align:center,gap:8,stretch:both}',
    ...titleLine(producer, 'stopwatch', 6, 5, {}, singlePageExtras(6)),
    spacer,
    'text{id:2,parent:1,content:"0 ms",style:neutral:large}',
    'button{id:3,parent:1,label:"start",style:positive:medium}',
    spacer,
  ],
  // The same view the host draws inside a window (the world's `embedded`):
  // the shared title line is omitted, the host's title bar taking its place.
  embeddedIdle: (producer) => [
    'container{id:1,parent:null,dir:column,align:center,gap:8,stretch:both}',
    spacer,
    'text{id:2,parent:1,content:"0 ms",style:neutral:large}',
    'button{id:3,parent:1,label:"start",style:positive:medium}',
    spacer,
  ],
  // The switcher dialog open (a click on the trigger, id 8): the content
  // unchanged, the dialog (id 30) and its children appended to the root.
  switcherOpen: (producer, sel = {}) => [
    'container{id:1,parent:null,dir:column,align:center,gap:8,stretch:both}',
    ...titleLine(producer, 'stopwatch', 6, 5, {}, singlePageExtras(6)),
    spacer,
    'text{id:2,parent:1,content:"0 ms",style:neutral:large}',
    'button{id:3,parent:1,label:"start",style:positive:medium}',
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
    'text{id:2,parent:1,content:"todos",style:accent:large}',
    'container{id:3,parent:1,dir:column,align:start,gap:8}',
    'container{id:4,parent:3,dir:grid,align:start,gap:8}',
    'container{id:104,parent:4,dir:row,align:center,gap:8}',
    'button{id:105,parent:104,label:"○",style:neutral:medium}',
    'text{id:106,parent:104,content:"walk the dog",style:neutral:medium}',
    'button{id:107,parent:104,label:"✕",style:negative:medium}',
    'container{id:100,parent:4,dir:row,align:center,gap:8}',
    'button{id:101,parent:100,label:"○",style:neutral:medium}',
    'text{id:102,parent:100,content:"buy milk",style:neutral:medium}',
    'button{id:103,parent:100,label:"✕",style:negative:medium}',
    'container{id:5,parent:3,dir:grid,align:start,gap:8}',
    'container{id:508,parent:5,dir:row,align:center,gap:8}',
    'button{id:109,parent:508,label:"✓",style:positive:medium}',
    'text{id:110,parent:508,content:"water plants",style:warning:medium}',
    'button{id:111,parent:508,label:"✕",style:negative:medium}',
    'container{id:6,parent:1,dir:row,align:center,gap:8}',
    'text{id:7,parent:6,content:"2 left",style:neutral:small}',
    'input{id:13,parent:6,content:"",style:neutral:medium,width:12}',
    'button{id:9,parent:6,label:"add",style:positive:medium}',
    'button{id:10,parent:6,label:"clear done",style:negative:medium}',
  ],
  added: [
    'text{id:2,parent:1,content:"todos",style:accent:large}',
    'container{id:3,parent:1,dir:column,align:start,gap:8}',
    'container{id:4,parent:3,dir:grid,align:start,gap:8}',
    'container{id:112,parent:4,dir:row,align:center,gap:8}',
    'button{id:113,parent:112,label:"○",style:neutral:medium}',
    'text{id:114,parent:112,content:"buy coffee",style:neutral:medium}',
    'button{id:115,parent:112,label:"✕",style:negative:medium}',
    'container{id:104,parent:4,dir:row,align:center,gap:8}',
    'button{id:105,parent:104,label:"○",style:neutral:medium}',
    'text{id:106,parent:104,content:"walk the dog",style:neutral:medium}',
    'button{id:107,parent:104,label:"✕",style:negative:medium}',
    'container{id:100,parent:4,dir:row,align:center,gap:8}',
    'button{id:101,parent:100,label:"○",style:neutral:medium}',
    'text{id:102,parent:100,content:"buy milk",style:neutral:medium}',
    'button{id:103,parent:100,label:"✕",style:negative:medium}',
    'container{id:5,parent:3,dir:grid,align:start,gap:8}',
    'container{id:508,parent:5,dir:row,align:center,gap:8}',
    'button{id:109,parent:508,label:"✓",style:positive:medium}',
    'text{id:110,parent:508,content:"water plants",style:warning:medium}',
    'button{id:111,parent:508,label:"✕",style:negative:medium}',
    'container{id:6,parent:1,dir:row,align:center,gap:8}',
    'text{id:7,parent:6,content:"3 left",style:neutral:small}',
    'input{id:13,parent:6,content:"",style:neutral:medium,width:12}',
    'button{id:9,parent:6,label:"add",style:positive:medium}',
    'button{id:10,parent:6,label:"clear done",style:negative:medium}',
  ],
  afterToggle: [
    'text{id:2,parent:1,content:"todos",style:accent:large}',
    'container{id:3,parent:1,dir:column,align:start,gap:8}',
    'container{id:4,parent:3,dir:grid,align:start,gap:8}',
    'container{id:112,parent:4,dir:row,align:center,gap:8}',
    'button{id:113,parent:112,label:"○",style:neutral:medium}',
    'text{id:114,parent:112,content:"buy coffee",style:neutral:medium}',
    'button{id:115,parent:112,label:"✕",style:negative:medium}',
    'container{id:100,parent:4,dir:row,align:center,gap:8}',
    'button{id:101,parent:100,label:"○",style:neutral:medium}',
    'text{id:102,parent:100,content:"buy milk",style:neutral:medium}',
    'button{id:103,parent:100,label:"✕",style:negative:medium}',
    'container{id:5,parent:3,dir:grid,align:start,gap:8}',
    'container{id:504,parent:5,dir:row,align:center,gap:8}',
    'button{id:105,parent:504,label:"✓",style:positive:medium}',
    'text{id:106,parent:504,content:"walk the dog",style:warning:medium}',
    'button{id:107,parent:504,label:"✕",style:negative:medium}',
    'container{id:508,parent:5,dir:row,align:center,gap:8}',
    'button{id:109,parent:508,label:"✓",style:positive:medium}',
    'text{id:110,parent:508,content:"water plants",style:warning:medium}',
    'button{id:111,parent:508,label:"✕",style:negative:medium}',
    'container{id:6,parent:1,dir:row,align:center,gap:8}',
    'text{id:7,parent:6,content:"2 left",style:neutral:small}',
    'input{id:13,parent:6,content:"",style:neutral:medium,width:12}',
    'button{id:9,parent:6,label:"add",style:positive:medium}',
    'button{id:10,parent:6,label:"clear done",style:negative:medium}',
  ],
  afterRemove: [
    'text{id:2,parent:1,content:"todos",style:accent:large}',
    'container{id:3,parent:1,dir:column,align:start,gap:8}',
    'container{id:4,parent:3,dir:grid,align:start,gap:8}',
    'container{id:112,parent:4,dir:row,align:center,gap:8}',
    'button{id:113,parent:112,label:"○",style:neutral:medium}',
    'text{id:114,parent:112,content:"buy coffee",style:neutral:medium}',
    'button{id:115,parent:112,label:"✕",style:negative:medium}',
    'container{id:5,parent:3,dir:grid,align:start,gap:8}',
    'container{id:504,parent:5,dir:row,align:center,gap:8}',
    'button{id:105,parent:504,label:"✓",style:positive:medium}',
    'text{id:106,parent:504,content:"walk the dog",style:warning:medium}',
    'button{id:107,parent:504,label:"✕",style:negative:medium}',
    'container{id:508,parent:5,dir:row,align:center,gap:8}',
    'button{id:109,parent:508,label:"✓",style:positive:medium}',
    'text{id:110,parent:508,content:"water plants",style:warning:medium}',
    'button{id:111,parent:508,label:"✕",style:negative:medium}',
    'container{id:6,parent:1,dir:row,align:center,gap:8}',
    'text{id:7,parent:6,content:"1 left",style:neutral:small}',
    'input{id:13,parent:6,content:"",style:neutral:medium,width:12}',
    'button{id:9,parent:6,label:"add",style:positive:medium}',
    'button{id:10,parent:6,label:"clear done",style:negative:medium}',
  ],
  afterClear: [
    'text{id:2,parent:1,content:"todos",style:accent:large}',
    'container{id:3,parent:1,dir:column,align:start,gap:8}',
    'container{id:4,parent:3,dir:grid,align:start,gap:8}',
    'container{id:112,parent:4,dir:row,align:center,gap:8}',
    'button{id:113,parent:112,label:"○",style:neutral:medium}',
    'text{id:114,parent:112,content:"buy coffee",style:neutral:medium}',
    'button{id:115,parent:112,label:"✕",style:negative:medium}',
    'container{id:5,parent:3,dir:grid,align:start,gap:8}',
    'container{id:6,parent:1,dir:row,align:center,gap:8}',
    'text{id:7,parent:6,content:"1 left",style:neutral:small}',
    'input{id:13,parent:6,content:"",style:neutral:medium,width:12}',
    'button{id:9,parent:6,label:"add",style:positive:medium}',
    'button{id:10,parent:6,label:"clear done",style:negative:medium}',
  ],
};

// The todo's seeded view, the base the other states derive from.
const todoSeeded = (producer) => [
  'container{id:1,parent:null,dir:column,align:center,gap:8,stretch:both}',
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
    'container{id:1,parent:null,dir:column,align:center,gap:8,stretch:both}',
    spacer,
    ...todoContent.seeded,
    spacer,
  ],
  // The typed buffer, echoed into the field.
  typed: (producer) =>
    todoSeeded(producer).map((s) =>
      s.startsWith('input{id:13,') ? s.replace('content:""', 'content:"buy coffee"') : s,
    ),
  // "add" with the typed text: the new row at the top of the active column,
  // the count, the cleared field.
  added: (producer) => [
    'container{id:1,parent:null,dir:column,align:center,gap:8,stretch:both}',
    ...titleLine(producer, 'todo', 12, 11, {}, singlePageExtras(12)),
    spacer,
    ...todoContent.added,
    spacer,
  ],
  // "walk the dog" toggled: re-added under a new id (504) in the done
  // column, its children re-parented, the count, the old row removed.
  afterToggle: (producer) => [
    'container{id:1,parent:null,dir:column,align:center,gap:8,stretch:both}',
    ...titleLine(producer, 'todo', 12, 11, {}, singlePageExtras(12)),
    spacer,
    ...todoContent.afterToggle,
    spacer,
  ],
  // "buy milk" removed: the count, then the row and its children.
  afterRemove: (producer) => [
    'container{id:1,parent:null,dir:column,align:center,gap:8,stretch:both}',
    ...titleLine(producer, 'todo', 12, 11, {}, singlePageExtras(12)),
    spacer,
    ...todoContent.afterRemove,
    spacer,
  ],
  // "clear done": only the done rows — the count (the active list) is
  // unchanged, so it is not reported.
  afterClear: (producer) => [
    'container{id:1,parent:null,dir:column,align:center,gap:8,stretch:both}',
    ...titleLine(producer, 'todo', 12, 11, {}, singlePageExtras(12)),
    spacer,
    ...todoContent.afterClear,
    spacer,
  ],
  // The switcher dialog open (a click on the trigger, id 8): the content
  // unchanged, the dialog (id 30) and its children appended to the root.
  switcherOpen: (producer, sel = {}) => [
    'container{id:1,parent:null,dir:column,align:center,gap:8,stretch:both}',
    ...titleLine(producer, 'todo', 12, 11, {}, singlePageExtras(12)),
    spacer,
    ...todoContent.seeded,
    spacer,
    ...switcherDialog(producer, 2, sel),
  ],
};

// The desktop (crates/demo-desktop, assembly/demo-desktop, wat/demo-desktop),
// with an empty registry. The menu bar is the shared title line plus the demo
// switcher (id 8: a container around its id-less label, web-host only), the
// help trigger (id 9: a container around its id-less glyph), and the window
// count; the grid area is empty.
const menuExtras = [
  ...switcherTrigger(2),
  'container{id:9,parent:2,dir:row,align:center,cursor:pointer}',
  'text{id:null,parent:9,content:"?",style:dim:small}',
  'container{id:3,parent:2,dir:row,align:center,stretch:main}',
  'text{id:4,parent:2,content:"0 windows",style:dim:small}',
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
    'dialog{id:30,parent:1,dir:column,align:center}',
    'text{id:null,parent:30,content:"switch demo",style:accent:large}',
    'container{id:35,parent:30,dir:grid,align:center,gap:8}',
    'container{id:36,parent:35,dir:column,align:center}',
    'text{id:null,parent:36,content:"host",style:dim:small}',
    `picker{id:31,parent:36,options:["web","tui","iced"],selected:${host},style:neutral:medium}`,
    'container{id:37,parent:35,dir:column,align:center}',
    'text{id:null,parent:37,content:"producer",style:dim:small}',
    `picker{id:32,parent:37,options:["rust","as","wat"],selected:${producerSel},style:neutral:medium}`,
    'container{id:38,parent:35,dir:column,align:center}',
    'text{id:null,parent:38,content:"demo",style:dim:small}',
    `picker{id:33,parent:38,options:["counter","stopwatch","todo","desktop"],selected:${demo},style:neutral:medium}`,
    'button{id:34,parent:30,label:"apply",style:accent:medium}',
  ];
};

export const desktop = {
  initial: (producer) => [
    'container{id:1,parent:null,dir:column,align:start,gap:8,stretch:both}',
    ...titleLine(producer, 'desktop', 2, 5, { h: 34, z: 1000, border: 'line' }, menuExtras),
    'container{id:6,parent:1,dir:row,align:center,stretch:both}',
    'container{id:7,parent:6,dir:grid,align:center,gap:28,stretch:cross}',
  ],
  // The switcher dialog open (a click on the trigger, id 8): the menu bar and
  // grid unchanged, the dialog (id 30) and its title, its picker grid (35)
  // with its three columns, appended to the root.
  switcherOpen: (producer, sel = {}) => [
    'container{id:1,parent:null,dir:column,align:start,gap:8,stretch:both}',
    ...titleLine(producer, 'desktop', 2, 5, { h: 34, z: 1000, border: 'line' }, menuExtras),
    'container{id:6,parent:1,dir:row,align:center,stretch:both}',
    'container{id:7,parent:6,dir:grid,align:center,gap:28,stretch:cross}',
    ...switcherDialog(producer, 3, sel),
  ],
};
