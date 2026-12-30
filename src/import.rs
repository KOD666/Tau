use std::fs::File;
use std::io::{BufReader, ErrorKind, Read, Seek};
use std::path::Path;
use std::process::{Command, Stdio};

use anyhow::Context;
use zip::ZipArchive;

use crate::media::{MediaSource, ZipEntryMeta};
use crate::parse::{DateOrder, Parsed};
use zip::CompressionMethod;

const MAX_BYTES: u64 = 256 * 1024 * 1024;

pub fn load(path: &Path, order: Option<DateOrder>) -> anyhow::Result<(String, Parsed)> {
    let (name, parsed, _) = load_with_media(path, order)?;
    Ok((name, parsed))
}

pub fn load_with_media(
    path: &Path,
    order: Option<DateOrder>,
) -> anyhow::Result<(String, Parsed, MediaSource)> {
    load_with_cap(path, order, MAX_BYTES)
}

fn load_with_cap(
    path: &Path,
    order: Option<DateOrder>,
    cap: u64,
) -> anyhow::Result<(String, Parsed, MediaSource)> {
    let mut file =
        File::open(path).with_context(|| format!("failed to open {}", path.display()))?;
    if file.metadata()?.is_dir() {
        anyhow::bail!("that's a folder, tau needs the chat file inside it");
    }

    // Go by content, not extension: exports get renamed on their way off a phone.
    let mut magic = Vec::new();
    file.by_ref().take(5).read_to_end(&mut magic)?;
    file.rewind()?;
    let has_ext = |want: &str| {
        path.extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case(want))
    };

    let (chat_name, text, media) = if magic.starts_with(b"PK") || has_ext("zip") {
        let (entry_name, text, metas) = read_zip_indexed(BufReader::new(file), cap)?;
        let text = if entry_name.to_ascii_lowercase().ends_with(".md") {
            plain_markdown(&text)
        } else {
            text
        };
        let media = MediaSource::zip_index_from_entries(path.to_path_buf(), metas);
        (chat_name_from_zip(path, &entry_name), text, media)
    } else if magic == b"%PDF-" {
        (
            chat_name_from_path(path),
            read_pdf(file, cap)?,
            MediaSource::None,
        )
    } else {
        let text = read_text(BufReader::new(file), cap)?;
        let text = if has_ext("md") || has_ext("markdown") {
            plain_markdown(&text)
        } else {
            text
        };
        let media = path
            .parent()
            .map(|dir| {
                let dir = if dir.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    dir
                };
                MediaSource::from_folder(dir.to_path_buf())
            })
            .unwrap_or_default();
        (chat_name_from_path(path), text, media)
    };

    let parsed = crate::parse::parse(&text, order)?;
    Ok((chat_name, parsed, media))
}

fn plain_markdown(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        out.push_str(&crate::parse::plain_header(line));
        out.push('\n');
    }
    out
}

/// Text of a PDF via poppler's `pdftotext`, piped both ways so nothing touches the disk.
fn read_pdf(file: File, cap: u64) -> anyhow::Result<String> {
    let mut child = Command::new("pdftotext")
        .args(["-layout", "-enc", "UTF-8", "-", "-"])
        .stdin(Stdio::from(file))
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|err| match err.kind() {
            ErrorKind::NotFound => {
                anyhow::anyhow!("reading a PDF needs pdftotext, install poppler (poppler-utils)")
            }
            _ => anyhow::Error::new(err).context("failed to run pdftotext"),
        })?;
    let stdout = child.stdout.take().context("pdftotext gave no output")?;
    let text = read_text(stdout, cap);
    if text.is_err() {
        let _ = child.kill();
    }
    let status = child.wait()?;
    let text = text?;
    if !status.success() {
        anyhow::bail!("pdftotext could not read this PDF");
    }
    Ok(plain_pdf(&text))
}

