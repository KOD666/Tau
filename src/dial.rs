//! The "One full turn" intro and dial transition.

use std::collections::BTreeSet;
use std::f32::consts::TAU;
use std::time::Duration;

use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::UnicodeWidthStr;

use crate::model::Chat;
use crate::onboard::{self, OpenScreen};
use crate::tape::Dots;
use crate::theme::{Theme, blend};
use crate::ui::{big_enough, draw_big_time};
use crate::views::{center, put};

pub const OPEN_SECS: f32 = 2.7;
pub const UNFOLD_SECS: f32 = 0.8;
pub const FILL_SECS: f32 = 1.4;
pub const WIDEN_SECS: f32 = 1.0;
pub const FOLDBACK_SECS: f32 = 0.65;
pub const STILL_AFTER: u32 = 60;
pub const FRAME_PACE: Duration = Duration::from_millis(25);

const QUADRANTS: [char; 16] = [
    ' ', '▘', '▝', '▀', '▖', '▌', '▞', '▛', '▗', '▚', '▐', '▜', '▄', '▙', '▟', '█',
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Sides,
    Read,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Phase {
    Opening { t: f32 },
    Waiting { s: f32 },
    Unfold { t: f32, target: Target },
    Loading { s: f32, target: Target },
    Fill { t: f32, target: Target },
    Widen { t: f32, target: Target },
    FoldBack { t: f32 },
    Idle,
}

#[derive(Debug, Clone)]
pub struct Dial {
    pub phase: Phase,
    years: Vec<i32>,
    total_messages: usize,
    loaded: bool,
    skip_requested: bool,
    idle_secs: u32,
}

impl Dial {
    pub fn opening() -> Self {
        Self {
            phase: Phase::Opening { t: 0.0 },
            years: Vec::new(),
            total_messages: 0,
            loaded: false,
            skip_requested: false,
            idle_secs: 0,
        }
    }

    pub fn waiting() -> Self {
        Self {
            phase: Phase::Waiting { s: 0.0 },
            ..Self::opening()
        }
    }

    pub fn idle() -> Self {
        Self {
            phase: Phase::Idle,
            ..Self::opening()
        }
    }

    pub fn is_opening(&self) -> bool {
        matches!(self.phase, Phase::Opening { .. })
    }

    pub fn is_waiting(&self) -> bool {
        matches!(self.phase, Phase::Waiting { .. })
    }

    pub fn is_widening(&self) -> bool {
        matches!(self.phase, Phase::Widen { .. })
    }

    pub fn is_transitioning(&self) -> bool {
        matches!(
            self.phase,
            Phase::Unfold { .. }
                | Phase::Loading { .. }
                | Phase::Fill { .. }
                | Phase::Widen { .. }
                | Phase::FoldBack { .. }
        )
    }

    pub fn widen_target(&self) -> Option<Target> {
        match self.phase {
            Phase::Widen { target, .. } => Some(target),
            _ => None,
        }
    }

    pub fn finish_opening(&mut self) {
        if self.is_opening() {
            self.phase = Phase::Waiting { s: 0.0 };
            self.idle_secs = 0;
        }
    }

    pub fn enter_waiting(&mut self) {
        self.phase = Phase::Waiting { s: 0.0 };
        self.loaded = false;
        self.skip_requested = false;
        self.idle_secs = 0;
    }

    pub fn enter_idle(&mut self) {
        self.phase = Phase::Idle;
        self.loaded = false;
        self.skip_requested = false;
    }

    pub fn start_drop(&mut self, target: Target, summary: Option<(Vec<i32>, usize)>) {
        if let Some((years, total)) = summary {
            self.years = years;
            self.total_messages = total;
            self.loaded = true;
        } else {
            self.years.clear();
            self.total_messages = 0;
            self.loaded = false;
        }
        self.skip_requested = false;
        self.idle_secs = 0;
        self.phase = Phase::Unfold { t: 0.0, target };
    }

    pub fn set_loaded(&mut self, years: Vec<i32>, total_messages: usize) -> Option<Target> {
        self.years = years;
        self.total_messages = total_messages;
        self.loaded = true;
        match self.phase {
            Phase::Unfold { target, .. } | Phase::Loading { target, .. } if self.skip_requested => {
                self.enter_idle();
                Some(target)
            }
            Phase::Loading { target, .. } => {
                self.phase = Phase::Fill { t: 0.0, target };
                None
            }
            _ => None,
        }
    }

    pub fn start_foldback(&mut self) {
        self.loaded = false;
        self.skip_requested = false;
        self.idle_secs = 0;
        self.phase = Phase::FoldBack { t: 0.0 };
    }

    pub fn start_widen(&mut self, target: Target) {
        self.skip_requested = false;
        self.idle_secs = 0;
        self.phase = Phase::Widen { t: 0.0, target };
    }

    pub fn skip(&mut self) -> Option<Target> {
        match self.phase {
            Phase::Opening { .. } => {
                self.finish_opening();
                None
            }
            Phase::FoldBack { .. } => {
                self.enter_waiting();
                None
            }
            Phase::Unfold { .. } | Phase::Loading { .. } if !self.loaded => {
                self.skip_requested = true;
                None
            }
            Phase::Unfold { target, .. }
            | Phase::Loading { target, .. }
            | Phase::Fill { target, .. }
            | Phase::Widen { target, .. } => {
                self.enter_idle();
                Some(target)
            }
            Phase::Waiting { .. } | Phase::Idle => None,
        }
    }

    pub fn wake(&mut self) {
        self.idle_secs = 0;
    }

    pub fn second(&mut self) -> bool {
        if !self.is_waiting() || self.idle_secs >= STILL_AFTER {
            return false;
        }
        self.idle_secs = self.idle_secs.saturating_add(1);
        self.idle_secs == STILL_AFTER
    }

    pub fn pace(&self) -> Option<Duration> {
        match self.phase {
            Phase::Idle => None,
            Phase::Waiting { .. } => (self.idle_secs < STILL_AFTER).then_some(FRAME_PACE),
            _ => Some(FRAME_PACE),
        }
    }

    pub fn tick(&mut self, elapsed: Duration) -> Option<Target> {
        let dt = elapsed.as_secs_f32().min(0.1);
        match self.phase {
            Phase::Opening { ref mut t } => {
                *t += dt;
                if *t >= OPEN_SECS {
                    self.phase = Phase::Waiting { s: *t };
                }
            }
            Phase::Waiting { ref mut s } => {
                if self.idle_secs < STILL_AFTER {
                    *s += dt;
                }
            }
            Phase::Unfold { ref mut t, target } => {
                *t += dt;
                if *t >= UNFOLD_SECS {
                    self.phase = if self.loaded {
                        Phase::Fill { t: 0.0, target }
                    } else {
                        Phase::Loading { s: 0.0, target }
                    };
                }
            }
            Phase::Loading { ref mut s, .. } => {
                *s += dt;
            }
            Phase::Fill { ref mut t, target } => {
                *t += dt;
                if *t >= FILL_SECS {
                    self.phase = Phase::Widen { t: 0.0, target };
                }
            }
            Phase::Widen { ref mut t, target } => {
                *t += dt;
                if *t >= WIDEN_SECS {
                    self.enter_idle();
                    return Some(target);
                }
            }
            Phase::FoldBack { ref mut t } => {
                *t += dt;
                if *t >= FOLDBACK_SECS {
                    self.phase = Phase::Waiting { s: 0.0 };
                }
            }
            Phase::Idle => {}
        }
        None
    }

    pub fn years(&self) -> &[i32] {
        &self.years
    }

    pub fn total_messages(&self) -> usize {
        self.total_messages
    }

    pub fn draw_open(&self, buf: &mut Buffer, area: Rect, screen: &mut OpenScreen, theme: &Theme) {
        if area.is_empty() {
            return;
        }
        if matches!(self.phase, Phase::Waiting { .. }) {
            let Some(logo_rect) = onboard::draw_open_buf(buf, area, screen, theme) else {
                return;
            };
            if let Phase::Waiting { s } = self.phase
                && self.idle_secs < STILL_AFTER
            {
                highlight_logo(buf, logo_rect, s, theme);
            }
            return;
        }

        // Render OpenScreen offscreen so `screen.zone` stays updated and we can fade body cells.
        let mut scratch = Buffer::empty(area);
        let Some(logo_rect) = onboard::draw_open_buf(&mut scratch, area, screen, theme) else {
            big_enough(buf, area, theme);
            return;
        };

        let geom = DialGeom::for_area(area, logo_rect);
        let dots = build_logo_dots(area, logo_rect, &geom);

        match self.phase {
            Phase::Opening { t } => {
                let sweep = io(seg(t, 0.1, 1.45));
                let k = io(seg(t, 1.45, 2.3));
                let body_a = seg(t, 2.1, OPEN_SECS);
                let ring = seg(t, 0.0, 0.3) * (1.0 - seg(t, 1.45, 1.75));
                if body_a > 0.0 {
                    composite_body(buf, &scratch, area, logo_rect, body_a, theme);
                }
                if k >= 1.0 {
                    composite_logo(buf, &scratch, area, logo_rect, t, theme);
                } else {
                    draw_morph_dots(buf, area, &dots, &geom, k, Some(sweep), t, false, theme);
                }
                if ring > 0.0 {
                    draw_ticks(buf, area, &geom, ring, theme);
                    draw_hands(buf, area, &geom, sweep, ring, theme);
                }
            }
            Phase::Unfold { t, .. } => {
                let body_a = 1.0 - seg(t, 0.0, 0.35);
                let k = 1.0 - io(seg(t, 0.15, UNFOLD_SECS));
                let ring = seg(t, 0.7, 0.95);
                if body_a > 0.0 {
                    composite_body(buf, &scratch, area, logo_rect, body_a, theme);
                }
                if t < 0.15 {
                    composite_logo(buf, &scratch, area, logo_rect, 0.0, theme);
                } else {
                    draw_morph_dots(buf, area, &dots, &geom, k, None, t, false, theme);
                }
                if ring > 0.0 {
                    draw_ticks(buf, area, &geom, ring, theme);
                }
            }
            Phase::Loading { s, .. } => {
                let sweep = (s * 0.75).rem_euclid(1.0);
                draw_morph_dots(buf, area, &dots, &geom, 0.0, Some(sweep), s, true, theme);
                draw_ticks(buf, area, &geom, 1.0, theme);
                let y = geom.cy_cell.round().max(f32::from(area.y)) as u16;
                center(
                    buf,
                    area,
                    y.min(area.bottom().saturating_sub(1)),
                    "reading the chat…",
                    Style::default().fg(theme.accent),
                );
            }
            Phase::Fill { t, .. } => {
                let sweep = (t / FILL_SECS).clamp(0.0, 1.0);
                draw_fill_dots(buf, area, &dots, &geom, sweep, theme);
                draw_ticks(buf, area, &geom, 1.0, theme);
                draw_fill_readout(
                    buf,
                    area,
                    &geom,
                    &self.years,
                    self.total_messages,
                    sweep,
                    theme,
                );
            }
            Phase::FoldBack { t } => {
                let k = io((t / FOLDBACK_SECS).clamp(0.0, 1.0));
                let body_a = seg(t, 0.2, FOLDBACK_SECS);
                if body_a > 0.0 {
                    composite_body(buf, &scratch, area, logo_rect, body_a, theme);
                }
                if k >= 1.0 {
                    composite_logo(buf, &scratch, area, logo_rect, 0.0, theme);
                } else {
                    draw_morph_dots(buf, area, &dots, &geom, k, None, t, false, theme);
                }
            }
            Phase::Waiting { .. } | Phase::Widen { .. } | Phase::Idle => {}
        }
    }

    pub fn mask_widen(&self, buf: &mut Buffer, area: Rect, theme: &Theme) {
        let Phase::Widen { t, .. } = self.phase else {
            return;
        };
        if area.is_empty() {
            return;
        }
        let iris = io((t / WIDEN_SECS).clamp(0.0, 1.0));
        let cx = f32::from(area.x) * 2.0 + f32::from(area.width);
        let cy = f32::from(area.y) * 4.0 + f32::from(area.height) * 2.0;
        let r0 = dial_radius(area);
        let max_dx = f32::from(area.width);
        let max_dy = f32::from(area.height) * 2.0;
        let max_r = max_dx.hypot(max_dy) + 4.0;
        let radius = r0 + iris * (max_r - r0);

        for y in area.y..area.bottom() {
            let mut x = area.x;
            while x < area.right() {
                let width = buf[(x, y)].symbol().width().max(1);
                let cell_r =
                    ((f32::from(x) + 0.5) * 2.0 - cx).hypot((f32::from(y) + 0.5) * 4.0 - cy);
                if width == 2 && x + 1 < area.right() {
                    let right_r = ((f32::from(x + 1) + 0.5) * 2.0 - cx)
                        .hypot((f32::from(y) + 0.5) * 4.0 - cy);
                    if cell_r > radius || right_r > radius {
                        clear_cell(buf, x, y);
                        clear_cell(buf, x + 1, y);
                    }
                    x += 2;
                    continue;
                }
                if cell_r > radius {
                    clear_cell(buf, x, y);
                }
                x += 1;
            }
        }

        if iris < 1.0 {
            let mut edge = Dots::new(area);
            let steps = ((TAU * radius).ceil() as usize).clamp(120, 900);
            for i in 0..steps {
                let q = i as f32 / steps as f32 * TAU;
                edge.set(
                    cx - f32::from(area.x) * 2.0 + q.sin() * radius,
                    cy - f32::from(area.y) * 4.0 - q.cos() * radius,
                );
            }
            let color = blend(theme.accent, theme.line, iris);
            edge.draw(buf, Style::default().fg(color));
        }
    }
}

pub fn chat_summary(chats: &[Chat]) -> (Vec<i32>, usize) {
    let mut years = BTreeSet::new();
    let mut total = 0usize;
    for chat in chats {
        for (year, _) in chat.years() {
            years.insert(year);
        }
        total = total.saturating_add(chat.messages().len());
    }
    (years.into_iter().collect(), total)
}

pub fn year_labels(
    years: &[i32],
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    area: Rect,
) -> Vec<(u16, u16, i32)> {
    let n = years.len();
    if n == 0 || area.width < 4 || area.height == 0 {
        return Vec::new();
    }
    let limit = n.min(12);
    let mut candidates = Vec::new();
    if n <= 12 {
        candidates.extend(0..n);
    } else {
        // Sample evenly and always consider the first and last years.
        for i in 0..limit {
            let idx = (i * (n - 1)) / (limit - 1);
            if !candidates.contains(&idx) {
                candidates.push(idx);
            }
        }
    }

    let mut placed: Vec<(u16, u16, i32)> = Vec::new();
    for idx in candidates {
        let q = (idx as f32 + 0.5) / n as f32 * TAU;
        let x_f = cx + q.sin() * rx - 2.0;
        let y_f = cy - q.cos() * ry;
        let x = x_f
            .round()
            .clamp(f32::from(area.x), f32::from(area.right().saturating_sub(4)))
            as u16;
        let y = y_f.round().clamp(
            f32::from(area.y),
            f32::from(area.bottom().saturating_sub(1)),
        ) as u16;
        let overlaps = placed
            .iter()
            .any(|&(px, py, _)| py == y && x < px + 5 && px < x + 5);
        if !overlaps {
            placed.push((x, y, years[idx]));
        }
    }
    placed
}

fn seg(t: f32, a: f32, b: f32) -> f32 {
    if b <= a {
        return f32::from(t >= b);
    }
    ((t - a) / (b - a)).clamp(0.0, 1.0)
}

fn io(t: f32) -> f32 {
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn format_count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().rev().enumerate() {
        if i > 0 && i % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.chars().rev().collect()
}

fn dial_radius(area: Rect) -> f32 {
    let h_dots = f32::from(area.height) * 4.0;
    let w_dots = f32::from(area.width) * 2.0;
    let by_h = h_dots * 0.5 - 14.0;
    let by_w = w_dots * 0.5 - 14.0;
    by_h.min(by_w).clamp(16.0, 36.0)
}

struct DialGeom {
    cx: f32,
    cy: f32,
    cx_cell: f32,
    cy_cell: f32,
    r: f32,
    logo_cx: f32,
    logo_cy: f32,
}

impl DialGeom {
    fn for_area(area: Rect, logo_rect: Rect) -> Self {
        let r = dial_radius(area);
        let cx_cell = f32::from(area.width) * 0.5;
        let cy_cell = if area.height >= 30 {
            f32::from(area.height) * 0.42
        } else {
            f32::from(area.height) * 0.46
        };
        Self {
            cx: cx_cell * 2.0,
            cy: cy_cell * 4.0,
            cx_cell,
            cy_cell,
            r,
            logo_cx: (f32::from(logo_rect.x - area.x) + f32::from(logo_rect.width) * 0.5) * 2.0,
            logo_cy: (f32::from(logo_rect.y - area.y) + f32::from(logo_rect.height) * 0.5) * 4.0,
        }
    }
}

struct LogoDot {
    lx: f32,
    ly: f32,
    a: f32,
    rx: f32,
    ry: f32,
}

fn build_logo_dots(area: Rect, logo_rect: Rect, geom: &DialGeom) -> Vec<LogoDot> {
    let logo: &[&str] = if area.height >= 30 {
        &onboard::LOGO
    } else {
        &onboard::SMALL_LOGO
    };
    let x0 = f32::from(logo_rect.x - area.x);
    let y0 = f32::from(logo_rect.y - area.y);
    let mut raw = Vec::new();
    for (row, line) in logo.iter().enumerate() {
        for (col, ch) in line.chars().enumerate() {
            let Some(q) = QUADRANTS.iter().position(|&c| c == ch) else {
                continue;
            };
            if q == 0 {
                continue;
            }
            for b in 0..4 {
                if (q >> b) & 1 != 0 {
                    for v in 0..2 {
                        let px = (x0 + col as f32) * 2.0 + (b & 1) as f32;
                        let py = (y0 + row as f32) * 4.0 + if b > 1 { 2.0 } else { 0.0 } + v as f32;
                        raw.push((px, py));
                    }
                }
            }
        }
    }
    raw.sort_by(|p, q| {
        let ap = (p.0 - geom.logo_cx)
            .atan2(geom.logo_cy - p.1)
            .rem_euclid(TAU);
        let aq = (q.0 - geom.logo_cx)
            .atan2(geom.logo_cy - q.1)
            .rem_euclid(TAU);
        ap.partial_cmp(&aq).unwrap_or(std::cmp::Ordering::Equal)
    });
    let n = raw.len().max(1);
    raw.into_iter()
        .enumerate()
        .map(|(i, (lx, ly))| {
            let a = i as f32 / n as f32 * TAU;
            let ring = geom.r + (i % 3) as f32 * 1.4;
            LogoDot {
                lx,
                ly,
                a,
                rx: geom.cx + a.sin() * ring,
                ry: geom.cy - a.cos() * ring,
            }
        })
        .collect()
}

fn highlight_logo(buf: &mut Buffer, logo_rect: Rect, s: f32, theme: &Theme) {
    if logo_rect.is_empty() {
        return;
    }
    let cx = f32::from(logo_rect.width) * 0.5;
    let cy = f32::from(logo_rect.height) * 0.5;
    let rows = f32::from(logo_rect.height.saturating_sub(1).max(1));
    for r in 0..logo_rect.height {
        let y = logo_rect.y + r;
        let base = theme.accent_fade(f32::from(r) / rows);
        for c in 0..logo_rect.width {
            let x = logo_rect.x + c;
            if buf.cell((x, y)).is_none_or(|cell| cell.symbol() == " ") {
                continue;
            }
            let dx = f32::from(c) + 0.5 - cx;
            let dy = (f32::from(r) + 0.5 - cy) * 2.0;
            let a = dx.atan2(-dy).rem_euclid(TAU);
            let w = 0.5 + 0.5 * (a - s * 0.9).cos();
            let color = blend(base, theme.ink, w.powi(14));
            buf[(x, y)].set_fg(color);
        }
    }
}

fn composite_logo(
    buf: &mut Buffer,
    src: &Buffer,
    area: Rect,
    logo_rect: Rect,
    s: f32,
    theme: &Theme,
) {
    for y in logo_rect.y..logo_rect.bottom().min(area.bottom()) {
        for x in logo_rect.x..logo_rect.right().min(area.right()) {
            let cell = &src[(x, y)];
            if cell.symbol() != " " {
                buf[(x, y)] = cell.clone();
            }
        }
    }
    highlight_logo(buf, logo_rect, s, theme);
}

fn composite_body(
    buf: &mut Buffer,
    src: &Buffer,
    area: Rect,
    logo_rect: Rect,
    alpha: f32,
    theme: &Theme,
) {
    for y in area.y..area.bottom() {
        let mut x = area.x;
        while x < area.right() {
            if logo_rect.contains((x, y).into()) {
                x += 1;
                continue;
            }
            let cell = &src[(x, y)];
            let w = cell.symbol().width().max(1);
            if cell.symbol() == " " && cell.bg == Color::Reset {
                x += w as u16;
                continue;
            }
            let mut dst = cell.clone();
            if alpha < 1.0 {
                dst.set_fg(blend(theme.soft, cell.fg, alpha));
                if cell.bg != Color::Reset {
                    dst.set_bg(blend(theme.soft, cell.bg, alpha));
                }
            }
            if w == 2 && x + 1 < area.right() {
                if !logo_rect.contains((x + 1, y).into()) {
                    buf[(x, y)] = dst;
                    buf[(x + 1, y)] = src[(x + 1, y)].clone();
                }
                x += 2;
            } else {
                buf[(x, y)] = dst;
                x += 1;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_morph_dots(
    buf: &mut Buffer,
    area: Rect,
    dots: &[LogoDot],
    geom: &DialGeom,
    k: f32,
    sweep: Option<f32>,
    s: f32,
    spin_tail: bool,
    theme: &Theme,
) {
    let mut base = Dots::new(area);
    let mut glow = Dots::new(area);
    let spin = (1.0 - k) * k * 1.6;
    for p in dots {
        if !spin_tail
            && let Some(sw) = sweep
            && p.a > sw * TAU
        {
            continue;
        }
        let x = lerp(p.rx, p.lx, k);
        let y = lerp(p.ry, p.ly, k);
        let px = geom.cx + (x - geom.cx) * (1.0 + spin * 0.3) + (y - geom.cy) * spin * 0.35;
        let w = 0.5 + 0.5 * (p.a - s * 0.9).cos();
        let lit = if spin_tail && let Some(sw) = sweep {
            let dist = (sw * TAU - p.a).rem_euclid(TAU);
            dist < 1.2
        } else {
            w.powi(14) > 0.35
        };
        if lit {
            glow.set(px, y);
        } else {
            base.set(px, y);
        }
    }
    base.draw_blank(buf, Style::default().fg(theme.accent));
    glow.draw_blank(
        buf,
        Style::default().fg(blend(theme.accent, theme.ink, 0.85)),
    );
}

fn draw_fill_dots(
    buf: &mut Buffer,
    area: Rect,
    dots: &[LogoDot],
    geom: &DialGeom,
    sweep: f32,
    theme: &Theme,
) {
    let _ = geom;
    let mut dim = Dots::new(area);
    let mut lit = Dots::new(area);
    for p in dots {
        if p.a <= sweep * TAU {
            lit.set(p.rx, p.ry);
        } else {
            dim.set(p.rx, p.ry);
        }
    }
    dim.draw_blank(buf, Style::default().fg(theme.line));
    lit.draw_blank(buf, Style::default().fg(theme.accent));
}

fn draw_ticks(buf: &mut Buffer, area: Rect, geom: &DialGeom, ring: f32, theme: &Theme) {
    let mut minor = Dots::new(area);
    let mut major = Dots::new(area);
    let outer = (geom.r - 4.0).max(8.0);
    for i in 0..60 {
        let q = i as f32 / 60.0 * TAU;
        let is_major = i % 5 == 0;
        let len = if is_major { 4 } else { 1 };
        for d in 0..len {
            let rad = outer - d as f32;
            let x = geom.cx + q.sin() * rad;
            let y = geom.cy - q.cos() * rad;
            if is_major {
                major.set(x, y);
            } else {
                minor.set(x, y);
            }
        }
    }
    let minor_col = blend(theme.soft, theme.line, ring * 0.7);
    let major_col = blend(theme.soft, theme.muted, ring);
    minor.draw_blank(buf, Style::default().fg(minor_col));
    major.draw_blank(buf, Style::default().fg(major_col));
}

fn draw_hands(buf: &mut Buffer, area: Rect, geom: &DialGeom, sweep: f32, ring: f32, theme: &Theme) {
    let mut hands = Dots::new(area);
    let q = sweep * TAU;
    let long = (geom.r - 8.0).max(6.0);
    let short = long * 0.55;
    hands.line(
        geom.cx,
        geom.cy,
        geom.cx + q.sin() * long,
        geom.cy - q.cos() * long,
    );
    hands.line(
        geom.cx,
        geom.cy,
        geom.cx + (q / 12.0).sin() * short,
        geom.cy - (q / 12.0).cos() * short,
    );
    let color = blend(theme.soft, theme.ink, ring);
    hands.draw_blank(buf, Style::default().fg(color));
}

fn draw_fill_readout(
    buf: &mut Buffer,
    area: Rect,
    geom: &DialGeom,
    years: &[i32],
    total_messages: usize,
    sweep: f32,
    theme: &Theme,
) {
    let hour = ((sweep * 24.0) as u32) % 24;
    let min = ((sweep * 1440.0) as u32) % 60;
    let time = format!("{hour:02}:{min:02}");
    let cx = area.x as f32 + geom.cx_cell;
    let cy = area.y as f32 + geom.cy_cell;
    let time_x = (cx - 8.5).round().max(f32::from(area.x)) as u16;
    let time_y = (cy - 2.0).round().max(f32::from(area.y)) as u16;
    draw_big_time(
        buf,
        time_x,
        time_y,
        &time,
        Style::default().fg(theme.accent),
    );

    let current_year = if years.is_empty() {
        None
    } else {
        let idx = ((sweep * years.len() as f32).floor() as usize).min(years.len() - 1);
        Some(years[idx])
    };
    if let Some(yr) = current_year {
        center(
            buf,
            area,
            time_y.saturating_add(4),
            &yr.to_string(),
            Style::default().fg(theme.ink).add_modifier(Modifier::BOLD),
        );
    }

    let rx = geom.r * 0.5 + 7.0;
    let ry = geom.r * 0.25 + 1.5;
    for (lx, ly, year) in year_labels(years, cx, cy, rx, ry, area) {
        let lit = current_year.is_some_and(|cur| cur >= year);
        let style = if lit {
            Style::default().fg(theme.ink).add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme.line)
        };
        put(buf, lx, ly, &year.to_string(), style);
    }

    let count = ((total_messages as f32) * sweep).round() as usize;
    let label = format!("{} messages, one turn", format_count(count));
    let count_y = (cy + ry + 1.5).round().clamp(
        f32::from(area.y),
        f32::from(area.bottom().saturating_sub(1)),
    ) as u16;
    center(buf, area, count_y, &label, Style::default().fg(theme.muted));
}

fn clear_cell(buf: &mut Buffer, x: u16, y: u16) {
    if let Some(cell) = buf.cell_mut((x, y)) {
        cell.set_symbol(" ");
        cell.set_fg(Color::Reset);
        cell.set_bg(Color::Reset);
        cell.set_diff_option(CellDiffOption::None);
        cell.modifier = Modifier::empty();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::style::Color;

    fn chat_with_years(name: &str, years: &[i32]) -> Chat {
        let text: String = years
            .iter()
            .map(|y| format!("18/07/{y}, 17:16 - Asha: hi {y}\n"))
            .collect();
        Chat::new(name.into(), parse(&text, None).unwrap())
    }

    fn truecolor_theme() -> Theme {
        Theme {
            ink: Color::Rgb(0xe5, 0xe5, 0xe5),
            muted: Color::Rgb(0xa3, 0xa3, 0xa3),
            line: Color::Rgb(0x48, 0x48, 0x48),
            soft: Color::Rgb(0x26, 0x26, 0x26),
            accent: Color::Rgb(0xe8, 0xb5, 0x9b),
            on_accent: Color::Rgb(0x1c, 0x12, 0x0c),
            heat: Color::Rgb(0xf0, 0xcf, 0x7c),
            people: [Color::Rgb(0xe8, 0xb5, 0x9b); 6],
        }
    }

    #[test]
    fn opening_advances_to_waiting_and_stops_after_still_after() {
        let mut d = Dial::opening();
        assert!(d.is_opening());
        assert_eq!(d.pace(), Some(FRAME_PACE));

        for _ in 0..30 {
            d.tick(Duration::from_millis(100));
        }
        assert!(d.is_waiting());
        assert_eq!(d.pace(), Some(FRAME_PACE));

        for _ in 0..STILL_AFTER {
            d.second();
        }
        assert_eq!(d.pace(), None);

        d.wake();
        assert_eq!(d.pace(), Some(FRAME_PACE));
    }

    #[test]
    fn drop_waits_for_load_then_fills_and_widens_to_target() {
        let mut d = Dial::waiting();
        d.start_drop(Target::Sides, None);
        assert!(d.is_transitioning());

        // Past unfold without load completing -> Loading.
        for _ in 0..10 {
            assert_eq!(d.tick(Duration::from_millis(100)), None);
        }
        assert!(matches!(
            d.phase,
            Phase::Loading {
                target: Target::Sides,
                ..
            }
        ));

        // Load arrives -> Fill.
        assert_eq!(d.set_loaded(vec![2022, 2023, 2024], 1234), None);
        assert!(matches!(
            d.phase,
            Phase::Fill {
                target: Target::Sides,
                ..
            }
        ));
        assert_eq!(d.years(), &[2022, 2023, 2024]);
        assert_eq!(d.total_messages(), 1234);

        // Fill completes -> Widen.
        for _ in 0..15 {
            assert_eq!(d.tick(Duration::from_millis(100)), None);
        }
        assert!(d.is_widening());
        assert_eq!(d.widen_target(), Some(Target::Sides));

        // Widen completes -> Idle and returns target.
        let mut done = None;
        for _ in 0..12 {
            if let Some(t) = d.tick(Duration::from_millis(100)) {
                done = Some(t);
                break;
            }
        }
        assert_eq!(done, Some(Target::Sides));
        assert!(matches!(d.phase, Phase::Idle));
        assert_eq!(d.pace(), None);
    }

    #[test]
    fn skip_during_inflight_load_finishes_as_soon_as_loaded() {
        let mut d = Dial::waiting();
        d.start_drop(Target::Sides, None);
        assert_eq!(d.skip(), None);
        assert_eq!(d.set_loaded(vec![2024], 10), Some(Target::Sides));
        assert!(matches!(d.phase, Phase::Idle));
    }

    #[test]
    fn skip_after_load_or_demo_finishes_immediately() {
        let mut d = Dial::waiting();
        d.start_drop(Target::Read, Some((vec![2024], 42)));
        assert_eq!(d.skip(), Some(Target::Read));
        assert!(matches!(d.phase, Phase::Idle));

        d.start_widen(Target::Read);
        assert!(d.is_widening());
        assert_eq!(d.skip(), Some(Target::Read));
        assert!(matches!(d.phase, Phase::Idle));
    }

    #[test]
    fn foldback_returns_to_waiting() {
        let mut d = Dial::waiting();
        d.start_drop(Target::Sides, None);
        d.start_foldback();
        assert!(matches!(d.phase, Phase::FoldBack { .. }));
        for _ in 0..10 {
            d.tick(Duration::from_millis(100));
        }
        assert!(d.is_waiting());
    }

    #[test]
    fn chat_summary_spans_all_chats_and_sums_messages() {
        let a = chat_with_years("A", &[2019, 2021]);
        let b = chat_with_years("B", &[2020, 2021, 2025]);
        let (years, total) = chat_summary(&[a, b]);
        assert_eq!(years, vec![2019, 2020, 2021, 2025]);
        assert_eq!(total, 5);
    }

    #[test]
    fn year_labels_over_12_do_not_overlap() {
        let years: Vec<i32> = (2005..=2025).collect();
        for (w, h) in [(80, 20), (120, 36), (160, 45)] {
            let area = Rect::new(0, 0, w, h);
            let labels = year_labels(
                &years,
                w as f32 / 2.0,
                h as f32 / 2.0,
                (w as f32 * 0.22).min(26.0),
                (h as f32 * 0.35).min(12.0),
                area,
            );
            assert!(
                labels.len() <= 12,
                "too many labels at {w}x{h}: {}",
                labels.len()
            );
            assert!(!labels.is_empty());
            for (i, &(x1, y1, _)) in labels.iter().enumerate() {
                assert!(
                    x1 + 4 <= w && y1 < h,
                    "out of bounds at {w}x{h}: ({x1},{y1})"
                );
                for &(x2, y2, _) in &labels[i + 1..] {
                    let overlap = y1 == y2 && x1 < x2 + 4 && x2 < x1 + 4;
                    assert!(
                        !overlap,
                        "overlapping labels at {w}x{h}: ({x1},{y1}) vs ({x2},{y2})"
                    );
                }
            }
        }
    }

    #[test]
    fn renders_all_phases_and_sizes_without_panicking() {
        let themes = [truecolor_theme(), Theme::fallback()];
        let sizes = [(1, 1), (80, 20), (120, 36), (160, 45)];
        let phases = [
            Phase::Opening { t: 0.0 },
            Phase::Opening { t: 0.8 },
            Phase::Opening { t: 2.3 },
            Phase::Opening { t: 2.7 },
            Phase::Waiting { s: 1.5 },
            Phase::Unfold {
                t: 0.4,
                target: Target::Sides,
            },
            Phase::Loading {
                s: 1.2,
                target: Target::Sides,
            },
            Phase::Fill {
                t: 0.7,
                target: Target::Sides,
            },
            Phase::Fill {
                t: 1.4,
                target: Target::Read,
            },
            Phase::Widen {
                t: 0.5,
                target: Target::Read,
            },
            Phase::FoldBack { t: 0.3 },
        ];

        for theme in &themes {
            let mut open = OpenScreen::default();
            for phase in &phases {
                let mut d = Dial::idle();
                d.phase = phase.clone();
                let area = Rect::new(0, 0, 0, 0);
                let mut buf = Buffer::empty(area);
                if matches!(phase, Phase::Widen { .. }) {
                    d.mask_widen(&mut buf, area, theme);
                } else {
                    d.draw_open(&mut buf, area, &mut open, theme);
                }
            }
        }

        for theme in &themes {
            for &(w, h) in &sizes {
                let mut open = OpenScreen::default();
                for phase in &phases {
                    let mut d = Dial::idle();
                    d.phase = phase.clone();
                    d.years = (2019..=2026).collect();
                    d.total_messages = 48_214;
                    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
                    t.draw(|f| {
                        let area = f.area();
                        if matches!(phase, Phase::Widen { .. }) {
                            d.mask_widen(f.buffer_mut(), area, theme);
                        } else {
                            d.draw_open(f.buffer_mut(), area, &mut open, theme);
                        }
                    })
                    .unwrap();
                    let text = t.backend().to_string();
                    if w >= 80 && h >= 20 {
                        if matches!(phase, Phase::Waiting { .. }) {
                            let want = if h >= 30 {
                                "▟█▀▀▀▀███▀▀▀▀▀▀▀"
                            } else {
                                "▟████████"
                            };
                            assert!(text.contains(want), "missing logo at {w}x{h}");
                            assert!(text.contains("Drop your exported chat here"));
                        }
                        if matches!(phase, Phase::Loading { .. }) {
                            assert!(
                                text.contains("reading the chat…"),
                                "missing loading text at {w}x{h}"
                            );
                        }
                        if matches!(phase, Phase::Fill { t, .. } if *t > 0.5) {
                            assert!(
                                text.contains("one turn"),
                                "missing count text at {w}x{h}:\n{text}"
                            );
                        }
                    }
                }
            }
        }
    }
}
