//! Chat transition and ambient motion effects.

use std::collections::HashSet;
use std::f32::consts::TAU;
use std::time::Instant;

use chrono::NaiveDate;
use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::tape::Dots;
use crate::theme::{Theme, blend};
use crate::ui::{DIGITS, month_short};
use crate::views::center;

pub const DAY_SLIDE_SECS: f32 = 0.75;
pub const SILENCE_SECS: f32 = 3.4;
pub const SILENCE_HOLD_SECS: f32 = 2.9;
pub const TIME_JUMP_SECS: f32 = 2.3;
pub const TIME_JUMP_HOLD_SECS: f32 = 1.75;
pub const NEW_YEAR_SECS: f32 = 7.0;
pub const ASH_SECS: f32 = 2.2;
pub const RAPID_KEY_MS: u64 = 250;

const ALPHA_DROP: f32 = 0.08;
const BEAT: [f32; 12] = [
    0.0, 0.0, -3.0, 0.0, 5.0, -15.0, 9.0, 0.0, 0.0, -3.0, -4.0, 0.0,
];
const BAR_BLOCKS: [&str; 8] = ["▁", "▂", "▃", "▄", "▅", "▆", "▇", "█"];
const NEW_YEAR_CAPTION: &str = "here we go again";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapCell {
    pub symbol: String,
    pub fg: Color,
    pub bg: Color,
    pub modifier: Modifier,
    pub skip: bool,
}

impl SnapCell {
    fn blank() -> Self {
        Self {
            symbol: " ".to_string(),
            fg: Color::Reset,
            bg: Color::Reset,
            modifier: Modifier::empty(),
            skip: false,
        }
    }

