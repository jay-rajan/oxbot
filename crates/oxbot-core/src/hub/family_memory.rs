//! Family memory: the level above each bot's own notes. Facts about the
//! family or someone in it that every bot should know ("Arjun is allergic
//! to peanuts", "We shop at Costco"), sent with every request of every bot,
//! before the bot's own notes (see `store::codex`'s notes source).
//!
//! How a fact gets there:
//! - A parent adds it in Settings → Memory.
//! - A bot saves it with `remember` for the family, when the person says
//!   it's for everyone. Only from the chat itself: a turn that read a web
//!   page, a file or another bot's reply can't write family memory, so a
//!   page can't plant a fact every bot would follow. A kid's needs a
//!   parent's OK, as their bot notes do.
//! - At wrap-up (before a conversation closes, or the home sleeps), a
//!   stronger model sorts the bot's notes: facts other bots need move up,
//!   and notes the family memory already holds are dropped. Again only
//!   notes from the chat, never ones learned from a page.
//!
//! Bots can't remove family facts; people do, in Settings.

use std::fmt::Write as _;

use oxbot_protocol::{EventKind, FamilyFactInfo, MAX_FAMILY_FACTS, ServerMsg};

use super::{Hub, HubError};
use crate::bot::{Bot, Viewer};
use crate::id::BotId;
use crate::store::{FamilyFact, Role};

/// How the stronger model sorts a bot's notes at wrap-up.
const SORT_RULES: &str = "You sort the notes of one family helper bot. Each note is a short fact the bot \
    saved. Move a note up to the family's memory, which every bot in the home gets, when it is about the \
    family or someone in it and other bots would need it too: allergies, food needs and diets, health \
    needs, ages, schools, grades and classes, sizes, where the family lives or usually shops, budgets, the \
    family's standing rules. Keep a note with the bot when it is about how this one bot does its job: a \
    website, a store's pickup spot, a sender's email address, a format, a schedule for this job. Mark a note \
    as already known when the family's memory already says the same thing. When unsure, keep it with the \
    bot. Answer with exactly two lines and nothing else:\nfamily: <the numbers to move up, comma-separated, \
    or none>\nknown: <the numbers the family's memory already has, or none>";

/// The longest answer kept from the sort.
const SORT_TOKENS: u32 = 400;

impl Hub {
    /// `remember` for the family: saves `text` (cleaned) to the family's
    /// memory for `asker`'s turn with `bot`. What to tell the bot.
    pub(super) async fn remember_for_family(&self, bot: &BotId, asker: &Viewer, text: &str) -> (bool, String) {
        let facts = match self.store.family_facts() {
            Ok(facts) => facts,
            Err(err) => return (false, format!("Couldn't read the family's memory: {err}")),
        };
        if facts.iter().any(|f| f.text.eq_ignore_ascii_case(text)) {
            return (true, "Already in the family's memory.".to_owned());
        }
        if facts.len() >= MAX_FAMILY_FACTS {
            return (
                false,
                format!(
                    "The family's memory is full ({MAX_FAMILY_FACTS}). Save it to your own notes instead, \
                     and tell them a parent can make room in Settings → Memory."
                ),
            );
        }
        if let Some(why) = self.turn_taint(bot).await {
            let from = super::bot_notes::source_of(&why);
            return (
                false,
                format!(
                    "Not saved to the family's memory: this turn read {from}, and only what the family says \
                     in the chat goes there. Save it to your own notes instead (remember without \"for\"), \
                     and if they want every bot to know it, a parent can add it in Settings → Memory."
                ),
            );
        }
        if let Some(person) = &asker.id
            && self.role_of(person) == Role::Kid
            && let Err(why) = self.parent_says_yes(bot, person, text).await
        {
            return (false, why);
        }
        let person = asker.id.as_ref().map(crate::id::PersonId::as_str);
        if let Err(err) = self.store.add_family_fact(text, Some(bot.as_str()), person) {
            return (false, format!("Couldn't save it: {err}"));
        }
        self.drop_own_copy(bot, text);
        let _ = self.record(bot, EventKind::Note { text: format!("Saved to family memory: {text}") });
        self.family_memory_changed();
        (
            true,
            "Saved to the family's memory: every bot gets it with every request from now on.".to_owned(),
        )
    }

