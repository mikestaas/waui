//! Headless check of the TUI host's frame rendering: run the host binary
//! with `--dump` (one frame into ratatui's `TestBackend`, printed as text
//! with ANSI SGR codes) and assert on the rendered frame — the layout, the
//! semantic colors, and the host's focus ring.
//!
//! Each scenario runs against the three producer languages: the Rust
//! component (cargo + wit-bindgen), its AssemblyScript one (asc + the
//! hand-rolled ABI), and its hand-rolled WAT one. The assertions are shared.
//!
//! The desktop scenario (`--registry` manifest, `--double-click` tiles,
//! `--key` a window-switching chord, `--click` a window's close marker) runs
//! the desktop app, which draws the whole desktop — the menu bar, the icon
//! grid, and each window's chrome and placement — as its own tree. The host
//! seats each opened entry's content in the window's content slot and routes
//! the events to the app. The manifest's nine entries span all three
//! producers, so the scenario builds all three suites.
//!
//! The goldens in `tests/goldens/` are the visual regression layer: the
//! whole frame, byte-exact, per producer (the title line renders the
//! producer's name, so the three frames differ there). The frame is
//! text, so the goldens are platform-stable and run everywhere. The
//! stopwatch's running state reads the clock, so it runs on a fake
//! one that advances (`--now <base> <step>`); a paused one never does.
//! Regenerate with `UPDATE_GOLDENS=1 cargo test -p host-tui`.

use std::path::{Path, PathBuf};
use std::process::Command;
use waui_test::{
    as_toolchain_available, assert_golden, build_component, build_component_as,
    build_component_wat, component_path, component_path_as, component_path_wat,
    wat_toolchain_available, waui_root, AS_BUILD_LOCK, RUST_BUILD_LOCK, WAT_BUILD_LOCK,
};

/// The fake clock for the stopwatch's running state: the n-th `now` call
/// returns `base + n * step`. The host's `schedule` call and the readout's
/// `elapsed` sample both read it, so the readout is a fixed 2 * step.
const FAKE_NOW: (u64, u64) = (1_000, 50);

/// Run the host binary in `--dump` mode with the given argv elements
/// (after `--dump`, before the component path), and return the printed
/// frame. `now` is the fake clock's base and step (`--now`), so a frame
/// that reads the clock is deterministic; `width` is the buffer's column
/// count (`--width`); `None` sizes the buffer to the frame.
fn run_dump(path: &Path, args: &[String], now: Option<(u64, u64)>, width: Option<u16>) -> String {
    let bin = env!("CARGO_BIN_EXE_host-tui");
    let mut cmd = Command::new(bin);
    // The registry manifest's entry paths and icon paths are relative to
    // the repo root, so the host runs from there (an opened entry loads
    // its component from one).
    cmd.current_dir(waui_root());
    cmd.arg("--dump");
    if let Some(w) = width {
        cmd.arg("--width").arg(w.to_string());
    }
    if let Some((base, step)) = now {
        cmd.arg("--now").arg(base.to_string()).arg(step.to_string());
    }
    for a in args {
        cmd.arg(a);
    }
    cmd.arg(path);
    let out = cmd.output().expect("failed to run the host-tui binary");
    assert!(
        out.status.success(),
        "host-tui --dump failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("the dump is not valid utf-8")
}

/// Run the host binary in `--dump` mode: one frame, printed as text with
/// ANSI SGR codes for the styled cells. `clicks` are injected before the
/// frame, like a pointer would drive them.
fn dump(path: &Path, clicks: &[u32], now: Option<(u64, u64)>, width: Option<u16>) -> String {
    let mut args = Vec::new();
    for id in clicks {
        args.push("--click".to_string());
        args.push(id.to_string());
    }
    run_dump(path, &args, now, width)
}

/// Strip ANSI escape sequences (the SGR color/weight codes), keeping the
/// visible characters.
fn strip_ansi(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            for c2 in chars.by_ref() {
                if c2.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// A frame line: the visible text (trimmed) and the raw bytes (with the
/// SGR codes the color assertions check).
struct Line {
    plain: String,
    raw: String,
}

fn lines(frame: &str) -> Vec<Line> {
    frame
        .lines()
        .map(|l| Line {
            plain: strip_ansi(l).trim().to_string(),
            raw: l.to_string(),
        })
        .collect()
}

fn find<'a>(lines: &'a [Line], want: &str) -> &'a Line {
    lines
        .iter()
        .find(|l| l.plain == want)
        .unwrap_or_else(|| panic!("no line with {want:?} in the frame"))
}

fn find_containing<'a>(lines: &'a [Line], want: &str) -> &'a Line {
    lines
        .iter()
        .find(|l| l.plain.contains(want))
        .unwrap_or_else(|| panic!("no line containing {want:?} in the frame"))
}

