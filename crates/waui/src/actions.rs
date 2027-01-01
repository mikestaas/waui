//! The Makefile's build grunt-work: the same external tools, the same
//! arguments, the same file paths, and the same progress lines.
//!
//! Every action runs from the repo root; its paths are relative. The rust
//! wasm target is the `WASM_TARGET` environment variable (the Makefile
//! exports it), defaulting to wasm32-unknown-unknown.

use std::path::Path;
use std::process::Command;

// The three standalone demos. The desktop (demo-desktop) is the
// multi-component host's component: it is built explicitly, not in the demo
// loop, because the loop's names are the standalone demos only.
pub const COMPONENTS: [&str; 3] = ["demo-counter", "demo-stopwatch", "demo-todo"];

// The desktop's nine icons, in their demos' source trees (the registry's
// canonical paths). The web pages and the site copy them to their own flat
// icons/ set.
const ICONS: [&str; 9] = [
    "crates/demo-counter/counter-rust.svg",
    "crates/demo-stopwatch/stopwatch-rust.svg",
    "crates/demo-todo/todo-rust.svg",
    "assembly/demo-counter/counter-as.svg",
    "assembly/demo-stopwatch/stopwatch-as.svg",
    "assembly/demo-todo/todo-as.svg",
    "wat/counter-wat.svg",
    "wat/stopwatch-wat.svg",
    "wat/todo-wat.svg",
];

// The AS build's export renames (assembly/rename-exports.mjs): the
// contract's hyphenated names for the demos' camelCase handlers.
const AS_RENAMES: [&str; 11] = [
    "onclick=on-click",
    "ontext=on-text",
    "ontick=on-tick",
    "oninputsubmit=on-input-submit",
    "onselect=on-select",
    "ondoubleclick=on-double-click",
    "onwindowclose=on-window-close",
    "onpointerdown=on-pointer-down",
    "onpointermove=on-pointer-move",
    "onpointerup=on-pointer-up",
    "onkey=on-key",
];

/// The rust wasm target: the `WASM_TARGET` environment variable, or the
/// Makefile's default.
pub fn wasm_target() -> String {
    std::env::var("WASM_TARGET").unwrap_or_else(|_| "wasm32-unknown-unknown".to_string())
}

/// The demos: the three standalone ones, plus the desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Demo {
    Counter,
    Stopwatch,
    Todo,
    Desktop,
}

impl Demo {
    pub const ALL: [Demo; 4] = [Demo::Counter, Demo::Stopwatch, Demo::Todo, Demo::Desktop];

    pub fn parse(s: &str) -> Option<Demo> {
        match s {
            "counter" => Some(Demo::Counter),
            "stopwatch" => Some(Demo::Stopwatch),
            "todo" => Some(Demo::Todo),
            "desktop" => Some(Demo::Desktop),
            _ => None,
        }
    }

    /// The demo name in a component path: `demo-counter`.
    pub fn name(self) -> &'static str {
        match self {
            Demo::Counter => "counter",
            Demo::Stopwatch => "stopwatch",
            Demo::Todo => "todo",
            Demo::Desktop => "desktop",
        }
    }
}

/// The hosts: the three native renderers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Host {
    Cli,
    Tui,
    Iced,
}

impl Host {
    pub const ALL: [Host; 3] = [Host::Cli, Host::Tui, Host::Iced];

    pub fn parse(s: &str) -> Option<Host> {
        match s {
            "cli" => Some(Host::Cli),
            "tui" => Some(Host::Tui),
            "iced" => Some(Host::Iced),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Host::Cli => "cli",
            Host::Tui => "tui",
            Host::Iced => "iced",
        }
    }

    /// The host package: `host-cli`.
    pub fn package(self) -> &'static str {
        match self {
            Host::Cli => "host-cli",
            Host::Tui => "host-tui",
            Host::Iced => "host-iced",
        }
    }

    /// The host cdylib name: `host_tui`.
    pub fn lib(self) -> &'static str {
        match self {
            Host::Cli => "host_cli",
            Host::Tui => "host_tui",
            Host::Iced => "host_iced",
        }
    }
}

/// The producers: the three source languages of the demo components.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Producer {
    Rust,
    As,
    Wat,
}

impl Producer {
    pub const ALL: [Producer; 3] = [Producer::Rust, Producer::As, Producer::Wat];

