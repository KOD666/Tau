use std::path::{Path, PathBuf};

use crate::ui::SongView;

const EXTENSIONS: [&str; 6] = ["mp3", "m4a", "ogg", "opus", "flac", "wav"];
#[cfg(unix)]
const MPV_ERROR_LABEL: &str = "songs need a working mpv";
const STOPPED_LABEL: &str = "stopped";
#[cfg(not(unix))]
const UNSUPPORTED_LABEL: &str = "songs aren't supported yet";

#[cfg(unix)]
const MAX_READ_BUF: usize = 64 * 1024;
#[cfg(unix)]
const MAX_WRITE_BUF: usize = 8 * 1024;

#[cfg(unix)]
pub(crate) mod unix_ipc {
    use std::io::{self, Read, Write};
    use std::os::fd::OwnedFd;
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};

    use serde_json::Value;

    use super::{MAX_READ_BUF, MAX_WRITE_BUF};

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum SendError {
        Full,
        Closed,
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    pub(crate) enum Update {
        TimePos(f64),
        Duration(f64),
        Pause(bool),
    }

    pub(crate) enum PollOutcome {
        Open(Vec<Update>),
        Closed { failed_before_ipc: bool },
    }

    pub(crate) struct Session {
        stream: UnixStream,
        child: Option<Child>,
        read_buf: Vec<u8>,
        write_buf: Vec<u8>,
        discarding_line: bool,
        received_ipc: bool,
    }

    impl Session {
        pub(crate) fn spawn(mpv_bin: &Path, song_path: &Path) -> io::Result<Self> {
            let (parent_end, child_end) = UnixStream::pair()?;
            parent_end.set_nonblocking(true)?;

            let child = Command::new(mpv_bin)
                .args([
                    "--no-config",
                    "--no-video",
                    "--no-terminal",
                    "--load-scripts=no",
                    "--no-resume-playback",
                    "--input-ipc-client=fd://0",
                    "--",
                ])
                .arg(song_path)
                .stdin(Stdio::from(OwnedFd::from(child_end)))
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;

            let mut session = Self {
                stream: parent_end,
                child: Some(child),
                read_buf: Vec::new(),
                write_buf: Vec::new(),
                discarding_line: false,
                received_ipc: false,
            };

            if session.observe_properties().is_err() {
                if let Some(child) = session.child.as_mut() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                return Err(io::Error::new(
                    io::ErrorKind::BrokenPipe,
                    "failed to send initial mpv observe commands",
                ));
            }

            Ok(session)
        }

        #[cfg(test)]
        pub(crate) fn from_stream(stream: UnixStream) -> io::Result<Self> {
            stream.set_nonblocking(true)?;
            Ok(Self {
                stream,
                child: None,
                read_buf: Vec::new(),
                write_buf: Vec::new(),
                discarding_line: false,
                received_ipc: false,
            })
        }

        #[cfg(test)]
        pub(super) fn write_buf(&self) -> &[u8] {
            &self.write_buf
        }

        #[cfg(test)]
        pub(super) fn fill_kernel_send_buf(&mut self) -> bool {
            let filler = vec![b' '; 4096];
            let mut kernel_filled = 0usize;
            while kernel_filled < 16 * 1024 * 1024 {
                match self.stream.write(&filler) {
                    Ok(n) => kernel_filled += n,
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => return true,
                    Err(_) => return false,
                }
            }
            false
        }

        fn observe_properties(&mut self) -> Result<(), SendError> {
            self.send_raw(b"{\"command\":[\"observe_property\",1,\"time-pos\"]}\n")?;
            self.send_raw(b"{\"command\":[\"observe_property\",2,\"duration\"]}\n")?;
            self.send_raw(b"{\"command\":[\"observe_property\",3,\"pause\"]}\n")?;
            Ok(())
        }

        fn flush_writes(&mut self) -> Result<(), SendError> {
            while !self.write_buf.is_empty() {
                match self.stream.write(&self.write_buf) {
                    Ok(0) => return Err(SendError::Closed),
                    Ok(n) => {
                        self.write_buf.drain(..n);
                    }
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                    Err(_) => return Err(SendError::Closed),
                }
            }
            Ok(())
        }

        pub(super) fn send_raw(&mut self, bytes: &[u8]) -> Result<(), SendError> {
            self.flush_writes()?;
            if self.write_buf.len().saturating_add(bytes.len()) > MAX_WRITE_BUF {
                return Err(SendError::Full);
            }
            self.write_buf.extend_from_slice(bytes);
            self.flush_writes()
        }

        pub(super) fn set_paused(&mut self, paused: bool) -> Result<(), SendError> {
            let cmd = if paused {
                b"{\"command\":[\"set_property\",\"pause\",true]}\n".as_slice()
            } else {
                b"{\"command\":[\"set_property\",\"pause\",false]}\n".as_slice()
            };
            self.send_raw(cmd)
        }

        pub(crate) fn poll(&mut self) -> PollOutcome {
            let mut updates = Vec::new();
            let mut chunk = [0u8; 4096];
            let mut closed = matches!(self.flush_writes(), Err(SendError::Closed));

            while !closed {
                match self.stream.read(&mut chunk) {
                    Ok(0) => {
                        closed = true;
                        break;
                    }
                    Ok(n) => {
                        self.push_bytes(&chunk[..n], &mut updates);
                    }
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                    Err(_) => {
                        closed = true;
                        break;
                    }
                }
            }

            if !closed
                && let Some(child) = self.child.as_mut()
                && let Ok(Some(status)) = child.try_wait()
            {
                let failed_before_ipc = !self.received_ipc && !status.success();
                self.child = None;
                return PollOutcome::Closed { failed_before_ipc };
            }

            if closed {
                let failed_before_ipc = self.close_and_did_fail_before_ipc();
                PollOutcome::Closed { failed_before_ipc }
            } else {
                PollOutcome::Open(updates)
            }
        }

        fn push_bytes(&mut self, bytes: &[u8], updates: &mut Vec<Update>) {
            for &b in bytes {
                if self.discarding_line {
                    if b == b'\n' {
                        self.discarding_line = false;
                    }
                    continue;
                }

                if b == b'\n' {
                    self.process_line(updates);
                    self.read_buf.clear();
                    continue;
                }

                if self.read_buf.len() >= MAX_READ_BUF {
                    self.read_buf.clear();
                    self.discarding_line = true;
                    continue;
                }

                self.read_buf.push(b);
            }
        }

        fn process_line(&mut self, updates: &mut Vec<Update>) {
            let line = self.read_buf.strip_suffix(b"\r").unwrap_or(&self.read_buf);
            if line.is_empty() {
                return;
            }

            let Ok(value) = serde_json::from_slice::<Value>(line) else {
                return;
            };
            self.received_ipc = true;

            if value.get("event").and_then(Value::as_str) != Some("property-change") {
                return;
            }

            let Some(name) = value.get("name").and_then(Value::as_str) else {
                return;
            };
            let Some(data) = value.get("data") else {
                return;
            };

            match name {
                "time-pos" => {
                    if let Some(pos) = data.as_f64()
                        && pos.is_finite()
                        && pos >= 0.0
                    {
                        updates.push(Update::TimePos(pos));
                    }
                }
                "duration" => {
                    if let Some(dur) = data.as_f64()
                        && dur.is_finite()
                        && dur >= 0.0
                    {
                        updates.push(Update::Duration(dur));
                    }
                }
                "pause" => {
                    if let Some(paused) = data.as_bool() {
                        updates.push(Update::Pause(paused));
                    }
                }
                _ => {}
            }
        }

        pub(crate) fn close_and_did_fail_before_ipc(&mut self) -> bool {
            let Some(mut child) = self.child.take() else {
                return false;
            };
            let status = match child.try_wait() {
                Ok(Some(status)) => Some(status),
                Ok(None) => {
                    let _ = child.kill();
                    child.wait().ok()
                }
                Err(_) => None,
            };
            !self.received_ipc && status.is_some_and(|s| !s.success())
        }

        pub(crate) fn stop(mut self) {
            let _ = self.send_raw(b"{\"command\":[\"quit\"]}\n");
            drop(self.stream);
            if let Some(mut child) = self.child.take() {
                if let Ok(None) = child.try_wait() {
                    let _ = child.kill();
                }
                let _ = child.wait();
            }
        }
    }
}

