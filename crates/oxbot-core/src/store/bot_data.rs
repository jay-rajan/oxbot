//! Bots' data as rows (migration 36), not one page file a model rewrites
//! whole: four types every bot shares, each row tagged with its bot.
//!
//! - **Documents**: long text to read (a story's episodes, a brief).
//! - **Lists**: things to keep or tick off (a watch list, claims).
//! - **Logs**: dated records, often with a number (meals and kcal).
//! - **Plans**: what happens which day, in order (a trip's days).
//!
//! A bot's [`BotPage`] says which type its page holds and how it shows
//! (its layout); the page the app draws is built from the rows
//! (`crate::bot_pages`). A type a bot needs and these don't fit becomes a
//! new table beside them; `extra` (JSON) holds what a type has no column
//! for yet.

use rusqlite::{OptionalExtension as _, Row, params};
use serde_json::Value;

use super::{Store, StoreError, now_ms};

/// The data types a page can hold.
pub const KINDS: &[&str] = &["documents", "list", "log", "plan"];

/// How a bot's page shows its data.
#[derive(Debug, Clone, PartialEq)]
pub struct BotPage {
    /// Which type: `documents`, `list`, `log` or `plan`.
    pub kind: String,
    /// How it shows: `reader`, `calendar`, `plan`, `trail`, `checklist`,
    /// `cards` (and later more).
    pub layout: String,
    /// Its heading.
    pub title: String,
    /// The line under it.
    pub subtitle: String,
    /// A day's goal (a calendar's 1,900 kcal).
    pub target: Option<f64>,
    /// What the numbers count (kcal).
    pub unit: String,
    /// Anything else the layout shows (a badge, a note): JSON.
    pub extra: Value,
}

/// One document: a story episode, a brief, a report.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Document {
    /// Its id, the bot's own (`ep-5`).
    pub id: String,
    /// The series it belongs to (empty: none).
    pub collection: String,
    /// Its number in the series.
    pub number: Option<i64>,
    /// Its title.
    pub title: String,
    /// A line about it (new words, a question for the end).
    pub note: String,
    /// Its pages, in order.
    pub pages: Vec<String>,
    /// Its day (`YYYY-MM-DD`).
    pub day: Option<String>,
    /// When it was first kept.
    pub created_ms: i64,
}

/// One thing on a list: a film to watch, a claim, a chore.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ListItem {
    /// Its id, the bot's own (or made when added).
    pub id: String,
    /// The list it's on (a tab or section: `Watch list`).
    pub list: String,
    /// Its title.
    pub title: String,
    /// A line or two more.
    pub details: String,
    /// `""` (no tick box), `todo`, `done`, or another word (`waiting`).
    pub status: String,
    /// When it's due (`YYYY-MM-DD`).
    pub due: Option<String>,
    /// A link to open.
    pub link: String,
    /// Comma-separated tags.
    pub tags: String,
    /// Its place in its list.
    pub position: i64,
    /// Anything else (a group inside the list, a value, a tone): JSON.
    pub extra: Value,
}

fn item_from(row: &Row<'_>) -> rusqlite::Result<ListItem> {
    let extra: String = row.get(9)?;
    Ok(ListItem {
        id: row.get(0)?,
        list: row.get(1)?,
        title: row.get(2)?,
        details: row.get(3)?,
        status: row.get(4)?,
        due: row.get(5)?,
        link: row.get(6)?,
        tags: row.get(7)?,
        position: row.get(8)?,
        extra: serde_json::from_str(&extra).unwrap_or(Value::Null),
    })
}

const ITEM_COLUMNS: &str = "id, list, title, details, status, due, link, tags, position, extra";

/// Between pages in a document's text.
const PAGE_BREAK: &str = "\n\n---\n\n";

fn is_kind(kind: &str) -> bool {
    KINDS.contains(&kind)
}

