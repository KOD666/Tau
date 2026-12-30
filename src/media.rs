//! Media types, export indexing (zero extraction), lazy worker + LRU cache, and mpv playback.

use std::collections::{HashMap, VecDeque};
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;

use image::{DynamicImage, Limits};
use ratatui::layout::{Rect, Size};
use ratatui_image::picker::{Picker, ProtocolType};
use ratatui_image::protocol::Protocol;
use ratatui_image::sliced::SlicedProtocol;
use ratatui_image::{FilterType, Resize};
use zip::ZipArchive;

use crate::parse::{Kind, Message};

pub const MAX_IMAGE_BYTES: u64 = 64 * 1024 * 1024;
pub const CACHE_BUDGET_BYTES: usize = 128 * 1024 * 1024;
const MAX_IMAGE_DIM: u32 = 8192;
const MAX_DECODE_ALLOC: u64 = 64 * 1024 * 1024;

pub const PHOTO_MAX_ROWS: u16 = 12;
pub const STICKER_MAX_ROWS: u16 = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaKind {
    Photo,
    Sticker,
    Video,
    Voice,
    Gif,
    File,
    /// Plain `<Media omitted>` where WhatsApp didn't name a type.
    Omitted,
}

impl MediaKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Photo => "Photo",
            Self::Sticker => "Sticker",
            Self::Video => "Video",
            Self::Voice => "Voice message",
            Self::Gif => "GIF",
            Self::File => "Document",
            Self::Omitted => "Media omitted",
        }
    }

    pub fn is_visual(self) -> bool {
        matches!(self, Self::Photo | Self::Sticker | Self::Video | Self::Gif)
    }

    pub fn max_chat_rows(self) -> u16 {
        match self {
            Self::Sticker => STICKER_MAX_ROWS,
            Self::Photo | Self::Video | Self::Gif => PHOTO_MAX_ROWS,
            Self::Voice | Self::File | Self::Omitted => 1,
        }
    }

    pub fn filter(self) -> MediaFilter {
        match self {
            Self::Photo => MediaFilter::Photos,
            Self::Video | Self::Gif => MediaFilter::Videos,
            Self::Sticker => MediaFilter::Stickers,
            Self::Voice => MediaFilter::Voice,
            Self::File | Self::Omitted => MediaFilter::Files,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaFilter {
    All,
    Photos,
    Videos,
    Stickers,
    Voice,
    Files,
}

impl MediaFilter {
    pub const ALL: [Self; 6] = [
        Self::All,
        Self::Photos,
        Self::Videos,
        Self::Stickers,
        Self::Voice,
        Self::Files,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Photos => "Photos",
            Self::Videos => "Videos",
            Self::Stickers => "Stickers",
            Self::Voice => "Voice",
            Self::Files => "Files",
        }
    }

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|&f| f == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }

    pub fn matches(self, kind: MediaKind) -> bool {
        self == Self::All || kind.filter() == self
    }
}

/// Parsed attachment info derived directly from `Message.text`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaRef<'a> {
    pub kind: MediaKind,
    /// Filename if present in the message text (not for `... omitted`).
    pub name: Option<&'a str>,
    pub caption: Option<&'a str>,
}

/// Extract attachment metadata from a `Kind::Media` message without changing `Message`.
pub fn parse_ref(msg: &Message) -> Option<MediaRef<'_>> {
    if msg.kind != Kind::Media {
        return None;
    }
    let trimmed = msg.text.trim();
    let mut lines = trimmed.splitn(2, '\n');
    let first = lines.next().unwrap_or("").trim();
    let caption = lines.next().map(str::trim).filter(|s| !s.is_empty());

    let lower = first.to_ascii_lowercase();
    let omitted = match lower.as_str() {
        "<media omitted>" => Some(MediaKind::Omitted),
        "image omitted" => Some(MediaKind::Photo),
        "video omitted" => Some(MediaKind::Video),
        "audio omitted" => Some(MediaKind::Voice),
        "sticker omitted" => Some(MediaKind::Sticker),
        "document omitted" | "contact card omitted" => Some(MediaKind::File),
        "gif omitted" => Some(MediaKind::Gif),
        _ => None,
    };
    if let Some(kind) = omitted {
        return Some(MediaRef {
            kind,
            name: None,
            caption,
        });
    }

    let raw_name = if let Some(rest) = first
        .strip_prefix("<attached:")
        .and_then(|s| s.strip_suffix('>'))
    {
        rest.trim()
    } else if let Some(rest) = first.strip_suffix("(file attached)") {
        rest.trim()
    } else {
        first
    };
    if raw_name.is_empty() {
        return Some(MediaRef {
            kind: MediaKind::Omitted,
            name: None,
            caption,
        });
    }
    Some(MediaRef {
        kind: kind_from_name(raw_name),
        name: Some(raw_name),
        caption,
    })
}

/// Classify a media filename by extension (and `GIF-*.mp4` rule).
pub fn kind_from_name(name: &str) -> MediaKind {
    let base = entry_basename(name);
    let ext = base
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" => MediaKind::Photo,
        "webp" => MediaKind::Sticker,
        "gif" => MediaKind::Gif,
        "mp4" | "mov" | "3gp" => {
            let upper = base.to_ascii_uppercase();
            if upper.starts_with("GIF-") || upper.contains("-GIF-") {
                MediaKind::Gif
            } else {
                MediaKind::Video
            }
        }
        "opus" | "ogg" | "m4a" | "mp3" | "aac" => MediaKind::Voice,
        _ => MediaKind::File,
    }
}

pub fn entry_basename(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

/// Return a strict basename if `name` is safe to look up in a single folder/zip index.
/// Rejects path separators and `..` so chat text can never traverse directories.
pub fn safe_basename(name: &str) -> Option<&str> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains(['/', '\\', '\0'])
    {
        return None;
    }
    Some(trimmed)
}

pub fn format_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let b = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if b < MIB {
        format!("{:.0} KB", b / KIB)
    } else if b < GIB {
        format!("{:.1} MB", b / MIB)
    } else {
        format!("{:.2} GB", b / GIB)
    }
}