    pub fn parse(s: &str) -> Option<Producer> {
        match s {
            "rust" => Some(Producer::Rust),
            "as" => Some(Producer::As),
            "wat" => Some(Producer::Wat),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Producer::Rust => "rust",
            Producer::As => "as",
            Producer::Wat => "wat",
        }
    }

    /// The producer's suffix in a component name: `` (rust), `-as`, `-wat`.
    pub fn suffix(self) -> &'static str {
        match self {
            Producer::Rust => "",
            Producer::As => "-as",
            Producer::Wat => "-wat",
        }
    }
}

/// A lifted demo component: `target/components/demo-<demo><suffix>.component.wasm`.
pub fn component_path(demo: Demo, producer: Producer) -> String {
    format!(
        "target/components/demo-{}{}.component.wasm",
        demo.name(),
        producer.suffix()
    )
}

/// The `cargo run -p host-<host> --` arguments for a demo: the registry
/// manifest only when the demo is the desktop (it reads all nine entries),
/// then the component.
pub fn run_command(demo: Demo, host: Host, producer: Producer) -> Vec<String> {
    let mut args = vec![
        "run".to_string(),
        "-p".to_string(),
        host.package().to_string(),
        "--".to_string(),
    ];
    if demo == Demo::Desktop {
        args.push("--registry".to_string());
        args.push("registry.json".to_string());
    }
    args.push(component_path(demo, producer));
    args
}

/// Run a child with inherited stdio; a non-zero exit is an error.
fn sh(program: &str, args: &[String]) -> Result<(), String> {
    let status = Command::new(program)
        .args(args)
        .status()
        .map_err(|e| format!("cannot run {program}: {e}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} exited with {status}"))
    }
}

/// Print a command before running it, the way make prints an un-suppressed
/// recipe line.
fn print_cmd(program: &str, args: &[String]) {
    let mut line = program.to_string();
    for a in args {
        line.push(' ');
        line.push_str(a);
    }
    println!("{line}");
}

/// Print the Makefile recipe's inline `#` comment lines, the ones make
/// echoed to the terminal (it prints every un-suppressed recipe line,
/// comments included). Keeps the binary's output identical to the old
/// recipe's.
fn comment(lines: &[&str]) {
    for l in lines {
        println!("{l}");
    }
}

/// `command -v <cmd>`: the command is a file on the PATH.
fn on_path(cmd: &str) -> bool {
    std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).any(|dir| is_executable_file(&dir.join(cmd))))
        .unwrap_or(false)
}

#[cfg(unix)]
fn is_executable_file(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata()
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn is_executable_file(p: &Path) -> bool {
    p.is_file()
}

/// `mkdir -p` and friends, with an error message that names the path.
fn mkdir(dir: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("mkdir {dir}: {e}"))
}

/// `cp` of one file: when the destination is a directory the file lands in
/// it under its own name; otherwise it is a file path.
fn cp(src: &str, dest: &str) -> Result<(), String> {
    let dest = Path::new(dest);
    let dest = if dest.is_dir() {
        dest.join(Path::new(src).file_name().unwrap())
    } else {
        dest.to_path_buf()
    };
    std::fs::copy(src, &dest)
        .map(|_| ())
        .map_err(|e| format!("cp {src} {dest:?}: {e}"))
}

/// The demos' icons into a flat `icons/` directory.
fn copy_icons(dir: &str) -> Result<(), String> {
    for icon in ICONS {
        cp(icon, dir)?;
    }
    Ok(())
}

/// `components`: build the rust demos and lift them into the component model.
pub fn build_rust() -> Result<(), String> {
    let target = wasm_target();
    mkdir("target/components")?;
    for c in COMPONENTS {
        println!("==> building {c} (wasm32)");
        sh(
            "cargo",
            &[
                "build".into(),
                "-p".into(),
                c.into(),
                "--release".into(),
                "--target".into(),
                target.clone(),
            ],
        )?;
        let lib = c.replace('-', "_");
        sh(
            "wasm-tools",
            &[
                "component".into(),
                "new".into(),
                format!("target/{target}/release/{lib}.wasm"),
                "--output".into(),
                format!("target/components/{c}.component.wasm"),
            ],
        )?;
    }
    println!("==> building demo-desktop (wasm32)");
    sh(
        "cargo",
        &[
            "build".into(),
            "-p".into(),
            "demo-desktop".into(),
            "--release".into(),
            "--target".into(),
            target.clone(),
        ],
    )?;
    sh(
        "wasm-tools",
        &[
            "component".into(),
            "new".into(),
            format!("target/{target}/release/demo_desktop.wasm"),
            "--output".into(),
            "target/components/demo-desktop.component.wasm".into(),
        ],
    )?;
    println!("wrote target/components/*.component.wasm");
    Ok(())
}

