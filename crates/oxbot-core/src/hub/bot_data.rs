//! The tools of a bot whose page is kept as rows (`store::bot_data`):
//! each change is checked as it's made, so the page can't be left broken,
//! and every device showing it hears at once.

use oxbot_protocol::ServerMsg;
use serde_json::Value;

use super::Hub;
use crate::id::BotId;
use crate::store::Document;
use crate::tools;

/// Beside a bot's page files: touched when its rows change, so the turn's
/// page check (`checkpoints::page_changed_at`) sees the page was updated.
pub(super) const TOUCHED: &str = ".page-touched";

impl Hub {
    /// Whether `bot`'s page is kept as documents.
    pub(super) fn keeps_documents(&self, bot: &BotId) -> bool {
        self.store
            .bot_page(bot.as_str())
            .ok()
            .flatten()
            .is_some_and(|p| p.kind == "documents")
    }

    /// The page changed: every device showing it, and the turn's check.
    fn page_rows_changed(&self, bot: &BotId) {
        if let Ok(b) = self.bot(bot.as_str()) {
            let _ = std::fs::create_dir_all(b.work_dir());
            let _ = std::fs::write(b.work_dir().join(TOUCHED), b"");
        }
        let _ = self.updates.send(ServerMsg::BotViewChanged { bot: bot.to_string() });
    }

    /// Runs one of the document tools (`tools::DOC_TOOLS`) as `bot`.
    pub(super) fn documents_tool(&self, bot: &BotId, tool: &str, args: &Value) -> (bool, String) {
        let text = |k: &str| tools::text_arg(args, k).trim().to_owned();
        let id = bot.as_str();
        match tool {
            tools::DOC_ADD_TOOL => {
                let pages: Vec<String> = match args.get("pages") {
                    Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
                    Some(Value::String(s)) => vec![s.clone()],
                    _ => Vec::new(),
                };
                if pages.iter().all(|p| p.trim().is_empty()) {
                    return (false, "doc_add needs its text, in pages.".to_owned());
                }
                let doc = Document {
                    id: text("id"),
                    collection: text("collection"),
                    number: args.get("number").and_then(Value::as_i64),
                    title: text("title"),
                    note: text("note"),
                    pages,
                    day: Some(text("day")).filter(|d| !d.is_empty()),
                    created_ms: 0,
                };
                let existed = self.store.document(id, &doc.id).ok().flatten().is_some();
                match self.store.put_document(id, &doc) {
                    Ok(()) => {
                        self.page_rows_changed(bot);
                        let did = if existed { "Changed" } else { "Added" };
                        (true, format!("{did} \"{}\" on your page; the family sees it now.", doc.title))
                    }
                    Err(err) => (false, format!("{err} Nothing was changed.")),
                }
            }
            tools::DOC_LIST_TOOL => {
                let limit = args.get("limit").and_then(Value::as_u64).map_or(20, |n| u32::try_from(n.clamp(1, 200)).unwrap_or(20));
                let collection = Some(text("collection")).filter(|c| !c.is_empty());
                match self.store.documents(id, collection.as_deref(), limit) {
                    Ok(docs) if docs.is_empty() => (true, "No documents on your page yet.".to_owned()),
                    Ok(docs) => (
                        true,
                        docs.iter()
                            .map(|d| {
                                let series = match (d.collection.as_str(), d.number) {
                                    ("", _) => String::new(),
                                    (c, Some(n)) => format!(" · {c}, #{n}"),
                                    (c, None) => format!(" · {c}"),
                                };
                                format!("- {} — {}{series} ({} pages)", d.id, d.title, d.pages.len())
                            })
                            .collect::<Vec<_>>()
                            .join("\n"),
                    ),
                    Err(err) => (false, format!("Couldn't read your page: {err}")),
                }
            }
            tools::DOC_READ_TOOL => match self.store.document(id, &text("id")) {
                Ok(Some(d)) => (true, format!("{}\n\n{}", d.title, d.pages.join("\n\n"))),
                Ok(None) => (false, format!("There's no document \"{}\".", text("id"))),
                Err(err) => (false, format!("Couldn't read it: {err}")),
            },
            tools::DOC_REMOVE_TOOL => match self.store.remove_document(id, &text("id")) {
                Ok(true) => {
                    self.page_rows_changed(bot);
                    (true, "Taken off your page.".to_owned())
                }
                Ok(false) => (false, format!("There's no document \"{}\".", text("id"))),
                Err(err) => (false, format!("Couldn't change your page: {err}")),
            },
            tools::PAGE_SET_TOOL => {
                let Ok(Some(mut page)) = self.store.bot_page(id) else {
                    return (false, "Your page isn't kept as rows.".to_owned());
                };
                if args.get("title").is_some() {
                    page.title = text("title");
                }
                if args.get("subtitle").is_some() {
                    page.subtitle = text("subtitle");
                }
                if args.get("badge").is_some() {
                    let mut extra = if page.extra.is_object() { page.extra.clone() } else { serde_json::json!({}) };
                    if text("badge").is_empty() {
                        extra.as_object_mut().map(|m| m.remove("badge"));
                    } else {
                        extra["badge"] = serde_json::json!({ "text": text("badge"), "tone": "ok" });
                    }
                    page.extra = extra;
                }
                match self.store.set_bot_page(id, &page) {
                    Ok(()) => {
                        self.page_rows_changed(bot);
                        (true, "Your page's heading is set.".to_owned())
                    }
                    Err(err) => (false, format!("{err}")),
                }
            }
            _ => (false, "unknown tool".to_owned()),
        }
    }
}

