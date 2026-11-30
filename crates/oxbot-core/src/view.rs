//! A bot's page as data (`view.json`): what the app may change in it
//! itself. Ticking an item sets its `done`; clearing removes items. Items
//! are found by their `id` wherever they are in the page, so this works
//! for every layout (see FORMAT.md in the jay-rajan/oxbot-bots repo).

use oxbot_protocol::ViewEdit;
use serde_json::Value;

/// Applies `edit` to `page`.
pub fn apply(page: &mut Value, edit: &ViewEdit) {
    match edit {
        ViewEdit::Tick { item, done } => {
            tick(page, item, *done);
        }
        ViewEdit::Clear { all } => clear(page, *all),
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