/// `components-as`: the AssemblyScript demos through the same pipeline
/// (assembly/README.md): jsx → asc → patch-env-abort → rename-exports →
/// component embed/new.
pub fn build_as() -> Result<(), String> {
    if !on_path("node") {
        return Err("components-as needs node/npm — run: npm install".into());
    }
    if !is_executable_file(Path::new("node_modules/.bin/asc")) {
        return Err("assemblyscript not installed — run: npm install".into());
    }
    if !Path::new("node_modules/@babel/core").is_dir() {
        return Err("babel not installed — run: npm install".into());
    }
    mkdir("target/assembly")?;
    mkdir("target/components")?;
    for c in COMPONENTS.iter().copied().chain(["demo-desktop"]) {
        if c == "demo-desktop" {
            comment(&["# The desktop, the same pipeline (see the components target)."]);
        }
        println!("==> building {c} (assemblyscript)");
        sh(
            "node",
            &[
                "assembly/jsx.mjs".into(),
                format!("assembly/{c}/index.tsx"),
                format!("assembly/{c}/index.gen.ts"),
            ],
        )?;
        sh(
            "npx",
            &[
                "asc".into(),
                format!("assembly/{c}/index.gen.ts"),
                "--outFile".into(),
                format!("target/assembly/{c}.raw.wasm"),
                "-O".into(),
                "--noAssert".into(),
                "--runtime".into(),
                "incremental".into(),
                "--memoryBase".into(),
                "65536".into(),
                "--initialMemory".into(),
                "2".into(),
            ],
        )?;
        sh(
            "node",
            &[
                "assembly/patch-env-abort.mjs".into(),
                format!("target/assembly/{c}.raw.wasm"),
                format!("target/assembly/{c}.core.wasm"),
            ],
        )?;
        let mut renames = vec![
            "assembly/rename-exports.mjs".to_string(),
            format!("target/assembly/{c}.core.wasm"),
            format!("target/assembly/{c}-as.wasm"),
        ];
        renames.extend(AS_RENAMES.iter().map(|s| s.to_string()));
        sh("node", &renames)?;
        sh(
            "wasm-tools",
            &[
                "component".into(),
                "embed".into(),
                "wit/".into(),
                format!("target/assembly/{c}-as.wasm"),
                "--world".into(),
                "app".into(),
                "--output".into(),
                format!("target/assembly/{c}-as.embedded.wasm"),
            ],
        )?;
        sh(
            "wasm-tools",
            &[
                "component".into(),
                "new".into(),
                format!("target/assembly/{c}-as.embedded.wasm"),
                "--output".into(),
                format!("target/components/{c}-as.component.wasm"),
            ],
        )?;
    }
    println!("wrote target/components/*-as.component.wasm (core modules in target/assembly/)");
    Ok(())
}

