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
        ViewEdit::Add { title, day, step, tab } => add(
            page,
            title,
            &Place {
                day: day.as_deref(),
                step: step.map(|s| s as usize),
                tab: tab.map(|t| t as usize),
            },
        ),
        ViewEdit::AddStep { label } => add_step(page, label),
        ViewEdit::Remove { item } => remove(page, item),
        ViewEdit::RemovePage { index } => remove_page(page, *index as usize),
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

/// Where an item added by hand goes.
#[derive(Default)]
struct Place<'a> {
    day: Option<&'a str>,
    step: Option<usize>,
    tab: Option<usize>,
}

/// `map[key]`, made a `kind` (`{}` or `[]`) if it's missing or not one.
fn slot<'a>(map: &'a mut serde_json::Map<String, Value>, key: &str, kind: &Value) -> &'a mut Value {
    let v = map.entry(key).or_insert_with(|| kind.clone());
    if std::mem::discriminant(v) != std::mem::discriminant(kind) {
        *v = kind.clone();
    }
    v
}

/// The first list of `sections` (one is made if there's none).
fn first_list(sections: &mut Value) -> Option<&mut Vec<Value>> {
    let list = sections.as_array_mut()?;
    if list.is_empty() {
        list.push(serde_json::json!({ "items": [] }));
    }
    let first = list.first_mut()?.as_object_mut()?;
    slot(first, "items", &serde_json::json!([])).as_array_mut()
}

fn add(page: &mut Value, title: &str, place: &Place) {
    let title = title.trim();
    if title.is_empty() {
        return;
    }
    let item = serde_json::json!({ "id": new_id(), "title": title, "check": true });
    let Some(page) = page.as_object_mut() else {
        return;
    };
    let layout = page.get("layout").and_then(Value::as_str).unwrap_or("").to_owned();
    let list: Option<&mut Vec<Value>> = match layout.as_str() {
        // A story: what was typed is a new page.
        "reader" => {
            let story = slot(page, "story", &serde_json::json!({}));
            let Some(story) = story.as_object_mut() else {
                return;
            };
            story.entry("title").or_insert_with(|| Value::String("Story".into()));
            if let Some(pages) = slot(story, "pages", &serde_json::json!([])).as_array_mut() {
                pages.push(Value::String(title.to_owned()));
            }
            return;
        }
        // An itinerary: a stop on the open day (the first one is made).
        "trail" => {
            let steps = slot(page, "steps", &serde_json::json!([]));
            let Some(steps) = steps.as_array_mut() else {
                return;
            };
            if steps.is_empty() {
                steps.push(serde_json::json!({ "label": "Day 1", "items": [] }));
            }
            let at = place.step.unwrap_or(0).min(steps.len() - 1);
            let Some(step) = steps[at].as_object_mut() else {
                return;
            };
            slot(step, "items", &serde_json::json!([])).as_array_mut()
        }
        // Cards in tabs: the open tab's first list.
        "cards" if place.tab.is_some() && page.get("tabs").and_then(Value::as_array).is_some_and(|t| !t.is_empty()) => {
            let tabs = slot(page, "tabs", &serde_json::json!([]));
            let Some(tabs) = tabs.as_array_mut() else {
                return;
            };
            let at = place.tab.unwrap_or(0).min(tabs.len() - 1);
            let Some(tab) = tabs[at].as_object_mut() else {
                return;
            };
            first_list(slot(tab, "sections", &serde_json::json!([])))
        }
        // A day of a plan or calendar.
        _ if place.day.is_some_and(|d| d.len() == 10 && d.as_bytes()[4] == b'-') => {
            let days = slot(page, "days", &serde_json::json!({}));
            let Some(days) = days.as_object_mut() else {
                return;
            };
            let day = slot(days, place.day.unwrap_or_default(), &serde_json::json!({}));
            let Some(day) = day.as_object_mut() else {
                return;
            };
            slot(day, "items", &serde_json::json!([])).as_array_mut()
        }
        _ => first_list(slot(page, "sections", &serde_json::json!([]))),
    };
    if let Some(list) = list {
        list.push(item);
    }
}