pub struct Player {
    dir: Option<PathBuf>,
    #[cfg(unix)]
    mpv_bin: PathBuf,
    #[cfg(unix)]
    session: Option<unix_ipc::Session>,
    current_year: Option<i32>,
    label: String,
    playing: bool,
    at: f64,
    length: f64,
}

impl Player {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self {
            dir,
            #[cfg(unix)]
            mpv_bin: PathBuf::from("mpv"),
            #[cfg(unix)]
            session: None,
            current_year: None,
            label: String::new(),
            playing: false,
            at: 0.0,
            length: 0.0,
        }
    }

    pub fn toggle(&mut self, year: i32) {
        let Some(dir) = self.dir.clone() else {
            return;
        };

        #[cfg(not(unix))]
        {
            let _ = dir;
            self.current_year = Some(year);
            self.label = UNSUPPORTED_LABEL.to_string();
            self.playing = false;
            self.at = 0.0;
            self.length = 0.0;
            return;
        }

        #[cfg(unix)]
        {
            if self.current_year == Some(year)
                && let Some(session) = self.session.as_mut()
            {
                let next_playing = !self.playing;
                match session.set_paused(!next_playing) {
                    Ok(()) => {
                        self.playing = next_playing;
                    }
                    Err(unix_ipc::SendError::Full) => {
                        // Keep state unchanged when the bounded IPC write buffer is full.
                    }
                    Err(unix_ipc::SendError::Closed) => {
                        let failed = session.close_and_did_fail_before_ipc();
                        self.session = None;
                        self.reset_stopped(if failed {
                            MPV_ERROR_LABEL
                        } else {
                            STOPPED_LABEL
                        });
                    }
                }
                return;
            }

            self.start_year(&dir, year);
        }
    }

    pub fn year_changed(&mut self, year: i32) {
        let Some(dir) = self.dir.clone() else {
            return;
        };

        if self.current_year == Some(year) {
            return;
        }

        #[cfg(not(unix))]
        {
            let _ = dir;
            self.current_year = Some(year);
            self.reset_stopped(UNSUPPORTED_LABEL);
            return;
        }

        #[cfg(unix)]
        {
            let was_playing = self.is_playing();
            self.stop_session_only();
            self.current_year = Some(year);

            if was_playing {
                self.start_year(&dir, year);
            } else {
                let label = match find_song(&dir, year) {
                    Some(path) => song_label(&path, year),
                    None => format!("no song for {year}"),
                };
                self.reset_stopped(&label);
            }
        }
    }

    pub fn tick(&mut self) -> bool {
        #[cfg(not(unix))]
        {
            return false;
        }

        #[cfg(unix)]
        {
            let Some(session) = self.session.as_mut() else {
                return false;
            };

            match session.poll() {
                unix_ipc::PollOutcome::Open(updates) => {
                    let mut changed = false;
                    for update in updates {
                        match update {
                            unix_ipc::Update::TimePos(pos) => {
                                if (self.at - pos).abs() > f64::EPSILON {
                                    self.at = pos;
                                    changed = true;
                                }
                            }
                            unix_ipc::Update::Duration(dur) => {
                                if (self.length - dur).abs() > f64::EPSILON {
                                    self.length = dur;
                                    changed = true;
                                }
                            }
                            unix_ipc::Update::Pause(paused) => {
                                let next_playing = !paused;
                                if self.playing != next_playing {
                                    self.playing = next_playing;
                                    changed = true;
                                }
                            }
                        }
                    }
                    changed
                }
                unix_ipc::PollOutcome::Closed { failed_before_ipc } => {
                    self.session = None;
                    self.reset_stopped(if failed_before_ipc {
                        MPV_ERROR_LABEL
                    } else {
                        STOPPED_LABEL
                    });
                    true
                }
            }
        }
    }

    pub fn is_playing(&self) -> bool {
        #[cfg(unix)]
        {
            self.playing && self.session.is_some()
        }
        #[cfg(not(unix))]
        {
            false
        }
    }

    pub fn view(&self, _year: i32) -> Option<SongView<'_>> {
        self.dir.as_ref()?;
        Some(SongView {
            label: &self.label,
            playing: self.playing,
            at: self.at,
            length: self.length,
        })
    }

    pub fn stop(&mut self) {
        self.stop_session_only();
        if self.dir.is_some() {
            self.reset_stopped(STOPPED_LABEL);
        } else {
            self.playing = false;
            self.at = 0.0;
            self.length = 0.0;
        }
    }

    fn stop_session_only(&mut self) {
        #[cfg(unix)]
        if let Some(session) = self.session.take() {
            session.stop();
        }
        self.playing = false;
        self.at = 0.0;
        self.length = 0.0;
    }

    fn reset_stopped(&mut self, label: &str) {
        self.label.clear();
        self.label.push_str(label);
        self.playing = false;
        self.at = 0.0;
        self.length = 0.0;
    }

    #[cfg(unix)]
    fn start_year(&mut self, dir: &Path, year: i32) {
        self.stop_session_only();
        self.current_year = Some(year);

        let Some(song_path) = find_song(dir, year) else {
            self.reset_stopped(&format!("no song for {year}"));
            return;
        };

        let label = song_label(&song_path, year);
        match unix_ipc::Session::spawn(&self.mpv_bin, &song_path) {
            Ok(session) => {
                self.session = Some(session);
                self.label = label;
                self.playing = true;
                self.at = 0.0;
                self.length = 0.0;
            }
            Err(_) => {
                self.reset_stopped(MPV_ERROR_LABEL);
            }
        }
    }

    #[cfg(test)]
    fn with_mpv_bin(dir: Option<PathBuf>, mpv_bin: PathBuf) -> Self {
        let mut player = Self::new(dir);
        #[cfg(unix)]
        {
            player.mpv_bin = mpv_bin;
        }
        #[cfg(not(unix))]
        let _ = mpv_bin;
        player
    }

    #[cfg(test)]
    fn set_mpv_bin_for_test(&mut self, mpv_bin: PathBuf) {
        #[cfg(unix)]
        {
            self.mpv_bin = mpv_bin;
        }
        #[cfg(not(unix))]
        let _ = mpv_bin;
    }

    #[cfg(all(test, unix))]
    fn from_stream_for_test(
        dir: PathBuf,
        year: i32,
        label: &str,
        stream: std::os::unix::net::UnixStream,
    ) -> Self {
        let session = unix_ipc::Session::from_stream(stream).expect("create test ipc session");
        Self {
            dir: Some(dir),
            mpv_bin: PathBuf::from("mpv"),
            session: Some(session),
            current_year: Some(year),
            label: label.to_string(),
            playing: true,
            at: 0.0,
            length: 0.0,
        }
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(unix)]
fn song_label(path: &Path, year: i32) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| year.to_string())
}

