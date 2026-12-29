use std::fs;
use std::path::PathBuf;
use std::time::SystemTime;

use anyhow::Context;
use ratatui::style::Color;
use serde_json::Value;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub ink: Color,
    pub muted: Color,
    pub line: Color,
    pub soft: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub heat: Color,
    pub people: [Color; 6],
}

/// `a` mixed with `b`; terminal colors without known values stay as `a`.
pub(crate) fn blend(a: Color, b: Color, t: f32) -> Color {
    let (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) = (a, b) else {
        return a;
    };
    let lerp = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * t).round() as u8;
    Color::Rgb(lerp(r1, r2), lerp(g1, g2), lerp(b1, b2))
}

impl Theme {
    pub fn fallback() -> Self {
        Self {
            ink: Color::Reset,
            muted: Color::Gray,
            line: Color::DarkGray,
            soft: Color::DarkGray,
            accent: Color::Cyan,
            on_accent: Color::Black,
            heat: Color::Magenta,
            people: [
                Color::Cyan,
                Color::Magenta,
                Color::Green,
                Color::Yellow,
                Color::Red,
                Color::Blue,
            ],
        }
    }

    /// The accent, easing toward the text color as `t` goes from 0 to 1.
    pub fn accent_fade(&self, t: f32) -> Color {
        blend(self.accent, self.ink, t * 0.5)
    }

    pub fn heat(&self, t: f32) -> Color {
        let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
        match (self.soft, self.heat) {
            (a @ Color::Rgb(..), b @ Color::Rgb(..)) => blend(a, b, t),
            _ => {
                if t < 1.0 / 3.0 {
                    self.soft
                } else if t < 2.0 / 3.0 {
                    self.muted
                } else {
                    self.heat
                }
            }
        }
    }
}

pub fn parse_scheme(json: &str) -> anyhow::Result<Theme> {
    let value: Value = serde_json::from_str(json).context("invalid scheme JSON")?;
    let colours = value
        .get("colours")
        .and_then(Value::as_object)
        .context("missing or invalid 'colours' object")?;

    let get = |key: &str| -> anyhow::Result<Color> {
        let hex = colours
            .get(key)
            .and_then(Value::as_str)
            .with_context(|| format!("missing or non-string colour '{key}'"))?;
        parse_hex_rgb(hex).with_context(|| format!("invalid hex for colour '{key}'"))
    };

    let primary = get("primary")?;
    let tertiary = get("tertiary")?;
    let success = get("success")?;
    let secondary = get("secondary")?;
    let error = get("error")?;
    let term3 = get("term3")?;

    Ok(Theme {
        ink: get("onSurface")?,
        muted: get("onSurfaceVariant")?,
        line: get("outlineVariant")?,
        soft: get("surfaceContainerHighest")?,
        accent: primary,
        on_accent: get("onPrimary")?,
        heat: tertiary,
        people: [primary, tertiary, success, secondary, error, term3],
    })
}

fn parse_hex_rgb(hex: &str) -> anyhow::Result<Color> {
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        anyhow::bail!("expected 6 hex digits without '#', got {hex:?}");
    }
    let r = u8::from_str_radix(&hex[0..2], 16)?;
    let g = u8::from_str_radix(&hex[2..4], 16)?;
    let b = u8::from_str_radix(&hex[4..6], 16)?;
    Ok(Color::Rgb(r, g, b))
}

pub(crate) fn is_truecolor(colorterm: Option<&str>) -> bool {
    colorterm.is_some_and(|v| {
        let v = v.trim();
        v.eq_ignore_ascii_case("truecolor") || v.eq_ignore_ascii_case("24bit")
    })
}

pub(crate) fn resolve_scheme_path(
    explicit: Option<PathBuf>,
    xdg_state_home: Option<&str>,
    home: Option<&str>,
) -> Option<PathBuf> {
    if explicit.is_some() {
        return explicit;
    }
    if let Some(xdg) = xdg_state_home.filter(|s| !s.is_empty()) {
        return Some(PathBuf::from(xdg).join("caelestia/scheme.json"));
    }
    home.filter(|s| !s.is_empty())
        .map(|h| PathBuf::from(h).join(".local/state/caelestia/scheme.json"))
}

