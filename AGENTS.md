# Agent notes

## Prose style (comments and docs)

- Short declarative sentences. Facts only; one reason per comment, and only
  for the non-obvious (an ABI offset, a memory band, a language precedence
  trap, a GC retention rule). If the code says it, don't.
- No intensifiers or hedges: "actually", "exactly", "really", "very", "just".
- No "and nothing else", "— which is the point", "accounts for everything",
  or other self-congratulatory clauses; no design rationale repeated across
  a function doc, a header, and a README (state it once, where it belongs).
- No anthropomorphism: nodes and hosts don't "see", "know", or "say".
- No buzzwords or marketing: "powerful", "robust", "seamless", "elegantly".
- "Not implemented" is stated as such in the README, never euphemized.
- When in doubt, cut the sentence; a reader can ask.
- When generating Git commits, do not include any 'Co-Authored-By' trailers or external attributions.

## Working style

- Decide once and execute. Pick the first sound option and run it; do not
  re-evaluate settled choices or compare execution modes in prose.
- A rule is a selector, not a wall: when a rule excludes the options on the
  table, decide over the options that satisfy it. If none remain, report the
  blocker; do not re-justify the excluded options.
- Keep reasoning short and linear. State the action and run the tool; reserve
  deep analysis for failing tests, ABI/memory bugs, or ambiguous specs.
- Cap re-derivation: recomputing a value already computed this session is a
  loop; act on the prior result.
- Ask when the code cannot settle it: a choice that changes external
  behavior, or a TODO item whose scope is ambiguous. Otherwise pick the
  default, proceed, and note what you chose.
- For visual checks, inspect rendered screenshots directly; never decode raw
  pixels or compute geometry manually.
- Finish and commit one atomic task item before planning or sequencing the next.
- For plans, inspect the target symbols first, state the exact files and tests 
  affected, and stop re-evaluating scope once the item's boundary is clear.

## Delegation and decision discipline

- One sub-agent per TODO item, strictly one at a time (the user's Mac cannot
  run two). The main session orchestrates: dispatch, verify the result, move
  on.
- Inline work is justified only for pure git housekeeping, or a task whose
  state the main session already holds and a fresh sub-agent would have to
  rebuild. State which path you took, in one line, and why.
- Scope the user gave is closed. New scope is a new task, not re-litigation
  of what was already decided.
- Act-and-observe beats pre-simulation. For reversible work (git, builds,
  tests), run it and read the output; do not model the consequence tree in
  prose.

## Verification

- Before calling a change done, run these fast gates in the foreground:
  `make components-as`, `make components`, `make components-wat`,
  `make web-test-as`, `make web-test`, `make web-test-wat`, `cargo test`,
  `make ui-test`, `make site`, and a `host-cli` smoke run on the built
  components.
- Changes touching `web/` or `site/` also require `make e2e` (the Playwright
  browser suite). Run it in the foreground with a 10m timeout; do not run
  parallel browser checks against the same dev server while it executes.
- Use Playwright screenshots for visual verification unless the prompt
  explicitly requires a manual check in the OpenCode in-app browser (which
  uses a separate browser profile and does not contend with Playwright).
- The e2e screenshot goldens render on the CI platform (chromium's font
  rendering is platform-specific): never regenerate them locally — dispatch
  the workflow with `update_snapshots` (`make goldens`); the run commits
  the changed goldens. The cargo dump goldens are platform-stable and
  regenerate locally with `UPDATE_GOLDENS=1 cargo test`.
- The web selftest is the byte-parity gate between the Rust, AssemblyScript,
  and WAT demos. Do not weaken an assertion to make a failing check pass;
  extending the gate to cover a new contract field is allowed. The component
  outputs it compares stay the source of truth.

## Multiple sessions

- When other sessions are active in this repo, work in your own git
  worktree, never in the main checkout. "The main checkout is clean"
  is not an exemption.
- Use a worktree, not a scratch directory: a worktree shares the repo's
  history, so `make`, the tests, and the git tooling work unchanged.
- Create one with `git worktree add ../waui-<task> -b <branch>`, then
  move the session there.
- Commit work once it is done and verified. Don't leave finished work
  uncommitted.
