//! Plans and the home area: a bot understands the task before it browses.
//!
//! - `plan_task`: before its first web visit, a bot shows the person a
//!   card with the site, the place and its plan, and starts at once: the
//!   card is a notice, not a question. Stop on it ends browsing for the
//!   task (the bot is told when it next browses); a reply in the chat
//!   changes the plan (the card closes and the bot reads the message).
//!   The plan holds for the same person's follow-up messages while they
//!   come within [`PLAN_LASTS`] of each other. With
//!   [`HubConfig::plan_first`] on, the gate refuses browser tools until a
//!   plan was shown. A schedule's own run needs no plan: its card was the
//!   person's yes, and nobody is there to answer.
//! - `save_home_area`: a place the person named becomes the home's area,
//!   which every bot gets with each task (see `Hub::about_line`). The area
//!   is the household's, so only the owner saves it, on a card.
//!
//! [`HubConfig::plan_first`]: super::HubConfig::plan_first

use std::sync::Arc;
use std::time::Duration;

use oxbot_protocol::{ApprovalKind, EventKind, Outcome};

use super::engines::Entry;
use super::profiles::{PREF_HOME_AREA, PREF_HOME_AREA_USE};
use super::{Hub, lock};
use crate::bot::Viewer;
use crate::engine::{Decision, GateMode};
use crate::id::BotId;
use crate::policy;

/// The longest site, place or plan on a card, in characters.
const MAX_CARD_TEXT: usize = 400;
/// The longest home area, in characters (as Settings allows).
const MAX_AREA: usize = 100;
/// How long a plan holds between one message and the next.
pub(super) const PLAN_LASTS: Duration = Duration::from_mins(30);

/// What a bot is told when it browses before showing a plan.
pub(super) const PLAN_FIRST: &str = "Not yet: before your first web visit in a task, make sure you \
     know what it needs (the place, dates, who it's for; ask the person one short question if \
     something is missing), then call plan_task with the site, the place and your plan.";

/// What a bot is told when it browses before planning, with task plans on.
pub(super) const TASK_FIRST: &str = "Not yet: plan this task first with start_task (the person sees \
     your plan on a card; one step is fine for a quick lookup), then go ahead.";

/// What a bot is told once the person pressed Stop on its plan.
pub(super) const PLAN_STOPPED: &str = "The person pressed Stop on your plan. Don't browse; ask \
     them in a line what they'd like instead, and stop.";

/// What `plan_task` tells a bot that shows the same plan again.
const PLAN_AGAIN: &str = "The person already sees this plan; don't call plan_task again for it. \
     Go ahead with it. If you can't (the browser isn't working), tell the person so in a line \
     and stop.";

/// What `plan_task` tells the bot once the card is up.
const PLAN_SHOWN: &str = "The person can see your plan. Go ahead now, as planned; don't wait for \
     an answer. If they write with changes, follow them.";

fn card_text(text: &str) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    one_line.chars().take(MAX_CARD_TEXT).collect()
}

impl Hub {
    /// The home's local time now (its zone), for the date line on every
    /// message ([`crate::prompt::date_line`]).
    pub(super) fn local_now(&self) -> chrono::NaiveDateTime {
        let now = self.schedule_now();
        let local = now + i64::from(self.config.zone.offset_at(now)) * 1000;
        chrono::DateTime::from_timestamp_millis(local)
            .map(|t| t.naive_utc())
            .unwrap_or_default()
    }

    /// Today's date, and to check the plan against it: a model plans
    /// "recent" from the year it was trained in unless told.
    fn date_check(&self) -> String {
        let now = self.schedule_now();
        let local = now + i64::from(self.config.zone.offset_at(now)) * 1000;
        let today = chrono::DateTime::from_timestamp_millis(local)
            .map(|t| t.naive_utc().format("%A, %B %-d, %Y").to_string())
            .unwrap_or_default();
        format!(
            "Today is {today}. If your plan names years or dates, check them against today \
             (\"recent\" or \"latest\" includes this year) and search with the right ones."
        )
    }

