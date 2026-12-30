use std::collections::BTreeMap;
use std::ops::{Bound, Range};

use chrono::{Datelike, NaiveDate};

use crate::media::{self, MediaItem, MediaSource};
use crate::parse::{Kind, Message, Parsed};
use crate::stats::Stats;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chat {
    pub name: String,
    pub people: Vec<String>,
    /// The sender: whoever's messages sit on the right. Everyone else is a receiver.
    pub me: Option<u16>,
    pub media: MediaSource,
    media_items: Vec<MediaItem>,
    messages: Vec<Message>,
    day_ranges: BTreeMap<NaiveDate, Range<usize>>,
    stats: Stats,
}

impl Chat {
    pub fn new(name: String, p: Parsed) -> Chat {
        Self::with_media(name, p, MediaSource::None)
    }

    pub fn with_media(name: String, mut p: Parsed, media: MediaSource) -> Chat {
        p.messages.sort_by_key(|m| m.at);

        let mut day_ranges = BTreeMap::new();
        let mut i = 0;
        while i < p.messages.len() {
            let day = p.messages[i].at.date();
            let start = i;
            while i < p.messages.len() && p.messages[i].at.date() == day {
                i += 1;
            }
            day_ranges.insert(day, start..i);
        }

        let media_items = media::collect_items(&p.messages, &media);
        Chat {
            name,
            people: p.people,
            me: None,
            media,
            media_items,
            stats: Stats::new(&p.messages),
            messages: p.messages,
            day_ranges,
        }
    }

    pub fn media_items(&self) -> &[MediaItem] {
        &self.media_items
    }

    pub fn stats(&self) -> &Stats {
        &self.stats
    }

    pub fn messages(&self) -> &[Message] {
        &self.messages
    }

    /// Where the messages of `date` start in `messages()`.
    pub fn day_start(&self, date: NaiveDate) -> usize {
        self.day_ranges.get(&date).map_or(0, |r| r.start)
    }

    pub fn next_day(&self, date: NaiveDate) -> Option<NaiveDate> {
        let after = (Bound::Excluded(date), Bound::Unbounded);
        self.day_ranges.range(after).next().map(|(&d, _)| d)
    }

    pub fn prev_day(&self, date: NaiveDate) -> Option<NaiveDate> {
        self.day_ranges.range(..date).next_back().map(|(&d, _)| d)
    }

