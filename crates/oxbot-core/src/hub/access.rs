//! Who may use what: the bot list as each viewer sees it, and making,
//! renaming, hiding and deleting bots.

use std::collections::{HashMap, HashSet};
use std::sync::PoisonError;

use oxbot_protocol::{BotEvent, BotInfo, BrowserState, ServerMsg};

use super::{Hub, HubError, MAX_NAME, lock};
use crate::bot::{Bot, Sharing, Viewer};
use crate::store::Store;

/// The most people one bot may be shared with, besides its maker.
pub const MAX_MEMBERS: usize = 20;

/// What anyone but the owner hears when they ask for a private bot.
pub const PRIVATE_IS_OWNERS: &str = "Only the home's administrators can have private bots. \
     Bots you make are shared with everyone in the home.";

/// The longest a bot's instructions may be, in characters.
pub const MAX_INSTRUCTIONS: usize = 8_000;

/// `bots` with the people each is shared with, from the database.
pub(super) fn with_members(mut bots: Vec<Bot>, store: &Store) -> Vec<Bot> {
    match store.bot_members() {
        Ok(mut all) => {
            for bot in &mut bots {
                bot.members = all.remove(&bot.id).unwrap_or_default();
            }
        }
        // Nobody picked rather than the wrong people: such bots are just
        // their maker's until it reads.
        Err(err) => tracing::warn!(%err, "couldn't read who bots are shared with"),
    }
    bots
}
use crate::id::{BotId, PersonId};
use crate::store::{HistoryPage, Replay, now_ms};

/// Who made `bot`, by name as it is now: its owner's name, else the name
/// it was made with.
pub(super) fn maker_name(bot: &Bot, names: &HashMap<PersonId, String>) -> Option<String> {
    bot.owner
        .as_ref()
        .and_then(|o| names.get(o).cloned())
        .or_else(|| bot.created_by.clone())
}