/// A new step (an itinerary's day) at the end of a trail.
fn add_step(page: &mut Value, label: &str) {
    let label = label.trim();
    if label.is_empty() {
        return;
    }
    if let Some(steps) = page
        .as_object_mut()
        .and_then(|p| slot(p, "steps", &serde_json::json!([])).as_array_mut())
    {
        steps.push(serde_json::json!({ "label": label, "items": [] }));
    }
}

/// Removes page `index` of a reader's story.
fn remove_page(page: &mut Value, index: usize) {
    if let Some(pages) = page.pointer_mut("/story/pages").and_then(Value::as_array_mut)
        && index < pages.len()
    {
        pages.remove(index);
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
        apply(&mut p, &ViewEdit::Add { title: " Milk ".into(), day: None, step: None, tab: None });
        let id = p["sections"][0]["items"][0]["id"].as_str().unwrap().to_owned();
        assert_eq!(p["sections"][0]["items"][0]["title"], "Milk");
        apply(&mut p, &ViewEdit::Add { title: "Fractions".into(), day: Some("2026-12-01".into()), step: None, tab: None });
        assert_eq!(p["days"]["2026-12-01"]["items"][0]["title"], "Fractions");
        apply(&mut p, &ViewEdit::Add { title: "  ".into(), day: None, step: None, tab: None });
        assert_eq!(p["sections"][0]["items"].as_array().unwrap().len(), 1);
        apply(&mut p, &ViewEdit::Remove { item: id });
        assert_eq!(p["sections"][0]["items"].as_array().unwrap().len(), 0);
    }

    fn add(p: &mut Value, title: &str, day: Option<&str>, step: Option<u32>, tab: Option<u32>) {
        apply(p, &ViewEdit::Add { title: title.into(), day: day.map(Into::into), step, tab });
    }

    #[test]
    fn a_trip_is_kept_by_hand_day_by_day() {
        // An empty itinerary: the first stop makes Day 1.
        let mut p = starter("trail", "Itinerary");
        add(&mut p, "Senso-ji at 9", None, None, None);
        assert_eq!(p["steps"][0]["label"], "Day 1");
        assert_eq!(p["steps"][0]["items"][0]["title"], "Senso-ji at 9");
        apply(&mut p, &ViewEdit::AddStep { label: "Day 2 · Kyoto".into() });
        add(&mut p, "Fushimi Inari", None, Some(1), None);
        assert_eq!(p["steps"][1]["items"][0]["title"], "Fushimi Inari");
        // A step past the end goes on the last day.
        add(&mut p, "Ramen", None, Some(9), None);
        assert_eq!(p["steps"][1]["items"][1]["title"], "Ramen");
        let id = p["steps"][1]["items"][1]["id"].as_str().unwrap().to_owned();
        apply(&mut p, &ViewEdit::Remove { item: id });
        assert_eq!(p["steps"][1]["items"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn cards_go_in_the_open_tab_and_a_story_gets_pages() {
        let mut p = json!({ "layout": "cards", "tabs": [{ "label": "Open", "sections": [] }, { "label": "Done", "sections": [{ "items": [] }] }] });
        add(&mut p, "Dentist claim", None, None, Some(1));
        assert_eq!(p["tabs"][1]["sections"][0]["items"][0]["title"], "Dentist claim");
        add(&mut p, "Physio", None, None, Some(0));
        assert_eq!(p["tabs"][0]["sections"][0]["items"][0]["title"], "Physio");
        let mut s = starter("reader", "Stories");
        add(&mut s, "Once upon a time…", None, None, None);
        add(&mut s, "The end.", None, None, None);
        assert_eq!(s["story"]["pages"], json!(["Once upon a time…", "The end."]));
        apply(&mut s, &ViewEdit::RemovePage { index: 0 });
        assert_eq!(s["story"]["pages"], json!(["The end."]));
        apply(&mut s, &ViewEdit::RemovePage { index: 7 });
        assert_eq!(s["story"]["pages"], json!(["The end."]));
    }

    #[test]
    fn every_layout_takes_an_item_by_hand() {
        for layout in ["calendar", "plan", "trail", "checklist", "cards", "reader"] {
            let mut p = starter(layout, "Page");
            add(&mut p, "Something", Some("2026-12-01"), None, None);
            assert_ne!(p, starter(layout, "Page"), "{layout}: nothing was added");
        }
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

/// What reading a page file found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    /// It reads as it is.
    Good(String),
    /// It didn't, but a slip was mended (an unescaped quote, a trailing
    /// comma, a raw line break in a string): the mended text.
    Mended(String),
    /// It doesn't read, and couldn't be mended: why, with where.
    Broken(String),
}

/// Reads a page file's text: as it is, mended, or broken. Only data pages
/// (text starting `{`) are checked; Markdown is always good.
#[must_use]
pub fn read(text: &str) -> Read {
    if !text.trim_start().starts_with('{') {
        return Read::Good(text.to_owned());
    }
    let Err(err) = serde_json::from_str::<Value>(text) else {
        return Read::Good(text.to_owned());
    };
    let mended = mend(text);
    if let Ok(v) = serde_json::from_str::<Value>(&mended) {
        return Read::Mended(serde_json::to_string_pretty(&v).unwrap_or(mended));
    }
    let line = text.lines().nth(err.line().saturating_sub(1)).unwrap_or_default();
    let col = err.column().saturating_sub(1);
    let near: String = line.chars().skip(col.saturating_sub(40)).take(80).collect();
    Read::Broken(format!("{err}, near: {near}"))
}

/// Mends what models get wrong writing JSON by hand: a `"` inside a string
/// left unescaped (a quote is the string's end only when what follows it
/// could follow a string), raw line breaks and tabs inside strings, and a
/// comma before `}` or `]`.
fn mend(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 16);
    let mut in_str = false;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            match c {
                '\\' => {
                    out.push(c);
                    if let Some(&next) = chars.get(i + 1) {
                        out.push(next);
                        i += 1;
                    }
                }
                '"' => {
                    let next = chars[i + 1..].iter().find(|c| !c.is_whitespace()).copied();
                    if matches!(next, None | Some(',' | '}' | ']' | ':')) {
                        in_str = false;
                        out.push('"');
                    } else {
                        out.push_str("\\\"");
                    }
                }
                '\n' => out.push_str("\\n"),
                '\r' => {}
                '\t' => out.push_str("\\t"),
                _ => out.push(c),
            }
        } else {
            match c {
                '"' => {
                    in_str = true;
                    out.push(c);
                }
                ',' => {
                    let next = chars[i + 1..].iter().find(|c| !c.is_whitespace()).copied();
                    if !matches!(next, Some('}' | ']')) {
                        out.push(c);
                    }
                }
                _ => out.push(c),
            }
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod read_tests {
    use super::*;

    #[test]
    fn a_quote_left_unescaped_in_a_story_is_mended() {
        let broken = r#"{"layout": "reader", "story": {"title": "Ep 5", "pages": ["\"Goodnight,\" Pip whispered. "Goodnight, Moth.\""]}}"#;
        let Read::Mended(text) = read(broken) else { panic!("{:?}", read(broken)) };
        let v: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["story"]["pages"][0], "\"Goodnight,\" Pip whispered. \"Goodnight, Moth.\"");
    }

    #[test]
    fn line_breaks_and_trailing_commas_are_mended_and_good_pages_left_alone() {
        let Read::Mended(text) = read("{\"layout\": \"checklist\", \"title\": \"Two\nlines\", \"sections\": [],}") else { panic!() };
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap()["title"], "Two\nlines");
        let good = "{\"layout\": \"plan\"}";
        assert_eq!(read(good), Read::Good(good.to_owned()));
        assert_eq!(read("# Notes\n- a"), Read::Good("# Notes\n- a".to_owned()));
        assert!(matches!(read("{\"layout\": \"plan\", \"days\": {"), Read::Broken(_)), "cut off: not guessed");
    }
}
