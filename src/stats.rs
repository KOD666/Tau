//! Totals and longest stretches of a chat, and how they read on screen.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate, NaiveDateTime, TimeDelta, Timelike};

use crate::fun::{self, Moment, PhraseCounts, Slang};
use crate::model::Chat;
use crate::parse::{Kind, Message};

/// A longer silence than this ends a sitting.
const SITTING_GAP: TimeDelta = TimeDelta::minutes(30);

/// Messages that follow each other without a long silence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sitting {
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub messages: usize,
}

/// Days in a row that all have messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Streak {
    pub start: NaiveDate,
    pub end: NaiveDate,
}

/// An answer after this long is a new conversation, not a reply.
const REPLY_LIMIT: TimeDelta = TimeDelta::hours(6);
/// Messages before this hour are from the night.
const NIGHT_ENDS: u32 = 5;

/// What one person did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Person {
    pub messages: usize,
    pub chars: usize,
    pub laughs: usize,
    pub slang: usize,
    pub night: usize,
    /// Days on which they wrote first.
    pub starts: usize,
    replies: usize,
    reply_secs: i64,
}

impl Person {
    /// Average seconds before answering someone else.
    pub fn average_reply(&self) -> Option<i64> {
        self.reply_secs.checked_div(self.replies as i64)
    }
}

