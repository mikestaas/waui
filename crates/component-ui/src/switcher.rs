use crate::{Align, Color, Cursor, Direction, Size, Style, Tree};

/// The switcher's option lists, in the order the pickers offer them: the
/// hosts, the producers, and the demos (the desktop last).
pub const HOSTS: [&str; 3] = ["web", "tui", "iced"];
pub const PRODUCERS: [&str; 3] = ["rust", "as", "wat"];
pub const DEMOS: [&str; 4] = ["counter", "stopwatch", "todo", "desktop"];

/// The switcher's trigger (id 8): a container (the id, the hit area) around
/// an id-less "switch demo" label, with a pointer cursor. A container, not a
/// link: a link's activation is the host's, never reported, so it could not
/// open the dialog.
pub fn trigger() -> Tree {
    Tree::row(vec![Tree::text(
        "switch demo",
        Style::new(Color::Dim, Size::Small),
    )])
    .id(8)
    .align(Align::Center)
    .cursor(Cursor::Pointer)
}

/// The switcher dialog (id 30): a centered column over a backdrop (the host's
/// rendering), present only while open. Its title, a three-column grid (id 35)
/// holding the three pickers — host (id 31), producer (id 32), demo (id 33),
/// each under its label, in its own column (ids 36–38) — and the apply button
/// (id 34). The backdrop (id 30) closes it; the host draws its own close mark.
/// `host`, `producer`, and `demo` are the current selections, 0-based.
/// Selecting a picker updates that picker; the apply button navigates to the
/// chosen (host, demo, producer).
pub fn dialog(host: u32, producer: u32, demo: u32) -> Tree {
    let host_col = Tree::column(vec![
        Tree::text("host", Style::new(Color::Dim, Size::Small)),
        Tree::picker(
            HOSTS.iter().map(|s| s.to_string()).collect(),
            host,
            Style::new(Color::Neutral, Size::Medium),
        )
        .id(31),
    ])
    .id(36)
    .align(Align::Center);
    let producer_col = Tree::column(vec![
        Tree::text("producer", Style::new(Color::Dim, Size::Small)),
        Tree::picker(
            PRODUCERS.iter().map(|s| s.to_string()).collect(),
            producer,
            Style::new(Color::Neutral, Size::Medium),
        )
        .id(32),
    ])
    .id(37)
    .align(Align::Center);
    let demo_col = Tree::column(vec![
        Tree::text("demo", Style::new(Color::Dim, Size::Small)),
        Tree::picker(
            DEMOS.iter().map(|s| s.to_string()).collect(),
            demo,
            Style::new(Color::Neutral, Size::Medium),
        )
        .id(33),
    ])
    .id(38)
    .align(Align::Center);
    let grid = Tree::grid(vec![host_col, producer_col, demo_col])
        .id(35)
        .columns(3)
        .gap(8)
        .align(Align::Center);
    let apply = Tree::button("apply", Style::new(Color::Accent, Size::Medium)).id(34);
    let children = vec![
        Tree::text("switch demo", Style::new(Color::Accent, Size::Large)),
        grid,
        apply,
    ];
    Tree::dialog(Direction::Column, Align::Center, children).id(30)
}
