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
            r.added = bots
                .iter()
                .filter_map(|b| {
                    let origin = b.ready.as_ref().filter(|o| o.key == r.key)?;
                    Some(ReadyAdded {
                        bot: b.id.to_string(),
                        name: b.name.clone(),
                        update: origin.version != r.version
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
        })?;
        Ok(())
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
        self.set_instructions(id, &r.instructions, viewer).await?;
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
    async fn explore_shows_whats_added_and_offers_the_update() {
        let tmp = tempfile::tempdir().unwrap();
        let (hub, config) = hub(tmp.path());
        crate::catalog::keep(&config.data_dir, &[("trip-planner".into(), "v1".into(), TRIP.to_owned())]).unwrap();
        let jay = hub.home_computer_viewer("Jay");
        // One added before oxbot kept track, word for word: matched.
        let old = hub.create_bot("Our Trips", "Plan the family's trip.", None).await.unwrap();
        // One added from Explore now.
        let new = hub.create_bot("Summer", "Plan the family's trip.", None).await.unwrap();
        hub.set_ready_origin(&BotId::new(new.id.clone()).unwrap(), "trip-planner").unwrap();
        let ready = hub.ready_bots_for(&jay);
        let mut added: Vec<_> = ready[0].added.iter().map(|a| (a.name.as_str(), a.update)).collect();
        added.sort_unstable();
        assert_eq!(added, [("Our Trips", false), ("Summer", false)]);
        assert_eq!(hub.bot(&old.id).unwrap().ready.unwrap().version, "v1", "kept in its file");

        // The repo changes: both are offered the update; taking it keeps the name.
        let newer = TRIP.replace("Plan the family's trip.", "Plan the trip; ask once.");
        crate::catalog::keep(&config.data_dir, &[("trip-planner".into(), "v2".into(), newer)]).unwrap();
        assert!(hub.ready_bots_for(&jay)[0].added.iter().all(|a| a.update));
        hub.update_ready_bot(&new.id, &jay).await.unwrap();
        let bot = hub.bot(&new.id).unwrap();
        assert_eq!((bot.name.as_str(), bot.instructions.trim()), ("Summer", "Plan the trip; ask once."));
        let after = hub.ready_bots_for(&jay);
        assert!(after[0].added.iter().any(|a| a.name == "Summer" && !a.update));
        assert!(after[0].added.iter().any(|a| a.name == "Our Trips" && a.update));
    }
}
