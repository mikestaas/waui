//! The waui build tool: the Makefile's build grunt-work as a binary, plus
//! an interactive menu. The Makefile's build targets are thin shims that
//! delegate here (`cargo run -p waui --quiet -- <action>`).
//!
//! Actions run from the repo root; their paths are relative.

mod actions;
mod menu;

use actions::{Demo, Host, Producer};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.first().map(String::as_str) {
        Some("build") => one(
            &args,
            "build",
            "producer",
            &["rust", "as", "wat", "all"],
            actions::build,
        ),
        Some("web") => one(
            &args,
            "web",
            "producer",
            &["rust", "as", "wat"],
            actions::web,
        ),
        Some("site") => none(&args, "site", actions::site),
        Some("host-wasm") => one(
            &args,
            "host-wasm",
            "host",
            &["tui", "iced"],
            actions::host_wasm,
        ),
        Some("run") => run(&args),
        Some("test") => one(
            &args,
            "test",
            "producer",
            &["rust", "as", "wat", "all"],
            actions::test,
        ),
        Some("list") | Some("help") | Some("--help") | Some("-h") | None => {
            actions::list();
            0
        }
        Some("menu") => menu::run(),
        Some(other) => {
            eprintln!("waui: unknown action {other:?} — run `waui list`");
            2
        }
    };
    std::process::exit(code);
}

/// An action with one choice argument: `waui <action> <choice>`.
fn one(
    args: &[String],
    action: &str,
    arg_name: &str,
    choices: &[&str],
    f: impl Fn(&str) -> Result<(), String>,
) -> i32 {
    let Some(value) = args.get(1) else {
        eprintln!(
            "usage: waui {action} <{arg_name}>   ({arg_name} = {})",
            choices.join("|")
        );
        return 2;
    };
    if !choices.contains(&value.as_str()) {
        eprintln!(
            "waui {action}: unknown {arg_name} {value:?} — one of {}",
            choices.join("|")
        );
        return 2;
    }
    match f(value) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("waui {action}: {e}");
            1
        }
    }
}

/// An action with no arguments: `waui <action>`.
fn none(args: &[String], action: &str, f: impl Fn() -> Result<(), String>) -> i32 {
    if args.len() > 1 {
        eprintln!("waui {action}: takes no arguments");
        return 2;
    }
    match f() {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("waui {action}: {e}");
            1
        }
    }
}

/// `waui run <demo> <host> [producer]`: the producer defaults to rust.
fn run(args: &[String]) -> i32 {
    let demo = Demo::parse(args.get(1).map(String::as_str).unwrap_or(""));
    let host = Host::parse(args.get(2).map(String::as_str).unwrap_or(""));
    let producer = Producer::parse(args.get(3).map(String::as_str).unwrap_or("rust"));
    let (Some(demo), Some(host), Some(producer)) = (demo, host, producer) else {
        eprintln!("usage: waui run <demo> <host> [producer]");
        eprintln!("  demo = counter|stopwatch|todo|desktop");
        eprintln!("  host = cli|tui|iced");
        eprintln!("  producer = rust (default)|as|wat");
        return 2;
    };
    match actions::run(demo.name(), host.label(), producer.label()) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("waui run: {e}");
            1
        }
    }
}