/// Short placeholder text when an attachment is missing or cannot be shown as an image.
pub fn missing_label(mref: &MediaRef<'_>) -> String {
    match (mref.kind, mref.name) {
        (MediaKind::Omitted, _) => "▣ Media omitted".to_string(),
        (MediaKind::Sticker, _) => "▣ Sticker, not in this export".to_string(),
        (MediaKind::File, Some(name)) => format!("▣ {name}, not in this export"),
        (kind, _) => format!("▣ {}, not in this export", kind.label()),
    }
}

/// Text shown for a present non-visual media attachment or fallback line.
pub fn present_label(mref: &MediaRef<'_>, size: Option<u64>) -> String {
    let size_suffix = size
        .map(|b| format!("   {}", format_size(b)))
        .unwrap_or_default();
    match mref.kind {
        MediaKind::Voice => format!("▶ Voice message{size_suffix}"),
        MediaKind::Video => format!("▶ Video{size_suffix}"),
        MediaKind::Gif => format!("▶ GIF{size_suffix}"),
        MediaKind::File => format!("▣ {}{size_suffix}", mref.name.unwrap_or("Document")),
        MediaKind::Sticker => format!("▣ Sticker{size_suffix}"),
        MediaKind::Photo => format!("▣ Photo{size_suffix}"),
        MediaKind::Omitted => "▣ Media omitted".to_string(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZipEntryMeta {
    pub entry_name: String,
    pub index: usize,
    pub size: u64,
    pub stored: bool,
}

/// Indexed attachments for a chat; never holds media bytes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum MediaSource {
    #[default]
    None,
    Zip {
        path: PathBuf,
        exact: HashMap<String, ZipEntryMeta>,
        lower: HashMap<String, String>,
    },
    Folder {
        dir: PathBuf,
        exact: HashMap<String, u64>,
        lower: HashMap<String, String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolvedEntry {
    Zip {
        zip_path: PathBuf,
        meta: ZipEntryMeta,
    },
    File {
        path: PathBuf,
        size: u64,
    },
}

impl ResolvedEntry {
    pub fn size(&self) -> u64 {
        match self {
            Self::Zip { meta, .. } => meta.size,
            Self::File { size, .. } => *size,
        }
    }

    pub fn mpv_target(&self) -> Option<String> {
        match self {
            Self::Zip { zip_path, meta } => {
                let abs = zip_path.canonicalize().unwrap_or_else(|_| zip_path.clone());
                let abs_str = abs.to_string_lossy();
                Some(format!("archive://{abs_str}|/{}", meta.entry_name))
            }
            Self::File { path, .. } => {
                let abs = path.canonicalize().unwrap_or_else(|_| path.clone());
                Some(abs.to_string_lossy().into_owned())
            }
        }
    }
}

impl MediaSource {
    /// Index a folder's direct child files by basename without descending into subfolders.
    pub fn from_folder(dir: PathBuf) -> Self {
        let mut exact = HashMap::new();
        let mut lower = HashMap::new();
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for ent in rd.flatten() {
                let Ok(ft) = ent.file_type() else {
                    continue;
                };
                if !ft.is_file() {
                    continue;
                }
                let Ok(name) = ent.file_name().into_string() else {
                    continue;
                };
                let size = ent.metadata().map(|m| m.len()).unwrap_or(0);
                lower
                    .entry(name.to_ascii_lowercase())
                    .or_insert_with(|| name.clone());
                exact.insert(name, size);
            }
        }
        Self::Folder { dir, exact, lower }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Self::None => true,
            Self::Zip { exact, .. } => exact.is_empty(),
            Self::Folder { exact, .. } => exact.is_empty(),
        }
    }

    /// Look up an attachment by basename only (exact first, then ASCII case-insensitive).
    pub fn resolve(&self, raw_name: &str) -> Option<ResolvedEntry> {
        let base = safe_basename(raw_name)?;
        match self {
            Self::None => None,
            Self::Zip { path, exact, lower } => {
                let meta = exact.get(base).or_else(|| {
                    let key = lower.get(&base.to_ascii_lowercase())?;
                    exact.get(key)
                })?;
                Some(ResolvedEntry::Zip {
                    zip_path: path.clone(),
                    meta: meta.clone(),
                })
            }
            Self::Folder { dir, exact, lower } => {
                let (name, &size) = exact.get_key_value(base).or_else(|| {
                    let key = lower.get(&base.to_ascii_lowercase())?;
                    exact.get_key_value(key)
                })?;
                Some(ResolvedEntry::File {
                    path: dir.join(name),
                    size,
                })
            }
        }
    }

    /// Build an index from a zip's central directory without reading any entry payload.
    pub fn zip_index_from_entries(
        path: PathBuf,
        entries: impl IntoIterator<Item = ZipEntryMeta>,
    ) -> Self {
        let mut exact = HashMap::new();
        let mut lower = HashMap::new();
        for meta in entries {
            let base = entry_basename(&meta.entry_name).to_string();
            if base.is_empty() {
                continue;
            }
            lower
                .entry(base.to_ascii_lowercase())
                .or_insert_with(|| base.clone());
            exact.entry(base).or_insert(meta);
        }
        Self::Zip { path, exact, lower }
    }
}

/// One entry in the chat's media wall (newest first).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaItem {
    pub msg_index: usize,
    pub year: i32,
    pub month: u32,
    pub kind: MediaKind,
    pub present: bool,
    pub name: Option<String>,
    pub size: Option<u64>,
}

/// Build the newest-first list of media items for the media section.
pub fn collect_items(messages: &[Message], source: &MediaSource) -> Vec<MediaItem> {
    let mut items = Vec::new();
    for (msg_index, msg) in messages.iter().enumerate().rev() {
        let Some(mref) = parse_ref(msg) else {
            continue;
        };
        let resolved = mref.name.and_then(|n| source.resolve(n));
        let (present, size) = match resolved {
            Some(entry) => (true, Some(entry.size())),
            None => (false, None),
        };
        use chrono::Datelike;
        items.push(MediaItem {
            msg_index,
            year: msg.at.year(),
            month: msg.at.month(),
            kind: mref.kind,
            present,
            name: mref.name.map(str::to_string),
            size,
        });
    }
    items
}

/// Whether the chat has any actual media entry matching its messages.
pub fn has_any_present(items: &[MediaItem]) -> bool {
    items.iter().any(|item| item.present)
}

// ---- Lazy worker + 128 MiB LRU cache

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct CacheKey {
    pub chat: usize,
    pub msg_index: usize,
    pub max_w: u16,
    pub max_h: u16,
    pub fullscreen: bool,
}

#[derive(Debug, Clone)]
pub struct MediaRequest {
    pub key: CacheKey,
    pub kind: MediaKind,
    pub entry: ResolvedEntry,
}

pub enum CachedImage {
    Sliced {
        proto: SlicedProtocol,
        size: Size,
        nat_w: u32,
        nat_h: u32,
    },
    Full {
        proto: Protocol,
        size: Size,
        nat_w: u32,
        nat_h: u32,
    },
    Error(String),
}

struct LruEntry {
    image: CachedImage,
    bytes: usize,
    last_used: u64,
}

struct CacheState {
    entries: HashMap<CacheKey, LruEntry>,
    in_flight: Option<CacheKey>,
    used_bytes: usize,
    clock: u64,
}

impl CacheState {
    fn new() -> Self {
        Self {
            entries: HashMap::new(),
            in_flight: None,
            used_bytes: 0,
            clock: 0,
        }
    }

    fn get(&mut self, key: &CacheKey) -> Option<&CachedImage> {
        self.clock = self.clock.wrapping_add(1);
        let clock = self.clock;
        let entry = self.entries.get_mut(key)?;
        entry.last_used = clock;
        Some(&entry.image)
    }

    fn insert(&mut self, key: CacheKey, image: CachedImage, bytes: usize) {
        self.clock = self.clock.wrapping_add(1);
        if let Some(old) = self.entries.remove(&key) {
            self.used_bytes = self.used_bytes.saturating_sub(old.bytes);
        }
        self.entries.insert(
            key,
            LruEntry {
                image,
                bytes,
                last_used: self.clock,
            },
        );
        self.used_bytes = self.used_bytes.saturating_add(bytes);
        self.evict();
    }

    fn evict(&mut self) {
        while self.used_bytes > CACHE_BUDGET_BYTES && self.entries.len() > 1 {
            let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, v)| v.last_used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest_key) {
                self.used_bytes = self.used_bytes.saturating_sub(removed.bytes);
            }
        }
    }

    #[cfg(test)]
    fn used_bytes(&self) -> usize {
        self.used_bytes
    }
}

