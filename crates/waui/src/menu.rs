//! The interactive menu: the actions, with a sub-argument prompt where
//! needed (the producer for `build`, the demo/host/producer for `run`).
//! Arrow keys (or j/k) move, Enter runs, q or Esc quits (or backs out of a
//! prompt). The terminal is restored before an action runs, so its output
//! goes to the main screen; the menu re-enters the alternate screen after.

use std::io::{self, Write};
use std::time::Duration;

use crossterm::{
    event::{self, Event, KeyCode},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::CrosstermBackend,
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, List, ListItem, ListState},
    Terminal,
};

type Tui = Terminal<CrosstermBackend<io::Stdout>>;

/// An action: its name, its argument signature (for display), its
/// sub-argument choices (an empty list takes none), and the prompt's label.
struct Action {
    name: &'static str,
    sig: &'static str,
    summary: &'static str,
    choices: &'static [&'static str],
    arg_label: &'static str,
}

const ACTIONS: [Action; 6] = [
    Action {
        name: "build",
        sig: "<rust|as|wat|all>",
        summary: "build + lift the demos into target/components/",
        choices: &["rust", "as", "wat", "all"],
        arg_label: "producer",
    },
    Action {
        name: "web",
        sig: "<rust|as|wat>",
        summary: "self-contained HTML pages in target/web/",
        choices: &["rust", "as", "wat"],
        arg_label: "producer",
    },
    Action {
        name: "site",
        sig: "",
        summary: "the demo site in target/site/ (GitHub Pages)",
        choices: &[],
        arg_label: "",
    },
    Action {
        name: "host-wasm",
        sig: "<tui|iced>",
        summary: "the browser hosts (wasm-bindgen + pulley32)",
        choices: &["tui", "iced"],
        arg_label: "host",
    },
    Action {
        name: "run",
        sig: "<demo> <host> [producer]",
        summary: "run a demo in a host",
        choices: &["counter", "stopwatch", "todo", "desktop"],
        arg_label: "demo",
    },
    Action {
        name: "test",
        sig: "<rust|as|wat|all>",
        summary: "the web selftest: the byte-parity gate",
        choices: &["rust", "as", "wat", "all"],
        arg_label: "producer",
    },
];

pub fn run() -> i32 {
    if let Err(e) = setup() {
        eprintln!("waui menu: {e}");
        return 1;
    }
    let mut terminal = match Terminal::new(CrosstermBackend::new(io::stdout())) {
        Ok(t) => t,
        Err(e) => {
            teardown_naked();
            eprintln!("waui menu: {e}");
            return 1;
        }
    };
    let code = match loop_(&mut terminal) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("waui menu: {e}");
            1
        }
    };
    teardown(&mut terminal);
    code
}

fn setup() -> Result<(), String> {
    enable_raw_mode().map_err(|e| e.to_string())?;
    execute!(io::stdout(), EnterAlternateScreen).map_err(|e| e.to_string())?;
    Ok(())
}

fn teardown(terminal: &mut Tui) {
    let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
    let _ = disable_raw_mode();
    let _ = terminal.show_cursor();
}

fn teardown_naked() {
    let _ = execute!(io::stdout(), LeaveAlternateScreen);
    let _ = disable_raw_mode();
}

enum Key {
    Quit,
    Back,
    Delta(i8),
    Enter,
}

/// Wait for a key, redrawing on resize; other events are ignored.
fn wait_key() -> Result<Key, String> {
    loop {
        if !event::poll(Duration::from_millis(50)).map_err(|e| e.to_string())? {
            continue;
        }
        match event::read().map_err(|e| e.to_string())? {
            Event::Key(k) => {
                let key = match (k.code, k.modifiers) {
                    (KeyCode::Char('q'), _) | (KeyCode::Esc, _) => Key::Quit,
                    (KeyCode::Backspace | KeyCode::Char('h'), _) => Key::Back,
                    (KeyCode::Up | KeyCode::Char('k'), _) => Key::Delta(-1),
                    (KeyCode::Down | KeyCode::Char('j'), _) => Key::Delta(1),
                    (KeyCode::Enter | KeyCode::Char('\r') | KeyCode::Char('l'), _) => Key::Enter,
                    _ => continue,
                };
                return Ok(key);
            }
            _ => continue,
        }
    }
}

fn wrap(sel: usize, delta: i8, len: usize) -> usize {
    ((sel as i32 + delta as i32 + len as i32) % len as i32) as usize
}