impl Hub {
    /// A person's Assistant as its engine runs it: with the home computer's Assistant's
    /// name and instructions.
    pub(super) fn as_assistant(&self, bot: &Bot) -> Bot {
        let mut bot = bot.clone();
        if !bot.is_main_assistant()
            && bot.is_central()
            && let Some(main) = self
                .bots
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&BotId::new(crate::bot::DEFAULT_BOT).unwrap_or_else(|_| unreachable!()))
        {
            bot.instructions.clone_from(&main.instructions);
            bot.name.clone_from(&main.name);
        }
        bot
    }

    /// Every bot, with whether it's busy, its latest event number and the
    /// browser's state.
    ///
    /// # Errors
    /// Fails if the database fails.
    pub async fn bots(&self) -> Result<Vec<BotInfo>, HubError> {
        let list: Vec<Bot> = self
            .bots
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect();
        let busy: HashSet<BotId> = self
            .runtimes
            .lock()
            .await
            .iter()
            .filter(|(_, r)| r.busy)
            .map(|(id, _)| id.clone())
            .collect();
        let seqs = self.seqs.for_bots(&self.store, list.iter().map(|b| &b.id));
        let names = self.person_names();
        list.into_iter()
            .map(|b| {
                let seq = seqs.get(&b.id).copied().unwrap_or_default();
                let mut info = BotInfo::default();
                self.fill_engine(&b, &mut info);
                info.browser_hidden = b.browser_hidden;
                info.long_context = b.loop_settings.long_context;
                info.lead = b.lead;
                info.helper_of = b.helper_of.as_ref().map(ToString::to_string);
                let page = self.store.bot_page(b.id.as_str()).ok().flatten();
                info.view = shown_view(b.view.as_deref(), page.as_ref());
                info.page_kind = page.map(|p| format!("{} · {}", p.kind, p.layout));
                info.ready_made = b.ready.is_some();
                // A copy of Explore's instructions not yet moved over is
                // oxbot's, not the family's: never sent.
                let instructions = if b.ready.is_some() && !b.own_instructions {
                    String::new()
                } else {
                    b.instructions.clone()
                };
                Ok(BotInfo {
                    busy: busy.contains(&b.id),
                    last_seq: seq.last,
                    last_reply_seq: seq.last_reply,
                    central: b.is_central(),
                    browser_state: self
                        .browser_owner_of(&b)
                        .map_or(BrowserState::Off, |owner| self.owner_state(&owner)),
                    created_by: maker_name(&b, &names),
                    private: b.private,
                    sharing: b.effective_sharing(),
                    members: b
                        .member_ids()
                        .iter()
                        .filter_map(|id| crate::id::PersonId::new(id).ok())
                        .filter_map(|id| names.get(&id).cloned())
                        .collect(),
                    member_ids: b.member_ids(),
                    owner: b.owner.as_ref().map(ToString::to_string),
                    id: b.id.to_string(),
                    name: b.name,
                    instructions,
                    ..info
                })
            })
            .collect()
    }

    /// The ids of the bots `viewer` may open, without building the list.
    #[must_use]
    pub fn visible_ids(&self, viewer: &Viewer) -> HashSet<String> {
        let viewer = &*self.resolve(viewer);
        self.bots
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter(|b| self.opens(b, viewer))
            .map(|b| b.id.to_string())
            .collect()
    }

    /// Whether `viewer` (already resolved) may open `bot`: as
    /// [`Bot::visible_to`] says, and the home computer's Assistant only on the home computer or
    /// for the home computer's person. Everyone else talks to their own Assistant.
    pub(super) fn opens(&self, bot: &Bot, viewer: &Viewer) -> bool {
        bot.visible_to(viewer) && (!bot.is_main_assistant() || self.is_home_computer_side(viewer))
    }

    /// Whether `viewer` is the home computer or the home computer's person (by id).
    pub(super) fn is_home_computer_side(&self, viewer: &Viewer) -> bool {
        viewer.home_computer
            || viewer
                .id
                .as_ref()
                .is_some_and(|id| self.owner_person_id().as_ref() == Some(id))
    }

    /// Every bot as `viewer` gets it: a private bot they can't open is
    /// listed (name, maker, lock) with nothing of what it's doing, and each
    /// says whether they may manage it.
    ///
    /// # Errors
    /// Fails if the database fails.
    pub async fn bots_for(&self, viewer: &Viewer) -> Result<Vec<BotInfo>, HubError> {
        let viewer = self.resolve(viewer).into_owned();
        Ok(viewer.redact(self.bots().await?))
    }

    /// The bot `id`, if `viewer` may see it. A bot they can't see answers
    /// as if it didn't exist.
    ///
    /// # Errors
    /// [`HubError::UnknownBot`] if there's no such bot or it's hidden.
    pub fn bot_for(&self, id: &str, viewer: &Viewer) -> Result<Bot, HubError> {
        let viewer = &*self.resolve(viewer);
        self.bot(id)
            .ok()
            .filter(|b| self.opens(b, viewer))
            .ok_or_else(|| HubError::UnknownBot(id.to_owned()))
    }

    /// The bot `id`, if `viewer` may change it.
    pub(super) fn bot_to_manage(&self, id: &str, viewer: &Viewer) -> Result<Bot, HubError> {
        let bot = self.bot_for(id, viewer)?;
        if !bot.manageable_by(viewer) {
            return Err(HubError::NotAllowed(
                match maker_name(&bot, &self.person_names()) {
                    Some(who) => format!("Only {who} or the owner can change {}.", bot.name),
                    None => format!("Only the owner can change {}.", bot.name),
                },
            ));
        }
        Ok(bot)
    }

    /// Gives a bot just made from a ready-made one its page (see
    /// [`Bot::view`]); `viewer` must be able to change it.
    ///
    /// # Errors
    /// The bot is gone or theirs to change only by someone else, or its
    /// file can't be written.
    pub async fn set_bot_view(&self, id: &str, view: &str, viewer: &Viewer) -> Result<(), HubError> {
        let bot = self.bot_to_manage(id, viewer)?;
        let view = view.trim();
        let view = (!view.is_empty()).then(|| view.chars().take(24).collect::<String>());
        self.update_bot(&bot.id, |b| b.view = view)?;
        self.announce_bots().await;
        Ok(())
    }

    /// A bot's page as it wrote it (`None` until it has), if `viewer` may
    /// see the bot. At most 256 KB is read.
    ///
    /// # Errors
    /// [`HubError::UnknownBot`] if they can't see it.
    pub fn bot_view(&self, id: &str, viewer: &Viewer) -> Result<Option<String>, HubError> {
        use std::io::Read as _;
        let bot = self.bot_for(id, viewer)?;
        if bot.view.is_none() {
            return Ok(None);
        }
        // Kept as rows: built from them (a page file left from before is
        // no longer read). A reader page still in its file moves now.
        self.import_page(&bot);
        let today = self.local_now().format("%Y-%m-%d").to_string();
        if let Ok(Some(page)) = crate::bot_pages::page_json(&self.store, bot.id.as_str(), &today) {
            return Ok(Some(serde_json::to_string_pretty(&page).unwrap_or_default()));
        }
        for path in [bot.view_data_file(), bot.view_file()] {
            let Ok(file) = std::fs::File::open(&path) else {
                continue;
            };
            let mut text = String::new();
            let _ = file.take(256 * 1024).read_to_string(&mut text);
            if text.trim().is_empty() {
                continue;
            }
            // A data page that doesn't read (a slip, or half written mid-turn)
            // shows mended, else as it last read well: never stuck.
            return Ok(Some(match crate::view::read(&text) {
                crate::view::Read::Good(text) => {
                    keep_good(&path, &text);
                    text
                }
                crate::view::Read::Mended(text) => text,
                crate::view::Read::Broken(_) => std::fs::read_to_string(good_copy(&path)).unwrap_or(text),
            }));
        }
        Ok(None)
    }

    /// Ticks, unticks or clears items on a bot's page (its `view.json`),
    /// for anyone who can see the bot, and returns the page as it is now.
    /// The bot reads the file before it rewrites it, so it keeps these.
    ///
    /// # Errors
    /// [`HubError::UnknownBot`] if they can't see it; [`HubError::NotAllowed`]
    /// if the page isn't data (a Markdown page has nothing to tick).
    pub fn edit_bot_view(
        &self,
        id: &str,
        edit: &oxbot_protocol::ViewEdit,
        viewer: &Viewer,
    ) -> Result<Option<String>, HubError> {
        let bot = self.bot_for(id, viewer)?;
        // Kept as rows: the edit goes to them.
        if let Some(kind) = self.page_kind(&bot.id) {
            if kind == "list" {
                self.edit_lists(&bot.id, edit)?;
            } else if kind == "log" {
                self.edit_log(&bot.id, edit)?;
            } else if kind == "plan" {
                self.edit_plan(&bot.id, edit)?;
            } else {
                self.edit_documents(&bot.id, edit)?;
            }
            let _ = self.updates.send(ServerMsg::BotViewChanged { bot: id.to_owned() });
            drop(bot);
            return self.bot_view(id, viewer);
        }
        let path = bot.view_data_file();
        let mut page: serde_json::Value = match std::fs::read_to_string(&path) {
            Ok(text) => serde_json::from_str(&text)
                .map_err(|_| HubError::NotAllowed("The page is being rewritten; try again in a moment.".into()))?,
            // No page yet: the first item added by hand starts one, in the
            // layout the bot's instructions name.
            Err(_)
                if matches!(
                    edit,
                    oxbot_protocol::ViewEdit::Add { .. } | oxbot_protocol::ViewEdit::AddStep { .. }
                ) =>
            {
                let layout = crate::catalog::layout_named(&self.job_text(&bot)).unwrap_or("checklist");
                crate::view::starter(layout, bot.view.as_deref().unwrap_or("List"))
            }
            Err(_) => return Err(HubError::NotAllowed("This page has nothing to tick yet.".into())),
        };
        crate::view::apply(&mut page, edit);
        let text = serde_json::to_string_pretty(&page)
            .map_err(|e| HubError::NotAllowed(e.to_string()))?;
        std::fs::write(&path, &text).map_err(|e| HubError::NotAllowed(format!("Couldn't save the page: {e}")))?;
        // Every other device showing it picks up the tick.
        let _ = self.updates.send(ServerMsg::BotViewChanged { bot: id.to_owned() });
        drop(bot);
        self.bot_view(id, viewer)
    }

    /// Applies `change` to bot `id` as it is now and saves it, all under the
    /// bots lock, so two changes (a rename and a privacy change) can't
    /// overwrite each other.
    pub(super) fn update_bot(
        &self,
        id: &BotId,
        change: impl FnOnce(&mut Bot),
    ) -> Result<Bot, HubError> {
        let mut bots = self.bots.write().unwrap_or_else(PoisonError::into_inner);
        let mut bot = bots
            .get(id)
            .cloned()
            .ok_or_else(|| HubError::UnknownBot(id.to_string()))?;
        change(&mut bot);
        bot.save()?;
        bots.insert(id.clone(), bot.clone());
        Ok(bot)
    }

    /// Makes a bot private (only its owner and the home computer see it, and it
    /// uses its owner's own browser) or shared with everyone again. A bot
    /// nobody owns becomes `viewer`'s when it goes private.
    ///
    /// # Errors
    /// Fails if `viewer` may not change it, it's an Assistant, it's working, or
    /// its file can't be written.
    pub async fn set_private(
        &self,
        id: &str,
        private: bool,
        viewer: &Viewer,
    ) -> Result<(), HubError> {
        let sharing = if private {
            Sharing::Me
        } else {
            Sharing::Everyone
        };
        self.set_sharing(id, sharing, &[], viewer).await
    }

    /// Chooses who a bot is shared with: everyone in the home, just its
    /// owner, or its owner and `people`. Only the owner of the home
    /// computer may choose anything but everyone, and only for their own
    /// bots (by name, exactly; at most
    /// [`MAX_MEMBERS`]). Shared with anyone but everyone, it uses its
    /// owner's own browser and their sign-ins. A bot nobody owns becomes
    /// `viewer`'s when it stops being everyone's.
    ///
    /// # Errors
    /// Fails if `viewer` may not change it, it's an Assistant, a name isn't
    /// someone oxbot knows, nobody is picked, it's working, or its file
    /// can't be written.
    pub async fn set_sharing(
        &self,
        id: &str,
        sharing: Sharing,
        people: &[String],
        viewer: &Viewer,
    ) -> Result<(), HubError> {
        let viewer = &*self.resolve(viewer);
        let bot = self.bot_to_manage(id, viewer)?;
        if bot.is_central() {
            return Err(HubError::NotAllowed(
                "The Assistant is shared by everyone.".to_owned(),
            ));
        }
        if sharing != Sharing::Everyone && bot.owner.is_none() && viewer.id.is_none() {
            return Err(HubError::NotAllowed(
                "A private bot needs to know whose it is.".to_owned(),
            ));
        }
        let owner = bot.owner.clone().or_else(|| viewer.id.clone());
        // Only administrators may have private bots, and only their own.
        if sharing != Sharing::Everyone && !self.may_keep_private(owner.as_ref()) {
            return Err(HubError::NotAllowed(if self.resolve(viewer).admin {
                match maker_name(&bot, &self.person_names()) {
                    Some(who) => format!(
                        "Only your own bots can be private. {} is {who}'s, so it stays shared with everyone in the home.",
                        bot.name
                    ),
                    None => format!(
                        "Only your own bots can be private. {} stays shared with everyone in the home.",
                        bot.name
                    ),
                }
            } else {
                PRIVATE_IS_OWNERS.to_owned()
            }));
        }
        let members = if sharing == Sharing::People {
            self.picked_people(people, owner.as_ref())?
        } else {
            Vec::new()
        };
        if bot.effective_sharing() == sharing && bot.members == members {
            return Ok(());
        }
        // Held until its session is stopped, so a waiting message can't start
        // it with the old browser.
        self.claim(&bot.id).await?;
        let browser_changes = bot.private != (sharing != Sharing::Everyone);
        let changed = self
            .store
            .set_bot_members(&bot.id, &members)
            .map_err(HubError::from)
            .and_then(|()| {
                self.update_bot(&bot.id, |b| {
                    if sharing != Sharing::Everyone && b.owner.is_none() {
                        b.owner.clone_from(&viewer.id);
                        b.created_by = Some(viewer.name.clone());
                    }
                    b.set_sharing(sharing, members.clone());
                })
            });
        if changed.is_ok() {
            tracing::info!(bot = %bot.id, ?sharing, people = members.len(), "changed who can see it");
            // Its session was started with the other browser: start it again next time.
            if browser_changes {
                self.stop_session(&bot.id).await;
            }
        }
        lock(&self.starting).remove(&bot.id);
        changed?;
        self.announce_bots().await;
        Ok(())
    }

    /// The people picked to share a bot with, by their exact names: known
    /// people only, never its owner (who always may), each once.
    fn picked_people(
        &self,
        names: &[String],
        owner: Option<&PersonId>,
    ) -> Result<Vec<PersonId>, HubError> {
        let mut picked = Vec::new();
        for name in names.iter().map(|n| n.trim()).filter(|n| !n.is_empty()) {
            let person = self.store.person_by_name(name)?.ok_or_else(|| {
                HubError::NotAllowed(format!("oxbot doesn't know anyone called {name}."))
            })?;
            if Some(&person.id) != owner && !picked.contains(&person.id) {
                picked.push(person.id);
            }
        }
        if picked.is_empty() {
            return Err(HubError::NotAllowed(
                "Pick at least one person to share it with, or choose Just me.".to_owned(),
            ));
        }
        if picked.len() > MAX_MEMBERS {
            return Err(HubError::NotAllowed(format!(
                "A bot can be shared with at most {MAX_MEMBERS} people."
            )));
        }
        Ok(picked)
    }

    /// Gives a bot a new name.
    ///
    /// # Errors
    /// Fails if `viewer` may not change it, it's an Assistant, the name is empty,
    /// too long, on more than one line or taken, or its file can't be
    /// written.
    pub async fn rename_bot(&self, id: &str, name: &str, viewer: &Viewer) -> Result<(), HubError> {
        let viewer = &*self.resolve(viewer);
        let bot = self.bot_to_manage(id, viewer)?;
        if bot.is_central() {
            return Err(HubError::NotAllowed(
                "The Assistant keeps its name.".to_owned(),
            ));
        }
        let name = name.trim();
        if name.is_empty() {
            return Err(HubError::NotAllowed("A bot needs a name.".to_owned()));
        }
        if name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
            return Err(HubError::NotAllowed(format!(
                "A bot's name is one line of at most {MAX_NAME} characters."
            )));
        }
        let taken = self
            .bots
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .any(|b| b.id != bot.id && b.name.eq_ignore_ascii_case(name))
            || name.eq_ignore_ascii_case(crate::bot::CENTRAL_NAME);
        if taken {
            return Err(HubError::NotAllowed(format!(
                "There's already a bot called {name}."
            )));
        }
        self.update_bot(&bot.id, |b| name.clone_into(&mut b.name))?;
        self.announce_bots().await;
        Ok(())
    }

    /// Changes what a bot is for: writes its instructions and stops its
    /// session, so the next message starts the AI fresh with them (the
    /// chat stays).
    ///
    /// # Errors
    /// Fails if `viewer` may not change it, it's the Assistant, the text is
    /// longer than [`MAX_INSTRUCTIONS`], it's working, or the file can't be
    /// written.
    pub async fn set_instructions(
        &self,
        id: &str,
        instructions: &str,
        viewer: &Viewer,
    ) -> Result<(), HubError> {
        let viewer = &*self.resolve(viewer);
        let bot = self.bot_to_manage(id, viewer)?;
        if bot.is_central() {
            return Err(HubError::NotAllowed(
                "The Assistant's instructions are built in.".to_owned(),
            ));
        }
        let instructions = instructions.trim();
        if instructions.chars().count() > MAX_INSTRUCTIONS {
            return Err(HubError::NotAllowed(format!(
                "A bot's instructions are at most {MAX_INSTRUCTIONS} characters."
            )));
        }
        if bot.instructions.trim() == instructions {
            return Ok(());
        }
        // Held until its session is stopped, so a waiting message can't
        // start it with the old instructions.
        self.claim(&bot.id).await?;
        let changed = {
            let mut bots = self.bots.write().unwrap_or_else(PoisonError::into_inner);
            match bots.get(&bot.id).cloned() {
                None => Err(HubError::UnknownBot(bot.id.to_string())),
                Some(mut b) => {
                    instructions.clone_into(&mut b.instructions);
                    b.save_instructions().map_err(HubError::from).map(|()| {
                        bots.insert(bot.id.clone(), b);
                    })
                }
            }
        };
        if changed.is_ok() {
            tracing::info!(bot = %bot.id, "changed what it's for");
            self.stop_session(&bot.id).await;
        }
        lock(&self.starting).remove(&bot.id);
        changed?;
        self.announce_bots().await;
        Ok(())
    }

    /// Deletes a bot: stops it, saves its history as `history.jsonl` (and
    /// its reports as `reports.jsonl`) in its folder, forgets them, and
    /// moves the folder to oxbot's trash.
    ///
    /// # Errors
    /// Fails if `viewer` may not change it, it's an Assistant, it's working, or
    /// its history or folder can't be saved or moved.
    pub async fn delete_bot(&self, id: &str, viewer: &Viewer) -> Result<(), HubError> {
        let viewer = &*self.resolve(viewer);
        let bot = self.bot_to_manage(id, viewer)?;
        if bot.is_central() {
            return Err(HubError::NotAllowed(
                "The Assistant can't be deleted.".to_owned(),
            ));
        }
        // No message may start it while it's being deleted.
        self.claim(&bot.id).await?;
        let result = self.delete_claimed(&bot, viewer).await;
        lock(&self.starting).remove(&bot.id);
        let filed_by = result?;
        self.announce_bots().await;
        // Whoever had it in a section gets their sections without it.
        for person in &filed_by {
            self.announce_sections(person);
        }
        Ok(())
    }

    /// Deletes a claimed bot; returns the people who had it in a section.
    async fn delete_claimed(&self, bot: &Bot, viewer: &Viewer) -> Result<Vec<PersonId>, HubError> {
        self.deny_open_approvals(&bot.id);
        self.cancel_sign_ins(&bot.id);
        self.stop_session(&bot.id).await;
        self.forget_scheduled_run(&bot.id);
        // The trash keeps the whole bot, history included.
        let history: String = self
            .store
            .history(&bot.id, 0)?
            .iter()
            .filter_map(|e| serde_json::to_string(e).ok())
            .map(|line| line + "\n")
            .collect();
        let path = bot.dir.join("history.jsonl");
        std::fs::write(&path, history).map_err(|source| crate::bot::BotError::Io {
            path: path.clone(),
            source,
        })?;
        // Its reports too, as the bot wrote them.
        let reports: String = self
            .store
            .all_reports(&bot.id)?
            .iter()
            .map(|r| {
                serde_json::json!({
                    "id": r.id,
                    "created_ms": r.created_ms,
                    "question": r.question,
                    "title": r.title,
                    "summary": r.summary,
                    "markdown": r.markdown,
                    "sources": r.sources,
                })
                .to_string()
                    + "\n"
            })
            .collect();
        if !reports.is_empty() {
            let path = bot.dir.join("reports.jsonl");
            std::fs::write(&path, reports).map_err(|source| crate::bot::BotError::Io {
                path: path.clone(),
                source,
            })?;
        }
        // Out of the list before its history goes, so a card answered late
        // (deleting said no to it) finds no bot and records nothing.
        let listed = self
            .bots
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&bot.id);
        let put_back = || {
            if let Some(listed) = listed.clone() {
                self.bots
                    .write()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert(bot.id.clone(), listed);
            }
        };
        // Forget it in the database first: if that fails, nothing has moved
        // and its id can't be reused with old history behind it.
        let filed_by = match self.store.delete_bot(&bot.id) {
            Ok(filed_by) => filed_by,
            Err(err) => {
                put_back();
                return Err(err.into());
            }
        };
        // A new bot can get the same id: it starts from 0.
        self.seqs.remove(&bot.id);
        let trash = self
            .config
            .bots_dir
            .parent()
            .map_or_else(
                || self.config.bots_dir.join(".."),
                std::path::Path::to_path_buf,
            )
            .join("trash");
        if let Err(err) = bot.move_to(&trash, now_ms()) {
            put_back();
            return Err(err.into());
        }
        let by = viewer
            .id
            .as_ref()
            .map_or_else(|| "the home computer".to_owned(), ToString::to_string);
        tracing::info!(bot = %bot.id, by, "deleted a bot; its folder is in the trash");
        Ok(filed_by)
    }

    pub(super) async fn announce_bots(&self) {
        if let Ok(bots) = self.bots().await {
            let _ = self.updates.send(ServerMsg::Bots { bots });
        }
    }

    /// A bot's stored events after `since`.
    ///
    /// # Errors
    /// Fails if the bot doesn't exist or the database fails.
    pub fn history(&self, bot: &str, since: u64) -> Result<Vec<BotEvent>, HubError> {
        let bot = self.bot(bot)?;
        Ok(self.store.history(&bot.id, since)?)
    }

    /// Like [`Hub::history`], for a bot `viewer` may see.
    ///
    /// # Errors
    /// Fails if the bot doesn't exist, is hidden, or the database fails.
    pub fn history_for(
        &self,
        bot: &str,
        since: u64,
        viewer: &Viewer,
    ) -> Result<Vec<BotEvent>, HubError> {
        let bot = self.bot_for(bot, viewer)?;
        Ok(self.store.history(&bot.id, since)?)
    }

    /// A page of a bot `viewer` may see: at most `limit` events just before
    /// event `before`, or its latest with `None`.
    ///
    /// # Errors
    /// Fails if the bot doesn't exist, is hidden, or the database fails.
    pub fn history_page_for(
        &self,
        bot: &str,
        before: Option<u64>,
        limit: usize,
        viewer: &Viewer,
    ) -> Result<HistoryPage, HubError> {
        let bot = self.bot_for(bot, viewer)?;
        Ok(self.store.history_page(&bot.id, before, limit)?)
    }

    /// What a client that has a bot's events up to `since` needs to catch
    /// up, for a bot `viewer` may see: the rest, if there are at most
    /// `limit`, or else the latest page (see [`crate::Store::replay`]).
    ///
    /// # Errors
    /// Fails if the bot doesn't exist, is hidden, or the database fails.
    pub fn replay_for(
        &self,
        bot: &str,
        since: u64,
        limit: usize,
        viewer: &Viewer,
    ) -> Result<Replay, HubError> {
        let bot = self.bot_for(bot, viewer)?;
        Ok(self.store.replay(&bot.id, since, limit)?)
    }

    /// Creates a bot, picking its id from `name`, and tells every client.
    /// `created_by` names its maker (made a person if new, see
    /// [`Hub::person_named`]). For `oxbot chat` and tests: connections use
    /// [`Hub::create_bot_as`].
    ///
    /// # Errors
    /// Fails if its files can't be written.
    pub async fn create_bot(
        &self,
        name: &str,
        instructions: &str,
        created_by: Option<&str>,
    ) -> Result<BotInfo, HubError> {
        self.create_bot_with(name, instructions, created_by, false)
            .await
    }

    /// Like [`Hub::create_bot`]; a `private` bot is seen only by its
    /// creator, who must be the owner (anyone else's is shared).
    ///
    /// # Errors
    /// Fails if its files can't be written.
    pub async fn create_bot_with(
        &self,
        name: &str,
        instructions: &str,
        created_by: Option<&str>,
        private: bool,
    ) -> Result<BotInfo, HubError> {
        let (maker, new) = match created_by.map(str::trim).filter(|c| !c.is_empty()) {
            Some(name) => {
                let (person, new) = self.person_named_quietly(name)?;
                (Some(Viewer::person(person.id, person.name, false)), new)
            }
            None => (None, false),
        };
        let made = self
            .create_bot_as(name, instructions, maker.as_ref(), private)
            .await;
        // After the new bot list, as before people were told about.
        if new {
            self.announce_people();
        }
        made
    }

    /// Creates a bot owned by `maker` (a viewer with a person id; `None`
    /// for nobody). Only the owner's bot can be `private`: anyone else's
    /// is shared with everyone (the returned bot says which).
    ///
    /// # Errors
    /// Fails if its files can't be written.
    pub async fn create_bot_as(
        &self,
        name: &str,
        instructions: &str,
        maker: Option<&Viewer>,
        private: bool,
    ) -> Result<BotInfo, HubError> {
        // One line, at most MAX_NAME characters.
        let name: String = name
            .split(char::is_control)
            .flat_map(str::split_whitespace)
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(MAX_NAME)
            .collect();
        let name = if name.is_empty() {
            "New bot".to_owned()
        } else {
            name
        };
        let id = {
            let bots = self.bots.read().unwrap_or_else(PoisonError::into_inner);
            BotId::from_name(&name, |id| {
                bots.contains_key(id) || self.config.bots_dir.join(id.as_str()).exists()
            })
        };
        let owner = maker.and_then(|m| m.id.as_ref());
        let created_by = maker
            .filter(|m| m.id.is_some())
            .map(|m| m.name.as_str())
            .filter(|n| !n.is_empty());
        let mut bot = Bot::create_owned(
            &self.config.bots_dir,
            id.clone(),
            &name,
            instructions.trim(),
            owner,
            created_by,
        )?;
        // Only the owner may have private bots: anyone else's is shared
        // with everyone in the home.
        if private && self.may_keep_private(owner) {
            bot.set_sharing(Sharing::Me, Vec::new());
            bot.save()?;
        }
        self.bots
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(bot.id.clone(), bot);
        self.announce_bots().await;
        self.bots()
            .await?
            .into_iter()
            .find(|b| b.id == id.as_str())
            .ok_or_else(|| HubError::UnknownBot(id.to_string()))
    }
}