fn doc_from(row: &Row<'_>) -> rusqlite::Result<Document> {
    let body: String = row.get(5)?;
    Ok(Document {
        id: row.get(0)?,
        collection: row.get(1)?,
        number: row.get(2)?,
        title: row.get(3)?,
        note: row.get(4)?,
        pages: body
            .split(PAGE_BREAK)
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .map(str::to_owned)
            .collect(),
        day: row.get(6)?,
        created_ms: row.get(7)?,
    })
}

const DOC_COLUMNS: &str = "id, collection, number, title, note, body, day, created_ms";

impl Store {
    /// How `bot`'s page shows its data (`None`: it keeps none as rows).
    ///
    /// # Errors
    /// SQLite fails.
    pub fn bot_page(&self, bot: &str) -> Result<Option<BotPage>, StoreError> {
        Ok(self
            .conn()
            .query_row(
                "SELECT kind, layout, title, subtitle, target, unit, extra FROM bot_pages WHERE bot = ?1",
                [bot],
                |r| {
                    let extra: String = r.get(6)?;
                    Ok(BotPage {
                        kind: r.get(0)?,
                        layout: r.get(1)?,
                        title: r.get(2)?,
                        subtitle: r.get(3)?,
                        target: r.get(4)?,
                        unit: r.get(5)?,
                        extra: serde_json::from_str(&extra).unwrap_or(Value::Null),
                    })
                },
            )
            .optional()?)
    }

    /// Sets how `bot`'s page shows its data.
    ///
    /// # Errors
    /// A type that isn't one of [`KINDS`], or SQLite fails.
    pub fn set_bot_page(&self, bot: &str, page: &BotPage) -> Result<(), StoreError> {
        if !is_kind(&page.kind) {
            return Err(StoreError::Invalid(format!("A page holds one of: {}.", KINDS.join(", "))));
        }
        self.conn().execute(
            "INSERT INTO bot_pages (bot, kind, layout, title, subtitle, target, unit, extra, updated_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT (bot) DO UPDATE SET kind = ?2, layout = ?3, title = ?4, subtitle = ?5,
               target = ?6, unit = ?7, extra = ?8, updated_ms = ?9",
            params![
                bot,
                page.kind,
                page.layout,
                page.title,
                page.subtitle,
                page.target,
                page.unit,
                if page.extra.is_null() { "{}".to_owned() } else { page.extra.to_string() },
                now_ms()
            ],
        )?;
        Ok(())
    }

    /// Keeps `doc` for `bot`: a new one, or the one with its id changed
    /// (when it was first kept stays).
    ///
    /// # Errors
    /// No id or title, or SQLite fails.
    pub fn put_document(&self, bot: &str, doc: &Document) -> Result<(), StoreError> {
        if doc.id.trim().is_empty() || doc.title.trim().is_empty() {
            return Err(StoreError::Invalid("A document needs an id and a title.".to_owned()));
        }
        let now = now_ms();
        let created = if doc.created_ms > 0 { doc.created_ms } else { now };
        self.conn().execute(
            "INSERT INTO documents (bot, id, collection, number, title, note, body, day, created_ms, updated_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT (bot, id) DO UPDATE SET collection = ?3, number = ?4, title = ?5, note = ?6,
               body = ?7, day = ?8, updated_ms = ?10",
            params![
                bot,
                doc.id.trim(),
                doc.collection.trim(),
                doc.number,
                doc.title.trim(),
                doc.note.trim(),
                doc.pages.iter().map(|p| p.trim()).collect::<Vec<_>>().join(PAGE_BREAK),
                doc.day,
                created,
                now
            ],
        )?;
        Ok(())
    }

