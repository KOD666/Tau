//! The command list at the side: type to filter, enter to run.

use chrono::NaiveDate;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::theme::Theme;
use crate::ui::{draw_box, fill_bg, render_line, scroll_window, selection_style, truncate_start};

pub(crate) const PANEL_W: u16 = 44;

/// Name as typed, then what it does. `YEAR` and `DATE` stand for what you add.
pub(crate) const COMMANDS: [(&str, &str); 30] = [
    ("media", "photos, videos, stickers"),
    ("heat", "every day of every year"),
    ("versus", "you against them"),
    ("wrapped", "the year as cards"),
    ("wrapped YEAR", "another year's cards"),
    ("receipt", "the friendship store"),
    ("receipt YEAR", "one year's receipt"),
    ("dna", "two strands, week by week"),
    ("tape", "the year's song on tape"),
    ("dream", "your words, falling"),
    ("bg clear", "see-through"),
    ("bg stars", "see-through, stars"),
    ("bg doodles", "see-through, symbols"),
    ("bg sky", "follows the clock"),
    ("go DATE", "2024, 2024-03, 2024-03-10"),
    ("funny", "list of funny moments"),
    ("next", "next funny moment"),
    ("prev", "previous funny moment"),
    ("laughs", "how often you laughed"),
    ("slang", "most used slang"),
    ("longest chat", "without a real pause"),
    ("longest streak", "days in a row"),
    ("busiest", "loudest day this year"),
    ("details", "all the numbers"),
    ("pet", "show or hide the pet"),
    ("open", "another chat"),
    ("sides", "receiver and sender"),
    ("song", "play or pause"),
    ("close", "back to the chat"),
    ("quit", "leave tau"),
];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Palette {
    pub input: String,
    pub selected: usize,
    pub error: Option<String>,
}

/// The fixed part of a command, without what you add.
fn fixed(name: &str) -> &str {
    name.trim_end_matches(|c: char| c.is_ascii_uppercase())
        .trim_end()
}

impl Palette {
    /// Commands that fit what is typed, best first.
    pub fn matches(&self) -> Vec<(&'static str, &'static str)> {
        let typed = self.input.trim().to_lowercase();
        let rank = |&(name, about): &(&'static str, &'static str)| {
            let fixed = fixed(name);
            let takes_more = fixed.len() < name.len();
            let has_more = typed
                .strip_prefix(fixed)
                .is_some_and(|rest| rest.starts_with(' '));
            if takes_more && has_more {
                Some(0)
            } else if name.starts_with(&typed) {
                Some(1)
            } else if typed
                .split(' ')
                .all(|w| name.contains(w) || about.contains(w))
            {
                Some(2)
            } else {
                None
            }
        };
        let mut found: Vec<_> = COMMANDS
            .iter()
            .filter_map(|c| Some((rank(c)?, *c)))
            .collect();
        found.sort_by_key(|&(rank, _)| rank);
        found.into_iter().map(|(_, command)| command).collect()
    }

    /// Fills in the chosen command.
    pub fn complete(&mut self) {
        if let Some((name, _)) = self.matches().get(self.selected) {
            self.input = fixed(name).to_string();
            if fixed(name).len() < name.len() {
                self.input.push(' ');
            }
            self.selected = 0;
        }
    }

    /// What enter runs, or `None` after filling in a command that still needs something.
    pub fn submit(&mut self) -> Option<String> {
        let Some(&(name, _)) = self.matches().get(self.selected) else {
            self.error = Some("no such command".into());
            return None;
        };
        let fixed = fixed(name);
        if fixed.len() == name.len() {
            return Some(name.to_string());
        }
        let typed = self.input.trim().to_lowercase();
        match typed.strip_prefix(fixed).map(str::trim) {
            Some(rest) if !rest.is_empty() => Some(format!("{fixed} {rest}")),
            _ => {
                self.complete();
                None
            }
        }
    }
}

