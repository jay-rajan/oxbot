//! A bot's page built from its data (`store::bot_data`): storing is one
//! part, showing another. The page is the same JSON the app draws today
//! (FORMAT.md's layouts), so a bot keeps rows and the app needs no change;
//! a layout made for one bot later reads the same rows.

use serde_json::{Value, json};

use crate::store::{BotPage, Document, ListItem, LogEntry, Store, StoreError};

/// The most documents a page shows.
const MOST_DOCUMENTS: u32 = 200;

/// `bot`'s page as the app draws it, from its rows; `None` when it keeps
/// none (its page is still a file). `today` (`YYYY-MM-DD`, the home's) is
/// what a calendar's ring and bars count.
///
/// # Errors
/// SQLite fails.
pub fn page_json(store: &Store, bot: &str, today: &str) -> Result<Option<Value>, StoreError> {
    let Some(page) = store.bot_page(bot)? else {
        return Ok(None);
    };
    Ok(Some(match page.kind.as_str() {
        "documents" => reader(&page, &store.documents(bot, None, MOST_DOCUMENTS)?),
        "list" => lists(&page, &store.list_items(bot, None)?),
        "log" => {
            // A year back and a few months ahead of today.
            let year: i32 = today.get(..4).and_then(|y| y.parse().ok()).unwrap_or(2026);
            let rest = today.get(4..).unwrap_or("-01-01");
            let entries = store.log_entries(bot, &format!("{}{rest}", year - 1), &format!("{}{rest}", year + 1))?;
            calendar(&page, &entries, today)
        }
        // The other types come with their layouts.
        _ => json!({ "layout": "cards", "title": page.title, "note": "This page's type isn't shown yet." }),
    }))
}

/// The heading every layout shares: title, the line under it, badge, note.
fn heading(page: &BotPage, layout: &str) -> Value {
    let mut out = json!({ "layout": layout, "title": page.title });
    if !page.subtitle.is_empty() {
        out["subtitle"] = json!(page.subtitle);
    }
    for key in ["badge", "note", "stats"] {
        if let Some(v) = page.extra.get(key) {
            out[key] = v.clone();
        }
    }
    out
}

/// One list item as the app draws it.
fn list_item(item: &ListItem) -> Value {
    let ticks = matches!(item.status.as_str(), "todo" | "done");
    let mut out = json!({ "id": item.id, "title": item.title });
    if !item.details.is_empty() {
        out["sub"] = json!(item.details);
    }
    if !item.link.is_empty() {
        out["link"] = json!(item.link);
    }
    if let Some(due) = &item.due {
        out["time"] = json!(due);
    }
    let tag = item.tags.split(',').map(str::trim).find(|t| !t.is_empty());
    match (tag, ticks || item.status.is_empty()) {
        (Some(t), _) => out["tag"] = json!(t),
        (None, false) => out["tag"] = json!(item.status),
        _ => {}
    }
    if ticks {
        out["check"] = json!(true);
        out["done"] = json!(item.status == "done");
    }
    for key in ["value", "tone"] {
        if let Some(v) = item.extra.get(key) {
            out[key] = v.clone();
        }
    }
    out
}

/// The lists' names in order, and each one's items.
fn by_list(items: &[ListItem]) -> Vec<(&str, Vec<&ListItem>)> {
    let mut out: Vec<(&str, Vec<&ListItem>)> = Vec::new();
    for item in items {
        match out.iter_mut().find(|(name, _)| *name == item.list) {
            Some((_, list)) => list.push(item),
            None => out.push((&item.list, vec![item])),
        }
    }
    out
}

/// A list's items in sections by their group (`extra.group`), in order.
fn sections(items: &[&ListItem]) -> Vec<Value> {
    let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
    for item in items {
        let group = item.extra.get("group").and_then(Value::as_str).unwrap_or_default().to_owned();
        match groups.iter_mut().find(|(g, _)| *g == group) {
            Some((_, v)) => v.push(list_item(item)),
            None => groups.push((group, vec![list_item(item)])),
        }
    }
    groups
        .into_iter()
        .map(|(g, items)| if g.is_empty() { json!({ "items": items }) } else { json!({ "title": g, "items": items }) })
        .collect()
}

