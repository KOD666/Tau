use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

use anyhow::bail;
use chrono::{NaiveDate, NaiveDateTime, NaiveTime};
use regex::Regex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateOrder {
    Dmy,
    Mdy,
    Ymd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Text,
    Media,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub at: NaiveDateTime,
    pub who: u16,
    pub text: Box<str>,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub people: Vec<String>,
    pub messages: Vec<Message>,
    pub order: DateOrder,
    pub order_guessed: bool,
}

const NOT_RECOGNISED: &str = "WhatsApp's export was not recognised: no messages found \
(expected lines like \"18/07/2022, 17:16 - Name: message\")";

static ANDROID_HEADER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?P<d1>\d{1,4})[./-](?P<d2>\d{1,2})[./-](?P<d3>\d{1,4}),?\s+(?P<hour>\d{1,2}):(?P<min>\d{2})(?::(?P<sec>\d{2}))?(?:\s*(?P<ampm>(?i:am|pm|a\.m\.|p\.m\.)))?\s+-\s+(?P<body>.*)$",
    )
    .unwrap_or_else(|e| panic!("invalid ANDROID_HEADER_RE: {e}"))
});

static IPHONE_HEADER_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\[[\u{200e}\u{200f}\s]*(?P<d1>\d{1,4})[./-](?P<d2>\d{1,2})[./-](?P<d3>\d{1,4}),?\s+(?P<hour>\d{1,2}):(?P<min>\d{2})(?::(?P<sec>\d{2}))?(?:\s*(?P<ampm>(?i:am|pm|a\.m\.|p\.m\.)))?\]\s*(?P<body>.*)$",
    )
    .unwrap_or_else(|e| panic!("invalid IPHONE_HEADER_RE: {e}"))
});

static ANSI_ESCAPE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\x1b(?:\[[0-9;?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-Z\\-_])")
        .unwrap_or_else(|e| panic!("invalid ANSI_ESCAPE_RE: {e}"))
});

#[derive(Clone, Copy)]
struct RawDate {
    d1: u32,
    d2: u32,
    d3: u32,
    d1_len: usize,
}

struct RawMsg {
    raw_date: RawDate,
    time: NaiveTime,
    sender: String,
    text: String,
}

fn is_bidi_or_bom(c: char) -> bool {
    matches!(
        c,
        '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}'
    )
}

fn clean_string(input: &str, keep_newlines: bool) -> String {
    let stripped = ANSI_ESCAPE_RE.replace_all(input, "");
    let mut out = String::with_capacity(stripped.len());
    for c in stripped.chars() {
        if c == '\t' {
            out.push(' ');
        } else if c == '\n' {
            if keep_newlines {
                out.push('\n');
            }
        } else if c.is_control() || is_bidi_or_bom(c) {
            continue;
        } else {
            out.push(c);
        }
    }
    out
}

fn parse_time(
    hour_str: &str,
    min_str: &str,
    sec_str: Option<&str>,
    ampm: Option<&str>,
) -> Option<NaiveTime> {
    let mut hour: u32 = hour_str.parse().ok()?;
    let min: u32 = min_str.parse().ok()?;
    let sec: u32 = match sec_str {
        Some(s) => s.parse().ok()?,
        None => 0,
    };

    if let Some(ap) = ampm {
        if !(1..=12).contains(&hour) {
            return None;
        }
        let first = ap.chars().next()?.to_ascii_lowercase();
        match first {
            'a' => {
                if hour == 12 {
                    hour = 0;
                }
            }
            'p' => {
                if hour != 12 {
                    hour += 12;
                }
            }
            _ => return None,
        }
    }

    NaiveTime::from_hms_opt(hour, min, sec)
}

fn match_header(line: &str) -> Option<(RawDate, NaiveTime, &str)> {
    let trimmed = line.trim_start_matches(is_bidi_or_bom);
    let caps = IPHONE_HEADER_RE
        .captures(trimmed)
        .or_else(|| ANDROID_HEADER_RE.captures(trimmed))?;

    let d1_m = caps.name("d1")?;
    let d1: u32 = d1_m.as_str().parse().ok()?;
    let d2: u32 = caps.name("d2")?.as_str().parse().ok()?;
    let d3: u32 = caps.name("d3")?.as_str().parse().ok()?;
    let time = parse_time(
        caps.name("hour")?.as_str(),
        caps.name("min")?.as_str(),
        caps.name("sec").map(|m| m.as_str()),
        caps.name("ampm").map(|m| m.as_str()),
    )?;
    let body = caps.name("body")?.as_str();

    Some((
        RawDate {
            d1,
            d2,
            d3,
            d1_len: d1_m.as_str().len(),
        },
        time,
        body,
    ))
}

