//! The phone's own copy of the chats it can see, so they can be read away
//! from home.
//!
//! It's filled from what the home computer sends over the link anyway: no extra
//! requests. Limits: the latest [`KEEP_MESSAGES`] messages per bot (with
//! the steps between them), nothing older than [`KEEP_DAYS`] days, only
//! bots this phone's person may open, and no file contents (events carry
//! only short summaries of what bots did). Research reports the person
//! opened are kept too (at most [`KEEP_REPORTS`], made in the last
//! [`KEEP_DAYS`] days, gone with their bot or when deleted on the home computer), so
//! they can be read away from home. Forgetting the home computer deletes it.

use std::path::{Path, PathBuf};

use oxbot_protocol::{BotEvent, BotInfo, EventKind, ServerMsg};
use rusqlite::{Connection, OptionalExtension as _, params};

/// Messages kept per bot.
pub const KEEP_MESSAGES: i64 = 300;
/// Days kept.
pub const KEEP_DAYS: i64 = 30;
/// Reports kept (the most recently opened).
pub const KEEP_REPORTS: i64 = 50;
/// How many new events between tidy-ups.
const TIDY_EVERY: u32 = 50;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS events (
    bot     TEXT NOT NULL,
    seq     INTEGER NOT NULL,
    ts_ms   INTEGER NOT NULL,
    message INTEGER NOT NULL,
    json    TEXT NOT NULL,
    PRIMARY KEY (bot, seq)
);
CREATE TABLE IF NOT EXISTS latest (
    kind TEXT PRIMARY KEY,
    json TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS reports (
    bot        TEXT    NOT NULL,
    id         TEXT    NOT NULL,
    created_ms INTEGER NOT NULL,
    opened_ms  INTEGER NOT NULL,
    json       TEXT    NOT NULL,
    PRIMARY KEY (bot, id)
);
";

/// What can go wrong with the copy (it's never worth losing the link over).
pub type CopyError = rusqlite::Error;

/// The phone's copy of its chats, in a small SQLite file.
#[derive(Debug)]
pub struct ChatCopy {
    conn: Connection,
    path: PathBuf,
    /// Who this phone is for: only their bots are kept.
    person: String,
    since_tidy: u32,
}

impl ChatCopy {
    /// Opens (or makes) the copy at `path` for `person`.
    ///
    /// # Errors
    /// The file can't be opened.
    pub fn open(path: &Path, person: &str) -> Result<Self, CopyError> {
        let conn = Connection::open(path)?;
        conn.execute_batch(SCHEMA)?;
        Ok(Self {
            conn,
            path: path.to_owned(),
            person: person.to_owned(),
            since_tidy: 0,
        })
    }

    /// Keeps what's worth keeping from one message from the home computer (JSON
    /// text): bot events, reports the person opened, and the latest hello,
    /// settings, people, sections and bot list. Anything else, or anything
    /// unreadable, is skipped.
    ///
    /// # Errors
    /// The file can't be written.
    pub fn record(&mut self, text: &str, now_ms: i64) -> Result<(), CopyError> {
        let Ok(msg) = serde_json::from_str::<ServerMsg>(text) else {
            return Ok(());
        };
        match msg {
            ServerMsg::Event(e) => self.keep_event(&e, text, now_ms)?,
            ServerMsg::History { bot, events, .. } => self.keep_page(&bot, &events, now_ms)?,
            ServerMsg::Bots { bots } => {
                self.keep_latest("bots", text)?;
                self.drop_hidden(&bots)?;
            }
            ServerMsg::Hello(_) => self.keep_latest("hello", text)?,
            ServerMsg::Settings(_) => self.keep_latest("settings", text)?,
            ServerMsg::People { .. } => self.keep_latest("people", text)?,
            // Only this phone's person's own sections ever reach it.
            ServerMsg::Sections { .. } => self.keep_latest("sections", text)?,
            // The Records list (only what this phone's person may see), to
            // show while the home computer sleeps.
            ServerMsg::HomeNotes { .. } => self.keep_latest("home_notes", text)?,
            // The Home's calendar, meal plan and grocery list as last
            // seen, so those screens open with them at once.
            ServerMsg::HomeEvents { .. } => self.keep_latest("home_events", text)?,
            ServerMsg::HomeMeals { .. } => self.keep_latest("home_meals", text)?,
            ServerMsg::Groceries { .. } => self.keep_latest("groceries", text)?,
            // Explore's ready-made bots, to look through while it sleeps.
            ServerMsg::ReadyBots { .. } => self.keep_latest("ready_bots", text)?,
            ServerMsg::Report(r) => self.keep_report(&r.bot, &r.id, r.created_ms, text, now_ms)?,
            // The home computer's list: a report deleted there goes here too.
            ServerMsg::Reports { bot, reports } => {
                let ids: Vec<&str> = reports.iter().map(|r| r.id.as_str()).collect();
                self.drop_reports_except(&bot, &ids)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Keeps one event; `json` is it as a [`ServerMsg::Event`].
    fn keep_event(&mut self, e: &BotEvent, json: &str, now_ms: i64) -> Result<(), CopyError> {
        insert_event(&self.conn, e, json)?;
        self.since_tidy += 1;
        if self.since_tidy >= TIDY_EVERY {
            self.tidy(now_ms)?;
        }
        Ok(())
    }

    /// Keeps a page of history as the events it holds (so the copy replays
    /// the same way however the chat arrived), in one write, then tidies:
    /// a page can hold hundreds. Events older than [`KEEP_DAYS`] days are
    /// skipped rather than written and deleted.
    ///
    /// A page that starts after what's kept, with a gap between (the phone
    /// was away for more than a page, and the home computer sent its latest
    /// instead), replaces the bot's copy: the copy is always one unbroken
    /// stretch of the chat, so the page can ask for what's after it.
    fn keep_page(&mut self, bot: &str, events: &[BotEvent], now_ms: i64) -> Result<(), CopyError> {
        let oldest = oldest_kept(now_ms);
        let tx = self.conn.transaction()?;
        if let Some(first) = events.first() {
            let newest: Option<i64> =
                tx.query_row("SELECT MAX(seq) FROM events WHERE bot = ?1", [bot], |r| {
                    r.get(0)
                })?;
            let first = i64::try_from(first.seq).unwrap_or(i64::MAX);
            if newest.is_some_and(|n| first > n + 1) {
                tx.execute("DELETE FROM events WHERE bot = ?1", [bot])?;
            }
        }
        for e in events.iter().filter(|e| e.ts_ms >= oldest) {
            if let Ok(json) = serde_json::to_string(&ServerMsg::Event(e.clone())) {
                insert_event(&tx, e, &json)?;
            }
        }
        tx.commit()?;
        self.tidy(now_ms)
    }

    /// Keeps a report the person opened; `json` is it as a
    /// [`ServerMsg::Report`]. Only the latest [`KEEP_REPORTS`] opened stay.
    fn keep_report(
        &self,
        bot: &str,
        id: &str,
        created_ms: i64,
        json: &str,
        now_ms: i64,
    ) -> Result<(), CopyError> {
        if created_ms < oldest_kept(now_ms) {
            return Ok(());
        }
        self.conn.execute(
            "INSERT OR REPLACE INTO reports (bot, id, created_ms, opened_ms, json)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![bot, id, created_ms, now_ms, json],
        )?;
        self.conn.execute(
            "DELETE FROM reports WHERE rowid NOT IN (
                SELECT rowid FROM reports ORDER BY opened_ms DESC, rowid DESC LIMIT ?1)",
            params![KEEP_REPORTS],
        )?;
        Ok(())
    }

    /// Forgets `bot`'s kept reports that aren't in `ids` (deleted on the
    /// home computer).
    fn drop_reports_except(&self, bot: &str, ids: &[&str]) -> Result<(), CopyError> {
        let mut stmt = self.conn.prepare("SELECT id FROM reports WHERE bot = ?1")?;
        let kept: Vec<String> = stmt
            .query_map([bot], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        drop(stmt);
        for id in kept.iter().filter(|id| !ids.contains(&id.as_str())) {
            self.conn.execute(
                "DELETE FROM reports WHERE bot = ?1 AND id = ?2",
                params![bot, id],
            )?;
        }
        Ok(())
    }

    fn keep_latest(&self, kind: &str, text: &str) -> Result<(), CopyError> {
        self.conn.execute(
            "INSERT OR REPLACE INTO latest (kind, json) VALUES (?1, ?2)",
            params![kind, text],
        )?;
        Ok(())
    }

    /// Deletes chats of bots that are gone or this person may no longer open.
    /// The home computer says which: a bot `locked` to this phone's person goes. A
    /// private one also needs to be theirs (they may manage it), shared with
    /// them (picked people), or, from a home computer too old to say, made under
    /// their name.
    fn drop_hidden(&self, bots: &[BotInfo]) -> Result<(), CopyError> {
        let open: Vec<&str> = bots
            .iter()
            .filter(|b| {
                !b.locked
                    && (!b.private
                        || b.sharing == oxbot_protocol::Sharing::People
                        || b.can_manage
                        || b.created_by.as_deref() == Some(self.person.as_str()))
            })
            .map(|b| b.id.as_str())
            .collect();
        let mut stmt = self.conn.prepare("SELECT DISTINCT bot FROM events")?;
        let kept: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        drop(stmt);
        for bot in kept.iter().filter(|b| !open.contains(&b.as_str())) {
            self.conn
                .execute("DELETE FROM events WHERE bot = ?1", params![bot])?;
        }
        let mut stmt = self.conn.prepare("SELECT DISTINCT bot FROM reports")?;
        let with_reports: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        drop(stmt);
        for bot in with_reports.iter().filter(|b| !open.contains(&b.as_str())) {
            self.conn
                .execute("DELETE FROM reports WHERE bot = ?1", params![bot])?;
        }
        Ok(())
    }

    /// Applies the limits: [`KEEP_DAYS`] days, [`KEEP_MESSAGES`] messages
    /// per bot.
    ///
    /// # Errors
    /// The file can't be written.
    pub fn tidy(&mut self, now_ms: i64) -> Result<(), CopyError> {
        self.since_tidy = 0;
        let oldest = oldest_kept(now_ms);
        self.conn
            .execute("DELETE FROM events WHERE ts_ms < ?1", params![oldest])?;
        self.conn
            .execute("DELETE FROM reports WHERE created_ms < ?1", params![oldest])?;
        let mut stmt = self.conn.prepare("SELECT DISTINCT bot FROM events")?;
        let bots: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        drop(stmt);
        for bot in bots {
            // The seq of the oldest message to keep; everything before it goes.
            let cut: Option<i64> = self
                .conn
                .query_row(
                    "SELECT seq FROM events WHERE bot = ?1 AND message = 1
                     ORDER BY seq DESC LIMIT 1 OFFSET ?2",
                    params![bot, KEEP_MESSAGES - 1],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(cut) = cut {
                self.conn.execute(
                    "DELETE FROM events WHERE bot = ?1 AND seq < ?2",
                    params![bot, cut],
                )?;
            }
        }
        Ok(())
    }

    /// The newest event kept for each bot: where a catch-up starts from.
    ///
    /// # Errors
    /// The file can't be read.
    pub fn last_seqs(&self) -> Result<Vec<(String, u64)>, CopyError> {
        let mut stmt = self
            .conn
            .prepare("SELECT bot, MAX(seq) FROM events GROUP BY bot")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
        rows.map(|r| r.map(|(bot, seq)| (bot, u64::try_from(seq).unwrap_or(0))))
            .collect()
    }

    /// What to show while away from the home computer, in the order the page expects:
    /// hello, settings, people, sections, bots, each bot's events, then the
    /// reports kept (the page holds them until one is opened).
    ///
    /// # Errors
    /// The file can't be read.
    pub fn replay(&self) -> Result<Vec<String>, CopyError> {
        let mut out = self.latest()?;
        out.extend(self.chats()?);
        Ok(out)
    }

    /// The latest hello, settings, people, sections and bot list, in the
    /// order the page expects them, then the Records list, calendar, meal
    /// plan and grocery list.
    ///
    /// # Errors
    /// The file can't be read.
    pub fn latest(&self) -> Result<Vec<String>, CopyError> {
        let mut out = Vec::new();
        for kind in [
            "hello",
            "settings",
            "people",
            "sections",
            "bots",
            "home_notes",
            "home_events",
            "home_meals",
            "groceries",
            "ready_bots",
        ] {
            let json: Option<String> = self
                .conn
                .query_row("SELECT json FROM latest WHERE kind = ?1", [kind], |r| {
                    r.get(0)
                })
                .optional()?;
            out.extend(json);
        }
        Ok(out)
    }

    /// Each bot's kept events, then the kept reports: shown the moment the
    /// app opens, so the page asks the home computer only for what's newer.
    ///
    /// # Errors
    /// The file can't be read.
    pub fn chats(&self) -> Result<Vec<String>, CopyError> {
        let mut out = Vec::new();
        let mut stmt = self
            .conn
            .prepare("SELECT json FROM events ORDER BY bot, seq")?;
        let events = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for json in events {
            out.push(json?);
        }
        drop(stmt);
        let mut stmt = self
            .conn
            .prepare("SELECT json FROM reports ORDER BY opened_ms, rowid")?;
        let reports = stmt.query_map([], |r| r.get::<_, String>(0))?;
        for json in reports {
            out.push(json?);
        }
        Ok(out)
    }

    /// Deletes the copy and its file.
    pub fn wipe(self) {
        let path = self.path.clone();
        drop(self);
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
        }
    }
}

/// The time of the oldest event kept at `now_ms`.
fn oldest_kept(now_ms: i64) -> i64 {
    now_ms - KEEP_DAYS * 24 * 60 * 60 * 1000
}

/// Writes one event; `json` is it as a [`ServerMsg::Event`].
fn insert_event(conn: &Connection, e: &BotEvent, json: &str) -> Result<(), CopyError> {
    // A report's card counts as a message: it's the answer.
    let message = matches!(
        e.kind,
        EventKind::UserMessage { .. }
            | EventKind::AssistantMessage { .. }
            | EventKind::Report { .. }
    );
    conn.execute(
        "INSERT OR REPLACE INTO events (bot, seq, ts_ms, message, json) VALUES (?1, ?2, ?3, ?4, ?5)",
        params![e.bot, i64::try_from(e.seq).unwrap_or(i64::MAX), e.ts_ms, message, json],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxbot_protocol::BrowserState;

    const DAY: i64 = 24 * 60 * 60 * 1000;
    const NOW: i64 = 100 * DAY;

    fn event(bot: &str, seq: u64, ts_ms: i64, message: bool) -> String {
        let kind = if message {
            EventKind::AssistantMessage {
                text: format!("reply {seq}"),
            }
        } else {
            EventKind::ToolUse {
                name: "Read".into(),
                summary: "notes.md".into(),
            }
        };
        serde_json::to_string(&ServerMsg::Event(BotEvent {
            bot: bot.into(),
            seq,
            ts_ms,
            kind,
        }))
        .unwrap()
    }

    fn bots(list: &[(&str, bool, Option<&str>)]) -> String {
        serde_json::to_string(&ServerMsg::Bots {
            bots: list
                .iter()
                .map(|(id, private, by)| BotInfo {
                    id: (*id).into(),
                    name: (*id).into(),
                    busy: false,
                    last_seq: 0,
                    last_reply_seq: 0,
                    browser_state: BrowserState::Off,
                    central: false,
                    created_by: by.map(Into::into),
                    private: *private,
                    ..BotInfo::default()
                })
                .collect(),
        })
        .unwrap()
    }

    fn copy() -> (tempfile::TempDir, ChatCopy) {
        let dir = tempfile::tempdir().unwrap();
        let copy = ChatCopy::open(&dir.path().join("chats.db"), "Ann").unwrap();
        (dir, copy)
    }

    #[test]
    fn replays_what_it_kept_in_order() {
        let (_dir, mut copy) = copy();
        copy.record(&bots(&[("recipes", false, None)]), NOW)
            .unwrap();
        copy.record(&event("recipes", 2, NOW, true), NOW).unwrap();
        copy.record(&event("recipes", 1, NOW, false), NOW).unwrap();
        copy.record(
            "{\"type\":\"delta\",\"bot\":\"recipes\",\"text\":\"x\"}",
            NOW,
        )
        .unwrap();
        copy.record("not json", NOW).unwrap();
        let replay = copy.replay().unwrap();
        assert_eq!(replay.len(), 3);
        assert!(replay[0].contains("\"bots\""));
        assert!(replay[1].contains("\"seq\":1"));
        assert!(replay[2].contains("\"seq\":2"));
    }

    #[test]
    fn knows_where_each_bot_is_to_catch_up_from() {
        let (_dir, mut copy) = copy();
        copy.record(
            &bots(&[("recipes", false, None), ("news", false, None)]),
            NOW,
        )
        .unwrap();
        copy.record(&event("recipes", 4, NOW, true), NOW).unwrap();
        copy.record(&event("recipes", 7, NOW, false), NOW).unwrap();
        copy.record(&event("news", 2, NOW, true), NOW).unwrap();
        let mut seqs = copy.last_seqs().unwrap();
        seqs.sort();
        assert_eq!(
            seqs,
            vec![("news".to_owned(), 2), ("recipes".to_owned(), 7)]
        );
    }

    #[test]
    fn sections_are_kept_and_replayed_after_people_before_bots() {
        let (_dir, mut copy) = copy();
        let sections = |name: &str| {
            format!(
                "{{\"type\":\"sections\",\"sections\":[{{\"id\":\"s_1\",\"name\":\"{name}\"}}],\"placed\":{{\"recipes\":\"s_1\"}}}}"
            )
        };
        copy.record(&bots(&[("recipes", false, None)]), NOW)
            .unwrap();
        copy.record(&sections("Kitchen"), NOW).unwrap();
        copy.record(&sections("Food"), NOW).unwrap();
        copy.record("{\"type\":\"people\",\"people\":[]}", NOW)
            .unwrap();
        let replay = copy.replay().unwrap();
        assert_eq!(replay.len(), 3, "{replay:?}");
        assert!(replay[0].contains("\"people\""));
        assert!(
            replay[1].contains("\"sections\"") && replay[1].contains("Food"),
            "the latest sections"
        );
        assert!(replay[2].contains("\"bots\""));
    }

    #[test]
    fn the_homes_calendar_meals_and_groceries_are_kept_after_the_bots() {
        let (_dir, mut copy) = copy();
        let events = r#"{"type":"home_events","from":"2026-11-23","to":"2026-11-29","events":[]}"#;
        let meals = r#"{"type":"home_meals","from":"2026-11-23","to":"2026-11-29","meals":[]}"#;
        let groceries = r#"{"type":"groceries","items":[]}"#;
        for text in [groceries, meals, events, bots(&[("chef", false, None)]).as_str()] {
            copy.record(text, NOW).unwrap();
        }
        let next_week = r#"{"type":"home_meals","from":"2026-11-30","to":"2026-12-06","meals":[]}"#;
        copy.record(next_week, NOW).unwrap();
        let latest = copy.latest().unwrap();
        let kinds: Vec<&str> = latest
            .iter()
            .map(|t| t.split('"').nth(3).unwrap())
            .collect();
        assert_eq!(kinds, ["bots", "home_events", "home_meals", "groceries"]);
        // Only the newest of each.
        assert_eq!(latest[2], next_week);
    }

    #[test]
    fn a_page_of_history_is_kept_as_its_events() {
        let (_dir, mut copy) = copy();
        let page = |seqs: std::ops::RangeInclusive<u64>| {
            serde_json::to_string(&ServerMsg::History {
                bot: "recipes".into(),
                events: seqs
                    .map(|seq| BotEvent {
                        bot: "recipes".into(),
                        seq,
                        ts_ms: NOW,
                        kind: EventKind::AssistantMessage {
                            text: format!("reply {seq}"),
                        },
                    })
                    .collect(),
                first_seq: 1,
                has_older: false,
            })
            .unwrap()
        };
        copy.record(&page(3..=4), NOW).unwrap();
        copy.record(&page(1..=2), NOW).unwrap();
        let replay = copy.replay().unwrap();
        assert_eq!(replay.len(), 4);
        for (i, json) in replay.iter().enumerate() {
            let Ok(ServerMsg::Event(e)) = serde_json::from_str(json) else {
                panic!("an event: {json}")
            };
            assert_eq!(e.seq, u64::try_from(i).unwrap() + 1);
        }
    }

    #[test]
    fn the_copy_stays_one_unbroken_stretch_of_each_chat() {
        let (_dir, mut copy) = copy();
        let page = |seqs: std::ops::RangeInclusive<u64>| {
            serde_json::to_string(&ServerMsg::History {
                bot: "recipes".into(),
                events: seqs
                    .map(|seq| BotEvent {
                        bot: "recipes".into(),
                        seq,
                        ts_ms: NOW,
                        kind: EventKind::AssistantMessage {
                            text: format!("reply {seq}"),
                        },
                    })
                    .collect(),
                first_seq: 1,
                has_older: false,
            })
            .unwrap()
        };
        let seqs = |copy: &ChatCopy| -> Vec<u64> {
            copy.chats()
                .unwrap()
                .iter()
                .filter_map(|j| match serde_json::from_str(j) {
                    Ok(ServerMsg::Event(e)) => Some(e.seq),
                    _ => None,
                })
                .collect()
        };
        copy.record(&page(1..=3), NOW).unwrap();
        // Overlapping or right after: added on.
        copy.record(&page(3..=5), NOW).unwrap();
        assert_eq!(seqs(&copy), [1, 2, 3, 4, 5]);
        // Away too long: the latest page, after a gap, takes over.
        copy.record(&page(900..=901), NOW).unwrap();
        assert_eq!(seqs(&copy), [900, 901]);
        // An older page goes in front.
        copy.record(&page(898..=899), NOW).unwrap();
        assert_eq!(seqs(&copy), [898, 899, 900, 901]);
        // Chats alone: no hello, settings or bot list.
        copy.record(&bots(&[("recipes", false, None)]), NOW)
            .unwrap();
        assert!(
            copy.chats()
                .unwrap()
                .iter()
                .all(|j| !j.contains("\"bots\""))
        );
        assert!(copy.latest().unwrap()[0].contains("\"bots\""));
    }

    #[test]
    fn a_page_skips_old_events_and_is_tidied_at_once() {
        let (_dir, mut copy) = copy();
        let total = u64::try_from(KEEP_MESSAGES).unwrap() + 5;
        let page = serde_json::to_string(&ServerMsg::History {
            bot: "recipes".into(),
            events: (1..=total)
                .map(|seq| BotEvent {
                    bot: "recipes".into(),
                    seq,
                    ts_ms: if seq == 1 { NOW - 31 * DAY } else { NOW },
                    kind: EventKind::AssistantMessage {
                        text: format!("reply {seq}"),
                    },
                })
                .collect(),
            first_seq: 1,
            has_older: false,
        })
        .unwrap();
        copy.record(&page, NOW).unwrap();
        let replay = copy.replay().unwrap();
        assert_eq!(
            replay.len(),
            usize::try_from(KEEP_MESSAGES).unwrap(),
            "tidied right after the page"
        );
        assert!(replay.iter().all(|j| !j.contains("\"seq\":1,")));
    }

    #[test]
    fn the_home_computer_says_which_bots_this_person_cant_open() {
        let (_dir, mut copy) = copy();
        for bot in ["locked", "renamed", "shared"] {
            copy.record(&event(bot, 1, NOW, true), NOW).unwrap();
        }
        let list = |bots: Vec<BotInfo>| serde_json::to_string(&ServerMsg::Bots { bots }).unwrap();
        let bot = |id: &str, private, by: &str, locked, can_manage| BotInfo {
            id: id.into(),
            name: id.into(),
            created_by: Some(by.into()),
            private,
            locked,
            can_manage,
            ..BotInfo::default()
        };
        copy.record(
            &list(vec![
                // Made under Ann's name, but someone else's now.
                bot("locked", true, "Ann", true, false),
                // Ann's, though shown under her new name.
                bot("renamed", true, "Annie", false, true),
                bot("shared", false, "Sam", false, false),
            ]),
            NOW,
        )
        .unwrap();
        let replay = copy.replay().unwrap();
        let kept = |id: &str| {
            replay
                .iter()
                .any(|j| j.contains(&format!("\"bot\":\"{id}\"")))
        };
        assert!(!kept("locked") && kept("renamed") && kept("shared"));
    }

    #[test]
    fn keeps_the_latest_messages_and_thirty_days() {
        let (_dir, mut copy) = copy();
        let total = u64::try_from(KEEP_MESSAGES).unwrap() + 20;
        for seq in 1..=total {
            copy.record(&event("recipes", seq * 2 - 1, NOW, false), NOW)
                .unwrap();
            copy.record(&event("recipes", seq * 2, NOW, true), NOW)
                .unwrap();
        }
        copy.record(&event("old", 1, NOW - 31 * DAY, true), NOW)
            .unwrap();
        copy.tidy(NOW).unwrap();
        let replay = copy.replay().unwrap();
        let messages = replay.iter().filter(|j| j.contains("reply")).count();
        assert_eq!(messages, usize::try_from(KEEP_MESSAGES).unwrap());
        assert!(replay.iter().all(|j| !j.contains("\"bot\":\"old\"")));
    }

    #[test]
    fn drops_bots_this_person_cant_open_and_wipes_clean() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chats.db");
        let mut copy = ChatCopy::open(&path, "Ann").unwrap();
        copy.record(&event("bank", 1, NOW, true), NOW).unwrap();
        copy.record(&event("mine", 1, NOW, true), NOW).unwrap();
        copy.record(
            &bots(&[("bank", true, Some("Sam")), ("mine", true, Some("Ann"))]),
            NOW,
        )
        .unwrap();
        let replay = copy.replay().unwrap();
        assert!(replay.iter().all(|j| !j.contains("\"bot\":\"bank\"")));
        assert!(replay.iter().any(|j| j.contains("\"bot\":\"mine\"")));
        copy.wipe();
        assert!(!path.exists());
    }

    fn opened(bot: &str, id: &str, created_ms: i64) -> String {
        serde_json::to_string(&ServerMsg::Report(oxbot_protocol::ReportView {
            bot: bot.into(),
            id: id.into(),
            title: "Coffee".into(),
            created_ms,
            html: "<p>report</p>".into(),
        }))
        .unwrap()
    }

    #[test]
    fn a_report_card_is_kept_as_a_message() {
        let (_dir, mut copy) = copy();
        let card = serde_json::to_string(&ServerMsg::Event(BotEvent {
            bot: "recipes".into(),
            seq: 1,
            ts_ms: NOW,
            kind: EventKind::Report {
                id: "r_1".into(),
                title: "Coffee".into(),
                summary: "A wins.".into(),
                sources: 2,
            },
        }))
        .unwrap();
        copy.record(&card, NOW).unwrap();
        let total = u64::try_from(KEEP_MESSAGES).unwrap();
        for seq in 2..=total {
            copy.record(&event("recipes", seq, NOW, true), NOW).unwrap();
        }
        copy.tidy(NOW).unwrap();
        assert!(
            copy.replay()
                .unwrap()
                .iter()
                .any(|j| j.contains("\"kind\":\"report\""))
        );
        copy.record(&event("recipes", total + 1, NOW, true), NOW)
            .unwrap();
        copy.tidy(NOW).unwrap();
        assert!(
            !copy
                .replay()
                .unwrap()
                .iter()
                .any(|j| j.contains("\"kind\":\"report\"")),
            "it counts toward the limit like any message"
        );
    }

    #[test]
    fn opened_reports_are_kept_within_the_limits() {
        let (_dir, mut copy) = copy();
        copy.record(&opened("recipes", "r_1", NOW), NOW).unwrap();
        copy.record(&opened("bank", "r_2", NOW), NOW).unwrap();
        copy.record(&opened("recipes", "r_old", NOW - 31 * DAY), NOW)
            .unwrap();
        let replay = copy.replay().unwrap();
        assert_eq!(replay.len(), 2, "{replay:?}");
        assert!(replay.iter().all(|j| j.contains("\"type\":\"report\"")));

        // Deleted on the home computer: gone here too.
        let list = serde_json::to_string(&ServerMsg::Reports {
            bot: "recipes".into(),
            reports: vec![],
        })
        .unwrap();
        copy.record(&list, NOW).unwrap();
        assert!(copy.replay().unwrap().iter().all(|j| !j.contains("r_1")));

        // A bot this person can no longer open takes its reports along.
        copy.record(&bots(&[("bank", true, Some("Sam"))]), NOW)
            .unwrap();
        assert!(copy.replay().unwrap().iter().all(|j| !j.contains("r_2")));

        // Only the latest opened stay; old ones go when tidied.
        for i in 0..KEEP_REPORTS + 3 {
            copy.record(&opened("recipes", &format!("r_{i}"), NOW), NOW + i)
                .unwrap();
        }
        let reports = |copy: &ChatCopy| {
            copy.replay()
                .unwrap()
                .iter()
                .filter(|j| j.contains("\"type\":\"report\""))
                .count()
        };
        assert_eq!(reports(&copy), usize::try_from(KEEP_REPORTS).unwrap());
        copy.tidy(NOW + 31 * DAY).unwrap();
        assert_eq!(reports(&copy), 0);
    }
}
