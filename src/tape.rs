//! The year's song as a cassette. Its reels turn and fill while the song plays, and the
//! bars under the window are the months of that year.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};

use crate::stats::short_number;
use crate::ui::{fill_bg, fmt_mmss, truncate_ellipsis};
use crate::views::{Scene, center, put};

const W: u16 = 56;
const H: u16 = 12;
/// The window with the reels, inside the cassette.
const WINDOW: Rect = Rect::new(9, 4, 38, 5);
const STEPS: [&str; 8] = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];

/// A grid of braille dots, two across and four down in every cell.
pub(crate) struct Dots {
    rect: Rect,
    cells: Vec<u8>,
}

impl Dots {
    pub(crate) fn new(rect: Rect) -> Dots {
        let cells = vec![0; usize::from(rect.width) * usize::from(rect.height)];
        Dots { rect, cells }
    }

    pub(crate) fn set(&mut self, x: f32, y: f32) {
        const BITS: [[u8; 2]; 4] = [[1, 8], [2, 16], [4, 32], [64, 128]];
        let (x, y) = (x.round(), y.round());
        let (w, h) = (usize::from(self.rect.width), usize::from(self.rect.height));
        if x >= 0.0 && y >= 0.0 && x < (w * 2) as f32 && y < (h * 4) as f32 {
            let (x, y) = (x as usize, y as usize);
            self.cells[y / 4 * w + x / 2] |= BITS[y % 4][x % 2];
        }
    }

    pub(crate) fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        let n = (x1 - x0).abs().max((y1 - y0).abs()).ceil().max(1.0) as usize;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            self.set(x0 + (x1 - x0) * t, y0 + (y1 - y0) * t);
        }
    }

    pub(crate) fn circle(&mut self, (x, y): (f32, f32), radius: f32) {
        for i in 0..72 {
            let (sin, cos) = (i as f32 * std::f32::consts::TAU / 72.0).sin_cos();
            self.set(x + radius * cos, y + radius * sin);
        }
    }

    pub(crate) fn draw(&self, buf: &mut Buffer, style: Style) {
        self.paint(buf, style, false);
    }

    pub(crate) fn draw_blank(&self, buf: &mut Buffer, style: Style) {
        self.paint(buf, style, true);
    }

    fn paint(&self, buf: &mut Buffer, style: Style, only_blank: bool) {
        for (i, &bits) in self
            .cells
            .iter()
            .enumerate()
            .filter(|(_, bits)| **bits != 0)
        {
            let (x, y) = (
                self.rect.x + i as u16 % self.rect.width,
                self.rect.y + i as u16 / self.rect.width,
            );
            if only_blank {
                let prev_wide = x > buf.area.x
                    && buf
                        .cell((x - 1, y))
                        .is_some_and(|c| unicode_width::UnicodeWidthStr::width(c.symbol()) >= 2);
                let is_blank = !prev_wide
                    && buf.cell((x, y)).is_some_and(|c| {
                        c.symbol() == " " && c.diff_option != ratatui::buffer::CellDiffOption::Skip
                    });
                if !is_blank {
                    continue;
                }
            }
            let dots = char::from_u32(0x2800 + u32::from(bits)).unwrap_or(' ');
            put(buf, x, y, dots.encode_utf8(&mut [0; 4]), style);
        }
    }
}