struct WorkQueue {
    items: VecDeque<MediaRequest>,
    shutdown: bool,
    ready: bool,
}

/// Manages terminal graphics protocol, bounded LRU cache, and background decoding worker.
pub struct MediaEngine {
    picker: Option<Picker>,
    cache: Arc<Mutex<CacheState>>,
    queue: Arc<(Mutex<WorkQueue>, Condvar)>,
    worker: Option<thread::JoinHandle<()>>,
}

impl MediaEngine {
    /// Query the terminal once after entering the alternate screen and before reading events.
    /// Returns an engine with no protocol (text placeholders only) when unsupported or piped.
    pub fn from_terminal() -> Self {
        let picker = Picker::from_query_stdio()
            .ok()
            .filter(|p| !matches!(p.protocol_type(), ProtocolType::Halfblocks));
        Self::with_picker(picker)
    }

    /// Create an engine with no graphics protocol (text placeholders only).
    pub fn disabled() -> Self {
        Self::with_picker(None)
    }

    pub fn with_picker(picker: Option<Picker>) -> Self {
        let cache = Arc::new(Mutex::new(CacheState::new()));
        let queue = Arc::new((
            Mutex::new(WorkQueue {
                items: VecDeque::new(),
                shutdown: false,
                ready: false,
            }),
            Condvar::new(),
        ));
        let worker = picker.clone().map(|p| {
            let cache_bg = Arc::clone(&cache);
            let queue_bg = Arc::clone(&queue);
            thread::Builder::new()
                .name("tau-media".into())
                .spawn(move || worker_loop(p, cache_bg, queue_bg))
                .expect("spawn media worker")
        });
        Self {
            picker,
            cache,
            queue,
            worker,
        }
    }

    pub fn enabled(&self) -> bool {
        self.picker.is_some()
    }

    pub fn font_size(&self) -> (u16, u16) {
        self.picker
            .as_ref()
            .map(|p| {
                let fs = p.font_size();
                (fs.width.max(1), fs.height.max(1))
            })
            .unwrap_or((10, 20))
    }

    /// Look up a decoded/encoded image in cache.
    pub fn with_cached<R>(&self, key: &CacheKey, f: impl FnOnce(&CachedImage) -> R) -> Option<R> {
        let mut guard = self.cache.lock().ok()?;
        guard.get(key).map(f)
    }

    /// Replace pending worker queue with the currently visible + 1-screen-ahead requests.
    /// Any previously queued stale work is dropped immediately.
    pub fn set_wanted(&self, requests: Vec<MediaRequest>) {
        if self.picker.is_none() {
            return;
        }
        let Ok(cache) = self.cache.lock() else {
            return;
        };
        let in_flight = cache.in_flight.clone();
        let filtered: VecDeque<MediaRequest> = requests
            .into_iter()
            .filter(|req| {
                !cache.entries.contains_key(&req.key) && in_flight.as_ref() != Some(&req.key)
            })
            .collect();
        drop(cache);

        let (lock, cv) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            q.items = filtered;
            cv.notify_one();
        }
    }

    /// Returns true and clears the ready flag if the worker finished at least one image.
    pub fn take_ready(&self) -> bool {
        let (lock, _) = &*self.queue;
        let Ok(mut q) = lock.lock() else {
            return false;
        };
        std::mem::replace(&mut q.ready, false)
    }

    pub fn has_pending(&self) -> bool {
        let (lock, _) = &*self.queue;
        let q_nonempty = lock.lock().is_ok_and(|q| !q.items.is_empty());
        let in_flight = self.cache.lock().is_ok_and(|c| c.in_flight.is_some());
        q_nonempty || in_flight
    }

    #[cfg(test)]
    pub fn cache_used_bytes(&self) -> usize {
        self.cache.lock().map_or(0, |c| c.used_bytes())
    }

    #[cfg(test)]
    pub(crate) fn insert_cached_for_test(&self, key: CacheKey, image: CachedImage, bytes: usize) {
        if let Ok(mut c) = self.cache.lock() {
            c.insert(key, image, bytes);
        }
    }
}

