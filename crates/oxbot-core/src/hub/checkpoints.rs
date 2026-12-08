//! Check-ins on long tasks: after [`HubConfig::max_steps`] model requests
//! a bot stops to write where it is (the engine asks it to), and carries
//! straight on: oxbot notes "Continuing…" in the chat and starts the next
//! turn in the same conversation. A task has no step limit, the chat stays
//! up to date, and the person can stop it any time with Stop.
//!
//! Page checks: a bot with a page that ends a turn without touching it is
//! asked once to bring it up to date, or answer OK if nothing it shows
//! changed (that OK stays out of the chat).
//!
//! [`HubConfig::max_steps`]: super::HubConfig::max_steps

use std::sync::Arc;

use oxbot_protocol::EventKind;

use super::engines::ChainOrigin;
use super::Hub;
use crate::bot::Bot;
use crate::id::BotId;

/// What the chat says when a long task carries on after a check-in.
pub(super) const CONTINUING: &str = "Continuing…";

/// What a bot is told when it carries on.
pub(super) const CARRY_ON: &str = "(oxbot: carry on. Go on with the task where you left off, \
     and when it's done, give your full answer, briefly.)";

/// What a bot is told after a turn that left its page untouched.
pub(super) const PAGE_CHECK: &str = "(oxbot: you didn't update your page this time. If anything \
     it shows has changed, update it now and say so in one line, without naming its file. If \
     nothing changed, answer with just: OK)";

/// What a bot is told when it said it updated its page but nothing on it
/// changed (a model that says "Updated your Today." without saving).
pub(super) const CLAIM_CHECK: &str = "(oxbot: you said you updated your page, but nothing on it changed: \
     no save tool succeeded this turn. If the person asked you to save, log or change something, do it now \
     with your tools, and then say in one line what you saved. If you can't, tell them plainly that it \
     wasn't saved.)";

/// What the chat says when a bot said it saved but its page didn't change,
/// even after being asked again.
const NOT_SAVED: &str = "Nothing on its page changed: what it said it saved wasn't saved.";

/// Whether `text` says the page was updated (the line the prompt asks for).
pub(super) fn says_updated(text: &str) -> bool {
    text.contains("Updated your ")
}

/// Whether a page check's answer says it saved something.
pub(super) fn says_saved(text: &str) -> bool {
    let t = without_echo(text).to_lowercase();
    says_updated(without_echo(text))
        || ["logged", "saved", "added", "updated", "changed"].iter().any(|w| t.contains(w))
            && !["wasn't", "not saved", "couldn't", "didn't", "nothing"].iter().any(|w| t.contains(w))
}

/// What a bot is told when its page file doesn't read (the reason follows).
pub(super) const FIX_PAGE: &str = "(oxbot: your page didn't save properly; the reason is below. Fix it now \
     and say in one line that it's fixed, without naming its file.)";

fn page_asked() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    static ASKED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    ASKED.get_or_init(std::sync::Mutex::default)
}

fn page_notes() -> &'static std::sync::Mutex<std::collections::HashMap<String, String>> {
    static NOTES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<String, String>>> = std::sync::OnceLock::new();
    NOTES.get_or_init(std::sync::Mutex::default)
}

/// When `bot`'s page file last changed (`None`: it has none yet).
pub(super) fn page_changed_at(bot: &Bot) -> Option<std::time::SystemTime> {
    [bot.view_data_file(), bot.view_file(), bot.work_dir().join(super::bot_data::TOUCHED)]
        .iter()
        .filter_map(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok())
        .max()
}

/// A page check's answer that nothing changed: kept out of the chat.
/// Some models repeat oxbot's note before their OK; that counts too.
pub(super) fn nothing_changed(text: &str) -> bool {
    let t = without_echo(text).trim().trim_matches(|c: char| c == '*' || c == '.' || c == '!');
    t.eq_ignore_ascii_case("ok")
}

/// `text` without oxbot's own notes a model repeated at its start
/// (`(oxbot: …)`), so they never show in the chat as the bot's words.
pub(super) fn without_echo(text: &str) -> &str {
    let mut t = text.trim_start();
    while let Some(rest) = t.strip_prefix("(oxbot:") {
        match rest.find(')') {
            Some(end) => t = rest[end + 1..].trim_start(),
            None => break,
        }
    }
    t
}

impl Hub {
    /// After a turn of a bot with a page (`before`: when the page last
    /// changed as it began, and for whom it ran): a changed page goes to
    /// every device showing it; one left untouched gets one check, if
    /// `may_check` (the turn went well, nothing's waiting, and it wasn't
    /// the check itself).
    pub(super) fn page_after_turn(
        self: &Arc<Self>,
        bot_id: &BotId,
        before: Option<(Option<std::time::SystemTime>, ChainOrigin)>,
        may_check: bool,
        seq: u64,
        claimed: Claimed,
    ) {
        let Some((before, origin)) = before else {
            return;
        };
        let untouched = self
            .bot(bot_id.as_str())
            .is_ok_and(|b| page_changed_at(&b) == before);
        if !untouched {
            self.check_page_reads(bot_id, &origin, may_check, seq);
            let _ = self.updates.send(oxbot_protocol::ServerMsg::BotViewChanged { bot: bot_id.to_string() });
            return;
        }
        match claimed {
            // Said it saved, didn't: asked once to do it (or say it didn't).
            Claimed::Turn if may_check => self.check_page_with(bot_id, origin, seq, CLAIM_CHECK),
            // Asked again and still nothing: the chat says so.
            Claimed::Check => {
                let _ = self.record(bot_id, EventKind::Note { text: NOT_SAVED.to_owned() });
            }
            _ if may_check => self.check_page(bot_id, origin, seq),
            _ => {}
        }
    }

