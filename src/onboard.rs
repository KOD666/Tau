//! The two screens before the chat: drop a file, then say who is who.

use std::path::{Path, PathBuf};

use ratatui::Frame;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::{Position, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use unicode_width::UnicodeWidthStr;

use crate::model::Chat;
use crate::theme::Theme;
use crate::ui::{
    big_enough, draw_box, draw_frame, draw_keys, person_color, render_line, truncate_ellipsis,
    truncate_start,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenAction {
    None,
    /// Esc: back to the chat if there is one, otherwise quit.
    Leave,
    Quit,
    Load(Vec<PathBuf>),
    /// Pick a file in the system's file window.
    Browse,
    Demo,
}

const MAX_RECENT: usize = 10;

/// A recently opened chat export path (never stores chat contents or media).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentEntry {
    pub name: String,
    pub path: PathBuf,
}

fn recent_file_from(xdg_state_home: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
    if let Some(xdg) = xdg_state_home.filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(xdg).join("tau/recent.json"));
    }
    home.filter(|s| !s.is_empty())
        .map(|h| PathBuf::from(h).join(".local/state/tau/recent.json"))
}

pub fn recent_file() -> Option<PathBuf> {
    let xdg = std::env::var("XDG_STATE_HOME").ok();
    let home = std::env::var("HOME").ok();
    recent_file_from(xdg.as_deref(), home.as_deref())
}

fn load_recent_from(file: &Path) -> Vec<RecentEntry> {
    let Ok(raw) = std::fs::read_to_string(file) else {
        return Vec::new();
    };
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str(&raw) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(path_str) = obj.get("path").and_then(|v| v.as_str()) else {
            continue;
        };
        let path = PathBuf::from(path_str);
        if !path.is_file() {
            continue;
        }
        let name = obj
            .get("name")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| recent_display_name(&path));
        if !out.iter().any(|e: &RecentEntry| e.path == path) {
            out.push(RecentEntry { name, path });
        }
        if out.len() >= MAX_RECENT {
            break;
        }
    }
    out
}

fn save_recent_to(file: &Path, entries: &[RecentEntry]) {
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let arr: Vec<serde_json::Value> = entries
        .iter()
        .take(MAX_RECENT)
        .map(|e| {
            serde_json::json!({
                "name": e.name,
                "path": e.path.to_string_lossy(),
            })
        })
        .collect();
    if let Ok(json) = serde_json::to_string_pretty(&arr) {
        let _ = std::fs::write(file, json);
    }
}

fn recent_display_name(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("Chat")
        .to_string()
}

pub fn load_recent() -> Vec<RecentEntry> {
    recent_file()
        .map(|f| load_recent_from(&f))
        .unwrap_or_default()
}

pub fn record_recent(entries: &[(String, PathBuf)]) {
    let Some(file) = recent_file() else {
        return;
    };
    record_recent_in(&file, entries);
}

fn record_recent_in(file: &Path, new_entries: &[(String, PathBuf)]) {
    let mut list = Vec::new();
    for (name, path) in new_entries {
        let abs = path.canonicalize().unwrap_or_else(|_| path.clone());
        if !abs.is_file() {
            continue;
        }
        let label = if name.trim().is_empty() {
            recent_display_name(&abs)
        } else {
            name.clone()
        };
        if !list.iter().any(|e: &RecentEntry| e.path == abs) {
            list.push(RecentEntry {
                name: label,
                path: abs,
            });
        }
    }
    for old in load_recent_from(file) {
        if list.len() >= MAX_RECENT {
            break;
        }
        if !list.iter().any(|e| e.path == old.path) {
            list.push(old);
        }
    }
    save_recent_to(file, &list);
}

