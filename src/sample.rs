use chrono::{Days, NaiveDate, NaiveTime};

use crate::model::Chat;
use crate::parse::{DateOrder, Kind, Message, Parsed};

struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn range(&mut self, upper: usize) -> usize {
        if upper == 0 {
            return 0;
        }
        (self.next_u64() % (upper as u64)) as usize
    }
}

type ScriptLine = (u16, &'static str);
type AnchoredScript = ((i32, u32, u32), &'static [ScriptLine]);

struct ChatSpec<'a> {
    name: &'a str,
    people: &'a [&'a str],
    start: (i32, u32, u32),
    end: (i32, u32, u32),
    seed: u64,
    quiet_pct: usize,
    burst_pct: usize,
    normal_max: usize,
    burst_max: usize,
    anchored_scripts: &'a [AnchoredScript],
    filler_lines: &'a [&'a str],
}

fn push_msg(
    messages: &mut Vec<Message>,
    date: NaiveDate,
    minutes_from_morning: u32,
    who: u16,
    text: &str,
    kind: Kind,
) {
    let total_secs = (8 * 3600 + minutes_from_morning * 60).min(23 * 3600 + 59 * 60);
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    if let Some(time) = NaiveTime::from_hms_opt(h, m, s) {
        messages.push(Message {
            at: date.and_time(time),
            who,
            text: text.into(),
            kind,
        });
    }
}

fn build_chat(spec: &ChatSpec<'_>) -> Chat {
    let mut rng = Rng(spec.seed);
    let mut messages = Vec::new();
    let people: Vec<String> = spec.people.iter().map(|s| (*s).to_string()).collect();

    let (Some(mut cur), Some(end)) = (
        NaiveDate::from_ymd_opt(spec.start.0, spec.start.1, spec.start.2),
        NaiveDate::from_ymd_opt(spec.end.0, spec.end.1, spec.end.2),
    ) else {
        return Chat::new(
            spec.name.to_string(),
            Parsed {
                people,
                messages,
                order: DateOrder::Dmy,
                order_guessed: false,
            },
        );
    };

    while cur <= end {
        let mut cursor_min = rng.range(120) as u32;

        for &((sy, sm, sd), script) in spec.anchored_scripts {
            if NaiveDate::from_ymd_opt(sy, sm, sd) == Some(cur) {
                for &(who, text) in script {
                    push_msg(&mut messages, cur, cursor_min, who, text, Kind::Text);
                    cursor_min = cursor_min.saturating_add(1 + rng.range(4) as u32);
                }
            }
        }

        let roll = rng.range(100);
        let count = if roll < spec.quiet_pct {
            0
        } else if roll < spec.quiet_pct + spec.burst_pct {
            spec.normal_max + 1 + rng.range(spec.burst_max)
        } else {
            1 + rng.range(spec.normal_max)
        };

        for _ in 0..count {
            let who = rng.range(people.len()) as u16;
            let (text, kind) = if rng.range(18) == 0 {
                ("<Media omitted>", Kind::Media)
            } else {
                let idx = rng.range(spec.filler_lines.len());
                (spec.filler_lines[idx], Kind::Text)
            };
            push_msg(&mut messages, cur, cursor_min, who, text, kind);
            cursor_min = cursor_min.saturating_add(1 + rng.range(15) as u32);
        }

        let Some(next) = cur.checked_add_days(Days::new(1)) else {
            break;
        };
        cur = next;
    }

    Chat::new(
        spec.name.to_string(),
        Parsed {
            people,
            messages,
            order: DateOrder::Dmy,
            order_guessed: false,
        },
    )
}

const HOSTEL_JOKES: &[AnchoredScript] = &[
    (
        (2019, 8, 17),
        &[
            (2, "who ate my maggi"),
            (0, "define “your”"),
            (1, "there is a video"),
            (3, "HAHAHAHA send it"),
            (0, "delete that or I leave the group"),
            (2, "you said that last week"),
        ],
    ),
    (
        (2020, 2, 29),
        &[
            (1, "anyone awake"),
            (3, "everyone is awake"),
            (2, "I made coffee"),
            (0, "you made a mess"),
            (1, "both can be true"),
        ],
    ),
    (
        (2021, 5, 12),
        &[
            (3, "exam is at 9 right"),
            (1, "exam was at 8"),
            (3, "WHAT"),
            (1, "hahaha it is at 9, relax"),
            (3, "I am never forgiving you"),
        ],
    ),
    (
        (2022, 11, 3),
        &[
            (2, "Goa plan is confirmed"),
            (1, "screenshotting this"),
            (0, "which Goa plan"),
            (2, "the fourth one"),
            (3, "booking now, no escape"),
        ],
    ),
    (
        (2023, 1, 14),
        &[
            (0, "I started going to the gym"),
            (3, "to use the wifi?"),
            (0, "yes"),
            (2, "at least he is honest"),
        ],
    ),
    (
        (2024, 2, 29),
        &[
            (1, "sir I am present in spirit"),
            (2, "wrong group genius"),
            (1, "..."),
            (0, "the professor has seen it"),
            (3, "HAHAHA rest in peace"),
        ],
    ),
    (
        (2025, 7, 19),
        &[
            (3, "it is raining here"),
            (1, "send photo"),
            (0, "miss you idiots"),
            (2, "call tonight?"),
            (3, "9 pm, do not be late"),
            (1, "I will be late"),
        ],
    ),
    (
        (2026, 3, 22),
        &[
            (2, "happy birthday Dev"),
            (0, "happy birthday old man"),
            (3, "party at whose place"),
            (1, "not mine"),
            (2, "so yours then"),
        ],
    ),
];

