//! The tools of a bot whose page is kept as rows (`store::bot_data`):
//! each change is checked as it's made, so the page can't be left broken,
//! and every device showing it hears at once.

use oxbot_protocol::ServerMsg;
use serde_json::Value;

use super::Hub;
use crate::id::BotId;
use crate::store::{Document, ListItem, LogEntry, PlanStep};
use crate::tools;

/// Beside a bot's page files: touched when its rows change, so the turn's
/// page check (`checkpoints::page_changed_at`) sees the page was updated.
pub(super) const TOUCHED: &str = ".page-touched";

/// Why `list_add` refuses a search or list page as an item's link.
pub(super) const LIST_PAGE_LINK: &str = "Not saved: that link is a search or list page, which shows only a \
    preview of this item. Open the item itself (click it, not its checkbox), read all of it, and \
    give the address it opened at as its link.";

/// An item's link as the bot gave it, with "chat" (its reply in this turn,
/// where the item's files, details or answer are) held as a placeholder
/// that [`Hub::link_items_to_reply`] turns into that reply once the turn ends.
fn chat_link(bot: &str, link: &str) -> String {
    if link.trim().eq_ignore_ascii_case("chat") { format!("oxbot://chat/{bot}/{CHAT_TURN}") } else { link.to_owned() }
}

/// The placeholder in a chat link until the turn's reply is known.
const CHAT_TURN: &str = "this-turn";

impl Hub {
    /// Points the items `bot` linked to "chat" this turn at its last reply
    /// (`oxbot://chat/<bot>/<seq>`); the app opens the chat there.
    pub(super) fn link_items_to_reply(&self, bot: &BotId) {
        let id = bot.as_str();
        let pending = format!("oxbot://chat/{id}/{CHAT_TURN}");
        let Ok(seq) = self.store.last_reply_seq(bot) else { return };
        let link = if seq > 0 { format!("oxbot://chat/{id}/{seq}") } else { String::new() };
        match self.store.relink(id, &pending, &link) {
            Ok(0) | Err(_) => {}
            Ok(_) => self.page_rows_changed(bot),
        }
    }
}

impl Hub {
    /// What `bot`'s page keeps as rows (`documents`, `list`, …); `None`:
    /// a page file, or no page.
    pub(super) fn page_kind(&self, bot: &BotId) -> Option<String> {
        self.store.bot_page(bot.as_str()).ok().flatten().map(|p| p.kind)
    }

    /// Whether `bot`'s page is kept as documents.
    pub(super) fn keeps_documents(&self, bot: &BotId) -> bool {
        self.page_kind(bot).as_deref() == Some("documents")
    }

    /// Runs one of the list tools (`tools::LIST_TOOLS`) as `bot`.
    pub(super) fn lists_tool(&self, bot: &BotId, tool: &str, args: &Value) -> (bool, String) {
        let text = |k: &str| tools::text_arg(args, k).trim().to_owned();
        let id = bot.as_str();
        match tool {
            tools::LIST_ADD_TOOL => {
                let mut given = text("id");
                // The same link on the same list is the same item (an email
                // found again next week): it's changed, not added twice.
                let link = text("link");
                if given.is_empty() && !link.is_empty() {
                    let list = text("list");
                    if let Ok(items) = self.store.list_items(id, None)
                        && let Some(same) = items.iter().find(|i| i.link == link && (list.is_empty() || i.list == list))
                    {
                        given.clone_from(&same.id);
                    }
                }
                let old = if given.is_empty() { None } else { self.store.list_item(id, &given).ok().flatten() };
                let mut item = old.clone().unwrap_or_default();
                item.id = given;
                let set = |k: &str| args.get(k).is_some();
                if set("list") || old.is_none() {
                    item.list = text("list");
                }
                item.title = text("title");
                if set("details") {
                    item.details = text("details");
                }
                if set("status") {
                    item.status = text("status").to_lowercase();
                }
                if set("due") {
                    item.due = Some(text("due")).filter(|d| !d.is_empty());
                }
                if set("link") {
                    item.link = chat_link(id, &text("link"));
                    // An item links its own page: a search or a list (an
                    // inbox, results) shows only previews of it.
                    if oxbot_loop::is_list_page(&item.link) {
                        return (false, LIST_PAGE_LINK.to_owned());
                    }
                }
                if set("tags") {
                    item.tags = text("tags");
                }
                if set("group") {
                    let mut extra = if item.extra.is_object() { item.extra.clone() } else { serde_json::json!({}) };
                    extra["group"] = serde_json::json!(text("group"));
                    item.extra = extra;
                }
                match self.store.put_list_item(id, &item) {
                    Ok(new_id) => {
                        self.page_rows_changed(bot);
                        let did = if old.is_some() { "Changed" } else { "Added" };
                        (true, format!("{did} \"{}\" (id {new_id}); the family sees it now.", item.title))
                    }
                    Err(err) => (false, format!("{err} Nothing was changed.")),
                }
            }
            tools::LIST_GET_TOOL => {
                let list = Some(text("list")).filter(|l| !l.is_empty());
                match self.store.list_items(id, list.as_deref()) {
                    Ok(items) if items.is_empty() => (true, "Your lists are empty.".to_owned()),
                    Ok(items) => (
                        true,
                        items
                            .iter()
                            .map(|i| {
                                let status = if i.status.is_empty() { String::new() } else { format!(" [{}]", i.status) };
                                format!("- {} · {} · {}{status}", i.id, if i.list.is_empty() { "(list)" } else { &i.list }, i.title)
                            })
                            .collect::<Vec<_>>()
                            .join("\n"),
                    ),
                    Err(err) => (false, format!("Couldn't read your lists: {err}")),
                }
            }
            tools::LIST_REMOVE_TOOL => {
                let ids: Vec<String> = match args.get("ids") {
                    Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
                    _ => Vec::new(),
                };
                match self.store.remove_list_items(id, &ids) {
                    Ok(n) => {
                        self.page_rows_changed(bot);
                        (true, format!("Took {n} off your lists."))
                    }
                    Err(err) => (false, format!("Couldn't change your lists: {err}")),
                }
            }
            _ => (false, "unknown tool".to_owned()),
        }
    }

