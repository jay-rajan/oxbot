//! Check-ins on long tasks: after [`HubConfig::max_steps`] model requests
//! a bot stops to write where it is (the engine asks it to), and carries
//! straight on: oxbot notes "Continuing…" in the chat and starts the next
//! turn in the same conversation. A task has no step limit, the chat stays
//! up to date, and the person can stop it any time with Stop.
//!
//! [`HubConfig::max_steps`]: super::HubConfig::max_steps

use std::sync::Arc;

use oxbot_protocol::EventKind;

use super::engines::ChainOrigin;
use super::Hub;
use crate::id::BotId;

/// What the chat says when a long task carries on after a check-in.
pub(super) const CONTINUING: &str = "Continuing…";

/// What a bot is told when it carries on.
pub(super) const CARRY_ON: &str = "(oxbot: carry on. Go on with the task where you left off, \
     and when it's done, give your full answer, briefly.)";

impl Hub {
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
        if let Err(err) = self.continue_task(bot_id, origin, note.seq).await {
            tracing::info!(bot = %bot_id, %err, "couldn't carry on after a check-in");
        }
    }
}