    /// Every day with messages, and how many.
    pub fn day_counts(&self) -> impl Iterator<Item = (NaiveDate, usize)> + '_ {
        self.day_ranges.iter().map(|(&date, r)| (date, r.len()))
    }

    pub fn years(&self) -> Vec<(i32, usize)> {
        let mut out: Vec<(i32, usize)> = Vec::new();
        for (date, range) in &self.day_ranges {
            let y = date.year();
            match out.last_mut() {
                Some((last_y, count)) if *last_y == y => *count += range.len(),
                _ => out.push((y, range.len())),
            }
        }
        out
    }

    fn year_range_bounds(year: i32) -> Option<(NaiveDate, NaiveDate)> {
        let start = NaiveDate::from_ymd_opt(year, 1, 1)?;
        let end = NaiveDate::from_ymd_opt(year, 12, 31)?;
        Some((start, end))
    }

    pub fn months(&self, year: i32) -> [usize; 12] {
        let mut counts = [0usize; 12];
        let Some((start, end)) = Self::year_range_bounds(year) else {
            return counts;
        };
        for (date, range) in self.day_ranges.range(start..=end) {
            counts[date.month0() as usize] += range.len();
        }
        counts
    }

    pub fn days(&self, year: i32, month: u32) -> Vec<(NaiveDate, usize)> {
        let mut out = Vec::new();
        for day in 1..=31 {
            let Some(date) = NaiveDate::from_ymd_opt(year, month, day) else {
                break;
            };
            let count = self.day_ranges.get(&date).map_or(0, |r| r.len());
            out.push((date, count));
        }
        out
    }

    pub fn day(&self, date: NaiveDate) -> &[Message] {
        self.day_ranges
            .get(&date)
            .map_or(&[], |r| &self.messages[r.clone()])
    }

    pub fn shares(&self, date: NaiveDate) -> Vec<(u16, usize)> {
        let mut counts: BTreeMap<u16, usize> = BTreeMap::new();
        for m in self.day(date) {
            *counts.entry(m.who).or_insert(0) += 1;
        }
        let mut out: Vec<(u16, usize)> = counts.into_iter().collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        out
    }

    pub fn loudest_day(&self, year: i32) -> Option<NaiveDate> {
        let (start, end) = Self::year_range_bounds(year)?;
        let mut best: Option<(NaiveDate, usize)> = None;
        for (&date, range) in self.day_ranges.range(start..=end) {
            let count = range.len();
            if best.is_none_or(|(_, best_count)| count > best_count) {
                best = Some((date, count));
            }
        }
        best.map(|(date, _)| date)
    }

    pub fn on_this_day(&self, date: NaiveDate) -> Vec<&Message> {
        let Some(first_year) = self.day_ranges.keys().next().map(|d| d.year()) else {
            return Vec::new();
        };
        let Some(last_year) = self.day_ranges.keys().next_back().map(|d| d.year()) else {
            return Vec::new();
        };
        let end_year = date.year().min(last_year.saturating_add(1));
        let mut out = Vec::new();
        for year in (first_year..end_year).rev() {
            let Some(past_date) = NaiveDate::from_ymd_opt(year, date.month(), date.day()) else {
                continue;
            };
            if let Some(first_text) = self.day(past_date).iter().find(|m| m.kind == Kind::Text) {
                out.push(first_text);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use chrono::{NaiveDate, NaiveDateTime};

    use super::*;
    use crate::parse::{DateOrder, Kind};

    fn dt(y: i32, m: u32, d: u32, h: u32, min: u32, s: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, d)
            .expect("valid date")
            .and_hms_opt(h, min, s)
            .expect("valid time")
    }

    fn d(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).expect("valid date")
    }

    fn msg(at: NaiveDateTime, who: u16, text: &str, kind: Kind) -> Message {
        Message {
            at,
            who,
            text: text.into(),
            kind,
        }
    }

    fn parsed(people: Vec<&str>, messages: Vec<Message>) -> Parsed {
        Parsed {
            people: people.into_iter().map(String::from).collect(),
            messages,
            order: DateOrder::Dmy,
            order_guessed: false,
        }
    }

    #[test]
    fn sorts_out_of_order_and_preserves_equal_timestamp_file_order() {
        let msgs = vec![
            msg(
                dt(2024, 3, 10, 12, 0, 0),
                1,
                "second-ts-first-in-file",
                Kind::Text,
            ),
            msg(dt(2024, 3, 10, 9, 0, 0), 0, "first-ts", Kind::Text),
            msg(
                dt(2024, 3, 10, 12, 0, 0),
                0,
                "second-ts-second-in-file",
                Kind::Text,
            ),
            msg(dt(2023, 12, 31, 23, 59, 0), 1, "earlier-year", Kind::Text),
        ];
        let chat = Chat::new("Test".into(), parsed(vec!["A", "B"], msgs));

        let day = chat.day(d(2024, 3, 10));
        assert_eq!(day.len(), 3);
        assert_eq!(day[0].text.as_ref(), "first-ts");
        assert_eq!(day[1].text.as_ref(), "second-ts-first-in-file");
        assert_eq!(day[2].text.as_ref(), "second-ts-second-in-file");
    }

    #[test]
    fn years_returns_only_populated_years_sorted() {
        let msgs = vec![
            msg(dt(2025, 1, 1, 10, 0, 0), 0, "a", Kind::Text),
            msg(dt(2022, 6, 15, 10, 0, 0), 0, "b", Kind::Text),
            msg(dt(2022, 7, 1, 10, 0, 0), 1, "c", Kind::Media),
        ];
        let chat = Chat::new("Test".into(), parsed(vec!["A", "B"], msgs));
        assert_eq!(chat.years(), vec![(2022, 2), (2025, 1)]);

        let empty = Chat::new("Empty".into(), parsed(vec![], vec![]));
        assert_eq!(empty.years(), Vec::<(i32, usize)>::new());
    }

    #[test]
    fn months_counts_each_month_of_year() {
        let msgs = vec![
            msg(dt(2024, 1, 5, 8, 0, 0), 0, "jan1", Kind::Text),
            msg(dt(2024, 1, 20, 8, 0, 0), 1, "jan2", Kind::Text),
            msg(dt(2024, 12, 31, 23, 59, 0), 0, "dec", Kind::Text),
            msg(dt(2023, 1, 5, 8, 0, 0), 0, "other-year", Kind::Text),
        ];
        let chat = Chat::new("Test".into(), parsed(vec!["A", "B"], msgs));
        assert_eq!(chat.months(2024), [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
        assert_eq!(chat.months(2022), [0; 12]);
    }

    #[test]
    fn days_includes_zeros_and_handles_leap_years() {
        let msgs = vec![
            msg(dt(2024, 2, 29, 10, 0, 0), 0, "leap", Kind::Text),
            msg(dt(2023, 2, 14, 10, 0, 0), 0, "vday", Kind::Text),
        ];
        let chat = Chat::new("Test".into(), parsed(vec!["A"], msgs));

        let feb_2024 = chat.days(2024, 2);
        assert_eq!(feb_2024.len(), 29);
        assert_eq!(feb_2024[0], (d(2024, 2, 1), 0));
        assert_eq!(feb_2024[28], (d(2024, 2, 29), 1));

        let feb_2023 = chat.days(2023, 2);
        assert_eq!(feb_2023.len(), 28);
        assert_eq!(feb_2023[13], (d(2023, 2, 14), 1));

        assert_eq!(chat.days(1900, 2).len(), 28);
        assert_eq!(chat.days(2000, 2).len(), 29);
        assert_eq!(chat.days(2024, 4).len(), 30);
    }

    #[test]
    fn empty_day_returns_empty_slice() {
        let msgs = vec![msg(dt(2024, 5, 1, 9, 0, 0), 0, "hi", Kind::Text)];
        let chat = Chat::new("Test".into(), parsed(vec!["A"], msgs));
        assert_eq!(chat.day(d(2024, 5, 1)).len(), 1);
        assert!(chat.day(d(2024, 5, 2)).is_empty());
    }

    #[test]
    fn shares_sorts_by_count_desc_then_who_asc() {
        let msgs = vec![
            msg(dt(2024, 5, 1, 9, 0, 0), 2, "1", Kind::Text),
            msg(dt(2024, 5, 1, 9, 1, 0), 1, "2", Kind::Text),
            msg(dt(2024, 5, 1, 9, 2, 0), 1, "3", Kind::Text),
            msg(dt(2024, 5, 1, 9, 3, 0), 0, "4", Kind::Text),
            msg(dt(2024, 5, 1, 9, 4, 0), 2, "5", Kind::Text),
            msg(dt(2024, 5, 1, 9, 5, 0), 2, "6", Kind::Text),
            msg(dt(2024, 5, 1, 9, 6, 0), 0, "7", Kind::Text),
        ];
        let chat = Chat::new("Test".into(), parsed(vec!["A", "B", "C"], msgs));
        assert_eq!(chat.shares(d(2024, 5, 1)), vec![(2, 3), (0, 2), (1, 2)]);
        assert_eq!(chat.shares(d(2024, 5, 2)), Vec::<(u16, usize)>::new());
    }

    #[test]
    fn loudest_day_picks_highest_count_and_earliest_on_tie() {
        let msgs = vec![
            msg(dt(2024, 1, 10, 8, 0, 0), 0, "a", Kind::Text),
            msg(dt(2024, 1, 10, 9, 0, 0), 0, "b", Kind::Text),
            msg(dt(2024, 3, 5, 8, 0, 0), 0, "c", Kind::Text),
            msg(dt(2024, 3, 5, 9, 0, 0), 0, "d", Kind::Text),
            msg(dt(2024, 2, 1, 8, 0, 0), 0, "e", Kind::Text),
        ];
        let chat = Chat::new("Test".into(), parsed(vec!["A"], msgs));
        assert_eq!(chat.loudest_day(2024), Some(d(2024, 1, 10)));
        assert_eq!(chat.loudest_day(2025), None);
    }

    #[test]
    fn on_this_day_returns_first_text_per_earlier_year_newest_first_and_skips_media_only_and_leap_mismatch()
     {
        let msgs = vec![
            msg(dt(2020, 2, 29, 8, 0, 0), 0, "<Media omitted>", Kind::Media),
            msg(dt(2020, 2, 29, 9, 0, 0), 1, "leap-2020-text", Kind::Text),
            msg(dt(2021, 5, 1, 10, 0, 0), 0, "photo", Kind::Media),
            msg(dt(2019, 5, 1, 8, 0, 0), 0, "may-2019-first", Kind::Text),
            msg(dt(2019, 5, 1, 9, 0, 0), 1, "may-2019-second", Kind::Text),
            msg(dt(2023, 5, 1, 11, 0, 0), 1, "may-2023-first", Kind::Text),
            msg(dt(2024, 5, 1, 12, 0, 0), 0, "may-2024", Kind::Text),
            msg(dt(2023, 2, 28, 10, 0, 0), 0, "feb-28-2023", Kind::Text),
            msg(dt(2023, 3, 1, 10, 0, 0), 0, "mar-1-2023", Kind::Text),
            msg(dt(2024, 2, 29, 10, 0, 0), 0, "leap-2024-text", Kind::Text),
        ];
        let chat = Chat::new("Test".into(), parsed(vec!["A", "B"], msgs));

        let may_hits = chat.on_this_day(d(2024, 5, 1));
        let may_texts: Vec<&str> = may_hits.iter().map(|m| m.text.as_ref()).collect();
        assert_eq!(may_texts, vec!["may-2023-first", "may-2019-first"]);

        let leap_hits_2024 = chat.on_this_day(d(2024, 2, 29));
        let leap_texts_2024: Vec<&str> = leap_hits_2024.iter().map(|m| m.text.as_ref()).collect();
        assert_eq!(leap_texts_2024, vec!["leap-2020-text"]);

        let leap_hits_2028 = chat.on_this_day(d(2028, 2, 29));
        let leap_texts_2028: Vec<&str> = leap_hits_2028.iter().map(|m| m.text.as_ref()).collect();
        assert_eq!(leap_texts_2028, vec!["leap-2024-text", "leap-2020-text"]);
    }
}
