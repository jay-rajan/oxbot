//! Explore's ready-made bots. They live in their own public repo
//! ([`REPO`], one Markdown file each; its `FORMAT.md` describes them), not
//! in the app: the home downloads them now and then into
//! `data_dir/ready-bots/` (see `oxbot::ready_bots`) and Explore shows that
//! copy. A family can keep their own files in the `catalog` folder of
//! oxbot's data; one there replaces a downloaded one with the same name.

use std::collections::BTreeMap;
use std::path::Path;

use oxbot_protocol::ReadyBot;

/// The repo the ready-made bots come from.
pub const REPO: &str = "jay-rajan/oxbot-bots";
/// The folder in oxbot's data that holds the downloaded copy.
pub const CACHE_DIR: &str = "ready-bots";
/// In [`CACHE_DIR`]: each file's version, by key.
const INDEX: &str = "index.json";
/// The version Explore gives a family's own file.
pub const OWN: &str = "own";
/// A bot's file is at most this big.
pub const MAX_FILE: usize = 64 * 1024;

/// The shelves, in the order Explore shows them.
pub const KINDS: &[&str] = &["School", "Learning", "Home", "Health", "Fun", "Work"];

/// What `uses` may say.
pub const USES: &[&str] = &[
    "web",
    "photos",
    "schedule",
    "accounts",
    "files",
    "calendar",
    "groceries",
    "records",
];

/// The header between the `+++` lines.
#[derive(serde::Deserialize)]
struct Head {
    name: String,
    kind: String,
    #[serde(default)]
    blurb: String,
    #[serde(default)]
    uses: Vec<String>,
    /// Its page beside its chat, if it has one (e.g. `Plan`).
    #[serde(default)]
    view: Option<String>,
}

/// Reads one bot's file; `None` if it isn't one (no header, no name, or no
/// instructions).
#[must_use]
pub fn parse(key: &str, text: &str) -> Option<ReadyBot> {
    let text = text.replace("\r\n", "\n");
    let rest = text.trim_start().strip_prefix("+++\n")?;
    let (head, body) = rest.split_once("\n+++")?;
    let head: Head = toml::from_str(head).ok()?;
    let mut bot = ReadyBot {
        key: key.to_owned(),
        name: head.name.trim().to_owned(),
        kind: head.kind.trim().to_owned(),
        blurb: head.blurb.trim().to_owned(),
        uses: head.uses,
        view: head.view.map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()),
        ..ReadyBot::default()
    };
    // The sections, by their `## ` headings.
    let mut section = String::new();
    let mut instructions = Vec::new();
    for line in body.lines() {
        if let Some(title) = line.strip_prefix("## ") {
            section = title.trim().to_lowercase();
            continue;
        }
        match section.as_str() {
            "instructions" => instructions.push(line),
            "what it does" | "it asks first" => {
                if let Some(item) = line.trim_start().strip_prefix("- ") {
                    let list = if section == "what it does" {
                        &mut bot.does
                    } else {
                        &mut bot.asks
                    };
                    list.push(item.trim().to_owned());
                }
            }
            _ => {}
        }
    }
    instructions.join("\n").trim().clone_into(&mut bot.instructions);
    // A page people can keep by hand: useful without AI.
    bot.manual = bot.view.is_some()
        && ["checklist", "plan", "calendar", "cards"]
            .iter()
            .any(|l| bot.instructions.contains(&format!("the {l} layout (view.json)")));
    (!bot.name.is_empty() && !bot.instructions.is_empty()).then_some(bot)
}

/// Why a downloaded file isn't taken, if it isn't: it doesn't read, sits
/// on no shelf, uses something oxbot doesn't know, or has a page without
/// saying which layout it's in.
///
/// # Errors
/// What's wrong, in words.
pub fn check(key: &str, text: &str) -> Result<ReadyBot, String> {
    if text.len() > MAX_FILE {
        return Err(format!("{key}: larger than {MAX_FILE} bytes"));
    }
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
        return Err(format!("{key}: a key is lowercase letters, digits and dashes"));
    }
    let bot = parse(key, text).ok_or_else(|| format!("{key}: no header, name or instructions"))?;
    if !KINDS.contains(&bot.kind.as_str()) {
        return Err(format!("{key}: no shelf called {}", bot.kind));
    }
    if let Some(u) = bot.uses.iter().find(|u| !USES.contains(&u.as_str())) {
        return Err(format!("{key}: uses {u}, which oxbot doesn't know"));
    }
    if bot.blurb.is_empty() || bot.does.is_empty() || bot.asks.is_empty() {
        return Err(format!("{key}: a blurb, what it does and what it asks are needed"));
    }
    if bot.instructions.contains("## ") {
        return Err(format!("{key}: a heading inside the instructions"));
    }
    if bot.view.is_some()
        && !["calendar", "plan", "trail", "checklist", "cards", "reader"]
            .iter()
            .any(|l| bot.instructions.contains(&format!("the {l} layout (view.json)")))
    {
        return Err(format!("{key}: say which layout its page uses"));
    }
    Ok(bot)
}

