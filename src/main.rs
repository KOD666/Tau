#![forbid(unsafe_code)]

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use anyhow::bail;
use chrono::Datelike;
use ratatui::crossterm::event::{self, Event, KeyEventKind};

use scrollback::app::{Action, App};
use scrollback::model::Chat;
use scrollback::parse::{DateOrder, Parsed};
use scrollback::song::Player;
use scrollback::theme::ThemeSource;

const PLAYING_POLL: Duration = Duration::from_millis(250);
const IDLE_POLL: Duration = Duration::from_secs(1);
const THEME_CHECK_INTERVAL: Duration = Duration::from_secs(1);

const HELP: &str = "\
scrollback — browse exported WhatsApp chats offline

USAGE:
    scrollback FILE... [--songs DIR] [--dates dmy|mdy|ymd] [--theme FILE]
    scrollback --demo [--songs DIR] [--theme FILE]
    scrollback --help | -h
    scrollback --version | -V

OPTIONS:
    --demo              Open built-in sample chats
    --songs DIR         Directory of songs to play alongside days
    --dates ORDER       Date order for ambiguous dates: dmy, mdy, or ymd
    --theme FILE        Path to a Caelestia scheme.json file
    -h, --help          Print this help and exit
    -V, --version       Print version and exit

KEYS:
    ←/→ or h/l          Switch column
    ↑/↓ or k/j          Move selection or scroll preview
    PgUp / PgDn         Scroll preview by page
    g                   Jump to the busiest day of the current year
    Space               Toggle song playback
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
    let mut songs = None;
    let mut dates = None;
    let mut theme = None;

    while let Some(arg) = parser.next()? {
        match arg {
            Short('h') | Long("help") => return Ok(Cli::Help),
            Short('V') | Long("version") => return Ok(Cli::Version),
            Long("demo") => demo = true,
            Long("songs") => songs = Some(PathBuf::from(parser.value()?)),
            Long("theme") => theme = Some(PathBuf::from(parser.value()?)),
            Long("dates") => {
                let value = parser.value()?;
                let s = value
                    .into_string()
                    .map_err(|_| anyhow::anyhow!("invalid --dates value: expected dmy, mdy, or ymd"))?;
                dates = Some(parse_date_order(&s)?);
            }
            Value(val) => files.push(PathBuf::from(val)),
            _ => return Err(arg.unexpected().into()),
        }
    }

    if demo && !files.is_empty() {
        bail!("--demo cannot be used with file arguments");
    }

    if !demo && files.is_empty() {
        return Ok(Cli::Help);
    }

    Ok(Cli::Run(Config {
        files,
        demo,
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
    load_chats_with(files, order, stderr, scrollback::import::load)
}

fn load_chats_with(
    files: &[PathBuf],
    order: Option<DateOrder>,
    stderr: &mut impl Write,
    mut loader: impl FnMut(&Path, Option<DateOrder>) -> anyhow::Result<(String, Parsed)>,
) -> anyhow::Result<(Vec<Chat>, Option<DateOrder>)> {
    let mut chats = Vec::new();
    let mut guessed = None;

    for path in files {
        match loader(path, order) {
            Ok((name, parsed)) => {
                if guessed.is_none() && parsed.order_guessed {
                    guessed = Some(parsed.order);
                }
                chats.push(Chat::new(name, parsed));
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

fn run_loop(
    terminal: &mut ratatui::DefaultTerminal,
    app: &mut App,
    theme_source: &mut ThemeSource,
    player: &mut Player,
) -> anyhow::Result<()> {
    let mut dirty = true;
    let mut last_theme_check = Instant::now();
    let mut prev_year = app.date.year();

    loop {
        if dirty {
            terminal.draw(|f| {
                scrollback::ui::draw(
                    f,
                    app,
                    theme_source.current(),
                    player.view(app.date.year()).as_ref(),
                )
            })?;
            dirty = false;
        }

        let base_poll = if player.is_playing() {
            PLAYING_POLL
        } else {
            IDLE_POLL
        };
        let timeout =
            base_poll.min(THEME_CHECK_INTERVAL.saturating_sub(last_theme_check.elapsed()));
        if event::poll(timeout)? {
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => match app.key(k) {
                    Action::Quit => break,
                    Action::ToggleSong => {
                        let year = app.date.year();
                        player.toggle(year);
                        prev_year = year;
                        dirty = true;
                    }
                    Action::None => {
                        let year = app.date.year();
                        if year != prev_year {
                            prev_year = year;
                            player.year_changed(year);
                        }
                        dirty = true;
                    }
                },
                Event::Resize(_, _) => dirty = true,
                _ => {}
            }
        }

        if player.tick() {
            dirty = true;
        }

        if last_theme_check.elapsed() >= THEME_CHECK_INTERVAL {
            last_theme_check = Instant::now();
            if theme_source.refresh() {
                dirty = true;
            }
        }
    }

    Ok(())
}

fn run() -> anyhow::Result<()> {
    match parse_args(std::env::args_os())? {
        Cli::Help => {
            let _ = io::stdout().write_all(HELP.as_bytes());
            Ok(())
        }
        Cli::Version => {
            let _ = writeln!(io::stdout(), "scrollback {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        Cli::Run(config) => {
            let (chats, guessed) = if config.demo {
                (scrollback::sample::sample(), None)
            } else {
                load_chats(&config.files, config.dates, &mut io::stderr().lock())?
            };

            let mut app = App::new(chats);
            if let Some(order) = guessed {
                app.notice = Some(date_order_notice(order));
            }

            let mut player = Player::new(config.songs);
            player.year_changed(app.date.year());

            let mut theme_source = ThemeSource::new(config.theme);
            let mut terminal = ratatui::init();
            let result = run_loop(&mut terminal, &mut app, &mut theme_source, &mut player);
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
    fn no_args_prints_help() {
        assert_eq!(parse_args(args(&["scrollback"])).unwrap(), Cli::Help);
    }

    #[test]
    fn help_flags() {
        assert_eq!(
            parse_args(args(&["scrollback", "--help"])).unwrap(),
            Cli::Help
        );
        assert_eq!(parse_args(args(&["scrollback", "-h"])).unwrap(), Cli::Help);
    }

    #[test]
    fn version_flags() {
        assert_eq!(
            parse_args(args(&["scrollback", "--version"])).unwrap(),
            Cli::Version
        );
        assert_eq!(
            parse_args(args(&["scrollback", "-V"])).unwrap(),
            Cli::Version
        );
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
                songs: Some(PathBuf::from("/music")),
                dates: None,
                theme: Some(PathBuf::from("/tmp/scheme.json")),
            })
        );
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
}