// The semantic colors, as the host's SGR codes: the focused override (cyan
// bold), the neutral readout (white bold), and the rest of the palette.
/// The window's close marker, as the app draws it (its own title bar, not
/// the host's).
const CLOSE_MARK: char = '\u{2715}';

const SGR_CYAN_BOLD: &str = "\x1b[36m\x1b[1m";
const SGR_WHITE_BOLD: &str = "\x1b[97m\x1b[1m";
const SGR_WHITE: &str = "\x1b[97m";
const SGR_RED: &str = "\x1b[31m";
const SGR_GREEN: &str = "\x1b[32m";
const SGR_YELLOW: &str = "\x1b[33m";
const SGR_DIM: &str = "\x1b[2m";

/// The golden file for `name`, under this crate's `tests/goldens/`.
fn golden(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens")
        .join(name)
}

/// The golden file for `name` and `producer`: the shared name for rust,
/// with `-{producer}` before the extension for the others (the title line
/// renders the producer's name, so the producers' frames differ there).
fn golden_for(producer: &str, name: &str) -> PathBuf {
    let p = golden(name);
    if producer == "rust" {
        return p;
    }
    let stem = p.file_stem().unwrap_or_default().to_string_lossy();
    let ext = p.extension().unwrap_or_default().to_string_lossy();
    p.with_file_name(format!("{stem}-{producer}.{ext}"))
}

/// Compare the frame against its per-producer golden: the byte-exact
/// check, with the first differing lines in the failure message.
/// `UPDATE_GOLDENS=1` writes the golden instead.
fn assert_frame_golden(frame: &str, producer: &str, name: &str) {
    assert_golden(frame.as_bytes(), &golden_for(producer, name), frame_diff);
}

/// The first differing lines (and a length note), for a failure message.
fn frame_diff(want: &[u8], actual: &[u8]) -> String {
    let want_text = String::from_utf8_lossy(want);
    let actual_text = String::from_utf8_lossy(actual);
    let want_lines: Vec<&str> = want_text.lines().collect();
    let actual_lines: Vec<&str> = actual_text.lines().collect();
    let mut out = String::new();
    let mut shown = 0;
    for (i, (w, a)) in want_lines.iter().zip(&actual_lines).enumerate() {
        if w != a {
            out.push_str(&format!("line {i}: golden {w:?} | actual {a:?}\n"));
            shown += 1;
            if shown == 5 {
                break;
            }
        }
    }
    if want_lines.len() != actual_lines.len() {
        out.push_str(&format!(
            "the golden has {} lines, the frame has {}\n",
            want_lines.len(),
            actual_lines.len()
        ));
    }
    if out.is_empty() {
        out.push_str("the frames differ, but line by line they match\n");
    }
    out
}

