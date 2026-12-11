//! Switching how a bot's page shows (its layout), and with it, when the
//! new layout shows another type, moving its rows into that type so
//! nothing is lost: plan steps, documents and log entries become list
//! items and back. Every move goes through list items, which hold any
//! field the other types have (in `extra` when there's no column), so a
//! plan made a checklist and back keeps its days, times and ticks.

use rusqlite::{Connection, OptionalExtension as _, params};
use serde_json::{Map, Value, json};

use super::{
    DOC_COLUMNS, Document, ENTRY_COLUMNS, ITEM_COLUMNS, ListItem, LogEntry, PAGE_BREAK, PlanStep, STEP_COLUMNS,
    doc_from, entry_from, is_at, item_from, new_id, step_from,
};
use crate::store::{Store, StoreError, is_day, now_ms};

/// Every layout a page kept as rows can show as.
pub const LAYOUTS: &[&str] = &["checklist", "cards", "plan", "trail", "reader", "calendar"];

/// The type of rows `layout` shows: checklist and cards a list, plan and
/// trail a plan, reader documents, calendar a log.
#[must_use]
pub fn kind_of_layout(layout: &str) -> Option<&'static str> {
    Some(match layout {
        "checklist" | "cards" => "list",
        "plan" | "trail" => "plan",
        "reader" => "documents",
        "calendar" => "log",
        _ => return None,
    })
}

/// What a page's layout was and is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Restyled {
    /// Its layout before.
    pub from: String,
    /// Its type before (`plan`).
    pub from_kind: String,
    /// Its type now (`list`).
    pub kind: String,
    /// How many rows moved to the new type.
    pub moved: usize,
}

/// Where a list item made from another type keeps that type's own fields.
const STEP_KEYS: &[&str] = &["plan", "day", "time", "place", "travel"];
const DOC_KEYS: &[&str] = &["pages", "number", "created_ms"];
const ENTRY_KEYS: &[&str] = &["amount", "unit", "source"];

fn object(v: &Value) -> Map<String, Value> {
    v.as_object().cloned().unwrap_or_default()
}

fn text(m: &Map<String, Value>, key: &str) -> Option<String> {
    m.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned)
}

/// `HH:MM`.
fn is_time(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() == 5 && b[2] == b':' && b[..2].iter().chain(&b[3..]).all(u8::is_ascii_digit)
}

/// A step's tick as a list item's status: on a checklist, one with no
/// tick box gets one (a checklist is for ticking).
fn status_of(done: Option<bool>, checklist: bool) -> String {
    match done {
        Some(true) => "done".into(),
        Some(false) => "todo".into(),
        None if checklist => "todo".into(),
        None => String::new(),
    }
}

/// An item's status as a tick (`None`: no tick box).
fn done_of(status: &str) -> Option<bool> {
    match status {
        "done" => Some(true),
        "todo" => Some(false),
        _ => None,
    }
}

fn step_to_item(s: PlanStep, checklist: bool) -> ListItem {
    let mut extra = object(&s.extra);
    let dated = is_day(&s.day);
    let tag = extra.remove("tag").and_then(|t| t.as_str().map(str::to_owned)).unwrap_or_default();
    for (key, v) in [("plan", &s.plan), ("time", &s.time), ("place", &s.place), ("travel", &s.travel)] {
        if !v.is_empty() {
            extra.insert(key.into(), json!(v));
        }
    }
    if !dated {
        extra.insert("day".into(), json!(s.day));
    }
    let due = dated.then(|| if is_time(&s.time) { format!("{}T{}", s.day, s.time) } else { s.day.clone() });
    // A dated plan is one list (its plan's); labelled days ("Day 1 ·
    // Tokyo") each a list of their own.
    let list = if dated { s.plan.clone() } else { s.day.clone() };
    let details = match (s.place.is_empty(), s.details.is_empty()) {
        (false, false) => format!("{} · {}", s.place, s.details),
        (false, true) => s.place.clone(),
        _ => s.details.clone(),
    };
    if !s.place.is_empty() {
        extra.insert("details".into(), json!(s.details));
    }
    ListItem {
        id: s.id,
        list,
        title: s.title,
        details,
        status: status_of(s.done, checklist),
        due,
        link: s.link,
        tags: tag,
        position: 0,
        extra: Value::Object(extra),
    }
}