    /// At wrap-up: a stronger model sorts `bot`'s notes. Notes about the
    /// family that other bots need move up to the family's memory; notes it
    /// already holds are dropped. Only notes from the chat move (never one
    /// learned from a page). How many notes moved or went.
    pub(super) async fn sort_notes_into_family(&self, bot: &Bot) -> usize {
        let Some(engine) = self.loop_engine.as_ref() else {
            return 0;
        };
        let Ok(notes) = self.store.bot_notes(bot.id.as_str()) else {
            return 0;
        };
        // The numbers are the bot's own; only chat-learned notes may move.
        let movable: Vec<(usize, &crate::store::BotNote)> =
            notes.iter().enumerate().filter(|(_, n)| n.source.is_none()).map(|(i, n)| (i + 1, n)).collect();
        if movable.is_empty() {
            return 0;
        }
        let facts = self.store.family_facts().unwrap_or_default();
        let mut ask = format!("The bot: {}\n\nThe family's memory now:\n", bot.name);
        if facts.is_empty() {
            ask.push_str("(empty)\n");
        }
        for f in &facts {
            let _ = writeln!(ask, "- {}", f.text);
        }
        ask.push_str("\nThe bot's notes:\n");
        for (n, note) in &movable {
            let _ = writeln!(ask, "{n}. {}", note.text);
        }
        let messages = vec![oxbot_llm::Message::system(SORT_RULES), oxbot_llm::Message::user(ask)];
        let answer = match engine.ask(bot.id.as_str(), None, messages, SORT_TOKENS).await {
            Ok(answer) => answer,
            Err(err) => {
                tracing::info!(bot = %bot.id, %err, "couldn't sort its notes into the family's memory");
                return 0;
            }
        };
        let (up, known) = sort_answer(&answer);
        let mut changed = 0;
        let mut room = MAX_FAMILY_FACTS.saturating_sub(facts.len());
        for (n, note) in &movable {
            if known.contains(n) && !facts.is_empty() {
                if self.store.remove_bot_note(bot.id.as_str(), note.id).unwrap_or(false) {
                    changed += 1;
                }
            } else if up.contains(n) && room > 0 {
                if facts.iter().any(|f| f.text.eq_ignore_ascii_case(&note.text)) {
                    continue;
                }
                if self.store.add_family_fact(&note.text, Some(bot.id.as_str()), note.person.as_deref()).is_ok()
                    && self.store.remove_bot_note(bot.id.as_str(), note.id).unwrap_or(false)
                {
                    room -= 1;
                    changed += 1;
                    let _ = self.record(
                        &bot.id,
                        EventKind::Note { text: format!("Moved to family memory: {}", note.text) },
                    );
                }
            }
        }
        if changed > 0 {
            tracing::info!(bot = %bot.id, changed, "sorted its notes into the family's memory");
            self.notes_changed(&bot.id);
            self.family_memory_changed();
        }
        changed
    }

    /// Removes `bot`'s own note saying `text`, now that the family's memory
    /// has it.
    fn drop_own_copy(&self, bot: &BotId, text: &str) {
        let Ok(notes) = self.store.bot_notes(bot.as_str()) else {
            return;
        };
        let mut dropped = false;
        for n in notes.iter().filter(|n| n.text.eq_ignore_ascii_case(text)) {
            dropped |= self.store.remove_bot_note(bot.as_str(), n.id).unwrap_or(false);
        }
        if dropped {
            self.notes_changed(bot);
        }
    }

    /// The family's memory as Settings shows it.
    ///
    /// # Errors
    /// The store fails.
    pub fn family_memory(&self) -> Result<Vec<FamilyFactInfo>, HubError> {
        Ok(self.store.family_facts()?.iter().map(|f| self.fact_info(f)).collect())
    }

