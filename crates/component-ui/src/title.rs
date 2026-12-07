use crate::{Align, Background, Color, Size, Stretch, Style, Tree};

/// The shared title line every demo's root carries: a bar row (full-width
/// under a column root) with the project name (accent, large), the repo
/// link (accent, small, `link_id`), the host's name, the producer's name,
/// and the caller's `extra` children (the desktop's window count and key
/// legend). The row takes `row_id` because a container with children must
/// have an id (see [`crate::lower_into`]). `host` is the world's
/// `host-name`; `producer` is this build's language.
pub fn title_line(row_id: u32, host: &str, producer: &str, link_id: u32, extra: Vec<Tree>) -> Tree {
    let mut children = vec![
        Tree::text("waui", Style::new(Color::Accent, Size::Large)),
        Tree::link(
            "GitHub",
            "https://github.com/mikestaas/waui",
            Style::new(Color::Accent, Size::Small),
        )
        .id(link_id),
        Tree::text(host, Style::new(Color::Dim, Size::Small)),
        Tree::text(producer, Style::new(Color::Dim, Size::Small)),
    ];
    children.extend(extra);
    Tree::row(children)
        .id(row_id)
        .align(Align::Center)
        .stretch(Stretch::Main)
        .background(Background::Bar)
        .gap(12)
        .padding(16)
}