/// One message, measured.
struct Said<'a> {
    msg: &'a Message,
    chars: usize,
    laughs: usize,
    slang: Slang,
    phrases: PhraseCounts,
    starts_day: bool,
    reply: Option<TimeDelta>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Totals {
    pub messages: usize,
    /// Characters typed; attachments add none.
    pub chars: usize,
    pub slang: Slang,
    pub phrases: PhraseCounts,
    /// 😂 and 🤣.
    pub laughs: usize,
    pub funny: usize,
    pub decent: usize,
    pub hours: [usize; 24],
    /// Only those who wrote, by their place in `Chat::people`. A slot for everyone in every
    /// year would let a small crafted export fill the memory.
    pub people: BTreeMap<u16, Person>,
    pub sitting: Option<Sitting>,
    pub streak: Option<Streak>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stats {
    pub all: Totals,
    /// A sitting belongs to the year it starts in; a streak is cut at new year.
    pub years: BTreeMap<i32, Totals>,
    /// Where people laughed, oldest first.
    pub moments: Vec<Moment>,
}

impl Sitting {
    fn rank(&self) -> (TimeDelta, usize) {
        (self.end - self.start, self.messages)
    }

    pub fn length(&self) -> String {
        let minutes = (self.end - self.start).num_minutes();
        match (minutes / 60, minutes % 60) {
            (0, 0) => "under 1m".into(),
            (0, m) => format!("{m}m"),
            (h, 0) => format!("{h}h"),
            (h, m) => format!("{h}h {m}m"),
        }
    }

    /// `10 Mar, 21:04 to 03:16`, or only the dates when it ran for a day or more.
    pub fn when(&self, with_year: bool) -> String {
        if self.end - self.start >= TimeDelta::days(1) {
            return date_range(self.start.date(), self.end.date(), with_year);
        }
        let day = self
            .start
            .format(if with_year { "%-d %b %Y" } else { "%-d %b" });
        format!(
            "{day}, {} to {}",
            self.start.format("%H:%M"),
            self.end.format("%H:%M")
        )
    }
}

impl Streak {
    pub fn days(&self) -> i64 {
        (self.end - self.start).num_days() + 1
    }

    pub fn length(&self) -> String {
        match self.days() {
            1 => "1 day".into(),
            n => format!("{n} days"),
        }
    }

    pub fn when(&self, with_year: bool) -> String {
        date_range(self.start, self.end, with_year)
    }
}

fn date_range(start: NaiveDate, end: NaiveDate, with_year: bool) -> String {
    let long = "%-d %b %Y";
    let last = end.format(if with_year { long } else { "%-d %b" });
    if start == end {
        return last.to_string();
    }
    let split = with_year && start.year() != end.year();
    let first = start.format(if split { long } else { "%-d %b" });
    format!("{first} to {last}")
}

impl Totals {
    fn add(&mut self, said: &Said) {
        let slang: usize = said.slang.iter().sum();
        self.messages += 1;
        self.chars += said.chars;
        self.laughs += said.laughs;
        for (total, n) in self.slang.iter_mut().zip(said.slang) {
            *total += n;
        }
        for (total, n) in self.phrases.iter_mut().zip(said.phrases) {
            *total += n;
        }
        let hour = said.msg.at.hour();
        self.hours[hour as usize % 24] += 1;

        let person = self.people.entry(said.msg.who).or_default();
        person.messages += 1;
        person.chars += said.chars;
        person.laughs += said.laughs;
        person.slang += slang;
        person.night += usize::from(hour < NIGHT_ENDS);
        person.starts += usize::from(said.starts_day);
        if let Some(wait) = said.reply {
            person.replies += 1;
            person.reply_secs += wait.num_seconds();
        }
    }

    /// Messages between midnight and five.
    pub fn night(&self) -> usize {
        self.people.values().map(|p| p.night).sum()
    }

    fn add_moment(&mut self, moment: &Moment) {
        if moment.is_funny() {
            self.funny += 1;
        } else {
            self.decent += 1;
        }
    }

    pub fn slang_total(&self) -> usize {
        self.slang.iter().sum()
    }

    // Only a strictly better one replaces the record, so ties keep the earlier.
    fn offer_sitting(&mut self, new: Sitting) {
        if self.sitting.is_none_or(|old| new.rank() > old.rank()) {
            self.sitting = Some(new);
        }
    }

    fn offer_streak(&mut self, new: Streak) {
        if self.streak.is_none_or(|old| new.days() > old.days()) {
            self.streak = Some(new);
        }
    }
}

impl Stats {
    /// `messages` must be sorted by time.
    pub fn new(messages: &[Message]) -> Stats {
        let mut stats = Stats::default();
        for (i, msg) in messages.iter().enumerate() {
            let mut said = Said {
                msg,
                chars: 0,
                laughs: fun::laughs(msg),
                slang: Slang::default(),
                phrases: PhraseCounts::default(),
                starts_day: true,
                reply: None,
            };
            if msg.kind == Kind::Text {
                said.chars = msg.text.chars().count();
                fun::count_slang(&msg.text, &mut said.slang);
                fun::count_phrases(&msg.text, &mut said.phrases);
            }
            if let Some(prev) = i.checked_sub(1).map(|i| &messages[i]) {
                let wait = msg.at - prev.at;
                said.starts_day = prev.at.date() != msg.at.date();
                said.reply = (prev.who != msg.who && wait <= REPLY_LIMIT).then_some(wait);
            }
            stats.all.add(&said);
            stats.years.entry(msg.at.year()).or_default().add(&said);
        }

        stats.moments = fun::moments(messages);
        for moment in &stats.moments {
            let year = messages[moment.start].at.year();
            stats.all.add_moment(moment);
            stats.years.entry(year).or_default().add_moment(moment);
        }

        for run in messages.chunk_by(|a, b| b.at - a.at <= SITTING_GAP) {
            if let [first, .., last] = run {
                let sitting = Sitting {
                    start: first.at,
                    end: last.at,
                    messages: run.len(),
                };
                stats.all.offer_sitting(sitting);
                let year = stats.years.entry(first.at.year()).or_default();
                year.offer_sitting(sitting);
            }
        }

        for run in messages.chunk_by(|a, b| (b.at.date() - a.at.date()).num_days() <= 1) {
            if let Some(streak) = streak_of(run) {
                stats.all.offer_streak(streak);
            }
            for part in run.chunk_by(|a, b| a.at.year() == b.at.year()) {
                if let Some(streak) = streak_of(part) {
                    let year = stats.years.entry(streak.start.year()).or_default();
                    year.offer_streak(streak);
                }
            }
        }
        stats
    }
}

fn streak_of(run: &[Message]) -> Option<Streak> {
    Some(Streak {
        start: run.first()?.at.date(),
        end: run.last()?.at.date(),
    })
}

/// `999`, `1.2K`, `510K`, `3.4M`: one decimal below 100 of a unit, none above.
pub fn short_number(n: usize) -> String {
    let n = n as u128;
    if n < 1_000 {
        return n.to_string();
    }
    let units = [(1_000u128, "K"), (1_000_000, "M"), (1_000_000_000, "B")];
    for (i, (unit, suffix)) in units.into_iter().enumerate() {
        let whole = (n + unit / 2) / unit;
        // Rounding can reach the next unit: 999,950 is 1M, not 1000K.
        if whole >= 1_000 && i + 1 < units.len() {
            continue;
        }
        let tenths = (n * 10 + unit / 2) / unit;
        return if tenths < 1_000 && !tenths.is_multiple_of(10) {
            format!("{}.{}{suffix}", tenths / 10, tenths % 10)
        } else if tenths < 1_000 {
            format!("{}{suffix}", tenths / 10)
        } else {
            format!("{whole}{suffix}")
        };
    }
    n.to_string()
}

/// The table printed by `--stats`.
pub fn report(chat: &Chat) -> String {
    let stats = chat.stats();
    let mut rows = vec![[
        String::new(),
        "Messages".into(),
        "Longest chat".into(),
        "Longest streak".into(),
    ]];
    let years = stats.years.iter().rev();
    let years = years.map(|(year, totals)| (year.to_string(), totals));
    for (label, totals) in std::iter::once(("All years".to_string(), &stats.all)).chain(years) {
        rows.push([
            label,
            short_number(totals.messages),
            totals.sitting.map_or("none".into(), |s| {
                format!("{:<8}  {}", s.length(), s.when(true))
            }),
            totals.streak.map_or("none".into(), |s| {
                format!("{:<8}  {}", s.length(), s.when(true))
            }),
        ]);
    }

    let width = |col: usize| rows.iter().map(|r| r[col].len()).max().unwrap_or(0);
    let (label_w, count_w, sitting_w) = (width(0), width(1), width(2));
    let name: String = chat.name.chars().filter(|c| !c.is_control()).collect();
    let mut out = format!("{name}\n");
    for [label, count, sitting, streak] in &rows {
        out.push_str(&format!(
            "{label:<label_w$}  {count:>count_w$}   {sitting:<sitting_w$}   {streak}\n"
        ));
    }

    let all = &stats.all;
    let words = fun::ranked(&all.slang).into_iter();
    let words: Vec<String> = words
        .map(|(word, n)| format!("{word} {}", short_number(n)))
        .collect();
    out.push_str(&format!(
        "\nLaughs     {:>5}   {} funny, {} decent funny\nSlang       {:>5}   {}\n",
        short_number(all.laughs),
        short_number(all.funny),
        short_number(all.decent),
        short_number(all.slang_total()),
        words.join(", "),
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::{DateOrder, Parsed};

    fn at(date: (i32, u32, u32), time: (u32, u32)) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(date.0, date.1, date.2)
            .and_then(|d| d.and_hms_opt(time.0, time.1, 0))
            .expect("valid time")
    }

    fn msg(date: (i32, u32, u32), time: (u32, u32)) -> Message {
        Message {
            at: at(date, time),
            who: 0,
            text: "hé 🎉".into(),
            kind: Kind::Text,
        }
    }

    #[test]
    fn short_numbers_round_and_change_unit() {
        for (n, want) in [
            (0, "0"),
            (999, "999"),
            (1_000, "1K"),
            (1_234, "1.2K"),
            (48_150, "48.2K"),
            (99_960, "100K"),
            (510_400, "510K"),
            (999_499, "999K"),
            (999_950, "1M"),
            (3_400_000, "3.4M"),
            (2_000_000_000, "2B"),
        ] {
            assert_eq!(short_number(n), want, "{n}");
        }
    }

    #[test]
    fn totals_count_characters_but_not_attachments() {
        let mut photo = msg((2024, 1, 1), (9, 0));
        photo.kind = Kind::Media;
        let stats = Stats::new(&[msg((2023, 1, 1), (9, 0)), photo]);
        assert_eq!((stats.all.messages, stats.all.chars), (2, 4));
        assert_eq!(
            (stats.years[&2024].messages, stats.years[&2024].chars),
            (1, 0)
        );
    }

    #[test]
    fn a_year_only_holds_the_people_who_wrote_in_it() {
        let mut late = msg((2024, 1, 1), (9, 0));
        late.who = u16::MAX;
        let stats = Stats::new(&[msg((2023, 1, 1), (9, 0)), late]);
        assert_eq!(stats.years[&2024].people.len(), 1);
        assert_eq!(stats.all.people.len(), 2);
    }

    #[test]
    fn a_sitting_survives_30_minutes_and_ends_after_31() {
        let day = (2024, 3, 10);
        let stats = Stats::new(&[
            msg(day, (9, 0)),
            msg(day, (9, 30)),
            msg(day, (10, 1)),
            msg(day, (10, 5)),
        ]);
        let best = stats.all.sitting.unwrap();
        assert_eq!((best.start, best.end), (at(day, (9, 0)), at(day, (9, 30))));
        assert_eq!(best.length(), "30m");
        assert_eq!(best.when(true), "10 Mar 2024, 09:00 to 09:30");
        assert_eq!(best.when(false), "10 Mar, 09:00 to 09:30");
    }

    #[test]
    fn sitting_ties_prefer_more_messages_then_the_earlier() {
        let stats = Stats::new(&[
            msg((2024, 1, 1), (9, 0)),
            msg((2024, 1, 1), (9, 10)),
            msg((2024, 1, 2), (9, 0)),
            msg((2024, 1, 2), (9, 5)),
            msg((2024, 1, 2), (9, 10)),
            msg((2024, 1, 3), (9, 0)),
            msg((2024, 1, 3), (9, 5)),
            msg((2024, 1, 3), (9, 10)),
        ]);
        assert_eq!(stats.all.sitting.unwrap().start, at((2024, 1, 2), (9, 0)));
    }

    #[test]
    fn new_year_keeps_sittings_whole_and_cuts_streaks() {
        let stats = Stats::new(&[
            msg((2023, 12, 30), (12, 0)),
            msg((2023, 12, 31), (23, 50)),
            msg((2024, 1, 1), (0, 10)),
            msg((2024, 1, 2), (12, 0)),
            msg((2024, 1, 3), (12, 0)),
            msg((2024, 1, 5), (12, 0)),
        ]);
        assert_eq!(stats.years[&2023].sitting, stats.all.sitting);
        assert_eq!(stats.years[&2024].sitting, None);
        let all = stats.all.streak.unwrap();
        assert_eq!(all.length(), "5 days");
        assert_eq!(all.when(true), "30 Dec 2023 to 3 Jan 2024");
        assert_eq!(stats.years[&2023].streak.unwrap().days(), 2);
        assert_eq!(
            stats.years[&2024].streak.unwrap().when(true),
            "1 Jan to 3 Jan 2024"
        );
    }

    #[test]
    fn report_lists_newest_year_first_and_handles_an_empty_chat() {
        let chat = |messages| {
            let parsed = Parsed {
                people: vec!["A".into()],
                messages,
                order: DateOrder::Dmy,
                order_guessed: false,
            };
            Chat::new("Jeet".into(), parsed)
        };
        let text = report(&chat(vec![
            msg((2023, 5, 1), (9, 0)),
            msg((2024, 5, 1), (9, 0)),
            msg((2024, 5, 1), (9, 20)),
        ]));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "Jeet");
        assert!(lines[2].starts_with("All years"));
        assert!(lines[3].starts_with("2024") && lines[3].contains("20m"));
        assert!(lines[4].starts_with("2023") && lines[4].contains("none"));
        assert!(!text.contains("haracter"));
        assert!(report(&chat(vec![])).contains("none"));
    }
}
