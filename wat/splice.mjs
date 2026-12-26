// splice.mjs — inline the shared scaffolding fragments into a demo's .wat.
//
// Why: the WAT demos share their scaffolding — the contract types, the session
// globals, and the data-independent functions — via fragments in wat/lib/. Each
// demo's .wat carries one include marker per fragment it uses; this splices each
// fragment in at its marker so the demo still parses to one standard,
// self-contained module. The fragments are not modules on their own (they reach
// the demo's $sw-arena-string, $build, and $switcher-demo), so they are inlined
// before `wasm-tools parse` resolves those forward references.
//
// A marker names its fragment, relative to the demo file's directory:
//
//   ;; @@INCLUDE lib/types.wat @@
//
// The single-page demos carry six markers (types, session, arena, export,
// switcher, single-page); the desktop carries the first five (it keeps its
// own windowing handlers and does not splice single-page.wat). Each fragment
// is written at a zero-indent base; each line is indented to the marker's
// column, so the inlined items line up with the module body.
//
//   node wat/splice.mjs <in.wat> <out.wat>

import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';

const MARKER = /@@INCLUDE\s+(\S+)\s+@@/;

const [inFile, outFile] = process.argv.slice(2);
if (!inFile || !outFile) {
  console.error('usage: node wat/splice.mjs <in.wat> <out.wat>');
  process.exit(2);
}

const inLines = readFileSync(inFile, 'utf8').split('\n');
const base = dirname(resolve(inFile));

// The marker is written as a comment (`;; @@INCLUDE ...@@`); the inlined
// fragment takes the line's leading whitespace as its base indent, not the
// comment prefix.
const out = [];
let spliced = 0;
for (const line of inLines) {
  const m = line.match(MARKER);
  if (!m) {
    out.push(line);
    continue;
  }
  spliced++;
  const frag = readFileSync(resolve(base, m[1]), 'utf8').replace(/\n$/, '').split('\n');
  const pad = line.slice(0, line.search(/[^\s]/));
  for (const f of frag) out.push(f === '' ? '' : pad + f);
}

if (spliced === 0) {
  console.error(`${inFile}: no @@INCLUDE marker found — nothing to splice`);
  process.exit(1);
}

writeFileSync(outFile, out.join('\n'));
console.log(`${inFile} -> ${outFile} (${spliced} fragment${spliced === 1 ? '' : 's'})`);