/// The episode number in `text` ("Episode 5 — …", "… · episode 5").
fn episode_number(text: &str) -> Option<i64> {
    let lower = text.to_lowercase();
    let at = lower.find("episode ")? + "episode ".len();
    let digits: String = lower[at..].chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// A short id from a title (`Episode 5 — The Beetle` → `episode-5-the-beetle`).
fn slug(title: &str) -> String {
    let mut out = String::new();
    for c in title.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').chars().take(60).collect()
}

fn pages_of(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .unwrap_or_default()
}

/// A reader page (its `view.json`) as documents: tonight's story and every
/// episode kept in its tabs, oldest first, tonight's last (newest).
#[must_use]
pub fn reader_documents(page: &Value) -> Vec<Document> {
    let mut docs: Vec<Document> = Vec::new();
    for tab in page["tabs"].as_array().into_iter().flatten() {
        let other = tab["label"].as_str().is_some_and(|l| l.to_lowercase().contains("other"));
        for section in tab["sections"].as_array().into_iter().flatten() {
            let collection = if other { String::new() } else { section["title"].as_str().unwrap_or_default().to_owned() };
            for item in section["items"].as_array().into_iter().flatten() {
                let title = item["title"].as_str().unwrap_or_default().trim().to_owned();
                if title.is_empty() || docs.iter().any(|d| d.title == title) {
                    continue;
                }
                let sub = item["sub"].as_str().unwrap_or_default();
                docs.push(Document {
                    id: item["id"].as_str().map_or_else(|| slug(&title), str::to_owned),
                    collection: collection.clone(),
                    number: episode_number(&title).or_else(|| episode_number(sub)),
                    note: String::new(),
                    pages: pages_of(&item["pages"]),
                    title,
                    day: None,
                    created_ms: 0,
                });
            }
        }
    }
    // Episodes in order within each series, so the oldest is first kept.
    docs.sort_by_key(|d| (d.collection.clone(), d.number.unwrap_or(i64::MAX)));
    let story = &page["story"];
    if let Some(title) = story["title"].as_str().filter(|t| !t.trim().is_empty()) {
        let series = story["series"].as_str().unwrap_or_default();
        let collection = series.split(" · ").next().unwrap_or_default().trim().to_owned();
        let number = episode_number(series).or_else(|| episode_number(title));
        let tonight = Document {
            id: String::new(),
            collection,
            number,
            title: title.trim().to_owned(),
            note: story["note"].as_str().unwrap_or_default().to_owned(),
            pages: pages_of(&story["pages"]),
            day: None,
            created_ms: 0,
        };
        // Already in a tab: it takes that one's place, with the fuller text.
        let same = docs.iter().position(|d| d.title == tonight.title || (d.number.is_some() && d.number == tonight.number && d.collection == tonight.collection));
        let mut tonight = tonight;
        if let Some(i) = same {
            let old = docs.remove(i);
            tonight.id = old.id;
            if tonight.pages.is_empty() {
                tonight.pages = old.pages;
            }
        }
        if tonight.id.is_empty() {
            tonight.id = slug(&tonight.title);
        }
        docs.push(tonight);
    }
    // First kept in this order: the newest is tonight's.
    for (i, d) in docs.iter_mut().enumerate() {
        d.created_ms = i64::try_from(i).unwrap_or(0) + 1;
    }
    docs
}

impl Hub {
    /// A hand edit (from the app) on a page kept as documents: removing a
    /// page of the newest one, or a whole document; anything else is the
    /// bot's to do.
    pub(super) fn edit_documents(&self, bot: &BotId, edit: &oxbot_protocol::ViewEdit) -> Result<(), super::HubError> {
        use oxbot_protocol::ViewEdit;
        let id = bot.as_str();
        match edit {
            ViewEdit::RemovePage { index } => {
                let Some(mut doc) = self.store.documents(id, None, 1)?.into_iter().next() else {
                    return Ok(());
                };
                let i = usize::try_from(*index).unwrap_or(usize::MAX);
                if i < doc.pages.len() {
                    doc.pages.remove(i);
                    self.store.put_document(id, &doc)?;
                }
                Ok(())
            }
            ViewEdit::Remove { item } => {
                self.store.remove_document(id, item)?;
                Ok(())
            }
            _ => Err(super::HubError::NotAllowed("Ask the bot to change this page.".into())),
        }
    }

    /// Moves a bot's reader page from its file into rows, once: its
    /// documents and its heading. The file stays as it was (not read any
    /// more). Other layouts keep their file for now.
    pub(super) fn import_page(&self, bot: &crate::bot::Bot) {
        if bot.view.is_none() || matches!(self.store.bot_page(bot.id.as_str()), Ok(Some(_)) | Err(_)) {
            return;
        }
        let Ok(text) = std::fs::read_to_string(bot.view_data_file()) else {
            // No page yet, and its instructions name the reader: it starts
            // on documents, never writing a file.
            if bot.instructions.contains("the reader layout") {
                let start = crate::store::BotPage {
                    kind: "documents".into(),
                    layout: "reader".into(),
                    title: bot.view.clone().unwrap_or_default(),
                    subtitle: String::new(),
                    target: None,
                    unit: String::new(),
                    extra: serde_json::Value::Null,
                };
                if self.store.set_bot_page(bot.id.as_str(), &start).is_ok() {
                    tracing::info!(bot = %bot.id, "a new reader page: kept as documents");
                }
            }
            return;
        };
        let text = match crate::view::read(&text) {
            crate::view::Read::Good(t) | crate::view::Read::Mended(t) => t,
            crate::view::Read::Broken(_) => match std::fs::read_to_string(super::access::good_copy(&bot.view_data_file())) {
                Ok(t) => t,
                Err(_) => return,
            },
        };
        let Ok(page) = serde_json::from_str::<Value>(&text) else { return };
        if page["layout"] != "reader" {
            return;
        }
        let docs = reader_documents(&page);
        let base = crate::store::now_ms_pub();
        for mut d in docs.clone() {
            d.created_ms += base;
            if let Err(err) = self.store.put_document(bot.id.as_str(), &d) {
                tracing::warn!(bot = %bot.id, %err, "couldn't move a story into rows");
                return;
            }
        }
        let mut extra = serde_json::json!({});
        if let Some(badge) = page.get("badge") {
            extra["badge"] = badge.clone();
        }
        let set = crate::store::BotPage {
            kind: "documents".into(),
            layout: "reader".into(),
            title: page["title"].as_str().unwrap_or(bot.view.as_deref().unwrap_or("Stories")).to_owned(),
            subtitle: page["subtitle"].as_str().unwrap_or_default().to_owned(),
            target: None,
            unit: String::new(),
            extra,
        };
        match self.store.set_bot_page(bot.id.as_str(), &set) {
            Ok(()) => tracing::info!(bot = %bot.id, documents = docs.len(), "moved its page into rows"),
            Err(err) => tracing::warn!(bot = %bot.id, %err, "couldn't move its page into rows"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_reader_page_becomes_documents_with_tonights_newest() {
        let page = json!({
            "layout": "reader", "title": "Bedtime Stories",
            "story": { "title": "Pip and the Lantern Moon — Episode 5", "series": "Pip and the Lantern Moon · episode 5",
                       "note": "New words: sparkle", "pages": ["Five a.", "Five b."] },
            "tabs": [
                { "label": "Series", "sections": [ { "title": "Pip and the Lantern Moon", "items": [
                    { "id": "ep2", "title": "Episode 2 — The Homesick Lantern", "pages": ["Two."] },
                    { "id": "ep1", "title": "Episode 1 — Pip Wakes", "pages": ["One."] },
                    { "id": "ep5", "title": "Episode 5 — The Mechanical Beetle", "pages": [] } ] } ] },
                { "label": "Other stories", "sections": [ { "items": [ { "title": "The Dragon Who Sneezed", "pages": ["Achoo."] } ] } ] }
            ]
        });
        let docs = reader_documents(&page);
        let ids: Vec<&str> = docs.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids.last(), Some(&"ep5"), "tonight's is newest, in its tab's place: {ids:?}");
        assert_eq!(docs.len(), 4);
        let five = docs.last().unwrap();
        assert_eq!((five.number, five.pages.len(), five.note.as_str()), (Some(5), 2, "New words: sparkle"));
        let one = docs.iter().position(|d| d.id == "ep1").unwrap();
        let two = docs.iter().position(|d| d.id == "ep2").unwrap();
        assert!(one < two, "episodes in order");
        let dragon = docs.iter().find(|d| d.title.contains("Dragon")).unwrap();
        assert_eq!((dragon.collection.as_str(), dragon.id.as_str()), ("", "the-dragon-who-sneezed"));
    }
}