/// Where a page's last good version is kept: beside it, hidden.
pub(super) fn good_copy(page: &std::path::Path) -> std::path::PathBuf {
    let name = page.file_name().and_then(|n| n.to_str()).unwrap_or("view.json");
    page.with_file_name(format!(".{name}.good"))
}

/// Keeps `text` as the page's last good version (when it changed).
pub(super) fn keep_good(page: &std::path::Path, text: &str) {
    let copy = good_copy(page);
    if std::fs::read_to_string(&copy).ok().as_deref() != Some(text) {
        let _ = std::fs::write(copy, text);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::*;
    use crate::HubConfig;
    use crate::hub::answers;
    use crate::id::PersonId;
    use crate::store::Store;
    use oxbot_protocol::{Approval, ApprovalKind, SignInRequest};

    /// Jay (the home computer's person) has a bot, Garden; Sam and Ann are people.
    async fn hub(
        db: &std::path::Path,
        dir: &std::path::Path,
    ) -> (Arc<Hub>, Viewer, Viewer, Viewer) {
        let hub = Hub::new(
            crate::bot::load_all(dir).unwrap_or_default(),
            Store::open(db).unwrap(),
            HubConfig::new(dir),
        );
        let jay = hub.owner_person("Jay").unwrap();
        let sam = hub.person_named("Sam").unwrap();
        let ann = hub.person_named("Ann").unwrap();
        if hub.bot("garden").is_err() {
            let maker = Viewer::person(jay.id.clone(), "Jay", false);
            hub.create_bot_as("Garden", "", Some(&maker), false)
                .await
                .unwrap();
        }
        (
            hub,
            Viewer::person(jay.id, "Jay", false),
            Viewer::person(sam.id, "Sam", false),
            Viewer::person(ann.id, "Ann", false),
        )
    }

    fn listed<'a>(list: &'a [BotInfo], id: &str) -> &'a BotInfo {
        list.iter().find(|b| b.id == id).unwrap()
    }

    #[tokio::test]
    async fn picked_people_use_a_bot_and_only_its_maker_and_the_owner_change_it() {
        let tmp = tempfile::tempdir().unwrap();
        let (hub, jay, sam, ann) = hub(&tmp.path().join("oxbot.db"), tmp.path()).await;
        hub.set_sharing("garden", Sharing::People, &["Sam".into()], &jay)
            .await
            .unwrap();
        let bot = hub.bot("garden").unwrap();
        assert_eq!(
            (bot.effective_sharing(), bot.private),
            (Sharing::People, true)
        );
        assert_eq!(
            bot.browser_owner(),
            bot.owner.clone().map(crate::id::BrowserOwner::Person),
            "the maker's sign-ins"
        );

        // Sam sees it, its chat, and may give it tasks (here no AI model is
        // set up, so it says that, not that it's hidden).
        assert!(hub.bot_for("garden", &sam).is_ok());
        assert!(hub.history_for("garden", 0, &sam).is_ok());
        assert!(matches!(
            hub.may_send("garden", &sam),
            Err(HubError::EngineNotReady(_))
        ));
        assert!(hub.visible_ids(&sam).contains("garden"));
        let for_sam = hub.bots_for(&sam).await.unwrap();
        let g = listed(&for_sam, "garden");
        assert!(!g.locked && g.can_task && !g.can_manage);
        assert_eq!(
            (g.sharing, g.members.as_slice()),
            (Sharing::People, &["Sam".to_owned()][..])
        );
        // ... but never changes it.
        assert!(hub.rename_bot("garden", "Mine", &sam).await.is_err());
        assert!(
            hub.set_sharing("garden", Sharing::Everyone, &[], &sam)
                .await
                .is_err()
        );
        assert!(hub.delete_bot("garden", &sam).await.is_err());

        // Ann doesn't, and isn't told who it's shared with.
        assert!(hub.bot_for("garden", &ann).is_err());
        assert!(matches!(
            hub.may_send("garden", &ann),
            Err(HubError::UnknownBot(_))
        ));
        let for_ann = hub.bots_for(&ann).await.unwrap();
        assert!(!for_ann.iter().any(|b| b.id == "garden"), "not even listed");

        // Its maker and the owner always may.
        assert!(hub.bot_for("garden", &jay).is_ok() && hub.bot_to_manage("garden", &jay).is_ok());
        assert!(
            hub.bot_for("garden", &hub.home_computer_viewer("Jay"))
                .is_ok()
        );

        // Back to just Jay: Sam is out.
        hub.set_private("garden", true, &jay).await.unwrap();
        assert_eq!(hub.bot("garden").unwrap().effective_sharing(), Sharing::Me);
        assert!(hub.bot_for("garden", &sam).is_err());
        assert!(
            !hub.store
                .bot_members()
                .unwrap()
                .contains_key(&BotId::new("garden").unwrap())
        );
    }

    #[tokio::test]
    async fn only_people_oxbot_knows_are_picked_and_the_maker_isnt_one_of_them() {
        let tmp = tempfile::tempdir().unwrap();
        let (hub, jay, _, _) = hub(&tmp.path().join("oxbot.db"), tmp.path()).await;
        for (names, words) in [
            (vec!["Ghost".to_owned()], "doesn't know anyone called Ghost"),
            (vec![], "at least one person"),
            (vec!["Jay".to_owned()], "at least one person"),
            (vec!["sam".to_owned()], "doesn't know anyone called sam"),
        ] {
            let err = hub
                .set_sharing("garden", Sharing::People, &names, &jay)
                .await
                .unwrap_err();
            assert!(err.to_string().contains(words), "{names:?}: {err}");
        }
        hub.set_sharing(
            "garden",
            Sharing::People,
            &["Sam".into(), "Sam".into(), "Jay".into(), "Ann".into()],
            &jay,
        )
        .await
        .unwrap();
        assert_eq!(
            hub.bot("garden").unwrap().members.len(),
            2,
            "each once, never the maker"
        );
        let assistant = hub.assistant_for("Sam").unwrap();
        assert!(
            hub.set_sharing(
                assistant.as_str(),
                Sharing::People,
                &["Ann".into()],
                &hub.home_computer_viewer("Jay")
            )
            .await
            .is_err(),
            "an Assistant is never shared"
        );
    }

    #[tokio::test]
    async fn who_its_shared_with_survives_a_restart() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("oxbot.db");
        let bots = tmp.path().join("bots");
        std::fs::create_dir_all(&bots).unwrap();
        let (hub, jay, sam, _) = hub(&db, &bots).await;
        hub.set_sharing("garden", Sharing::People, &["Sam".into()], &jay)
            .await
            .unwrap();
        hub.shutdown().await;
        drop(hub);
        let (hub, _, _, ann) = hub_again(&db, &bots).await;
        assert!(hub.bot_for("garden", &sam).is_ok());
        assert!(hub.bot_for("garden", &ann).is_err());
        let text = std::fs::read_to_string(bots.join("garden/bot.toml")).unwrap();
        assert!(
            text.contains("sharing = \"people\"") && text.contains("private = true"),
            "{text}"
        );
    }

    async fn hub_again(
        db: &std::path::Path,
        dir: &std::path::Path,
    ) -> (Arc<Hub>, Viewer, Viewer, Viewer) {
        hub(db, dir).await
    }

    #[tokio::test]
    async fn picked_people_answer_its_cards_but_only_its_maker_signs_its_browser_in() {
        let tmp = tempfile::tempdir().unwrap();
        let (hub, jay, sam, ann) = hub(&tmp.path().join("oxbot.db"), tmp.path()).await;
        hub.set_sharing("garden", Sharing::People, &["Sam".into()], &jay)
            .await
            .unwrap();
        let bot = hub.bot("garden").unwrap();
        let mut card = Approval {
            id: 1,
            bot: "garden".into(),
            kind: ApprovalKind::Change,
            action: "click".into(),
            target: "Post".into(),
            site: "x.example".into(),
            page: None,
            detail: None,
            sending: Vec::new(),
            step: None,
            screenshot: None,
            asker: Some("Ann".into()),
            asker_id: ann.id.as_ref().map(ToString::to_string),
            always: false,
            rule: None,
            schedule: None,
            also: Vec::new(),
            kid: false,
        };
        assert!(!answers(&card, &sam));
        card.also = bot
            .owner
            .iter()
            .map(ToString::to_string)
            .chain(bot.member_ids())
            .collect();
        assert!(answers(&card, &sam) && answers(&card, &jay));
        assert!(!answers(
            &card,
            &Viewer::person(PersonId::random(), "Sam", false)
        ));
        let sign_in = SignInRequest {
            id: 1,
            bot: "garden".into(),
            url: "https://x.example/login".into(),
            site: "x.example".into(),
            why: String::new(),
            window_open: false,
            before: None,
            only: bot.owner.as_ref().map(ToString::to_string),
        };
        assert!(super::super::signs_in(&sign_in, &jay));
        assert!(
            !super::super::signs_in(&sign_in, &sam),
            "Sam never signs Jay's browser in"
        );
        assert!(super::super::signs_in(
            &sign_in,
            &hub.home_computer_viewer("Jay")
        ));
    }

    #[tokio::test]
    async fn the_assistant_lists_a_shared_bot_to_its_people_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let (hub, jay, sam, ann) = hub(&tmp.path().join("oxbot.db"), tmp.path()).await;
        hub.set_sharing("garden", Sharing::People, &["Sam".into()], &jay)
            .await
            .unwrap();
        let sams = hub.assistant_for("Sam").unwrap();
        let anns = hub.assistant_for("Ann").unwrap();
        let (list, _) = hub.team(&sams, &sam).await;
        let line = list.lines().find(|l| l.contains("(id garden)")).unwrap();
        assert!(
            line.contains("shared by Jay with picked people, the person asking among them"),
            "{line}"
        );
        let (list, _) = hub.team(&anns, &ann).await;
        let line = list.lines().find(|l| l.contains("(id garden)")).unwrap();
        assert!(line.contains("locked"), "{line}");
        assert!(hub.locked_message("garden", &ann).is_some());
        assert!(hub.locked_message("garden", &sam).is_none());
    }
}