/// `components-wat`: the hand-rolled WAT demos through the splice
/// (wat/splice.mjs) → parse → component embed/new pipeline (wat/README.md).
pub fn build_wat() -> Result<(), String> {
    if !on_path("wasm-tools") {
        return Err("components-wat needs wasm-tools on the PATH".into());
    }
    if !on_path("node") {
        return Err("components-wat needs node (the splice) on the PATH".into());
    }
    mkdir("target/wat")?;
    mkdir("target/components")?;
    for c in COMPONENTS.iter().copied().chain(["demo-desktop"]) {
        if c == "demo-desktop" {
            comment(&[
                "# The desktop, the same pipeline (see the components target). It splices",
                "# the five core fragments (not single-page.wat; it keeps its windowing",
                "# handlers and scratch-based host-name fetch) and parses the spliced file.",
            ]);
        }
        println!("==> building {c} (wat)");
        sh(
            "node",
            &[
                "wat/splice.mjs".into(),
                format!("wat/{c}.wat"),
                format!("target/wat/{c}.spliced.wat"),
            ],
        )?;
        sh(
            "wasm-tools",
            &[
                "parse".into(),
                format!("target/wat/{c}.spliced.wat"),
                "--output".into(),
                format!("target/wat/{c}.wasm"),
            ],
        )?;
        sh(
            "wasm-tools",
            &[
                "component".into(),
                "embed".into(),
                "wit/".into(),
                format!("target/wat/{c}.wasm"),
                "--world".into(),
                "app".into(),
                "--output".into(),
                format!("target/wat/{c}-wat.embedded.wasm"),
            ],
        )?;
        sh(
            "wasm-tools",
            &[
                "component".into(),
                "new".into(),
                format!("target/wat/{c}-wat.embedded.wasm"),
                "--output".into(),
                format!("target/components/{c}-wat.component.wasm"),
            ],
        )?;
    }
    println!("wrote target/components/*-wat.component.wasm (core modules in target/wat/)");
    Ok(())
}

/// `build <rust|as|wat|all>`: the three producers, or all of them.
pub fn build(producer: &str) -> Result<(), String> {
    match producer {
        "rust" => build_rust(),
        "as" => build_as(),
        "wat" => build_wat(),
        "all" => {
            build_rust()?;
            build_as()?;
            build_wat()
        }
        other => Err(format!(
            "unknown producer {other:?} — one of rust|as|wat|all"
        )),
    }
}

/// The web pages' icon set: the demos' own files, copied to target/web/icons/.
fn reset_web_icons() -> Result<(), String> {
    mkdir("target/web")?;
    std::fs::remove_dir_all("target/web/icons").ok();
    mkdir("target/web/icons")?;
    copy_icons("target/web/icons")
}

/// `web`: one self-contained HTML page per rust component (the wasm module
/// inlined as base64), plus the desktop page.
pub fn web_rust() -> Result<(), String> {
    let target = wasm_target();
    reset_web_icons()?;
    for c in COMPONENTS {
        let lib = c.replace('-', "_");
        sh(
            "node",
            &[
                "web/build.mjs".into(),
                format!("target/{target}/release/{lib}.wasm"),
                format!("target/web/{c}.html"),
            ],
        )?;
    }
    sh(
        "node",
        &[
            "web/build.mjs".into(),
            format!("target/{target}/release/demo_desktop.wasm"),
            "target/web/demo-desktop.html".into(),
            "--registry".into(),
            "registry.json".into(),
            "--wasm-target".into(),
            target,
        ],
    )?;
    println!("wrote target/web/*.html — open them directly (no server needed)");
    Ok(())
}

/// `web-as`: the same pages for the AssemblyScript components. The web host
/// runs the pre-lift core module, so the pages consume the renamed modules
/// straight from target/assembly/.
pub fn web_as() -> Result<(), String> {
    let target = wasm_target();
    reset_web_icons()?;
    for c in COMPONENTS {
        sh(
            "node",
            &[
                "web/build.mjs".into(),
                format!("target/assembly/{c}-as.wasm"),
                format!("target/web/{c}-as.html"),
            ],
        )?;
    }
    sh(
        "node",
        &[
            "web/build.mjs".into(),
            "target/assembly/demo-desktop-as.wasm".into(),
            "target/web/demo-desktop-as.html".into(),
            "--registry".into(),
            "registry.json".into(),
            "--wasm-target".into(),
            target,
        ],
    )?;
    println!("wrote target/web/*-as.html — open them directly (no server needed)");
    Ok(())
}

/// `web-wat`: the same pages for the WAT components (the pre-lift core
/// modules in target/wat/).
pub fn web_wat() -> Result<(), String> {
    let target = wasm_target();
    reset_web_icons()?;
    for c in COMPONENTS {
        sh(
            "node",
            &[
                "web/build.mjs".into(),
                format!("target/wat/{c}.wasm"),
                format!("target/web/{c}-wat.html"),
            ],
        )?;
    }
    sh(
        "node",
        &[
            "web/build.mjs".into(),
            "target/wat/demo-desktop.wasm".into(),
            "target/web/demo-desktop-wat.html".into(),
            "--registry".into(),
            "registry.json".into(),
            "--wasm-target".into(),
            target,
        ],
    )?;
    println!("wrote target/web/*-wat.html — open them directly (no server needed)");
    Ok(())
}