fn item_to_step(i: ListItem) -> PlanStep {
    let mut extra = object(&i.extra);
    let take = |m: &mut Map<String, Value>, k: &str| {
        let v = text(m, k);
        m.remove(k);
        v
    };
    let kept_plan = take(&mut extra, "plan");
    let kept_day = take(&mut extra, "day");
    let kept_time = take(&mut extra, "time");
    let place = take(&mut extra, "place").unwrap_or_default();
    let travel = take(&mut extra, "travel").unwrap_or_default();
    // The step's own details, when the item's line had its place in front.
    let kept_details = extra.remove("details").and_then(|d| d.as_str().map(str::to_owned));
    for key in DOC_KEYS.iter().chain(ENTRY_KEYS) {
        extra.remove(*key);
    }
    let due_day = i.due.as_deref().and_then(|d| d.get(..10)).filter(|d| is_day(d)).map(str::to_owned);
    let due_time = i.due.as_deref().and_then(|d| d.get(11..16)).filter(|t| is_time(t)).map(str::to_owned);
    let (plan, day) = match (kept_day, due_day) {
        (Some(day), _) => (kept_plan.unwrap_or_default(), day),
        (None, Some(day)) => (kept_plan.unwrap_or_else(|| i.list.clone()), day),
        (None, None) => (kept_plan.unwrap_or_default(), if i.list.trim().is_empty() { "To do".to_owned() } else { i.list.clone() }),
    };
    if !matches!(i.status.as_str(), "" | "todo" | "done") {
        extra.insert("tag".into(), json!(i.status));
    } else if let Some(tag) = i.tags.split(',').map(str::trim).find(|t| !t.is_empty()) {
        extra.insert("tag".into(), json!(tag));
    }
    PlanStep {
        id: i.id,
        plan,
        day,
        time: due_time.or(kept_time).unwrap_or_default(),
        title: i.title,
        place,
        details: kept_details.unwrap_or(i.details),
        link: i.link,
        travel,
        done: done_of(&i.status),
        position: 0,
        extra: Value::Object(extra),
    }
}

fn doc_to_item(d: Document, checklist: bool) -> ListItem {
    let mut extra = Map::new();
    extra.insert("pages".into(), json!(d.pages));
    if let Some(n) = d.number {
        extra.insert("number".into(), json!(n));
    }
    extra.insert("created_ms".into(), json!(d.created_ms));
    ListItem {
        id: d.id,
        list: d.collection,
        title: d.title,
        details: d.note,
        status: status_of(None, checklist),
        due: d.day,
        extra: Value::Object(extra),
        ..ListItem::default()
    }
}

fn item_to_doc(i: ListItem, created_ms: i64) -> Document {
    let extra = object(&i.extra);
    let pages: Vec<String> = extra
        .get("pages")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
        .filter(|p: &Vec<String>| !p.is_empty())
        .unwrap_or_else(|| vec![if i.details.is_empty() { i.title.clone() } else { i.details.clone() }]);
    let kept_pages = extra.get("pages").is_some();
    Document {
        id: i.id,
        collection: i.list,
        number: extra.get("number").and_then(Value::as_i64),
        title: i.title,
        // The item's line is its note, unless it became the text.
        note: if kept_pages { i.details } else { String::new() },
        pages,
        day: i.due.as_deref().and_then(|d| d.get(..10)).filter(|d| is_day(d)).map(str::to_owned),
        created_ms: extra.get("created_ms").and_then(Value::as_i64).filter(|c| *c > 0).unwrap_or(created_ms),
    }
}

fn entry_to_item(e: LogEntry, checklist: bool) -> ListItem {
    let mut extra = object(&e.extra);
    if let Some(a) = e.amount {
        extra.insert("amount".into(), json!(a));
        // Shown on the item.
        extra.insert("value".into(), json!(if e.unit.is_empty() { format!("{a}") } else { format!("{a} {}", e.unit) }));
    }
    if !e.unit.is_empty() {
        extra.insert("unit".into(), json!(e.unit));
    }
    if !e.source.is_empty() {
        extra.insert("source".into(), json!(e.source));
    }
    ListItem {
        id: e.id,
        list: String::new(),
        title: e.title,
        details: e.details,
        status: status_of(None, checklist),
        due: Some(e.at),
        link: e.link,
        tags: e.source,
        position: 0,
        extra: Value::Object(extra),
    }
}