fn resolve_date(raw: RawDate, order: DateOrder) -> Option<NaiveDate> {
    let expand_year = |y: u32| -> Option<i32> {
        let y = i32::try_from(y).ok()?;
        Some(if y < 100 { 2000 + y } else { y })
    };
    match order {
        DateOrder::Dmy => NaiveDate::from_ymd_opt(expand_year(raw.d3)?, raw.d2, raw.d1),
        DateOrder::Mdy => NaiveDate::from_ymd_opt(expand_year(raw.d3)?, raw.d1, raw.d2),
        DateOrder::Ymd => NaiveDate::from_ymd_opt(expand_year(raw.d1)?, raw.d2, raw.d3),
    }
}

fn backward_jumps_and_invalid(
    timestamps: &[(RawDate, NaiveTime)],
    order: DateOrder,
) -> (usize, usize) {
    let mut jumps = 0usize;
    let mut invalid = 0usize;
    let mut prev: Option<NaiveDateTime> = None;

    for &(raw_date, time) in timestamps {
        let Some(date) = resolve_date(raw_date, order) else {
            invalid += 1;
            continue;
        };
        let dt = date.and_time(time);
        if let Some(p) = prev
            && dt < p
        {
            jumps += 1;
        }
        prev = Some(dt);
    }

    (invalid, jumps)
}

fn detect_order(
    timestamps: &[(RawDate, NaiveTime)],
    override_order: Option<DateOrder>,
) -> (DateOrder, bool) {
    if let Some(order) = override_order {
        return (order, false);
    }

    let saw_y4_first = timestamps.iter().any(|(d, _)| d.d1_len == 4 || d.d1 > 31);
    if saw_y4_first {
        return (DateOrder::Ymd, false);
    }

    let saw_first_gt_12 = timestamps.iter().any(|(d, _)| d.d1 > 12);
    let saw_second_gt_12 = timestamps.iter().any(|(d, _)| d.d2 > 12);

    if saw_first_gt_12 && !saw_second_gt_12 {
        return (DateOrder::Dmy, false);
    }
    if saw_second_gt_12 && !saw_first_gt_12 {
        return (DateOrder::Mdy, false);
    }

    let dmy_score = backward_jumps_and_invalid(timestamps, DateOrder::Dmy);
    let mdy_score = backward_jumps_and_invalid(timestamps, DateOrder::Mdy);
    if mdy_score < dmy_score {
        (DateOrder::Mdy, true)
    } else {
        (DateOrder::Dmy, true)
    }
}

/// Rewrites a Markdown line such as `- **18/07/2022, 17:16** - **Jeet:** hi` into the plain
/// export form. Lines that aren't message headers are returned untouched.
pub(crate) fn plain_header(line: &str) -> Cow<'_, str> {
    let body = line.trim_start_matches(['-', '*', '+', '>', '#', '_', '`', ' ', '\t']);
    if !body.starts_with(|c: char| c.is_ascii_digit() || c == '[') {
        return Cow::Borrowed(line);
    }
    let bare = body.replace("**", "").replace("__", "");
    if match_header(&bare).is_some() {
        Cow::Owned(bare)
    } else {
        Cow::Borrowed(line)
    }
}

fn detect_kind(text: &str) -> Kind {
    let trimmed = text.trim();
    if trimmed.eq_ignore_ascii_case("<media omitted>") {
        return Kind::Media;
    }
    if matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "image omitted"
            | "video omitted"
            | "audio omitted"
            | "sticker omitted"
            | "document omitted"
            | "gif omitted"
            | "contact card omitted"
    ) {
        return Kind::Media;
    }
    let first_line = trimmed.lines().next().unwrap_or("").trim();
    if (first_line.starts_with("<attached:") && first_line.ends_with('>'))
        || first_line.ends_with("(file attached)")
    {
        return Kind::Media;
    }
    Kind::Text
}

