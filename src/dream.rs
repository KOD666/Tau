//! What tau does when it is left alone: the chat's most used words fall down the screen.

use std::collections::HashMap;

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use unicode_width::UnicodeWidthChar;

use crate::model::Chat;
use crate::parse::Kind;
use crate::theme::{Theme, blend};
use crate::ui::draw_box;
use crate::views::center;

/// Seconds without a key before it starts by itself.
pub(crate) const ASLEEP_AFTER: u32 = 180;
/// Seconds of falling words, after which they hang still to spare the battery.
const DEEP_SLEEP: f32 = 600.0;
const WORDS: usize = 80;
const LONGEST: usize = 14;

/// Words too common to say anything about a chat.
const PLAIN: [&str; 40] = [
    "the", "and", "you", "for", "are", "was", "but", "not", "with", "this", "that", "have", "has",
    "had", "from", "they", "she", "him", "her", "his", "its", "our", "your", "will", "can",
    "there", "their", "them", "what", "when", "then", "than", "just", "all", "out", "about",
    "were", "been", "would", "could",
];

#[derive(Debug, Clone)]
pub(crate) struct Dream {
    words: Vec<Vec<char>>,
    /// Seconds since it started.
    pub age: f32,
}

/// Lowercase words of one message that can be written downwards, one letter to a cell.
fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    let text = text.split("<This message was edited>");
    text.flat_map(str::split_whitespace).filter_map(|word| {
        let word = word.trim_matches(|c: char| !c.is_alphanumeric());
        let fits = (3..=LONGEST).contains(&word.chars().count())
            && word
                .chars()
                .all(|c| c.is_alphabetic() && c.width() == Some(1));
        fits.then(|| word.to_lowercase())
    })
}

pub(crate) fn deleted(text: &str) -> bool {
    let text = text.trim().trim_end_matches('.');
    text == "This message was deleted" || text == "You deleted this message"
}

fn top_words(chat: &Chat) -> Vec<Vec<char>> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for msg in chat.messages() {
        if msg.kind == Kind::Text && !deleted(&msg.text) {
            for word in words(&msg.text) {
                *counts.entry(word).or_default() += 1;
            }
        }
    }
    let mut ranked: Vec<_> = counts.into_iter().collect();
    ranked.retain(|(word, _)| !PLAIN.contains(&word.as_str()));
    // The word itself settles ties, so the dream is the same every time.
    ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let words = ranked.into_iter().take(WORDS);
    let words: Vec<Vec<char>> = words.map(|(word, _)| word.chars().collect()).collect();
    if words.is_empty() {
        return vec!["zzz".chars().collect()];
    }
    words
}

/// The same number from 0 to 1 for the same place, every time.
fn chance(a: u32, b: u32) -> f32 {
    let mut h = a.wrapping_mul(374_761_393) ^ b.wrapping_mul(668_265_263);
    h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
    ((h ^ (h >> 16)) % 1000) as f32 / 1000.0
}

impl Dream {
    pub fn new(chat: &Chat) -> Dream {
        Dream {
            words: top_words(chat),
            age: 0.0,
        }
    }

    pub fn moving(&self) -> bool {
        self.age < DEEP_SLEEP
    }

    pub fn draw(&self, buf: &mut Buffer, area: Rect, theme: &Theme) {
        for col in (0..area.width).step_by(2) {
            self.draw_column(buf, area, col, theme);
        }
        if area.width >= 40 && area.height >= 8 {
            let sign = Rect::new(
                area.x + (area.width - 28) / 2,
                area.y + area.height / 2 - 2,
                28,
                4,
            );
            draw_box(buf, sign, Style::default().fg(theme.line));
            let ink = Style::default().fg(theme.ink).add_modifier(Modifier::BOLD);
            let muted = Style::default().fg(theme.muted);
            center(buf, sign, sign.y + 1, "tau is dreaming", ink);
            center(buf, sign, sign.y + 2, "any key wakes it", muted);
        }
    }

    /// One word after another falls down a column, at the column's own speed.
    fn draw_column(&self, buf: &mut Buffer, area: Rect, col: u16, theme: &Theme) {
        let seed = u32::from(col);
        // Long enough for the longest word to leave before the next one comes in.
        let lap = f32::from(area.height) + LONGEST as f32 + 14.0 * chance(seed, 1);
        let fallen = self.age * (4.0 + 7.0 * chance(seed, 2)) + lap * chance(seed, 3);
        let round = (fallen / lap) as u32;
        let head = (fallen % lap) as i32;
        let pick = chance(seed, round.wrapping_add(10)) * self.words.len() as f32;
        let word = &self.words[(pick as usize).min(self.words.len() - 1)];
        for (behind, letter) in word.iter().rev().enumerate() {
            let y = head - behind as i32;
            if !(0..i32::from(area.height)).contains(&y) {
                continue;
            }
            let style = if behind == 0 {
                Style::default().fg(theme.ink).add_modifier(Modifier::BOLD)
            } else {
                let faded = behind as f32 / word.len() as f32;
                Style::default().fg(blend(theme.accent, theme.line, faded))
            };
            if let Some(cell) = buf.cell_mut((area.x + col, area.y + y as u16)) {
                cell.set_char(*letter).set_style(style);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    fn top(text: &str) -> Vec<String> {
        let chat = Chat::new("x".into(), parse(text, None).unwrap());
        let words = top_words(&chat);
        words.iter().map(|w| w.iter().collect()).collect()
    }

    #[test]
    fn dreams_of_the_most_used_words_and_nothing_else() {
        let text = "\
01/01/2024, 09:00 - A: Momos! momos, the kal https://example.com/x\n\
01/01/2024, 09:01 - B: momos kal ok 12345 <This message was edited>\n\
01/01/2024, 09:02 - A: This message was deleted\n\
01/01/2024, 09:03 - A: <Media omitted>\n\
01/01/2024, 09:04 - B: 日本語 नमस्ते\n";
        assert_eq!(top(text), ["momos", "kal"]);
        assert_eq!(top("01/01/2024, 09:00 - A: ok\n"), ["zzz"]);
    }

    #[test]
    fn falls_at_any_size_and_age() {
        let text = "01/01/2024, 09:00 - A: momos khane chale\n";
        let chat = Chat::new("x".into(), parse(text, None).unwrap());
        let mut dream = Dream::new(&chat);
        for (w, h) in [(0, 0), (1, 1), (39, 7), (80, 24), (300, 90)] {
            for age in [0.0, 3.3, 599.0, 1e7] {
                dream.age = age;
                let area = Rect::new(0, 0, w, h);
                let mut buf = Buffer::empty(area);
                dream.draw(&mut buf, area, &Theme::fallback());
                let letters = buf.content().iter().filter(|c| c.symbol() != " ");
                assert!(w < 80 || letters.count() > 20);
            }
        }
        assert!(!dream.moving());
    }
}