/// The downloaded copy's versions, by key (empty before the first
/// download).
#[must_use]
pub fn versions(data_dir: &Path) -> BTreeMap<String, String> {
    std::fs::read_to_string(data_dir.join(CACHE_DIR).join(INDEX))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// Replaces the downloaded copy with `files` (key, version, text), all at
/// once: a new folder, then swapped in.
///
/// # Errors
/// The folder can't be written.
pub fn keep(data_dir: &Path, files: &[(String, String, String)]) -> std::io::Result<()> {
    let dir = data_dir.join(CACHE_DIR);
    let fresh = data_dir.join(format!("{CACHE_DIR}.new"));
    let _ = std::fs::remove_dir_all(&fresh);
    std::fs::create_dir_all(&fresh)?;
    let mut index = BTreeMap::new();
    for (key, version, text) in files {
        std::fs::write(fresh.join(format!("{key}.md")), text)?;
        index.insert(key.clone(), version.clone());
    }
    std::fs::write(fresh.join(INDEX), serde_json::to_string_pretty(&index).unwrap_or_default())?;
    let old = data_dir.join(format!("{CACHE_DIR}.old"));
    let _ = std::fs::remove_dir_all(&old);
    if dir.exists() {
        std::fs::rename(&dir, &old)?;
    }
    std::fs::rename(&fresh, &dir)?;
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

/// The bots in one folder of `.md` files, each with its version from
/// `version`.
fn read_dir(dir: &Path, version: impl Fn(&str) -> String) -> Vec<ReadyBot> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut bots = Vec::new();
    for path in entries.flatten().map(|e| e.path()) {
        let Some(key) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .filter(|_| path.extension().is_some_and(|e| e == "md"))
        else {
            continue;
        };
        if let Some(bot) = std::fs::read_to_string(&path).ok().and_then(|text| parse(key, &text)) {
            bots.push(ReadyBot {
                version: version(key),
                ..bot
            });
        } else {
            tracing::warn!(path = %path.display(), "not a ready-made bot; skipped");
        }
    }
    bots
}

/// Every ready-made bot: the downloaded ones and the family's own (from
/// `data_dir/catalog/*.md`), by shelf, then name. None before the first
/// download, unless the family has their own.
#[must_use]
pub fn all(data_dir: Option<&Path>) -> Vec<ReadyBot> {
    let Some(data_dir) = data_dir else {
        return Vec::new();
    };
    let versions = versions(data_dir);
    let mut bots = read_dir(&data_dir.join(CACHE_DIR), |k| {
        versions.get(k).cloned().unwrap_or_default()
    });
    for own in read_dir(&data_dir.join("catalog"), |_| OWN.to_owned()) {
        bots.retain(|b| b.key != own.key);
        bots.push(own);
    }
    let shelf = |b: &ReadyBot| KINDS.iter().position(|k| *k == b.kind).unwrap_or(KINDS.len());
    bots.sort_by(|a, b| shelf(a).cmp(&shelf(b)).then_with(|| a.name.cmp(&b.name)));
    bots
}

#[cfg(test)]
mod tests {
    use super::*;

    const TUTOR: &str = "+++\nname = \"Tutor\"\nkind = \"School\"\nblurb = \"Helps.\"\nuses = [\"photos\"]\n+++\n\n## What it does\n\n- Reads a photo.\n- Explains.\n\n## It asks first\n\n- The child's grade\n\n## Instructions\n\nYou help.\n\nKindly.\n";

    #[test]
    fn reads_a_file() {
        let bot = parse("tutor", TUTOR).unwrap();
        assert_eq!(bot.name, "Tutor");
        assert_eq!(bot.does, ["Reads a photo.", "Explains."]);
        assert_eq!(bot.asks, ["The child's grade"]);
        assert_eq!(bot.instructions, "You help.\n\nKindly.");
        assert!(parse("x", "no header").is_none());
    }

    #[test]
    fn a_download_is_checked_before_it_is_kept() {
        assert!(check("homework-tutor", TUTOR).is_ok());
        assert!(check("../etc", TUTOR).is_err(), "keys are plain names");
        assert!(check("tutor", &TUTOR.replace("School", "Garden")).unwrap_err().contains("shelf"));
        assert!(check("tutor", &TUTOR.replace("photos", "money")).unwrap_err().contains("money"));
        let paged = TUTOR.replace("uses = [", "view = \"Plan\"\nuses = [");
        assert!(check("tutor", &paged).unwrap_err().contains("layout"));
        assert!(check("tutor", &"x".repeat(MAX_FILE + 1)).is_err());
    }

    #[test]
    fn the_downloaded_copy_is_shown_and_a_familys_own_replaces_one() {
        let dir = tempfile::tempdir().unwrap();
        assert!(all(Some(dir.path())).is_empty(), "nothing before the first download");
        keep(
            dir.path(),
            &[
                ("homework-tutor".into(), "v1".into(), TUTOR.to_owned()),
                ("trip".into(), "v2".into(), TUTOR.replace("Tutor", "Trip").replace("School", "Fun")),
            ],
        )
        .unwrap();
        let got = all(Some(dir.path()));
        assert_eq!(got.iter().map(|b| (b.key.as_str(), b.version.as_str())).collect::<Vec<_>>(), [("homework-tutor", "v1"), ("trip", "v2")]);
        // A second download replaces the first whole.
        keep(dir.path(), &[("trip".into(), "v3".into(), TUTOR.replace("School", "Fun"))]).unwrap();
        assert_eq!(versions(dir.path()).into_iter().collect::<Vec<_>>(), [("trip".to_owned(), "v3".to_owned())]);
        std::fs::create_dir(dir.path().join("catalog")).unwrap();
        std::fs::write(dir.path().join("catalog/trip.md"), TUTOR.replace("Tutor", "Our Trip")).unwrap();
        let got = all(Some(dir.path()));
        assert_eq!(got.len(), 1);
        assert_eq!((got[0].name.as_str(), got[0].version.as_str()), ("Our Trip", OWN));
    }
}