/// First and last day of `2024`, `2024-03` or `2024-03-10`.
pub(crate) fn parse_days(text: &str) -> Option<(NaiveDate, NaiveDate)> {
    let parts: Vec<u32> = text
        .split(['-', '/', '.', ' '])
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let year = i32::try_from(*parts.first()?).ok()?;
    let day = |m, d| NaiveDate::from_ymd_opt(year, m, d);
    match parts[..] {
        [_] => Some((day(1, 1)?, day(12, 31)?)),
        [_, m] => Some((day(m, 1)?, (28..=31).rev().find_map(|d| day(m, d))?)),
        [_, m, d] => Some((day(m, d)?, day(m, d)?)),
        _ => None,
    }
}

pub(crate) fn draw(buf: &mut Buffer, rect: Rect, palette: &Palette, theme: &Theme) {
    let accent = Style::default().fg(theme.accent);
    let muted = Style::default().fg(theme.muted);
    let ink = Style::default().fg(theme.ink);
    draw_box(buf, rect, accent);
    let inner = Rect::new(rect.x + 1, rect.y + 1, rect.width - 2, rect.height - 2);
    let room = usize::from(inner.width) - 4;
    let line = Line::from(vec![
        Span::styled(" : ", accent.add_modifier(Modifier::BOLD)),
        Span::styled(truncate_start(&palette.input, room), ink),
        Span::styled("█", accent),
    ]);
    render_line(buf, inner, line);
    if let Some(error) = &palette.error {
        let row = Rect::new(inner.x + 1, inner.y + 1, inner.width - 1, 1);
        render_line(buf, row, Line::from(Span::styled(error.as_str(), accent)));
    }

    let list = Rect::new(inner.x, inner.y + 2, inner.width, inner.height - 2);
    let matches = palette.matches();
    let start = scroll_window(palette.selected, matches.len(), usize::from(list.height));
    for (row, (i, (name, about))) in list.rows().zip(matches.iter().enumerate().skip(start)) {
        let (bg, style) = selection_style(i == palette.selected, true, theme);
        if let Some(bg) = bg {
            fill_bg(buf, row, bg);
        }
        let quiet = if bg.is_some() { style } else { muted };
        let pad = 15usize.saturating_sub(name.width());
        let line = Line::from(vec![
            Span::styled(format!(" {name}{}", " ".repeat(pad)), style),
            Span::styled(*about, quiet),
        ]);
        render_line(buf, row, line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(input: &str) -> Palette {
        Palette {
            input: input.into(),
            ..Palette::default()
        }
    }

    #[test]
    fn filters_by_name_then_by_meaning() {
        assert_eq!(typed("").matches().len(), COMMANDS.len());
        assert_eq!(typed("he").matches()[0].0, "heat");
        assert_eq!(typed("stars").matches()[0].0, "bg stars");
        assert_eq!(typed("clock").matches()[0].0, "bg sky");
        assert!(typed("zzz").matches().is_empty());
    }

    #[test]
    fn submits_with_what_was_added_and_asks_when_it_is_missing() {
        assert_eq!(typed("Heat").submit().as_deref(), Some("heat"));
        assert_eq!(typed("wrapped").submit().as_deref(), Some("wrapped"));
        assert_eq!(
            typed("wrapped 2023").submit().as_deref(),
            Some("wrapped 2023")
        );
        assert_eq!(typed("go 2024-03").submit().as_deref(), Some("go 2024-03"));
        let mut go = typed("go");
        assert_eq!(go.submit(), None);
        assert_eq!(go.input, "go ");
        let mut nope = typed("zzz");
        assert_eq!(nope.submit(), None);
        assert!(nope.error.is_some());
    }

    #[test]
    fn reads_years_months_and_days() {
        let d = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).unwrap();
        assert_eq!(parse_days("2024"), Some((d(2024, 1, 1), d(2024, 12, 31))));
        assert_eq!(parse_days("2024-02"), Some((d(2024, 2, 1), d(2024, 2, 29))));
        assert_eq!(
            parse_days("2024/3/10"),
            Some((d(2024, 3, 10), d(2024, 3, 10)))
        );
        assert_eq!(parse_days("2024-13"), None);
        assert_eq!(parse_days("soon"), None);
    }
}