    /// After a turn that changed `bot_id`'s page: a slip in its data (an
    /// unescaped quote) is mended on disk; a page that can't be is shown as
    /// it last read well, and the bot is asked once to write it again, told
    /// what's wrong.
    fn check_page_reads(self: &Arc<Self>, bot_id: &BotId, origin: &ChainOrigin, may_ask: bool, seq: u64) {
        let Ok(bot) = self.bot(bot_id.as_str()) else { return };
        let path = bot.view_data_file();
        let Ok(text) = std::fs::read_to_string(&path) else { return };
        match crate::view::read(&text) {
            crate::view::Read::Good(text) => {
                page_asked().lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(bot_id.as_str());
                super::access::keep_good(&path, &text);
            }
            crate::view::Read::Mended(text) => {
                tracing::info!(bot = %bot_id, "mended its page");
                if std::fs::write(&path, &text).is_ok() {
                    super::access::keep_good(&path, &text);
                }
            }
            crate::view::Read::Broken(why) => {
                tracing::warn!(bot = %bot_id, %why, "its page doesn't read");
                // Asked once: a fix that fails again isn't asked again.
                let asked_before = page_asked().lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(bot_id.as_str());
                let may_ask = may_ask && !asked_before;
                let _ = self.record(
                    bot_id,
                    EventKind::Note {
                        text: format!("The {} page didn't save properly. Showing the last good one; asking the bot to fix it.", bot.view.as_deref().unwrap_or("page").to_lowercase()),
                    },
                );
                if may_ask {
                    page_asked().lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(bot_id.to_string());
                    page_notes().lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(
                        bot_id.to_string(),
                        format!("[oxbot] Your page file (view.json) isn't valid JSON, so the app can't show it: {why}. Write the whole file again as valid JSON (escape every \" inside text as \\\"), keeping everything that was on it."),
                    );
                    let hub = Arc::clone(self);
                    let (bot_id, origin) = (bot_id.clone(), origin.clone());
                    tokio::spawn(async move {
                        if let Err(err) = hub.continue_task(&bot_id, origin, seq, FIX_PAGE).await {
                            tracing::info!(bot = %bot_id, %err, "couldn't ask it to fix its page");
                        }
                    });
                }
            }
        }
    }

    /// What `bot` hears with its next message about its page not reading.
    pub(super) fn take_page_note(bot: &BotId) -> Option<String> {
        page_notes().lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(bot.as_str())
    }

    /// After a turn of `bot_id` for `origin` that ended at `seq` without
    /// touching its page: one page check.
    pub(super) fn check_page(self: &Arc<Self>, bot_id: &BotId, origin: ChainOrigin, seq: u64) {
        self.check_page_with(bot_id, origin, seq, PAGE_CHECK);
    }

    fn check_page_with(self: &Arc<Self>, bot_id: &BotId, origin: ChainOrigin, seq: u64, ask: &'static str) {
        let hub = Arc::clone(self);
        let bot_id = bot_id.clone();
        tokio::spawn(async move {
            tracing::info!(bot = %bot_id, claimed = ask == CLAIM_CHECK, "its page wasn't updated; asking it to check");
            if let Err(err) = hub.continue_task(&bot_id, origin, seq, ask).await {
                tracing::info!(bot = %bot_id, %err, "couldn't check its page");
            }
        });
    }

    /// `bot_id` stopped to check in after `steps` steps of a task for
    /// `origin`: it carries on, with a note in the chat.
    pub(super) fn offer_more(self: &Arc<Self>, bot_id: &BotId, steps: u32, origin: ChainOrigin) {
        let hub = Arc::clone(self);
        let bot_id = bot_id.clone();
        tokio::spawn(async move { hub.check_in(&bot_id, steps, origin).await });
    }

    async fn check_in(self: &Arc<Self>, bot_id: &BotId, steps: u32, origin: ChainOrigin) {
        if self.bot(bot_id.as_str()).is_err() {
            return;
        }
        let Ok(note) = self.record(
            bot_id,
            EventKind::Note {
                text: CONTINUING.to_owned(),
            },
        ) else {
            return;
        };
        tracing::info!(bot = %bot_id, steps, "carrying on after a check-in");
        if let Err(err) = self.continue_task(bot_id, origin, note.seq, CARRY_ON).await {
            tracing::info!(bot = %bot_id, %err, "couldn't carry on after a check-in");
        }
    }
}

/// Whether a turn's answer said it updated the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Claimed {
    /// It didn't.
    #[default]
    No,
    /// A turn's answer did.
    Turn,
    /// A page check's answer did (or said anything but "OK").
    Check,
}

#[cfg(test)]
mod tests {
    use super::{nothing_changed, says_saved, says_updated};

    #[test]
    fn saying_it_saved_is_told_apart_from_saying_it_didnt() {
        assert!(says_updated("Updated your Today.\n\nLogged dinner."));
        assert!(!says_updated("Your protein so far is about 72g."));
        for saved in ["Updated your Today.", "Logged dinner: souvlaki, 520 kcal.", "Added the snack."] {
            assert!(says_saved(saved), "{saved}");
        }
        for not in ["OK", "It wasn't saved: I couldn't log it.", "Nothing to change.", "Your total is 840 kcal."] {
            assert!(!says_saved(not), "{not}");
        }
    }

    #[test]
    fn only_a_bare_ok_stays_out_of_the_chat() {
        for quiet in ["OK", "ok.", " **OK** ", "Ok!"] {
            assert!(nothing_changed(quiet), "{quiet}");
        }
        for shown in ["OK, I moved maths to Tuesday.", "Updated the plan.", ""] {
            assert!(!nothing_changed(shown), "{shown}");
        }
    }
}
