//! The slang counter, and moments where people laughed.

use std::sync::LazyLock;

use chrono::TimeDelta;
use regex::{Regex, RegexSet};

use crate::parse::{Kind, Message};

/// What the slang counter looks for, as whole words in any case. The last letter may be
/// stretched, so `bccc` counts as `bc`.
pub const WORDS: [&str; 21] = [
    "bc",
    "mc",
    "bkl",
    "mkc",
    "mkl",
    "tmkc",
    "bklmkjmkct",
    "bsdk",
    "bhenchod",
    "madarchod",
    "ma ke laude",
    "bhen ke laude",
    "laude",
    "land",
    "chutiye",
    "hutiye",
    "gandu",
    "andu",
    "gand",
    "rand",
    "bhadwa",
];

/// One count for each of `WORDS`.
pub type Slang = [usize; WORDS.len()];

static SLANG: LazyLock<Regex> = LazyLock::new(|| {
    let words = WORDS.map(|w| format!("{}+", w.replace(' ', r"\s+")));
    Regex::new(&format!(r"(?i)\b(?:{})\b", words.join("|"))).expect("valid pattern")
});

pub fn count_slang(text: &str, counts: &mut Slang) {
    for found in SLANG.find_iter(text) {
        let found = found.as_str().to_lowercase();
        let found = found.split_whitespace().collect::<Vec<_>>().join(" ");
        let word = WORDS.iter().position(|w| {
            let stretched = found.strip_prefix(w);
            stretched.is_some_and(|rest| rest.chars().all(|c| w.ends_with(c)))
        });
        if let Some(i) = word {
            counts[i] += 1;
        }
    }
}

/// Words that were used, most used first.
pub fn ranked(counts: &Slang) -> Vec<(&'static str, usize)> {
    let mut out: Vec<_> = WORDS.into_iter().zip(*counts).collect();
    out.retain(|&(_, n)| n > 0);
    out.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
    out
}

/// Something people keep saying, and what the receipt charges for it.
pub struct Phrase {
    pub name: &'static str,
    pattern: &'static str,
    pub price: &'static str,
}

pub const PHRASES: [Phrase; 4] = [
    Phrase {
        name: "5 min",
        pattern: r"(?i)\b5\s*min",
        price: "still waiting",
    },
    Phrase {
        name: "good night",
        pattern: r"(?i)\b(?:good\s*night|gn)\b",
        price: "kept talking",
    },
    Phrase {
        name: "sorry",
        pattern: r"(?i)\bsorry\b",
        price: "accepted",
    },
    Phrase {
        name: "ok",
        pattern: r"(?i)\bok(?:ay)?\b",
        price: "noted",
    },
];

/// How many messages have each of `PHRASES`.
pub type PhraseCounts = [usize; PHRASES.len()];

static PHRASE_SET: LazyLock<RegexSet> =
    LazyLock::new(|| RegexSet::new(PHRASES.iter().map(|p| p.pattern)).expect("valid patterns"));

pub fn count_phrases(text: &str, counts: &mut PhraseCounts) {
    for i in PHRASE_SET.matches(text) {
        counts[i] += 1;
    }
}

pub fn laughs(msg: &Message) -> usize {
    match msg.kind {
        Kind::Text => msg
            .text
            .chars()
            .filter(|c| matches!(c, '😂' | '🤣'))
            .count(),
        Kind::Media => 0,
    }
}

const DECENT: usize = 2;
const FUNNY: usize = 7;
/// Laughs belong together with at most one other message between them...
const MAX_STEP: usize = 2;
/// ...and no longer pause than this.
const MAX_PAUSE: TimeDelta = TimeDelta::minutes(5);

/// Laughing messages close together, at least two emojis in all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Moment {
    /// Index of the first laughing message in the chat.
    pub start: usize,
    pub laughs: usize,
}

impl Moment {
    pub fn is_funny(&self) -> bool {
        self.laughs >= FUNNY
    }

    pub fn label(&self) -> &'static str {
        if self.is_funny() {
            "funny"
        } else {
            "decent funny"
        }
    }
}

/// All moments, oldest first.
pub fn moments(messages: &[Message]) -> Vec<Moment> {
    let mut out: Vec<Moment> = Vec::new();
    let mut last: Option<usize> = None;
    for (i, msg) in messages.iter().enumerate() {
        let laughs = laughs(msg);
        if laughs == 0 {
            continue;
        }
        let near = last.is_some_and(|l| i - l <= MAX_STEP && msg.at - messages[l].at <= MAX_PAUSE);
        match out.last_mut() {
            Some(moment) if near => moment.laughs += laughs,
            _ => out.push(Moment { start: i, laughs }),
        }
        last = Some(i);
    }
    out.retain(|m| m.laughs >= DECENT);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn msgs(items: &[(u32, &str)]) -> Vec<Message> {
        let day = NaiveDate::from_ymd_opt(2024, 1, 1).unwrap();
        let msg = |&(minute, text): &(u32, &str)| Message {
            at: day.and_hms_opt(9, minute, 0).unwrap(),
            who: 0,
            text: text.into(),
            kind: Kind::Text,
        };
        items.iter().map(msg).collect()
    }

    fn slang(text: &str) -> Vec<(&'static str, usize)> {
        let mut counts = Slang::default();
        count_slang(text, &mut counts);
        ranked(&counts)
    }

    #[test]
    fn counts_whole_words_in_any_case_and_stretched() {
        assert_eq!(slang("Bc BCCCC, mc!"), [("bc", 2), ("mc", 1)]);
        assert_eq!(slang("random gandhi bcom island"), []);
        assert_eq!(slang("Bhen  ke laudeee"), [("bhen ke laude", 1)]);
        assert_eq!(slang("gandu gand"), [("gandu", 1), ("gand", 1)]);
        for word in WORDS {
            assert_eq!(slang(word), [(word, 1)]);
        }
    }

    #[test]
    fn nearby_laughs_make_one_moment() {
        let m = moments(&msgs(&[
            (0, "joke"),
            (1, "😂😂😂"),
            (2, "stop"),
            (3, "🤣🤣🤣🤣"),
            (4, "a"),
            (5, "b"),
            (6, "😂"),
            (20, "😂😂"),
            (40, "😂😂😂😂😂😂"),
        ]));
        let got: Vec<_> = m.iter().map(|m| (m.start, m.laughs, m.label())).collect();
        assert_eq!(
            got,
            [
                (1, 7, "funny"),
                (7, 2, "decent funny"),
                (8, 6, "decent funny")
            ]
        );
    }
}