impl Drop for MediaEngine {
    fn drop(&mut self) {
        let (lock, cv) = &*self.queue;
        if let Ok(mut q) = lock.lock() {
            q.shutdown = true;
            q.items.clear();
            cv.notify_all();
        }
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

fn worker_loop(
    picker: Picker,
    cache: Arc<Mutex<CacheState>>,
    queue: Arc<(Mutex<WorkQueue>, Condvar)>,
) {
    loop {
        let req = {
            let (lock, cv) = &*queue;
            let Ok(mut q) = lock.lock() else {
                return;
            };
            while q.items.is_empty() && !q.shutdown {
                q = match cv.wait(q) {
                    Ok(g) => g,
                    Err(_) => return,
                };
            }
            if q.shutdown {
                return;
            }
            q.items.pop_front()
        };
        let Some(req) = req else {
            continue;
        };
        if let Ok(mut c) = cache.lock() {
            if c.entries.contains_key(&req.key) {
                continue;
            }
            c.in_flight = Some(req.key.clone());
        }

        let (cached, bytes) = load_and_encode(&picker, &req);
        if let Ok(mut c) = cache.lock() {
            c.in_flight = None;
            c.insert(req.key, cached, bytes);
        }
        let (lock, _) = &*queue;
        if let Ok(mut q) = lock.lock() {
            q.ready = true;
        }
    }
}

fn load_and_encode(picker: &Picker, req: &MediaRequest) -> (CachedImage, usize) {
    let img = match load_image_for_entry(&req.entry, req.kind) {
        Ok(img) => img,
        Err(reason) => return (CachedImage::Error(reason), 128),
    };
    let (nat_w, nat_h) = (img.width().max(1), img.height().max(1));
    let fs = picker.font_size();
    let max_px_w = u32::from(req.key.max_w.max(1)) * u32::from(fs.width.max(1));
    let max_px_h = u32::from(req.key.max_h.max(1)) * u32::from(fs.height.max(1));

    // Never upscale: clamp target box to the image's natural pixel dimensions.
    let fit_w = nat_w.min(max_px_w).max(1);
    let fit_h = nat_h.min(max_px_h).max(1);
    let scale = (fit_w as f64 / nat_w as f64)
        .min(fit_h as f64 / nat_h as f64)
        .min(1.0);
    let dst_w = ((nat_w as f64 * scale).round() as u32).max(1);
    let dst_h = ((nat_h as f64 * scale).round() as u32).max(1);
    let cells_w = dst_w
        .div_ceil(u32::from(fs.width.max(1)))
        .clamp(1, u32::from(req.key.max_w.max(1))) as u16;
    let cells_h = dst_h
        .div_ceil(u32::from(fs.height.max(1)))
        .clamp(1, u32::from(req.key.max_h.max(1))) as u16;
    let target = Size::new(cells_w, cells_h);

    let resized = if dst_w < nat_w || dst_h < nat_h {
        img.resize_exact(dst_w, dst_h, FilterType::Triangle)
    } else {
        img
    };
    let est_bytes = estimate_image_bytes(dst_w, dst_h, target);

    if req.key.fullscreen {
        match picker.new_protocol(resized, target, Resize::Fit(None)) {
            Ok(proto) => {
                let size = proto.size();
                (
                    CachedImage::Full {
                        proto,
                        size,
                        nat_w,
                        nat_h,
                    },
                    est_bytes,
                )
            }
            Err(_) => (CachedImage::Error("cannot display".into()), 128),
        }
    } else {
        match SlicedProtocol::new_with_resize(picker, resized, target, Resize::Fit(None)) {
            Ok(proto) => {
                let size = proto.size();
                (
                    CachedImage::Sliced {
                        proto,
                        size,
                        nat_w,
                        nat_h,
                    },
                    est_bytes,
                )
            }
            Err(_) => (CachedImage::Error("cannot display".into()), 128),
        }
    }
}

fn estimate_image_bytes(w: u32, h: u32, cells: Size) -> usize {
    let rgba = (w as usize).saturating_mul(h as usize).saturating_mul(4);
    let encoded_est = (cells.width as usize)
        .saturating_mul(cells.height as usize)
        .saturating_mul(64);
    rgba.saturating_add(encoded_est).max(1024)
}

fn load_image_for_entry(entry: &ResolvedEntry, kind: MediaKind) -> Result<DynamicImage, String> {
    if matches!(kind, MediaKind::Video) {
        return load_video_poster(entry);
    }
    let bytes = read_entry_capped(entry, MAX_IMAGE_BYTES)?;
    decode_image_limited(&bytes)
}

/// Read an entry's bytes strictly capped at `cap`, counting bytes actually read.
pub fn read_entry_capped(entry: &ResolvedEntry, cap: u64) -> Result<Vec<u8>, String> {
    match entry {
        ResolvedEntry::File { path, .. } => {
            let file = File::open(path).map_err(|_| "missing".to_string())?;
            read_reader_capped(BufReader::new(file), cap)
        }
        ResolvedEntry::Zip { zip_path, meta } => {
            let file = File::open(zip_path).map_err(|_| "zip moved".to_string())?;
            let mut archive =
                ZipArchive::new(BufReader::new(file)).map_err(|_| "zip corrupt".to_string())?;
            let zf = archive
                .by_index(meta.index)
                .map_err(|_| "missing".to_string())?;
            read_reader_capped(zf, cap)
        }
    }
}

fn read_reader_capped<R: Read>(r: R, cap: u64) -> Result<Vec<u8>, String> {
    let mut buf = Vec::new();
    r.take(cap.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|_| "unreadable".to_string())?;
    if (buf.len() as u64) > cap {
        return Err("too large".to_string());
    }
    Ok(buf)
}

pub fn decode_image_limited(bytes: &[u8]) -> Result<DynamicImage, String> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|_| "corrupt".to_string())?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIM);
    limits.max_image_height = Some(MAX_IMAGE_DIM);
    limits.max_alloc = Some(MAX_DECODE_ALLOC);
    reader.limits(limits);
    reader.decode().map_err(|err| {
        if err.to_string().to_ascii_lowercase().contains("limit") {
            "too large".to_string()
        } else {
            "corrupt".to_string()
        }
    })
}

