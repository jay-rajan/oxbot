//! Explore's ready-made bots: one Markdown file each in `catalog/`, built
//! in (see `catalog/README.md` for the format), plus any the family keeps
//! in the `catalog` folder of oxbot's data, which replace built-in ones
//! with the same name.

use std::path::Path;

use oxbot_protocol::ReadyBot;

/// The built-in ones: (key, file).
const BUILT_IN: &[(&str, &str)] = &[
    ("ai-at-work-news", include_str!("../catalog/ai-at-work-news.md")),
    ("ai-study-planner", include_str!("../catalog/ai-study-planner.md")),
    ("appointment-finder", include_str!("../catalog/appointment-finder.md")),
    ("bedtime-stories", include_str!("../catalog/bedtime-stories.md")),
    ("calorie-tracker", include_str!("../catalog/calorie-tracker.md")),
    ("day-out-planner", include_str!("../catalog/day-out-planner.md")),
    ("family-movie-finder", include_str!("../catalog/family-movie-finder.md")),
    ("fridge-to-groceries", include_str!("../catalog/fridge-to-groceries.md")),
    ("homework-helper", include_str!("../catalog/homework-helper.md")),
    ("home-organizer", include_str!("../catalog/home-organizer.md")),
    ("homework-tutor", include_str!("../catalog/homework-tutor.md")),
    ("insurance-claims", include_str!("../catalog/insurance-claims.md")),
    ("kids-learning-review", include_str!("../catalog/kids-learning-review.md")),
    ("lunchbox-ideas", include_str!("../catalog/lunchbox-ideas.md")),
    ("medicine-cabinet", include_str!("../catalog/medicine-cabinet.md")),
    ("post-promoter", include_str!("../catalog/post-promoter.md")),
    ("receipt-keeper", include_str!("../catalog/receipt-keeper.md")),
    ("school-email-watch", include_str!("../catalog/school-email-watch.md")),
    ("topic-researcher", include_str!("../catalog/topic-researcher.md")),
    ("trip-planner", include_str!("../catalog/trip-planner.md")),
    ("weekly-learning-brief", include_str!("../catalog/weekly-learning-brief.md")),
];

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
    (!bot.name.is_empty() && !bot.instructions.is_empty()).then_some(bot)
}

/// Every ready-made bot: the built-in ones and the family's own (from
/// `data_dir/catalog/*.md`), by shelf, then name.
#[must_use]
pub fn all(data_dir: Option<&Path>) -> Vec<ReadyBot> {
    let mut bots: Vec<ReadyBot> = BUILT_IN
        .iter()
        .filter_map(|(key, text)| parse(key, text))
        .collect();
    if let Some(dir) = data_dir
        && let Ok(entries) = std::fs::read_dir(dir.join("catalog"))
    {
        for path in entries.flatten().map(|e| e.path()) {
            let Some(key) = path
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|_| path.extension().is_some_and(|e| e == "md"))
            else {
                continue;
            };
            let Some(bot) = std::fs::read_to_string(&path)
                .ok()
                .and_then(|text| parse(key, &text))
            else {
                tracing::warn!(path = %path.display(), "not a ready-made bot; skipped");
                continue;
            };
            bots.retain(|b| b.key != bot.key);
            bots.push(bot);
        }
    }
    let shelf = |b: &ReadyBot| KINDS.iter().position(|k| *k == b.kind).unwrap_or(KINDS.len());
    bots.sort_by(|a, b| shelf(a).cmp(&shelf(b)).then_with(|| a.name.cmp(&b.name)));
    bots
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_file_in_the_folder_is_built_in_and_reads_whole() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("catalog");
        let mut on_disk: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .filter_map(|e| e.path().file_stem()?.to_str().map(str::to_owned))
            .filter(|k| k != "README")
            .collect();
        on_disk.sort();
        let mut built: Vec<&str> = BUILT_IN.iter().map(|(k, _)| *k).collect();
        built.sort_unstable();
        assert_eq!(on_disk, built, "list each catalog file in BUILT_IN");
        for (key, text) in BUILT_IN {
            let bot = parse(key, text).unwrap_or_else(|| panic!("{key} doesn't read"));
            assert!(KINDS.contains(&bot.kind.as_str()), "{key}: shelf {}", bot.kind);
            assert!(!bot.blurb.is_empty() && !bot.does.is_empty() && !bot.asks.is_empty(), "{key}");
            assert!(bot.uses.iter().all(|u| USES.contains(&u.as_str())), "{key}: {:?}", bot.uses);
            assert!(bot.instructions.len() > 200, "{key}: instructions too short");
            assert!(!bot.instructions.contains("## "), "{key}");
            // A bot with a page is told which layout to keep it in.
            if bot.view.is_some() {
                assert!(
                    ["calendar", "plan", "trail", "checklist", "cards", "reader"]
                        .iter()
                        .any(|l| bot.instructions.contains(&format!("the {l} layout (view.json)"))),
                    "{key}: say which layout its page uses"
                );
            }
        }
    }

    #[test]
    fn reads_a_file_and_a_familys_own_replaces_a_built_in_one() {
        let text = "+++\nname = \"Tutor\"\nkind = \"School\"\nblurb = \"Helps.\"\nuses = [\"photos\"]\n+++\n\n## What it does\n\n- Reads a photo.\n- Explains.\n\n## It asks first\n\n- The child's grade\n\n## Instructions\n\nYou help.\n\nKindly.\n";
        let bot = parse("tutor", text).unwrap();
        assert_eq!(bot.name, "Tutor");
        assert_eq!(bot.does, ["Reads a photo.", "Explains."]);
        assert_eq!(bot.asks, ["The child's grade"]);
        assert_eq!(bot.instructions, "You help.\n\nKindly.");
        assert!(parse("x", "no header").is_none());

        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("catalog")).unwrap();
        std::fs::write(
            dir.path().join("catalog/homework-tutor.md"),
            text.replace("Tutor", "Our Tutor"),
        )
        .unwrap();
        let all = all(Some(dir.path()));
        assert_eq!(all.len(), BUILT_IN.len());
        assert!(all.iter().any(|b| b.key == "homework-tutor" && b.name == "Our Tutor"));
        // By shelf: School first.
        assert_eq!(all[0].kind, "School");
    }
}