/// Lists as a checklist (each list a section) or as cards (each list a
/// tab, its groups as sections).
#[must_use]
pub fn lists(page: &BotPage, items: &[ListItem]) -> Value {
    let cards = page.layout == "cards";
    let mut out = heading(page, if cards { "cards" } else { "checklist" });
    let lists = by_list(items);
    if cards && lists.len() > 1 {
        out["tabs"] = json!(lists
            .iter()
            .map(|(name, items)| json!({ "label": if name.is_empty() { "List" } else { name }, "sections": sections(items) }))
            .collect::<Vec<_>>());
    } else if cards {
        out["sections"] = json!(lists.first().map(|(_, items)| sections(items)).unwrap_or_default());
    } else {
        out["sections"] = json!(lists
            .iter()
            .map(|(name, items)| {
                let mut s = json!({ "items": items.iter().map(|i| list_item(i)).collect::<Vec<_>>() });
                if !name.is_empty() {
                    s["title"] = json!(name);
                }
                s
            })
            .collect::<Vec<_>>());
    }
    let ticks: Vec<&ListItem> = items.iter().filter(|i| matches!(i.status.as_str(), "todo" | "done")).collect();
    if !ticks.is_empty() && page.extra.get("progress").is_none_or(|p| p != &Value::Bool(false)) {
        let done = ticks.iter().filter(|i| i.status == "done").count();
        out["progress"] = json!({ "label": "Done", "done": done, "total": ticks.len() });
    }
    out
}

/// A number as the app shows it: whole when it is.
fn number(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        #[allow(clippy::cast_possible_truncation, reason = "whole and in range")]
        let whole = n as i64;
        json!(whole)
    } else {
        json!((n * 10.0).round() / 10.0)
    }
}

/// Log entries as a calendar: each day's entries and total (the home adds
/// them up, not the bot), and today against the page's target (the ring)
/// and its named numbers (the bars: `extra.bars`, each with a `key` into
/// the entries' `extra`).
#[must_use]
pub fn calendar(page: &BotPage, entries: &[LogEntry], today: &str) -> Value {
    let mut out = heading(page, "calendar");
    if let Some(t) = page.target {
        out["target"] = number(t);
    }
    if !page.unit.is_empty() {
        out["unit"] = json!(page.unit);
    }
    let mut days = serde_json::Map::new();
    for e in entries {
        let day = e.at.get(..10).unwrap_or_default().to_owned();
        let entry = days.entry(day).or_insert_with(|| json!({ "total": 0.0, "items": [] }));
        let mut item = json!({ "id": e.id, "title": e.title });
        if let Some(time) = e.at.get(11..16) {
            item["time"] = json!(time);
        }
        if !e.details.is_empty() {
            item["sub"] = json!(e.details);
        }
        if let Some(a) = e.amount {
            item["value"] = number(a);
            entry["total"] = json!(entry["total"].as_f64().unwrap_or(0.0) + a);
        }
        if !e.source.is_empty() {
            item["tag"] = json!(e.source);
        }
        if !e.link.is_empty() {
            item["link"] = json!(e.link);
        }
        if let Some(items) = entry["items"].as_array_mut() {
            items.push(item);
        }
    }
    for day in days.values_mut() {
        day["total"] = number(day["total"].as_f64().unwrap_or(0.0));
    }
    out["days"] = Value::Object(days);
    let todays: Vec<&LogEntry> = entries.iter().filter(|e| e.at.starts_with(today)).collect();
    if let Some(target) = page.target {
        let sum: f64 = todays.iter().filter_map(|e| e.amount).sum();
        out["ring"] = json!({ "value": number(sum), "max": number(target) });
    }
    if let Some(bars) = page.extra.get("bars").and_then(Value::as_array) {
        out["bars"] = json!(bars
            .iter()
            .map(|b| {
                let key = b["key"].as_str().unwrap_or_default();
                let sum: f64 = todays.iter().filter_map(|e| e.extra.get(key).and_then(Value::as_f64)).sum();
                json!({ "label": b["label"], "value": number(sum), "max": b["max"], "unit": b["unit"] })
            })
            .collect::<Vec<_>>());
    }
    out
}