pub fn find_song(dir: &Path, year: i32) -> Option<PathBuf> {
    for ext in EXTENSIONS {
        let candidate = dir.join(format!("{year}.{ext}"));
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[cfg(unix)]
    use std::io::{BufRead, BufReader, Read, Write};
    #[cfg(unix)]
    use std::os::unix::net::UnixStream;
    #[cfg(unix)]
    use std::time::Duration;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir {
        path: PathBuf,
    }

    impl TempDir {
        fn new(label: &str) -> Self {
            let unique = format!(
                "scrollback-song-test-{}-{}-{}",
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

        fn touch(&self, name: &str) -> PathBuf {
            let p = self.path.join(name);
            fs::write(&p, b"").expect("write dummy song file");
            p
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    #[cfg(unix)]
    fn pair() -> (UnixStream, UnixStream) {
        let (a, b) = UnixStream::pair().expect("UnixStream::pair");
        b.set_read_timeout(Some(Duration::from_secs(1)))
            .expect("set read timeout");
        (a, b)
    }

    #[test]
    fn no_dir_means_no_song_view() {
        let mut player = Player::new(None);
        player.year_changed(2022);
        player.toggle(2022);
        assert!(player.view(2022).is_none());
        assert!(!player.is_playing());
    }

    #[test]
    fn find_song_checks_supported_extensions_in_order() {
        for ext in ["mp3", "m4a", "ogg", "opus", "flac", "wav"] {
            let dir = TempDir::new(ext);
            let file = dir.touch(&format!("2022.{ext}"));
            assert_eq!(find_song(&dir.path, 2022), Some(file), "ext {ext}");
        }

        let dir = TempDir::new("priority");
        dir.touch("2022.wav");
        let mp3 = dir.touch("2022.mp3");
        assert_eq!(find_song(&dir.path, 2022), Some(mp3));
        assert_eq!(find_song(&dir.path, 1999), None);
    }

    #[cfg(not(unix))]
    #[test]
    fn non_unix_always_reports_unsupported_on_year_change_and_toggle() {
        let dir = TempDir::new("nonunix");
        dir.touch("2022.mp3");
        let mut player = Player::new(Some(dir.path.clone()));

        player.year_changed(2022);
        let view = player.view(2022).expect("song view present");
        assert_eq!(view.label, "songs aren't supported yet");
        assert!(!view.playing);

        player.toggle(2022);
        let view = player.view(2022).expect("song view present");
        assert_eq!(view.label, "songs aren't supported yet");
        assert!(!view.playing);

        player.year_changed(2023);
        let view = player.view(2023).expect("song view present");
        assert_eq!(view.label, "songs aren't supported yet");
        assert!(!view.playing);
    }

    #[cfg(unix)]
    #[test]
    fn missing_song_shows_no_song_for_year() {
        let dir = TempDir::new("missing");
        let mut player = Player::new(Some(dir.path.clone()));
        player.year_changed(2022);

        let view = player.view(2022).expect("song view present");
        assert_eq!(view.label, "no song for 2022");
        assert!(!view.playing);
        assert_eq!(view.at, 0.0);
        assert_eq!(view.length, 0.0);
    }

    #[cfg(unix)]
    #[test]
    fn missing_mpv_reports_working_mpv_needed() {
        let dir = TempDir::new("nompv");
        dir.touch("2022.mp3");
        let mut player = Player::with_mpv_bin(
            Some(dir.path.clone()),
            PathBuf::from("/nonexistent/scrollback-missing-mpv"),
        );
        player.year_changed(2022);
        player.toggle(2022);

        let view = player.view(2022).expect("song view present");
        assert_eq!(view.label, "songs need a working mpv");
        assert!(!view.playing);
        assert!(!player.is_playing());
    }

    #[cfg(unix)]
    #[test]
    fn pause_toggles_and_sends_ipc_command() {
        let dir = TempDir::new("pause");
        let (player_end, fake_mpv) = pair();
        let mut reader = BufReader::new(fake_mpv);

        let mut player =
            Player::from_stream_for_test(dir.path.clone(), 2022, "2022.mp3", player_end);
        assert!(player.is_playing());

        player.toggle(2022);
        assert!(!player.is_playing());
        let mut line = String::new();
        reader.read_line(&mut line).expect("read pause command");
        let cmd: serde_json::Value = serde_json::from_str(&line).expect("valid json command");
        assert_eq!(cmd["command"][0], "set_property");
        assert_eq!(cmd["command"][1], "pause");
        assert_eq!(cmd["command"][2], true);

        player.toggle(2022);
        assert!(player.is_playing());
        line.clear();
        reader.read_line(&mut line).expect("read unpause command");
        let cmd: serde_json::Value = serde_json::from_str(&line).expect("valid json command");
        assert_eq!(cmd["command"][0], "set_property");
        assert_eq!(cmd["command"][1], "pause");
        assert_eq!(cmd["command"][2], false);
    }

    #[cfg(unix)]
    #[test]
    fn time_pos_and_duration_update_view() {
        let dir = TempDir::new("progress");
        let (player_end, mut fake_mpv) = pair();
        let mut player =
            Player::from_stream_for_test(dir.path.clone(), 2022, "2022.mp3", player_end);

        writeln!(
            fake_mpv,
            "{{\"event\":\"property-change\",\"id\":2,\"name\":\"duration\",\"data\":215.5}}"
        )
        .expect("write duration");
        writeln!(
            fake_mpv,
            "{{\"event\":\"property-change\",\"id\":1,\"name\":\"time-pos\",\"data\":42.25}}"
        )
        .expect("write time-pos");
        fake_mpv.flush().expect("flush");

        assert!(player.tick());
        let view = player.view(2022).expect("song view present");
        assert_eq!(view.label, "2022.mp3");
        assert!(view.playing);
        assert_eq!(view.at, 42.25);
        assert_eq!(view.length, 215.5);

        // No new events means tick returns false.
        assert!(!player.tick());
    }

    #[cfg(unix)]
    #[test]
    fn garbage_and_partial_lines_are_ignored() {
        let dir = TempDir::new("garbage");
        let (player_end, mut fake_mpv) = pair();
        let mut player =
            Player::from_stream_for_test(dir.path.clone(), 2022, "2022.mp3", player_end);

        write!(
            fake_mpv,
            "not json at all\n{{broken\n{{\"event\":\"property-change\",\"name\":\"time-pos\",\"data\":10"
        )
        .expect("write garbage and partial");
        fake_mpv.flush().expect("flush");
        assert!(!player.tick());

        writeln!(fake_mpv, ".5}}").expect("finish partial line");
        fake_mpv.flush().expect("flush");
        assert!(player.tick());

        let view = player.view(2022).expect("song view present");
        assert_eq!(view.at, 10.5);
        assert!(view.playing);
    }

    #[cfg(unix)]
    #[test]
    fn closed_connection_becomes_stopped() {
        let dir = TempDir::new("closed");
        let (player_end, fake_mpv) = pair();
        let mut player =
            Player::from_stream_for_test(dir.path.clone(), 2022, "2022.mp3", player_end);

        drop(fake_mpv);
        assert!(player.tick());

        let view = player.view(2022).expect("song view present");
        assert_eq!(view.label, "stopped");
        assert!(!view.playing);
        assert!(!player.is_playing());
        assert_eq!(view.at, 0.0);
        assert_eq!(view.length, 0.0);
    }

    #[cfg(unix)]
    #[test]
    fn year_changed_updates_label_when_stopped_and_stops_when_missing_while_playing() {
        let dir = TempDir::new("yearchange");
        dir.touch("2022.mp3");
        let (player_end, _fake_mpv) = pair();
        let mut player =
            Player::from_stream_for_test(dir.path.clone(), 2022, "2022.mp3", player_end);

        // Switching to a year with no song while playing stops playback.
        player.year_changed(2023);
        let view = player.view(2023).expect("song view present");
        assert_eq!(view.label, "no song for 2023");
        assert!(!view.playing);
        assert!(!player.is_playing());

        // Switching back to a year with a song while stopped updates label without playing.
        player.year_changed(2022);
        let view = player.view(2022).expect("song view present");
        assert_eq!(view.label, "2022.mp3");
        assert!(!view.playing);
    }

    #[cfg(unix)]
    #[test]
    fn year_changed_while_playing_switches_to_new_song() {
        let dir = TempDir::new("switch");
        dir.touch("2022.mp3");
        dir.touch("2023.flac");
        let (player_end, _fake_mpv) = pair();
        let mut player =
            Player::from_stream_for_test(dir.path.clone(), 2022, "2022.mp3", player_end);

        // Point at a missing mpv binary so switching attempts to launch the new track.
        player.set_mpv_bin_for_test(PathBuf::from("/nonexistent/scrollback-missing-mpv"));
        player.year_changed(2023);

        let view = player.view(2023).expect("song view present");
        assert_eq!(view.label, "songs need a working mpv");
        assert!(!view.playing);
    }

    #[cfg(unix)]
    #[test]
    fn failing_mpv_exit_reports_working_mpv_needed() {
        let dir = TempDir::new("failexit");
        dir.touch("2022.mp3");
        let mut player = Player::with_mpv_bin(Some(dir.path.clone()), PathBuf::from("/bin/false"));
        player.year_changed(2022);
        player.toggle(2022);

        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while player.is_playing() && std::time::Instant::now() < deadline {
            if player.tick() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        let view = player.view(2022).expect("song view present");
        assert_eq!(view.label, "songs need a working mpv");
        assert!(!view.playing);
        assert!(!player.is_playing());
    }

    #[cfg(unix)]
    #[test]
    fn pause_property_change_updates_playing_state() {
        let dir = TempDir::new("pauseevt");
        let (player_end, mut fake_mpv) = pair();
        let mut player =
            Player::from_stream_for_test(dir.path.clone(), 2022, "2022.mp3", player_end);

        writeln!(
            fake_mpv,
            "{{\"event\":\"property-change\",\"id\":3,\"name\":\"pause\",\"data\":true}}"
        )
        .expect("write pause event");
        fake_mpv.flush().expect("flush");

        assert!(player.tick());
        assert!(!player.is_playing());
        assert!(!player.view(2022).expect("view").playing);
    }

    #[cfg(unix)]
    #[test]
    fn oversized_line_is_discarded_without_breaking_next_event() {
        let dir = TempDir::new("oversized");
        let (player_end, mut fake_mpv) = pair();
        let mut player =
            Player::from_stream_for_test(dir.path.clone(), 2022, "2022.mp3", player_end);

        let handle = std::thread::spawn(move || {
            let mut blob = vec![b'x'; MAX_READ_BUF + 1024];
            blob.push(b'\n');
            fake_mpv.write_all(&blob).expect("write oversized line");
            writeln!(
                fake_mpv,
                "{{\"event\":\"property-change\",\"name\":\"time-pos\",\"data\":7.0}}"
            )
            .expect("write valid event");
            fake_mpv.flush().expect("flush");
            fake_mpv
        });

        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            if player.tick() && (player.view(2022).expect("view").at - 7.0).abs() < f64::EPSILON {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        let _fake_mpv = handle.join().expect("writer thread");
        let view = player.view(2022).expect("view");
        assert_eq!(view.at, 7.0);
        assert!(view.playing);
    }

    #[cfg(unix)]
    #[test]
    fn would_block_write_buffers_complete_command_and_refuses_when_full() {
        let dir = TempDir::new("wouldblock");
        let (player_end, mut fake_mpv) = pair();
        let mut player =
            Player::from_stream_for_test(dir.path.clone(), 2022, "2022.mp3", player_end);
        let session = player.session.as_mut().expect("active session");

        // Fill kernel send buffer until a direct write blocks so queued bytes stay in write_buf.
        assert!(
            session.fill_kernel_send_buf(),
            "expected UnixStream send buffer to hit WouldBlock"
        );

        // Queue a pause command while blocked: player flips state and buffers complete JSON line.
        player.toggle(2022);
        assert!(!player.is_playing());
        let pending_cmd = b"{\"command\":[\"set_property\",\"pause\",true]}\n";
        let session = player.session.as_mut().expect("active session");
        assert_eq!(session.write_buf(), pending_cmd);

        // Fill remaining write_buf capacity, then ensure next toggle refuses without truncating.
        let padding_len = MAX_WRITE_BUF - session.write_buf().len();
        let padding = vec![b' '; padding_len];
        assert_eq!(session.send_raw(&padding), Ok(()));
        let before_full_len = session.write_buf().len();
        assert_eq!(before_full_len, MAX_WRITE_BUF);

        player.toggle(2022);
        assert!(
            !player.is_playing(),
            "full buffer must not flip playing state"
        );
        let session = player.session.as_mut().expect("active session");
        assert_eq!(session.write_buf().len(), MAX_WRITE_BUF);
        assert!(session.write_buf().starts_with(pending_cmd));

        // Drain peer on another thread so poll() flushes the buffered command intact.
        let drainer = std::thread::spawn(move || {
            let mut received = Vec::new();
            let mut buf = [0u8; 8192];
            fake_mpv
                .set_read_timeout(Some(Duration::from_millis(500)))
                .expect("set read timeout");
            loop {
                match fake_mpv.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => received.extend_from_slice(&buf[..n]),
                    Err(err)
                        if err.kind() == std::io::ErrorKind::WouldBlock
                            || err.kind() == std::io::ErrorKind::TimedOut =>
                    {
                        break;
                    }
                    Err(err) => panic!("unexpected read error: {err}"),
                }
            }
            received
        });

        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while std::time::Instant::now() < deadline {
            let _ = player.tick();
            if player
                .session
                .as_ref()
                .is_some_and(|s| s.write_buf().is_empty())
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }

        let received = drainer.join().expect("drainer thread");
        let needle = b"{\"command\":[\"set_property\",\"pause\",true]}\n";
        assert!(
            received.windows(needle.len()).any(|w| w == needle),
            "expected intact buffered pause command to arrive"
        );
        assert!(
            player
                .session
                .as_ref()
                .is_some_and(|s| s.write_buf().is_empty())
        );
    }
}
