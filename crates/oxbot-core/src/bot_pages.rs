//! A bot's page built from its data (`store::bot_data`): storing is one
//! part, showing another. The page is the same JSON the app draws today
//! (FORMAT.md's layouts), so a bot keeps rows and the app needs no change;
//! a layout made for one bot later reads the same rows.

use serde_json::{Value, json};

use crate::store::{BotPage, Document, Store, StoreError};

/// The most documents a page shows.
const MOST_DOCUMENTS: u32 = 200;

/// `bot`'s page as the app draws it, from its rows; `None` when it keeps
/// none (its page is still a file).
///
/// # Errors
/// SQLite fails.
pub fn page_json(store: &Store, bot: &str) -> Result<Option<Value>, StoreError> {
    let Some(page) = store.bot_page(bot)? else {
        return Ok(None);
    };
    Ok(Some(match page.kind.as_str() {
        "documents" => reader(&page, &store.documents(bot, None, MOST_DOCUMENTS)?),
        // The other types come with their layouts.
        _ => json!({ "layout": "cards", "title": page.title, "note": "This page's type isn't shown yet." }),
    }))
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
    let mut out = json!({ "layout": "reader", "title": page.title });
    if !page.subtitle.is_empty() {
        out["subtitle"] = json!(page.subtitle);
    }
    if let Some(badge) = page.extra.get("badge") {
        out["badge"] = badge.clone();
    }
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
        let v = page_json(&store, "stories").unwrap().unwrap();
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
        assert!(page_json(&store, "no-rows").unwrap().is_none(), "a page still in a file");
    }
}
