//! A bot's page built from its data (`store::bot_data`): storing is one
//! part, showing another. The page is the same JSON the app draws today
//! (FORMAT.md's layouts), so a bot keeps rows and the app needs no change;
//! a layout made for one bot later reads the same rows.

use serde_json::{Value, json};

use crate::store::{BotPage, Document, ListItem, LogEntry, PlanStep, Store, StoreError};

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
        "list" => lists(&page, &store.list_items(bot, None)?, today),
        "plan" => plan(&page, &store.plan_steps(bot)?, &store.list_items(bot, None)?, today),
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
fn list_item(item: &ListItem, today: &str) -> Value {
    let ticks = matches!(item.status.as_str(), "todo" | "done");
    let mut out = json!({ "id": item.id, "title": item.title });
    if !item.details.is_empty() {
        out["sub"] = json!(item.details);
    }
    if !item.link.is_empty() {
        out["link"] = json!(item.link);
    }
    if let Some(due) = &item.due {
        out["time"] = json!(when(due, today));
        // As kept (`2026-12-17T09:00`): the List page groups and sorts by
        // it; older apps ignore it.
        out["due"] = json!(due);
    }
    // A picture of it (a film's poster): the List page shows big cards.
    if let Some(image) = item.extra.get("image").and_then(Value::as_str).filter(|u| u.starts_with("https://")) {
        out["image"] = json!(image);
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

/// A due date as people read it: `2027-01-06` is "Wed, Jan 6" (with the
/// year when it isn't this year's or the coming months'), a time after it
/// kept ("Thu, Dec 17, 9:00 AM"); anything else as it was written.
fn when(due: &str, today: &str) -> String {
    use chrono::{Datelike as _, NaiveDate, NaiveTime};
    let Some(date) = due.get(..10).and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()) else {
        return due.to_owned();
    };
    let now = NaiveDate::parse_from_str(today.get(..10).unwrap_or(today), "%Y-%m-%d").ok();
    let far = now.is_none_or(|n| date.year() != n.year() && (date - n).num_days().abs() > 270);
    let mut out = if far { date.format("%a, %b %-d, %Y").to_string() } else { date.format("%a, %b %-d").to_string() };
    if let Some(time) = due.get(11..16).and_then(|t| NaiveTime::parse_from_str(t, "%H:%M").ok()) {
        out.push_str(&time.format(", %-I:%M %p").to_string());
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
fn sections(items: &[&ListItem], today: &str) -> Vec<Value> {
    let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
    for item in items {
        let group = item.extra.get("group").and_then(Value::as_str).unwrap_or_default().to_owned();
        match groups.iter_mut().find(|(g, _)| *g == group) {
            Some((_, v)) => v.push(list_item(item, today)),
            None => groups.push((group, vec![list_item(item, today)])),
        }
    }
    groups
        .into_iter()
        .map(|(g, items)| if g.is_empty() { json!({ "items": items }) } else { json!({ "title": g, "items": items }) })
        .collect()
}

/// A To-do's groups as the bot set them (`page_set`'s `group`): by
/// list (each list, or each item's `extra.group`, a section; the
/// default), by week or by day.
fn grouping(page: &BotPage) -> &str {
    match page.extra.get("group").and_then(Value::as_str) {
        Some(g @ ("week" | "day")) => g,
        _ => "list",
    }
}

/// An item's section by name: its group, else its list.
fn name_of(item: &ListItem) -> &str {
    item.extra.get("group").and_then(Value::as_str).map(str::trim).filter(|g| !g.is_empty()).unwrap_or(&item.list)
}

/// Sections by name, in order: lists to tick first, then dated ones,
/// then the rest (a list of emails read); in each, dated items soonest
/// first (done ones in their place), undated after in their order.
fn named_sections(items: &[&ListItem], today: &str) -> Vec<Value> {
    let mut groups: Vec<(&str, Vec<&ListItem>)> = Vec::new();
    for item in items {
        match groups.iter_mut().find(|(n, _)| *n == name_of(item)) {
            Some((_, v)) => v.push(item),
            None => groups.push((name_of(item), vec![item])),
        }
    }
    groups.sort_by_key(|(_, items)| {
        let ticks = items.iter().any(|i| matches!(i.status.as_str(), "todo" | "done"));
        let dated = items.iter().any(|i| i.due.is_some());
        match (ticks, dated) {
            (true, _) => 0,
            (false, true) => 1,
            (false, false) => 2,
        }
    });
    groups
        .into_iter()
        .map(|(name, mut items)| {
            items.sort_by(|a, b| (a.due.is_none(), &a.due).cmp(&(b.due.is_none(), &b.due)));
            section(name, &items, today)
        })
        .collect()
}

fn section(title: &str, items: &[&ListItem], today: &str) -> Value {
    let mut s = json!({ "items": items.iter().map(|i| list_item(i, today)).collect::<Vec<_>>() });
    if !title.trim().is_empty() {
        s["title"] = json!(title);
    }
    s
}

/// The week (from Monday) or the day a date is in, as a key and in words:
/// "This week", "Next week", "Week of Mon, Dec 28"; "Today", "Tomorrow",
/// "Wed, Dec 16".
fn period(due: &str, today: &str, week: bool) -> Option<(chrono::NaiveDate, String)> {
    use chrono::{Datelike as _, Duration, NaiveDate};
    let date = NaiveDate::parse_from_str(due.get(..10)?, "%Y-%m-%d").ok()?;
    let now = NaiveDate::parse_from_str(today.get(..10).unwrap_or(today), "%Y-%m-%d").ok()?;
    if !week {
        let words = match (date - now).num_days() {
            0 => "Today".to_owned(),
            1 => "Tomorrow".to_owned(),
            -1 => "Yesterday".to_owned(),
            _ => when(&date.to_string(), today),
        };
        return Some((date, words));
    }
    let monday = |d: NaiveDate| d - Duration::days(i64::from(d.weekday().num_days_from_monday()));
    let (start, this) = (monday(date), monday(now));
    let words = match (start - this).num_days() {
        0 => "This week".to_owned(),
        7 => "Next week".to_owned(),
        -7 => "Last week".to_owned(),
        _ => format!("Week of {}", when(&start.to_string(), today)),
    };
    Some((start, words))
}

/// Dated items by week or day, soonest first (done ones in their place);
/// the undated after, by name.
fn dated_sections(items: &[&ListItem], today: &str, week: bool) -> Vec<Value> {
    let mut dated: Vec<(chrono::NaiveDate, String, &ListItem)> = Vec::new();
    let mut rest: Vec<&ListItem> = Vec::new();
    for item in items {
        match item.due.as_deref().and_then(|d| period(d, today, week)) {
            Some((key, words)) => dated.push((key, words, item)),
            None => rest.push(item),
        }
    }
    dated.sort_by(|a, b| (a.0, &a.2.due).cmp(&(b.0, &b.2.due)));
    let mut out: Vec<(String, Vec<&ListItem>)> = Vec::new();
    for (_, words, item) in dated {
        match out.last_mut() {
            Some((w, v)) if *w == words => v.push(item),
            _ => out.push((words, vec![item])),
        }
    }
    let mut sections: Vec<Value> = out.iter().map(|(w, v)| section(w, v, today)).collect();
    let mut undated = named_sections(&rest, today);
    // Undated items under no name, after dated groups: "Anytime".
    for s in &mut undated {
        if s.get("title").is_none() && !sections.is_empty() {
            s["title"] = json!("Anytime");
        }
    }
    sections.extend(undated);
    sections
}

/// A bot's lists as its To-do: one page, in sections by list, by week or
/// by day (`grouping`), with progress when things can be ticked. Shown as
/// a checklist (every app draws it); no tabs, no badge, so every To-do
/// looks the same.
#[must_use]
pub fn lists(page: &BotPage, items: &[ListItem], today: &str) -> Value {
    let mut out = heading(page, "checklist");
    if let Some(m) = out.as_object_mut() {
        m.remove("badge");
    }
    let all: Vec<&ListItem> = items.iter().collect();
    out["sections"] = json!(match grouping(page) {
        "week" => dated_sections(&all, today, true),
        "day" => dated_sections(&all, today, false),
        _ => named_sections(&all, today),
    });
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
        let sums = |of: &[&LogEntry]| {
            json!(bars
                .iter()
                .map(|b| {
                    let key = b["key"].as_str().unwrap_or_default();
                    let sum: f64 = of.iter().filter_map(|e| e.extra.get(key).and_then(Value::as_f64)).sum();
                    json!({ "label": b["label"], "value": number(sum), "max": b["max"], "unit": b["unit"] })
                })
                .collect::<Vec<_>>())
        };
        out["bars"] = sums(&todays);
        // Each day's too, so the page shows the day picked, not only today.
        if let Some(days) = out["days"].as_object_mut() {
            for (day, v) in days.iter_mut() {
                let of: Vec<&LogEntry> = entries.iter().filter(|e| e.at.starts_with(day.as_str())).collect();
                v["bars"] = sums(&of);
            }
        }
    }
    out
}

/// A trip's days in the order the family added them (`extra.days`), kept
/// even before a day has a stop.
#[must_use]
pub fn trip_days_kept(page: &BotPage) -> Vec<&str> {
    page.extra.get("days").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default()
}

/// One plan step as the app draws it.
fn step_item(step: &PlanStep) -> Value {
    let mut out = json!({ "id": step.id, "title": step.title });
    let sub: Vec<&str> = [step.place.as_str(), step.details.as_str()].into_iter().filter(|t| !t.is_empty()).collect();
    if !sub.is_empty() {
        out["sub"] = json!(sub.join(" · "));
    }
    for (key, v) in [("time", &step.time), ("link", &step.link), ("travel", &step.travel)] {
        if !v.is_empty() {
            out[key] = json!(v);
        }
    }
    if let Some(done) = step.done {
        out["check"] = json!(true);
        out["done"] = json!(done);
    }
    for key in ["meal", "tag", "tone", "value"] {
        if let Some(v) = step.extra.get(key) {
            out[key] = v.clone();
        }
    }
    out
}

/// Plan steps as a trip, day by day (trail: each day a step), or as a week
/// plan (plan: dated days); the bot's lists, if it keeps some too (stays to
/// compare), as tabs beside it.
#[must_use]
pub fn plan(page: &BotPage, steps: &[PlanStep], items: &[ListItem], today: &str) -> Value {
    let trail = page.layout == "trail";
    let mut out = heading(page, if trail { "trail" } else { "plan" });
    if trail {
        // Days added by hand before they have stops come first, in order.
        let mut days: Vec<(&str, Vec<Value>)> = trip_days_kept(page).into_iter().map(|d| (d, Vec::new())).collect();
        for s in steps {
            match days.iter_mut().find(|(d, _)| *d == s.day) {
                Some((_, v)) => v.push(step_item(s)),
                None => days.push((&s.day, vec![step_item(s)])),
            }
        }
        out["steps"] = json!(days.into_iter().map(|(label, items)| json!({ "label": label, "items": items })).collect::<Vec<_>>());
    } else {
        let mut days = serde_json::Map::new();
        for s in steps {
            let day = days.entry(s.day.clone()).or_insert_with(|| json!({ "items": [] }));
            if let Some(list) = day["items"].as_array_mut() {
                list.push(step_item(s));
            }
        }
        out["days"] = Value::Object(days);
        let ticks: Vec<&PlanStep> = steps.iter().filter(|s| s.done.is_some()).collect();
        if !ticks.is_empty() {
            let done = ticks.iter().filter(|s| s.done == Some(true)).count();
            out["progress"] = json!({ "label": "Done", "done": done, "total": ticks.len() });
        }
    }
    let lists = by_list(items);
    if !lists.is_empty() {
        out["tabs"] = json!(lists
            .iter()
            .map(|(name, items)| json!({ "label": if name.is_empty() { "More" } else { name }, "sections": sections(items, today) }))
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
    fn a_to_do_puts_lists_to_tick_first_in_date_order_with_dates_as_people_read_them() {
        let (page, _) = films("checklist");
        let item = |id: &str, list: &str, status: &str, due: Option<&str>| ListItem {
            id: id.into(),
            list: list.into(),
            title: id.into(),
            status: status.into(),
            due: due.map(Into::into),
            ..ListItem::default()
        };
        let items = vec![
            item("email", "Emails", "", None),
            item("feb", "To do", "todo", Some("2027-02-05")),
            item("ticked", "To do", "done", Some("2026-12-11")),
            item("dec", "To do", "todo", Some("2026-12-17T09:00")),
        ];
        let v = lists(&page, &items, "2026-12-10");
        assert_eq!(v["sections"][0]["title"], "To do");
        assert_eq!(v["sections"][1]["title"], "Emails");
        let ids: Vec<&str> = v["sections"][0]["items"].as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["ticked", "dec", "feb"], "in date order, done ones in their place");
        assert_eq!(v["sections"][0]["items"][1]["time"], "Thu, Dec 17, 9:00 AM");
        assert_eq!(v["sections"][0]["items"][1]["due"], "2026-12-17T09:00", "kept as is too, for the List page");
        assert_eq!(v["sections"][1]["items"][0].get("due"), None);
        assert_eq!(v["sections"][0]["items"][2]["time"], "Fri, Feb 5");
        assert_eq!(when("2028-03-01", "2026-12-10"), "Wed, Mar 1, 2028");
        assert_eq!(when("next week", "2026-12-10"), "next week");
    }

    #[test]
    fn every_list_is_one_to_do_without_tabs_or_badge() {
        for layout in ["checklist", "cards"] {
            let (mut page, mut items) = films(layout);
            page.extra["badge"] = json!({ "text": "Organizer" });
            items[0].extra = json!({ "image": "https://img.example/paddington.jpg" });
            items[1].extra = json!({ "image": "javascript:alert(1)" });
            let v = lists(&page, &items, "2026-12-10");
            assert_eq!(v["layout"], "checklist");
            assert_eq!(v.get("tabs"), None);
            assert_eq!(v.get("badge"), None);
            assert_eq!(v["sections"][0]["title"], "Watch list");
            assert_eq!(v["sections"][1]["title"], "Watched");
            assert_eq!(v["sections"][0]["items"][0]["image"], "https://img.example/paddington.jpg");
            assert_eq!(v["sections"][0]["items"][1].get("image"), None, "only an https picture");
            assert_eq!(v["sections"][0]["items"][1]["done"], true);
            assert_eq!(v["sections"][1]["items"][0].get("check"), None, "no status: no tick box");
            assert_eq!(v["progress"], json!({ "label": "Done", "done": 1, "total": 2 }));
            assert_eq!(v["note"], "Picked for Friday");
        }
    }

    #[test]
    fn a_to_do_groups_by_week_or_day_when_set() {
        let (mut page, _) = films("checklist");
        let item = |id: &str, due: Option<&str>| ListItem {
            id: id.into(),
            list: "Maths".into(),
            title: id.into(),
            status: "todo".into(),
            due: due.map(Into::into),
            ..ListItem::default()
        };
        // Thu Dec 10, 2026.
        let items = vec![
            item("later", Some("2027-01-05")),
            item("fri", Some("2026-12-11")),
            item("mon", Some("2026-12-14")),
            item("thu", Some("2026-12-10T16:00")),
            item("past", Some("2026-12-02")),
            item("free", None),
        ];
        page.extra["group"] = json!("week");
        let v = lists(&page, &items, "2026-12-10");
        let titles: Vec<&str> = v["sections"].as_array().unwrap().iter().map(|s| s["title"].as_str().unwrap()).collect();
        assert_eq!(titles, ["Last week", "This week", "Next week", "Week of Mon, Jan 4", "Maths"]);
        let ids: Vec<&str> = v["sections"][1]["items"].as_array().unwrap().iter().map(|i| i["id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["thu", "fri"]);
        page.extra["group"] = json!("day");
        let v = lists(&page, &items, "2026-12-10");
        let titles: Vec<&str> = v["sections"].as_array().unwrap().iter().map(|s| s["title"].as_str().unwrap()).collect();
        assert_eq!(titles, ["Wed, Dec 2", "Today", "Tomorrow", "Mon, Dec 14", "Tue, Jan 5", "Maths"]);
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
        // Each day carries its own macros, for the day picked on the page.
        assert_eq!(v["days"]["2026-12-01"]["bars"][0]["value"], 30);
        assert_eq!(v["days"]["2026-12-02"]["bars"][0]["value"], 24);
        assert_eq!(v["days"]["2026-12-02"]["bars"][0]["max"], 151);
        assert_eq!((v["target"].clone(), v["unit"].clone()), (json!(1900), json!("kcal")));
    }

    #[test]
    fn a_plan_is_a_trip_day_by_day_or_a_week_with_its_lists_as_tabs() {
        let mut page = BotPage {
            kind: "plan".into(),
            layout: "trail".into(),
            title: "Japan Trip".into(),
            subtitle: String::new(),
            target: None,
            unit: String::new(),
            extra: Value::Null,
        };
        let step = |id: &str, day: &str, title: &str| PlanStep { id: id.into(), day: day.into(), title: title.into(), ..PlanStep::default() };
        let mut first = step("a", "Day 1 · Tokyo", "Senso-ji");
        first.time = "09:00".into();
        first.travel = "8 min walk".into();
        first.place = "Asakusa".into();
        let steps = [first, step("b", "Day 1 · Tokyo", "Ueno Park"), step("c", "Day 2 · Kyoto", "Fushimi Inari")];
        let stays = [ListItem { id: "h".into(), list: "Stays".into(), title: "Hotel Granvia".into(), link: "https://x/h".into(), ..ListItem::default() }];
        let v = plan(&page, &steps, &stays, "2026-12-10");
        assert_eq!(v["layout"], "trail");
        assert_eq!(v["steps"][0]["label"], "Day 1 · Tokyo");
        assert_eq!(v["steps"][0]["items"][0], json!({ "id": "a", "title": "Senso-ji", "sub": "Asakusa", "time": "09:00", "travel": "8 min walk" }));
        assert_eq!(v["steps"][1]["items"][0]["id"], "c");
        assert_eq!(v["tabs"][0]["label"], "Stays");
        page.layout = "plan".into();
        let mut maths = step("m", "2026-12-03", "Maths");
        maths.done = Some(true);
        let v = plan(&page, &[maths, step("r", "2026-12-03", "Reading")], &[], "2026-12-10");
        assert_eq!(v["days"]["2026-12-03"]["items"][0]["done"], true);
        assert_eq!(v["progress"], json!({ "label": "Done", "done": 1, "total": 1 }));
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