/// `web <rust|as|wat>`.
pub fn web(producer: &str) -> Result<(), String> {
    match producer {
        "rust" => web_rust(),
        "as" => web_as(),
        "wat" => web_wat(),
        other => Err(format!("unknown producer {other:?} — one of rust|as|wat")),
    }
}

/// `site`: assemble the GitHub Pages site in target/site/ from scratch.
pub fn site() -> Result<(), String> {
    let target = wasm_target();
    comment(&[
        "# Rebuild the directory from scratch: the copies below are unconditional,",
        "# so a stale file from an older layout would otherwise survive.",
    ]);
    std::fs::remove_dir_all("target/site").ok();
    for dir in [
        "target/site/icons",
        "target/site/components",
        "target/site/tui/vendor",
        "target/site/iced",
    ] {
        mkdir(dir)?;
    }
    copy_icons("target/site/icons")?;
    for c in COMPONENTS {
        let lib = c.replace('-', "_");
        cp(
            &format!("target/{target}/release/{lib}.wasm"),
            &format!("target/site/{c}.wasm"),
        )?;
    }
    for c in COMPONENTS {
        cp(
            &format!("target/assembly/{c}-as.wasm"),
            &format!("target/site/{c}-as.wasm"),
        )?;
    }
    for c in COMPONENTS {
        cp(
            &format!("target/wat/{c}.wasm"),
            &format!("target/site/{c}-wat.wasm"),
        )?;
    }
    cp(
        &format!("target/{target}/release/demo_desktop.wasm"),
        "target/site/demo-desktop.wasm",
    )?;
    cp(
        "target/assembly/demo-desktop-as.wasm",
        "target/site/demo-desktop-as.wasm",
    )?;
    cp(
        "target/wat/demo-desktop.wasm",
        "target/site/demo-desktop-wat.wasm",
    )?;
    comment(&[
        "# The single index page: the module URL from ?demo=/?producer= (the iced",
        "# and tui host pages take the same pair), the registry inlined at build",
        "# time (applied by the page only for the desktop).",
    ]);
    sh(
        "node",
        &[
            "web/build.mjs".into(),
            "target/site/demo-desktop.wasm".into(),
            "target/site/index.html".into(),
            "--url-params".into(),
            "--name".into(),
            "demos".into(),
            "--registry".into(),
            "registry.json".into(),
        ],
    )?;
    comment(&[
        "# The two browser host pages: each host's pkg (wasm-bindgen) and its",
        "# page (the tui page also takes the vendored xterm.js), the registry",
        "# manifest at the root (the root index page never fetches it), and the",
        "# twelve precompiled artifacts the pages fetch by ?demo= and ?producer=",
        "# (the artifacts are host-independent, so one shared components/",
        "# directory).",
    ]);
    cp("web/tui/index.html", "target/site/tui")?;
    for f in [
        "xterm.js",
        "xterm.css",
        "addon-fit.js",
        "addon-image.js",
        "LICENSE",
    ] {
        cp(&format!("web/tui/vendor/{f}"), "target/site/tui/vendor")?;
    }
    cp("target/host-tui/pkg/host_tui.js", "target/site/tui")?;
    cp("target/host-tui/pkg/host_tui_bg.wasm", "target/site/tui")?;
    cp("web/iced/index.html", "target/site/iced")?;
    cp("target/host-iced/pkg/host_iced.js", "target/site/iced")?;
    cp("target/host-iced/pkg/host_iced_bg.wasm", "target/site/iced")?;
    cp("registry.json", "target/site")?;
    comment(&[
        "# The rust artifacts came with the host builds; precompile the other",
        "# two producers (the pages take all nine, plus the desktop's three).",
    ]);
    for c in COMPONENTS.iter().copied().chain(["demo-desktop"]) {
        for s in ["-as", "-wat"] {
            println!("==> precompiling {c}{s} for pulley32");
            sh(
                "cargo",
                &[
                    "run".into(),
                    "-p".into(),
                    "host-precompile".into(),
                    "--".into(),
                    format!("target/components/{c}{s}.component.wasm"),
                    format!("target/components/{c}{s}.cwasm"),
                ],
            )?;
        }
    }
    for d in ["counter", "stopwatch", "todo", "desktop"] {
        for s in ["", "-as", "-wat"] {
            cp(
                &format!("target/components/demo-{d}{s}.cwasm"),
                "target/site/components",
            )?;
        }
    }
    println!("wrote target/site/ — serve it over http; .github/workflows/site.yml deploys it");
    Ok(())
}