const HOSTEL_FILLER: &[&str] = &[
    "chai in 10 mins?",
    "wait I am still in bed",
    "who took my charger",
    "mess food is tragic today",
    "on my way",
    "5 minutes",
    "actually 20 minutes",
    "did anyone submit the lab",
    "send notes pls",
    "HAHAHAHA",
    "no way",
    "same",
    "check email",
    "who is ordering tonight",
    "splitwise updated",
    "don't look at me",
    "let's walk to the tapri",
    "power cut again",
    "wifi died",
    "back online",
    "see you at the gate",
    "who left the light on",
    "classic",
    "we survived somehow",
];

const FAMILY_FILLER: &[&str] = &[
    "Good morning",
    "Reached safely",
    "Did you have lunch?",
    "Call when you are free",
    "Sent the parcel today",
    "Happy anniversary!",
    "Don't forget to carry an umbrella",
    "Everything okay there?",
    "Video call at 8 pm?",
    "Train is on time",
    "Look at the garden today",
    "Take care and sleep early",
];

const PANIC_FILLER: &[&str] = &[
    "who pushed to main",
    "build is green again",
    "merge conflict on Cargo.toml",
    "demo is in 30 minutes",
    "works on my machine",
    "wait why did the test pass now",
    "coffee run?",
    "deploying after lunch",
    "found the off-by-one",
    "logs look clean",
    "let's freeze features tonight",
    "shipped!",
];

pub fn sample() -> Vec<Chat> {
    let hostel = build_chat(&ChatSpec {
        name: "Hostel Gang",
        people: &["Aman", "Dev", "Riya", "Zoya"],
        start: (2019, 1, 1),
        end: (2026, 12, 31),
        seed: 0x5343_524f_4c4c_0001,
        quiet_pct: 10,
        burst_pct: 9,
        normal_max: 11,
        burst_max: 26,
        anchored_scripts: HOSTEL_JOKES,
        filler_lines: HOSTEL_FILLER,
    });

    let family = build_chat(&ChatSpec {
        name: "Family",
        people: &["Aarav", "Diya", "Maa", "Papa"],
        start: (2020, 1, 1),
        end: (2026, 12, 31),
        seed: 0x5343_524f_4c4c_0002,
        quiet_pct: 72,
        burst_pct: 3,
        normal_max: 2,
        burst_max: 5,
        anchored_scripts: &[],
        filler_lines: FAMILY_FILLER,
    });

    let project_panic = build_chat(&ChatSpec {
        name: "Project Panic",
        people: &["Kiran", "Meera", "Sam"],
        start: (2022, 1, 1),
        end: (2026, 12, 31),
        seed: 0x5343_524f_4c4c_0003,
        quiet_pct: 76,
        burst_pct: 4,
        normal_max: 2,
        burst_max: 6,
        anchored_scripts: &[],
        filler_lines: PANIC_FILLER,
    });

    vec![hostel, family, project_panic]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_returns_three_repeatable_chats() {
        let a = sample();
        let b = sample();
        assert_eq!(a.len(), 3);
        assert_eq!(a, b);
    }

    #[test]
    fn hostel_gang_covers_2019_to_2026_with_four_people_and_about_20k_messages() {
        let chats = sample();
        let hostel = chats
            .iter()
            .find(|c| c.name == "Hostel Gang")
            .expect("Hostel Gang chat present");

        assert_eq!(hostel.people, vec!["Aman", "Dev", "Riya", "Zoya"]);

        let years = hostel.years();
        assert_eq!(years.first().map(|(y, _)| *y), Some(2019));
        assert_eq!(years.last().map(|(y, _)| *y), Some(2026));
        assert_eq!(years.len(), 8);

        let total: usize = years.iter().map(|(_, n)| *n).sum();
        assert!(
            (18_000..=22_000).contains(&total),
            "expected ~20,000 messages, got {total}"
        );
    }

    #[test]
    fn sample_includes_mockup_jokes_and_two_smaller_multi_year_chats() {
        let chats = sample();
        let hostel = chats
            .iter()
            .find(|c| c.name == "Hostel Gang")
            .expect("Hostel Gang chat present");

        let mut all_text = String::new();
        for (year, _) in hostel.years() {
            for month in 1..=12 {
                for (date, count) in hostel.days(year, month) {
                    if count > 0 {
                        for m in hostel.day(date) {
                            assert!(usize::from(m.who) < hostel.people.len());
                            all_text.push_str(&m.text);
                            all_text.push('\n');
                        }
                    }
                }
            }
        }

        for snippet in [
            "who ate my maggi",
            "anyone awake",
            "exam is at 9 right",
            "Goa plan is confirmed",
            "I started going to the gym",
            "sir I am present in spirit",
            "it is raining here",
            "happy birthday Dev",
        ] {
            assert!(
                all_text.contains(snippet),
                "missing joke snippet: {snippet}"
            );
        }

        let family = chats
            .iter()
            .find(|c| c.name == "Family")
            .expect("Family chat present");
        let panic_chat = chats
            .iter()
            .find(|c| c.name == "Project Panic")
            .expect("Project Panic chat present");

        assert!(family.years().len() >= 2);
        assert!(panic_chat.years().len() >= 2);
        let family_total: usize = family.years().iter().map(|(_, n)| n).sum();
        let panic_total: usize = panic_chat.years().iter().map(|(_, n)| n).sum();
        assert!(family_total > 100 && family_total < 5_000);
        assert!(panic_total > 100 && panic_total < 5_000);
    }
}
