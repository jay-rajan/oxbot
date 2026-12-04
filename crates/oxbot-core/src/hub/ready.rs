//! Bots added from Explore's ready-made ones: which one each came from,
//! what Explore shows as added, and taking a ready-made bot's update.

use std::sync::PoisonError;

use oxbot_protocol::{ReadyAdded, ReadyBot};

use super::{Hub, HubError};
use crate::bot::{Bot, ReadyOrigin, is_home_lead};
use crate::id::BotId;
use crate::Viewer;

impl Hub {
    /// Explore's ready-made bots for `viewer`: each with the bots this home
    /// already added from it that they can see, and whether one of those
    /// may take its update. Bots from before oxbot kept track are matched
    /// first (see [`Hub::match_ready`]).
    #[must_use]
    pub fn ready_bots_for(&self, viewer: &Viewer) -> Vec<ReadyBot> {
        let mut ready = self.ready_bots();
        self.match_ready(&ready);
        self.split_all_instructions();
        let visible = self.visible_ids(viewer);
        let bots: Vec<Bot> = self
            .bots
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter(|b| b.ready.is_some() && visible.contains(b.id.as_str()))
            .cloned()
            .collect();
        for r in &mut ready {
            // Its instructions are oxbot's: never sent to the app.
            r.instructions.clear();
            r.added = bots
                .iter()
                .filter_map(|b| {
                    let origin = b.ready.as_ref().filter(|o| o.key == r.key)?;
                    Some(ReadyAdded {
                        bot: b.id.to_string(),
                        name: b.name.clone(),
                        // Its instructions are always the catalog's latest;
                        // only an older bot that kept its own copy is
                        // offered the update (which moves it over).
                        update: !b.own_instructions
                            && origin.version != r.version
                            && r.version != crate::catalog::OWN
                            && self.may_manage(b.id.as_str(), viewer),
                    })
                })
                .collect();
        }
        ready
    }

    /// Bots added before oxbot kept track of where they came from: one
    /// whose instructions are a ready-made bot's, word for word, came from
    /// that version of it; one with a ready-made bot's name and page came
    /// from an older version of it (so it's offered the update). The
    /// Assistants and the Home's lead bots never match.
    fn match_ready(&self, ready: &[ReadyBot]) {
        let untracked: Vec<Bot> = self
            .bots
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter(|b| b.ready.is_none() && !b.is_central() && !is_home_lead(b.id.as_str()))
            .cloned()
            .collect();
        for bot in untracked {
            let same_words = ready
                .iter()
                .find(|r| r.instructions.trim() == bot.instructions.trim());
            let origin = same_words
                .map(|r| ReadyOrigin { key: r.key.clone(), version: r.version.clone() })
                .or_else(|| {
                    ready
                        .iter()
                        .find(|r| r.name.eq_ignore_ascii_case(bot.name.trim()) && r.view.is_some() && r.view == bot.view)
                        .map(|r| ReadyOrigin { key: r.key.clone(), version: String::new() })
                });
            if let Some(origin) = origin {
                tracing::info!(bot = %bot.id, ready = %origin.key, "matched a bot to the ready-made one it came from");
                if let Err(err) = self.update_bot(&bot.id, |b| b.ready = Some(origin)) {
                    tracing::warn!(bot = %bot.id, %err, "couldn't note where a bot came from");
                }
            }
        }
    }

    /// Notes that bot `id` was just added from ready-made bot `key` (its
    /// current version). A key Explore doesn't have is ignored.
    ///
    /// # Errors
    /// The bot's file can't be written.
    pub fn set_ready_origin(&self, id: &BotId, key: &str) -> Result<(), HubError> {
        let Some(r) = self.ready_bots().into_iter().find(|r| r.key == key) else {
            return Ok(());
        };
        self.update_bot(id, |b| {
            b.ready = Some(ReadyOrigin { key: r.key, version: r.version });
            // Just made: its instructions are the family's own.
            b.own_instructions = true;
        })?;
        Ok(())
    }

    /// For a bot from Explore: its ready-made bot's instructions, from the
    /// catalog (`None` for other bots, or when the catalog no longer has
    /// it).
    pub(super) fn builtin_job(&self, bot: &Bot) -> Option<String> {
        let origin = bot.ready.as_ref()?;
        let r = self.ready_bots().into_iter().find(|r| r.key == origin.key)?;
        Some(r.instructions)
    }

    /// What the ready-made bot `bot` came from uses (`web`, `groceries`…);
    /// `None` for the family's own bots, or one the catalog no longer has.
    pub(super) fn ready_uses(&self, bot: &Bot) -> Option<Vec<String>> {
        let origin = bot.ready.as_ref()?;
        self.ready_bots().into_iter().find(|r| r.key == origin.key).map(|r| r.uses)
    }

