#![forbid(unsafe_code)]

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use anyhow::bail;
use chrono::Datelike;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    Event,
};
use ratatui::crossterm::execute;

use scrollback::app::{Action, App};
use scrollback::backdrop::Backdrop;
use scrollback::dial::{self, Dial, Target};
use scrollback::media::{self, MediaEngine, MediaPlayer, MediaSource};
use scrollback::model::Chat;
use scrollback::onboard::{self, OpenAction, OpenScreen, SidesAction, SidesScreen};
use scrollback::parse::{DateOrder, Parsed};
use scrollback::picker::{self, Picked};
use scrollback::receipt;
use scrollback::song::Player;
use scrollback::stats;
use scrollback::theme::{Theme, ThemeSource};

const PLAYING_POLL: Duration = Duration::from_millis(250);
const MEDIA_POLL: Duration = Duration::from_millis(40);
const PICKER_POLL: Duration = Duration::from_millis(100);
const IDLE_POLL: Duration = Duration::from_secs(1);
const THEME_CHECK_INTERVAL: Duration = Duration::from_secs(1);

const HELP: &str = "\
tau — browse exported WhatsApp chats offline

USAGE:
    tau                 Drop a chat onto the window, or type its path
    tau FILE... [--songs DIR] [--dates dmy|mdy|ymd] [--theme FILE]
    tau --demo [--songs DIR] [--theme FILE]
    tau FILE... --stats | --receipt [--dates dmy|mdy|ymd]
    tau --help | -h
    tau --version | -V

OPTIONS:
    --demo              Open built-in sample chats
    --stats             Print message totals, the longest chat and the longest
                        daily streak for every year, laughs and slang, then exit
    --receipt           Print the friendship as a shop receipt, then exit
    --songs DIR         Directory of songs to play alongside days
    --dates ORDER       Date order for ambiguous dates: dmy, mdy, or ymd
    --bg NAME           Background: clear (default), stars, doodles or sky
    --theme FILE        Path to a Caelestia scheme.json file
    -h, --help          Print this help and exit
    -V, --version       Print version and exit