pub struct ThemeSource {
    path: Option<PathBuf>,
    truecolor: bool,
    current: Theme,
    last_mtime: Option<SystemTime>,
}

impl ThemeSource {
    /// Whether the terminal can show any color, not just its own sixteen.
    pub fn truecolor(&self) -> bool {
        self.truecolor
    }

    pub fn new(path: Option<PathBuf>) -> Self {
        let colorterm = std::env::var("COLORTERM").ok();
        let xdg = std::env::var("XDG_STATE_HOME").ok();
        let home = std::env::var("HOME").ok();
        let resolved = resolve_scheme_path(path, xdg.as_deref(), home.as_deref());
        Self::new_with_truecolor(resolved, is_truecolor(colorterm.as_deref()))
    }

    pub(crate) fn new_with_truecolor(path: Option<PathBuf>, truecolor: bool) -> Self {
        let mut source = Self {
            path,
            truecolor,
            current: Theme::fallback(),
            last_mtime: None,
        };
        let _ = source.refresh();
        source
    }

    pub fn current(&self) -> &Theme {
        &self.current
    }

    pub fn refresh(&mut self) -> bool {
        if !self.truecolor {
            return false;
        }
        let Some(path) = self.path.as_ref() else {
            return false;
        };
        let Ok(mtime) = fs::metadata(path).and_then(|m| m.modified()) else {
            return false;
        };
        if self.last_mtime == Some(mtime) {
            return false;
        }
        let Ok(json) = fs::read_to_string(path) else {
            return false;
        };
        let Ok(theme) = parse_scheme(&json) else {
            return false;
        };
        self.last_mtime = Some(mtime);
        if self.current == theme {
            return false;
        }
        self.current = theme;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::time::UNIX_EPOCH;

    const REAL_SCHEME: &str = r#"{
  "name": "dynamic",
  "flavour": "default",
  "mode": "dark",
  "variant": "expressive",
  "colours": {
    "onSurface": "d5e7ff",
    "onSurfaceVariant": "96adc8",
    "outlineVariant": "344a61",
    "surfaceContainerHighest": "0f273d",
    "primary": "b6dfff",
    "onPrimary": "055276",
    "tertiary": "ffade4",
    "secondary": "dbbed2",
    "error": "ff716c",
    "success": "B5CCBA",
    "term3": "75fcdd"
  }
}"#;