/// The counter's frame: the focus ring on the title line's link (the first
/// focusable), the buttons' colors, the readout's color following the
/// value's sign, the hint bar whole, and the whole frame against the golden.
fn assert_counter_frame(path: &Path, producer: &str) {
    // Fresh: 0, neutral. The title line's link is the first focusable, so
    // the ring is on it and neither button carries it.
    let frame = dump(path, &[], None, None);
    let ls = lines(&frame);
    assert!(
        ls.iter().any(|l| l.plain.contains("(tui)")),
        "the hint bar is clipped: {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
    let plus = find(&ls, "│+│");
    assert!(
        plus.raw.contains(SGR_GREEN),
        "an unfocused + button should be positive (green)"
    );
    assert!(
        !plus.raw.contains(SGR_CYAN_BOLD),
        "the + button must not carry the focus ring"
    );
    let readout = find(&ls, "0");
    assert!(
        readout.raw.contains(SGR_WHITE_BOLD),
        "a non-negative readout should be neutral (white bold)"
    );
    assert!(!readout.raw.contains(SGR_RED));
    let minus = find(&ls, "│-│");
    assert!(minus.raw.contains(SGR_RED), "the - button should be red");
    assert!(
        !minus.raw.contains(SGR_CYAN_BOLD),
        "the - button must not carry the focus ring"
    );
    assert_frame_golden(&frame, producer, "counter-0.txt");

    // + + - = 1: still non-negative, still neutral.
    let frame = dump(path, &[2, 2, 4], None, None);
    let ls = lines(&frame);
    let readout = find(&ls, "1");
    assert!(readout.raw.contains(SGR_WHITE_BOLD));
    assert!(!readout.raw.contains(SGR_RED));
    assert_frame_golden(&frame, producer, "counter-1.txt");

    // - - - = -3: the readout takes the negative tone.
    let frame = dump(path, &[4, 4, 4], None, None);
    let ls = lines(&frame);
    let readout = find(&ls, "-3");
    assert!(
        readout.raw.contains(SGR_RED),
        "a negative readout should be red"
    );
    assert_frame_golden(&frame, producer, "counter--3.txt");
}

/// The stopwatch's frame: the readout's color and the button's label follow
/// the running state. Paused, the frame never reads the clock; running, it
/// runs on a fake one that advances, so the readout is a fixed 100 ms and
/// the whole frame is the golden.
fn assert_stopwatch_frame(path: &Path, producer: &str) {
    // Paused: 0 ms, neutral. The title line's link is the first focusable,
    // so the ring is on it and the start button is unfocused.
    let frame = dump(path, &[], None, None);
    let ls = lines(&frame);
    let readout = ls
        .iter()
        .find(|l| l.plain.ends_with(" ms"))
        .unwrap_or_else(|| panic!("no readout line in the frame"));
    assert_eq!(readout.plain, "0 ms");
    assert!(
        readout.raw.contains(SGR_WHITE_BOLD),
        "a paused readout should be neutral (white bold)"
    );
    let start = find_containing(&ls, "start");
    assert!(
        start.raw.contains(SGR_GREEN),
        "an unfocused start button should be positive (green)"
    );
    assert!(
        !start.raw.contains(SGR_CYAN_BOLD),
        "the start button must not carry the focus ring"
    );
    assert_frame_golden(&frame, producer, "stopwatch-paused.txt");

    // Started: the fake clock advances 50 ms per call, so the readout is
    // the fixed 100 ms; the readout takes the running color (accent). A
    // click does not move the ring, so the pause button stays unfocused
    // (warning).
    let frame = dump(path, &[3], Some(FAKE_NOW), None);
    let ls = lines(&frame);
    let readout = ls
        .iter()
        .find(|l| l.plain.ends_with(" ms"))
        .unwrap_or_else(|| panic!("no readout line in the frame"));
    assert_eq!(readout.plain, "100 ms");
    assert!(
        readout.raw.contains(SGR_CYAN_BOLD),
        "a running readout should be accent (cyan bold)"
    );
    let pause = find_containing(&ls, "pause");
    assert!(
        pause.raw.contains(SGR_YELLOW),
        "an unfocused pause button should be warning (yellow)"
    );
    assert!(
        !pause.raw.contains(SGR_CYAN_BOLD),
        "the pause button must not carry the focus ring"
    );
    assert_frame_golden(&frame, producer, "stopwatch-running.txt");
}

/// The todo's frames: the header's accent, the focus ring on the title
/// line's link (the first focusable), the done row's positive checkbox and
/// warning label, the footer's dim count, and the whole frame against the
/// golden. The added state is the add button with an empty field: the next
/// preset label, newest first, the count up one.
fn assert_todo_frame(path: &Path, producer: &str) {
    let frame = dump(path, &[], None, None);
    let ls = lines(&frame);
    assert!(
        ls.iter().any(|l| l.plain.contains("(tui)")),
        "the hint bar is clipped: {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
    let header = find(&ls, "todos");
    assert!(
        header.raw.contains(SGR_CYAN_BOLD),
        "the todos header should be accent (cyan bold)"
    );
    let first = find_containing(&ls, "walk the dog");
    assert!(
        first.raw.contains(SGR_WHITE),
        "an active checkbox should be neutral (white)"
    );
    assert!(
        !first.raw.contains(SGR_CYAN_BOLD),
        "the first row must not carry the focus ring"
    );
    let second = find_containing(&ls, "buy milk");
    assert!(
        second.raw.contains(SGR_WHITE),
        "an active label should be neutral (white)"
    );
    assert!(
        !second.raw.contains(SGR_CYAN_BOLD),
        "the second row must not carry the focus ring"
    );
    let done = find_containing(&ls, "water plants");
    assert!(
        done.raw.contains(SGR_GREEN),
        "a done checkbox should be positive (green)"
    );
    assert!(
        done.raw.contains(SGR_YELLOW),
        "a done label should be warning (yellow)"
    );
    let footer = find_containing(&ls, "2 left");
    assert!(footer.raw.contains(SGR_DIM), "a small count should be dim");
    assert_frame_golden(&frame, producer, "todo.txt");

    // The add button with an empty field: the next preset ("write code"),
    // at the top of the active column, the count up one. A click does not
    // move the ring, so the new row's checkbox is unfocused (neutral).
    let frame = dump(path, &[9], None, None);
    let ls = lines(&frame);
    let new = find_containing(&ls, "write code");
    assert!(
        new.raw.contains(SGR_WHITE),
        "an active label should be neutral (white)"
    );
    assert!(
        !new.raw.contains(SGR_CYAN_BOLD),
        "the new row must not carry the focus ring"
    );
    let done = find_containing(&ls, "water plants");
    assert!(
        done.raw.contains(SGR_GREEN),
        "a done checkbox should be positive (green)"
    );
    let footer = find_containing(&ls, "3 left");
    assert!(footer.raw.contains(SGR_DIM), "a small count should be dim");
    assert_frame_golden(&frame, producer, "todo-added.txt");
}

#[test]
fn counter_dump() {
    let _guard = RUST_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    build_component("demo-counter");
    assert_counter_frame(&component_path("demo-counter"), "rust");
}

#[test]
fn counter_dump_as() {
    if !as_toolchain_available() {
        eprintln!("skipping: AssemblyScript toolchain not installed (run `npm install`)");
        return;
    }
    let _guard = AS_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    build_component_as("demo-counter");
    assert_counter_frame(&component_path_as("demo-counter"), "as");
}

#[test]
fn counter_dump_wat() {
    if !wat_toolchain_available() {
        eprintln!("skipping: wasm-tools not on the PATH");
        return;
    }
    let _guard = WAT_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    build_component_wat("demo-counter");
    assert_counter_frame(&component_path_wat("demo-counter"), "wat");
}

/// `--width` sizes the dump buffer like a terminal of that width: every
/// word of the hint bar stays visible, and no line overruns the width.
/// The default buffer (the wider of the app's width and half the hint's
/// length, plus margins) is narrower than 40 columns, so the flag changes
/// the frame.
#[test]
fn counter_dump_width() {
    let _guard = RUST_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    build_component("demo-counter");
    let path = component_path("demo-counter");

    let ls = lines(&dump(&path, &[], None, Some(40)));
    let mut words = Vec::new();
    for l in &ls {
        for w in l.plain.split_whitespace() {
            words.push(w.to_string());
        }
    }
    let want = ["waui", "(tui)"];
    assert!(
        want.iter().all(|w| words.iter().any(|s| s == *w)),
        "the hint bar lost words at 40 columns: {words:?}"
    );
    assert!(
        ls.iter().all(|l| l.plain.chars().count() <= 40),
        "a line overruns the 40-column buffer: {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );

    let default = lines(&dump(&path, &[], None, None));
    assert!(
        default.iter().all(|l| l.plain.chars().count() < 40),
        "the default buffer should be narrower than 40 columns: {:?}",
        default.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
}

#[test]
fn stopwatch_dump() {
    let _guard = RUST_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    build_component("demo-stopwatch");
    assert_stopwatch_frame(&component_path("demo-stopwatch"), "rust");
}

#[test]
fn stopwatch_dump_as() {
    if !as_toolchain_available() {
        eprintln!("skipping: AssemblyScript toolchain not installed (run `npm install`)");
        return;
    }
    let _guard = AS_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    build_component_as("demo-stopwatch");
    assert_stopwatch_frame(&component_path_as("demo-stopwatch"), "as");
}

#[test]
fn stopwatch_dump_wat() {
    if !wat_toolchain_available() {
        eprintln!("skipping: wasm-tools not on the PATH");
        return;
    }
    let _guard = WAT_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    build_component_wat("demo-stopwatch");
    assert_stopwatch_frame(&component_path_wat("demo-stopwatch"), "wat");
}

#[test]
fn todo_dump() {
    let _guard = RUST_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    build_component("demo-todo");
    assert_todo_frame(&component_path("demo-todo"), "rust");
}

#[test]
fn todo_dump_as() {
    if !as_toolchain_available() {
        eprintln!("skipping: AssemblyScript toolchain not installed (run `npm install`)");
        return;
    }
    let _guard = AS_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    build_component_as("demo-todo");
    assert_todo_frame(&component_path_as("demo-todo"), "as");
}

#[test]
fn todo_dump_wat() {
    if !wat_toolchain_available() {
        eprintln!("skipping: wasm-tools not on the PATH");
        return;
    }
    let _guard = WAT_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    build_component_wat("demo-todo");
    assert_todo_frame(&component_path_wat("demo-todo"), "wat");
}

/// The registry's `--registry` argv element: the manifest at the repo root
/// (the nine entries, all three producers' demos — the tile `i` is the
/// registry entry `i`).
fn registry_args() -> Vec<String> {
    vec![
        "--registry".to_string(),
        waui_root().join("registry.json").display().to_string(),
    ]
}

/// The app's frames: the framed tiles, the window's title bar and border, the
/// menu bar's window count, and the whole frame against the golden. The
/// window's content is the entry's demo (the counter's readout and buttons;
/// the stopwatch's, paused, a fixed 0 ms).
fn assert_desktop_frame(path: &Path, producer: &str) {
    // The menu bar (name, tagline, picker, trigger, spacer, count, hint,
    // link) is wider than the grid, so the auto width (the grid's) clips its
    // tail: the scenario sizes the buffer to a conventional terminal width
    // instead. The picker's bordered box (three cells tall) and the trigger
    // widen the bar past 80, so the buffer grows with them.
    let width = Some(100);
    // One window: the counter, opened by a double-click on its tile.
    let mut args = registry_args();
    args.push("--double-click".to_string());
    args.push("100".to_string());
    let frame = run_dump(path, &args, None, width);
    let ls = lines(&frame);
    // The key legend (the app's own, in the menu bar): every word stays
    // visible.
    let mut words = Vec::new();
    for l in &ls {
        for w in l.plain.split_whitespace() {
            words.push(w.to_string());
        }
    }
    assert!(
        words.iter().any(|w| w == "esc:"),
        "the key legend (esc: close) should be visible: {words:?}"
    );
    assert!(
        ls.iter().any(|l| l.plain.contains("1 window")),
        "the menu bar should count one window: {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
    // The repo link (accent, underlined) stays whole in the frame.
    assert!(
        ls.iter().any(|l| l.plain.contains("GitHub")),
        "the menu bar's link should be visible: {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
    // The title bar shows the entry's label (the manifest's, capitalized)
    // and the close marker. The tui renders a button as a bordered box, so
    // the marker sits on its own row (the title bar's height is the
    // component's); the two are checked separately, not on one line.
    assert!(
        ls.iter().any(|l| l.plain.contains("Counter")),
        "the window's title bar should show the entry's label: {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
    assert!(
        ls.iter().any(|l| l.plain.contains(CLOSE_MARK)),
        "the window's title bar should show the close marker: {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
    // The window covers the grid behind it (its interior is cleared, so a
    // terminal cell keeps no earlier drawing). The icons now render as
    // halfblock pixels, not the old placeholder box: the un-covered ones show
    // halfblock characters, and no "image" placeholder remains.
    let halfblocks = ls
        .iter()
        .flat_map(|l| l.plain.chars())
        .filter(|c| *c == '▀' || *c == '▄')
        .count();
    assert!(
        halfblocks > 0,
        "the visible icons should render as halfblock pixels: {halfblocks} halfblock chars: {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
    assert!(
        !ls.iter().any(|l| l.plain.contains("image")),
        "no image placeholder should remain (the icons are pixels): {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
    assert_frame_golden(&frame, producer, "desktop-1.txt");

    // Two windows: the stopwatch cascades down-right of the counter.
    let mut args = registry_args();
    args.push("--double-click".to_string());
    args.push("100".to_string());
    args.push("--double-click".to_string());
    args.push("103".to_string());
    let frame = run_dump(path, &args, None, width);
    let ls = lines(&frame);
    assert!(
        ls.iter().any(|l| l.plain.contains("2 windows")),
        "the menu bar should count two windows: {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
    // The cascade (28 px, a few cells on this host) puts the second
    // window's top edge on the first's title bar, so only the top window's
    // title bar (and close marker) is visible; the lower window shows its
    // border and a sliver of its title.
    assert!(
        ls.iter().any(|l| l.plain.contains("Stopwatch")),
        "the top window's title bar should be visible: {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
    assert!(
        ls.iter().filter(|l| l.plain.contains(CLOSE_MARK)).count() == 1,
        "only the top window's close marker should be visible (the cascade covers the lower one): {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
    assert_frame_golden(&frame, producer, "desktop-2.txt");

    // The window-switching chord: the frontmost (the stopwatch, last opened)
    // drops below the rest, so the counter's readout comes back into view and
    // the stopwatch's content is covered by the counter's cleared interior.
    let mut args = registry_args();
    args.push("--double-click".to_string());
    args.push("100".to_string());
    args.push("--double-click".to_string());
    args.push("103".to_string());
    args.push("--key".to_string());
    args.push("Control+Alt+Tab".to_string());
    let frame = run_dump(path, &args, None, width);
    let ls = lines(&frame);
    assert!(
        ls.iter().any(|l| l.plain.contains("2 windows")),
        "the menu bar should count two windows: {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
    // The counter's readout (a "0" with no "ms") is visible again; the
    // stopwatch's readout ("0 ms") is covered by the counter's cleared
    // interior.
    assert!(
        ls.iter()
            .any(|l| l.plain.contains('0') && !l.plain.contains("ms")),
        "the counter's readout should be visible after the forward switch: {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
    assert!(
        !ls.iter().any(|l| l.plain.contains("0 ms")),
        "the stopwatch's readout should be covered by the counter: {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
    assert_frame_golden(&frame, producer, "desktop-switched.txt");

    // Close the first window (the counter, under the stopwatch): click its
    // close marker (the app's own, id = handle + the close offset). The
    // count drops back to one, and the surviving window stays at its
    // cascade position.
    let mut args = registry_args();
    args.push("--double-click".to_string());
    args.push("100".to_string());
    args.push("--double-click".to_string());
    args.push("103".to_string());
    args.push("--click".to_string());
    args.push("410000".to_string());
    let frame = run_dump(path, &args, None, width);
    let ls = lines(&frame);
    assert!(
        ls.iter().any(|l| l.plain.contains("1 window")),
        "the menu bar should count one window after the close: {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
    assert!(
        ls.iter().filter(|l| l.plain.contains(CLOSE_MARK)).count() == 1,
        "only the surviving window's title bar should be visible: {:?}",
        ls.iter().map(|l| l.plain.as_str()).collect::<Vec<_>>()
    );
    assert_frame_golden(&frame, producer, "desktop-close.txt");
}

/// The desktop scenario's registry spans all three producers (the manifest's
/// nine entries), so the scenario builds all three suites (the four
/// components each), under all three build locks in a fixed order. `false`
/// when a toolchain is missing: the caller skips the scenario.
fn build_all_producers() -> bool {
    if !as_toolchain_available() || !wat_toolchain_available() {
        return false;
    }
    let _rust = RUST_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _as = AS_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let _wat = WAT_BUILD_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    for demo in [
        "demo-desktop",
        "demo-counter",
        "demo-stopwatch",
        "demo-todo",
    ] {
        build_component(demo);
        build_component_as(demo);
        build_component_wat(demo);
    }
    true
}

#[test]
fn desktop_dump() {
    if !build_all_producers() {
        eprintln!("skipping: the desktop registry needs all three producers' toolchains (run `npm install`)");
        return;
    }
    assert_desktop_frame(&component_path("demo-desktop"), "rust");
}

#[test]
fn desktop_dump_as() {
    if !build_all_producers() {
        eprintln!("skipping: the desktop registry needs all three producers' toolchains (run `npm install`)");
        return;
    }
    assert_desktop_frame(&component_path_as("demo-desktop"), "as");
}

#[test]
fn desktop_dump_wat() {
    if !build_all_producers() {
        eprintln!("skipping: the desktop registry needs all three producers' toolchains (run `npm install`)");
        return;
    }
    assert_desktop_frame(&component_path_wat("demo-desktop"), "wat");
}