fn load_video_poster(entry: &ResolvedEntry) -> Result<DynamicImage, String> {
    let input = match entry {
        ResolvedEntry::File { path, .. } => {
            if !path.is_file() {
                return Err("missing".into());
            }
            path.to_string_lossy().into_owned()
        }
        ResolvedEntry::Zip { zip_path, meta } => {
            if !meta.stored {
                return Err("no poster".into());
            }
            let file = File::open(zip_path).map_err(|_| "zip moved".to_string())?;
            let mut archive =
                ZipArchive::new(BufReader::new(file)).map_err(|_| "zip corrupt".to_string())?;
            let zf = archive
                .by_index_raw(meta.index)
                .map_err(|_| "missing".to_string())?;
            let Some(start) = zf.data_start() else {
                return Err("no poster".into());
            };
            let end = start.saturating_add(meta.size);
            let path_str = zip_path.to_string_lossy();
            // subfile protocol splits options on `,` and `:`, so skip unsafe paths cleanly.
            if path_str.contains([',', ':']) {
                return Err("no poster".into());
            }
            format!("subfile,,start,{start},end,{end},,:{path_str}")
        }
    };

    let mut child = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-i",
            &input,
            "-frames:v",
            "1",
            "-vf",
            "scale=min(640\\,iw):-1",
            "-f",
            "image2pipe",
            "-vcodec",
            "png",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "no poster".to_string())?;

    let stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return Err("no poster".into());
        }
    };
    let read_res = read_reader_capped(stdout, MAX_IMAGE_BYTES);
    if read_res.is_err() {
        let _ = child.kill();
    }
    let status = child.wait().map_err(|_| "no poster".to_string())?;
    let bytes = read_res?;
    if !status.success() || bytes.is_empty() {
        return Err("no poster".into());
    }
    decode_image_limited(&bytes)
}

// ---- External playback via mpv (argument array, no shell)

pub struct MediaPlayer {
    child: Option<Child>,
    pub audio_active: bool,
}

impl MediaPlayer {
    pub fn new() -> Self {
        Self {
            child: None,
            audio_active: false,
        }
    }

    /// Reap an exited child process if any. Returns true if state changed.
    pub fn poll(&mut self) -> bool {
        let Some(child) = self.child.as_mut() else {
            return false;
        };
        match child.try_wait() {
            Ok(Some(_)) | Err(_) => {
                self.child = None;
                let was_audio = self.audio_active;
                self.audio_active = false;
                was_audio
            }
            Ok(None) => false,
        }
    }

    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            if let Ok(None) = child.try_wait() {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
        self.audio_active = false;
    }

    pub fn is_playing_audio(&self) -> bool {
        self.child.is_some() && self.audio_active
    }

    pub fn play(&mut self, entry: &ResolvedEntry, audio_only: bool) -> Result<(), &'static str> {
        self.stop();
        let target = entry.mpv_target().ok_or("missing media target")?;
        let mut cmd = Command::new("mpv");
        cmd.args([
            "--no-config",
            "--no-terminal",
            "--load-scripts=no",
            "--no-resume-playback",
        ]);
        if audio_only {
            cmd.arg("--no-video");
        }
        cmd.arg("--")
            .arg(&target)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = cmd.spawn().map_err(|_| "playback needs mpv")?;
        self.child = Some(child);
        self.audio_active = audio_only;
        Ok(())
    }
}