    const ALT_SCHEME: &str = r#"{
  "colours": {
    "onSurface": "112233",
    "onSurfaceVariant": "223344",
    "outlineVariant": "334455",
    "surfaceContainerHighest": "000000",
    "primary": "abcdef",
    "onPrimary": "101010",
    "tertiary": "ffffff",
    "secondary": "654321",
    "error": "ff0000",
    "success": "00ff00",
    "term3": "0000ff"
  }
}"#;

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let unique = format!(
                "scrollback-theme-test-{}-{}-{}",
                label,
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .expect("system clock after epoch")
                    .as_nanos()
            );
            let path = std::env::temp_dir().join(unique);
            fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }

        fn file(&self, name: &str) -> PathBuf {
            self.path.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    fn write_with_mtime(path: &PathBuf, content: &str, secs_since_epoch: u64) {
        fs::write(path, content).expect("write test file");
        let file = File::open(path).expect("open test file for mtime");
        file.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(secs_since_epoch))
            .expect("set mtime");
    }

    #[test]
    fn parses_real_caelestia_scheme_into_theme_roles() {
        let theme = parse_scheme(REAL_SCHEME).expect("valid caelestia scheme");

        assert_eq!(theme.ink, Color::Rgb(0xd5, 0xe7, 0xff));
        assert_eq!(theme.muted, Color::Rgb(0x96, 0xad, 0xc8));
        assert_eq!(theme.line, Color::Rgb(0x34, 0x4a, 0x61));
        assert_eq!(theme.soft, Color::Rgb(0x0f, 0x27, 0x3d));
        assert_eq!(theme.accent, Color::Rgb(0xb6, 0xdf, 0xff));
        assert_eq!(theme.on_accent, Color::Rgb(0x05, 0x52, 0x76));
        assert_eq!(theme.heat, Color::Rgb(0xff, 0xad, 0xe4));
        assert_eq!(
            theme.people,
            [
                Color::Rgb(0xb6, 0xdf, 0xff), // primary
                Color::Rgb(0xff, 0xad, 0xe4), // tertiary
                Color::Rgb(0xb5, 0xcc, 0xba), // success (uppercase B5CCBA)
                Color::Rgb(0xdb, 0xbe, 0xd2), // secondary
                Color::Rgb(0xff, 0x71, 0x6c), // error
                Color::Rgb(0x75, 0xfc, 0xdd), // term3
            ]
        );
    }

    #[test]
    fn rejects_broken_json_missing_keys_and_bad_hex() {
        assert!(parse_scheme("{broken").is_err(), "broken JSON must fail");
        assert!(
            parse_scheme("{}").is_err(),
            "missing colours object must fail"
        );

        let missing_key = r#"{
          "colours": {
            "onSurface": "d5e7ff",
            "onSurfaceVariant": "96adc8",
            "outlineVariant": "344a61",
            "surfaceContainerHighest": "0f273d",
            "primary": "b6dfff",
            "onPrimary": "055276",
            "tertiary": "ffade4",
            "secondary": "dbbed2",
            "error": "ff716c",
            "success": "B5CCBA"
          }
        }"#;
        assert!(
            parse_scheme(missing_key).is_err(),
            "missing term3 must fail"
        );

        for bad_hex in ["#d5e7ff", "d5e7f", "d5e7fff", "zzzzzz", ""] {
            let json = REAL_SCHEME.replace("d5e7ff", bad_hex);
            assert!(
                parse_scheme(&json).is_err(),
                "bad hex {bad_hex:?} must fail"
            );
        }

        let non_string = REAL_SCHEME.replace("\"d5e7ff\"", "123456");
        assert!(
            parse_scheme(&non_string).is_err(),
            "non-string colour must fail"
        );
    }

    #[test]
    fn heat_interpolates_rgb_and_clamps_including_nan() {
        let theme = Theme {
            ink: Color::Rgb(255, 255, 255),
            muted: Color::Rgb(128, 128, 128),
            line: Color::Rgb(64, 64, 64),
            soft: Color::Rgb(10, 20, 30),
            accent: Color::Rgb(0, 0, 255),
            on_accent: Color::Rgb(0, 0, 0),
            heat: Color::Rgb(110, 220, 230),
            people: [Color::Rgb(0, 0, 0); 6],
        };

        assert_eq!(theme.heat(0.0), Color::Rgb(10, 20, 30));
        assert_eq!(theme.heat(1.0), Color::Rgb(110, 220, 230));
        assert_eq!(theme.heat(0.5), Color::Rgb(60, 120, 130));
        assert_eq!(theme.heat(-1.0), Color::Rgb(10, 20, 30));
        assert_eq!(theme.heat(2.5), Color::Rgb(110, 220, 230));
        assert_eq!(theme.heat(f32::NAN), Color::Rgb(10, 20, 30));
    }

    #[test]
    fn fallback_uses_16_colors_and_three_step_heat() {
        let fb = Theme::fallback();
        let all_colors = [
            fb.ink,
            fb.muted,
            fb.line,
            fb.soft,
            fb.accent,
            fb.on_accent,
            fb.heat,
        ];
        for c in all_colors.into_iter().chain(fb.people) {
            assert!(
                !matches!(c, Color::Rgb(_, _, _)),
                "fallback must not use RGB: {c:?}"
            );
        }

        let low = fb.heat(0.0);
        let mid = fb.heat(0.5);
        let high = fb.heat(1.0);
        assert_ne!(low, mid);
        assert_ne!(mid, high);
        assert_ne!(low, high);
        assert_eq!(fb.heat(-0.5), low);
        assert_eq!(fb.heat(0.2), low);
        assert_eq!(fb.heat(0.4), mid);
        assert_eq!(fb.heat(0.8), high);
        assert_eq!(fb.heat(1.5), high);
        assert_eq!(fb.heat(f32::NAN), low);
    }

    #[test]
    fn detects_truecolor_from_colorterm() {
        assert!(is_truecolor(Some("truecolor")));
        assert!(is_truecolor(Some("TRUECOLOR")));
        assert!(is_truecolor(Some("24bit")));
        assert!(is_truecolor(Some("24BIT")));
        assert!(!is_truecolor(None));
        assert!(!is_truecolor(Some("")));
        assert!(!is_truecolor(Some("rxvt-unicode-256color")));
    }

    #[test]
    fn resolves_scheme_path_priority() {
        let explicit = PathBuf::from("/custom/scheme.json");
        assert_eq!(
            resolve_scheme_path(Some(explicit.clone()), Some("/state"), Some("/home/u")),
            Some(explicit)
        );
        assert_eq!(
            resolve_scheme_path(None, Some("/state"), Some("/home/u")),
            Some(PathBuf::from("/state/caelestia/scheme.json"))
        );
        assert_eq!(
            resolve_scheme_path(None, Some(""), Some("/home/u")),
            Some(PathBuf::from("/home/u/.local/state/caelestia/scheme.json"))
        );
        assert_eq!(
            resolve_scheme_path(None, None, Some("/home/u")),
            Some(PathBuf::from("/home/u/.local/state/caelestia/scheme.json"))
        );
        assert_eq!(resolve_scheme_path(None, None, None), None);
    }

    #[test]
    fn missing_file_or_non_truecolor_falls_back_and_loads_when_created() {
        let dir = TempDir::new("fallback");
        let late_path = dir.file("does-not-exist.json");
        let mut src = ThemeSource::new_with_truecolor(Some(late_path.clone()), true);
        assert_eq!(src.current(), &Theme::fallback());
        assert!(!src.refresh());

        write_with_mtime(&late_path, REAL_SCHEME, 1_700_000_000);
        assert!(src.refresh(), "should load once scheme file appears");
        assert_eq!(src.current(), &parse_scheme(REAL_SCHEME).expect("valid"));

        let mut non_tc = ThemeSource::new_with_truecolor(Some(late_path), false);
        assert_eq!(non_tc.current(), &Theme::fallback());
        assert!(!non_tc.refresh());
        assert_eq!(non_tc.current(), &Theme::fallback());
    }

    #[test]
    fn refresh_keeps_old_theme_on_broken_read_and_retries_next_time() {
        let dir = TempDir::new("refresh");
        let path = dir.file("scheme.json");
        write_with_mtime(&path, REAL_SCHEME, 1_700_000_010);

        let expected_first = parse_scheme(REAL_SCHEME).expect("first scheme");
        let expected_second = parse_scheme(ALT_SCHEME).expect("second scheme");

        let mut src = ThemeSource::new_with_truecolor(Some(path.clone()), true);
        assert_eq!(src.current(), &expected_first);
        assert!(!src.refresh(), "unchanged mtime should not reload");

        // Half-written/broken file with newer mtime: must keep old theme and return false
        write_with_mtime(&path, "{broken", 1_700_000_020);
        assert!(!src.refresh(), "broken file must return false");
        assert_eq!(src.current(), &expected_first, "must keep previous theme");

        // Subsequent valid write even with the SAME mtime as the broken write must retry and succeed
        write_with_mtime(&path, ALT_SCHEME, 1_700_000_020);
        assert!(
            src.refresh(),
            "valid file after broken read must retry and return true"
        );
        assert_eq!(src.current(), &expected_second);

        // Unchanged mtime again returns false
        assert!(!src.refresh());
    }
}