    /// Adds a fact from Settings (administrators).
    ///
    /// # Errors
    /// `viewer` isn't an administrator, the text is empty or too long, the
    /// memory is full, or the store fails.
    pub fn add_family_fact(&self, viewer: &Viewer, text: &str) -> Result<Vec<FamilyFactInfo>, HubError> {
        let viewer = self.family_editor(viewer)?;
        let text = super::profiles::field(text, oxbot_protocol::MAX_BOT_NOTE_TEXT, "A fact")?;
        if text.is_empty() {
            return Err(HubError::NotAllowed("Write the fact first.".to_owned()));
        }
        let facts = self.store.family_facts()?;
        if facts.len() >= MAX_FAMILY_FACTS {
            return Err(HubError::NotAllowed(format!("Up to {MAX_FAMILY_FACTS} facts: remove one first.")));
        }
        if !facts.iter().any(|f| f.text.eq_ignore_ascii_case(&text)) {
            self.store.add_family_fact(&text, None, viewer.id.as_ref().map(crate::id::PersonId::as_str))?;
        }
        self.family_memory_changed();
        self.family_memory()
    }

    /// Removes a fact from Settings (administrators).
    ///
    /// # Errors
    /// `viewer` isn't an administrator, or the store fails.
    pub fn remove_family_fact(&self, viewer: &Viewer, id: i64) -> Result<Vec<FamilyFactInfo>, HubError> {
        self.family_editor(viewer)?;
        self.store.remove_family_fact(id)?;
        self.family_memory_changed();
        self.family_memory()
    }

    /// `viewer`, if they may change the family's memory.
    fn family_editor(&self, viewer: &Viewer) -> Result<Viewer, HubError> {
        let viewer = self.resolve(viewer).into_owned();
        if viewer.sees_all() || self.is_home_computer_side(&viewer) {
            Ok(viewer)
        } else {
            Err(HubError::NotAllowed("Only a parent can change the family's memory.".to_owned()))
        }
    }

    /// Tells everyone the family's memory now.
    fn family_memory_changed(&self) {
        if let Ok(items) = self.family_memory() {
            let _ = self.updates.send(ServerMsg::FamilyMemory { items });
        }
    }

    fn fact_info(&self, f: &FamilyFact) -> FamilyFactInfo {
        FamilyFactInfo {
            id: f.id,
            text: f.text.clone(),
            from: f.from_bot.as_deref().map(|b| self.bot(b).map_or_else(|_| b.to_owned(), |bot| bot.name)),
        }
    }
}

/// The family's memory as every bot gets it with every request, before its
/// own notes; `None` when it's empty.
#[must_use]
pub fn family_block(facts: &[FamilyFact]) -> Option<String> {
    if facts.is_empty() {
        return None;
    }
    let mut block = String::from(
        "\n\n<family_memory>\nWhat this family wants every bot to know. It applies to your job too; where your own \
         notes are more specific for your job, follow them, but allergies, health and safety always apply. \
         Don't save these again to your notes.\n",
    );
    for f in facts {
        let _ = writeln!(block, "- {}", f.text);
    }
    block.push_str("</family_memory>");
    Some(block)
}

/// The sort's answer: the note numbers to move up, and those the family's
/// memory already has.
fn sort_answer(answer: &str) -> (Vec<usize>, Vec<usize>) {
    let numbers = |line: &str| -> Vec<usize> {
        line.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect()
    };
    let mut up = Vec::new();
    let mut known = Vec::new();
    for line in answer.lines() {
        let line = line.trim().trim_start_matches(['*', '-', ' ']).to_ascii_lowercase();
        if let Some(rest) = line.strip_prefix("family:") {
            up = numbers(rest);
        } else if let Some(rest) = line.strip_prefix("known:") {
            known = numbers(rest);
        }
    }
    (up, known)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sort_answer_is_read_line_by_line() {
        assert_eq!(sort_answer("family: 1, 3\nknown: none"), (vec![1, 3], vec![]));
        assert_eq!(sort_answer("**Family:** none\n- known: 2"), (vec![], vec![2]));
        assert_eq!(sort_answer("I think so."), (vec![], vec![]));
    }

    #[test]
    fn the_block_lists_every_fact_and_says_safety_always_applies() {
        assert_eq!(family_block(&[]), None);
        let fact = |text: &str| FamilyFact { id: 1, text: text.into(), from_bot: None, person: None, added_ms: 0 };
        let block = family_block(&[fact("Arjun is allergic to peanuts"), fact("We shop at Costco")]).unwrap();
        assert!(block.contains("- Arjun is allergic to peanuts\n- We shop at Costco\n"), "{block}");
        assert!(block.contains("allergies, health and safety always apply"), "{block}");
    }
}