/// The "drop your chat here" screen.
#[derive(Debug, Default)]
pub struct OpenScreen {
    pub input: String,
    pub error: Option<String>,
    pub loading: bool,
    /// The system's file window is open.
    pub browsing: bool,
    /// Previously opened export paths (direct reopen with `Tab`).
    pub recent: Vec<RecentEntry>,
    pub recent_idx: usize,
    hover: bool,
    /// Where the drop area was last drawn, for clicks.
    zone: Rect,
}

impl OpenScreen {
    pub fn with_recent(recent: Vec<RecentEntry>) -> Self {
        Self {
            recent,
            ..Self::default()
        }
    }

    pub fn set_recent(&mut self, recent: Vec<RecentEntry>) {
        self.recent = recent;
        self.recent_idx = 0;
    }
}

fn is_ctrl(k: &KeyEvent, letter: char) -> bool {
    k.modifiers.contains(KeyModifiers::CONTROL)
        && matches!(k.code, KeyCode::Char(c) if c.eq_ignore_ascii_case(&letter))
}

impl OpenScreen {
    pub fn key(&mut self, k: KeyEvent) -> OpenAction {
        if k.kind == KeyEventKind::Release {
            return OpenAction::None;
        }
        if is_ctrl(&k, 'c') {
            return OpenAction::Quit;
        }
        if is_ctrl(&k, 'u') {
            self.input.clear();
            return OpenAction::None;
        }
        if is_ctrl(&k, 'o') {
            return OpenAction::Browse;
        }
        if is_ctrl(&k, 'd') {
            return OpenAction::Demo;
        }
        match k.code {
            KeyCode::Esc => return OpenAction::Leave,
            KeyCode::Up if !self.recent.is_empty() => {
                self.recent_idx = self.recent_idx.saturating_sub(1);
                return OpenAction::None;
            }
            KeyCode::Down if !self.recent.is_empty() => {
                self.recent_idx = (self.recent_idx + 1).min(self.recent.len() - 1);
                return OpenAction::None;
            }
            KeyCode::Tab => {
                if let Some(entry) = self.recent.get(self.recent_idx) {
                    self.error = None;
                    return OpenAction::Load(vec![entry.path.clone()]);
                }
                return OpenAction::Demo;
            }
            KeyCode::Enter => return self.submit(),
            KeyCode::Backspace => {
                self.input.pop();
            }
            KeyCode::Char(c) if !k.modifiers.contains(KeyModifiers::CONTROL) => {
                self.error = None;
                self.input.push(c);
            }
            _ => {}
        }
        OpenAction::None
    }

    pub fn mouse(&mut self, m: MouseEvent) -> OpenAction {
        self.hover = self.zone.contains(Position::new(m.column, m.row));
        if self.hover && m.kind == MouseEventKind::Down(MouseButton::Left) {
            return OpenAction::Browse;
        }
        OpenAction::None
    }

    /// Terminals paste the path of a file dropped on them, so a drop opens straight away.
    pub fn paste(&mut self, text: &str) -> OpenAction {
        let paths = dropped_paths(text);
        if !paths.is_empty() && paths.iter().all(|p| p.exists()) {
            self.input = text.trim().to_string();
            return self.submit();
        }
        self.error = None;
        self.input.extend(text.chars().filter(|c| !c.is_control()));
        OpenAction::None
    }

    fn submit(&mut self) -> OpenAction {
        let paths = dropped_paths(&self.input);
        if paths.is_empty() {
            self.error = Some("drop a file here or type its path first".into());
            return OpenAction::None;
        }
        self.error = None;
        OpenAction::Load(paths)
    }
}

/// Reads what terminals paste for dropped files: quoted, backslash-escaped or `file://`
/// paths, one or several. A plain path with unescaped spaces works too.
pub fn dropped_paths(raw: &str) -> Vec<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Vec::new();
    }
    let whole = to_path(raw);
    if whole.exists() {
        return vec![whole];
    }
    let words = split_words(raw);
    let paths: Vec<PathBuf> = words.iter().map(|w| to_path(w)).collect();
    // Nothing quoted and nothing found: more likely one path with spaces than several.
    if paths.len() > 1
        && !raw.contains(['\'', '"', '\\', '\n'])
        && !paths.iter().any(|p| p.exists())
    {
        return vec![whole];
    }
    paths
}