    fn is_blank(&self) -> bool {
        !self.skip && self.symbol == " " && self.bg == Color::Reset
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub width: u16,
    pub height: u16,
    pub cells: Vec<SnapCell>,
}

impl Snapshot {
    fn cell(&self, x: u16, y: u16) -> Option<&SnapCell> {
        if x >= self.width || y >= self.height {
            return None;
        }
        self.cells
            .get(usize::from(y) * usize::from(self.width) + usize::from(x))
    }
}

pub fn copy_rect(buf: &Buffer, rect: Rect) -> Snapshot {
    let w = usize::from(rect.width);
    let h = usize::from(rect.height);
    let mut cells = Vec::with_capacity(w * h);

    for ry in 0..rect.height {
        let row_start = cells.len();
        for rx in 0..rect.width {
            let x = rect.x.saturating_add(rx);
            let y = rect.y.saturating_add(ry);
            let snap = if let Some(c) = buf.cell((x, y)) {
                SnapCell {
                    symbol: c.symbol().to_string(),
                    fg: c.fg,
                    bg: c.bg,
                    modifier: c.modifier,
                    skip: c.diff_option == CellDiffOption::Skip,
                }
            } else {
                SnapCell::blank()
            };
            cells.push(snap);
        }

        // Heal orphaned continuation cells and truncated wide chars at edges.
        let mut rx = 0;
        while rx < w {
            let idx = row_start + rx;
            if cells[idx].skip {
                cells[idx] = SnapCell::blank();
                rx += 1;
                continue;
            }
            if cells[idx].symbol.width() >= 2 {
                if rx + 1 >= w {
                    cells[idx] = SnapCell::blank();
                    rx += 1;
                } else {
                    cells[idx + 1] = SnapCell {
                        symbol: " ".to_string(),
                        fg: cells[idx].fg,
                        bg: cells[idx].bg,
                        modifier: Modifier::empty(),
                        skip: true,
                    };
                    rx += 2;
                }
            } else {
                rx += 1;
            }
        }
    }

    Snapshot {
        width: rect.width,
        height: rect.height,
        cells,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerKind {
    Silence(i64),
    TimeJump,
    DaySlide,
}

pub fn classify_day_change(
    old_date: NaiveDate,
    new_date: NaiveDate,
    new_has_msgs: bool,
    prev_msg_day: Option<NaiveDate>,
) -> TriggerKind {
    if new_date > old_date
        && new_has_msgs
        && let Some(prev) = prev_msg_day
    {
        let gap = (new_date - prev).num_days();
        if old_date >= prev && gap >= 3 {
            return TriggerKind::Silence(gap);
        }
    }
    if (new_date - old_date).num_days().abs() > 31 {
        return TriggerKind::TimeJump;
    }
    TriggerKind::DaySlide
}

#[derive(Debug, Clone)]
pub enum Transition {
    DaySlide {
        from: Snapshot,
        dir: i8,
        age: f32,
    },
    Silence {
        from: Snapshot,
        days: i64,
        age: f32,
    },
    TimeJump {
        from: Snapshot,
        from_ym: (i32, u32),
        to_ym: (i32, u32),
        from_min: f32,
        to_min: f32,
        dir: i8,
        age: f32,
    },
}

#[derive(Debug, Clone)]
pub struct NewYear {
    pub year: i32,
    pub first_year: bool,
    pub age: f32,
    pub queued: bool,
}

#[derive(Debug, Clone)]
pub struct Ash {
    pub msg_index: usize,
    pub age: f32,
    pub done: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ClockOverride {
    Blank,
    Minutes(f64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PetOverride {
    Ghost(i64),
    NewYear,
    ShockDeleted,
}

#[derive(Debug, Default)]
pub struct Motion {
    pub transition: Option<Transition>,
    pub new_year: Option<NewYear>,
    pub ash: Option<Ash>,
    pub burned: HashSet<usize>,
    pub last_day_change: Option<Instant>,
}

impl Motion {
    pub fn active(&self) -> bool {
        self.transition.is_some()
            || self.new_year.is_some()
            || self.ash.as_ref().is_some_and(|a| !a.done)
    }

    pub fn is_transitioning(&self) -> bool {
        self.transition.is_some()
    }

    pub fn tick(&mut self, dt: f32) {
        let dt = if dt.is_finite() && dt > 0.0 { dt } else { 0.0 };

        let done_transition = match self.transition.as_mut() {
            Some(Transition::DaySlide { age, .. }) => {
                *age += dt;
                *age >= DAY_SLIDE_SECS
            }
            Some(Transition::Silence { age, .. }) => {
                *age += dt;
                *age >= SILENCE_SECS
            }
            Some(Transition::TimeJump { age, .. }) => {
                *age += dt;
                *age >= TIME_JUMP_SECS
            }
            None => false,
        };
        if done_transition {
            self.transition = None;
        }

        if let Some(ny) = self.new_year.as_mut() {
            if ny.queued {
                if self.transition.is_none() {
                    ny.queued = false;
                    ny.age = 0.0;
                }
            } else {
                ny.age += dt;
                if ny.age >= NEW_YEAR_SECS {
                    self.new_year = None;
                }
            }
        }

        if let Some(ash) = self.ash.as_mut()
            && !ash.done
        {
            ash.age += dt;
            if ash.age >= ASH_SECS {
                ash.age = ASH_SECS;
                ash.done = true;
            }
        }
    }

    pub fn cancel_all(&mut self) {
        self.transition = None;
        self.new_year = None;
        self.ash = None;
    }

    pub fn leave_day(&mut self) {
        self.ash = None;
        self.burned.clear();
    }

    pub fn clock_override(&self) -> Option<ClockOverride> {
        match &self.transition {
            Some(Transition::Silence { age, .. }) if *age < SILENCE_HOLD_SECS => {
                Some(ClockOverride::Blank)
            }
            Some(Transition::TimeJump {
                from_min,
                to_min,
                age,
                ..
            }) if *age < TIME_JUMP_HOLD_SECS => {
                let q = ease_in_out((age / TIME_JUMP_HOLD_SECS).clamp(0.0, 1.0));
                let mins = (from_min + q * 2880.0 + q * (to_min - from_min)).rem_euclid(1440.0);
                Some(ClockOverride::Minutes(f64::from(mins)))
            }
            _ => None,
        }
    }

    pub fn pet_override(&self) -> Option<PetOverride> {
        if let Some(Transition::Silence { days, age, .. }) = &self.transition
            && *age < SILENCE_HOLD_SECS
        {
            return Some(PetOverride::Ghost(*days));
        }
        if self.new_year.as_ref().is_some_and(|ny| !ny.queued) {
            return Some(PetOverride::NewYear);
        }
        if self.ash.as_ref().is_some_and(|a| !a.done) {
            return Some(PetOverride::ShockDeleted);
        }
        None
    }

    pub fn trigger_ash(&mut self, local_msg_index: usize) -> bool {
        if self.burned.insert(local_msg_index) {
            self.ash = Some(Ash {
                msg_index: local_msg_index,
                age: 0.0,
                done: false,
            });
            true
        } else {
            false
        }
    }

    pub fn is_burned(&self, local_msg_index: usize) -> bool {
        self.burned.contains(&local_msg_index)
    }

    pub fn queue_new_year(&mut self, year: i32, first_year: bool) {
        self.new_year = Some(NewYear {
            year,
            first_year,
            age: 0.0,
            queued: self.transition.is_some(),
        });
    }
}

fn seg(t: f32, a: f32, b: f32) -> f32 {
    if b <= a {
        return f32::from(t >= b);
    }
    ((t - a) / (b - a)).clamp(0.0, 1.0)
}

fn out3(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

fn ease_in_out(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

fn hash(x: f32, y: f32) -> f32 {
    let n = (x * 127.1 + y * 311.7).sin() * 43_758.547;
    n - n.floor()
}

fn fade_color(color: Color, theme: &Theme, alpha: f32) -> Color {
    blend(color, theme.soft, 1.0 - alpha.clamp(0.0, 1.0))
}

fn fade_bg(bg: Color, theme: &Theme, alpha: f32) -> Color {
    if bg == Color::Reset {
        Color::Reset
    } else {
        blend(bg, theme.soft, 1.0 - alpha.clamp(0.0, 1.0))
    }
}

fn blank_buf_cell(buf: &mut Buffer, x: u16, y: u16) {
    if let Some(c) = buf.cell_mut((x, y)) {
        c.set_symbol(" ");
        c.fg = Color::Reset;
        c.bg = Color::Reset;
        c.modifier = Modifier::empty();
        c.set_diff_option(CellDiffOption::None);
    }
}

fn heal_wide_edges(buf: &mut Buffer, rect: Rect) {
    let area = buf.area;
    let vis = rect.intersection(area);
    if vis.is_empty() {
        return;
    }
    for y in vis.y..vis.bottom() {
        if vis.x > area.x
            && buf
                .cell((vis.x, y))
                .is_some_and(|c| c.diff_option == CellDiffOption::Skip)
        {
            blank_buf_cell(buf, vis.x - 1, y);
        }
        let last_x = vis.right() - 1;
        if vis.right() < area.right()
            && buf
                .cell((last_x, y))
                .is_some_and(|c| c.symbol().width() >= 2)
        {
            blank_buf_cell(buf, last_x + 1, y);
        }
    }
}

fn clear_rect(buf: &mut Buffer, rect: Rect) {
    let vis = rect.intersection(buf.area);
    if vis.is_empty() {
        return;
    }
    heal_wide_edges(buf, vis);
    for y in vis.y..vis.bottom() {
        for x in vis.x..vis.right() {
            blank_buf_cell(buf, x, y);
        }
    }
}

fn is_blank_cell(buf: &Buffer, x: u16, y: u16) -> bool {
    if x > buf.area.x
        && buf
            .cell((x - 1, y))
            .is_some_and(|c| c.symbol().width() >= 2)
    {
        return false;
    }
    buf.cell((x, y))
        .is_some_and(|c| c.symbol() == " " && c.diff_option != CellDiffOption::Skip)
}

#[allow(clippy::too_many_arguments)]
fn write_cell_safe(
    buf: &mut Buffer,
    clip: Rect,
    x: u16,
    y: u16,
    symbol: &str,
    fg: Color,
    bg: Color,
    modifier: Modifier,
) {
    let vis = clip.intersection(buf.area);
    if vis.is_empty() || x < vis.x || x >= vis.right() || y < vis.y || y >= vis.bottom() {
        return;
    }
    let w = symbol.width();
    if w >= 2 && x + 1 >= vis.right() {
        return;
    }

    // Heal any wide character overlapping (x, y) or (x + 1, y).
    if x > buf.area.x
        && buf
            .cell((x, y))
            .is_some_and(|c| c.diff_option == CellDiffOption::Skip)
    {
        blank_buf_cell(buf, x - 1, y);
    }
    if x + 1 < buf.area.right() && buf.cell((x, y)).is_some_and(|c| c.symbol().width() >= 2) {
        blank_buf_cell(buf, x + 1, y);
    }
    if w >= 2
        && x + 2 < buf.area.right()
        && buf
            .cell((x + 1, y))
            .is_some_and(|c| c.symbol().width() >= 2)
    {
        blank_buf_cell(buf, x + 2, y);
    }

    if let Some(c) = buf.cell_mut((x, y)) {
        c.set_symbol(symbol);
        c.fg = fg;
        c.bg = bg;
        c.modifier = modifier;
        c.set_diff_option(CellDiffOption::None);
    }
    if w >= 2
        && let Some(next) = buf.cell_mut((x + 1, y))
    {
        next.set_symbol(" ");
        next.fg = fg;
        next.bg = bg;
        next.modifier = Modifier::empty();
        next.set_diff_option(CellDiffOption::Skip);
    }
}

fn blit_row(
    buf: &mut Buffer,
    rect: Rect,
    snap: &Snapshot,
    row: u16,
    dx: i32,
    alpha: f32,
    theme: &Theme,
) {
    if alpha <= ALPHA_DROP || row >= snap.height || row >= rect.height {
        return;
    }
    let dst_y = rect.y + row;
    let vis_left = i32::from(rect.x);
    let vis_right = i32::from(rect.right());
    for sx in 0..snap.width {
        let Some(cell) = snap.cell(sx, row) else {
            continue;
        };
        if cell.skip || cell.is_blank() {
            continue;
        }
        let target_x = vis_left + i32::from(sx) + dx;
        let cw = cell.symbol.width() as i32;
        if target_x < vis_left || target_x + cw.max(1) > vis_right {
            continue;
        }
        let fg = if alpha < 1.0 {
            fade_color(cell.fg, theme, alpha)
        } else {
            cell.fg
        };
        let bg = if alpha < 1.0 {
            fade_bg(cell.bg, theme, alpha)
        } else {
            cell.bg
        };
        write_cell_safe(
            buf,
            rect,
            target_x as u16,
            dst_y,
            &cell.symbol,
            fg,
            bg,
            cell.modifier,
        );
    }
}

fn blit_snapshot(buf: &mut Buffer, rect: Rect, snap: &Snapshot, alpha: f32, theme: &Theme) {
    if alpha <= ALPHA_DROP {
        return;
    }
    let rows = rect.height.min(snap.height);
    for row in 0..rows {
        blit_row(buf, rect, snap, row, 0, alpha, theme);
    }
}

fn write_text_clipped(
    buf: &mut Buffer,
    clip: Rect,
    mut x: i32,
    y: u16,
    text: &str,
    fg: Color,
    modifier: Modifier,
) {
    if y < clip.y || y >= clip.bottom() {
        return;
    }
    let mut tmp = [0u8; 4];
    for ch in text.chars() {
        let cw = ch.width().unwrap_or(0) as i32;
        if cw == 0 {
            continue;
        }
        if x >= i32::from(clip.x) && x + cw <= i32::from(clip.right()) {
            write_cell_safe(
                buf,
                clip,
                x as u16,
                y,
                ch.encode_utf8(&mut tmp),
                fg,
                Color::Reset,
                modifier,
            );
        }
        x += cw;
    }
}

pub fn draw_day_slide(
    buf: &mut Buffer,
    rect: Rect,
    from: &Snapshot,
    new_snap: &Snapshot,
    dir: i8,
    age: f32,
    theme: &Theme,
) {
    let rect = rect.intersection(buf.area);
    if rect.is_empty() {
        return;
    }
    clear_rect(buf, rect);
    let dir_f = if dir < 0 { -1.0_f32 } else { 1.0_f32 };
    let shift = 34.0_f32.min(f32::from(rect.width));

    for row in 0..rect.height {
        let dl = (f32::from(row) * 0.007).min(0.24);
        let k_out = seg(age, dl * 0.6, 0.26 + dl * 0.6).powi(2);
        if k_out < 1.0 {
            let dx = (-dir_f * k_out * shift).round() as i32;
            blit_row(buf, rect, from, row, dx, 1.0 - k_out, theme);
        }
        let k_in = 1.0 - out3(seg(age, 0.16 + dl, 0.5 + dl));
        if k_in < 1.0 {
            let dx = (dir_f * k_in * shift).round() as i32;
            blit_row(buf, rect, new_snap, row, dx, 1.0 - k_in, theme);
        }
    }
}

pub fn draw_silence(
    buf: &mut Buffer,
    rect: Rect,
    from: &Snapshot,
    new_snap: &Snapshot,
    days: i64,
    age: f32,
    theme: &Theme,
) {
    let rect = rect.intersection(buf.area);
    if rect.is_empty() {
        return;
    }
    clear_rect(buf, rect);

    if age < SILENCE_HOLD_SECS {
        for row in 0..rect.height {
            let dist = f32::from(rect.height.saturating_sub(1).saturating_sub(row));
            let delay = 0.05 * dist * 0.3;
            let alpha = 1.0 - seg(age, delay, 0.5 + delay);
            blit_row(buf, rect, from, row, 0, alpha, theme);
        }

        let dw = usize::from(rect.width) * 2;
        let dh = f32::from(rect.height) * 4.0;
        let cy = dh / 2.0;
        let amp_scale = (dh / 112.0).clamp(0.2, 1.0);
        let head = seg(age, 0.5, SILENCE_HOLD_SECS);
        let draw_w = (dw as f32 * head).round() as usize;

        let mut beat_dots = Dots::new(rect);
        let mut flat_dots = Dots::new(rect);
        let mut prev_y = cy;
        for x in 0..draw_w {
            let u = x as f32 / dw.max(1) as f32;
            let is_beat = u < 0.25 || u > 0.8;
            let dy = if is_beat {
                BEAT.get(x % 22).copied().unwrap_or(0.0) * amp_scale
            } else {
                0.0
            };
            let y = cy + dy;
            let target = if is_beat {
                &mut beat_dots
            } else {
                &mut flat_dots
            };
            let x0 = x.saturating_sub(1) as f32;
            target.line(x0, prev_y, x as f32, y);
            prev_y = y;
        }
        flat_dots.draw(
            buf,
            Style::default().fg(blend(theme.muted, theme.line, 0.45)),
        );
        beat_dots.draw(buf, Style::default().fg(theme.people[1]));

        let k = seg(age, 0.5, 0.9);
        if k > ALPHA_DROP {
            let days_total = days.max(1);
            let count =
                ((seg(age, 0.8, 2.3) * days_total as f32).ceil() as i64).clamp(1, days_total);
            let label = if count == 1 {
                "1 day".to_string()
            } else {
                format!("{count} days")
            };
            let mid_y = rect.y + rect.height / 2;
            let label_y = mid_y.saturating_sub(2).max(rect.y);
            center(
                buf,
                rect,
                label_y,
                &label,
                Style::default()
                    .fg(fade_color(theme.ink, theme, k))
                    .add_modifier(Modifier::BOLD),
            );
            let sub_y = label_y.saturating_add(1);
            if sub_y < rect.bottom() {
                center(
                    buf,
                    rect,
                    sub_y,
                    "without a word",
                    Style::default().fg(fade_color(theme.muted, theme, k)),
                );
            }
        }
    } else {
        let alpha = seg(age, SILENCE_HOLD_SECS, 3.3);
        blit_snapshot(buf, rect, new_snap, alpha, theme);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_time_jump(
    buf: &mut Buffer,
    rect: Rect,
    from: &Snapshot,
    new_snap: &Snapshot,
    from_ym: (i32, u32),
    to_ym: (i32, u32),
    dir: i8,
    age: f32,
    theme: &Theme,
) {
    let rect = rect.intersection(buf.area);
    if rect.is_empty() {
        return;
    }
    clear_rect(buf, rect);
    let dir_f = if dir < 0 { -1.0_f32 } else { 1.0_f32 };

    if age < TIME_JUMP_HOLD_SECS {
        let old_a = 1.0 - seg(age, 0.0, 0.35);
        blit_snapshot(buf, rect, from, old_a, theme);

        let q = ease_in_out(seg(age, 0.1, TIME_JUMP_HOLD_SECS));
        let ring = seg(age, 0.1, 0.4) * (1.0 - seg(age, 1.5, TIME_JUMP_HOLD_SECS));

        // Falling streaks.
        if ring > ALPHA_DROP {
            let streaks = ((usize::from(rect.width) * 70) / 86).clamp(12, 80);
            let hf = f32::from(rect.height);
            for i in 0..streaks {
                let x = rect.x + (hash(i as f32, 1.0) * f32::from(rect.width)) as u16;
                let v = 28.0 + hash(i as f32, 2.0) * 40.0;
                let len = 2 + (ring * 7.0 * hash(i as f32, 3.0)) as usize;
                let y_base = (hash(i as f32, 4.0) * hf - dir_f * age * v).rem_euclid(hf);
                let base = if i % 2 == 1 {
                    theme.people[0]
                } else {
                    theme.people[1]
                };
                for j in 0..len {
                    let yy = (y_base + dir_f * j as f32).floor() as i32;
                    if yy >= 0 && yy < i32::from(rect.height) {
                        let a = ring * 0.5 * (1.0 - j as f32 / len as f32);
                        if a > ALPHA_DROP {
                            write_cell_safe(
                                buf,
                                rect,
                                x,
                                rect.y + yy as u16,
                                "│",
                                fade_color(base, theme, a),
                                Color::Reset,
                                Modifier::empty(),
                            );
                        }
                    }
                }
            }
        }

        // Braille dial with cleared center.
        if ring > ALPHA_DROP && rect.width >= 10 && rect.height >= 6 {
            let outer_r = (f32::from(rect.width) * 0.9)
                .min(f32::from(rect.height) * 1.65)
                .clamp(8.0, 42.0);
            let inner_r = (outer_r - 2.0).max(6.0);
            let cx = f32::from(rect.width);
            let cy = f32::from(rect.height) * 2.0;

            let cx_cell = i32::from(rect.x + rect.width / 2);
            let cy_cell = i32::from(rect.y + rect.height / 2);
            let ry_max = (outer_r / 4.0).ceil() as i32;
            for dy in -ry_max..=ry_max {
                let ratio = 1.0 - (dy as f32 * 4.0 / outer_r).powi(2);
                if ratio >= 0.0 {
                    let half_w = (outer_r / 2.0 * ratio.sqrt()).floor() as i32;
                    let y = cy_cell + dy;
                    if y >= i32::from(rect.y) && y < i32::from(rect.bottom()) {
                        let start = (cx_cell - half_w).max(i32::from(rect.x)) as u16;
                        let end = (cx_cell + half_w).min(i32::from(rect.right()) - 1) as u16;
                        for x in start..=end {
                            blank_buf_cell(buf, x, y as u16);
                        }
                    }
                }
            }

            let mut track_dots = Dots::new(rect);
            let mut arc_dots = Dots::new(rect);
            let mut tick_dots = Dots::new(rect);
            let mut hand_dots = Dots::new(rect);

            for i in 0..260 {
                let frac = i as f32 / 260.0;
                let ang = frac * TAU * dir_f;
                let target = if frac < q {
                    &mut arc_dots
                } else {
                    &mut track_dots
                };
                for r in [inner_r, outer_r] {
                    target.set(cx + ang.sin() * r, cy - ang.cos() * r);
                }
            }
            for i in 0..12 {
                let ang = i as f32 / 12.0 * TAU;
                for r_off in 0..4 {
                    let r = outer_r - 6.0 - r_off as f32;
                    if r > 0.0 {
                        tick_dots.set(cx + ang.sin() * r, cy - ang.cos() * r);
                    }
                }
            }
            let hand_a = q * TAU * dir_f;
            let h_in = (outer_r * 0.38).max(2.0);
            let h_out = (outer_r * 0.81).max(4.0);
            hand_dots.line(
                cx + hand_a.sin() * h_in,
                cy - hand_a.cos() * h_in,
                cx + hand_a.sin() * h_out,
                cy - hand_a.cos() * h_out,
            );

            track_dots.draw(
                buf,
                Style::default().fg(fade_color(theme.line, theme, ring)),
            );
            arc_dots.draw(
                buf,
                Style::default().fg(fade_color(theme.accent, theme, ring)),
            );
            tick_dots.draw(
                buf,
                Style::default().fg(fade_color(theme.muted, theme, ring)),
            );
            hand_dots.draw(buf, Style::default().fg(fade_color(theme.ink, theme, ring)));

            let m_from = from_ym.0 * 12 + from_ym.1.saturating_sub(1) as i32;
            let m_to = to_ym.0 * 12 + to_ym.1.saturating_sub(1) as i32;
            let m_cur = (m_from as f32 + (m_to - m_from) as f32 * q).round() as i32;
            let year = m_cur.div_euclid(12);
            let month = (m_cur.rem_euclid(12) + 1) as u32;
            let mid_y = rect.y + rect.height / 2;
            let month_y = mid_y.saturating_sub(1).max(rect.y);
            center(
                buf,
                rect,
                month_y,
                month_short(month),
                Style::default()
                    .fg(fade_color(theme.accent, theme, ring))
                    .add_modifier(Modifier::BOLD),
            );
            if mid_y < rect.bottom() && mid_y != month_y {
                center(
                    buf,
                    rect,
                    mid_y,
                    &year.to_string(),
                    Style::default()
                        .fg(fade_color(theme.ink, theme, ring))
                        .add_modifier(Modifier::BOLD),
                );
            }
        }
    } else {
        let alpha = seg(age, TIME_JUMP_HOLD_SECS, 2.2);
        blit_snapshot(buf, rect, new_snap, alpha, theme);
    }
}

fn find_blank_block(buf: &Buffer, rect: Rect, bw: u16, bh: u16) -> Option<(u16, u16)> {
    if bw == 0 || bh == 0 || rect.width < bw || rect.height < bh {
        return None;
    }
    let pref_x = rect.x + (rect.width - bw) / 2;
    let pref_y = rect.y + (rect.height - bh).saturating_mul(3) / 4;
    let mut best: Option<(u32, u16, u16)> = None;
    for y in rect.y..=(rect.bottom() - bh) {
        for x in rect.x..=(rect.right() - bw) {
            let mut ok = true;
            'check: for dy in 0..bh {
                for dx in 0..bw {
                    if !is_blank_cell(buf, x + dx, y + dy) {
                        ok = false;
                        break 'check;
                    }
                }
            }
            if ok {
                let dist = u32::from(x.abs_diff(pref_x)) + u32::from(y.abs_diff(pref_y)) * 2;
                if best.is_none_or(|(bd, _, _)| dist < bd) {
                    best = Some((dist, x, y));
                }
            }
        }
    }
    best.map(|(_, x, y)| (x, y))
}

fn set_dot_if_blank(dots: &mut Dots, buf: &Buffer, rect: Rect, dx: f32, dy: f32) {
    let (rx, ry) = (dx.round(), dy.round());
    if rx < 0.0 || ry < 0.0 {
        return;
    }
    let cx = rect.x + (rx as u16) / 2;
    let cy = rect.y + (ry as u16) / 4;
    if cx < rect.right() && cy < rect.bottom() && is_blank_cell(buf, cx, cy) {
        dots.set(rx, ry);
    }
}

pub fn draw_new_year(
    buf: &mut Buffer,
    rect: Rect,
    year: i32,
    first_year: bool,
    age: f32,
    theme: &Theme,
) {
    let rect = rect.intersection(buf.area);
    if rect.is_empty() || age < 0.0 || age >= NEW_YEAR_SECS {
        return;
    }

    // Draw the rising year digits + optional caption FIRST, only if a blank block fits them.
    let year_str = year.to_string();
    let digits_w = (year_str.chars().count() as u16)
        .saturating_mul(4)
        .saturating_sub(1);
    let need_caption = !first_year;
    let block_w = if need_caption {
        digits_w.max(NEW_YEAR_CAPTION.len() as u16)
    } else {
        digits_w
    };
    let block_h = if need_caption { 5 } else { 3 };
    let up = out3(seg(age, 0.1, 1.0));
    let out = 1.0 - seg(age, 6.0, NEW_YEAR_SECS);
    if out > ALPHA_DROP
        && let Some((bx, rest_y)) = find_blank_block(buf, rect, block_w, block_h)
    {
        let start_y = rect.bottom().saturating_sub(1);
        let yy = (f32::from(start_y) + (f32::from(rest_y) - f32::from(start_y)) * up)
            .round()
            .max(f32::from(rest_y)) as u16;
        let digit_x0 = bx + (block_w.saturating_sub(digits_w)) / 2;
        let digit_style = fade_color(theme.heat, theme, out);
        let mut x = digit_x0;
        for ch in year_str.chars() {
            if let Some(d) = ch.to_digit(10) {
                for (r, row_str) in DIGITS[d as usize].iter().enumerate() {
                    let y = yy + r as u16;
                    if y < rect.bottom() && (0..3u16).all(|dx| is_blank_cell(buf, x + dx, y)) {
                        write_text_clipped(
                            buf,
                            rect,
                            i32::from(x),
                            y,
                            row_str,
                            digit_style,
                            Modifier::BOLD,
                        );
                    }
                }
            }
            x += 4;
        }
        if need_caption && up >= 0.99 {
            let cap_y = yy + 4;
            let cap_x = bx + (block_w.saturating_sub(NEW_YEAR_CAPTION.len() as u16)) / 2;
            if cap_y < rect.bottom()
                && (0..NEW_YEAR_CAPTION.len() as u16)
                    .all(|dx| is_blank_cell(buf, cap_x + dx, cap_y))
            {
                write_text_clipped(
                    buf,
                    rect,
                    i32::from(cap_x),
                    cap_y,
                    NEW_YEAR_CAPTION,
                    fade_color(theme.muted, theme, out),
                    Modifier::empty(),
                );
            }
        }
    }

    // Fireworks drawn only on blank, non-skip cells so existing text and wide chars stay intact.
    let colors = [
        theme.people[0],
        theme.people[1],
        theme.heat,
        theme.people[4],
    ];
    let dw = f32::from(rect.width) * 2.0;
    let dh = f32::from(rect.height) * 4.0;
    let scale_v = (dw / 172.0).min(dh / 112.0).clamp(0.45, 1.25);

    for b in 0..9 {
        let t = age - 0.3 - b as f32 * 0.62;
        if !(0.0..=1.9).contains(&t) {
            continue;
        }
        let bx = dw * (0.16 + 0.68 * hash(b as f32, 1.0));
        let by = dh * (0.14 + 0.42 * hash(b as f32, 2.0));
        let color = colors[b % colors.len()];
        if t < 0.4 {
            for j in 0..5 {
                let a = 1.0 - j as f32 / 6.0;
                if a <= ALPHA_DROP {
                    continue;
                }
                let mut dots = Dots::new(rect);
                set_dot_if_blank(
                    &mut dots,
                    buf,
                    rect,
                    bx,
                    dh + (by - dh) * (t / 0.4) + j as f32 * 2.0,
                );
                dots.draw_blank(buf, Style::default().fg(fade_color(color, theme, a)));
            }
            continue;
        }
        let u = t - 0.4;
        for j in 0..4 {
            let a = (1.0 - (u / 1.9 - 0.1 + j as f32 * 0.2)).clamp(0.0, 1.0);
            if a <= ALPHA_DROP {
                continue;
            }
            let mut dots = Dots::new(rect);
            let trail = 1.0 - j as f32 * 0.08;
            for i in 0..46 {
                let ang = i as f32 / 46.0 * TAU + hash(b as f32, i as f32) * 0.2;
                let v =
                    (20.0 + 14.0 * hash(i as f32, b as f32)) * (1.0 - (-u * 2.6).exp()) * scale_v;
                let px = bx + ang.cos() * v * trail;
                let py = by + ang.sin() * v * trail + u * u * 9.0;
                set_dot_if_blank(&mut dots, buf, rect, px, py);
            }
            dots.draw_blank(buf, Style::default().fg(fade_color(color, theme, a)));
        }
    }
}

pub fn draw_ash_line(
    buf: &mut Buffer,
    msg_rect: Rect,
    clip: Rect,
    text: &str,
    right_align: bool,
    age: f32,
    theme: &Theme,
) {
    let clip = clip.intersection(buf.area);
    let draw_rect = msg_rect.intersection(clip);
    if draw_rect.is_empty() {
        return;
    }
    let row = msg_rect.y;
    clear_rect(buf, Rect::new(draw_rect.x, row, draw_rect.width, 1));

    let gone = "⊘ gone";
    let gone_w = gone.width() as u16;
    let gone_x = if right_align {
        msg_rect.right().saturating_sub(gone_w)
    } else {
        msg_rect.x
    };

    if age >= ASH_SECS {
        write_text_clipped(
            buf,
            clip,
            i32::from(gone_x),
            row,
            gone,
            theme.muted,
            Modifier::empty(),
        );
        return;
    }

    if age > 1.4 {
        let v = seg(age, 1.4, ASH_SECS);
        if v > ALPHA_DROP {
            write_text_clipped(
                buf,
                clip,
                i32::from(gone_x),
                row,
                gone,
                fade_color(theme.muted, theme, v),
                Modifier::empty(),
            );
        }
    }

    let full = if text.starts_with("⊘ ") {
        text.to_string()
    } else {
        format!("⊘ {text}")
    };
    let full_w = full.width() as u16;
    let x0 = if right_align {
        msg_rect.right().saturating_sub(full_w)
    } else {
        msg_rect.x
    };

    let mut col = 0u16;
    let mut tmp = [0u8; 4];
    for (i, ch) in full.chars().enumerate() {
        let cw = ch.width().unwrap_or(0) as u16;
        if cw == 0 {
            continue;
        }
        let e = age - 0.03 * i as f32 - 0.1 * hash(i as f32, 2.0);
        if e < 0.0 {
            let x = x0.saturating_add(col);
            if x >= clip.x && x.saturating_add(cw) <= clip.right() {
                write_cell_safe(
                    buf,
                    clip,
                    x,
                    row,
                    ch.encode_utf8(&mut tmp),
                    theme.muted,
                    Color::Reset,
                    Modifier::empty(),
                );
            }
        } else if e < 1.1 && !ch.is_whitespace() {
            let px =
                (f32::from(x0) + f32::from(col) + e * 7.0 * hash(i as f32, 5.0)).round() as i32;
            let py = (f32::from(row) - e * 4.2 * (0.5 + hash(i as f32, 8.0))).round() as i32;
            let sym = if e < 0.25 {
                ch.encode_utf8(&mut tmp)
            } else if e < 0.6 {
                "▪"
            } else {
                "·"
            };
            let sym_w = sym.width() as i32;
            let fade = if e < 0.2 { 1.0 } else { 1.0 - seg(e, 0.3, 1.1) };
            if fade > ALPHA_DROP
                && px >= i32::from(clip.x)
                && px + sym_w <= i32::from(clip.right())
                && py >= i32::from(clip.y)
                && py < i32::from(clip.bottom())
            {
                let (ux, uy) = (px as u16, py as u16);
                let on_home = uy == row;
                let fits_blank = (0..sym_w as u16).all(|dx| is_blank_cell(buf, ux + dx, uy));
                if on_home || fits_blank {
                    let color = if e < 0.2 {
                        theme.heat
                    } else {
                        fade_color(theme.people[4], theme, fade)
                    };
                    write_cell_safe(
                        buf,
                        clip,
                        ux,
                        uy,
                        sym,
                        color,
                        Color::Reset,
                        Modifier::empty(),
                    );
                }
            }
        }
        col = col.saturating_add(cw);
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw_voice_bar(
    buf: &mut Buffer,
    rect: Rect,
    peaks: &[f32],
    progress: f32,
    elapsed_secs: f64,
    sender_color: Color,
    theme: &Theme,
    right_align: bool,
    phase: f32,
) {
    let rect = rect.intersection(buf.area);
    if rect.is_empty() {
        return;
    }
    let y = rect.y;
    clear_rect(buf, Rect::new(rect.x, y, rect.width, 1));

    let total = if elapsed_secs.is_finite() && elapsed_secs > 0.0 {
        elapsed_secs.floor() as u64
    } else {
        0
    };
    let time = format!("{}:{:02}", total / 60, total % 60);
    let chrome = 4u16.saturating_add(time.len() as u16); // "▮▮ " + " " + time
    let bars = usize::from(rect.width.saturating_sub(chrome).min(30));

    if bars == 0 {
        let short = format!("▮▮ {time}");
        let w = short.width() as u16;
        let x0 = if right_align {
            rect.right().saturating_sub(w)
        } else {
            rect.x
        };
        write_text_clipped(
            buf,
            rect,
            i32::from(x0),
            y,
            &short,
            sender_color,
            Modifier::BOLD,
        );
        return;
    }

    let total_w = chrome + bars as u16;
    let x0 = if right_align {
        rect.right().saturating_sub(total_w)
    } else {
        rect.x
    };
    write_text_clipped(
        buf,
        rect,
        i32::from(x0),
        y,
        "▮▮",
        sender_color,
        Modifier::BOLD,
    );

    let p = if progress.is_finite() {
        progress.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let head = (p * bars as f32).floor() as i32;
    let unplayed = blend(theme.line, theme.muted, 0.45);
    for i in 0..bars {
        let peak = if peaks.is_empty() {
            0.25 + 0.5 * (i as f32 * 0.55).sin().abs()
        } else {
            let idx = i * peaks.len() / bars;
            let raw = peaks[idx];
            if raw.is_finite() {
                raw.clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let mut lv = (peak * 7.0).round() as i32;
        if (i as i32 - head).abs() < 3 {
            lv += (1.6 * (phase * 14.0 + i as f32 * 2.0).sin()).round() as i32;
        }
        let lv = lv.clamp(0, 7) as usize;
        let color = if p > 0.0 && (i as i32) <= head {
            sender_color
        } else {
            unplayed
        };
        write_cell_safe(
            buf,
            rect,
            x0 + 3 + i as u16,
            y,
            BAR_BLOCKS[lv],
            color,
            Color::Reset,
            Modifier::empty(),
        );
    }
    write_text_clipped(
        buf,
        rect,
        i32::from(x0 + 3 + bars as u16 + 1),
        y,
        &time,
        theme.muted,
        Modifier::empty(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::CellDiffOption;
    use ratatui::style::Style;
    use unicode_width::UnicodeWidthStr;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).expect("valid date")
    }

    fn truecolor_theme() -> Theme {
        crate::theme::parse_scheme(
            r#"{
                "colours": {
                    "onSurface": "e5e5e5",
                    "onSurfaceVariant": "a3a3a3",
                    "outlineVariant": "484848",
                    "surfaceContainerHighest": "262626",
                    "primary": "e8b59b",
                    "onPrimary": "1c120c",
                    "tertiary": "f0cf7c",
                    "secondary": "c8b8a8",
                    "error": "d98a76",
                    "success": "95c9a8",
                    "term3": "9bbde8"
                }
            }"#,
        )
        .expect("valid theme")
    }

    fn make_buf(w: u16, h: u16) -> Buffer {
        Buffer::empty(Rect::new(0, 0, w, h))
    }

    fn row_text(buf: &Buffer, rect: Rect, y: u16) -> String {
        let mut s = String::new();
        let mut skip_next = false;
        for x in rect.x..rect.right() {
            if skip_next {
                skip_next = false;
                continue;
            }
            if let Some(c) = buf.cell((x, y))
                && c.diff_option != CellDiffOption::Skip
            {
                let sym = c.symbol();
                if sym.width() >= 2 {
                    skip_next = true;
                }
                s.push_str(sym);
            }
        }
        s
    }

    fn all_text(buf: &Buffer, rect: Rect) -> String {
        let mut out = String::new();
        for y in rect.y..rect.bottom() {
            out.push_str(&row_text(buf, rect, y));
            out.push('\n');
        }
        out
    }

    fn assert_no_split_wide_chars(buf: &Buffer, rect: Rect) {
        for y in rect.y..rect.bottom() {
            let mut x = rect.x;
            while x < rect.right() {
                let c = buf.cell((x, y)).expect("cell in rect");
                assert!(
                    c.diff_option != CellDiffOption::Skip,
                    "orphaned skip cell at ({x}, {y}) in {}x{} buffer",
                    buf.area.width,
                    buf.area.height
                );
                let w = c.symbol().width();
                if w == 2 {
                    assert!(
                        x + 1 < rect.right(),
                        "wide char {:?} truncated at right edge ({x}, {y})",
                        c.symbol()
                    );
                    let next = buf.cell((x + 1, y)).expect("continuation cell");
                    assert!(
                        next.diff_option == CellDiffOption::Skip || next.symbol() == " ",
                        "wide char {:?} at ({x}, {y}) missing continuation cell (found {:?})",
                        c.symbol(),
                        next.symbol()
                    );
                    x += 2;
                } else {
                    x += 1;
                }
            }
        }
    }

    fn populate_sample(buf: &mut Buffer, rect: Rect, label: &str) {
        for y in rect.y..rect.bottom() {
            let line = if y % 3 == 0 {
                format!("{label} row {y} 中文 😂 ok")
            } else {
                format!("{label} line {y} hello world")
            };
            buf.set_stringn(
                rect.x,
                y,
                line,
                usize::from(rect.width),
                Style::default().fg(Color::Rgb(220, 220, 220)),
            );
        }
    }

    #[test]
    fn classify_silence_and_edge_cases() {
        // 9-day gap forward onto day with messages
        assert_eq!(
            classify_day_change(d(2024, 3, 11), d(2024, 3, 20), true, Some(d(2024, 3, 11))),
            TriggerKind::Silence(9)
        );
        // Going forward from an empty day after prev_msg_day
        assert_eq!(
            classify_day_change(d(2024, 3, 15), d(2024, 3, 20), true, Some(d(2024, 3, 11))),
            TriggerKind::Silence(9)
        );
        // Exactly 3-day gap forward
        assert_eq!(
            classify_day_change(d(2024, 3, 1), d(2024, 3, 4), true, Some(d(2024, 3, 1))),
            TriggerKind::Silence(3)
        );
        // Going back over the 9-day gap -> DaySlide
        assert_eq!(
            classify_day_change(d(2024, 3, 20), d(2024, 3, 11), true, Some(d(2024, 3, 10))),
            TriggerKind::DaySlide
        );
        // Empty target day is never Silence
        assert_eq!(
            classify_day_change(d(2024, 3, 11), d(2024, 3, 20), false, Some(d(2024, 3, 11))),
            TriggerKind::DaySlide
        );
        // old_date < prev_msg_day is not Silence
        assert_eq!(
            classify_day_change(d(2024, 3, 5), d(2024, 3, 20), true, Some(d(2024, 3, 11))),
            TriggerKind::DaySlide
        );
        // 2-day gap is DaySlide
        assert_eq!(
            classify_day_change(d(2024, 3, 1), d(2024, 3, 3), true, Some(d(2024, 3, 1))),
            TriggerKind::DaySlide
        );
        // Normal next day is DaySlide
        assert_eq!(
            classify_day_change(d(2024, 3, 10), d(2024, 3, 11), true, Some(d(2024, 3, 10))),
            TriggerKind::DaySlide
        );
    }

    #[test]
    fn classify_time_jump_over_31_days() {
        assert_eq!(
            classify_day_change(d(2024, 1, 1), d(2024, 2, 2), false, None),
            TriggerKind::TimeJump
        );
        assert_eq!(
            classify_day_change(d(2024, 5, 1), d(2024, 3, 1), true, Some(d(2024, 2, 28))),
            TriggerKind::TimeJump
        );
        assert_eq!(
            classify_day_change(d(2024, 1, 1), d(2024, 2, 1), false, None),
            TriggerKind::DaySlide
        );
    }

    #[test]
    fn motion_tick_sequences_silence_then_queued_new_year() {
        let snap = copy_rect(&make_buf(4, 2), Rect::new(0, 0, 4, 2));
        let mut m = Motion {
            transition: Some(Transition::Silence {
                from: snap,
                days: 9,
                age: 0.0,
            }),
            ..Default::default()
        };
        m.queue_new_year(2025, false);

        assert!(m.active());
        assert!(m.is_transitioning());
        assert!(m.new_year.as_ref().expect("ny").queued);
        assert_eq!(m.clock_override(), Some(ClockOverride::Blank));
        assert_eq!(m.pet_override(), Some(PetOverride::Ghost(9)));

        m.tick(SILENCE_HOLD_SECS + 0.1);
        assert!(m.is_transitioning());
        assert_eq!(m.clock_override(), None);
        assert_eq!(m.pet_override(), None);
        assert!(m.new_year.as_ref().expect("ny").queued);

        m.tick(SILENCE_SECS - SILENCE_HOLD_SECS);
        assert!(!m.is_transitioning());
        assert!(m.active());
        let ny = m.new_year.as_ref().expect("ny active");
        assert!(!ny.queued);
        assert_eq!(m.pet_override(), Some(PetOverride::NewYear));

        m.tick(NEW_YEAR_SECS + 0.01);
        assert!(m.new_year.is_none());
        assert!(!m.active());
        assert_eq!(m.pet_override(), None);
    }

    #[test]
    fn motion_tick_sequences_time_jump_then_queued_new_year() {
        let snap = copy_rect(&make_buf(4, 2), Rect::new(0, 0, 4, 2));
        let mut m = Motion {
            transition: Some(Transition::TimeJump {
                from: snap,
                from_ym: (2024, 3),
                to_ym: (2025, 1),
                from_min: 1200.0,
                to_min: 0.0,
                dir: 1,
                age: 0.0,
            }),
            ..Default::default()
        };
        m.queue_new_year(2025, true);

        assert!(matches!(
            m.clock_override(),
            Some(ClockOverride::Minutes(_))
        ));
        m.tick(TIME_JUMP_SECS + 0.05);
        assert!(!m.is_transitioning());
        assert_eq!(m.clock_override(), None);
        assert!(!m.new_year.as_ref().expect("ny").queued);

        m.tick(NEW_YEAR_SECS + 0.05);
        assert!(!m.active());
    }

    #[test]
    fn ash_burns_once_per_day_visit_until_leave_day() {
        let mut m = Motion::default();
        assert!(!m.is_burned(5));
        assert!(m.trigger_ash(5));
        assert!(m.is_burned(5));
        assert!(!m.trigger_ash(5));
        assert_eq!(m.pet_override(), Some(PetOverride::ShockDeleted));
        assert!(m.active());

        m.tick(ASH_SECS + 0.1);
        assert!(m.ash.as_ref().expect("ash").done);
        assert!(m.is_burned(5));
        assert!(!m.active());
        assert_eq!(m.pet_override(), None);
        assert!(!m.trigger_ash(5));

        m.leave_day();
        assert!(!m.is_burned(5));
        assert!(m.ash.is_none());
        assert!(m.trigger_ash(5));
    }

    #[test]
    fn copy_rect_preserves_and_crops_wide_chars_safely() {
        let mut buf = make_buf(10, 2);
        buf.set_string(0, 0, "a中文b", Style::default().fg(Color::Red));
        // 'a' at 0, '中' at 1..2, '文' at 3..4, 'b' at 5
        let full = copy_rect(&buf, Rect::new(0, 0, 6, 1));
        assert_eq!(full.cells[1].symbol, "中");
        assert!(full.cells[2].skip);

        // Left edge cuts into '中' continuation at x=2 -> must blank it
        let left_cut = copy_rect(&buf, Rect::new(2, 0, 4, 1));
        assert_eq!(left_cut.cells[0].symbol, " ");
        assert!(!left_cut.cells[0].skip);
        assert_eq!(left_cut.cells[1].symbol, "文");

        // Right edge cuts off '文' continuation at x=4 -> must blank x=3
        let right_cut = copy_rect(&buf, Rect::new(0, 0, 4, 1));
        assert_eq!(right_cut.cells[3].symbol, " ");
        assert!(!right_cut.cells[3].skip);
    }

    #[test]
    fn new_year_draws_only_on_blank_cells_and_skips_digits_when_full() {
        let theme = truecolor_theme();
        let rect = Rect::new(0, 0, 80, 20);
        let mut buf = make_buf(80, 20);
        for y in 0..20 {
            buf.set_string(0, y, "X".repeat(80), Style::default().fg(theme.ink));
        }
        draw_new_year(&mut buf, rect, 2025, false, 1.5, &theme);
        let txt = all_text(&buf, rect);
        assert!(!txt.contains("here we go again"));
        assert!(!txt.contains('┏') && !txt.contains('━'));
        assert!(buf.content.iter().all(|c| c.symbol() == "X"));

        // Blank buffer with first_year = false shows caption at age 1.5
        let mut blank = make_buf(80, 20);
        draw_new_year(&mut blank, rect, 2025, false, 1.5, &theme);
        let btxt = all_text(&blank, rect);
        assert!(btxt.contains("here we go again"));
        assert!(btxt.contains('┏') || btxt.contains('┗'));

        // Blank buffer with first_year = true omits caption
        let mut first = make_buf(80, 20);
        draw_new_year(&mut first, rect, 2025, true, 1.5, &theme);
        let ftxt = all_text(&first, rect);
        assert!(!ftxt.contains("here we go again"));
        assert!(ftxt.contains('┏') || ftxt.contains('┗'));
    }

    #[test]
    fn new_year_fireworks_never_overwrite_existing_text() {
        let theme = truecolor_theme();
        let rect = Rect::new(0, 0, 80, 20);
        let mut buf = make_buf(80, 20);
        buf.set_string(10, 5, "KEEPME 中文 😂", Style::default().fg(theme.ink));
        buf.set_string(30, 8, "HELLO", Style::default().fg(theme.ink));
        draw_new_year(&mut buf, rect, 2025, false, 2.0, &theme);
        let row5 = row_text(&buf, rect, 5);
        assert!(row5.contains("KEEPME 中文 😂"), "row 5 altered: {row5:?}");
        assert_eq!(buf[(10, 5)].symbol(), "K");
        let hello: String = (30..35).map(|x| buf[(x, 8)].symbol()).collect();
        assert_eq!(hello, "HELLO");
        assert_no_split_wide_chars(&buf, rect);
    }

    #[test]
    fn day_slide_mirrors_direction() {
        let theme = truecolor_theme();
        let rect = Rect::new(0, 0, 80, 20);
        let mut old_buf = make_buf(80, 20);
        old_buf.set_string(35, 0, "OLD", Style::default().fg(theme.ink));
        let new_buf = make_buf(80, 20);
        let from = copy_rect(&old_buf, rect);
        let next = copy_rect(&new_buf, rect);

        let mut fwd = make_buf(80, 20);
        draw_day_slide(&mut fwd, rect, &from, &next, 1, 0.16, &theme);
        let mut bwd = make_buf(80, 20);
        draw_day_slide(&mut bwd, rect, &from, &next, -1, 0.16, &theme);

        let find_o = |b: &Buffer| (0..80u16).find(|&x| b[(x, 0)].symbol() == "O");
        let fx = find_o(&fwd).expect("O present moving forward");
        let bx = find_o(&bwd).expect("O present moving back");
        assert!(fx < 35, "dir=+1 pushes old row left, got {fx}");
        assert!(bx > 35, "dir=-1 pushes old row right, got {bx}");
    }

    #[test]
    fn ash_line_replaces_with_gone_after_duration() {
        let theme = truecolor_theme();
        let clip = Rect::new(0, 0, 80, 20);
        let msg_rect = Rect::new(4, 10, 40, 1);
        let mut buf = make_buf(80, 20);
        draw_ash_line(
            &mut buf,
            msg_rect,
            clip,
            "This message was deleted",
            false,
            ASH_SECS,
            &theme,
        );
        let row = row_text(&buf, clip, 10);
        assert!(row.contains("⊘ gone"), "expected '⊘ gone', got {row:?}");
        assert_eq!(buf[(4, 10)].fg, theme.muted);
    }

    #[test]
    fn voice_bar_single_line_and_capped_width() {
        let theme = truecolor_theme();
        let rect = Rect::new(2, 5, 60, 1);
        let mut buf = make_buf(80, 20);
        let peaks = vec![0.2, 0.5, 0.9, 0.4, 0.7, 0.3];
        draw_voice_bar(
            &mut buf,
            rect,
            &peaks,
            0.5,
            18.0,
            theme.people[0],
            &theme,
            false,
            0.25,
        );
        let line = row_text(&buf, rect, 5);
        assert!(line.contains("▮▮"), "missing pause icon: {line:?}");
        assert!(line.contains("0:18"), "missing elapsed time: {line:?}");
        let bar_count = line.chars().filter(|c| "▁▂▃▄▅▆▇█".contains(*c)).count();
        assert_eq!(bar_count, 30, "wide rect should cap bars at 30: {line:?}");
        assert_eq!(buf[(2, 4)].symbol(), " ");
        assert_eq!(buf[(2, 6)].symbol(), " ");
        assert_no_split_wide_chars(&buf, Rect::new(0, 0, 80, 20));

        let narrow = Rect::new(2, 7, 18, 1);
        draw_voice_bar(
            &mut buf,
            narrow,
            &peaks,
            0.5,
            18.0,
            theme.people[0],
            &theme,
            false,
            0.25,
        );
        let narrow_line = row_text(&buf, narrow, 7);
        let narrow_bars = narrow_line
            .chars()
            .filter(|c| "▁▂▃▄▅▆▇█".contains(*c))
            .count();
        assert!(
            narrow_bars < 30 && narrow_bars > 0,
            "narrow rect should shrink bars: {narrow_line:?}"
        );
    }

    #[test]
    fn silence_and_time_jump_show_center_readouts_and_reveal_new_day() {
        let theme = truecolor_theme();
        let rect = Rect::new(0, 0, 80, 20);
        let mut old_buf = make_buf(80, 20);
        let mut new_buf = make_buf(80, 20);
        old_buf.set_string(4, 4, "OLD_MSG", Style::default().fg(theme.ink));
        new_buf.set_string(4, 4, "NEW_MSG", Style::default().fg(theme.ink));
        let from = copy_rect(&old_buf, rect);
        let next = copy_rect(&new_buf, rect);

        let mut buf = make_buf(80, 20);
        draw_silence(&mut buf, rect, &from, &next, 9, 2.4, &theme);
        let s_mid = all_text(&buf, rect);
        assert!(s_mid.contains("9 days"), "missing counter: {s_mid:?}");
        assert!(
            s_mid.contains("without a word"),
            "missing caption: {s_mid:?}"
        );

        draw_silence(&mut buf, rect, &from, &next, 9, SILENCE_SECS, &theme);
        assert!(all_text(&buf, rect).contains("NEW_MSG"));

        draw_time_jump(
            &mut buf,
            rect,
            &from,
            &next,
            (2024, 3),
            (2025, 1),
            1,
            1.0,
            &theme,
        );
        let j_mid = all_text(&buf, rect);
        assert!(
            j_mid.contains("2024") || j_mid.contains("2025"),
            "missing year in dial: {j_mid:?}"
        );

        draw_time_jump(
            &mut buf,
            rect,
            &from,
            &next,
            (2024, 3),
            (2025, 1),
            1,
            TIME_JUMP_SECS,
            &theme,
        );
        assert!(all_text(&buf, rect).contains("NEW_MSG"));
    }

    #[test]
    fn all_effects_render_cleanly_across_sizes_and_themes() {
        let themes = [truecolor_theme(), Theme::fallback()];
        let sizes = [(0, 0), (1, 1), (80, 20), (120, 36), (160, 45)];

        for theme in &themes {
            for &(w, h) in &sizes {
                let backend = TestBackend::new(w, h);
                let mut terminal = Terminal::new(backend).expect("test backend");
                let rect = Rect::new(0, 0, w, h);

                let mut old_buf = make_buf(w, h);
                let mut new_buf = make_buf(w, h);
                if w > 0 && h > 0 {
                    populate_sample(&mut old_buf, rect, "OLD");
                    populate_sample(&mut new_buf, rect, "NEW");
                }
                let from = copy_rect(&old_buf, rect);
                let next = copy_rect(&new_buf, rect);

                terminal
                    .draw(|f| {
                        let buf = f.buffer_mut();
                        for age in [0.0, DAY_SLIDE_SECS / 2.0, DAY_SLIDE_SECS] {
                            draw_day_slide(buf, rect, &from, &next, 1, age, theme);
                            assert_no_split_wide_chars(buf, rect);
                        }
                        for age in [0.0, 1.5, SILENCE_SECS] {
                            draw_silence(buf, rect, &from, &next, 9, age, theme);
                            assert_no_split_wide_chars(buf, rect);
                        }
                        for age in [0.0, 0.9, TIME_JUMP_SECS] {
                            draw_time_jump(
                                buf,
                                rect,
                                &from,
                                &next,
                                (2024, 3),
                                (2025, 1),
                                -1,
                                age,
                                theme,
                            );
                            assert_no_split_wide_chars(buf, rect);
                        }
                        for age in [0.0, 2.0, NEW_YEAR_SECS] {
                            draw_new_year(buf, rect, 2025, false, age, theme);
                            assert_no_split_wide_chars(buf, rect);
                        }
                        if w > 0 && h > 0 {
                            let msg_rect = Rect::new(0, h / 2, w.min(36), 1);
                            for age in [0.0, 0.8, ASH_SECS] {
                                draw_ash_line(
                                    buf,
                                    msg_rect,
                                    rect,
                                    "deleted 中文 😂",
                                    true,
                                    age,
                                    theme,
                                );
                                assert_no_split_wide_chars(buf, rect);
                            }
                            let voice_rect = Rect::new(0, h / 2, w, 1);
                            for prog in [0.0, 0.5, 1.0] {
                                draw_voice_bar(
                                    buf,
                                    voice_rect,
                                    &[0.1, 0.8, 0.3, 0.9],
                                    prog,
                                    65.0,
                                    theme.people[1],
                                    theme,
                                    false,
                                    prog * 3.0,
                                );
                                assert_no_split_wide_chars(buf, rect);
                            }
                        }
                    })
                    .expect("draw succeeds");
            }
        }
    }
}