    /// `bot`'s document `id`.
    ///
    /// # Errors
    /// SQLite fails.
    pub fn document(&self, bot: &str, id: &str) -> Result<Option<Document>, StoreError> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {DOC_COLUMNS} FROM documents WHERE bot = ?1 AND id = ?2"),
                params![bot, id],
                doc_from,
            )
            .optional()?)
    }

    /// `bot`'s documents, newest first (in `collection` if given), at most
    /// `limit`.
    ///
    /// # Errors
    /// SQLite fails.
    pub fn documents(&self, bot: &str, collection: Option<&str>, limit: u32) -> Result<Vec<Document>, StoreError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {DOC_COLUMNS} FROM documents WHERE bot = ?1 AND (?2 IS NULL OR collection = ?2)
             ORDER BY created_ms DESC, number DESC LIMIT ?3"
        ))?;
        let rows = stmt.query_map(params![bot, collection, limit], doc_from)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Takes `bot`'s document `id` away; whether it was there.
    ///
    /// # Errors
    /// SQLite fails.
    pub fn remove_document(&self, bot: &str, id: &str) -> Result<bool, StoreError> {
        Ok(self.conn().execute("DELETE FROM documents WHERE bot = ?1 AND id = ?2", params![bot, id])? > 0)
    }

    /// Keeps `item` for `bot`: a new one (an id is made when it has none,
    /// and it goes last in its list), or the one with its id changed.
    /// Returns its id.
    ///
    /// # Errors
    /// No title, or SQLite fails.
    pub fn put_list_item(&self, bot: &str, item: &ListItem) -> Result<String, StoreError> {
        if item.title.trim().is_empty() {
            return Err(StoreError::Invalid("A list item needs a title.".to_owned()));
        }
        let conn = self.conn();
        let id = if item.id.trim().is_empty() {
            // Unique even when several are added in the same millisecond.
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            format!("i{}-{n}", now_ms())
        } else {
            item.id.trim().to_owned()
        };
        let position = if item.position > 0 {
            item.position
        } else {
            conn.query_row(
                "SELECT COALESCE(MAX(position), 0) + 1 FROM list_items WHERE bot = ?1 AND list = ?2",
                params![bot, item.list.trim()],
                |r| r.get(0),
            )?
        };
        let now = now_ms();
        conn.execute(
            "INSERT INTO list_items (bot, id, list, title, details, status, due, link, tags, position, extra, created_ms, updated_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?12)
             ON CONFLICT (bot, id) DO UPDATE SET list = ?3, title = ?4, details = ?5, status = ?6, due = ?7,
               link = ?8, tags = ?9, extra = ?11, updated_ms = ?12",
            params![
                bot,
                id,
                item.list.trim(),
                item.title.trim(),
                item.details.trim(),
                item.status.trim(),
                item.due,
                item.link.trim(),
                item.tags.trim(),
                position,
                if item.extra.is_null() { "{}".to_owned() } else { item.extra.to_string() },
                now
            ],
        )?;
        Ok(id)
    }

    /// `bot`'s list item `id`.
    ///
    /// # Errors
    /// SQLite fails.
    pub fn list_item(&self, bot: &str, id: &str) -> Result<Option<ListItem>, StoreError> {
        Ok(self
            .conn()
            .query_row(
                &format!("SELECT {ITEM_COLUMNS} FROM list_items WHERE bot = ?1 AND id = ?2"),
                params![bot, id],
                item_from,
            )
            .optional()?)
    }

    /// `bot`'s list items (on `list` if given), lists in the order they
    /// began, items in their places.
    ///
    /// # Errors
    /// SQLite fails.
    pub fn list_items(&self, bot: &str, list: Option<&str>) -> Result<Vec<ListItem>, StoreError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(&format!(
            "SELECT {ITEM_COLUMNS} FROM list_items i WHERE bot = ?1 AND (?2 IS NULL OR list = ?2)
             ORDER BY (SELECT MIN(created_ms) FROM list_items f WHERE f.bot = i.bot AND f.list = i.list), position, created_ms"
        ))?;
        let rows = stmt.query_map(params![bot, list], item_from)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Takes `bot`'s list items `ids` away; how many there were.
    ///
    /// # Errors
    /// SQLite fails.
    pub fn remove_list_items(&self, bot: &str, ids: &[String]) -> Result<usize, StoreError> {
        let conn = self.conn();
        let mut n = 0;
        for id in ids {
            n += conn.execute("DELETE FROM list_items WHERE bot = ?1 AND id = ?2", params![bot, id])?;
        }
        Ok(n)
    }

    /// Everything `bot` keeps as rows goes (the bot was deleted).
    ///
    /// # Errors
    /// SQLite fails.
    pub fn forget_bot_data(&self, bot: &str) -> Result<(), StoreError> {
        let conn = self.conn();
        for table in ["bot_pages", "documents", "list_items", "log_entries", "plan_steps"] {
            conn.execute(&format!("DELETE FROM {table} WHERE bot = ?1"), [bot])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bots_documents_are_kept_newest_first_and_only_its_own() {
        let store = Store::open_in_memory().unwrap();
        let ep = |n: i64| Document {
            id: format!("ep-{n}"),
            collection: "Pip and the Lantern Moon".into(),
            number: Some(n),
            title: format!("Episode {n}"),
            pages: vec!["Once, \"Pip\" said.".into(), "The end.".into()],
            created_ms: n * 1000,
            ..Document::default()
        };
        for n in 1..=3 {
            store.put_document("stories", &ep(n)).unwrap();
        }
        store.put_document("other", &ep(9)).unwrap();
        let docs = store.documents("stories", None, 10).unwrap();
        assert_eq!(docs.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(), ["ep-3", "ep-2", "ep-1"]);
        assert_eq!(docs[0].pages, ["Once, \"Pip\" said.", "The end."], "quotes kept as written");
        // Changed: same row, same first-kept time.
        let mut two = ep(2);
        two.title = "Episode 2 — The Homesick Lantern".into();
        two.created_ms = 0;
        store.put_document("stories", &two).unwrap();
        let again = store.document("stories", "ep-2").unwrap().unwrap();
        assert_eq!((again.title.as_str(), again.created_ms), ("Episode 2 — The Homesick Lantern", 2000));
        assert!(store.remove_document("stories", "ep-1").unwrap());
        assert_eq!(store.documents("stories", None, 1).unwrap().len(), 1, "a limit");
        store.forget_bot_data("stories").unwrap();
        assert_eq!(store.documents("stories", None, 10).unwrap().len(), 0);
        assert_eq!(store.documents("other", None, 10).unwrap().len(), 1);
    }

    #[test]
    fn list_items_keep_their_lists_order_and_status() {
        let store = Store::open_in_memory().unwrap();
        let add = |list: &str, title: &str| {
            store
                .put_list_item("films", &ListItem { list: list.into(), title: title.into(), status: "todo".into(), ..ListItem::default() })
                .unwrap()
        };
        let a = add("Watch list", "Paddington");
        std::thread::sleep(std::time::Duration::from_millis(2));
        add("Watched", "Up");
        let c = add("Watch list", "Wall-E");
        let items = store.list_items("films", None).unwrap();
        let titles: Vec<&str> = items.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, ["Paddington", "Wall-E", "Up"], "lists in the order they began");
        let mut done = store.list_item("films", &a).unwrap().unwrap();
        done.status = "done".into();
        store.put_list_item("films", &done).unwrap();
        assert_eq!(store.list_item("films", &a).unwrap().unwrap().status, "done");
        assert_eq!(store.list_items("films", Some("Watched")).unwrap().len(), 1);
        assert_eq!(store.remove_list_items("films", &[c]).unwrap(), 1);
        assert!(store.put_list_item("films", &ListItem::default()).is_err(), "no title");
    }

    #[test]
    fn a_page_holds_one_of_the_types() {
        let store = Store::open_in_memory().unwrap();
        let page = BotPage {
            kind: "documents".into(),
            layout: "reader".into(),
            title: "Bedtime Stories".into(),
            subtitle: String::new(),
            target: None,
            unit: String::new(),
            extra: Value::Null,
        };
        store.set_bot_page("stories", &page).unwrap();
        assert_eq!(store.bot_page("stories").unwrap().unwrap().layout, "reader");
        assert!(store.set_bot_page("x", &BotPage { kind: "pictures".into(), ..page }).is_err());
    }
}
