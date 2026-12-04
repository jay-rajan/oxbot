//! Family memory (`family_facts`, migration 39): facts every bot gets with
//! every request, above its own notes ("Arjun is allergic to peanuts",
//! "We shop at Costco"). Saved by a parent in Settings, by a bot when a
//! parent says so in the chat, or moved up from a bot's notes when its
//! conversation wraps up (see `hub::family_memory`).

use rusqlite::params;

use super::{Store, StoreError, now_ms};

/// One fact the whole family wants every bot to know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyFact {
    /// Its id.
    pub id: i64,
    /// The fact, one line.
    pub text: String,
    /// The bot it came from (`None`: a person added it in Settings).
    pub from_bot: Option<String>,
    /// Who was chatting, or who added it (a person id).
    pub person: Option<String>,
    /// When it was saved (ms since the Unix epoch).
    pub added_ms: i64,
}

impl Store {
    /// The family's facts, oldest first.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn family_facts(&self) -> Result<Vec<FamilyFact>, StoreError> {
        let conn = self.conn();
        let mut stmt = conn.prepare("SELECT id, text, from_bot, person, added_ms FROM family_facts ORDER BY id")?;
        let rows = stmt.query_map([], |r| {
            Ok(FamilyFact {
                id: r.get(0)?,
                text: r.get(1)?,
                from_bot: r.get(2)?,
                person: r.get(3)?,
                added_ms: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Saves a fact; its id.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn add_family_fact(&self, text: &str, from_bot: Option<&str>, person: Option<&str>) -> Result<i64, StoreError> {
        let conn = self.conn();
        conn.execute(
            "INSERT INTO family_facts (text, from_bot, person, added_ms) VALUES (?1, ?2, ?3, ?4)",
            params![text, from_bot, person, now_ms()],
        )?;
        Ok(conn.last_insert_rowid())
    }

    /// Removes a fact. Returns whether it was there.
    ///
    /// # Errors
    /// Fails if SQLite fails.
    pub fn remove_family_fact(&self, id: i64) -> Result<bool, StoreError> {
        Ok(self.conn().execute("DELETE FROM family_facts WHERE id = ?1", [id])? > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facts_are_kept_in_order_with_where_they_came_from() {
        let store = Store::open_in_memory().unwrap();
        let a = store.add_family_fact("Arjun is allergic to peanuts", Some("meal-planner"), Some("p_1")).unwrap();
        store.add_family_fact("We shop at Costco", None, Some("p_1")).unwrap();
        let facts = store.family_facts().unwrap();
        assert_eq!(facts.iter().map(|f| f.text.as_str()).collect::<Vec<_>>(), ["Arjun is allergic to peanuts", "We shop at Costco"]);
        assert_eq!(facts[0].from_bot.as_deref(), Some("meal-planner"));
        assert_eq!(facts[1].from_bot, None);
        assert!(store.remove_family_fact(a).unwrap());
        assert!(!store.remove_family_fact(a).unwrap());
        assert_eq!(store.family_facts().unwrap().len(), 1);
    }
}