    /// Whether `bot` may add to the family's grocery list: one from Explore
    /// that uses Groceries, or the family's own (not the Assistants or the
    /// Home's own bots, which have their own tools).
    pub(super) fn may_add_groceries(&self, bot: &Bot) -> bool {
        !bot.is_central()
            && !crate::bot::is_home_lead(bot.id.as_str())
            && self.ready_uses(bot).is_none_or(|uses| uses.iter().any(|u| u == "groceries"))
    }

    /// The catalog's house rules, every bot's base: ready-made bots and the
    /// family's own alike. Not the Assistant and the lead bots, which have
    /// their own (`None` for them, or before the catalog is read).
    pub(super) fn house_rules_for(&self, bot: &Bot) -> Option<String> {
        if bot.is_central() || crate::bot::is_home_lead(bot.id.as_str()) {
            return None;
        }
        crate::catalog::house_rules(&self.config.data_dir)
    }

    /// Everything that says what `bot` does: its ready-made bot's
    /// instructions (if it came from Explore) and its own.
    pub(super) fn job_text(&self, bot: &Bot) -> String {
        match self.builtin_job(bot) {
            Some(builtin) => format!("{builtin}\n\n{}", bot.instructions),
            None => bot.instructions.clone(),
        }
    }

    /// [`Hub::split_instructions`] for every bot from Explore that still
    /// keeps a copy: after the catalog is read, and when Explore opens.
    pub fn split_all_instructions(&self) {
        let ids: Vec<BotId> = self
            .bots
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter(|b| b.ready.is_some() && !b.own_instructions)
            .map(|b| b.id.clone())
            .collect();
        for id in ids {
            self.split_instructions(&id);
        }
    }

    /// Moves a bot added from Explore before its instructions were kept
    /// apart: its file held a copy of the ready-made bot's instructions,
    /// which now come from the catalog. Once, when the catalog has its
    /// ready-made bot: what it had is kept beside it
    /// (`instructions-before.md`, unless it was the catalog's text word for
    /// word), and its own instructions start empty.
    pub(super) fn split_instructions(&self, id: &BotId) {
        let Ok(bot) = self.bot(id.as_str()) else {
            return;
        };
        let Some(origin) = bot.ready.as_ref().filter(|_| !bot.own_instructions) else {
            return;
        };
        let Some(r) = self.ready_bots().into_iter().find(|r| r.key == origin.key) else {
            return;
        };
        let had = bot.instructions.trim();
        if !had.is_empty() && had != r.instructions.trim() {
            let path = bot.dir.join("instructions-before.md");
            if let Err(err) = std::fs::write(&path, had) {
                tracing::warn!(bot = %bot.id, %err, "couldn't keep its old instructions; left as they were");
                return;
            }
        }
        match self.update_bot(id, |b| {
            b.instructions.clear();
            b.own_instructions = true;
        }) {
            Ok(b) => {
                if let Err(err) = b.save_instructions() {
                    tracing::warn!(bot = %bot.id, %err, "couldn't clear its copied instructions");
                } else {
                    tracing::info!(bot = %bot.id, ready = %origin.key, "its instructions now come from Explore");
                }
            }
            Err(err) => tracing::warn!(bot = %bot.id, %err, "couldn't move its instructions over"),
        }
    }