fn draw_list(
    terminal: &mut Tui,
    title: &str,
    items: &[ListItem],
    sel: usize,
) -> Result<(), String> {
    let block = Block::bordered().title(title);
    let mut state = ListState::default().with_selected(Some(sel));
    terminal
        .draw(|f| {
            let list = List::new(items.to_vec())
                .block(block)
                .highlight_style(Style::default().add_modifier(Modifier::REVERSED))
                .highlight_symbol("> ");
            f.render_stateful_widget(list, f.area(), &mut state);
        })
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn main_items() -> Vec<ListItem<'static>> {
    ACTIONS
        .iter()
        .map(|a| {
            let line = Line::from(vec![
                Span::styled(
                    format!("{:<11}", a.name),
                    Style::default().add_modifier(Modifier::BOLD),
                ),
                Span::styled(format!("{:<26}", a.sig), Style::default().fg(Color::Yellow)),
                Span::raw(a.summary),
            ]);
            ListItem::new(line)
        })
        .collect()
}

/// The main menu: the actions; Enter collects the sub-arguments and runs.
fn loop_(terminal: &mut Tui) -> Result<(), String> {
    let items = main_items();
    let mut sel = 0;
    loop {
        draw_list(terminal, "waui — the build menu (q quits)", &items, sel)?;
        let key = wait_key()?;
        match key {
            Key::Quit => return Ok(()),
            Key::Back => continue,
            Key::Delta(d) => sel = wrap(sel, d, items.len()),
            Key::Enter => {
                let action = &ACTIONS[sel];
                let Some(args) = collect(terminal, action)? else {
                    continue;
                };
                // The action's output goes to the main screen, not the
                // alternate one: leave it, run, pause, come back.
                let _ = execute!(terminal.backend_mut(), LeaveAlternateScreen);
                let _ = disable_raw_mode();
                let result = dispatch(action, &args);
                let quit = pause(&result);
                setup()?;
                terminal.clear().map_err(|e| e.to_string())?;
                if quit {
                    return Ok(());
                }
            }
        }
    }
}

/// Collect an action's sub-arguments: one prompt per choice (three for
/// `run`). None means the user backed out.
fn collect(terminal: &mut Tui, action: &Action) -> Result<Option<Vec<String>>, String> {
    if action.name == "run" {
        let demos: Vec<&str> = crate::actions::Demo::ALL.iter().map(|d| d.name()).collect();
        let demo = choose(terminal, "run: demo", &demos, "back to the menu")?;
        let Some(demo) = demo else {
            return Ok(None);
        };
        let hosts: Vec<&str> = crate::actions::Host::ALL
            .iter()
            .map(|h| h.label())
            .collect();
        let host = choose(terminal, "run: host", &hosts, "back to the demo")?;
        let Some(host) = host else {
            return Ok(None);
        };
        let producers: Vec<&str> = crate::actions::Producer::ALL
            .iter()
            .map(|p| p.label())
            .collect();
        let producer = choose(terminal, "run: producer", &producers, "back to the host")?;
        let Some(producer) = producer else {
            return Ok(None);
        };
        return Ok(Some(vec![demo, host, producer]));
    }
    if action.choices.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let title = format!("{}: {}", action.name, action.arg_label);
    let choice = choose(terminal, &title, action.choices, "back to the menu")?;
    Ok(choice.map(|c| vec![c]))
}

/// A choice prompt: the options plus a back entry.
fn choose(
    terminal: &mut Tui,
    title: &str,
    options: &[&str],
    back: &str,
) -> Result<Option<String>, String> {
    let mut items: Vec<ListItem> = options
        .iter()
        .map(|o| ListItem::new((*o).to_string()))
        .collect();
    items.push(ListItem::new(back).style(Style::default().fg(Color::DarkGray)));
    let mut sel = 0;
    loop {
        draw_list(terminal, title, &items, sel)?;
        let key = wait_key()?;
        match key {
            Key::Quit | Key::Back => return Ok(None),
            Key::Delta(d) => sel = wrap(sel, d, items.len()),
            Key::Enter => {
                if sel == items.len() - 1 {
                    return Ok(None);
                }
                return Ok(Some(options[sel].to_string()));
            }
        }
    }
}

fn dispatch(action: &Action, args: &[String]) -> Result<(), String> {
    match (action.name, args) {
        ("build", [p]) => crate::actions::build(p),
        ("web", [p]) => crate::actions::web(p),
        ("site", []) => crate::actions::site(),
        ("host-wasm", [h]) => crate::actions::host_wasm(h),
        ("run", [demo, host, producer]) => crate::actions::run(demo, host, producer),
        ("test", [p]) => crate::actions::test(p),
        _ => Err("internal: bad action arguments".into()),
    }
}

/// After an action: report its outcome, then wait for Enter (q quits).
fn pause(result: &Result<(), String>) -> bool {
    println!();
    match result {
        Ok(()) => println!("done."),
        Err(e) => println!("failed: {e}"),
    }
    print!("Press Enter to return to the menu, q to quit: ");
    let _ = io::stdout().flush();
    let mut line = String::new();
    match io::stdin().read_line(&mut line) {
        Ok(0) => true, // EOF: quit
        Ok(_) => line.trim().eq_ignore_ascii_case("q"),
        Err(_) => true,
    }
}
