//! The system's own file window, for choosing a chat.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

/// Nobody closes a window this fast, so an answer this quick means it never opened.
const TOO_FAST: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Picked {
    Files(Vec<PathBuf>),
    /// Closed without choosing.
    Nothing,
    /// There is no file window to open, such as over ssh.
    Unavailable,
}

/// Opens the window; the answer arrives once it is closed.
pub fn open() -> Receiver<Picked> {
    let (tx, rx) = channel();
    let ask = move || {
        let asked = Instant::now();
        let files = rfd::FileDialog::new()
            .set_title("Open a WhatsApp chat")
            .add_filter("WhatsApp chats", &["txt", "zip", "md", "pdf"])
            .pick_files();
        let picked = match files {
            Some(files) if !files.is_empty() => Picked::Files(files),
            _ if asked.elapsed() < TOO_FAST => Picked::Unavailable,
            _ => Picked::Nothing,
        };
        let _ = tx.send(picked);
    };
    // macOS only opens windows from the main thread, so there tau waits for the answer.
    if cfg!(target_os = "macos") {
        ask();
    } else {
        std::thread::spawn(ask);
    }
    rx
}