/// `host-tui-wasm` / `host-iced-wasm`: the wasmtime host as wasm (the Pulley
/// interpreter) via wasm-bindgen, plus the demo components precompiled
/// natively for pulley32 — the artifacts the page's `run` deserializes.
fn host_wasm_build(host: Host) -> Result<(), String> {
    let target = wasm_target();
    let pkg = host.package();
    let a = vec![
        "build".to_string(),
        "-p".to_string(),
        pkg.to_string(),
        "--no-default-features".to_string(),
        "--release".to_string(),
        "--target".to_string(),
        target.clone(),
    ];
    print_cmd("cargo", &a);
    sh("cargo", &a)?;
    let a = vec![
        format!("target/{target}/release/{}.wasm", host.lib()),
        "--target".to_string(),
        "web".to_string(),
        "--out-dir".to_string(),
        format!("target/{pkg}/pkg"),
    ];
    print_cmd("wasm-bindgen", &a);
    sh("wasm-bindgen", &a)?;
    for c in COMPONENTS.iter().copied().chain(["demo-desktop"]) {
        println!("==> precompiling {c} for pulley32");
        sh(
            "cargo",
            &[
                "run".into(),
                "-p".into(),
                "host-precompile".into(),
                "--".into(),
                format!("target/components/{c}.component.wasm"),
                format!("target/components/{c}.cwasm"),
            ],
        )?;
    }
    println!("wrote target/{pkg}/pkg/ and target/components/*.cwasm");
    Ok(())
}

/// `host-wasm <tui|iced>`.
pub fn host_wasm(host: &str) -> Result<(), String> {
    let host =
        Host::parse(host).ok_or_else(|| format!("unknown host {host:?} — one of tui|iced"))?;
    host_wasm_build(host)
}

/// `web-test`: the web host's ABI layer, checked headless from Node.
pub fn test_rust() -> Result<(), String> {
    let a = vec!["web/selftest.mjs".to_string()];
    print_cmd("node", &a);
    sh("node", &a)
}

/// `web-test-as`: the same selftest against the AssemblyScript core modules.
pub fn test_as() -> Result<(), String> {
    let a = vec![
        "web/selftest.mjs".to_string(),
        "target/assembly/demo-counter-as.wasm".to_string(),
        "target/assembly/demo-stopwatch-as.wasm".to_string(),
        "target/assembly/demo-todo-as.wasm".to_string(),
        "target/assembly/demo-desktop-as.wasm".to_string(),
    ];
    print_cmd("node", &a);
    sh("node", &a)
}

/// `web-test-wat`: the same selftest against the WAT core modules — the
/// byte-parity gate's third producer.
pub fn test_wat() -> Result<(), String> {
    let a = vec![
        "web/selftest.mjs".to_string(),
        "target/wat/demo-counter.wasm".to_string(),
        "target/wat/demo-stopwatch.wasm".to_string(),
        "target/wat/demo-todo.wasm".to_string(),
        "target/wat/demo-desktop.wasm".to_string(),
    ];
    print_cmd("node", &a);
    sh("node", &a)
}

/// `test <rust|as|wat|all>`.
pub fn test(producer: &str) -> Result<(), String> {
    match producer {
        "rust" => test_rust(),
        "as" => test_as(),
        "wat" => test_wat(),
        "all" => {
            test_rust()?;
            test_as()?;
            test_wat()
        }
        other => Err(format!(
            "unknown producer {other:?} — one of rust|as|wat|all"
        )),
    }
}

/// `run <demo> <host> [producer]`: run a demo in a host.
pub fn run(demo: &str, host: &str, producer: &str) -> Result<(), String> {
    let demo = Demo::parse(demo)
        .ok_or_else(|| format!("unknown demo {demo:?} — one of counter|stopwatch|todo|desktop"))?;
    let host =
        Host::parse(host).ok_or_else(|| format!("unknown host {host:?} — one of cli|tui|iced"))?;
    let producer = Producer::parse(producer)
        .ok_or_else(|| format!("unknown producer {producer:?} — one of rust|as|wat"))?;
    run_demo(demo, host, producer)
}