pub(crate) fn draw(buf: &mut Buffer, rect: Rect, scene: &Scene) {
    let &Scene {
        chat,
        year,
        age,
        theme,
        song,
    } = scene;
    let part = song.map_or(0.0, |s| {
        if s.length > 0.0 {
            (s.at / s.length).clamp(0.0, 1.0) as f32
        } else {
            0.0
        }
    });
    let x = rect.x + rect.width.saturating_sub(W) / 2;
    let y = rect.y + rect.height.saturating_sub(H + 2) / 2;

    // The shell, with a hole for the window so it stays see-through.
    let shell = Style::default().bg(theme.soft);
    fill_bg(buf, Rect::new(x, y, W, H), theme.soft);
    let window = Rect::new(x + WINDOW.x, y + WINDOW.y, WINDOW.width, WINDOW.height);
    fill_bg(buf, window, Color::Reset);
    for (dx, dy) in [(1, 0), (W - 2, 0), (1, H - 1), (W - 2, H - 1)] {
        put(buf, x + dx, y + dy, "•", shell.fg(theme.line));
    }

    // The paper label.
    let label = Rect::new(x + 4, y + 1, W - 8, 2);
    fill_bg(buf, label, theme.accent);
    let pen = Style::default().fg(theme.on_accent).bg(theme.accent);
    let bold = pen.add_modifier(Modifier::BOLD);
    let title = match song {
        Some(song) if part > 0.0 || song.playing => song.label,
        _ => chat.name.as_str(),
    };
    put(buf, label.x + 2, label.y, &year.to_string(), bold);
    let title = truncate_ellipsis(title, usize::from(label.width) - 10);
    put(buf, label.x + 8, label.y, &title, pen);
    let messages = chat.stats().years.get(&year).map_or(0, |t| t.messages);
    let count = format!("{} messages", short_number(messages));
    put(buf, label.x + 2, label.y + 1, "SIDE A", pen);
    let count_x = label.right() - 2 - count.len() as u16;
    put(buf, count_x, label.y + 1, &count, pen);

    // The left reel empties into the right one.
    let mut tape = Dots::new(window);
    let mut hubs = Dots::new(window);
    let reels = [(13.0, 1.0 - part), (62.0, part)];
    for (cx, full) in reels {
        let middle = (cx, 9.5);
        let radius = 5.0 + 4.4 * full;
        tape.circle(middle, radius);
        tape.circle(middle, radius - 1.0);
        hubs.circle(middle, 3.0);
        for spoke in 0..3 {
            let angle = age * 2.4 + spoke as f32 * std::f32::consts::TAU / 3.0;
            for r in [0.0, 1.0, 2.0, 3.0] {
                hubs.set(cx + r * angle.cos(), 9.5 + r * angle.sin());
            }
        }
    }
    for i in 0..=50 {
        tape.set(13.0 + i as f32 * 49.0 / 50.0, 19.0);
    }
    tape.draw(buf, Style::default().fg(theme.muted));
    hubs.draw(buf, Style::default().fg(theme.ink));

    // The song passes through the year's months.
    let months = chat.months(year);
    let loudest = months.iter().copied().max().unwrap_or(0).max(1);
    let now = song.filter(|s| s.playing || part > 0.0);
    let now = now.map(|_| ((part * 12.0) as usize).min(11));
    let bars = x + (W - 24) / 2;
    for (month, &n) in months.iter().enumerate() {
        let color = if now == Some(month) {
            theme.accent
        } else {
            theme.muted
        };
        let step = (n * 8).div_ceil(loudest).clamp(1, 8) - 1;
        let at = bars + month as u16 * 2;
        put(buf, at, y + H - 2, STEPS[step], shell.fg(color));
        let initial = &"JFMAMJJASOND"[month..=month];
        put(buf, at, y + H - 1, initial, shell.fg(color));
    }

    let (status, color) = match song {
        None => (
            "blank tape: start tau with --songs DIR to put songs on it".to_string(),
            theme.muted,
        ),
        Some(song) if song.playing || part > 0.0 => {
            let sign = if song.playing { "▶" } else { "paused" };
            let time = format!("{} / {}", fmt_mmss(song.at), fmt_mmss(song.length));
            (format!("{sign} {time}"), theme.accent)
        }
        Some(song) => (format!("{}, space plays it", song.label), theme.muted),
    };
    center(buf, rect, y + H + 1, &status, Style::default().fg(color));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dots_stay_inside_and_land_in_the_right_cell() {
        let mut dots = Dots::new(Rect::new(0, 0, 2, 1));
        dots.set(0.0, 0.0);
        dots.set(3.0, 3.0);
        assert_eq!(dots.cells, [1, 128]);
        for far in [(-1.0, 0.0), (4.0, 0.0), (0.0, 4.0), (f32::NAN, 0.0)] {
            dots.set(far.0, far.1);
        }
        assert_eq!(dots.cells, [1, 128]);
    }
}