/// One document as an item a reader opens.
fn item(doc: &Document) -> Value {
    let mut sub = Vec::new();
    if let Some(n) = doc.number {
        sub.push(format!("Episode {n}"));
    }
    if let Some(day) = &doc.day {
        sub.push(day.clone());
    }
    json!({ "id": doc.id, "title": doc.title, "sub": sub.join(" · "), "pages": doc.pages })
}

/// Documents as the reader: the newest to read now, and every one kept,
/// by series (one-off ones under Other stories).
#[must_use]
pub fn reader(page: &BotPage, docs: &[Document]) -> Value {
    let mut out = heading(page, "reader");
    let Some(latest) = docs.first() else {
        out["note"] = json!("No stories yet.");
        return out;
    };
    let series = match (latest.collection.as_str(), latest.number) {
        ("", _) => String::new(),
        (c, Some(n)) => format!("{c} · episode {n}"),
        (c, None) => c.to_owned(),
    };
    out["story"] = json!({ "title": latest.title, "series": series, "note": latest.note, "pages": latest.pages });
    // Series in the order they began; episodes in order.
    let mut names: Vec<&str> = Vec::new();
    for d in docs.iter().rev() {
        if !d.collection.is_empty() && !names.contains(&d.collection.as_str()) {
            names.push(&d.collection);
        }
    }
    let mut tabs = Vec::new();
    if !names.is_empty() {
        let sections: Vec<Value> = names
            .iter()
            .map(|name| {
                let mut eps: Vec<&Document> = docs.iter().filter(|d| d.collection == *name).collect();
                eps.sort_by_key(|d| (d.number.unwrap_or(i64::MAX), d.created_ms));
                json!({ "title": name, "items": eps.into_iter().map(item).collect::<Vec<_>>() })
            })
            .collect();
        tabs.push(json!({ "label": "Series", "sections": sections }));
    }
    let others: Vec<Value> = docs.iter().filter(|d| d.collection.is_empty()).map(item).collect();
    if !others.is_empty() {
        tabs.push(json!({ "label": "Other stories", "sections": [{ "items": others }] }));
    }
    if !tabs.is_empty() {
        out["tabs"] = json!(tabs);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(id: &str, collection: &str, n: Option<i64>, at: i64) -> Document {
        Document {
            id: id.into(),
            collection: collection.into(),
            number: n,
            title: format!("Story {id}"),
            pages: vec![format!("Text of {id}.")],
            created_ms: at,
            ..Document::default()
        }
    }

    fn films(layout: &str) -> (BotPage, Vec<ListItem>) {
        let page = BotPage {
            kind: "list".into(),
            layout: layout.into(),
            title: "Friday Movies".into(),
            subtitle: String::new(),
            target: None,
            unit: String::new(),
            extra: json!({ "note": "Picked for Friday" }),
        };
        let item = |id: &str, list: &str, title: &str, status: &str| ListItem {
            id: id.into(),
            list: list.into(),
            title: title.into(),
            status: status.into(),
            link: "https://www.imdb.com/title/tt1/".into(),
            tags: "family".into(),
            ..ListItem::default()
        };
        (page, vec![item("a", "Watch list", "Paddington", "todo"), item("b", "Watch list", "Up", "done"), item("c", "Watched", "Wall-E", "")])
    }

    #[test]
    fn lists_show_as_a_checklist_or_as_cards() {
        let (page, items) = films("checklist");
        let v = lists(&page, &items);
        assert_eq!(v["layout"], "checklist");
        assert_eq!(v["sections"][0]["title"], "Watch list");
        assert_eq!(v["sections"][0]["items"][1]["done"], true);
        assert_eq!(v["sections"][1]["items"][0].get("check"), None, "no status: no tick box");
        assert_eq!(v["progress"], json!({ "label": "Done", "done": 1, "total": 2 }));
        assert_eq!(v["note"], "Picked for Friday");
        let (page, items) = films("cards");
        let v = lists(&page, &items);
        assert_eq!(v["tabs"][1]["label"], "Watched");
        assert_eq!(v["tabs"][0]["sections"][0]["items"][0]["link"], "https://www.imdb.com/title/tt1/");
    }

    #[test]
    fn a_log_is_a_calendar_whose_totals_the_home_adds_up() {
        let page = BotPage {
            kind: "log".into(),
            layout: "calendar".into(),
            title: "Calorie Tracker".into(),
            subtitle: String::new(),
            target: Some(1900.0),
            unit: "kcal".into(),
            extra: json!({ "bars": [ { "label": "Protein", "key": "protein", "max": 151, "unit": "g" } ] }),
        };
        let meal = |id: &str, at: &str, kcal: f64, protein: f64| LogEntry {
            id: id.into(),
            at: at.into(),
            title: "Meal".into(),
            amount: Some(kcal),
            unit: "kcal".into(),
            source: "label".into(),
            extra: json!({ "protein": protein }),
            ..LogEntry::default()
        };
        let entries = [meal("a", "2026-12-01T19:00", 700.0, 30.0), meal("b", "2026-12-02T08:10", 90.0, 1.0), meal("c", "2026-12-02T13:57", 470.5, 23.0)];
        let v = calendar(&page, &entries, "2026-12-02");
        assert_eq!(v["days"]["2026-12-02"]["total"], 560.5);
        assert_eq!(v["days"]["2026-12-01"]["total"], 700);
        assert_eq!(v["days"]["2026-12-02"]["items"][1]["time"], "13:57");
        assert_eq!(v["ring"], json!({ "value": 560.5, "max": 1900 }));
        assert_eq!(v["bars"][0]["value"], 24);
        assert_eq!((v["target"].clone(), v["unit"].clone()), (json!(1900), json!("kcal")));
    }

    #[test]
    fn documents_read_as_tonights_story_and_every_series() {
        let store = Store::open_in_memory().unwrap();
        let page = BotPage {
            kind: "documents".into(),
            layout: "reader".into(),
            title: "Bedtime Stories".into(),
            subtitle: "J · 6 years".into(),
            target: None,
            unit: String::new(),
            extra: json!({ "badge": { "text": "Tonight: Episode 3", "tone": "ok" } }),
        };
        store.set_bot_page("stories", &page).unwrap();
        for d in [doc("ep-1", "Pip", Some(1), 1), doc("ep-2", "Pip", Some(2), 2), doc("dragon", "", None, 3), doc("ep-3", "Pip", Some(3), 4)] {
            store.put_document("stories", &d).unwrap();
        }
        let v = page_json(&store, "stories", "2026-12-02").unwrap().unwrap();
        assert_eq!(v["layout"], "reader");
        assert_eq!(v["story"]["title"], "Story ep-3");
        assert_eq!(v["story"]["series"], "Pip · episode 3");
        assert_eq!(v["badge"]["text"], "Tonight: Episode 3");
        let series = &v["tabs"][0]["sections"][0];
        assert_eq!(series["title"], "Pip");
        let ids: Vec<&str> = series["items"].as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["ep-1", "ep-2", "ep-3"]);
        assert_eq!(series["items"][1]["pages"][0], "Text of ep-2.");
        assert_eq!(v["tabs"][1]["label"], "Other stories");
        assert_eq!(v["tabs"][1]["sections"][0]["items"][0]["id"], "dragon");
        assert!(page_json(&store, "no-rows", "2026-12-02").unwrap().is_none(), "a page still in a file");
    }
}