/// The run's component files: the demo's own, or all nine registry entries
/// (plus the desktop's) when the demo is the desktop — the registry reads
/// all nine, so all producers must be built.
fn missing_components(demo: Demo, producer: Producer) -> Vec<String> {
    let paths = if demo == Demo::Desktop {
        Demo::ALL
            .iter()
            .flat_map(|d| Producer::ALL.iter().map(|p| component_path(*d, *p)))
            .chain([component_path(Demo::Desktop, producer)])
            .collect()
    } else {
        vec![component_path(demo, producer)]
    };
    paths
        .into_iter()
        .filter(|p| !Path::new(p).exists())
        .collect()
}

fn run_demo(demo: Demo, host: Host, producer: Producer) -> Result<(), String> {
    let missing = missing_components(demo, producer);
    if !missing.is_empty() {
        let hint = if demo == Demo::Desktop {
            "waui build all"
        } else {
            &format!("waui build {}", producer.label())
        };
        return Err(format!(
            "missing {} — run `{}` first",
            missing.join(", "),
            hint
        ));
    }
    let a = run_command(demo, host, producer);
    print_cmd("cargo", &a);
    sh("cargo", &a)
}

/// `list`: the available actions and what they replace.
pub fn list() {
    println!("waui actions (run from the repo root):");
    println!();
    println!("  build   <rust|as|wat|all>      build + lift the demos into target/components/");
    println!("  web     <rust|as|wat>          self-contained HTML pages in target/web/");
    println!("  site                           the demo site in target/site/ (GitHub Pages)");
    println!("  host-wasm <tui|iced>           the browser hosts (wasm-bindgen + pulley32)");
    println!("  run     <demo> <host> [prod]   run a demo; demo = counter|stopwatch|todo|desktop,");
    println!(
        "                                 host = cli|tui|iced, producer = rust (default)|as|wat"
    );
    println!("  test    <rust|as|wat|all>      the web selftest: the byte-parity gate");
    println!("  list                           print this list");
    println!("  menu                           the interactive menu");
    println!();
    println!("The make targets (components, web, site, ...) delegate to these.");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn run_command_maps_demo_host_producer() {
        assert_eq!(
            run_command(Demo::Counter, Host::Cli, Producer::Rust),
            vec![
                "run".to_string(),
                "-p".to_string(),
                "host-cli".to_string(),
                "--".to_string(),
                "target/components/demo-counter.component.wasm".to_string(),
            ]
        );
    }

    #[test]
    fn run_command_adds_the_registry_for_the_desktop() {
        assert_eq!(
            run_command(Demo::Desktop, Host::Tui, Producer::As),
            vec![
                "run".to_string(),
                "-p".to_string(),
                "host-tui".to_string(),
                "--".to_string(),
                "--registry".to_string(),
                "registry.json".to_string(),
                "target/components/demo-desktop-as.component.wasm".to_string(),
            ]
        );
    }

    #[test]
    fn component_path_carries_the_producer_suffix() {
        assert_eq!(
            component_path(Demo::Stopwatch, Producer::Rust),
            "target/components/demo-stopwatch.component.wasm"
        );
        assert_eq!(
            component_path(Demo::Stopwatch, Producer::As),
            "target/components/demo-stopwatch-as.component.wasm"
        );
        assert_eq!(
            component_path(Demo::Stopwatch, Producer::Wat),
            "target/components/demo-stopwatch-wat.component.wasm"
        );
    }

    #[test]
    fn parsers_accept_the_known_values_and_reject_the_rest() {
        assert_eq!(Demo::parse("counter"), Some(Demo::Counter));
        assert_eq!(Demo::parse("desktop"), Some(Demo::Desktop));
        assert_eq!(Demo::parse("bogus"), None);
        assert_eq!(Host::parse("iced"), Some(Host::Iced));
        assert_eq!(Host::parse("web"), None);
        assert_eq!(Producer::parse("wat"), Some(Producer::Wat));
        assert_eq!(Producer::parse("all"), None);
    }
}