fn item_to_entry(i: ListItem) -> Option<LogEntry> {
    let at = i.due.as_deref().map(str::trim).filter(|d| is_at(d))?.to_owned();
    let mut extra = object(&i.extra);
    // Its number: kept from a log, or an item's own value; the value
    // shown on the item goes.
    let amount = extra.remove("amount").and_then(|a| a.as_f64()).or_else(|| extra.get("value").and_then(Value::as_f64));
    if amount.is_some() {
        extra.remove("value");
    }
    let unit = text(&extra, "unit").unwrap_or_default();
    let source = text(&extra, "source").unwrap_or_else(|| i.tags.split(',').map(str::trim).find(|t| !t.is_empty()).unwrap_or_default().to_owned());
    for key in ENTRY_KEYS.iter().chain(STEP_KEYS).chain(DOC_KEYS) {
        extra.remove(*key);
    }
    Some(LogEntry { id: i.id, at, title: i.title, amount, unit, details: i.details, link: i.link, source, extra: Value::Object(extra) })
}

fn rows<T>(conn: &Connection, sql: &str, bot: &str, from: fn(&rusqlite::Row<'_>) -> rusqlite::Result<T>) -> Result<Vec<T>, StoreError> {
    let mut stmt = conn.prepare(sql)?;
    let out = stmt.query_map([bot], from)?.collect::<Result<_, _>>()?;
    Ok(out)
}

fn json_text(v: &Value) -> String {
    if v.is_null() { "{}".to_owned() } else { v.to_string() }
}

/// The next place under `key` (a list, a plan's day): after what's
/// there (`first`), then one after another.
fn next_place(places: &mut Vec<(String, i64)>, key: String, first: impl FnOnce() -> rusqlite::Result<i64>) -> Result<i64, StoreError> {
    if let Some((_, n)) = places.iter_mut().find(|(k, _)| *k == key) {
        *n += 1;
        return Ok(*n);
    }
    let start = first()?;
    places.push((key, start));
    Ok(start)
}

/// An id free in `table` for `bot`: the row's own, or a new one.
fn free_id(conn: &Connection, table: &str, bot: &str, id: &str, prefix: &str) -> Result<String, StoreError> {
    let taken = id.trim().is_empty()
        || conn
            .query_row(&format!("SELECT 1 FROM {table} WHERE bot = ?1 AND id = ?2"), params![bot, id], |_| Ok(()))
            .optional()?
            .is_some();
    Ok(if taken { new_id(prefix) } else { id.trim().to_owned() })
}

impl Store {
    /// Shows `bot`'s page as `layout`. A layout of the same type only
    /// changes how it shows; another type's moves every row into it, in
    /// one transaction (a plan's steps become list items, in order, with
    /// their ticks, days and notes). A list becomes a calendar only when
    /// every item has a date.
    ///
    /// # Errors
    /// No page kept as rows, a layout that isn't one, items without dates
    /// for a calendar (said plainly), or SQLite fails.
    #[allow(clippy::too_many_lines, reason = "read, move, write and mark, in one transaction")]
    pub fn restyle_page(&self, bot: &str, layout: &str) -> Result<Restyled, StoreError> {
        let Some(kind) = kind_of_layout(layout) else {
            return Err(StoreError::Invalid(format!("A page shows as one of: {}.", LAYOUTS.join(", "))));
        };
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let (from_kind, from): (String, String) = tx
            .query_row("SELECT kind, layout FROM bot_pages WHERE bot = ?1", [bot], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .ok_or_else(|| StoreError::Invalid("This bot's page isn't kept as rows, so its style can't change.".to_owned()))?;
        let mut moved = 0;
        if from_kind != kind {
            let checklist = layout == "checklist";
            // Everything the page showed, as list items.
            let items: Vec<ListItem> = match from_kind.as_str() {
                "plan" => rows(&tx, &format!(
                    "SELECT {STEP_COLUMNS} FROM plan_steps s WHERE bot = ?1
                     ORDER BY plan, (SELECT MIN(created_ms) FROM plan_steps f WHERE f.bot = s.bot AND f.plan = s.plan AND f.day = s.day),
                       day, position, time"
                ), bot, step_from)?
                .into_iter()
                .map(|s| step_to_item(s, checklist))
                .collect(),
                "documents" => rows(&tx, &format!("SELECT {DOC_COLUMNS} FROM documents WHERE bot = ?1 ORDER BY created_ms, number"), bot, doc_from)?
                    .into_iter()
                    .map(|d| doc_to_item(d, checklist))
                    .collect(),
                "log" => rows(&tx, &format!("SELECT {ENTRY_COLUMNS} FROM log_entries WHERE bot = ?1 ORDER BY at, created_ms"), bot, entry_from)?
                    .into_iter()
                    .map(|e| entry_to_item(e, checklist))
                    .collect(),
                _ => rows(&tx, &format!(
                    "SELECT {ITEM_COLUMNS} FROM list_items i WHERE bot = ?1
                     ORDER BY (SELECT MIN(created_ms) FROM list_items f WHERE f.bot = i.bot AND f.list = i.list), position, created_ms"
                ), bot, item_from)?,
            };
            if kind == "log" {
                let undated = items.iter().filter(|i| i.due.as_deref().is_none_or(|d| !is_at(d.trim()))).count();
                if undated > 0 {
                    let what = if undated == 1 { "1 thing on it has".to_owned() } else { format!("{undated} things on it have") };
                    return Err(StoreError::Invalid(format!(
                        "The page can't be a calendar: {what} no date, and a calendar shows things by day. Give them dates first, or pick another style."
                    )));
                }
            }
            // Out of the old type: its ids are free again.
            let table = match from_kind.as_str() {
                "plan" => "plan_steps",
                "documents" => "documents",
                "log" => "log_entries",
                _ => "list_items",
            };
            tx.execute(&format!("DELETE FROM {table} WHERE bot = ?1"), [bot])?;
            let now = now_ms();
            moved = items.len();
            // Each list's (or day's) next place, after what's there.
            let mut places: Vec<(String, i64)> = Vec::new();
            for (n, item) in items.into_iter().enumerate() {
                let created = now + i64::try_from(n).unwrap_or(0);
                match kind {
                    "list" => {
                        let mut item = item;
                        let id = free_id(&tx, "list_items", bot, &item.id, "i")?;
                        let position = next_place(&mut places, item.list.clone(), || {
                            tx.query_row(
                                "SELECT COALESCE(MAX(position), 0) + 1 FROM list_items WHERE bot = ?1 AND list = ?2",
                                params![bot, item.list],
                                |r| r.get(0),
                            )
                        })?;
                        item.title = item.title.trim().to_owned();
                        tx.execute(
                            "INSERT INTO list_items (bot, id, list, title, details, status, due, link, tags, position, extra, created_ms, updated_ms)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12)",
                            params![bot, id, item.list, item.title, item.details, item.status, item.due, item.link, item.tags, position, json_text(&item.extra), created],
                        )?;
                    }
                    "plan" => {
                        let step = item_to_step(item);
                        let id = free_id(&tx, "plan_steps", bot, &step.id, "s")?;
                        let position = next_place(&mut places, format!("{}\n{}", step.plan, step.day), || {
                            tx.query_row(
                                "SELECT COALESCE(MAX(position), 0) + 1 FROM plan_steps WHERE bot = ?1 AND plan = ?2 AND day = ?3",
                                params![bot, step.plan, step.day],
                                |r| r.get(0),
                            )
                        })?;
                        tx.execute(
                            "INSERT INTO plan_steps (bot, id, plan, day, time, title, place, details, link, travel, done, position, extra, created_ms, updated_ms)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?14)",
                            params![
                                bot, id, step.plan, step.day, step.time, step.title, step.place, step.details, step.link, step.travel,
                                step.done.map(i64::from), position, json_text(&step.extra), created
                            ],
                        )?;
                    }
                    "documents" => {
                        let doc = item_to_doc(item, created);
                        let id = free_id(&tx, "documents", bot, &doc.id, "d")?;
                        tx.execute(
                            "INSERT INTO documents (bot, id, collection, number, title, note, body, day, created_ms, updated_ms)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
                            params![bot, id, doc.collection, doc.number, doc.title, doc.note, doc.pages.join(PAGE_BREAK), doc.day, doc.created_ms, now],
                        )?;
                    }
                    _ => {
                        let Some(entry) = item_to_entry(item) else { continue };
                        let id = free_id(&tx, "log_entries", bot, &entry.id, "e")?;
                        tx.execute(
                            "INSERT INTO log_entries (bot, id, at, title, amount, unit, details, link, source, extra, created_ms, updated_ms)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?11)",
                            params![bot, id, entry.at, entry.title, entry.amount, entry.unit, entry.details, entry.link, entry.source, json_text(&entry.extra), created],
                        )?;
                    }
                }
            }
        }
        tx.execute(
            "UPDATE bot_pages SET kind = ?2, layout = ?3, updated_ms = ?4 WHERE bot = ?1",
            params![bot, kind, layout, now_ms()],
        )?;
        tx.commit()?;
        Ok(Restyled { from, from_kind, kind: kind.to_owned(), moved })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::BotPage;

    fn page(store: &Store, kind: &str, layout: &str) {
        let page = BotPage {
            kind: kind.into(),
            layout: layout.into(),
            title: "Math Study Planner".into(),
            subtitle: String::new(),
            target: None,
            unit: String::new(),
            extra: Value::Null,
        };
        store.set_bot_page("study", &page).unwrap();
    }

    fn step(id: &str, day: &str, time: &str, title: &str, done: Option<bool>) -> PlanStep {
        PlanStep { id: id.into(), day: day.into(), time: time.into(), title: title.into(), details: format!("Notes on {title}"), done, ..PlanStep::default() }
    }

    #[test]
    fn a_plan_made_a_checklist_and_back_keeps_its_steps() {
        let store = Store::open_in_memory().unwrap();
        page(&store, "plan", "plan");
        let steps = [
            step("s1", "2026-12-14", "16:00", "Fractions review", Some(true)),
            step("s2", "2026-12-14", "", "Times tables", Some(false)),
            step("s3", "2026-12-15", "", "Word problems", None),
            step("s4", "2026-12-16", "09:30", "Practice test", Some(false)),
        ];
        for s in &steps {
            store.put_plan_step("study", s).unwrap();
        }
        let before = store.plan_steps("study").unwrap();

        let r = store.restyle_page("study", "checklist").unwrap();
        assert_eq!((r.from.as_str(), r.from_kind.as_str(), r.kind.as_str(), r.moved), ("plan", "plan", "list", 4));
        assert!(store.plan_steps("study").unwrap().is_empty(), "the steps moved, not copied");
        let items = store.list_items("study", None).unwrap();
        let seen: Vec<(&str, &str, Option<&str>)> = items.iter().map(|i| (i.title.as_str(), i.status.as_str(), i.due.as_deref())).collect();
        assert_eq!(
            seen,
            [
                ("Fractions review", "done", Some("2026-12-14T16:00")),
                ("Times tables", "todo", Some("2026-12-14")),
                ("Word problems", "todo", Some("2026-12-15")),
                ("Practice test", "todo", Some("2026-12-16T09:30")),
            ],
            "in order, ticked, dated; a checklist ticks every step"
        );
        assert_eq!(items[0].details, "Notes on Fractions review");
        assert_eq!(store.bot_page("study").unwrap().unwrap().kind, "list");
        assert_eq!(store.bot_page("study").unwrap().unwrap().title, "Math Study Planner", "the heading stays");

        store.restyle_page("study", "plan").unwrap();
        assert_eq!(store.list_items("study", None).unwrap().len(), 0, "the items moved back");
        let after = store.plan_steps("study").unwrap();
        let key = |s: &PlanStep| (s.id.clone(), s.title.clone(), s.day.clone(), s.time.clone(), s.details.clone(), s.done.unwrap_or(false));
        assert_eq!(after.iter().map(key).collect::<Vec<_>>(), before.iter().map(key).collect::<Vec<_>>());
        assert_eq!(after[1].done, Some(false));
    }

    #[test]
    fn a_trail_made_cards_keeps_its_days_as_lists() {
        let store = Store::open_in_memory().unwrap();
        page(&store, "plan", "trail");
        let mut a = step("a", "Day 1 · Tokyo", "09:00", "Senso-ji", None);
        a.place = "Asakusa".into();
        store.put_plan_step("study", &a).unwrap();
        store.put_plan_step("study", &step("b", "Day 2 · Kyoto", "", "Fushimi Inari", None)).unwrap();
        store.restyle_page("study", "cards").unwrap();
        let items = store.list_items("study", None).unwrap();
        assert_eq!(items[0].list, "Day 1 · Tokyo");
        assert_eq!((items[0].status.as_str(), items[0].details.as_str()), ("", "Asakusa · Notes on Senso-ji"), "cards: no tick box");
        store.restyle_page("study", "trail").unwrap();
        let back = store.plan_steps("study").unwrap();
        assert_eq!(
            back.iter().map(|s| (s.day.as_str(), s.time.as_str(), s.place.as_str(), s.details.as_str(), s.done)).collect::<Vec<_>>(),
            [("Day 1 · Tokyo", "09:00", "Asakusa", "Notes on Senso-ji", None), ("Day 2 · Kyoto", "", "", "Notes on Fushimi Inari", None)]
        );
    }

    #[test]
    fn documents_made_a_list_keep_their_text() {
        let store = Store::open_in_memory().unwrap();
        page(&store, "documents", "reader");
        for n in 1..=2 {
            store
                .put_document(
                    "study",
                    &Document {
                        id: format!("ep-{n}"),
                        collection: "Pip".into(),
                        number: Some(n),
                        title: format!("Episode {n}"),
                        note: "New words".into(),
                        pages: vec!["Once.".into(), "The end.".into()],
                        created_ms: n * 1000,
                        ..Document::default()
                    },
                )
                .unwrap();
        }
        store.restyle_page("study", "cards").unwrap();
        assert_eq!(store.documents("study", None, 10).unwrap().len(), 0, "the documents moved");
        let items = store.list_items("study", None).unwrap();
        assert_eq!(items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["Episode 1", "Episode 2"], "oldest first");
        assert_eq!((items[0].list.as_str(), items[0].details.as_str()), ("Pip", "New words"));
        assert_eq!(items[0].extra["pages"], json!(["Once.", "The end."]));
        store.restyle_page("study", "reader").unwrap();
        let docs = store.documents("study", None, 10).unwrap();
        assert_eq!(docs.len(), 2);
        assert_eq!((docs[0].id.as_str(), docs[0].number, docs[0].created_ms), ("ep-2", Some(2), 2000));
        assert_eq!(docs[0].pages, ["Once.", "The end."]);
        assert_eq!(docs[0].note, "New words");
    }

    #[test]
    fn a_list_becomes_a_calendar_only_with_dates() {
        let store = Store::open_in_memory().unwrap();
        page(&store, "list", "checklist");
        let id = store.put_list_item("study", &ListItem { title: "Quiz".into(), status: "todo".into(), due: Some("2026-12-14".into()), ..ListItem::default() }).unwrap();
        store.put_list_item("study", &ListItem { title: "Read ch. 3".into(), status: "todo".into(), ..ListItem::default() }).unwrap();
        let err = store.restyle_page("study", "calendar").unwrap_err().to_string();
        assert!(err.contains("1 thing on it has no date"), "{err}");
        assert_eq!(store.list_items("study", None).unwrap().len(), 2, "nothing moved");
        assert_eq!(store.bot_page("study").unwrap().unwrap().layout, "checklist");
        store.remove_list_items("study", &[store.list_items("study", None).unwrap()[1].id.clone()]).unwrap();
        store.restyle_page("study", "calendar").unwrap();
        let log = store.log_entries("study", "2026-12-01", "2026-12-31").unwrap();
        assert_eq!((log[0].id.as_str(), log[0].title.as_str(), log[0].at.as_str()), (id.as_str(), "Quiz", "2026-12-14"));
    }

    #[test]
    fn a_log_made_a_list_shows_its_numbers_and_goes_back() {
        let store = Store::open_in_memory().unwrap();
        page(&store, "log", "calendar");
        store
            .put_log_entry(
                "study",
                &LogEntry { at: "2026-12-02T13:57".into(), title: "Lunch".into(), amount: Some(470.0), unit: "kcal".into(), extra: json!({ "protein": 23 }), ..LogEntry::default() },
            )
            .unwrap();
        store.restyle_page("study", "cards").unwrap();
        let items = store.list_items("study", None).unwrap();
        assert_eq!((items[0].due.as_deref(), &items[0].extra["value"]), (Some("2026-12-02T13:57"), &json!("470 kcal")));
        store.restyle_page("study", "calendar").unwrap();
        let log = store.log_entries("study", "2026-12-02", "2026-12-02").unwrap();
        assert_eq!((log[0].amount, log[0].unit.as_str(), &log[0].extra), (Some(470.0), "kcal", &json!({ "protein": 23 })));
    }

    #[test]
    fn the_same_type_changes_only_the_layout_and_bad_ones_are_refused() {
        let store = Store::open_in_memory().unwrap();
        page(&store, "list", "checklist");
        store.put_list_item("study", &ListItem { title: "A".into(), ..ListItem::default() }).unwrap();
        let r = store.restyle_page("study", "cards").unwrap();
        assert_eq!((r.from_kind.as_str(), r.kind.as_str(), r.moved), ("list", "list", 0));
        assert_eq!(store.bot_page("study").unwrap().unwrap().layout, "cards");
        assert!(store.restyle_page("study", "poster").is_err());
        assert!(store.restyle_page("nobody", "cards").is_err(), "no page");
    }
}