    /// Why `bot` may not browse yet, if it may not: a live browser call
    /// (`browses`, in `mode`), plans are on, it isn't a schedule's own
    /// run, and the person pressed Stop or no plan was shown.
    pub(super) async fn plan_first_refusal(
        &self,
        bot: &BotId,
        browses: bool,
        mode: GateMode,
    ) -> Option<Decision> {
        if !browses || mode != GateMode::Live || !self.config.plan_first {
            return None;
        }
        let runtimes = self.runtimes.lock().await;
        let runtime = runtimes.get(bot)?;
        if runtime.plan_stopped {
            return Some(Decision::Deny(PLAN_STOPPED.to_owned()));
        }
        if runtime.origin.entry == Entry::Schedule {
            return None;
        }
        // Task plans on: a task's plan is its card, so every task that
        // browses has one (an open task; a plan shown earlier isn't enough).
        if self.task_plans_on() {
            drop(runtimes);
            return if self.open_task_of(bot).is_some() {
                None
            } else {
                Some(Decision::Deny(TASK_FIRST.to_owned()))
            };
        }
        if runtime.plan_ok {
            return None;
        }
        Some(Decision::Deny(PLAN_FIRST.to_owned()))
    }

    /// `plan_task`: shows the person the plan, and lets the bot start.
    pub(super) async fn plan_task(
        self: &Arc<Self>,
        bot_id: &BotId,
        site: &str,
        place: &str,
        plan: &str,
    ) -> (bool, String) {
        // A line in the chat, not a card: the person sees where it's going
        // and what it will do, and can stop it or reply to change it.
        let site = card_text(site);
        let place = card_text(place);
        let plan = card_text(plan);
        let place = if place.is_empty() {
            String::new()
        } else {
            format!(" for {place}")
        };
        let plan = if plan.is_empty() {
            String::new()
        } else {
            format!(": {plan}")
        };
        let text = format!("Starting on {site}{place}{plan}");
        {
            let mut runtimes = self.runtimes.lock().await;
            let Some(runtime) = runtimes.get_mut(bot_id) else {
                return (false, "oxbot lost track of this bot.".to_owned());
            };
            if runtime.plan_stopped {
                return (false, PLAN_STOPPED.to_owned());
            }
            runtime.plan_ok = true;
            // The same plan again in this task (a bot going round in
            // circles): the chat has it already.
            if runtime.plan_shown.as_deref() == Some(text.as_str()) {
                return (true, PLAN_AGAIN.to_owned());
            }
            runtime.plan_shown = Some(text.clone());
        }
        if let Err(err) = self.record(bot_id, EventKind::Note { text }) {
            tracing::warn!(%err, "couldn't note the plan");
        }
        tracing::info!(bot = %bot_id, "showed its plan");
        (true, format!("{PLAN_SHOWN} {}", self.date_check()))
    }

    /// `save_home_area`: the owner's card, then the home's area.
    pub(super) async fn save_home_area_tool(
        &self,
        bot_id: &BotId,
        asker: &Viewer,
        area: &str,
    ) -> (bool, String) {
        let area = area.split_whitespace().collect::<Vec<_>>().join(" ");
        if area.is_empty() || area.chars().count() > MAX_AREA {
            return (
                false,
                format!(
                    "Not saved: the area should be a short place name, up to {MAX_AREA} characters."
                ),
            );
        }
        let owner = self.owner_person_id();
        if owner.is_none() || asker.id != owner {
            return (
                false,
                format!(
                    "Not saved: only the home's owner can set the home area. Use {area} for this \
                     task, and tell the person the owner can save it in Settings → Family."
                ),
            );
        }
        let Ok(bot) = self.bot(bot_id.as_str()) else {
            return (false, "oxbot lost track of this bot.".to_owned());
        };
        let ask = policy::Ask {
            answerer: owner,
            ..policy::Ask::new(
                ApprovalKind::HomeArea,
                "save the home area",
                area.clone(),
                "oxbot",
            )
        };
        let (outcome, id) = match self.confirm_card(&bot, &ask, None).await {
            Ok(answer) => answer,
            Err(err) => return (false, format!("Couldn't ask the person: {err}")),
        };
        let by_message = lock(&self.answered_by_message).remove(&id);
        match outcome {
            Outcome::Allowed | Outcome::AllowedAlways => {
                let saved = self
                    .store
                    .set_pref(PREF_HOME_AREA, &area)
                    .and_then(|()| self.store.set_pref(PREF_HOME_AREA_USE, "1"));
                if let Err(err) = saved {
                    return (false, format!("Couldn't save the home area: {err}"));
                }
                tracing::info!(bot = %bot_id, "saved the home area");
                let _ = self
                    .updates
                    .send(oxbot_protocol::ServerMsg::ProfilesChanged);
                (
                    true,
                    format!(
                        "Saved: the home area is {area}. Every bot gets it with each task from now on."
                    ),
                )
            }
            _ if by_message => (
                false,
                format!(
                    "Not saved: the person replied instead. Use {area} for this task and read their message."
                ),
            ),
            _ => (
                false,
                format!("Not saved: the person said no. Use {area} for this task only."),
            ),
        }
    }
}
