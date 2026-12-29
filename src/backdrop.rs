//! What sits behind the text. By default nothing, so the terminal shows through.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

use crate::theme::{Theme, blend};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Backdrop {
    #[default]
    Clear,
    /// Stars over the see-through window.
    Stars,
    /// Faint symbols over the see-through window.
    Doodles,
    /// Filled with the colors of the sky at the time of the message being read.
    Sky,
}

impl Backdrop {
    pub const ALL: [Backdrop; 4] = [Self::Clear, Self::Stars, Self::Doodles, Self::Sky];

    pub fn name(self) -> &'static str {
        match self {
            Self::Clear => "clear",
            Self::Stars => "stars",
            Self::Doodles => "doodles",
            Self::Sky => "sky",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let mut all = Self::ALL.into_iter();
        all.find(|b| b.name().eq_ignore_ascii_case(name))
    }

    pub fn next(self) -> Self {
        let at = Self::ALL.iter().position(|&b| b == self).unwrap_or(0);
        Self::ALL[(at + 1) % Self::ALL.len()]
    }

    pub fn twinkles(self) -> bool {
        matches!(self, Self::Stars | Self::Sky)
    }
}

/// Hour, color at the top, color at the bottom.
const SKY: [(f32, [u8; 3], [u8; 3]); 7] = [
    (0.0, [7, 10, 24], [16, 17, 42]),
    (5.0, [18, 20, 46], [56, 34, 58]),
    (7.0, [31, 44, 68], [83, 56, 44]),
    (12.0, [18, 48, 63], [28, 65, 72]),
    (17.0, [43, 39, 64], [90, 48, 32]),
    (20.0, [17, 18, 43], [47, 26, 56]),
    (24.0, [7, 10, 24], [16, 17, 42]),
];
const DOODLES: [&str; 8] = ["♫", "✿", "★", "♥", "✦", "♣", "◆", "○"];
/// Clear cells wanted on both sides of a symbol.
const ROOM: u16 = 3;
const PAPER: Color = Color::Rgb(238, 240, 246);

fn rgb(c: [u8; 3]) -> Color {
    Color::Rgb(c[0], c[1], c[2])
}

/// Dark text needs a pale sky to stay readable.
fn has_dark_text(theme: &Theme) -> bool {
    matches!(theme.ink, Color::Rgb(r, g, b) if u32::from(r) + u32::from(g) + u32::from(b) < 384)
}

/// Sky color at `hour`, from the top (`t` = 0) to the bottom (1).
fn sky(hour: f32, t: f32, theme: &Theme) -> Color {
    let hour = hour.clamp(0.0, 24.0);
    let i = SKY.iter().rposition(|s| s.0 <= hour).unwrap_or(0);
    let i = i.min(SKY.len() - 2);
    let (from, to) = (SKY[i], SKY[i + 1]);
    let k = (hour - from.0) / (to.0 - from.0);
    let top = blend(rgb(from.1), rgb(to.1), k);
    let bottom = blend(rgb(from.2), rgb(to.2), k);
    let color = blend(top, bottom, t);
    if has_dark_text(theme) {
        blend(color, PAPER, 0.82)
    } else {
        color
    }
}

/// The same number from 0 to 99 for the same cell, every time.
fn scatter(x: u16, y: u16, salt: u32) -> u32 {
    let mut h = (u32::from(x).wrapping_mul(374_761_393))
        .wrapping_add(u32::from(y).wrapping_mul(668_265_263))
        .wrapping_add(salt.wrapping_mul(2_147_483_647));
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    (h ^ (h >> 16)) % 1000 / 10
}

/// Paints behind what is already drawn. Symbols only go in `inner`, and only where there
/// is clear space around them, so they never touch text.
pub fn paint(
    buf: &mut Buffer,
    area: Rect,
    inner: Rect,
    kind: Backdrop,
    hour: f32,
    beat: u32,
    theme: &Theme,
) {
    let night = !(6.0..19.0).contains(&hour);
    let sprinkle = match kind {
        Backdrop::Clear => false,
        Backdrop::Sky => night,
        Backdrop::Stars | Backdrop::Doodles => true,
    };
    // Found before the sky fills in, while only what is drawn on top has a color.
    let mut spots = Vec::new();
    if sprinkle {
        let clear = |x, y| buf[(x, y)].symbol() == " " && buf[(x, y)].bg == Color::Reset;
        for y in inner.top()..inner.bottom() {
            for x in inner.left() + ROOM..inner.right().saturating_sub(ROOM) {
                if (x - ROOM..=x + ROOM).all(|x| clear(x, y)) {
                    spots.push((x, y));
                }
            }
        }
    }
    if kind == Backdrop::Sky {
        for y in area.top()..area.bottom() {
            let t = f32::from(y - area.y) / f32::from(area.height.max(2) - 1);
            let color = sky(hour, t, theme);
            for x in area.left()..area.right() {
                let cell = &mut buf[(x, y)];
                if cell.bg == Color::Reset {
                    cell.set_bg(color);
                }
                if cell.fg == Color::Reset {
                    cell.set_fg(PAPER);
                }
            }
        }
    }
    for (x, y) in spots {
        let cell = &mut buf[(x, y)];
        if kind == Backdrop::Doodles {
            if y % 2 == 0 && (x + y / 2 % 2 * 5) % 10 == 0 {
                let which = scatter(x, y, 1) as usize % DOODLES.len();
                cell.set_symbol(DOODLES[which]).set_fg(theme.line);
            }
        } else if scatter(x, y, 1) < 2 {
            // Each star rests now and then, at its own moment.
            let bright = !(scatter(x, y, 2) + beat).is_multiple_of(5);
            let symbol = if scatter(x, y, 3) < 25 { "✦" } else { "·" };
            let color = if bright { theme.muted } else { theme.line };
            cell.set_symbol(symbol).set_fg(color);
        }
    }
}

/// Popups are cleared to see-through, which would leave holes in a filled sky.
pub fn fill_popups(buf: &mut Buffer, area: Rect, theme: &Theme) {
    let dark = Color::Rgb(14, 15, 26);
    let color = if has_dark_text(theme) { PAPER } else { dark };
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            let cell = &mut buf[(x, y)];
            if cell.bg == Color::Reset {
                cell.set_bg(color);
            }
            if cell.fg == Color::Reset {
                cell.set_fg(PAPER);
            }
        }
    }
}
