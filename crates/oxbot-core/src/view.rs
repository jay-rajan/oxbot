//! A bot's page as data (`view.json`): what the app may change in it
//! itself, by hand, with no AI. Ticking an item sets its `done`; clearing
//! and removing take items out; adding puts one with a tick box on a day
//! or in the first list. Items are found by their `id` wherever they are in
//! the page, so this works for every layout (see FORMAT.md in the
//! jay-rajan/oxbot-bots repo).

use oxbot_protocol::ViewEdit;
use serde_json::Value;

/// Applies `edit` to `page`.
pub fn apply(page: &mut Value, edit: &ViewEdit) {
    match edit {
        ViewEdit::Tick { item, done } => {
            tick(page, item, *done);
        }
        ViewEdit::Clear { all } => clear(page, *all),
        ViewEdit::Add { title, day } => add(page, title, day.as_deref()),
        ViewEdit::Remove { item } => remove(page, item),
    }
}

/// A new page of `layout` (`checklist`, `plan`…) titled `title`, for a
/// bot whose page doesn't exist yet: the first item added by hand starts it.
#[must_use]
pub fn starter(layout: &str, title: &str) -> Value {
    serde_json::json!({ "layout": layout, "title": title, "sections": [{ "items": [] }] })
}

/// An item id no other has: from the time, and a counter for the same instant.
fn new_id() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    format!("h{nanos:x}{:x}", N.fetch_add(1, Ordering::Relaxed))
}

fn add(page: &mut Value, title: &str, day: Option<&str>) {
    let title = title.trim();
    if title.is_empty() {
        return;
    }
    let item = serde_json::json!({ "id": new_id(), "title": title, "check": true });
    let Some(page) = page.as_object_mut() else { return };
    let list = if let Some(day) = day.filter(|d| d.len() == 10 && d.as_bytes()[4] == b'-') {
        let days = page.entry("days").or_insert_with(|| serde_json::json!({}));
        let Some(days) = days.as_object_mut() else { return };
        let day = days.entry(day).or_insert_with(|| serde_json::json!({}));
        let Some(day) = day.as_object_mut() else { return };
        day.entry("items").or_insert_with(|| serde_json::json!([]))
    } else {
        let sections = page.entry("sections").or_insert_with(|| serde_json::json!([]));
        let Some(sections) = sections.as_array_mut() else { return };
        if sections.is_empty() {
            sections.push(serde_json::json!({ "items": [] }));
        }
        let Some(first) = sections[0].as_object_mut() else { return };
        first.entry("items").or_insert_with(|| serde_json::json!([]))
    };
    if let Some(list) = list.as_array_mut() {
        list.push(item);
    }
}

/// Removes the item with `id` from whichever list it's in.
fn remove(v: &mut Value, id: &str) {
    match v {
        Value::Object(map) => map.values_mut().for_each(|v| remove(v, id)),
        Value::Array(list) => {
            list.retain(|item| item.get("id").and_then(Value::as_str) != Some(id));
            for v in list.iter_mut() {
                remove(v, id);
            }
        }
        _ => {}
    }
}

fn tick(v: &mut Value, item: &str, done: bool) -> bool {
    match v {
        Value::Object(map) => {
            if map.get("id").and_then(Value::as_str) == Some(item) {
                map.insert("done".into(), Value::Bool(done));
                return true;
            }
            map.values_mut().any(|v| tick(v, item, done))
        }
        Value::Array(list) => list.iter_mut().any(|v| tick(v, item, done)),
        _ => false,
    }
}

/// Removes ticked items (`all`: every item with a tick box) from every
/// list in the page.
fn clear(v: &mut Value, all: bool) {
    match v {
        Value::Object(map) => map.values_mut().for_each(|v| clear(v, all)),
        Value::Array(list) => {
            list.retain(|item| {
                let done = item.get("done").and_then(Value::as_bool) == Some(true);
                let checkable = item.get("check").and_then(Value::as_bool) == Some(true);
                !(done || (all && checkable))
            });
            for v in list.iter_mut() {
                clear(v, all);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn page() -> Value {
        json!({"layout": "checklist", "sections": [
            {"title": "Kitchen", "items": [
                {"id": "a", "title": "Descale the kettle", "check": true},
                {"id": "b", "title": "Clean the oven", "check": true, "done": true},
                {"title": "A note", "sub": "not a task"}
            ]}
        ]})
    }

    #[test]
    fn ticks_an_item_anywhere() {
        let mut p = page();
        apply(&mut p, &ViewEdit::Tick { item: "a".into(), done: true });
        assert_eq!(p["sections"][0]["items"][0]["done"], json!(true));
        apply(&mut p, &ViewEdit::Tick { item: "b".into(), done: false });
        assert_eq!(p["sections"][0]["items"][1]["done"], json!(false));
    }

    #[test]
    fn adds_by_hand_on_a_day_or_to_the_first_list_and_removes() {
        let mut p = starter("checklist", "To-do");
        apply(&mut p, &ViewEdit::Add { title: " Milk ".into(), day: None });
        let id = p["sections"][0]["items"][0]["id"].as_str().unwrap().to_owned();
        assert_eq!(p["sections"][0]["items"][0]["title"], "Milk");
        apply(&mut p, &ViewEdit::Add { title: "Fractions".into(), day: Some("2026-12-01".into()) });
        assert_eq!(p["days"]["2026-12-01"]["items"][0]["title"], "Fractions");
        apply(&mut p, &ViewEdit::Add { title: "  ".into(), day: None });
        assert_eq!(p["sections"][0]["items"].as_array().unwrap().len(), 1);
        apply(&mut p, &ViewEdit::Remove { item: id });
        assert_eq!(p["sections"][0]["items"].as_array().unwrap().len(), 0);
    }

    #[test]
    fn clears_done_or_every_task() {
        let mut p = page();
        apply(&mut p, &ViewEdit::Clear { all: false });
        let items = p["sections"][0]["items"].as_array().unwrap();
        assert_eq!(items.len(), 2, "the ticked one went");
        let mut p = page();
        apply(&mut p, &ViewEdit::Clear { all: true });
        let items = p["sections"][0]["items"].as_array().unwrap();
        assert_eq!(items.len(), 1, "only the note stays");
    }
}