FILES:
    WhatsApp exports as .zip, .txt, .md or .pdf (PDF needs poppler's pdftotext)

KEYS:
    ←/→ or f/j          Move between chat, year, month, day and messages
    ↑/↓ or k/d          Choose from the open list, or scroll the messages
    PgUp / PgDn         Scroll by page
    Enter / Esc         Close the open list; while reading, Enter opens the
                        nearest photo/sticker/video/voice on screen and Esc
                        closes the picture or stops media audio
    a                   Media wall: photos, videos, stickers, voice, files
    o                   Open another chat (or just drop it on the window)
    s                   Set the receiver (left) and the sender (right)
    i                   All the numbers, who talked, and this day in earlier years
    g                   Jump to the busiest day of the current year
    : or Ctrl-p         Command list: type to filter, Enter runs. Has media,
                        laughs, slang, longest chat and longest streak
    c / v / w / r / x   Heat wall, versus, wrapped, receipt, DNA
    m                   Mixtape: the year's song on a cassette
    z                   Dream mode, which also starts after 3 minutes without a key
    b                   Next background
    p                   Show or hide the pet
    n / N               Next or previous funny moment (7 or more 😂 🤣)
    e                   List funny moments; Tab sorts, y keeps to this year
    Space               Toggle song playback
    Ctrl-o              Browse for a file, on the first screen (or click the box)
    q / Esc / Ctrl-c    Quit
";

#[derive(Debug, PartialEq, Eq)]
enum Cli {
    Help,
    Version,
    Run(Config),
}

#[derive(Debug, PartialEq, Eq)]
struct Config {
    files: Vec<PathBuf>,
    demo: bool,
    stats: bool,
    receipt: bool,
    backdrop: Backdrop,
    songs: Option<PathBuf>,
    dates: Option<DateOrder>,
    theme: Option<PathBuf>,
}

fn parse_date_order(raw: &str) -> anyhow::Result<DateOrder> {
    if raw.eq_ignore_ascii_case("dmy") {
        Ok(DateOrder::Dmy)
    } else if raw.eq_ignore_ascii_case("mdy") {
        Ok(DateOrder::Mdy)
    } else if raw.eq_ignore_ascii_case("ymd") {
        Ok(DateOrder::Ymd)
    } else {
        bail!("invalid --dates value '{raw}': expected dmy, mdy, or ymd");
    }
}

fn parse_args<I>(args: I) -> anyhow::Result<Cli>
where
    I: IntoIterator<Item = OsString>,
{
    use lexopt::prelude::*;

    let mut parser = lexopt::Parser::from_iter(args);
    let mut files = Vec::new();
    let mut demo = false;
    let mut stats = false;
    let mut receipt = false;
    let mut backdrop = Backdrop::default();
    let mut songs = None;
    let mut dates = None;
    let mut theme = None;

    while let Some(arg) = parser.next()? {
        match arg {
            Short('h') | Long("help") => return Ok(Cli::Help),
            Short('V') | Long("version") => return Ok(Cli::Version),
            Long("demo") => demo = true,
            Long("stats") => stats = true,
            Long("receipt") => receipt = true,
            Long("bg") => {
                let name = parser.value()?;
                let found = name.to_str().and_then(Backdrop::from_name);
                backdrop = found.ok_or_else(|| {
                    anyhow::anyhow!("invalid --bg value: expected clear, stars, doodles or sky")
                })?;
            }
            Long("songs") => songs = Some(PathBuf::from(parser.value()?)),
            Long("theme") => theme = Some(PathBuf::from(parser.value()?)),
            Long("dates") => {
                let value = parser.value()?;
                let s = value.into_string().map_err(|_| {
                    anyhow::anyhow!("invalid --dates value: expected dmy, mdy, or ymd")
                })?;
                dates = Some(parse_date_order(&s)?);
            }
            Value(val) => files.push(PathBuf::from(val)),
            _ => return Err(arg.unexpected().into()),
        }
    }

    if demo && !files.is_empty() {
        bail!("--demo cannot be used with file arguments");
    }

    if (stats || receipt) && !demo && files.is_empty() {
        bail!("--stats and --receipt need a chat file or --demo");
    }

    Ok(Cli::Run(Config {
        files,
        demo,
        stats,
        receipt,
        backdrop,
        songs,
        dates,
        theme,
    }))
}

fn date_order_notice(order: DateOrder) -> String {
    let label = match order {
        DateOrder::Dmy => "day/month",
        DateOrder::Mdy => "month/day",
        DateOrder::Ymd => "year/month",
    };
    format!("dates read as {label}, change with --dates")
}

fn load_chats(
    files: &[PathBuf],
    order: Option<DateOrder>,
    stderr: &mut impl Write,
) -> anyhow::Result<(Vec<Chat>, Option<DateOrder>)> {
    load_chats_opt_record(files, order, stderr, true)
}

fn load_chats_opt_record(
    files: &[PathBuf],
    order: Option<DateOrder>,
    stderr: &mut impl Write,
    record: bool,
) -> anyhow::Result<(Vec<Chat>, Option<DateOrder>)> {
    let mut succeeded = Vec::new();
    let res = load_chats_with_media(
        files,
        order,
        stderr,
        scrollback::import::load_with_media,
        record.then_some(&mut succeeded),
    )?;
    if record && !succeeded.is_empty() {
        onboard::record_recent(&succeeded);
    }
    Ok(res)
}

#[cfg(test)]
fn load_chats_with(
    files: &[PathBuf],
    order: Option<DateOrder>,
    stderr: &mut impl Write,
    mut loader: impl FnMut(&Path, Option<DateOrder>) -> anyhow::Result<(String, Parsed)>,
) -> anyhow::Result<(Vec<Chat>, Option<DateOrder>)> {
    load_chats_with_media(
        files,
        order,
        stderr,
        |p, o| loader(p, o).map(|(n, parsed)| (n, parsed, MediaSource::None)),
        None,
    )
}

fn load_chats_with_media(
    files: &[PathBuf],
    order: Option<DateOrder>,
    stderr: &mut impl Write,
    mut loader: impl FnMut(&Path, Option<DateOrder>) -> anyhow::Result<(String, Parsed, MediaSource)>,
    mut succeeded: Option<&mut Vec<(String, PathBuf)>>,
) -> anyhow::Result<(Vec<Chat>, Option<DateOrder>)> {
    let mut chats = Vec::new();
    let mut guessed = None;

    for path in files {
        match loader(path, order) {
            Ok((name, parsed, media)) => {
                if guessed.is_none() && parsed.order_guessed {
                    guessed = Some(parsed.order);
                }
                if let Some(list) = succeeded.as_deref_mut() {
                    list.push((name.clone(), path.clone()));
                }
                chats.push(Chat::with_media(name, parsed, media));
            }
            Err(err) => {
                let _ = writeln!(stderr, "{}: {err:#}", path.display());
            }
        }
    }

    if chats.is_empty() {
        bail!("no chats loaded");
    }

    Ok((chats, guessed))
}

enum Screen {
    Open(OpenScreen),
    /// Naming the first waiting chat, or the one being read if none is waiting.
    Sides(SidesScreen),
    Read,
}

type LoadResult = Result<(Vec<Chat>, Option<DateOrder>, String), String>;

struct Session {
    app: App,
    screen: Screen,
    dial: Dial,
    /// Chats that are loaded but whose sides haven't been set yet.
    waiting: VecDeque<Chat>,
    /// Where the chats of the current batch start in `app.chats`.
    first_new: usize,
    last_sender: Option<String>,
    dates: Option<DateOrder>,
    /// True when the current `Screen::Sides` is setting up a newly loaded chat (not editing an existing one).
    setting_up_new_chat: bool,
}

impl Session {
    fn new(dates: Option<DateOrder>) -> Self {
        Self {
            app: App::new(Vec::new()),
            screen: Screen::Open(OpenScreen::with_recent(onboard::load_recent())),
            dial: Dial::opening(),
            waiting: VecDeque::new(),
            first_new: 0,
            last_sender: None,
            dates,
            setting_up_new_chat: false,
        }
    }

    fn add(&mut self, chats: Vec<Chat>, guessed: Option<DateOrder>) {
        if matches!(self.dial.phase, dial::Phase::FoldBack { .. }) {
            self.dial.enter_idle();
        }
        self.first_new = self.app.chats.len();
        self.waiting = chats.into();
        self.app.notice = guessed.map(date_order_notice);
        self.setting_up_new_chat = !self.waiting.is_empty();
        self.next_waiting();
    }

    fn next_waiting(&mut self) {
        self.screen = match self.waiting.front() {
            Some(chat) => Screen::Sides(SidesScreen::new(chat, self.last_sender.as_deref())),
            None => {
                self.app.select_chat(self.first_new);
                Screen::Read
            }
        };
    }

    fn add_demo(&mut self) {
        let mut chats = scrollback::sample::sample();
        self.first_new = self.app.chats.len();
        for chat in &mut chats {
            chat.me = Some(0);
        }
        self.app.chats.append(&mut chats);
        self.setting_up_new_chat = false;
        self.next_waiting();
    }

    fn add_demo_with_dial(&mut self) {
        let mut chats = scrollback::sample::sample();
        self.first_new = self.app.chats.len();
        for chat in &mut chats {
            chat.me = Some(0);
        }
        let summary = dial::chat_summary(&chats);
        self.app.chats.append(&mut chats);
        self.setting_up_new_chat = false;
        self.next_waiting();
        self.dial.start_drop(Target::Read, Some(summary));
    }

    fn apply_loaded(&mut self, chats: Vec<Chat>, guessed: Option<DateOrder>, skipped: String) {
        let summary = dial::chat_summary(&chats);
        self.add(chats, guessed);
        if !skipped.is_empty() {
            self.app.notice = Some(format!("skipped {}", skipped.trim().replace('\n', ", ")));
        }
        let _ = self.dial.set_loaded(summary.0, summary.1);
    }

    fn fail_load(&mut self, error: String) {
        let mut open = OpenScreen::with_recent(onboard::load_recent());
        open.error = Some(error.trim().to_string());
        self.screen = Screen::Open(open);
        self.dial.start_foldback();
    }

    #[cfg(test)]
    fn load(&mut self, paths: &[PathBuf]) {
        let mut errors = Vec::new();
        match load_chats(paths, self.dates, &mut errors) {
            Ok((chats, guessed)) => {
                let skipped = String::from_utf8_lossy(&errors).into_owned();
                self.apply_loaded(chats, guessed, skipped);
            }
            Err(_) => {
                let text = String::from_utf8_lossy(&errors).into_owned();
                self.fail_load(text);
            }
        }
    }

    /// Leaves the current screen for the chat, or for the first screen if there is no chat.
    fn back(&mut self) {
        // Stopping partway through several new chats keeps the ones already set up.
        if !self.waiting.is_empty() && self.first_new < self.app.chats.len() {
            self.app.select_chat(self.first_new);
        }
        self.waiting.clear();
        self.setting_up_new_chat = false;
        self.screen = if self.app.chats.is_empty() {
            self.dial.enter_waiting();
            Screen::Open(OpenScreen::with_recent(onboard::load_recent()))
        } else {
            self.dial.enter_idle();
            Screen::Read
        };
    }

    fn finish_sides(&mut self) {
        let Screen::Sides(sides) = &self.screen else {
            return;
        };
        let fresh = self.waiting.pop_front();
        let is_fresh = fresh.is_some();
        self.app.chats.extend(fresh);
        let index = if is_fresh {
            self.app.chats.len() - 1
        } else {
            self.app.chat
        };
        if let Some(chat) = self.app.chats.get_mut(index) {
            sides.apply(chat);
            if let Some(name) = chat.me.and_then(|i| chat.people.get(usize::from(i))) {
                self.last_sender = Some(name.clone());
            }
        }
        if is_fresh {
            let was_new_chat = self.setting_up_new_chat && self.waiting.is_empty();
            self.next_waiting();
            if was_new_chat {
                self.setting_up_new_chat = false;
                self.dial.start_widen(Target::Read);
            }
        } else {
            self.screen = Screen::Read;
        }
    }

    /// Takes what came back from the file window, as the paths to load.
    fn picked(&mut self, picked: Picked) -> Step {
        // Whatever was picked no longer matters once the first screen is gone.
        let Screen::Open(open) = &mut self.screen else {
            return Step::Continue;
        };
        open.browsing = false;
        match picked {
            Picked::Files(paths) => {
                open.error = None;
                open.loading = true;
                Step::Load(paths)
            }
            Picked::Nothing => Step::Continue,
            Picked::Unavailable => {
                let text = "couldn't open a file window here, type the path instead";
                open.error = Some(text.into());
                Step::Continue
            }
        }
    }

    fn draw(
        &mut self,
        frame: &mut ratatui::Frame,
        theme: &Theme,
        player: &Player,
        media: &mut MediaEngine,
    ) {
        if self.dial.is_widening() {
            let area = frame.area();
            match &mut self.screen {
                Screen::Open(open) => {
                    self.dial.draw_open(frame.buffer_mut(), area, open, theme);
                }
                Screen::Sides(sides) => {
                    let chat = self.waiting.front();
                    if let Some(chat) = chat.or_else(|| self.app.chats.get(self.app.chat)) {
                        onboard::draw_sides(frame, sides, chat, theme);
                    }
                    self.dial.mask_widen(frame.buffer_mut(), area, theme);
                }
                Screen::Read => {
                    let song = player.view(self.app.date.year());
                    // Hide pending images during widening so no stale sixel pixels bleed through.
                    scrollback::ui::draw_with_media(
                        frame,
                        &mut self.app,
                        theme,
                        song.as_ref(),
                        None,
                    );
                    self.dial.mask_widen(frame.buffer_mut(), area, theme);
                }
            }
            return;
        }
        if self.dial.is_transitioning() {
            let area = frame.area();
            let mut open = match &mut self.screen {
                Screen::Open(open) => {
                    self.dial.draw_open(frame.buffer_mut(), area, open, theme);
                    return;
                }
                _ => OpenScreen::default(),
            };
            self.dial
                .draw_open(frame.buffer_mut(), area, &mut open, theme);
            return;
        }
        match &mut self.screen {
            Screen::Open(open) => {
                let area = frame.area();
                self.dial.draw_open(frame.buffer_mut(), area, open, theme);
            }
            Screen::Sides(sides) => {
                let chat = self.waiting.front();
                if let Some(chat) = chat.or_else(|| self.app.chats.get(self.app.chat)) {
                    onboard::draw_sides(frame, sides, chat, theme);
                }
            }
            Screen::Read => {
                let song = player.view(self.app.date.year());
                scrollback::ui::draw_with_media(
                    frame,
                    &mut self.app,
                    theme,
                    song.as_ref(),
                    Some(media),
                );
            }
        }
    }

    /// Handles a key or a dropped file.
    fn handle(&mut self, event: Event) -> Step {
        if let Event::Key(k) = &event
            && k.kind != ratatui::crossterm::event::KeyEventKind::Release
            && k.modifiers
                .contains(ratatui::crossterm::event::KeyModifiers::CONTROL)
            && matches!(
                k.code,
                ratatui::crossterm::event::KeyCode::Char('c')
                    | ratatui::crossterm::event::KeyCode::Char('C')
            )
        {
            return Step::Quit;
        }
        if matches!(event, Event::Resize(..)) {
            self.app.on_resize();
            return Step::Continue;
        }
        let user_input = matches!(
            event,
            Event::Key(ref k) if k.kind != ratatui::crossterm::event::KeyEventKind::Release
        ) || matches!(event, Event::Paste(_) | Event::Mouse(_));
        if user_input {
            self.dial.wake();
            // Any key, paste, or click during opening or foldback finishes it AND is still handled.
            // Widening into Read also ends immediately so the user's key acts on the chat right away.
            if self.dial.is_opening() {
                self.dial.finish_opening();
            } else if matches!(self.dial.phase, dial::Phase::FoldBack { .. }) {
                self.dial.enter_waiting();
            } else if self.dial.is_widening() && self.dial.widen_target() == Some(Target::Read) {
                let _ = self.dial.skip();
            } else if self.dial.is_transitioning() {
                if matches!(event, Event::Key(_)) {
                    let _ = self.dial.skip();
                    return Step::Continue;
                }
                return Step::Continue;
            }
        }
        let open_action = match (&mut self.screen, event) {
            (Screen::Open(open), Event::Key(k)) => open.key(k),
            (Screen::Open(open), Event::Paste(text)) => open.paste(&text),
            (Screen::Open(open), Event::Mouse(m)) => open.mouse(m),
            (Screen::Sides(sides), Event::Key(k)) => {
                match sides.key(k) {
                    SidesAction::None => {}
                    SidesAction::Quit => return Step::Quit,
                    SidesAction::Back => self.back(),
                    SidesAction::Done => self.finish_sides(),
                }
                return Step::Continue;
            }
            (Screen::Read, Event::Key(k)) => {
                match self.app.key(k) {
                    Action::None => {}
                    Action::Quit => return Step::Quit,
                    Action::ToggleSong => return Step::ToggleSong,
                    Action::Open => {
                        self.dial.enter_waiting();
                        self.screen = Screen::Open(OpenScreen::with_recent(onboard::load_recent()));
                    }
                    Action::Sides => {
                        if let Some(chat) = self.app.chats.get(self.app.chat) {
                            self.setting_up_new_chat = false;
                            self.screen = Screen::Sides(SidesScreen::new(chat, None));
                        }
                    }
                    Action::PlayMedia {
                        msg_index,
                        audio_only,
                    } => {
                        return Step::PlayMedia {
                            msg_index,
                            audio_only,
                        };
                    }
                    Action::StopMediaAudio => return Step::StopMediaAudio,
                }
                return Step::Continue;
            }
            // Dropping another export while reading opens it.
            (Screen::Read, Event::Paste(text)) => {
                let mut open = OpenScreen::default();
                let action = open.paste(&text);
                if matches!(action, OpenAction::Load(_)) {
                    self.app.wake();
                    self.dial.enter_waiting();
                    self.screen = Screen::Open(open);
                }
                action
            }
            _ => return Step::Continue,
        };
        match open_action {
            OpenAction::None => Step::Continue,
            OpenAction::Quit => Step::Quit,
            OpenAction::Leave if self.app.chats.is_empty() => Step::Quit,
            OpenAction::Leave => {
                self.back();
                Step::Continue
            }
            OpenAction::Demo => {
                self.add_demo_with_dial();
                Step::Continue
            }
            OpenAction::Browse => {
                if let Screen::Open(open) = &mut self.screen {
                    open.browsing = true;
                    open.error = None;
                }
                Step::Browse
            }
            OpenAction::Load(paths) => {
                if let Screen::Open(open) = &mut self.screen {
                    open.loading = true;
                }
                Step::Load(paths)
            }
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum Step {
    Continue,
    Quit,
    ToggleSong,
    PlayMedia {
        msg_index: usize,
        audio_only: bool,
    },
    StopMediaAudio,
    /// Open the system's file window.
    Browse,
    Load(Vec<PathBuf>),
}

fn run_loop(
    terminal: &mut ratatui::DefaultTerminal,
    session: &mut Session,
    theme_source: &mut ThemeSource,
    player: &mut Player,
    media: &mut MediaEngine,
    media_player: &mut MediaPlayer,
) -> anyhow::Result<()> {
    let mut dirty = true;
    let mut last_theme_check = Instant::now();
    let mut last_frame = Instant::now();
    let mut song_year = None;
    let mut picker: Option<Receiver<Picked>> = None;
    let mut loader: Option<Receiver<LoadResult>> = None;
    let mut mouse = false;
    let mut prev_visual_state: Option<(bool, bool, bool, bool, bool, usize, chrono::NaiveDate)> =
        None;

    loop {
        let reading = matches!(session.screen, Screen::Read) && !session.dial.is_transitioning();
        if reading && song_year != Some(session.app.date.year()) {
            let year = session.app.date.year();
            song_year = Some(year);
            player.year_changed(year);
        }

        // Only the first screen takes clicks; elsewhere the mouse still selects text.
        let wants_mouse =
            matches!(session.screen, Screen::Open(_)) && !session.dial.is_transitioning();
        if wants_mouse != mouse {
            mouse = wants_mouse;
            if mouse {
                execute!(io::stdout(), EnableMouseCapture)?;
            } else {
                execute!(io::stdout(), DisableMouseCapture)?;
            }
        }

        if dirty {
            // Clear terminal when leaving/entering overlays, views, fullscreen, dream, transition,
            // or day while image protocol is active so foot leaves no stale sixel pixels.
            if media.enabled() {
                let (dream, full, view, chat, date) = session.app.visual_state_key();
                let trans = session.app.is_transitioning() || session.dial.is_widening();
                let state = (reading, dream, full, view, trans, chat, date);
                if prev_visual_state.is_some_and(|prev| prev != state) {
                    let _ = terminal.clear();
                }
                prev_visual_state = Some(state);
            }
            terminal.draw(|f| session.draw(f, theme_source.current(), player, media))?;
            dirty = false;
        }

        session.app.playing = player.is_playing();
        session.app.media_audio_playing = media_player.is_playing_audio();
        let app_pace = session.app.pace().filter(|_| reading);
        let dial_pace = session.dial.pace().filter(|_| !reading);
        let pace = match (app_pace, dial_pace) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        };
        let base_poll = if let Some(pace) = pace {
            pace
        } else if media.has_pending() {
            MEDIA_POLL
        } else if picker.is_some() || loader.is_some() {
            PICKER_POLL
        } else if player.is_playing() || media_player.is_playing_audio() {
            PLAYING_POLL
        } else {
            IDLE_POLL
        };
        if pace.is_none() {
            last_frame = Instant::now();
        }
        let timeout =
            base_poll.min(THEME_CHECK_INTERVAL.saturating_sub(last_theme_check.elapsed()));
        let mut step = Step::Continue;
        if event::poll(timeout)? {
            dirty = true;
            let ev = event::read()?;
            if media.enabled() && matches!(ev, Event::Resize(..)) {
                let _ = terminal.clear();
            }
            step = session.handle(ev);
        } else if let Some(rx) = &picker {
            let picked = match rx.try_recv() {
                Ok(picked) => Some(picked),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Picked::Unavailable),
            };
            if let Some(picked) = picked {
                picker = None;
                dirty = true;
                step = session.picked(picked);
            }
        }
        if let Some(rx) = &loader {
            let res = match rx.try_recv() {
                Ok(res) => Some(res),
                Err(TryRecvError::Empty) => None,
                Err(TryRecvError::Disconnected) => Some(Err("failed to read the chat".into())),
            };
            if let Some(res) = res {
                loader = None;
                dirty = true;
                match res {
                    Ok((chats, guessed, skipped)) => {
                        session.apply_loaded(chats, guessed, skipped);
                    }
                    Err(err_text) => {
                        session.fail_load(err_text);
                    }
                }
            }
        }
        match step {
            Step::Continue => {}
            Step::Quit => break,
            Step::ToggleSong => player.toggle(session.app.date.year()),
            Step::PlayMedia {
                msg_index,
                audio_only,
            } => {
                if player.is_playing() {
                    player.toggle(session.app.date.year());
                }
                let entry = session.app.chats.get(session.app.chat).and_then(|chat| {
                    let msg = chat.messages().get(msg_index)?;
                    let mref = media::parse_ref(msg)?;
                    chat.media.resolve(mref.name?)
                });
                match entry {
                    Some(entry) => {
                        if let Err(err) = media_player.play_for(&entry, msg_index, audio_only) {
                            session.app.notice = Some(err.into());
                            session.app.voice = None;
                        } else {
                            session.app.voice = media_player.active_voice();
                        }
                    }
                    None => session.app.notice = Some("not in this export".into()),
                }
                dirty = true;
            }
            Step::StopMediaAudio => {
                media_player.stop();
                session.app.media_audio_playing = false;
                session.app.voice = None;
                dirty = true;
            }
            Step::Browse => {
                if picker.is_none() {
                    picker = Some(picker::open());
                }
            }
            Step::Load(paths) => {
                // Ignore a second load while one is already running.
                if loader.is_none() {
                    let dates = session.dates;
                    let (tx, rx) = std::sync::mpsc::channel();
                    std::thread::spawn(move || {
                        let mut errors = Vec::new();
                        let res = match load_chats(&paths, dates, &mut errors) {
                            Ok((chats, guessed)) => Ok((
                                chats,
                                guessed,
                                String::from_utf8_lossy(&errors).into_owned(),
                            )),
                            Err(_) => Err(String::from_utf8_lossy(&errors).into_owned()),
                        };
                        let _ = tx.send(res);
                    });
                    loader = Some(rx);
                    session.dial.start_drop(Target::Sides, None);
                    dirty = true;
                }
            }
        }
        if pace.is_some() {
            let elapsed = last_frame.elapsed();
            last_frame = Instant::now();
            if dial_pace.is_some() {
                session.dial.tick(elapsed);
            }
            if app_pace.is_some() {
                session.app.tick(elapsed);
            }
            dirty = true;
        }

        if media.take_ready() {
            dirty = true;
        }
        if media_player.poll() {
            session.app.media_audio_playing = false;
            session.app.voice = None;
            dirty = true;
        } else if media_player.take_position_changed() {
            session.app.voice = media_player.active_voice();
            dirty = true;
        }
        if player.tick() {
            dirty = true;
        }

        if last_theme_check.elapsed() >= THEME_CHECK_INTERVAL {
            last_theme_check = Instant::now();
            if reading && session.app.second() {
                dirty = true;
            }
            if !reading && session.dial.second() {
                dirty = true;
            }
            if theme_source.refresh() {
                dirty = true;
            }
        }
    }

    Ok(())
}

/// Prints the numbers or the receipt, or both, instead of opening the window.
fn print_reports(config: &Config) -> anyhow::Result<()> {
    let chats = if config.demo {
        scrollback::sample::sample()
    } else {
        let mut stderr = io::stderr().lock();
        let (chats, guessed) =
            load_chats_opt_record(&config.files, config.dates, &mut stderr, false)?;
        if let Some(order) = guessed {
            let _ = writeln!(stderr, "{}", date_order_notice(order));
        }
        chats
    };
    let mut reports = Vec::new();
    for chat in &chats {
        reports.extend(config.stats.then(|| stats::report(chat)));
        reports.extend(config.receipt.then(|| receipt::text(chat)));
    }
    let _ = io::stdout().write_all(reports.join("\n").as_bytes());
    Ok(())
}

fn run() -> anyhow::Result<()> {
    match parse_args(std::env::args_os())? {
        Cli::Help => {
            let _ = io::stdout().write_all(HELP.as_bytes());
            Ok(())
        }
        Cli::Version => {
            let _ = writeln!(io::stdout(), "tau {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Cli::Run(config) if config.stats || config.receipt => print_reports(&config),
        Cli::Run(config) => {
            let mut session = Session::new(config.dates);
            if config.demo {
                session.add_demo();
                session.dial.enter_idle();
            } else if !config.files.is_empty() {
                let (chats, guessed) =
                    load_chats(&config.files, config.dates, &mut io::stderr().lock())?;
                session.add(chats, guessed);
                session.dial.enter_idle();
            }
            if !io::stdout().is_terminal() {
                bail!("tau needs a terminal to run in, see tau --help");
            }

            let mut player = Player::new(config.songs);
            let mut theme_source = ThemeSource::new(config.theme);
            session.app.truecolor = theme_source.truecolor();
            session.app.set_backdrop(config.backdrop);
            let mut terminal = ratatui::init();
            let hook = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                let _ = execute!(io::stdout(), DisableMouseCapture);
                hook(info);
            }));
            // Query graphics protocol once after entering the alternate screen and before reading events.
            let mut media = MediaEngine::from_terminal();
            let mut media_player = MediaPlayer::new();
            session.app.images_enabled = media.enabled();
            // Bracketed paste delivers a dropped file's path in one piece.
            let _ = execute!(io::stdout(), EnableBracketedPaste);
            let result = run_loop(
                &mut terminal,
                &mut session,
                &mut theme_source,
                &mut player,
                &mut media,
                &mut media_player,
            );
            let _ = execute!(io::stdout(), DisableMouseCapture, DisableBracketedPaste);
            media_player.stop();
            ratatui::restore();
            player.stop();
            result
        }
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            let _ = writeln!(io::stderr(), "{err:#}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    fn args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    fn empty_parsed(order: DateOrder, order_guessed: bool) -> Parsed {
        Parsed {
            people: Vec::new(),
            messages: Vec::new(),
            order,
            order_guessed,
        }
    }

    #[test]
    fn no_args_starts_on_the_open_screen() {
        assert!(matches!(
            parse_args(args(&["tau"])).unwrap(),
            Cli::Run(Config { files, demo: false, .. }) if files.is_empty()
        ));
        assert!(matches!(Session::new(None).screen, Screen::Open(_)));
    }

    fn press(code: KeyCode) -> Event {
        Event::Key(KeyEvent::new(code, KeyModifiers::NONE))
    }

    fn two_person_chat(name: &str) -> Chat {
        let text = format!("18/07/2022, 17:16 - {name}: hi\n18/07/2022, 17:17 - Me: yo\n");
        Chat::new(name.into(), scrollback::parse::parse(&text, None).unwrap())
    }

    #[test]
    fn each_new_chat_asks_for_sides_then_opens() {
        let mut s = Session::new(None);
        s.add(vec![two_person_chat("Asha"), two_person_chat("Ravi")], None);
        assert!(matches!(s.screen, Screen::Sides(_)));
        s.handle(press(KeyCode::Enter));
        assert!(matches!(s.screen, Screen::Sides(_)));
        s.handle(press(KeyCode::Enter));
        assert!(matches!(s.screen, Screen::Read));
        assert_eq!(s.app.chats.len(), 2);
        assert_eq!(s.app.chat, 0);
        assert!(s.app.chats.iter().all(|c| c.me == Some(1)));

        // Swap sides later on, without adding a chat.
        s.handle(press(KeyCode::Char('s')));
        s.handle(press(KeyCode::Down));
        s.handle(press(KeyCode::Enter));
        assert_eq!(s.app.chats[0].me, Some(0));
        assert_eq!(s.app.chats.len(), 2);
    }

    #[test]
    fn a_bad_file_explains_itself_and_esc_backs_out() {
        let mut s = Session::new(None);
        s.load(&[PathBuf::from("/nonexistent/chat.txt")]);
        let Screen::Open(open) = &s.screen else {
            panic!("expected the open screen");
        };
        assert!(
            open.error
                .as_ref()
                .unwrap()
                .contains("/nonexistent/chat.txt")
        );

        s.add(vec![two_person_chat("Asha")], None);
        assert_eq!(s.handle(press(KeyCode::Esc)), Step::Continue);
        assert!(matches!(s.screen, Screen::Open(_)));
        assert_eq!(s.handle(press(KeyCode::Esc)), Step::Quit);
    }

    #[test]
    fn help_flags() {
        assert_eq!(parse_args(args(&["tau", "--help"])).unwrap(), Cli::Help);
        assert_eq!(parse_args(args(&["tau", "-h"])).unwrap(), Cli::Help);
    }

    #[test]
    fn version_flags() {
        assert_eq!(
            parse_args(args(&["tau", "--version"])).unwrap(),
            Cli::Version
        );
        assert_eq!(parse_args(args(&["tau", "-V"])).unwrap(), Cli::Version);
    }

    #[test]
    fn demo_with_optional_flags() {
        let cli = parse_args(args(&[
            "scrollback",
            "--demo",
            "--songs",
            "/music",
            "--theme",
            "/tmp/scheme.json",
        ]))
        .unwrap();
        assert_eq!(
            cli,
            Cli::Run(Config {
                files: Vec::new(),
                demo: true,
                stats: false,
                receipt: false,
                backdrop: Backdrop::Clear,
                songs: Some(PathBuf::from("/music")),
                dates: None,
                theme: Some(PathBuf::from("/tmp/scheme.json")),
            })
        );
    }

    #[test]
    fn stats_needs_something_to_read() {
        assert!(parse_args(args(&["tau", "--stats"])).is_err());
        assert!(parse_args(args(&["tau", "--receipt"])).is_err());
        for ok in [["tau", "--stats", "--demo"], ["tau", "a.txt", "--stats"]] {
            let cli = parse_args(args(&ok)).unwrap();
            assert!(matches!(cli, Cli::Run(Config { stats: true, .. })));
        }
    }

    #[test]
    fn a_picked_file_loads_and_a_closed_window_changes_nothing() {
        let mut s = Session::new(None);
        let ctrl_o = KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL);
        assert_eq!(s.handle(Event::Key(ctrl_o)), Step::Browse);
        assert_eq!(s.picked(Picked::Nothing), Step::Continue);
        let paths = vec![PathBuf::from("a.txt")];
        assert_eq!(s.picked(Picked::Files(paths.clone())), Step::Load(paths));
        s.picked(Picked::Unavailable);
        assert!(matches!(&s.screen, Screen::Open(o) if o.error.is_some() && !o.browsing));
    }

    #[test]
    fn demo_rejects_files() {
        let err = parse_args(args(&["scrollback", "--demo", "chat.txt"])).unwrap_err();
        assert!(err.to_string().contains("--demo"));
    }

    #[test]
    fn files_and_case_insensitive_dates() {
        let cli = parse_args(args(&[
            "scrollback",
            "a.txt",
            "b.zip",
            "--dates",
            "MDY",
            "--songs",
            "tracks",
        ]))
        .unwrap();
        assert_eq!(
            cli,
            Cli::Run(Config {
                files: vec![PathBuf::from("a.txt"), PathBuf::from("b.zip")],
                demo: false,
                stats: false,
                receipt: false,
                backdrop: Backdrop::Clear,
                songs: Some(PathBuf::from("tracks")),
                dates: Some(DateOrder::Mdy),
                theme: None,
            })
        );

        let dmy = parse_args(args(&["scrollback", "a.txt", "--dates", "dmy"])).unwrap();
        let ymd = parse_args(args(&["scrollback", "a.txt", "--dates", "YmD"])).unwrap();
        match (dmy, ymd) {
            (Cli::Run(c1), Cli::Run(c2)) => {
                assert_eq!(c1.dates, Some(DateOrder::Dmy));
                assert_eq!(c2.dates, Some(DateOrder::Ymd));
            }
            _ => panic!("expected Run"),
        }
    }

    #[test]
    fn invalid_dates_errors() {
        let err = parse_args(args(&["scrollback", "a.txt", "--dates", "xyz"])).unwrap_err();
        assert!(err.to_string().contains("xyz"));
        assert!(err.to_string().contains("dmy"));
    }

    #[test]
    fn background_flag() {
        let cli = parse_args(args(&["tau", "--bg", "Sky"])).unwrap();
        assert!(matches!(cli, Cli::Run(c) if c.backdrop == Backdrop::Sky));
        assert!(parse_args(args(&["tau", "--bg", "beach"])).is_err());
    }

    #[test]
    fn unknown_flag_errors() {
        assert!(parse_args(args(&["scrollback", "--nope"])).is_err());
    }

    #[test]
    fn missing_flags_value_errors() {
        assert!(parse_args(args(&["scrollback", "--dates"])).is_err());
        assert!(parse_args(args(&["scrollback", "--songs"])).is_err());
        assert!(parse_args(args(&["scrollback", "--theme"])).is_err());
    }

    #[test]
    fn date_order_notice_text() {
        assert_eq!(
            date_order_notice(DateOrder::Dmy),
            "dates read as day/month, change with --dates"
        );
        assert_eq!(
            date_order_notice(DateOrder::Mdy),
            "dates read as month/day, change with --dates"
        );
        assert_eq!(
            date_order_notice(DateOrder::Ymd),
            "dates read as year/month, change with --dates"
        );
    }

    #[test]
    fn load_chats_reports_missing_and_fails_when_none_load() {
        let mut stderr = Vec::new();
        let files = vec![PathBuf::from("/nonexistent/scrollback-missing-export.txt")];
        let err = load_chats(&files, None, &mut stderr).unwrap_err();
        assert!(err.to_string().contains("no chats loaded"));
        let msg = String::from_utf8(stderr).unwrap();
        assert!(msg.contains("/nonexistent/scrollback-missing-export.txt:"));
    }

    #[test]
    fn load_chats_keeps_going_after_failure_and_tracks_guess() {
        let mut stderr = Vec::new();
        let files = vec![
            PathBuf::from("bad.txt"),
            PathBuf::from("good_exact.txt"),
            PathBuf::from("good_guessed.txt"),
        ];
        let (chats, guessed) = load_chats_with(&files, None, &mut stderr, |path, _| {
            if path == Path::new("bad.txt") {
                bail!("corrupt archive");
            } else if path == Path::new("good_exact.txt") {
                Ok(("exact".to_string(), empty_parsed(DateOrder::Mdy, false)))
            } else {
                Ok(("guessed".to_string(), empty_parsed(DateOrder::Dmy, true)))
            }
        })
        .unwrap();

        assert_eq!(chats.len(), 2);
        assert_eq!(chats[0].name, "exact");
        assert_eq!(chats[1].name, "guessed");
        assert_eq!(guessed, Some(DateOrder::Dmy));
        assert_eq!(
            String::from_utf8(stderr).unwrap(),
            "bad.txt: corrupt archive\n"
        );
    }

    #[test]
    fn load_chats_no_guess_when_all_certain() {
        let mut stderr = Vec::new();
        let files = vec![PathBuf::from("certain.txt")];
        let (chats, guessed) = load_chats_with(&files, None, &mut stderr, |_, _| {
            Ok(("certain".to_string(), empty_parsed(DateOrder::Ymd, false)))
        })
        .unwrap();

        assert_eq!(chats.len(), 1);
        assert_eq!(guessed, None);
        assert!(stderr.is_empty());
    }

    #[test]
    fn opening_ends_on_input_and_preserves_key_and_paste() {
        let mut s = Session::new(None);
        assert!(s.dial.is_opening());
        s.dial.tick(Duration::from_millis(500));
        let step = s.handle(Event::Key(KeyEvent::new(
            KeyCode::Char('a'),
            KeyModifiers::NONE,
        )));
        assert_eq!(step, Step::Continue);
        assert!(s.dial.is_waiting());
        assert!(matches!(&s.screen, Screen::Open(o) if o.input == "a"));

        let mut s2 = Session::new(None);
        assert!(s2.dial.is_opening());
        let step = s2.handle(Event::Paste("Cargo.toml".into()));
        assert_eq!(step, Step::Load(vec![PathBuf::from("Cargo.toml")]));
        assert!(s2.dial.is_waiting());
    }

    #[test]
    fn open_from_read_skips_opening_and_sides_finish_widens_only() {
        let mut s = Session::new(None);
        s.add_demo();
        s.dial.enter_idle();
        assert!(matches!(s.screen, Screen::Read));

        assert_eq!(
            s.handle(Event::Key(KeyEvent::new(
                KeyCode::Char('o'),
                KeyModifiers::NONE
            ))),
            Step::Continue
        );
        assert!(matches!(s.screen, Screen::Open(_)));
        assert!(s.dial.is_waiting());

        let demo = scrollback::sample::sample();
        s.dial.start_drop(Target::Sides, None);
        s.apply_loaded(demo, None, String::new());
        assert!(matches!(s.screen, Screen::Sides(_)));
        while !s.waiting.is_empty() {
            s.finish_sides();
        }
        assert!(matches!(s.screen, Screen::Read));
        assert!(s.dial.is_widening());
        assert_eq!(s.dial.widen_target(), Some(Target::Read));
    }

    #[test]
    fn load_failure_folds_back_with_error_text() {
        let mut s = Session::new(None);
        s.dial.start_drop(Target::Sides, None);
        s.fail_load("bad.txt: corrupt archive\n".into());
        assert!(matches!(
            &s.screen,
            Screen::Open(o) if o.error.as_deref() == Some("bad.txt: corrupt archive")
        ));
        assert!(matches!(s.dial.phase, dial::Phase::FoldBack { .. }));
    }
}
