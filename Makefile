WASM_TARGET ?= wasm32-unknown-unknown
export WASM_TARGET

# The build grunt-work lives in the waui binary (crates/waui): the same
# external tools, the same paths, the same progress lines. The build targets
# below are thin shims that delegate to it; `cargo run` builds it on demand.
# WASM_TARGET is exported for the binary to read (its default is the same).

.PHONY: components components-as components-wat \
         web web-as web-wat \
         web-test web-test-as web-test-wat \
         host-tui-wasm host-tui-wasm-test host-iced-wasm host-iced-wasm-test \
         site ui-test e2e goldens screenshots fmt fmt-check hooks test

# Build the demo components and lift them into the component model. The
# desktop (demo-desktop) is the multi-component host's component: it is
# built explicitly, not in the demo loop. See crates/waui.
components:
	@cargo run -p waui --quiet -- build rust

# Build the AssemblyScript demos and lift them. The pipeline (jsx → asc →
# patch-env-abort → rename-exports → component embed/new) is documented in
# assembly/README.md. Needs node + `npm install` (asc, babel) and wabt on
# the PATH (the patch step).
components-as:
	@cargo run -p waui --quiet -- build as

# Build the hand-rolled WAT demos and lift them (wat/README.md): the
# scaffolding splices in at each demo's @@INCLUDE markers (wat/splice.mjs)
# before wasm-tools parse. Needs wasm-tools and node on the PATH.
components-wat:
	@cargo run -p waui --quiet -- build wat

# run a demo: cargo run -p waui -- run <demo> <host> [producer]  (or: waui menu)

# One self-contained HTML page per component (the wasm module inlined as
# base64), plus the desktop page (the registry manifest's nine entries). The
# pages run straight from disk — no server, no npm.
web: components components-as components-wat
	@cargo run -p waui --quiet -- web rust

# The same self-contained pages for the AssemblyScript components. The web
# host runs the pre-lift core module, so it consumes the renamed modules
# straight from target/assembly/.
web-as: components components-as components-wat
	@cargo run -p waui --quiet -- web as

# The same self-contained pages for the WAT components (the pre-lift core
# modules in target/wat/).
web-wat: components components-as components-wat
	@cargo run -p waui --quiet -- web wat

# The GitHub Pages site: one index page — ?demo= and ?producer= select the
# module — plus the twelve .wasm modules it fetches, the nine icons, and the
# two browser host pages (tui/, iced/) with the twelve precompiled pulley32
# artifacts they fetch and the registry.json at the root. The pages fetch,
# so the site needs a server; .github/workflows/site.yml deploys it on push
# to main.
site: components components-as components-wat host-tui-wasm host-iced-wasm
	@cargo run -p waui --quiet -- site

# Headless check of the web host's ABI layer (Node): the byte-parity gate,
# against the rust, AssemblyScript, and WAT core modules.
web-test: components
	node web/selftest.mjs

web-test-as: components-as
	node web/selftest.mjs target/assembly/demo-counter-as.wasm target/assembly/demo-stopwatch-as.wasm \
		target/assembly/demo-todo-as.wasm target/assembly/demo-desktop-as.wasm

web-test-wat: components-wat
	node web/selftest.mjs target/wat/demo-counter.wasm target/wat/demo-stopwatch.wasm \
		target/wat/demo-todo.wasm target/wat/demo-desktop.wasm

# The browser TUI host: the wasmtime host as wasm (Pulley interpreter).
# Builds the cdylib (no crossterm, no native binary), runs wasm-bindgen, and
# precompiles the demo components natively for pulley32 — the artifacts the
# page's `run` deserializes. Needs wasm-bindgen on the PATH.
host-tui-wasm: components
	@cargo run -p waui --quiet -- host-wasm tui

# The byte-parity gate: the wasm host's `dump` frame against the native
# `host-tui --dump` frame, per demo (Node). The desktop scenario opens a
# window, so the page's background fetch must have landed: site precompiles
# all twelve artifacts, which the selftest reads.
host-tui-wasm-test: site
	cargo build -p host-tui
	node web/tui/selftest.mjs

