//! Sessions: each bot's saved engine session, the engine it belongs to,
//! and what it has read. (The id's column is still called
//! `claude_session`, from when every session was Claude's.)

use oxbot_protocol::{BotEvent, EventKind};
use rusqlite::{OptionalExtension, params};

use super::{SavedSession, Store, StoreError, now_ms};
use crate::engine::EngineKind;
use crate::id::BotId;

impl Store {
    /// The session saved for `bot`, if any.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn session(&self, bot: &BotId) -> Result<Option<SavedSession>, StoreError> {
        Ok(self
            .conn()
            .query_row(
                "SELECT claude_session, prompt FROM sessions WHERE bot = ?1",
                params![bot.as_str()],
                |r| {
                    Ok(SavedSession {
                        id: r.get(0)?,
                        prompt: r.get(1)?,
                    })
                },
            )
            .optional()?)
    }

    /// The engine `bot`'s saved session belongs to (`claude` for sessions
    /// from before Claude left oxbot, which no engine goes on with), if
    /// one is saved.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn session_engine(&self, bot: &BotId) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn()
            .query_row(
                "SELECT engine FROM sessions WHERE bot = ?1",
                params![bot.as_str()],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// Saves `bot`'s session on the default engine (Codex), or forgets it
    /// with `None`. A different session (or none) starts clean: nothing
    /// read, no pages opened.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn set_session(
        &self,
        bot: &BotId,
        session: Option<&SavedSession>,
    ) -> Result<(), StoreError> {
        self.save_session(bot, session, EngineKind::default())
    }

    /// Like [`Store::set_session`], for a session of `engine`.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn save_session(
        &self,
        bot: &BotId,
        session: Option<&SavedSession>,
        engine: EngineKind,
    ) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if let Some(s) = session {
            tx.execute(
                "DELETE FROM session_pages WHERE bot = ?1 AND NOT EXISTS (
                   SELECT 1 FROM sessions WHERE bot = ?1 AND claude_session = ?2)",
                params![bot.as_str(), s.id],
            )?;
            tx.execute(
                // SET reads the old row.
                "INSERT INTO sessions (bot, claude_session, prompt, updated_ms, engine)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(bot) DO UPDATE SET
                   tainted_by = CASE WHEN claude_session = ?2 THEN tainted_by ELSE NULL END,
                   claude_session = ?2, prompt = ?3, updated_ms = ?4, engine = ?5",
                params![bot.as_str(), s.id, s.prompt, now_ms(), engine.as_str()],
            )?;
        } else {
            tx.execute("DELETE FROM sessions WHERE bot = ?1", params![bot.as_str()])?;
            tx.execute(
                "DELETE FROM session_pages WHERE bot = ?1",
                params![bot.as_str()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// What `bot`'s saved session has read that oxbot doesn't trust,
    /// if anything (see `hub::taint`).
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn session_taint(&self, bot: &BotId) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn()
            .query_row(
                "SELECT tainted_by FROM sessions WHERE bot = ?1",
                params![bot.as_str()],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// Records what `bot`'s saved session has read that oxbot doesn't trust
    /// (`None`: nothing). Does nothing if no session is saved.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn set_session_taint(&self, bot: &BotId, why: Option<&str>) -> Result<(), StoreError> {
        self.conn().execute(
            "UPDATE sessions SET tainted_by = ?2 WHERE bot = ?1",
            params![bot.as_str(), why],
        )?;
        Ok(())
    }

    /// When `bot`'s saved session last saved what it learned to its notes
    /// (ms since the Unix epoch), if ever (see `hub::fresh`).
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn session_wrapped_up(&self, bot: &BotId) -> Result<Option<i64>, StoreError> {
        Ok(self
            .conn()
            .query_row(
                "SELECT wrapped_up_ms FROM sessions WHERE bot = ?1",
                params![bot.as_str()],
                |r| r.get(0),
            )
            .optional()?
            .flatten())
    }

    /// Records that `bot`'s saved session saved what it learned at `ms`.
    /// Does nothing if no session is saved.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn set_session_wrapped_up(&self, bot: &BotId, ms: i64) -> Result<(), StoreError> {
        self.conn().execute(
            "UPDATE sessions SET wrapped_up_ms = ?2 WHERE bot = ?1",
            params![bot.as_str(), ms],
        )?;
        Ok(())
    }

    /// Notes that `bot` moved from engine `from` to `to` and, the first
    /// time only, adds `note` to its chat, in one transaction: a crash
    /// leaves neither, and a second call (oxbot started again before the
    /// bot's file was rewritten) adds nothing. Returns the event added.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn note_engine_upgrade(
        &self,
        bot: &BotId,
        from: &str,
        to: EngineKind,
        note: EventKind,
    ) -> Result<Option<BotEvent>, StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let new = tx.execute(
            "INSERT OR IGNORE INTO engine_upgrades (bot, from_engine, to_engine, upgraded_ms)
             VALUES (?1, ?2, ?3, ?4)",
            params![bot.as_str(), from, to.as_str(), now_ms()],
        )? == 1;
        let event = if new {
            Some(super::events::append_in(&tx, bot, note)?)
        } else {
            None
        };
        tx.commit()?;
        Ok(event)
    }
}