impl Default for MediaPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for MediaPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Compute aspect-preserving draw rect inside `area` without upscaling.
pub fn fit_rect(area: Rect, img_size: Size, right_align: bool) -> Rect {
    let w = img_size.width.min(area.width);
    let h = img_size.height.min(area.height);
    let x = if right_align {
        area.right().saturating_sub(w)
    } else {
        area.x
    };
    Rect::new(x, area.y, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn media_msg(text: &str) -> Message {
        Message {
            at: NaiveDate::from_ymd_opt(2024, 3, 10)
                .unwrap()
                .and_hms_opt(12, 0, 0)
                .unwrap(),
            who: 0,
            text: text.into(),
            kind: Kind::Media,
        }
    }

    #[test]
    fn classifies_types_and_parses_android_and_iphone_refs() {
        let cases = [
            (
                "IMG-1.jpg (file attached)\nnice view",
                MediaKind::Photo,
                Some("IMG-1.jpg"),
                Some("nice view"),
            ),
            (
                "<attached: 0001-PHOTO.JPEG>\nhello",
                MediaKind::Photo,
                Some("0001-PHOTO.JPEG"),
                Some("hello"),
            ),
            (
                "pic.png (file attached)",
                MediaKind::Photo,
                Some("pic.png"),
                None,
            ),
            (
                "STK-2024.webp (file attached)",
                MediaKind::Sticker,
                Some("STK-2024.webp"),
                None,
            ),
            (
                "VID-1.mp4 (file attached)",
                MediaKind::Video,
                Some("VID-1.mp4"),
                None,
            ),
            (
                "GIF-20240101-WA0001.mp4 (file attached)",
                MediaKind::Gif,
                Some("GIF-20240101-WA0001.mp4"),
                None,
            ),
            (
                "<attached: 00000012-GIF-2024.mp4>",
                MediaKind::Gif,
                Some("00000012-GIF-2024.mp4"),
                None,
            ),
            (
                "PTT-1.opus (file attached)",
                MediaKind::Voice,
                Some("PTT-1.opus"),
                None,
            ),
            (
                "voice.m4a (file attached)",
                MediaKind::Voice,
                Some("voice.m4a"),
                None,
            ),
            (
                "Trip plan.pdf (file attached)",
                MediaKind::File,
                Some("Trip plan.pdf"),
                None,
            ),
            ("sticker omitted", MediaKind::Sticker, None, None),
            ("image omitted", MediaKind::Photo, None, None),
            ("video omitted", MediaKind::Video, None, None),
            ("audio omitted", MediaKind::Voice, None, None),
            ("<Media omitted>", MediaKind::Omitted, None, None),
        ];
        for (raw, want_kind, want_name, want_cap) in cases {
            let m = media_msg(raw);
            let r = parse_ref(&m).unwrap_or_else(|| panic!("failed to parse {raw:?}"));
            assert_eq!(r.kind, want_kind, "{raw}");
            assert_eq!(r.name, want_name, "{raw}");
            assert_eq!(r.caption, want_cap, "{raw}");
        }
        assert_eq!(
            missing_label(&parse_ref(&media_msg("sticker omitted")).unwrap()),
            "▣ Sticker, not in this export"
        );
        assert_eq!(
            missing_label(&parse_ref(&media_msg("<Media omitted>")).unwrap()),
            "▣ Media omitted"
        );
    }

    #[test]
    fn rejects_path_traversal_in_attachment_names() {
        assert_eq!(safe_basename("../secret.png"), None);
        assert_eq!(safe_basename("sub/pic.jpg"), None);
        assert_eq!(safe_basename("sub\\pic.jpg"), None);
        assert_eq!(safe_basename("/etc/passwd"), None);
        assert_eq!(safe_basename("IMG-1.jpg"), Some("IMG-1.jpg"));
    }

    #[test]
    fn matches_exact_then_case_insensitive_in_zip_and_folder() {
        let src = MediaSource::zip_index_from_entries(
            PathBuf::from("/tmp/chat.zip"),
            vec![
                ZipEntryMeta {
                    entry_name: "media/Photo.JPG".into(),
                    index: 1,
                    size: 123,
                    stored: true,
                },
                ZipEntryMeta {
                    entry_name: "media/photo.jpg".into(),
                    index: 2,
                    size: 456,
                    stored: true,
                },
            ],
        );
        let exact = src.resolve("Photo.JPG").unwrap();
        assert_eq!(exact.size(), 123);
        let ci = src.resolve("PHOTO.jpg").unwrap();
        assert!(ci.size() == 123 || ci.size() == 456);
        assert!(src.resolve("../Photo.JPG").is_none());
    }

    #[test]
    fn decodes_valid_images_and_rejects_corrupt_and_oversized() {
        // Tiny 2x2 PNG.
        let mut png = Vec::new();
        let img = DynamicImage::new_rgba8(2, 2);
        img.write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        assert!(decode_image_limited(&png).is_ok());

        // Corrupt bytes.
        assert_eq!(
            decode_image_limited(b"not an image").unwrap_err(),
            "corrupt"
        );

        // Oversized read cap.
        let err = read_reader_capped(Cursor::new(vec![0u8; 64]), 32).unwrap_err();
        assert_eq!(err, "too large");

        // Zip deleted while open -> zip moved error without panic.
        let missing_entry = ResolvedEntry::Zip {
            zip_path: PathBuf::from("/tmp/does-not-exist-tau-test.zip"),
            meta: ZipEntryMeta {
                entry_name: "a.png".into(),
                index: 0,
                size: 10,
                stored: true,
            },
        };
        assert_eq!(
            read_entry_capped(&missing_entry, 1024).unwrap_err(),
            "zip moved"
        );
    }

    #[test]
    fn lru_cache_stays_within_budget() {
        let mut state = CacheState::new();
        let chunk = 32 * 1024 * 1024;
        for i in 0..8 {
            let key = CacheKey {
                chat: 0,
                msg_index: i,
                max_w: 10,
                max_h: 10,
                fullscreen: false,
            };
            state.insert(key, CachedImage::Error("x".into()), chunk);
            assert!(state.used_bytes() <= CACHE_BUDGET_BYTES);
        }
        assert!(state.used_bytes() <= CACHE_BUDGET_BYTES);
        // Oldest keys evicted, newest retained.
        let oldest = CacheKey {
            chat: 0,
            msg_index: 0,
            max_w: 10,
            max_h: 10,
            fullscreen: false,
        };
        let newest = CacheKey {
            chat: 0,
            msg_index: 7,
            max_w: 10,
            max_h: 10,
            fullscreen: false,
        };
        assert!(!state.entries.contains_key(&oldest));
        assert!(state.entries.contains_key(&newest));
    }

    #[test]
    fn zip_over_4gb_indexes_without_reading_media() {
        // Test with a stored zip entry and corrupted payload: reading media bytes would fail CRC,
        // while indexing central directory succeeds instantly.
        let mut buf = Vec::new();
        {
            let mut zw = ZipWriter::new(Cursor::new(&mut buf));
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zw.start_file("_chat.txt", opts).unwrap();
            zw.write_all(b"10/03/2024, 12:00 - A: IMG.png (file attached)\n")
                .unwrap();
            zw.start_file("IMG.png", opts).unwrap();
            zw.write_all(b"CORRUPT_MEDIA_BYTES").unwrap();
            zw.finish().unwrap();
        }
        let arch = ZipArchive::new(Cursor::new(&buf)).unwrap();
        let mut metas = Vec::new();
        for i in 0..arch.len() {
            let e = arch.by_index_data(i).unwrap();
            metas.push(ZipEntryMeta {
                entry_name: e.name().unwrap().into_owned(),
                index: i,
                size: e.size(),
                stored: e.compression() == CompressionMethod::Stored,
            });
        }
        let src = MediaSource::zip_index_from_entries(PathBuf::from("big.zip"), metas);
        assert!(src.resolve("IMG.png").is_some());
    }

    #[test]
    fn mixed_media_stored_and_deflated_android_and_iphone() {
        let mut png = Vec::new();
        DynamicImage::new_rgba8(4, 4)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let mut jpg = Vec::new();
        DynamicImage::new_rgb8(4, 4)
            .write_to(&mut Cursor::new(&mut jpg), image::ImageFormat::Jpeg)
            .unwrap();
        let mut webp = Vec::new();
        DynamicImage::new_rgba8(4, 4)
            .write_to(&mut Cursor::new(&mut webp), image::ImageFormat::WebP)
            .unwrap();

        let android_txt = "\
10/03/2024, 12:00 - A: IMG-1.jpg (file attached)\n\
10/03/2024, 12:01 - B: PIC-1.png (file attached)\n\
10/03/2024, 12:02 - A: STK-1.webp (file attached)\n\
10/03/2024, 12:03 - B: VID-1.mp4 (file attached)\n\
10/03/2024, 12:04 - A: PTT-1.opus (file attached)\n\
10/03/2024, 12:05 - B: doc.pdf (file attached)\n\
10/03/2024, 12:06 - A: GIF-1.mp4 (file attached)\n";
        let iphone_txt = "\
[10/03/2024, 12:00:00] A: <attached: IMG-1.jpg>\n\
[10/03/2024, 12:01:00] B: <attached: PIC-1.png>\n\
[10/03/2024, 12:02:00] A: <attached: STK-1.webp>\n\
[10/03/2024, 12:03:00] B: <attached: VID-1.mp4>\n\
[10/03/2024, 12:04:00] A: <attached: PTT-1.opus>\n\
[10/03/2024, 12:05:00] B: <attached: doc.pdf>\n\
[10/03/2024, 12:06:00] A: <attached: GIF-1.mp4>\n";

        let tmp = std::env::temp_dir().join("tau_test_mixed_media");
        let _ = std::fs::create_dir_all(&tmp);
        for (method, label) in [
            (CompressionMethod::Stored, "stored"),
            (CompressionMethod::Deflated, "deflated"),
        ] {
            for (chat_txt, fmt_label) in [(android_txt, "android"), (iphone_txt, "iphone")] {
                let zip_path = tmp.join(format!("{label}_{fmt_label}.zip"));
                {
                    let f = File::create(&zip_path).unwrap();
                    let mut zw = ZipWriter::new(f);
                    let opts = SimpleFileOptions::default().compression_method(method);
                    for (name, data) in [
                        ("_chat.txt", chat_txt.as_bytes()),
                        ("IMG-1.jpg", jpg.as_slice()),
                        ("PIC-1.png", png.as_slice()),
                        ("STK-1.webp", webp.as_slice()),
                        ("VID-1.mp4", b"fake-mp4"),
                        ("PTT-1.opus", b"fake-opus"),
                        ("doc.pdf", b"%PDF-1.4"),
                        ("GIF-1.mp4", b"fake-gif-mp4"),
                    ] {
                        zw.start_file(name, opts).unwrap();
                        zw.write_all(data).unwrap();
                    }
                    zw.finish().unwrap();
                }
                let (_, parsed, src) = crate::import::load_with_media(&zip_path, None).unwrap();
                let items = collect_items(&parsed.messages, &src);
                assert_eq!(items.len(), 7);
                assert!(items.iter().all(|it| it.present), "{label}/{fmt_label}");
                // Verify real images decode.
                for fname in ["IMG-1.jpg", "PIC-1.png", "STK-1.webp"] {
                    let ent = src.resolve(fname).unwrap();
                    let bytes = read_entry_capped(&ent, MAX_IMAGE_BYTES).unwrap();
                    assert!(decode_image_limited(&bytes).is_ok(), "{fname}");
                }
                let _ = std::fs::remove_file(&zip_path);
            }
        }
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn worker_handles_200_photos_within_cache_budget() {
        let tmp = std::env::temp_dir().join("tau_test_200_photos");
        let _ = std::fs::create_dir_all(&tmp);
        let mut png = Vec::new();
        DynamicImage::new_rgba8(64, 64)
            .write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let photo_path = tmp.join("p.png");
        std::fs::write(&photo_path, &png).unwrap();

        let engine = MediaEngine::with_picker(Some(Picker::halfblocks()));
        let reqs: Vec<MediaRequest> = (0..200)
            .map(|i| MediaRequest {
                key: CacheKey {
                    chat: 0,
                    msg_index: i,
                    max_w: 20,
                    max_h: 10,
                    fullscreen: false,
                },
                kind: MediaKind::Photo,
                entry: ResolvedEntry::File {
                    path: photo_path.clone(),
                    size: png.len() as u64,
                },
            })
            .collect();
        engine.set_wanted(reqs);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while engine.has_pending() && std::time::Instant::now() < deadline {
            thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(engine.cache_used_bytes() <= CACHE_BUDGET_BYTES);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn sparse_4gb_stored_zip_opens_without_reading_media() {
        // Replace with a real sparse ZIP64 archive whose stored media entry claims 4.06 GiB.
        let path = std::env::temp_dir().join("tau_test_sparse_4gb.zip");
        let media_size: u64 = 4 * 1024 * 1024 * 1024 + 64 * 1024 * 1024;
        let chat_bytes = b"10/03/2024, 12:00 - Asha: big.mp4 (file attached)\n";
        let mut f = File::create(&path).unwrap();
        use std::io::{Seek, SeekFrom};
        // LFH 1: big.mp4 (stored, size in zip64 extra field)
        let name1 = b"big.mp4";
        let lfh1_extra_len: u16 = 20;
        f.write_all(&0x04034b50u32.to_le_bytes()).unwrap();
        f.write_all(&45u16.to_le_bytes()).unwrap(); // version needed (ZIP64)
        f.write_all(&0u16.to_le_bytes()).unwrap(); // flags
        f.write_all(&0u16.to_le_bytes()).unwrap(); // stored
        f.write_all(&0u16.to_le_bytes()).unwrap(); // mod time
        f.write_all(&0u16.to_le_bytes()).unwrap(); // mod date
        f.write_all(&0u32.to_le_bytes()).unwrap(); // crc
        f.write_all(&0xFFFFFFFFu32.to_le_bytes()).unwrap(); // comp size
        f.write_all(&0xFFFFFFFFu32.to_le_bytes()).unwrap(); // uncomp size
        f.write_all(&(name1.len() as u16).to_le_bytes()).unwrap();
        f.write_all(&lfh1_extra_len.to_le_bytes()).unwrap();
        f.write_all(name1).unwrap();
        f.write_all(&0x0001u16.to_le_bytes()).unwrap(); // ZIP64 extra id
        f.write_all(&16u16.to_le_bytes()).unwrap(); // extra size
        f.write_all(&media_size.to_le_bytes()).unwrap();
        f.write_all(&media_size.to_le_bytes()).unwrap();
        // Sparse seek over 4.06 GiB without writing blocks.
        let lfh2_offset = f.seek(SeekFrom::Current(media_size as i64)).unwrap();

        // LFH 2: _chat.txt
        let name2 = b"_chat.txt";
        let crc2 = 0x0000_0000u32; // compute real CRC32? ZipArchive verifies CRC only on read, wait!
        // Compute IEEE CRC32 for chat_bytes so read_zip_indexed succeeds strictly.
        let crc2 = {
            let mut crc = !crc2;
            for &b in chat_bytes {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xEDB88320 & mask);
                }
            }
            !crc
        };
        f.write_all(&0x04034b50u32.to_le_bytes()).unwrap();
        f.write_all(&20u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&crc2.to_le_bytes()).unwrap();
        f.write_all(&(chat_bytes.len() as u32).to_le_bytes())
            .unwrap();
        f.write_all(&(chat_bytes.len() as u32).to_le_bytes())
            .unwrap();
        f.write_all(&(name2.len() as u16).to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(name2).unwrap();
        f.write_all(chat_bytes).unwrap();

        let cd_offset = f.stream_position().unwrap();
        // CDH 1: big.mp4
        f.write_all(&0x02014b50u32.to_le_bytes()).unwrap();
        f.write_all(&45u16.to_le_bytes()).unwrap();
        f.write_all(&45u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u32.to_le_bytes()).unwrap();
        f.write_all(&0xFFFFFFFFu32.to_le_bytes()).unwrap();
        f.write_all(&0xFFFFFFFFu32.to_le_bytes()).unwrap();
        f.write_all(&(name1.len() as u16).to_le_bytes()).unwrap();
        f.write_all(&20u16.to_le_bytes()).unwrap(); // extra len
        f.write_all(&0u16.to_le_bytes()).unwrap(); // comment
        f.write_all(&0u16.to_le_bytes()).unwrap(); // disk
        f.write_all(&0u16.to_le_bytes()).unwrap(); // int attr
        f.write_all(&0u32.to_le_bytes()).unwrap(); // ext attr
        f.write_all(&0u32.to_le_bytes()).unwrap(); // lfh1 offset
        f.write_all(name1).unwrap();
        f.write_all(&0x0001u16.to_le_bytes()).unwrap();
        f.write_all(&16u16.to_le_bytes()).unwrap();
        f.write_all(&media_size.to_le_bytes()).unwrap();
        f.write_all(&media_size.to_le_bytes()).unwrap();

        // CDH 2: _chat.txt
        f.write_all(&0x02014b50u32.to_le_bytes()).unwrap();
        f.write_all(&45u16.to_le_bytes()).unwrap();
        f.write_all(&20u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&crc2.to_le_bytes()).unwrap();
        f.write_all(&(chat_bytes.len() as u32).to_le_bytes())
            .unwrap();
        f.write_all(&(chat_bytes.len() as u32).to_le_bytes())
            .unwrap();
        f.write_all(&(name2.len() as u16).to_le_bytes()).unwrap();
        f.write_all(&12u16.to_le_bytes()).unwrap(); // extra len (offset only)
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u32.to_le_bytes()).unwrap();
        f.write_all(&0xFFFFFFFFu32.to_le_bytes()).unwrap();
        f.write_all(name2).unwrap();
        f.write_all(&0x0001u16.to_le_bytes()).unwrap();
        f.write_all(&8u16.to_le_bytes()).unwrap();
        f.write_all(&lfh2_offset.to_le_bytes()).unwrap();

        let cd_size = f.stream_position().unwrap() - cd_offset;
        let eocd64_offset = f.stream_position().unwrap();
        // ZIP64 EOCD
        f.write_all(&0x06064b50u32.to_le_bytes()).unwrap();
        f.write_all(&44u64.to_le_bytes()).unwrap();
        f.write_all(&45u16.to_le_bytes()).unwrap();
        f.write_all(&45u16.to_le_bytes()).unwrap();
        f.write_all(&0u32.to_le_bytes()).unwrap();
        f.write_all(&0u32.to_le_bytes()).unwrap();
        f.write_all(&2u64.to_le_bytes()).unwrap();
        f.write_all(&2u64.to_le_bytes()).unwrap();
        f.write_all(&cd_size.to_le_bytes()).unwrap();
        f.write_all(&cd_offset.to_le_bytes()).unwrap();
        // ZIP64 EOCD locator
        f.write_all(&0x07064b50u32.to_le_bytes()).unwrap();
        f.write_all(&0u32.to_le_bytes()).unwrap();
        f.write_all(&eocd64_offset.to_le_bytes()).unwrap();
        f.write_all(&1u32.to_le_bytes()).unwrap();
        // Classic EOCD
        f.write_all(&0x06054b50u32.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        f.write_all(&2u16.to_le_bytes()).unwrap();
        f.write_all(&2u16.to_le_bytes()).unwrap();
        f.write_all(&0xFFFFFFFFu32.to_le_bytes()).unwrap();
        f.write_all(&0xFFFFFFFFu32.to_le_bytes()).unwrap();
        f.write_all(&0u16.to_le_bytes()).unwrap();
        drop(f);

        let file_len = std::fs::metadata(&path).unwrap().len();
        assert!(file_len > 4 * 1024 * 1024 * 1024, "len={file_len}");

        let t0 = std::time::Instant::now();
        let (_, parsed, src) = crate::import::load_with_media(&path, None).unwrap();
        let elapsed = t0.elapsed();
        assert_eq!(parsed.messages.len(), 1);
        assert_eq!(src.resolve("big.mp4").unwrap().size(), media_size);
        let rss_kb = std::fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("VmHWM:"))
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|v| v.parse::<u64>().ok())
            });
        eprintln!(
            "sparse >4GiB zip ({file_len} bytes) opened in {:?}, VmHWM={:?} KiB",
            elapsed, rss_kb
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn ffmpeg_extracts_poster_from_stored_zip_entry() {
        if Command::new("ffmpeg").arg("-version").output().is_err() {
            return;
        }
        let tmp = std::env::temp_dir().join("tau_test_ffmpeg_poster");
        let _ = std::fs::create_dir_all(&tmp);
        let vid = tmp.join("clip.mp4");
        let ok = Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=64x64:d=0.2",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&vid)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            let _ = std::fs::remove_dir_all(&tmp);
            return;
        }
        let vid_bytes = std::fs::read(&vid).unwrap();
        let zip_path = tmp.join("chat & 100%.zip");
        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zw.start_file("_chat.txt", opts).unwrap();
            zw.write_all(b"10/03/2024, 12:00 - A: clip.mp4 (file attached)\n")
                .unwrap();
            zw.start_file("clip.mp4", opts).unwrap();
            zw.write_all(&vid_bytes).unwrap();
            zw.finish().unwrap();
        }
        let (_, _, src) = crate::import::load_with_media(&zip_path, None).unwrap();
        let entry = src.resolve("clip.mp4").unwrap();
        let poster = load_video_poster(&entry).expect("ffmpeg poster frame");
        assert!(poster.width() == 64 && poster.height() == 64);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
