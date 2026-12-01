//! The sixel image encoder, for the browser's live terminal: the same
//! encoder ratatui-image uses natively (icy_sixel, its default options),
//! wrapped in the DCS `q` sequence with the slot cleared first — the bytes
//! the page's xterm.js image addon renders as the image. The `--dump` frame
//! never emits a protocol: it stays halfblocks (the vendored `halfblocks.rs`),
//! the byte-parity surface with the native host's dump.
//!
//! The raster is encoded at the host's 8x16 cell metric, so a slot of
//! `size` cells is a bitmap the terminal scales to its own cell size.

use std::num::NonZeroU16;

use icy_sixel::{sixel_encode, EncodeOptions};
use image::imageops::FilterType;
use image::DynamicImage;
use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::layout::{Rect, Size};

// The cell's pixel size, the host's 8x16 cell metric (lib.rs's `CELL_W`/
// `CELL_H` are private to its layout helpers).
const CELL_W: u32 = 8;
const CELL_H: u32 = 16;

/// The image at `size` cells: the slot cleared, then the DCS sixel.
/// `None` when the encoder rejects the raster (a `0` dimension).
pub(crate) fn encode(img: &DynamicImage, size: Size) -> Option<String> {
    if size.width == 0 || size.height == 0 {
        return None;
    }
    let img = img.resize_exact(
        u32::from(size.width) * CELL_W,
        u32::from(size.height) * CELL_H,
        FilterType::Triangle,
    );
    let rgba = img.to_rgba8();
    let data = sixel_encode(
        rgba.as_raw(),
        rgba.width() as usize,
        rgba.height() as usize,
        &EncodeOptions::default(),
    )
    .ok()?;
    let mut out = String::new();
    clear_area(&mut out, size);
    out.push_str(&data);
    Some(out)
}

/// The slot's clear, prefixed to the sequence: erase each row, then return
/// to the top (ratatui-image's `clear_area`, the same bytes the native host
/// writes before its sixel).
fn clear_area(data: &mut String, size: Size) {
    if size.height == 1 {
        data.push_str(&format!("\x1b[{}X", size.width));
    } else {
        for _ in 0..size.height {
            data.push_str(&format!("\x1b[{}X\x1b[1B", size.width));
        }
        data.push_str(&format!("\x1b[{}A", size.height));
    }
}

/// The encoded sequence into the slot: the first cell carries it (diffed as
/// unit width, so the long symbol counts as one column), and the rest of
/// the footprint is skipped — the buffer must not write over the cells the
/// image covers.
pub(crate) fn render(data: &str, size: Size, area: Rect, buf: &mut Buffer) {
    // Top-left anchored in `area`, at the image's size (the layout's rect
    // may be larger; the image does not fill its letterbox).
    let render_area = Rect::new(area.x, area.y, size.width, size.height);
    buf.cell_mut((render_area.x, render_area.y)).map(|cell| {
        cell.set_symbol(data)
            .set_diff_option(CellDiffOption::ForcedWidth(NonZeroU16::new(1).unwrap()))
    });
    let mut skip_first = false;
    for y in render_area.top()..render_area.bottom() {
        for x in render_area.left()..render_area.right() {
            if !skip_first {
                skip_first = true;
                continue;
            }
            buf.cell_mut((x, y))
                .map(|cell| cell.set_diff_option(CellDiffOption::Skip));
        }
    }
}