    /// The page changed: every device showing it, and the turn's check.
    pub(super) fn page_rows_changed(&self, bot: &BotId) {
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
            tools::PAGE_SET_TOOL => self.page_set_tool(bot, args),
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

/// One item of a trail or plan page as a step on `day`, at `position`.
fn step_of(day: &str, position: i64, item: &Value) -> Option<PlanStep> {
    let title = item["title"].as_str()?.trim();
    if title.is_empty() {
        return None;
    }
    let mut extra = serde_json::json!({});
    for key in ["meal", "tag", "tone", "value"] {
        if let Some(v) = item.get(key) {
            extra[key] = v.clone();
        }
    }
    Some(PlanStep {
        id: item["id"].as_str().map_or_else(|| format!("{}-{position}", day.chars().filter(char::is_ascii_alphanumeric).collect::<String>()), str::to_owned),
        plan: String::new(),
        day: day.to_owned(),
        time: item["time"].as_str().unwrap_or_default().to_owned(),
        title: title.to_owned(),
        place: String::new(),
        details: item["sub"].as_str().unwrap_or_default().to_owned(),
        link: item["link"].as_str().unwrap_or_default().to_owned(),
        travel: item["travel"].as_str().unwrap_or_default().to_owned(),
        done: if item["check"].as_bool() == Some(true) { Some(item["done"].as_bool() == Some(true)) } else { None },
        position,
        extra,
    })
}

/// A trail page's steps (each a trip's day), or a plan page's dated days,
/// as plan steps, in order.
#[must_use]
pub fn plan_steps_of(page: &Value) -> Vec<PlanStep> {
    let mut out = Vec::new();
    for step in page["steps"].as_array().into_iter().flatten() {
        let label = step["label"].as_str().unwrap_or_default();
        for (n, item) in step["items"].as_array().into_iter().flatten().enumerate() {
            out.extend(step_of(label, i64::try_from(n).unwrap_or(0) + 1, item));
        }
    }
    let mut days: Vec<(&String, &Value)> = page["days"].as_object().into_iter().flatten().collect();
    days.sort_by_key(|(d, _)| *d);
    for (day, d) in days {
        for (n, item) in d["items"].as_array().into_iter().flatten().enumerate() {
            out.extend(step_of(day, i64::try_from(n).unwrap_or(0) + 1, item));
        }
    }
    out
}

/// Macros written as "23P / 47C / 23F" in a line: protein, carbs, fat.
fn macros(text: &str) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    for part in text.split(['/', '·', ',']) {
        let part = part.trim();
        let (num, key) = match part.char_indices().find(|(_, c)| !(c.is_ascii_digit() || *c == '.')) {
            Some((i, _)) if i > 0 => (&part[..i], part[i..].trim()),
            _ => continue,
        };
        let name = match key {
            "P" | "p" | "g protein" => "protein",
            "C" | "c" | "g carbs" => "carbs",
            "F" | "f" | "g fat" => "fat",
            _ => continue,
        };
        if let Ok(n) = num.parse::<f64>() {
            out.insert(name.to_owned(), serde_json::json!(n));
        }
    }
    out
}

/// A calendar page (its `view.json`) as log entries: each day's items, at
/// their time when they have one; a meal's macros ("23P / 47C / 23F") as
/// named values.
#[must_use]
pub fn log_entries_of(page: &Value) -> Vec<LogEntry> {
    let mut out = Vec::new();
    for (day, d) in page["days"].as_object().into_iter().flatten() {
        if !crate::store::is_day(day) {
            continue;
        }
        for (n, item) in d["items"].as_array().into_iter().flatten().enumerate() {
            let title = item["title"].as_str().unwrap_or_default().trim();
            if title.is_empty() {
                continue;
            }
            let time = item["time"].as_str().unwrap_or_default();
            let at = if time.len() == 5 && time.as_bytes()[2] == b':' { format!("{day}T{time}") } else { day.clone() };
            let sub = item["sub"].as_str().unwrap_or_default();
            out.push(LogEntry {
                id: item["id"].as_str().map_or_else(|| format!("{day}-{}", n + 1), str::to_owned),
                at,
                title: title.to_owned(),
                amount: item["value"].as_f64().or_else(|| item["value"].as_str().and_then(|v| v.trim().parse().ok())),
                unit: page["unit"].as_str().unwrap_or_default().to_owned(),
                details: sub.to_owned(),
                link: item["link"].as_str().unwrap_or_default().to_owned(),
                source: item["tag"].as_str().unwrap_or_default().to_owned(),
                extra: Value::Object(macros(sub)),
            });
        }
    }
    out
}

/// A checklist or cards page (its `view.json`) as list items: each
/// section of a checklist a list, each tab of cards a list (its sections
/// the items' groups); a tick box's item is `todo` or `done`.
#[must_use]
pub fn list_items_of(page: &Value) -> Vec<ListItem> {
    let mut out: Vec<ListItem> = Vec::new();
    let mut add = |list: &str, group: Option<&str>, item: &Value| {
        let title = item["title"].as_str().unwrap_or_default().trim();
        if title.is_empty() {
            return;
        }
        let status = match (item["check"].as_bool(), item["done"].as_bool()) {
            (Some(true), Some(true)) => "done",
            (Some(true), _) => "todo",
            _ => "",
        };
        let mut extra = serde_json::json!({});
        if let Some(g) = group.filter(|g| !g.is_empty()) {
            extra["group"] = serde_json::json!(g);
        }
        for key in ["value", "tone"] {
            if let Some(v) = item.get(key) {
                extra[key] = v.clone();
            }
        }
        let n = out.len();
        out.push(ListItem {
            id: item["id"].as_str().map_or_else(|| format!("item-{}", n + 1), str::to_owned),
            list: list.to_owned(),
            title: title.to_owned(),
            details: item["sub"].as_str().unwrap_or_default().to_owned(),
            status: status.to_owned(),
            due: item["time"].as_str().map(str::to_owned),
            link: item["link"].as_str().unwrap_or_default().to_owned(),
            tags: item["tag"].as_str().unwrap_or_default().to_owned(),
            position: i64::try_from(n).unwrap_or(0) + 1,
            extra,
        });
    };
    for tab in page["tabs"].as_array().into_iter().flatten() {
        let list = tab["label"].as_str().unwrap_or_default();
        for section in tab["sections"].as_array().into_iter().flatten() {
            for item in section["items"].as_array().into_iter().flatten() {
                add(list, section["title"].as_str(), item);
            }
        }
    }
    for section in page["sections"].as_array().into_iter().flatten() {
        let list = section["title"].as_str().unwrap_or_default();
        for item in section["items"].as_array().into_iter().flatten() {
            add(list, None, item);
        }
    }
    out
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

    /// `page_set`: the page's heading, its badge, a To-do's grouping, and a log's target,
    /// unit and bars.
    fn page_set_tool(&self, bot: &BotId, args: &Value) -> (bool, String) {
        let text = |k: &str| tools::text_arg(args, k).trim().to_owned();
        let id = bot.as_str();
        let Ok(Some(mut page)) = self.store.bot_page(id) else {
            return (false, "Your page isn't kept as rows.".to_owned());
        };
        if args.get("title").is_some() {
            page.title = text("title");
        }
        if args.get("subtitle").is_some() {
            page.subtitle = text("subtitle");
        }
        if let Some(t) = args.get("target") {
            page.target = t.as_f64();
        }
        if args.get("unit").is_some() {
            page.unit = text("unit");
        }
        if let Some(bars) = args.get("bars").filter(|b| b.is_array()) {
            let mut extra = if page.extra.is_object() { page.extra.clone() } else { serde_json::json!({}) };
            extra["bars"] = bars.clone();
            page.extra = extra;
        }
        if let Some(g) = args.get("group").and_then(serde_json::Value::as_str) {
            let mut extra = if page.extra.is_object() { page.extra.clone() } else { serde_json::json!({}) };
            match g.trim() {
                "week" | "day" => extra["group"] = serde_json::json!(g.trim()),
                _ => {
                    extra.as_object_mut().map(|m| m.remove("group"));
                }
            }
            page.extra = extra;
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
                (true, "Your page is set.".to_owned())
            }
            Err(err) => (false, format!("{err}")),
        }
    }

