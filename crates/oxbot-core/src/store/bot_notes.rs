//! Bot notes (`bot_notes`, migration 36): short facts a bot saved with its
//! `remember` tool, sent with every request it makes (see the relay's
//! `BotNotesSource`). Each note says where it was learned when that was a
//! web page or a file (`source`), and who was chatting (`person`).

use rusqlite::params;

use super::{Store, StoreError, now_ms};

/// One saved note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotNote {
    /// Its id.
    pub id: i64,
    /// The fact, one line.
    pub text: String,
    /// What untrusted content the bot had read when it saved this (e.g.
    /// `walmart.ca`, `a file`); `None`: only the chat. Cleared when someone
    /// edits the note.
    pub source: Option<String>,
    /// Who was chatting when it was saved (a person id).
    pub person: Option<String>,
    /// When it was saved or last edited (ms since the Unix epoch).
    pub added_ms: i64,
}

impl Store {
    /// `bot`'s notes, oldest first.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn bot_notes(&self, bot: &str) -> Result<Vec<BotNote>, StoreError> {
        let conn = self.conn();
        let mut stmt = conn.prepare(
            "SELECT id, text, source, person, added_ms FROM bot_notes WHERE bot = ?1 ORDER BY id",
        )?;
        let rows = stmt.query_map([bot], |r| {
            Ok(BotNote {
                id: r.get(0)?,
                text: r.get(1)?,
                source: r.get(2)?,
                person: r.get(3)?,
                added_ms: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Saves a note for `bot`; its id.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn add_bot_note(
        &self,
        bot: &str,
        text: &str,
        source: Option<&str>,
        person: Option<&str>,
    ) -> Result<i64, StoreError> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO bot_notes (bot, text, source, person, added_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![bot, text, source, person, now_ms()],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Rewrites one of `bot`'s notes (a person checked it, so it no longer
    /// says where it was learned). Returns whether it was there.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn edit_bot_note(&self, bot: &str, id: i64, text: &str) -> Result<bool, StoreError> {
        Ok(self.conn().execute(
            "UPDATE bot_notes SET text = ?3, source = NULL, added_ms = ?4 WHERE bot = ?1 AND id = ?2",
            params![bot, id, text, now_ms()],
        )? > 0)
    }

    /// Removes one of `bot`'s notes. Returns whether it was there.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn remove_bot_note(&self, bot: &str, id: i64) -> Result<bool, StoreError> {
        Ok(self.conn().execute(
            "DELETE FROM bot_notes WHERE bot = ?1 AND id = ?2",
            params![bot, id],
        )? > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_are_kept_per_bot_in_order_and_an_edit_clears_the_source() {
        let store = Store::open_in_memory().unwrap();
        let a = store
            .add_bot_note("shop", "Pickup is at Erin Mills", None, Some("p_1"))
            .unwrap();
        let b = store
            .add_bot_note("shop", "Milk is $4", Some("walmart.ca"), None)
            .unwrap();
        store.add_bot_note("other", "Not mine", None, None).unwrap();
        let notes = store.bot_notes("shop").unwrap();
        assert_eq!(
            notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(),
            ["Pickup is at Erin Mills", "Milk is $4"]
        );
        assert_eq!(notes[1].source.as_deref(), Some("walmart.ca"));
        assert!(store.edit_bot_note("shop", b, "Milk is $4.29").unwrap());
        assert_eq!(store.bot_notes("shop").unwrap()[1].source, None);
        assert!(
            !store.edit_bot_note("other", a, "x").unwrap(),
            "another bot's"
        );
        assert!(store.remove_bot_note("shop", a).unwrap());
        assert!(!store.remove_bot_note("shop", a).unwrap());
        assert_eq!(store.bot_notes("shop").unwrap().len(), 1);
        store
            .delete_bot(&crate::id::BotId::new("shop").unwrap())
            .unwrap();
        assert_eq!(store.bot_notes("shop").unwrap(), Vec::new());
    }
}