/// Page layout adds indents, blank lines and form feeds that aren't part of the chat.
fn plain_pdf(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for line in text.lines() {
        let line = line.replace('\u{c}', "");
        let line = line.trim();
        if !line.is_empty() {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
fn read_zip<R: Read + Seek>(r: R, cap: u64) -> anyhow::Result<(String, String)> {
    let (name, text, _) = read_zip_indexed(r, cap)?;
    Ok((name, text))
}

fn read_zip_indexed<R: Read + Seek>(
    r: R,
    cap: u64,
) -> anyhow::Result<(String, String, Vec<ZipEntryMeta>)> {
    let mut archive = ZipArchive::new(r).context("failed to read zip archive")?;
    let mut best: Option<(u8, u64, usize, String)> = None;
    let mut metas = Vec::new();

    for idx in 0..archive.len() {
        let entry = archive.by_index_data(idx)?;
        if entry.is_dir() {
            continue;
        }

        let name = match entry.name() {
            Ok(n) => n.into_owned(),
            Err(_) => String::from_utf8_lossy(entry.name_raw()).into_owned(),
        };

        if name.ends_with('/') || name.ends_with('\\') {
            continue;
        }
        if name
            .split(['/', '\\'])
            .any(|seg| seg.eq_ignore_ascii_case("__MACOSX"))
        {
            continue;
        }

        let size = entry.size();
        let stored = entry.compression() == CompressionMethod::Stored;
        let base = entry_basename(&name);
        if chat_stem(base).is_none() {
            metas.push(ZipEntryMeta {
                entry_name: name,
                index: idx,
                size,
                stored,
            });
            continue;
        }

        let priority = if base.eq_ignore_ascii_case("_chat.txt") {
            2
        } else if base
            .as_bytes()
            .get(..13)
            .is_some_and(|p| p.eq_ignore_ascii_case(b"whatsapp chat"))
        {
            1
        } else {
            0
        };

        let replace = match &best {
            None => true,
            Some((best_prio, best_size, _, _)) => (priority, size) > (*best_prio, *best_size),
        };
        if replace {
            best = Some((priority, size, idx, name.clone()));
        }
        // Keep non-chat .txt/.md attachments indexed too (e.g., if a user sent a .txt file).
        metas.push(ZipEntryMeta {
            entry_name: name,
            index: idx,
            size,
            stored,
        });
    }

    let Some((_, _, best_idx, entry_name)) = best else {
        anyhow::bail!("no .txt or .md chat export found in zip archive");
    };

    let entry = archive.by_index(best_idx)?;
    let text = read_text(entry, cap)?;
    Ok((entry_name, text, metas))
}

fn read_text<R: Read>(r: R, cap: u64) -> anyhow::Result<String> {
    let mut buf = Vec::new();
    r.take(cap.saturating_add(1)).read_to_end(&mut buf)?;

    if (buf.len() as u64) > cap {
        if cap >= 1024 * 1024 && cap.is_multiple_of(1024 * 1024) {
            anyhow::bail!("chat export exceeds {} MiB limit", cap / (1024 * 1024));
        }
        anyhow::bail!("chat export exceeds {cap} byte limit");
    }

    let mut text = String::from_utf8(buf)
        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned());
    if text.starts_with('\u{feff}') {
        text.drain(..'\u{feff}'.len_utf8());
    }
    Ok(text)
}

fn entry_basename(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

/// The name without its extension, if the extension is one a chat can have inside a zip.
fn chat_stem(name: &str) -> Option<&str> {
    let (stem, ext) = name.rsplit_once('.')?;
    ["txt", "text", "md"]
        .iter()
        .any(|want| ext.eq_ignore_ascii_case(want))
        .then_some(stem)
}

fn chat_name_from_zip(zip_path: &Path, entry_name: &str) -> String {
    let base = entry_basename(entry_name);
    if base.eq_ignore_ascii_case("_chat.txt") {
        return chat_name_from_path(zip_path);
    }
    let stem = chat_stem(base).unwrap_or(base);
    let cleaned = clean_chat_name(stem);
    if cleaned.is_empty() {
        chat_name_from_path(zip_path)
    } else {
        cleaned
    }
}

fn chat_name_from_path(path: &Path) -> String {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("Chat");
    let cleaned = clean_chat_name(stem);
    if cleaned.is_empty() {
        "Chat".to_owned()
    } else {
        cleaned
    }
}

fn clean_chat_name(raw: &str) -> String {
    let no_ctrl: String = raw.chars().filter(|c| !c.is_control()).collect();
    let trimmed = no_ctrl.trim();

    for prefix in ["whatsapp chat with ", "whatsapp chat - "] {
        if let Some(head) = trimmed.as_bytes().get(..prefix.len())
            && head.eq_ignore_ascii_case(prefix.as_bytes())
        {
            return trimmed[prefix.len()..].trim().to_owned();
        }
    }

    trimmed.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;
    use zip::{CompressionMethod, ZipWriter};

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Vec::new();
        {
            let mut zw = ZipWriter::new(Cursor::new(&mut buf));
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
            for (name, data) in entries {
                if name.ends_with('/') {
                    zw.add_directory(*name, opts).unwrap();
                } else {
                    zw.start_file(*name, opts).unwrap();
                    zw.write_all(data).unwrap();
                }
            }
            zw.finish().unwrap();
        }
        buf
    }

    #[test]
    fn markdown_and_pdf_text_become_plain_exports() {
        let md = "# Chat\n\n- **18/07/2022, 17:16** - **Jeet:** hi *there*\n> [18/07/2022, 17:17:01] Arya: yo\n- a list item\n";
        let parsed = crate::parse::parse(&plain_markdown(md), None).unwrap();
        assert_eq!(parsed.people, vec!["Jeet", "Arya"]);
        assert_eq!(parsed.messages[0].text.as_ref(), "hi *there*");
        assert_eq!(parsed.messages[1].text.as_ref(), "yo\n- a list item");

        let pdf = "   18/07/2022, 17:16 - Jeet: hi\n\n   wrapped\n\u{c}   18/07/2022, 17:17 - Arya: yo\n\u{c}";
        let parsed = crate::parse::parse(&plain_pdf(pdf), None).unwrap();
        assert_eq!(parsed.messages[0].text.as_ref(), "hi\nwrapped");
        assert_eq!(parsed.messages[1].text.as_ref(), "yo");
    }

    #[test]
    fn picks_underscore_chat_txt_first() {
        let bytes = make_zip(&[
            ("other.txt", b"other"),
            ("WhatsApp Chat with A.txt", b"wa chat"),
            ("export/_chat.txt", b"chosen"),
        ]);
        let (name, text) = read_zip(Cursor::new(bytes), 1024).unwrap();
        assert_eq!(name, "export/_chat.txt");
        assert_eq!(text, "chosen");
    }

    #[test]
    fn picks_whatsapp_chat_txt_over_larger_other_txt() {
        let big_other = vec![b'x'; 500];
        let bytes = make_zip(&[
            ("large_notes.txt", &big_other),
            ("WhatsApp Chat with Hostel.txt", b"chosen"),
        ]);
        let (name, text) = read_zip(Cursor::new(bytes), 1024).unwrap();
        assert_eq!(name, "WhatsApp Chat with Hostel.txt");
        assert_eq!(text, "chosen");
    }

    #[test]
    fn picks_largest_txt_when_no_preferred_name() {
        let bytes = make_zip(&[("small.txt", b"hi"), ("big.txt", b"hello world, larger")]);
        let (name, text) = read_zip(Cursor::new(bytes), 1024).unwrap();
        assert_eq!(name, "big.txt");
        assert_eq!(text, "hello world, larger");
    }

    #[test]
    fn skips_directories_and_macosx_entries() {
        let bytes = make_zip(&[
            ("__MACOSX/_chat.txt", b"junk"),
            ("__MACOSX/WhatsApp Chat with Foo.txt", b"junk2"),
            ("folder.txt/", b""),
            ("actual.txt", b"real chat"),
        ]);
        let (name, text) = read_zip(Cursor::new(bytes), 1024).unwrap();
        assert_eq!(name, "actual.txt");
        assert_eq!(text, "real chat");
    }

    #[test]
    fn errors_when_zip_has_no_txt() {
        let bytes = make_zip(&[("photo.jpg", b"\xff\xd8\xff"), ("audio.opus", b"OggS")]);
        let err = read_zip(Cursor::new(bytes), 1024).unwrap_err();
        assert!(
            err.to_string().contains(".txt"),
            "expected clear .txt error, got: {err}"
        );
    }

    #[test]
    fn media_entries_are_never_read() {
        let mut bytes = make_zip(&[
            ("_chat.txt", b"good chat"),
            ("media.jpg", &vec![b'M'; 4096]),
        ]);
        // Corrupt the compressed/stored media payload or CRC in-place?
        // Even simpler: media.jpg is 4096 bytes which exceeds cap=64, AND let's also
        // test corrupting a stored media entry's payload bytes so reading it would fail CRC!
        let mut stored_buf = Vec::new();
        {
            let mut zw = ZipWriter::new(Cursor::new(&mut stored_buf));
            let opts = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
            zw.start_file("_chat.txt", opts).unwrap();
            zw.write_all(b"good chat").unwrap();
            zw.start_file("media.jpg", opts).unwrap();
            zw.write_all(b"UNIQUE_MEDIA_PAYLOAD_123456").unwrap();
            zw.finish().unwrap();
        }
        let needle = b"UNIQUE_MEDIA_PAYLOAD_123456";
        let pos = stored_buf
            .windows(needle.len())
            .position(|w| w == needle)
            .unwrap();
        stored_buf[pos] ^= 0xFF; // corrupt media CRC

        let (name, text) = read_zip(Cursor::new(stored_buf), 64).unwrap();
        assert_eq!(name, "_chat.txt");
        assert_eq!(text, "good chat");

        // Also check oversized media entry alongside tiny _chat.txt under small cap
        let (name2, text2) = read_zip(Cursor::new(bytes.split_off(0)), 64).unwrap();
        assert_eq!(name2, "_chat.txt");
        assert_eq!(text2, "good chat");
    }

    #[test]
    fn rejects_zip_entry_over_cap_even_when_header_lies() {
        // Create a deflated zip entry with 200 bytes, then lie in both local and central headers
        // claiming uncompressed size is 5 bytes.
        let payload = vec![b'A'; 200];
        let mut bytes = make_zip(&[("_chat.txt", &payload)]);

        // Patch local file header (signature PK\x03\x04): uncompressed size at offset 22..26
        let lfh_pos = bytes.windows(4).position(|w| w == b"PK\x03\x04").unwrap();
        bytes[lfh_pos + 22..lfh_pos + 26].copy_from_slice(&5u32.to_le_bytes());

        // Patch central directory header (signature PK\x01\x02): uncompressed size at offset 24..28
        let cdh_pos = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        bytes[cdh_pos + 24..cdh_pos + 28].copy_from_slice(&5u32.to_le_bytes());

        let err = read_zip(Cursor::new(bytes), 100).unwrap_err();
        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("limit") || msg.contains("large") || msg.contains("exceed"),
            "expected cap error, got: {err}"
        );
    }

    #[test]
    fn rejects_plain_txt_over_cap() {
        let data = vec![b'a'; 101];
        let err = read_text(Cursor::new(data), 100).unwrap_err();
        let msg = err.to_string().to_lowercase();
        assert!(
            msg.contains("limit") || msg.contains("large") || msg.contains("exceed"),
            "expected cap error, got: {err}"
        );

        let exact = vec![b'a'; 100];
        let text = read_text(Cursor::new(exact), 100).unwrap();
        assert_eq!(text.len(), 100);
    }

    #[test]
    fn replaces_invalid_utf8_and_drops_bom() {
        let mut raw = Vec::from("\u{feff}".as_bytes());
        raw.extend_from_slice(b"hello ");
        raw.extend_from_slice(&[0xff, 0xfe]);
        raw.extend_from_slice(b" world");

        let bytes = make_zip(&[("_chat.txt", &raw)]);
        let (_, text) = read_zip(Cursor::new(bytes), 1024).unwrap();
        assert!(!text.starts_with('\u{feff}'));
        assert!(text.starts_with("hello "));
        assert!(text.contains('\u{fffd}'));
        assert!(text.ends_with(" world"));
    }

    #[test]
    fn load_txt_and_zip_extract_names_and_enforce_cap() {
        let tmp_dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test_import_tmp");
        std::fs::create_dir_all(&tmp_dir).unwrap();

        let sample = "\u{feff}12/01/2024, 10:00 - Alice: hi\n12/01/2024, 10:01 - Bob: yo\n";

        let txt_path = tmp_dir.join("WhatsApp Chat with Hostel Gang.txt");
        std::fs::write(&txt_path, sample).unwrap();
        let (name, parsed) = load(&txt_path, None).unwrap();
        assert_eq!(name, "Hostel Gang");
        assert_eq!(parsed.messages.len(), 2);

        let zip_path = tmp_dir.join("WhatsApp Chat - Hostel Gang.zip");
        let zip_bytes = make_zip(&[("export/_chat.txt", sample.as_bytes())]);
        std::fs::write(&zip_path, zip_bytes).unwrap();
        let (zname, zparsed) = load(&zip_path, None).unwrap();
        assert_eq!(zname, "Hostel Gang");
        assert_eq!(zparsed.messages.len(), 2);

        let named_entry_zip = tmp_dir.join("Archive.zip");
        let zip_bytes2 = make_zip(&[("WhatsApp Chat with Release Crew.txt", sample.as_bytes())]);
        std::fs::write(&named_entry_zip, zip_bytes2).unwrap();
        let (ename, _) = load(&named_entry_zip, None).unwrap();
        assert_eq!(ename, "Release Crew");

        assert_eq!(MAX_BYTES, 256 * 1024 * 1024);
        let over_cap_txt = tmp_dir.join("too_big.txt");
        std::fs::write(&over_cap_txt, vec![b'x'; 128]).unwrap();
        let err = load_with_cap(&over_cap_txt, None, 64).unwrap_err();
        assert!(err.to_string().contains("64 byte limit"), "got: {err}");

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