    /// Gives bot `id` its ready-made bot's latest instructions and page,
    /// for `viewer`, who may manage it. Its name stays.
    ///
    /// # Errors
    /// They may not manage it, it wasn't added from a ready-made bot, that
    /// one is gone, it's working, or its files can't be written.
    pub async fn update_ready_bot(&self, id: &str, viewer: &Viewer) -> Result<(), HubError> {
        let bot = self.bot_to_manage(id, viewer)?;
        let Some(origin) = bot.ready.clone() else {
            return Err(HubError::NotAllowed(format!("{} wasn't added from Explore.", bot.name)));
        };
        let Some(r) = self.ready_bots().into_iter().find(|r| r.key == origin.key) else {
            return Err(HubError::NotAllowed(format!(
                "Explore no longer has the bot {} came from.",
                bot.name
            )));
        };
        self.split_instructions(&bot.id);
        if let Some(view) = r.view.as_deref() {
            self.set_bot_view(id, view, viewer).await?;
        }
        self.update_bot(&bot.id, |b| {
            b.ready = Some(ReadyOrigin { key: r.key, version: r.version });
        })?;
        tracing::info!(bot = %bot.id, ready = %origin.key, "updated from its ready-made bot");
        self.announce_bots().await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::HubConfig;
    use crate::store::Store;

    const TRIP: &str = "+++\nname = \"Trip Planner\"\nkind = \"Fun\"\nblurb = \"Plans trips.\"\nuses = [\"web\"]\n+++\n\n## What it does\n\n- Plans.\n\n## It asks first\n\n- Where\n\n## Instructions\n\nPlan the family's trip.\n";

    fn hub(dir: &std::path::Path) -> (Arc<Hub>, HubConfig) {
        let config = HubConfig::new(dir);
        let hub = Hub::new(vec![], Store::open_in_memory().unwrap(), config.clone());
        (hub, config)
    }

    #[tokio::test]
    async fn a_bot_from_explore_takes_its_job_from_the_catalog_and_never_shows_it() {
        let tmp = tempfile::tempdir().unwrap();
        let (hub, config) = hub(tmp.path());
        crate::catalog::keep(&config.data_dir, &[("trip-planner".into(), "v1".into(), TRIP.to_owned())]).unwrap();
        let jay = hub.home_computer_viewer("Jay");
        // One added before oxbot kept track, word for word: matched, and its
        // copy of the instructions moved over (nothing to keep: it was the
        // catalog's).
        let old = hub.create_bot("Our Trips", "Plan the family's trip.", None).await.unwrap();
        // One added before instructions were kept apart, with the family's
        // own change to its copy.
        let edited = hub.create_bot("Edited", "Plan the family's trip. We love beaches.", None).await.unwrap();
        hub.update_bot(&BotId::new(edited.id.clone()).unwrap(), |b| {
            b.ready = Some(ReadyOrigin { key: "trip-planner".into(), version: "v1".into() });
        })
        .unwrap();
        // One added from Explore now, with nothing of its own yet.
        let new = hub.create_bot("Summer", "", None).await.unwrap();
        hub.set_ready_origin(&BotId::new(new.id.clone()).unwrap(), "trip-planner").unwrap();

        let ready = hub.ready_bots_for(&jay);
        assert!(ready[0].instructions.is_empty(), "the catalog's instructions never reach the app");
        let mut added: Vec<_> = ready[0].added.iter().map(|a| (a.name.as_str(), a.update)).collect();
        added.sort_unstable();
        assert_eq!(added, [("Edited", false), ("Our Trips", false), ("Summer", false)]);
        for id in [&old.id, &edited.id, &new.id] {
            let bot = hub.bot(id).unwrap();
            assert!(bot.own_instructions && bot.instructions.is_empty(), "{id}: {bot:?}");
        }
        assert!(!hub.bot(&old.id).unwrap().dir.join("instructions-before.md").exists());
        let kept = std::fs::read_to_string(hub.bot(&edited.id).unwrap().dir.join("instructions-before.md")).unwrap();
        assert!(kept.contains("We love beaches."), "the family's change is kept beside it");
        // The app shows only the family's own.
        let infos = hub.bots().await.unwrap();
        let summer = infos.iter().find(|b| b.id == new.id).unwrap();
        assert!(summer.ready_made && summer.instructions.is_empty());

        // The catalog changes: no update to take, the bot just knows it.
        let newer = TRIP.replace("Plan the family's trip.", "Plan the trip; ask once.");
        crate::catalog::keep(&config.data_dir, &[("trip-planner".into(), "v2".into(), newer)]).unwrap();
        assert!(hub.ready_bots_for(&jay)[0].added.iter().all(|a| !a.update));
        let bot = hub.bot(&new.id).unwrap();
        assert_eq!(hub.builtin_job(&bot).as_deref(), Some("Plan the trip; ask once."));
        // The family adds their own on top.
        hub.set_instructions(&new.id, "We travel with a toddler.", &jay).await.unwrap();
        assert!(hub.job_text(&hub.bot(&new.id).unwrap()).contains("toddler"));
    }

    #[tokio::test]
    async fn every_bot_but_the_assistant_gets_the_house_rules() {
        let tmp = tempfile::tempdir().unwrap();
        let (hub, config) = hub(tmp.path());
        let rules = "+++\nname = \"House rules\"\n+++\n\n## Instructions\n\nSave what lasts with remember.\n";
        crate::catalog::keep(&config.data_dir, &[
            ("trip-planner".into(), "v1".into(), TRIP.to_owned()),
            (crate::catalog::HOUSE_RULES.into(), "r1".into(), rules.to_owned()),
        ])
        .unwrap();
        // Never a bot in Explore.
        assert!(hub.ready_bots().iter().all(|r| r.key != crate::catalog::HOUSE_RULES));
        let own = hub.create_bot("Chores", "Keep the chores list.", None).await.unwrap();
        let own = hub.bot(&own.id).unwrap();
        assert_eq!(hub.house_rules_for(&own).as_deref(), Some("Save what lasts with remember."));
        let mut assistant = own.clone();
        assistant.id = BotId::new("assistant").unwrap();
        assert!(assistant.is_central() && hub.house_rules_for(&assistant).is_none());
    }
}