fn split_words(raw: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quote: Option<char> = None;
    let mut chars = raw.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => word.push(c),
            None if c == '\'' || c == '"' => quote = Some(c),
            None if c == '\\' && cfg!(not(windows)) => word.extend(chars.next()),
            None if c.is_whitespace() => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            None => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

fn to_path(word: &str) -> PathBuf {
    if let Some(rest) = word.strip_prefix("file://") {
        // file:///path or file://host/path
        let path = rest.find('/').map_or(rest, |i| &rest[i..]);
        return PathBuf::from(percent_decode(path));
    }
    if let Some(rest) = word.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(word)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let hex = |b: Option<&u8>| b.and_then(|&b| char::from(b).to_digit(16));
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && let (Some(hi), Some(lo)) = (hex(bytes.get(i + 1)), hex(bytes.get(i + 2)))
        {
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidesAction {
    None,
    Back,
    Quit,
    Done,
}

/// The "who is who" screen for one chat.
#[derive(Debug)]
pub struct SidesScreen {
    people: Vec<String>,
    me: Option<u16>,
    /// Typed names for the receiver and the sender; `None` keeps the name in the chat.
    typed: [Option<String>; 2],
    /// 0 is the receiver, 1 the sender.
    field: usize,
}

const RECEIVER: usize = 0;
const SENDER: usize = 1;

impl SidesScreen {
    /// `last_sender` is the sender chosen for an earlier chat, most likely the same person.
    pub fn new(chat: &Chat, last_sender: Option<&str>) -> Self {
        let find = |name: &str| {
            chat.people
                .iter()
                .position(|p| p.eq_ignore_ascii_case(name))
                .map(|i| i as u16)
        };
        // Exports are named after the other person, so that one is the receiver.
        let me = chat.me.or_else(|| last_sender.and_then(find)).or_else(|| {
            match (chat.people.len(), find(&chat.name)) {
                (1, _) => None,
                (2, Some(receiver)) => Some(1 - receiver),
                _ => Some(0),
            }
        });
        Self {
            people: chat.people.clone(),
            me,
            typed: [None, None],
            field: SENDER,
        }
    }

    fn receiver(&self) -> Option<u16> {
        match (self.people.len(), self.me) {
            (1, None) => Some(0),
            (2, Some(me)) => Some(1 - me),
            _ => None,
        }
    }

    fn person(&self, field: usize) -> Option<u16> {
        if field == SENDER {
            self.me
        } else {
            self.receiver()
        }
    }

    fn detected(&self, field: usize) -> String {
        match self.person(field) {
            Some(i) => self.people[usize::from(i)].clone(),
            None if self.people.len() > 2 => format!("everyone else ({})", self.people.len() - 1),
            None => "nobody".into(),
        }
    }

    fn name(&self, field: usize) -> String {
        self.typed[field]
            .clone()
            .unwrap_or_else(|| self.detected(field))
    }

    fn cycle(&mut self, delta: i32) {
        let n = self.people.len() as i32;
        self.me = match (n, self.me) {
            (0, _) => None,
            (1, None) => Some(0),
            (1, Some(_)) => None,
            (_, me) => Some((i32::from(me.unwrap_or(0)) + delta).rem_euclid(n) as u16),
        };
        // A typed name belongs to the person it was typed for.
        if n == 2 {
            self.typed.swap(RECEIVER, SENDER);
        } else {
            self.typed = [None, None];
        }
    }

    pub fn key(&mut self, k: KeyEvent) -> SidesAction {
        if k.kind == KeyEventKind::Release {
            return SidesAction::None;
        }
        if is_ctrl(&k, 'c') {
            return SidesAction::Quit;
        }
        let editable = self.person(self.field).is_some();
        match k.code {
            KeyCode::Esc => return SidesAction::Back,
            KeyCode::Enter => return SidesAction::Done,
            KeyCode::Left => self.field = RECEIVER,
            KeyCode::Right => self.field = SENDER,
            KeyCode::Tab | KeyCode::BackTab => self.field = 1 - self.field,
            KeyCode::Up => self.cycle(-1),
            KeyCode::Down => self.cycle(1),
            KeyCode::Backspace if editable => {
                let mut name = self.name(self.field);
                name.pop();
                self.typed[self.field] = Some(name);
            }
            // The first letter replaces the detected name, the rest add to it.
            KeyCode::Char(c) if editable && !k.modifiers.contains(KeyModifiers::CONTROL) => {
                self.typed[self.field]
                    .get_or_insert_with(String::new)
                    .push(c);
            }
            _ => {}
        }
        SidesAction::None
    }

    /// Writes the chosen sides and names into the chat.
    pub fn apply(&self, chat: &mut Chat) {
        chat.me = self.me;
        for field in [RECEIVER, SENDER] {
            let typed = self.typed[field].as_deref().map_or("", str::trim);
            if let Some(slot) = self
                .person(field)
                .and_then(|i| chat.people.get_mut(usize::from(i)))
                && !typed.is_empty()
            {
                *slot = typed.to_string();
            }
        }
    }
}

fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let w = width.min(area.width);
    let h = height.min(area.height);
    Rect::new(
        area.x + (area.width - w) / 2,
        area.y + (area.height - h) / 2,
        w,
        h,
    )
}

fn center_line(buf: &mut Buffer, area: Rect, y: u16, spans: Vec<Span<'_>>) {
    if y >= area.bottom() {
        return;
    }
    let line = Line::from(spans);
    let w = (line.width() as u16).min(area.width);
    render_line(buf, Rect::new(area.x + (area.width - w) / 2, y, w, 1), line);
}

fn draw_title(buf: &mut Buffer, rect: Rect, step: &str, theme: &Theme) {
    let bold = Style::default()
        .fg(theme.accent)
        .add_modifier(Modifier::BOLD);
    render_line(
        buf,
        rect,
        Line::from(vec![
            Span::styled("τ", bold),
            Span::styled(format!("  {step}"), Style::default().fg(theme.ink)),
        ]),
    );
}

/// The tau logo, for roomy windows and for small ones.
pub(crate) const LOGO: [&str; 9] = [
    "  ▗▟█████████████",
    " ▟█▀▀▀▀███▀▀▀▀▀▀▀",
    "▐▛     ███       ",
    "▝      ███       ",
    "       ███       ",
    "       ███       ",
    "       ███     ▗▖",
    "       ▜██▙  ▗▟▛ ",
    "        ▀█████▀  ",
];
pub(crate) const SMALL_LOGO: [&str; 5] = [
    " ▟████████",
    "▟▘  ██    ",
    "    ██    ",
    "    ██  ▗▖",
    "    ▝███▛ ",
];

pub fn draw_open(f: &mut Frame, screen: &mut OpenScreen, theme: &Theme) {
    let area = f.area();
    draw_open_buf(f.buffer_mut(), area, screen, theme);
}

pub(crate) fn draw_open_buf(
    buf: &mut Buffer,
    area: Rect,
    screen: &mut OpenScreen,
    theme: &Theme,
) -> Option<Rect> {
    screen.zone = Rect::default();
    if !big_enough(buf, area, theme) {
        return None;
    }

    let ink = Style::default().fg(theme.ink);
    let muted = Style::default().fg(theme.muted);
    let accent = Style::default().fg(theme.accent);
    let bold = Modifier::BOLD;
    // Roomier when the window allows it.
    let air = u16::from(area.height >= 30);
    let logo: &[&str] = if air == 1 { &LOGO } else { &SMALL_LOGO };
    let recent_rows = screen.recent.len().min(3) as u16;
    let recent_h = if recent_rows > 0 { recent_rows + 1 } else { 0 };
    let block = centered(area, 62, logo.len() as u16 + 14 + 4 * air + recent_h);
    let logo_w = logo.iter().map(|l| l.width()).max().unwrap_or(0) as u16;
    let logo_rect = Rect::new(
        block.x + block.width.saturating_sub(logo_w) / 2,
        block.y,
        logo_w.min(block.width),
        logo.len() as u16,
    );

    let mut y = block.y;
    for (i, line) in logo.iter().enumerate() {
        let shade = theme.accent_fade(i as f32 / (logo.len() - 1) as f32);
        let line = Span::styled(*line, Style::default().fg(shade));
        center_line(buf, block, y, vec![line]);
        y += 1;
    }
    y += 1 + air;
    let tagline = "Your chats, year by year. Offline.";
    center_line(buf, block, y, vec![Span::styled(tagline, muted)]);
    y += 2 + air;

    let zone = Rect::new(block.x, y, block.width, 5 + 2 * air);
    screen.zone = zone;
    let active = screen.hover || screen.browsing;
    let border = if active { theme.accent } else { theme.line };
    draw_box(buf, zone, Style::default().fg(border));
    let click = if active { accent } else { muted };
    for (i, span) in [
        Span::styled("Drop your exported chat here", ink.add_modifier(bold)),
        Span::styled("or click to browse", click),
        Span::styled("zip  txt  md  pdf", muted),
    ]
    .into_iter()
    .enumerate()
    {
        center_line(buf, zone, zone.y + 1 + air + i as u16, vec![span]);
    }

    let field = Rect::new(block.x + 2, zone.bottom() + 1, block.width - 4, 1);
    let label = "Path  ";
    let room = usize::from(field.width).saturating_sub(label.width() + 1);
    render_line(
        buf,
        field,
        Line::from(vec![
            Span::styled(label, muted),
            Span::styled(truncate_start(&screen.input, room), ink),
            Span::styled("█", accent),
        ]),
    );

    let status = Rect::new(field.x, field.y + 2, field.width, 2);
    let (text, style) = if screen.loading {
        ("reading the chat…", accent)
    } else if screen.browsing {
        ("choose a chat in the file window…", accent)
    } else {
        let error = screen.error.as_deref().unwrap_or("");
        (error, accent.add_modifier(bold))
    };
    let lines = crate::app::wrap_text(text, usize::from(status.width));
    for (row, text) in status.rows().zip(lines) {
        render_line(buf, row, Line::from(Span::styled(text, style)));
    }

    let mut keys_y = status.bottom();
    if !screen.recent.is_empty() {
        let label_y = status.bottom();
        render_line(
            buf,
            Rect::new(field.x, label_y, field.width, 1),
            Line::from(Span::styled("Recent (Tab to open)", muted)),
        );
        let max_show = screen.recent.len().min(3);
        let start = if screen.recent_idx >= max_show {
            screen.recent_idx + 1 - max_show
        } else {
            0
        };
        for (row_i, (idx, entry)) in screen
            .recent
            .iter()
            .enumerate()
            .skip(start)
            .take(max_show)
            .enumerate()
        {
            let y = label_y + 1 + row_i as u16;
            let sel = idx == screen.recent_idx;
            let mark = if sel { "▸ " } else { "  " };
            let name = truncate_ellipsis(&entry.name, 20);
            let room = usize::from(field.width).saturating_sub(mark.len() + name.width() + 2);
            let path_text = truncate_start(&entry.path.to_string_lossy(), room);
            let name_style = if sel { accent.add_modifier(bold) } else { ink };
            render_line(
                buf,
                Rect::new(field.x, y, field.width, 1),
                Line::from(vec![
                    Span::styled(mark, accent),
                    Span::styled(name, name_style),
                    Span::styled("  ", muted),
                    Span::styled(path_text, muted),
                ]),
            );
        }
        keys_y = label_y + 1 + max_show as u16 + u16::from(air == 1);
    }

    let keys: Vec<(&str, &str)> = if screen.recent.is_empty() {
        vec![
            ("enter", "open"),
            ("ctrl-o", "browse"),
            ("tab", "demo"),
            ("esc", "leave"),
        ]
    } else {
        vec![
            ("tab", "recent"),
            ("enter", "open"),
            ("ctrl-o", "browse"),
            ("ctrl-d", "demo"),
            ("esc", "leave"),
        ]
    };
    // The gap after the last hint doesn't count.
    let w = keys
        .iter()
        .map(|(k, what)| k.width() + what.width() + 4)
        .sum::<usize>()
        - 3;
    let bar = centered(block, w as u16, 1);
    draw_keys(buf, Rect { y: keys_y, ..bar }, &keys, theme);
    Some(logo_rect)
}

pub fn draw_sides(f: &mut Frame, screen: &SidesScreen, chat: &Chat, theme: &Theme) {
    let area = f.area();
    let buf = f.buffer_mut();
    let Some((top, body, bottom)) = draw_frame(buf, area, theme) else {
        return;
    };
    draw_title(buf, top, "who is who", theme);
    let pick = if screen.people.len() == 2 {
        "swap sides"
    } else {
        "pick the sender"
    };
    draw_keys(
        buf,
        bottom,
        &[
            ("←→", "receiver/sender"),
            ("↑↓", pick),
            ("type", "rename"),
            ("enter", "continue"),
            ("esc", "back"),
        ],
        theme,
    );

    let ink = Style::default().fg(theme.ink);
    let muted = Style::default().fg(theme.muted);
    let bold = ink.add_modifier(Modifier::BOLD);
    let block = centered(body, 70, 14);
    let name = truncate_ellipsis(&chat.name, 40);
    center_line(
        buf,
        block,
        block.y,
        vec![Span::styled(format!("Set the sides for {name}"), bold)],
    );
    let msgs = chat.messages();
    if let (Some(first), Some(last)) = (msgs.first(), msgs.last()) {
        let summary = format!(
            "{} messages, {} to {}",
            msgs.len(),
            first.at.format("%b %Y"),
            last.at.format("%b %Y")
        );
        center_line(buf, block, block.y + 1, vec![Span::styled(summary, muted)]);
    }

    let half = (block.width - 4) / 2;
    for field in [RECEIVER, SENDER] {
        let x = if field == RECEIVER {
            block.x
        } else {
            block.right() - half
        };
        let focused = screen.field == field;
        let label = ["RECEIVER, LEFT", "SENDER, RIGHT"][field];
        let style = if focused {
            Style::default()
                .fg(theme.accent)
                .add_modifier(Modifier::BOLD)
        } else {
            muted
        };
        render_line(
            buf,
            Rect::new(x + 1, block.y + 3, half - 1, 1),
            Line::from(Span::styled(label, style)),
        );
        let boxed = Rect::new(x, block.y + 4, half, 3);
        let border = if focused { theme.accent } else { theme.line };
        draw_box(buf, boxed, Style::default().fg(border));
        let mut spans = vec![Span::styled(
            truncate_start(&screen.name(field), usize::from(half) - 5),
            screen.person(field).map_or(muted, |_| ink),
        )];
        if focused && screen.person(field).is_some() {
            spans.push(Span::styled("█", Style::default().fg(theme.accent)));
        }
        render_line(
            buf,
            Rect::new(x + 2, boxed.y + 1, half - 4, 1),
            Line::from(spans),
        );
    }

    // A few real messages, so it's obvious when the sides are the wrong way round.
    let start = msgs.windows(2).position(|w| w[0].who != w[1].who);
    let start = start.unwrap_or(0).saturating_sub(1);
    let max_w = usize::from(block.width) * 6 / 10;
    for (i, msg) in msgs.iter().skip(start).take(5).enumerate() {
        let y = block.y + 8 + i as u16;
        if y >= block.bottom() {
            break;
        }
        let text = truncate_ellipsis(&crate::app::display_text(msg).replace('\n', " "), max_w);
        let bar = Span::styled("│", Style::default().fg(person_color(theme, msg.who)));
        let row = Rect::new(block.x, y, block.width, 1);
        if screen.me == Some(msg.who) {
            let w = (text.width() as u16 + 2).min(row.width);
            render_line(
                buf,
                Rect::new(row.right() - w, y, w, 1),
                Line::from(vec![Span::styled(text, ink), Span::raw(" "), bar]),
            );
        } else {
            render_line(
                buf,
                row,
                Line::from(vec![bar, Span::raw(" "), Span::styled(text, ink)]),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn press(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn chat(name: &str, people: &[&str]) -> Chat {
        let text: String = people
            .iter()
            .map(|p| format!("18/07/2022, 17:16 - {p}: hello from {p}\n"))
            .collect();
        Chat::new(name.into(), parse(&text, None).unwrap())
    }

    #[test]
    fn reads_every_way_terminals_paste_a_dropped_file() {
        let one = |s: &str| dropped_paths(s);
        let want = vec![PathBuf::from("/x/WhatsApp Chat.txt")];
        assert_eq!(one("'/x/WhatsApp Chat.txt' "), want);
        assert_eq!(one("\"/x/WhatsApp Chat.txt\""), want);
        assert_eq!(one("/x/WhatsApp\\ Chat.txt\n"), want);
        assert_eq!(one("file:///x/WhatsApp%20Chat.txt\r\n"), want);
        assert_eq!(one("/x/WhatsApp Chat.txt"), want);
        assert_eq!(
            one("'/x/a b.txt' /x/c.zip"),
            vec![PathBuf::from("/x/a b.txt"), PathBuf::from("/x/c.zip")]
        );
        assert!(one("  ").is_empty());
    }

    #[test]
    fn dropping_a_real_file_opens_it_and_other_text_stays_in_the_field() {
        let mut s = OpenScreen::default();
        assert_eq!(
            s.paste("Cargo.toml"),
            OpenAction::Load(vec![PathBuf::from("Cargo.toml")])
        );
        let mut s = OpenScreen::default();
        assert_eq!(s.paste("/no/such"), OpenAction::None);
        assert_eq!(s.input, "/no/such");
        s.input.clear();
        assert_eq!(s.key(press(KeyCode::Enter)), OpenAction::None);
        assert!(s.error.is_some());
        assert_eq!(s.key(press(KeyCode::Char('q'))), OpenAction::None);
        assert_eq!(s.input, "q");
    }

    #[test]
    fn export_name_is_the_receiver_and_names_can_be_swapped_and_typed() {
        let mut c = chat("Jeet", &["Jeet", "Arya"]);
        let mut s = SidesScreen::new(&c, None);
        assert_eq!(
            (s.name(RECEIVER), s.name(SENDER)),
            ("Jeet".into(), "Arya".into())
        );

        s.key(press(KeyCode::Left));
        for ch in "JJ".chars() {
            s.key(press(KeyCode::Char(ch)));
        }
        s.key(press(KeyCode::Down));
        assert_eq!(
            (s.name(RECEIVER), s.name(SENDER)),
            ("Arya".into(), "JJ".into())
        );
        s.key(press(KeyCode::Down));
        assert_eq!(s.key(press(KeyCode::Enter)), SidesAction::Done);
        s.apply(&mut c);
        assert_eq!(c.people, ["JJ", "Arya"]);
        assert_eq!(c.me, Some(1));
    }

    #[test]
    fn groups_pick_one_sender_and_reuse_the_last_one() {
        let c = chat("Hostel", &["Aman", "Dev", "Riya"]);
        let mut s = SidesScreen::new(&c, Some("Dev"));
        assert_eq!(s.name(SENDER), "Dev");
        assert_eq!(s.name(RECEIVER), "everyone else (2)");
        s.key(press(KeyCode::Down));
        assert_eq!(s.name(SENDER), "Riya");
        s.key(press(KeyCode::Down));
        assert_eq!(s.name(SENDER), "Aman");
    }

    #[test]
    fn clearing_a_name_keeps_the_original_and_one_person_chats_work() {
        let mut c = chat("Notes", &["Al"]);
        let mut s = SidesScreen::new(&c, None);
        assert_eq!(s.name(RECEIVER), "Al");
        s.key(press(KeyCode::Down));
        assert_eq!(s.name(SENDER), "Al");
        for _ in 0..4 {
            s.key(press(KeyCode::Backspace));
        }
        s.apply(&mut c);
        assert_eq!(c.people, ["Al"]);
        assert_eq!(c.me, Some(0));
    }

    #[test]
    fn clicking_the_drop_area_browses_for_a_file() {
        let theme = Theme::fallback();
        let click = |column, row| MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        };
        for (w, h) in [(80, 20), (120, 40)] {
            let mut open = OpenScreen::default();
            let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
            t.draw(|f| draw_open(f, &mut open, &theme)).unwrap();
            let text = t.backend().to_string();
            for want in [
                "▟████████",
                "Drop your exported chat here",
                "click to browse",
                "Path",
                "leave",
            ] {
                assert!(text.contains(want), "missing {want} at {w}x{h}:\n{text}");
            }
            let (x, y) = (open.zone.x + 5, open.zone.y + 1);
            assert_eq!(open.mouse(click(x, y)), OpenAction::Browse);
            assert_eq!(open.mouse(click(0, 0)), OpenAction::None);
        }
        let ctrl_o = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL);
        assert_eq!(OpenScreen::default().key(ctrl_o), OpenAction::Browse);
    }

    #[test]
    fn both_screens_draw_at_every_size() {
        let theme = Theme::fallback();
        let c = chat("Jeet", &["Jeet", "Arya"]);
        let sides = SidesScreen::new(&c, None);
        let mut open = OpenScreen {
            input: "x".repeat(300),
            error: Some("nope ".repeat(80)),
            ..OpenScreen::default()
        };
        for (w, h) in [(0, 0), (1, 1), (79, 20), (80, 20), (200, 60)] {
            let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
            t.draw(|f| draw_open(f, &mut open, &theme)).unwrap();
            t.draw(|f| draw_sides(f, &sides, &c, &theme)).unwrap();
        }
    }

    #[test]
    fn remembers_recent_paths_and_tab_opens_them() {
        let tmp = std::env::temp_dir().join("tau_test_recent_chats");
        let _ = std::fs::create_dir_all(&tmp);
        let file = tmp.join("recent.json");
        let chat_a = tmp.join("alpha.txt");
        let chat_b = tmp.join("beta.md");
        std::fs::write(&chat_a, "hi").unwrap();
        std::fs::write(&chat_b, "yo").unwrap();

        record_recent_in(&file, &[("Alpha".into(), chat_a.clone())]);
        record_recent_in(&file, &[("Beta".into(), chat_b.clone())]);
        let loaded = load_recent_from(&file);
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded[0].name, "Beta");
        assert_eq!(loaded[1].name, "Alpha");

        let mut open = OpenScreen::with_recent(loaded);
        assert_eq!(open.key(press(KeyCode::Down)), OpenAction::None);
        assert_eq!(open.recent_idx, 1);
        assert_eq!(
            open.key(press(KeyCode::Tab)),
            OpenAction::Load(vec![chat_a.canonicalize().unwrap()])
        );
        assert_eq!(open.key(press(KeyCode::Char('d'))), OpenAction::None);
        assert_eq!(
            open.key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL)),
            OpenAction::Demo
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }
}