# The browser iced host: the wasmtime host as wasm with iced's Web runtime,
# via wasm-bindgen, and the same pulley32 precompiles (the artifact is
# host-independent). Needs wasm-bindgen on the PATH.
host-iced-wasm: components
	@cargo run -p waui --quiet -- host-wasm iced

# The byte-parity gate: the wasm host's `dump` PNG against the native
# `host-iced --dump` PNG, per demo (Node).
host-iced-wasm-test: site
	cargo build -p host-iced
	node web/iced/selftest.mjs

# The tree layer's diff channel, as a standalone module run via Node: the
# structural cases (add, remove, re-parent) plus the bootstrap and id-less
# rules — the AS twin of the Rust `component-ui` unit tests. Needs node +
# `npm install` (asc, babel) and wabt (the patch step).
ui-test:
	@test -x node_modules/.bin/asc || { echo "ui-test needs node/npm — run: npm install"; exit 1; }
	@test -d node_modules/@babel/core || { echo "babel not installed — run: npm install"; exit 1; }
	@mkdir -p target/assembly
	node assembly/jsx.mjs assembly/ui/tree.test.tsx assembly/ui/tree.test.gen.ts || exit 1; \
	npx asc assembly/ui/tree.test.gen.ts --outFile target/assembly/tree-test.raw.wasm \
		-O --noAssert --runtime incremental --memoryBase 65536 --initialMemory 2 || exit 1; \
	node assembly/patch-env-abort.mjs target/assembly/tree-test.raw.wasm target/assembly/tree-test.core.wasm || exit 1; \
	node assembly/ui/tree.test.mjs target/assembly/tree-test.core.wasm

# Browser E2E (Playwright, chromium): the site's index page (the nine demos
# and the desktop, by ?demo=/?producer=) and the two browser host pages,
# served from target/site/. Needs `npm install`, a one-time
# `npx playwright install chromium`, and wasm-bindgen on the PATH.
e2e: site
	@test -d node_modules/@playwright/test || { echo "e2e needs node/npm — run: npm install"; exit 1; }
	npx playwright test $(E2E_ARGS)

# Regenerate the goldens on the CI platform: dispatch the CI workflow with
# its update_snapshots input. The e2e screenshots must render on the runner
# (font rendering is platform-specific), so they cannot be generated
# locally; the run commits the changed goldens to the branch. Needs the gh
# CLI, authenticated.
goldens:
	@command -v gh >/dev/null 2>&1 || { echo "goldens needs the gh CLI (https://cli.github.com/), authenticated"; exit 1; }
	@gh workflow run ci.yml -f update_snapshots=true
	@echo "when green, the run commits the changed goldens to the branch — review the commit; a cancelled run commits nothing (re-dispatch)"

# The README's tui frames, rendered to PNGs via freeze. The web and iced
# frames link straight to their committed goldens. Needs: brew install
# charmbracelet/tap/freeze
screenshots:
	@mkdir -p docs/screenshots
	@./tools/tui-screenshots.sh

# Format all sources: the Rust workspace with rustfmt, and the
# AssemblyScript (assembly/) + web (web/) trees with prettier. The
# prettier scope is .prettierignore; the assemblyscript-prettier
# plugin parses the `@external` imports that plain prettier rejects.
fmt:
	@cargo fmt
	@test -x node_modules/.bin/prettier || { echo "prettier not installed — run: npm install"; exit 1; }
	npx prettier --write .

# `fmt` without writing: fails when any file would change. The
# pre-commit hook (`.githooks`, `make hooks`) gates on this.
fmt-check:
	@cargo fmt --check
	@test -x node_modules/.bin/prettier || { echo "prettier not installed — run: npm install"; exit 1; }
	npx prettier --check .

# Point git at the shared hooks in .githooks/ (idempotent).
hooks:
	git config core.hooksPath .githooks
	@echo "git hooks path: $$(git config core.hooksPath)"

test:
	cargo test
