//! Files a bot names in its reply ("Saved to /var/lib/oxbot/bots/x/work/
//! downloads/a.pdf", "downloads/a.pdf") become files the person can open or
//! save: the reply shows the file's name instead of the path, and a
//! [`EventKind::BotFiles`] entry under it carries them.

use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;

use oxbot_protocol::{Attachment, AttachmentKind, EventKind};

use super::{Hub, HubError};
use crate::id::BotId;

/// The most files one reply hands over.
const MOST: usize = 12;
/// The bot's own page files, never handed over.
const OWN: [&str; 3] = ["view.md", "view.json", "AGENTS.md"];

/// What a file is, from its name.
fn kind_of(name: &str) -> AttachmentKind {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "heic" | "heif" => AttachmentKind::Image,
        "pdf" => AttachmentKind::Pdf,
        "txt" | "md" | "csv" | "json" => AttachmentKind::Text,
        "xls" | "xlsx" | "ods" => AttachmentKind::Sheet,
        "ppt" | "pptx" | "odp" => AttachmentKind::Slides,
        "mp4" | "mov" | "webm" => AttachmentKind::Video,
        _ => AttachmentKind::Document,
    }
}

/// The paths in `text`: runs between spaces, quotes, brackets and
/// backticks, without the punctuation that ends a sentence.
fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| c.is_whitespace() || "`()[]<>\"'|".contains(c))
        .map(|t| t.trim_end_matches(['.', ',', ';', ':', '!', '?', '*']).trim_start_matches('*'))
        .filter(|t| !t.is_empty() && !t.contains("://"))
}

/// The files in `work` that `text` names: each one's path as written and
/// its path inside `work`. Only real files inside `work`, each once.
fn named(work: &Path, text: &str) -> Vec<(String, String)> {
    let Ok(root) = work.canonicalize() else { return Vec::new() };
    let prefix = format!("{}/", work.display());
    let mut found: Vec<(String, String)> = Vec::new();
    for token in tokens(text) {
        let rel = if let Some(rest) = token.strip_prefix(&prefix) {
            rest
        } else if token.starts_with('/') || token.starts_with('~') {
            continue;
        } else {
            token.trim_start_matches("./")
        };
        // A bare word is a file only with a dot in its name.
        if rel.is_empty() || !rel.rsplit('/').next().unwrap_or("").contains('.') {
            continue;
        }
        let Ok(path) = root.join(rel).canonicalize() else { continue };
        let Ok(inside) = path.strip_prefix(&root) else { continue };
        let inside = inside.to_string_lossy().into_owned();
        if !path.is_file() || OWN.contains(&inside.as_str()) {
            continue;
        }
        if !found.iter().any(|(_, r)| *r == inside) {
            found.push((token.to_owned(), inside));
        } else if !found.iter().any(|(t, _)| t == token) {
            // The same file written another way: still shown by name.
            found.push((token.to_owned(), inside));
        }
        if found.len() >= MOST * 2 {
            break;
        }
    }
    found
}

/// `text` with every named file's path shown as its name, and the files.
pub(super) fn files_in(work: &Path, text: &str) -> (String, Vec<Attachment>) {
    let found = named(work, text);
    let mut text = text.to_owned();
    let mut files: Vec<Attachment> = Vec::new();
    // Longest first, so a path never loses a part another path shares.
    let mut by_length = found.clone();
    by_length.sort_by_key(|(t, _)| std::cmp::Reverse(t.len()));
    for (token, inside) in &by_length {
        let name = inside.rsplit('/').next().unwrap_or(inside);
        if token.contains('/') {
            text = text.replace(token.as_str(), name);
        }
    }
    for (_, inside) in found {
        if files.iter().any(|f| f.path == inside) || files.len() >= MOST {
            continue;
        }
        let name = inside.rsplit('/').next().unwrap_or(&inside).to_owned();
        let size = std::fs::metadata(work.join(&inside)).map_or(0, |m| m.len());
        files.push(Attachment {
            id: uuid::Uuid::new_v4().simple().to_string(),
            kind: kind_of(&name),
            name,
            size,
            path: inside,
            readable: None,
            frames: 0,
            note: None,
            private: false,
            filed: None,
            thumb: None,
        });
    }
    (text, files)
}

impl Hub {
    /// Records `bot`'s reply `text`, its named files shown by name, and
    /// the files under it for the person to open.
    pub(super) fn record_reply(&self, bot: &BotId, work: &Path, text: &str) -> Result<(), HubError> {
        let (text, files) = files_in(work, text);
        self.record(bot, EventKind::AssistantMessage { text })?;
        if !files.is_empty() {
            self.record(bot, EventKind::BotFiles { files })?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn work() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("bots/math/work");
        std::fs::create_dir_all(work.join("downloads")).unwrap();
        std::fs::write(work.join("downloads/2021Gauss7Contest.pdf"), b"%PDF-1.4").unwrap();
        std::fs::write(work.join("notes.txt"), b"hi").unwrap();
        std::fs::write(work.join("view.md"), b"# page").unwrap();
        (dir, work)
    }

    #[test]
    fn a_saved_file_is_handed_over_and_shown_by_name() {
        let (_d, work) = work();
        let text = format!(
            "- **2021 Gauss:** Saved to `{}/downloads/2021Gauss7Contest.pdf` (Online Link [7])",
            work.display()
        );
        let (shown, files) = files_in(&work, &text);
        assert_eq!(shown, "- **2021 Gauss:** Saved to `2021Gauss7Contest.pdf` (Online Link [7])");
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].name, "2021Gauss7Contest.pdf");
        assert_eq!(files[0].path, "downloads/2021Gauss7Contest.pdf");
        assert_eq!(files[0].kind, AttachmentKind::Pdf);
        assert_eq!(files[0].size, 8);
    }

    #[test]
    fn a_path_inside_the_folder_counts_once_however_written() {
        let (_d, work) = work();
        let (shown, files) = files_in(&work, "See downloads/2021Gauss7Contest.pdf and ./notes.txt. Also downloads/2021Gauss7Contest.pdf.");
        assert_eq!(shown, "See 2021Gauss7Contest.pdf and notes.txt. Also 2021Gauss7Contest.pdf.");
        assert_eq!(files.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["2021Gauss7Contest.pdf", "notes.txt"]);
    }

    #[test]
    fn nothing_outside_the_folder_missing_or_its_own_page() {
        let (d, work) = work();
        std::fs::write(d.path().join("secret.txt"), b"no").unwrap();
        let text = format!(
            "{} ../../../secret.txt /etc/hosts gone.pdf view.md https://cemc.uwaterloo.ca/a.pdf",
            d.path().join("secret.txt").display()
        );
        let (shown, files) = files_in(&work, &text);
        assert!(files.is_empty(), "{files:?}");
        assert_eq!(shown, text);
    }
}