/// A page's name as the app shows it: every list-like page (a checklist,
/// cards, a planner with dates) is a "To-do"; a trip, tracker or reader,
/// or a name the person chose, keeps its own.
fn shown_view(view: Option<&str>, page: Option<&crate::store::BotPage>) -> Option<String> {
    let view = view?;
    let to_do = page.is_some_and(|p| p.kind == "list" || (p.kind == "plan" && p.layout != "trail"));
    let generic = ["plan", "list", "checklist", "cards", "to-do", "todo"].contains(&view.trim().to_lowercase().as_str());
    Some(if to_do && generic { "To-do".to_owned() } else { view.to_owned() })
}

#[cfg(test)]
mod shown_view_tests {
    use super::shown_view;
    use crate::store::BotPage;

    fn page(kind: &str, layout: &str) -> BotPage {
        BotPage {
            kind: kind.into(),
            layout: layout.into(),
            title: String::new(),
            subtitle: String::new(),
            target: None,
            unit: String::new(),
            extra: serde_json::Value::Null,
        }
    }

    #[test]
    fn list_like_pages_are_to_dos_and_the_rest_keep_their_names() {
        assert_eq!(shown_view(Some("Plan"), Some(&page("plan", "plan"))).as_deref(), Some("To-do"));
        assert_eq!(shown_view(Some("Cards"), Some(&page("list", "cards"))).as_deref(), Some("To-do"));
        assert_eq!(shown_view(Some("List"), Some(&page("list", "checklist"))).as_deref(), Some("To-do"));
        assert_eq!(shown_view(Some("Itinerary"), Some(&page("plan", "trail"))).as_deref(), Some("Itinerary"));
        assert_eq!(shown_view(Some("Plan"), Some(&page("plan", "trail"))).as_deref(), Some("Plan"), "a trip keeps its name");
        assert_eq!(shown_view(Some("Goals"), Some(&page("plan", "plan"))).as_deref(), Some("Goals"), "a name they chose");
        assert_eq!(shown_view(Some("Calories"), Some(&page("log", "calendar"))).as_deref(), Some("Calories"));
        assert_eq!(shown_view(Some("Plan"), None).as_deref(), Some("Plan"), "a page still in its file");
        assert_eq!(shown_view(None, Some(&page("list", "cards"))), None);
    }
}