#[cfg(test)]
mod hub_tests {
    use std::sync::Arc;

    use oxbot_relay::BotNotesSource;

    use super::*;
    use crate::HubConfig;
    use crate::bot::Bot;
    use crate::store::Store;

    fn hub(dir: &std::path::Path) -> Arc<Hub> {
        let meals = Bot::create(dir, BotId::new("meals").unwrap(), "Meal Planner", "").unwrap();
        let shop = Bot::create(dir, BotId::new("shop").unwrap(), "Groceries", "").unwrap();
        let hub = Hub::new(vec![meals, shop], Store::open_in_memory().unwrap(), HubConfig::new(dir));
        hub.owner_person("Jay").unwrap();
        hub
    }

    #[tokio::test]
    async fn a_fact_told_to_one_bot_reaches_every_bot() {
        let tmp = tempfile::tempdir().unwrap();
        let hub = hub(tmp.path());
        let (meals, shop) = (BotId::new("meals").unwrap(), BotId::new("shop").unwrap());
        let jay = hub.home_computer_viewer("Jay");
        // Its own copy, saved earlier, goes once the family has it.
        hub.remember_tool(&meals, &jay, "Arjun is allergic to peanuts", false).await;
        let (ok, said) = hub.remember_tool(&meals, &jay, "Arjun is allergic to peanuts", true).await;
        assert!(ok && said.starts_with("Saved to the family's memory"), "{said}");
        assert_eq!(hub.store.bot_notes("meals").unwrap(), Vec::new());
        // Every bot gets it with every request, before its own notes.
        hub.remember_tool(&shop, &jay, "Pickup is at Erin Mills", false).await;
        let sent = BotNotesSource::notes(&*hub.store, "shop").unwrap();
        let family = sent.find("- Arjun is allergic to peanuts").unwrap();
        assert!(family < sent.find("1. Pickup is at Erin Mills").unwrap(), "{sent}");
        assert!(BotNotesSource::notes(&*hub.store, "meals").unwrap().contains("<family_memory>"));
        // Saving it again, to either level, keeps one copy.
        assert!(hub.remember_tool(&shop, &jay, "arjun is allergic to peanuts", true).await.0);
        let (_, own) = hub.remember_tool(&shop, &jay, "Arjun is allergic to peanuts", false).await;
        assert!(own.starts_with("Already in the family's memory"), "{own}");
        assert_eq!(hub.store.family_facts().unwrap().len(), 1);
        // The chat shows it, and Settings names the bot it came from.
        let shown = hub.family_memory().unwrap();
        assert_eq!(shown[0].from.as_deref(), Some("Meal Planner"));
    }

    #[tokio::test]
    async fn only_a_parent_changes_it_in_settings() {
        let tmp = tempfile::tempdir().unwrap();
        let hub = hub(tmp.path());
        let jay = hub.home_computer_viewer("Jay");
        let ann = hub.store.find_or_create_person("Ann").unwrap().0.id;
        let ann = Viewer::person(ann, "Ann", false);
        assert!(hub.add_family_fact(&ann, "We shop at Costco").is_err());
        let facts = hub.add_family_fact(&jay, "We shop at  [Costco]").unwrap();
        assert_eq!(facts[0].text, "We shop at Costco");
        assert_eq!(facts[0].from, None);
        assert!(hub.remove_family_fact(&ann, facts[0].id).is_err());
        assert_eq!(hub.remove_family_fact(&jay, facts[0].id).unwrap(), Vec::new());
        assert!(BotNotesSource::notes(&*hub.store, "shop").is_none());
    }
}