pub fn parse(text: &str, order: Option<DateOrder>) -> anyhow::Result<Parsed> {
    let mut timestamps = Vec::new();
    let mut raw_messages: Vec<RawMsg> = Vec::new();
    let mut active_msg: Option<usize> = None;

    for line in text.lines() {
        if let Some((raw_date, time, body)) = match_header(line) {
            timestamps.push((raw_date, time));
            if let Some((raw_sender, raw_body)) = body.split_once(": ") {
                let sender = clean_string(raw_sender, false).trim().to_string();
                if sender.is_empty() {
                    active_msg = None;
                } else {
                    raw_messages.push(RawMsg {
                        raw_date,
                        time,
                        sender,
                        text: clean_string(raw_body, true),
                    });
                    active_msg = Some(raw_messages.len() - 1);
                }
            } else {
                active_msg = None;
            }
        } else if let Some(idx) = active_msg {
            let cont = clean_string(line, true);
            raw_messages[idx].text.push('\n');
            raw_messages[idx].text.push_str(&cont);
        }
    }

    if raw_messages.is_empty() {
        bail!(NOT_RECOGNISED);
    }

    let (chosen_order, order_guessed) = detect_order(&timestamps, order);

    let mut people = Vec::new();
    let mut people_map: HashMap<String, u16> = HashMap::new();
    let mut messages = Vec::with_capacity(raw_messages.len());

    for raw in raw_messages {
        let Some(date) = resolve_date(raw.raw_date, chosen_order) else {
            continue;
        };
        let who = if let Some(&idx) = people_map.get(&raw.sender) {
            idx
        } else {
            let idx = u16::try_from(people.len())
                .map_err(|_| anyhow::anyhow!("too many unique senders in chat"))?;
            people.push(raw.sender.clone());
            people_map.insert(raw.sender, idx);
            idx
        };
        let kind = detect_kind(&raw.text);
        messages.push(Message {
            at: date.and_time(raw.time),
            who,
            text: raw.text.into_boxed_str(),
            kind,
        });
    }

    if messages.is_empty() {
        bail!(NOT_RECOGNISED);
    }

    Ok(Parsed {
        people,
        messages,
        order: chosen_order,
        order_guessed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dt(y: i32, m: u32, d: u32, hh: u32, mm: u32, ss: u32) -> NaiveDateTime {
        NaiveDate::from_ymd_opt(y, m, d)
            .expect("valid date")
            .and_hms_opt(hh, mm, ss)
            .expect("valid time")
    }

    #[test]
    fn parses_android_12h_format() {
        let input = "12/08/21, 9:14 pm - Riya: who ate my maggi\n";
        let parsed = parse(input, None).expect("should parse");
        assert_eq!(parsed.people, vec!["Riya"]);
        assert_eq!(parsed.messages.len(), 1);
        assert_eq!(parsed.messages[0].at, dt(2021, 8, 12, 21, 14, 0));
        assert_eq!(parsed.messages[0].who, 0);
        assert_eq!(parsed.messages[0].text.as_ref(), "who ate my maggi");
        assert_eq!(parsed.messages[0].kind, Kind::Text);
    }

    #[test]
    fn parses_iphone_12h_with_bidi_and_nnbsp() {
        let input = "\u{200e}[13/08/2022, 10:00:05\u{202f}AM] Dev: hahaha\n";
        let parsed = parse(input, None).expect("should parse");
        assert_eq!(parsed.people, vec!["Dev"]);
        assert_eq!(parsed.messages.len(), 1);
        assert_eq!(parsed.messages[0].at, dt(2022, 8, 13, 10, 0, 5));
        assert_eq!(parsed.messages[0].text.as_ref(), "hahaha");
        assert_eq!(parsed.messages[0].kind, Kind::Text);
        assert_eq!(parsed.order, DateOrder::Dmy);
        assert!(!parsed.order_guessed);
    }

    #[test]
    fn parses_24h_dots_hyphens_and_year_first() {
        let input = "\
14.08.2022, 21:05 - Riya: dots 24h
15-08-2022, 08:30:12 - Dev: hyphens 24h
";
        let parsed = parse(input, None).expect("should parse");
        assert_eq!(parsed.messages.len(), 2);
        assert_eq!(parsed.messages[0].at, dt(2022, 8, 14, 21, 5, 0));
        assert_eq!(parsed.messages[1].at, dt(2022, 8, 15, 8, 30, 12));

        let ymd_input = "2023-01-25, 19:45 - Riya: year first\n";
        let ymd_parsed = parse(ymd_input, None).expect("should parse year-first");
        assert_eq!(ymd_parsed.order, DateOrder::Ymd);
        assert!(!ymd_parsed.order_guessed);
        assert_eq!(ymd_parsed.messages[0].at, dt(2023, 1, 25, 19, 45, 0));
    }

    #[test]
    fn parses_noon_and_midnight_12h() {
        let input = "\
13/08/21, 12:05 am - Riya: midnight snack
13/08/21, 12:05 pm - Dev: lunch time
";
        let parsed = parse(input, None).expect("should parse");
        assert_eq!(parsed.messages.len(), 2);
        assert_eq!(parsed.messages[0].at, dt(2021, 8, 13, 0, 5, 0));
        assert_eq!(parsed.messages[1].at, dt(2021, 8, 13, 12, 5, 0));
    }

    #[test]
    fn joins_multiline_messages_with_newline() {
        let input = "\
13/08/21, 9:00 pm - Riya: line one
line two
line three
13/08/21, 9:01 pm - Dev: next message
";
        let parsed = parse(input, None).expect("should parse");
        assert_eq!(parsed.messages.len(), 2);
        assert_eq!(
            parsed.messages[0].text.as_ref(),
            "line one\nline two\nline three"
        );
        assert_eq!(parsed.messages[1].text.as_ref(), "next message");
    }

    #[test]
    fn skips_system_lines_without_joining_previous() {
        let input = "\
13/08/21, 9:00 pm - Messages and calls are end-to-end encrypted.
13/08/21, 9:01 pm - Riya: hello
13/08/21, 9:02 pm - Dev added you
continuation of system notice should not attach to Riya
13/08/21, 9:03 pm - Dev: hi
";
        let parsed = parse(input, None).expect("should parse");
        assert_eq!(parsed.messages.len(), 2);
        assert_eq!(parsed.messages[0].text.as_ref(), "hello");
        assert_eq!(parsed.messages[1].text.as_ref(), "hi");
        assert_eq!(parsed.people, vec!["Riya", "Dev"]);
    }

    #[test]
    fn detects_media_messages() {
        let input = "\
13/08/21, 9:00 pm - Riya: <Media omitted>
\u{200e}[13/08/2021, 9:01:00 PM] Dev: \u{200e}image omitted
\u{200e}[13/08/2021, 9:02:00 PM] Dev: \u{200e}<attached: x.jpg>
13/08/21, 9:03 pm - Riya: x.jpg (file attached)
13/08/21, 9:04 pm - Riya: normal text
";
        let parsed = parse(input, None).expect("should parse");
        assert_eq!(parsed.messages.len(), 5);
        assert_eq!(parsed.messages[0].kind, Kind::Media);
        assert_eq!(parsed.messages[1].kind, Kind::Media);
        assert_eq!(parsed.messages[2].kind, Kind::Media);
        assert_eq!(parsed.messages[3].kind, Kind::Media);
        assert_eq!(parsed.messages[4].kind, Kind::Text);
    }

    #[test]
    fn detects_date_order_and_respects_override() {
        // First number > 12 -> Dmy
        let dmy = "15/03/21, 9:00 pm - Riya: hi\n";
        let p_dmy = parse(dmy, None).expect("dmy");
        assert_eq!(p_dmy.order, DateOrder::Dmy);
        assert!(!p_dmy.order_guessed);

        // Second number > 12 -> Mdy
        let mdy = "03/15/21, 9:00 pm - Riya: hi\n";
        let p_mdy = parse(mdy, None).expect("mdy");
        assert_eq!(p_mdy.order, DateOrder::Mdy);
        assert!(!p_mdy.order_guessed);
        assert_eq!(p_mdy.messages[0].at, dt(2021, 3, 15, 21, 0, 0));

        // Ambiguous -> fewer backward jumps wins (Mdy here: 04/12 -> 05/01 -> 05/02)
        let mdy_ambig = "\
04/12/21, 9:00 pm - Riya: a
05/01/21, 9:00 pm - Riya: b
05/02/21, 9:00 pm - Riya: c
";
        let p_ambig_mdy = parse(mdy_ambig, None).expect("ambig mdy");
        assert_eq!(p_ambig_mdy.order, DateOrder::Mdy);
        assert!(p_ambig_mdy.order_guessed);

        // Ties -> Dmy, order_guessed = true
        let tie_ambig = "\
01/05/21, 9:00 pm - Riya: a
02/05/21, 9:00 pm - Riya: b
";
        let p_tie = parse(tie_ambig, None).expect("tie");
        assert_eq!(p_tie.order, DateOrder::Dmy);
        assert!(p_tie.order_guessed);

        // Override always wins
        let p_override = parse(tie_ambig, Some(DateOrder::Mdy)).expect("override");
        assert_eq!(p_override.order, DateOrder::Mdy);
        assert!(!p_override.order_guessed);
        assert_eq!(p_override.messages[0].at, dt(2021, 1, 5, 21, 0, 0));
    }

    #[test]
    fn strips_escape_and_control_chars_keeps_newline_tabs_to_space() {
        let input = "\
13/08/21, 9:00 pm - Ri\x1b[2Jya\x07\tName: hello\x1b[2J\x00\tworld
second\tline\x08!
";
        let parsed = parse(input, None).expect("should parse");
        assert_eq!(parsed.people, vec!["Riya Name"]);
        assert_eq!(
            parsed.messages[0].text.as_ref(),
            "hello world\nsecond line!"
        );
    }

    #[test]
    fn errors_when_no_messages_found() {
        let err = parse("just some random text\nno dates here\n", None).unwrap_err();
        let msg = err.to_string();
        assert!(
            msg.contains("WhatsApp's export was not recognised"),
            "unexpected error: {msg}"
        );

        let only_system = "13/08/21, 9:00 pm - Messages are end-to-end encrypted.\n";
        let err2 = parse(only_system, None).unwrap_err();
        assert!(
            err2.to_string()
                .contains("WhatsApp's export was not recognised")
        );
    }
}