    /// Runs one of the log tools (`tools::LOG_TOOLS`) as `bot`.
    /// The keys of the bars on `bot`'s page (`protein`, `carbs`…), each
    /// entry's numbers by name.
    fn bar_keys(&self, bot: &str) -> Vec<String> {
        let Ok(Some(page)) = self.store.bot_page(bot) else {
            return Vec::new();
        };
        page.extra
            .get("bars")
            .and_then(Value::as_array)
            .map(|bars| {
                bars.iter()
                    .filter_map(|b| b.get("key").and_then(Value::as_str))
                    .filter(|k| !k.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(super) fn logs_tool(&self, bot: &BotId, tool: &str, args: &Value) -> (bool, String) {
        let text = |k: &str| tools::text_arg(args, k).trim().to_owned();
        let id = bot.as_str();
        match tool {
            tools::LOG_ADD_TOOL => {
                let given = text("id");
                let old = if given.is_empty() { None } else { self.store.log_entry(id, &given).ok().flatten() };
                let mut e = old.clone().unwrap_or_default();
                e.id = given;
                e.at = text("at");
                e.title = text("title");
                let set = |k: &str| args.get(k).is_some();
                if set("amount") {
                    e.amount = args.get("amount").and_then(Value::as_f64);
                }
                for (k, field) in [("unit", &mut e.unit), ("details", &mut e.details), ("source", &mut e.source), ("link", &mut e.link)] {
                    if set(k) {
                        *field = text(k);
                    }
                }
                if let Some(values) = args.get("values").and_then(Value::as_object) {
                    let mut extra = if e.extra.is_object() { e.extra.clone() } else { serde_json::json!({}) };
                    for (k, v) in values {
                        extra[k] = v.clone();
                    }
                    e.extra = extra;
                }
                // The page's bars (protein, carbs, fat…) add up what each
                // entry gives: one without them leaves the day's bars short
                // (a model sometimes drops them). Asked again, not kept.
                let missing = self.bar_keys(id)
                    .into_iter()
                    .filter(|k| e.extra.get(k).is_none_or(Value::is_null))
                    .collect::<Vec<_>>();
                if !missing.is_empty() {
                    return (
                        false,
                        format!(
                            "Your page's bars count {}: give each in values (e.g. {{{}}}), your best estimate when \
                             unsure (0 if it has none), and add it again. Nothing was added.",
                            missing.join(", "),
                            missing.iter().map(|k| format!("\"{k}\": …")).collect::<Vec<_>>().join(", ")
                        ),
                    );
                }
                match self.store.put_log_entry(id, &e) {
                    Ok(new_id) => {
                        self.page_rows_changed(bot);
                        let did = if old.is_some() { "Changed" } else { "Added" };
                        (true, format!("{did} \"{}\" (id {new_id}); the family sees it now.", e.title))
                    }
                    Err(err) => (false, format!("{err} Nothing was changed.")),
                }
            }
            tools::LOG_GET_TOOL => match self.store.log_entries(id, &text("from"), &text("to")) {
                Ok(entries) if entries.is_empty() => (true, "No entries on those days.".to_owned()),
                Ok(entries) => {
                    let mut out = Vec::new();
                    let mut day = String::new();
                    let mut total = 0.0;
                    for e in &entries {
                        let d = e.at.get(..10).unwrap_or_default();
                        if d != day {
                            if !day.is_empty() {
                                out.push(format!("  total {total}"));
                            }
                            d.clone_into(&mut day);
                            total = 0.0;
                            out.push(day.clone());
                        }
                        total += e.amount.unwrap_or(0.0);
                        let amount = e.amount.map(|a| format!(" · {a} {}", e.unit)).unwrap_or_default();
                        out.push(format!("- {} · {} · {}{amount}", e.id, e.at.get(11..).unwrap_or(""), e.title));
                    }
                    out.push(format!("  total {total}"));
                    (true, out.join("\n"))
                }
                Err(err) => (false, format!("Couldn't read your log: {err}")),
            },
            tools::LOG_REMOVE_TOOL => {
                let ids: Vec<String> = match args.get("ids") {
                    Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
                    _ => Vec::new(),
                };
                match self.store.remove_log_entries(id, &ids) {
                    Ok(n) => {
                        self.page_rows_changed(bot);
                        (true, format!("Took {n} off your log."))
                    }
                    Err(err) => (false, format!("Couldn't change your log: {err}")),
                }
            }
            _ => (false, "unknown tool".to_owned()),
        }
    }

    /// Runs one of the plan tools (`tools::PLAN_TOOLS`) as `bot`.
    pub(super) fn plans_tool(&self, bot: &BotId, tool: &str, args: &Value) -> (bool, String) {
        let text = |k: &str| tools::text_arg(args, k).trim().to_owned();
        let id = bot.as_str();
        match tool {
            tools::PLAN_ADD_TOOL => {
                let given = text("id");
                let old = if given.is_empty() { None } else { self.store.plan_step(id, &given).ok().flatten() };
                let mut st = old.clone().unwrap_or_default();
                st.id = given;
                st.day = text("day");
                st.title = text("title");
                for (k, field) in [("time", &mut st.time), ("place", &mut st.place), ("details", &mut st.details), ("link", &mut st.link), ("travel", &mut st.travel)] {
                    if args.get(k).is_some() {
                        *field = text(k);
                    }
                }
                st.link = chat_link(id, &st.link);
                if args.get("tick").and_then(Value::as_bool) == Some(true) || args.get("done").is_some() {
                    st.done = Some(args.get("done").and_then(Value::as_bool).unwrap_or(false));
                }
                if let Some(meal) = args.get("meal").and_then(Value::as_bool) {
                    let mut extra = if st.extra.is_object() { st.extra.clone() } else { serde_json::json!({}) };
                    extra["meal"] = serde_json::json!(meal);
                    st.extra = extra;
                }
                match self.store.put_plan_step(id, &st) {
                    Ok(new_id) => {
                        self.page_rows_changed(bot);
                        let did = if old.is_some() { "Changed" } else { "Added" };
                        (true, format!("{did} \"{}\" on {} (id {new_id}); the family sees it now.", st.title, st.day))
                    }
                    Err(err) => (false, format!("{err} Nothing was changed.")),
                }
            }
            tools::PLAN_GET_TOOL => match self.store.plan_steps(id) {
                Ok(steps) if steps.is_empty() => (true, "Your plan is empty.".to_owned()),
                Ok(steps) => {
                    let mut out = Vec::new();
                    let mut day = String::new();
                    for st in &steps {
                        if st.day != day {
                            st.day.clone_into(&mut day);
                            out.push(day.clone());
                        }
                        let tick = match st.done {
                            Some(true) => " [done]",
                            Some(false) => " [ ]",
                            None => "",
                        };
                        let time = if st.time.is_empty() { String::new() } else { format!("{} ", st.time) };
                        out.push(format!("- {} · {time}{}{tick}", st.id, st.title));
                    }
                    (true, out.join("\n"))
                }
                Err(err) => (false, format!("Couldn't read your plan: {err}")),
            },
            tools::PLAN_REMOVE_TOOL => {
                let ids: Vec<String> = match args.get("ids") {
                    Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
                    _ => Vec::new(),
                };
                match self.store.remove_plan_steps(id, &ids) {
                    Ok(n) => {
                        self.page_rows_changed(bot);
                        (true, format!("Took {n} off your plan."))
                    }
                    Err(err) => (false, format!("Couldn't change your plan: {err}")),
                }
            }
            _ => (false, "unknown tool".to_owned()),
        }
    }

    /// A trip's days in order: those added by hand (kept before they have
    /// stops), then any other day its stops are on.
    fn trip_days(&self, id: &str) -> Result<Vec<String>, super::HubError> {
        let mut days: Vec<String> = match self.store.bot_page(id)? {
            Some(page) => crate::bot_pages::trip_days_kept(&page).into_iter().map(str::to_owned).collect(),
            None => Vec::new(),
        };
        for s in self.store.plan_steps(id)? {
            if !days.contains(&s.day) {
                days.push(s.day);
            }
        }
        Ok(days)
    }

    /// A hand edit on a page kept as a plan: tick a step, clear the done
    /// ones, add one on a day (or a trip's step), add a trip's day, remove one (a step,
    /// or an item on a list beside it).
    pub(super) fn edit_plan(&self, bot: &BotId, edit: &oxbot_protocol::ViewEdit) -> Result<(), super::HubError> {
        use oxbot_protocol::ViewEdit;
        let id = bot.as_str();
        match edit {
            ViewEdit::Tick { item, done } => {
                if let Some(mut st) = self.store.plan_step(id, item)? {
                    st.done = Some(*done);
                    self.store.put_plan_step(id, &st)?;
                } else {
                    return self.edit_lists(bot, edit);
                }
            }
            ViewEdit::Clear { all } => {
                let gone: Vec<String> = self
                    .store
                    .plan_steps(id)?
                    .into_iter()
                    .filter(|s| s.done == Some(true) || (*all && s.done.is_some()))
                    .map(|s| s.id)
                    .collect();
                self.store.remove_plan_steps(id, &gone)?;
            }
            ViewEdit::Add { title, day, step, tab: None, .. } => {
                let days = self.trip_days(id)?;
                // An empty trip's first stop starts Day 1.
                let day = day
                    .clone()
                    .or_else(|| step.and_then(|n| days.get(usize::try_from(n).ok()?).cloned()))
                    .or_else(|| days.first().cloned())
                    .unwrap_or_else(|| "Day 1".to_owned());
                self.store.put_plan_step(id, &PlanStep { day, title: title.clone(), done: Some(false), ..PlanStep::default() })?;
            }
            ViewEdit::Add { .. } => return self.edit_lists(bot, edit),
            // A day added by hand: kept on the page (`extra.days`) until it
            // has stops, after the days there are.
            ViewEdit::AddStep { label } => {
                let label = label.trim();
                if label.is_empty() {
                    return Err(super::HubError::NotAllowed("Give the day a name.".into()));
                }
                let mut days = self.trip_days(id)?;
                if !days.iter().any(|d| d == label) {
                    days.push(label.to_owned());
                }
                if let Some(mut page) = self.store.bot_page(id)? {
                    let mut extra = if page.extra.is_object() { page.extra.clone() } else { serde_json::json!({}) };
                    extra["days"] = serde_json::json!(days);
                    page.extra = extra;
                    self.store.set_bot_page(id, &page)?;
                }
            }
            ViewEdit::Remove { item } => {
                if self.store.remove_plan_steps(id, std::slice::from_ref(item))? == 0 {
                    return self.edit_lists(bot, edit);
                }
            }
            ViewEdit::RemovePage { .. } => return Err(super::HubError::NotAllowed("Ask the bot to change this page.".into())),
        }
        Ok(())
    }

    /// A hand edit on a page kept as a log: an entry added on a day, or
    /// one removed.
    pub(super) fn edit_log(&self, bot: &BotId, edit: &oxbot_protocol::ViewEdit) -> Result<(), super::HubError> {
        use oxbot_protocol::ViewEdit;
        let id = bot.as_str();
        match edit {
            ViewEdit::Add { title, day: Some(day), .. } => {
                self.store.put_log_entry(id, &LogEntry { at: day.clone(), title: title.clone(), ..LogEntry::default() })?;
            }
            ViewEdit::Remove { item } => {
                self.store.remove_log_entries(id, std::slice::from_ref(item))?;
            }
            _ => return Err(super::HubError::NotAllowed("Ask the bot to change this page.".into())),
        }
        Ok(())
    }

    /// A hand edit on a page kept as lists: tick, clear, add, remove.
    pub(super) fn edit_lists(&self, bot: &BotId, edit: &oxbot_protocol::ViewEdit) -> Result<(), super::HubError> {
        use oxbot_protocol::ViewEdit;
        let id = bot.as_str();
        match edit {
            ViewEdit::Tick { item, done } => {
                if let Some(mut it) = self.store.list_item(id, item)? {
                    if *done { "done" } else { "todo" }.clone_into(&mut it.status);
                    self.store.put_list_item(id, &it)?;
                }
            }
            ViewEdit::Clear { all } => {
                let gone: Vec<String> = self
                    .store
                    .list_items(id, None)?
                    .into_iter()
                    .filter(|i| i.status == "done" || (*all && i.status == "todo"))
                    .map(|i| i.id)
                    .collect();
                self.store.remove_list_items(id, &gone)?;
            }
            ViewEdit::Add { title, tab, .. } => {
                let items = self.store.list_items(id, None)?;
                let mut names: Vec<String> = Vec::new();
                for i in &items {
                    if !names.contains(&i.list) {
                        names.push(i.list.clone());
                    }
                }
                let list = tab.and_then(|t| names.get(usize::try_from(t).ok()?).cloned()).or_else(|| names.first().cloned()).unwrap_or_default();
                self.store.put_list_item(id, &ListItem { list, title: title.clone(), status: "todo".into(), ..ListItem::default() })?;
            }
            ViewEdit::Remove { item } => {
                self.store.remove_list_items(id, std::slice::from_ref(item))?;
            }
            _ => return Err(super::HubError::NotAllowed("Ask the bot to change this page.".into())),
        }
        Ok(())
    }

    /// Moves a trail or plan page into a plan (see [`plan_steps_of`]); its
    /// tabs or sections (stays to compare) into lists beside it.
    fn import_plan(&self, bot: &crate::bot::Bot, page: &Value) {
        let steps = plan_steps_of(page);
        for st in &steps {
            if let Err(err) = self.store.put_plan_step(bot.id.as_str(), st) {
                tracing::warn!(bot = %bot.id, %err, "couldn't move a plan step into rows");
                return;
            }
        }
        let beside = serde_json::json!({ "tabs": page.get("tabs").cloned().unwrap_or(Value::Null), "sections": page.get("sections").cloned().unwrap_or(Value::Null) });
        for item in list_items_of(&beside) {
            let _ = self.store.put_list_item(bot.id.as_str(), &item);
        }
        let mut extra = serde_json::json!({});
        for key in ["badge", "note", "stats"] {
            if let Some(v) = page.get(key) {
                extra[key] = v.clone();
            }
        }
        let set = crate::store::BotPage {
            kind: "plan".into(),
            layout: page["layout"].as_str().unwrap_or("plan").to_owned(),
            title: page["title"].as_str().unwrap_or(bot.view.as_deref().unwrap_or("Plan")).to_owned(),
            subtitle: page["subtitle"].as_str().unwrap_or_default().to_owned(),
            target: None,
            unit: String::new(),
            extra,
        };
        match self.store.set_bot_page(bot.id.as_str(), &set) {
            Ok(()) => tracing::info!(bot = %bot.id, steps = steps.len(), "moved its page into rows"),
            Err(err) => tracing::warn!(bot = %bot.id, %err, "couldn't move its page into rows"),
        }
    }

    /// Moves a calendar page into a log (see [`log_entries_of`]).
    fn import_log(&self, bot: &crate::bot::Bot, page: &Value) {
        let entries = log_entries_of(page);
        for e in &entries {
            if let Err(err) = self.store.put_log_entry(bot.id.as_str(), e) {
                tracing::warn!(bot = %bot.id, %err, "couldn't move a log entry into rows");
                return;
            }
        }
        let mut extra = serde_json::json!({});
        for key in ["badge", "note", "stats"] {
            if let Some(v) = page.get(key) {
                extra[key] = v.clone();
            }
        }
        // Bars become named numbers the home adds up: protein, carbs, fat.
        if let Some(bars) = page["bars"].as_array() {
            extra["bars"] = serde_json::json!(bars
                .iter()
                .map(|b| {
                    let label = b["label"].as_str().unwrap_or_default();
                    serde_json::json!({ "label": label, "key": label.to_lowercase(), "max": b["max"], "unit": b["unit"] })
                })
                .collect::<Vec<_>>());
        }
        let set = crate::store::BotPage {
            kind: "log".into(),
            layout: "calendar".into(),
            title: page["title"].as_str().unwrap_or(bot.view.as_deref().unwrap_or("Log")).to_owned(),
            subtitle: page["subtitle"].as_str().unwrap_or_default().to_owned(),
            target: page["target"].as_f64().or_else(|| page["ring"]["max"].as_f64()),
            unit: page["unit"].as_str().unwrap_or_default().to_owned(),
            extra,
        };
        match self.store.set_bot_page(bot.id.as_str(), &set) {
            Ok(()) => tracing::info!(bot = %bot.id, entries = entries.len(), "moved its page into rows"),
            Err(err) => tracing::warn!(bot = %bot.id, %err, "couldn't move its page into rows"),
        }
    }

    /// Moves a checklist or cards page into lists (see [`list_items_of`]).
    fn import_lists(&self, bot: &crate::bot::Bot, page: &Value) {
        let items = list_items_of(page);
        for item in &items {
            if let Err(err) = self.store.put_list_item(bot.id.as_str(), item) {
                tracing::warn!(bot = %bot.id, %err, "couldn't move a list item into rows");
                return;
            }
        }
        let mut extra = serde_json::json!({});
        for key in ["badge", "note", "stats"] {
            if let Some(v) = page.get(key) {
                extra[key] = v.clone();
            }
        }
        let set = crate::store::BotPage {
            kind: "list".into(),
            layout: page["layout"].as_str().unwrap_or("checklist").to_owned(),
            title: page["title"].as_str().unwrap_or(bot.view.as_deref().unwrap_or("List")).to_owned(),
            subtitle: page["subtitle"].as_str().unwrap_or_default().to_owned(),
            target: None,
            unit: String::new(),
            extra,
        };
        match self.store.set_bot_page(bot.id.as_str(), &set) {
            Ok(()) => tracing::info!(bot = %bot.id, items = items.len(), "moved its page into rows"),
            Err(err) => tracing::warn!(bot = %bot.id, %err, "couldn't move its page into rows"),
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
            let job = self.job_text(bot);
            // Cards and plans start as the one To-do (a checklist).
            let named = [("reader", "documents"), ("checklist", "list"), ("cards", "list"), ("calendar", "log"), ("trail", "plan"), ("plan", "list")]
                .into_iter()
                .find(|(l, _)| job.contains(&format!("the {l} layout")))
                .map(|(l, k)| (if matches!(l, "cards" | "plan") { "checklist" } else { l }, k));
            if let Some((layout, kind)) = named {
                let start = crate::store::BotPage {
                    kind: kind.into(),
                    layout: layout.into(),
                    title: bot.view.clone().unwrap_or_default(),
                    subtitle: String::new(),
                    target: None,
                    unit: String::new(),
                    extra: serde_json::Value::Null,
                };
                if self.store.set_bot_page(bot.id.as_str(), &start).is_ok() {
                    tracing::info!(bot = %bot.id, layout, "a new page: kept as rows");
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
        if matches!(page["layout"].as_str(), Some("checklist" | "cards")) {
            self.import_lists(bot, &page);
            self.one_to_do(&bot.id);
            return;
        }
        if page["layout"] == "calendar" {
            self.import_log(bot, &page);
            return;
        }
        if matches!(page["layout"].as_str(), Some("trail" | "plan")) {
            self.import_plan(bot, &page);
            self.one_to_do(&bot.id);
            return;
        }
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
    fn a_checklist_or_cards_page_becomes_list_items() {
        let checklist = json!({ "layout": "checklist", "sections": [
            { "title": "Watch list", "items": [ { "id": "a", "title": "Paddington", "check": true, "done": false, "link": "https://x/1", "tag": "family" } ] },
            { "title": "Watched", "items": [ { "title": "Up", "check": true, "done": true }, { "title": "Wall-E" } ] } ] });
        let items = list_items_of(&checklist);
        assert_eq!(items.len(), 3);
        assert_eq!((items[0].list.as_str(), items[0].status.as_str(), items[0].tags.as_str()), ("Watch list", "todo", "family"));
        assert_eq!((items[1].status.as_str(), items[2].status.as_str()), ("done", ""));
        let cards = json!({ "layout": "cards", "tabs": [ { "label": "Today", "sections": [ { "title": "Dec 2", "items": [ { "title": "GPT-6 news", "link": "https://x/2", "sub": "A summary" } ] } ] } ] });
        let items = list_items_of(&cards);
        assert_eq!((items[0].list.as_str(), items[0].extra["group"].as_str(), items[0].details.as_str()), ("Today", Some("Dec 2"), "A summary"));
    }

    #[test]
    fn a_calendar_page_becomes_a_log_with_its_macros() {
        let page = json!({ "layout": "calendar", "unit": "kcal", "days": {
            "2026-12-02": { "total": 560, "items": [
                { "id": "l1", "time": "13:57", "title": "Lunch", "sub": "Prepared Meal (380g) · 23P / 47C / 23F · from label", "value": 470, "tag": "label" },
                { "title": "Tea", "value": "90" } ] },
            "not a day": { "items": [ { "title": "x" } ] } } });
        let entries = log_entries_of(&page);
        assert_eq!(entries.len(), 2);
        assert_eq!((entries[0].at.as_str(), entries[0].amount, entries[0].source.as_str()), ("2026-12-02T13:57", Some(470.0), "label"));
        assert_eq!(entries[0].extra, json!({ "protein": 23.0, "carbs": 47.0, "fat": 23.0 }));
        assert_eq!((entries[1].at.as_str(), entries[1].amount), ("2026-12-02", Some(90.0)));
    }

    #[test]
    fn a_trail_or_plan_page_becomes_plan_steps() {
        let trail = json!({ "layout": "trail", "steps": [
            { "label": "Day 1 · Tokyo", "items": [ { "id": "a", "time": "09:00", "title": "Senso-ji", "travel": "8 min walk" }, { "title": "Ramen", "meal": true } ] },
            { "label": "Day 2 · Kyoto", "items": [ { "title": "Fushimi Inari", "link": "https://x/f" } ] } ] });
        let steps = plan_steps_of(&trail);
        assert_eq!(steps.len(), 3);
        assert_eq!((steps[0].day.as_str(), steps[0].travel.as_str(), steps[0].done), ("Day 1 · Tokyo", "8 min walk", None));
        assert_eq!((steps[1].position, steps[1].extra["meal"].as_bool()), (2, Some(true)));
        let week = json!({ "layout": "plan", "days": { "2026-12-04": { "items": [ { "title": "Reading", "check": true } ] },
            "2026-12-03": { "items": [ { "id": "m", "title": "Maths", "check": true, "done": true } ] } } });
        let steps = plan_steps_of(&week);
        assert_eq!((steps[0].day.as_str(), steps[0].done), ("2026-12-03", Some(true)));
        assert_eq!(steps[1].done, Some(false));
    }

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
