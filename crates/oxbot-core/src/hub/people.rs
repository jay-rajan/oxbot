//! People: who a viewer is (by person id), the home computer's own person, each
//! person's own Assistant, devices, and giving bots from before person ids an
//! owner.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::PoisonError;

use oxbot_protocol::{DeviceInfo, Person, ServerMsg};

use super::{Hub, HubError, MAX_PERSON, RESERVED_PEOPLE, lock};
use crate::bot::{Bot, CENTRAL_NAME, DEFAULT_BOT, Sharing, Viewer, is_personal_assistant};
use crate::id::{BotId, PersonId};
use crate::store::{PersonRecord, Store};

/// The home computer's Assistant's id.
fn main_assistant() -> BotId {
    BotId::new(DEFAULT_BOT).unwrap_or_else(|_| unreachable!("a valid id"))
}

/// Gives each bot from before person ids an owner, and saves it in its
/// `bot.toml` (see [`adopt`]). Returns the bots, and whether anyone new
/// was made for them.
pub(super) fn adopt_bots(
    bots: Vec<Bot>,
    store: &Store,
    owner: Option<&PersonRecord>,
) -> (Vec<Bot>, bool) {
    let mut anyone_new = false;
    let bots = bots
        .into_iter()
        .map(|mut bot| {
            match adopt(&mut bot, store, owner) {
                Ok(new) => anyone_new |= new,
                Err(err) => tracing::warn!(bot = %bot.id, %err, "couldn't give a bot its owner"),
            }
            bot
        })
        .collect();
    (bots, anyone_new)
}

/// Gives `bot` an owner if it has none: a personal Assistant belongs to the
/// person it is kept with; any other bot to the person its `created_by`
/// names (made if new, with the browser folder and the Assistant an older oxbot
/// gave them, so their sign-ins carry over). A private bot nobody is
/// recorded as making stays ownerless (only the home computer manages it); a shared
/// one becomes the home computer's own person's (if chosen yet). The Assistant
/// (`assistant`) belongs to nobody. Returns whether anyone new was made.
fn adopt(bot: &mut Bot, store: &Store, owner: Option<&PersonRecord>) -> Result<bool, HubError> {
    if bot.owner.is_some() || bot.is_main_assistant() {
        return Ok(false);
    }
    let kept_with = if is_personal_assistant(bot.id.as_str()) {
        store.person_by_assistant(&bot.id)?
    } else {
        None
    };
    let maker = bot
        .created_by
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty());
    let (person, new) = match (kept_with, maker, owner) {
        (Some(person), _, _) => (person, false),
        (None, Some(name), _) => store.find_or_create_legacy_person(name)?,
        // A shared bot from before oxbot kept makers: the Mac owner's.
        (None, None, Some(owner)) if !bot.is_central() && !bot.private => (owner.clone(), false),
        _ => return Ok(false),
    };
    bot.owner = Some(person.id.clone());
    bot.created_by.get_or_insert(person.name);
    bot.save()?;
    tracing::info!(bot = %bot.id, owner = %person.id, "gave a bot its owner");
    Ok(new)
}

/// Only the owner may have private bots: every bot someone else made that
/// isn't shared with everyone (private, or shared with picked people)
/// becomes the owner's own private bot. Its picked people are cleared and its
/// file says the owner made it; its chat history stays. Assistants are
/// left as they are. Once per bot: a handed-over bot is the owner's, so a
/// second run changes nothing, and one that couldn't be saved is tried
/// again next start. Returns how many were handed over.
pub(super) fn hand_over_private_bots(
    bots: &mut [Bot],
    store: &Store,
    owner: &PersonRecord,
) -> usize {
    let mut handed = 0;
    for bot in bots
        .iter_mut()
        .filter(|b| needs_hand_over(b, &owner.id, store))
    {
        let from = bot.owner.clone();
        let was = bot.effective_sharing();
        // The picked people go first: a file saved without them would
        // still be read with them until the database lets go.
        if let Err(err) = store.set_bot_members(&bot.id, &[]) {
            tracing::warn!(bot = %bot.id, %err, "couldn't hand a private bot to the owner");
            continue;
        }
        let mut handed_bot = bot.clone();
        handed_bot.owner = Some(owner.id.clone());
        handed_bot.created_by = Some(owner.name.clone());
        handed_bot.set_sharing(Sharing::Me, Vec::new());
        match handed_bot.save() {
            Ok(()) => {
                tracing::info!(
                    bot = %bot.id,
                    from = from.as_ref().map_or("nobody", PersonId::as_str),
                    ?was,
                    to = %owner.id,
                    "only administrators may have private bots: handed this one to the owner"
                );
                *bot = handed_bot;
                handed += 1;
            }
            Err(err) => {
                bot.members.clear();
                tracing::warn!(bot = %bot.id, %err, "couldn't hand a private bot to the owner");
            }
        }
    }
    handed
}

/// Whether `bot` is a private bot (not shared with everyone) that someone
/// other than `owner`, and not an administrator, made, so it goes to them (see
/// [`hand_over_private_bots`]). One nobody is recorded as making is left
/// alone: only the home computer itself can open it already.
fn needs_hand_over(bot: &Bot, owner: &PersonId, store: &Store) -> bool {
    !bot.is_central()
        && bot.effective_sharing() != Sharing::Everyone
        && bot
            .owner
            .as_ref()
            .is_some_and(|o| o != owner && !store.is_admin(o).unwrap_or(false))
}

/// A person's name made safe: trimmed, one space between words, at most
/// [`MAX_PERSON`] characters, no brackets or line breaks (names go into
/// bots' messages as `[Name]`), and not a name oxbot uses itself. `empty`
/// says what to do when there's none.
///
/// # Errors
/// What's wrong with it.
/// At most this many people on the household list (a plan with AI, or a home on
/// one's own computer).
pub const MAX_HOUSEHOLD: usize = 6;
/// At most this many on the Family Planner (a cloud home without AI).
pub const MAX_HOUSEHOLD_FREE: usize = 4;

/// Why the last administrator stays one.
pub const LAST_ADMIN: &str =
    "A home needs at least one administrator. Make someone else one first.";

pub(super) fn checked_name(name: &str, empty: &str) -> Result<String, HubError> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    let refuse = |why: &str| Err(HubError::NotAllowed(why.to_owned()));
    if name.is_empty() {
        return refuse(empty);
    }
    if name.chars().count() > MAX_PERSON {
        return refuse("That name is too long (40 characters at most).");
    }
    if name
        .chars()
        .any(|c| matches!(c, '[' | ']' | '\\') || c.is_control())
    {
        return refuse("Names can't have brackets or backslashes in them.");
    }
    if RESERVED_PEOPLE
        .iter()
        .any(|r| r.eq_ignore_ascii_case(&name))
    {
        return refuse("oxbot uses that name itself. Pick the person's own name.");
    }
    Ok(name)
}

impl Hub {
    /// `viewer` tied to a person, by looking them up: one with only a name
    /// gets the id of the person called exactly that, so access is decided
    /// by id from here on. Nobody is ever made here: a name oxbot doesn't
    /// know (or a nameless viewer) stays nobody, who matches no bot's
    /// owner. (Tests can turn on [`HubConfig::enrol_named_viewers`].)
    ///
    /// [`HubConfig::enrol_named_viewers`]: super::HubConfig
    #[must_use]
    pub fn resolve<'a>(&self, viewer: &'a Viewer) -> Cow<'a, Viewer> {
        if let Some(id) = &viewer.id {
            // Whether they're an administrator is the hub's to say, now.
            let admin = self.is_admin_person(id.as_str());
            if admin == viewer.admin {
                return Cow::Borrowed(viewer);
            }
            return Cow::Owned(Viewer {
                admin,
                ..viewer.clone()
            });
        }
        let nobody = Viewer {
            id: None,
            name: String::new(),
            home_computer: viewer.home_computer,
            admin: false,
        };
        if viewer.name.trim().is_empty() {
            return Cow::Owned(nobody);
        }
        let found = if self.enrols_named_viewers() {
            self.person_named(&viewer.name).map(Some)
        } else {
            self.store
                .person_by_name(&viewer.name)
                .map_err(HubError::from)
        };
        match found {
            Ok(Some(person)) => {
                let admin = self.is_admin_person(person.id.as_str());
                Cow::Owned(Viewer {
                    admin,
                    ..Viewer::person(person.id, person.name, viewer.home_computer)
                })
            }
            Ok(None) => Cow::Owned(nobody),
            Err(err) => {
                // Nobody rather than matched by name.
                tracing::warn!(%err, "couldn't look up a person");
                Cow::Owned(nobody)
            }
        }
    }

    /// Whether a viewer known only by name is made a person (tests only).
    #[cfg_attr(
        not(any(test, feature = "test-people")),
        expect(clippy::unused_self, reason = "never, outside tests")
    )]
    fn enrols_named_viewers(&self) -> bool {
        #[cfg(any(test, feature = "test-people"))]
        {
            self.config.enrol_named_viewers
        }
        #[cfg(not(any(test, feature = "test-people")))]
        {
            false
        }
    }

    /// The person called exactly `name` (trimmed), made if there's none;
    /// every client is told when someone new joins. The one way oxbot makes
    /// a person on purpose: a message sent by name (`oxbot chat`, tests), a
    /// bot made for someone by name, an Assistant for someone by name, the
    /// home computer's own person, an e2e page's `?as=`.
    ///
    /// # Errors
    /// Fails if `name` is empty or the database fails.
    pub fn person_named(&self, name: &str) -> Result<PersonRecord, HubError> {
        let (person, new) = self.person_named_quietly(name)?;
        if new {
            self.announce_people();
        }
        Ok(person)
    }

    /// Like [`Hub::person_named`], leaving telling clients to the caller
    /// (with [`Hub::announce_people`], when the flag says they're new).
    pub(super) fn person_named_quietly(
        &self,
        name: &str,
    ) -> Result<(PersonRecord, bool), HubError> {
        let name = name.trim();
        if name.is_empty() {
            return Err(HubError::NotAllowed("A person needs a name.".to_owned()));
        }
        let (person, new) = self.store.find_or_create_person(name)?;
        if new {
            tracing::info!(person = %person.id, "someone new");
        }
        Ok((person, new))
    }

    /// A name the home doesn't know, from a bot's tool: held back, never
    /// added here (the person is asked on a card afterwards).
    pub(super) fn hold_person(name: &str, new: &mut NewPeople) {
        let name = name.trim();
        if !name.is_empty() && !new.held.iter().any(|h| h.eq_ignore_ascii_case(name)) {
            new.held.push(name.to_owned());
        }
    }

    /// Notes that `bot`'s tool held back `names` for `item`: asked on a
    /// card once the tool has answered ([`Hub::ask_held_people`]).
    pub(super) fn held_people(&self, bot: &crate::id::BotId, item: HeldFor, names: Vec<String>) {
        if !names.is_empty() {
            lock(&self.held_people).insert(bot.clone(), (item, names));
        }
    }

    /// After a Records, Calendar or Meal Plan tool held back names the home
    /// doesn't know: one card asks whether to add them to the family's
    /// people. Yes adds them and puts them on that record, event or meal;
    /// no, or no answer, adds nobody. What the bot is told, after its
    /// answer (empty when nothing was held).
    pub(super) async fn ask_held_people(&self, bot: &crate::id::BotId) -> String {
        let Some((item, names)) = lock(&self.held_people).remove(bot) else {
            return String::new();
        };
        let Ok(b) = self.bot(bot.as_str()) else {
            return String::new();
        };
        let what = match item {
            HeldFor::Note(_) => "a record in Records",
            HeldFor::Event(_) => "a calendar event",
            HeldFor::Meal(_) => "a meal on the Meal Plan",
        };
        let ask = crate::policy::Ask {
            detail: Some(format!("For {what}.")),
            ..crate::policy::Ask::new(
                oxbot_protocol::ApprovalKind::AddPerson,
                "add",
                format!("{} to your family's people", names.join(", ")),
                "your home",
            )
        };
        let yes = matches!(
            self.confirm(&b, &ask, None).await,
            Ok(oxbot_protocol::Outcome::Allowed | oxbot_protocol::Outcome::AllowedAlways)
        );
        if !yes {
            return format!(
                " {} isn't in the family's people, and the person didn't add them (asked on a card), so \
                 they're not on it. Don't ask again.",
                names.join(", ")
            );
        }
        match self.add_held_people(item, &names, &crate::store::Actor::Bot(bot.clone())) {
            Ok(()) => format!(" Added to the family's people and put on it: {}.", names.join(", ")),
            Err(err) => format!(" Couldn't add {}: {err}", names.join(", ")),
        }
    }

    /// The person said yes: `names` join the home's people and `item`.
    pub(super) fn add_held_people(
        &self,
        item: HeldFor,
        names: &[String],
        by: &crate::store::Actor,
    ) -> Result<(), HubError> {
        let mut ids = Vec::new();
        for name in names {
            ids.push(self.person_named(name)?.id);
        }
        let join = |people: &mut Vec<PersonId>| {
            for id in &ids {
                if !people.contains(id) {
                    people.push(id.clone());
                }
            }
        };
        match item {
            HeldFor::Note(id) => {
                let note = self.store.note(id)?;
                let mut f = note.fields.clone();
                join(&mut f.people);
                self.save_note(&note, f, by)?;
            }
            HeldFor::Event(id) => {
                let mut f = self.store.home_event(id)?.fields;
                join(&mut f.people);
                self.store.change_event(id, f, by)?;
            }
            HeldFor::Meal(id) => {
                let mut f = self.store.meal(id)?.fields;
                join(&mut f.people);
                self.store.change_meal(id, f, by)?;
            }
        }
        self.home_changed();
        Ok(())
    }

    /// Tells every client who everyone is now.
    pub(super) fn announce_people(&self) {
        match self.people() {
            Ok(people) => {
                let _ = self.updates.send(ServerMsg::People { people });
            }
            Err(err) => tracing::warn!(%err, "couldn't read people"),
        }
    }

    /// The person `id` as a viewer who isn't on the home computer (the Assistant acting for
    /// them); nobody if they're unknown.
    pub(super) fn person_viewer(&self, id: Option<&PersonId>) -> Viewer {
        match id.map(|id| self.store.person_by_id(id)) {
            Some(Ok(Some(person))) => Viewer::person(person.id, person.name, false),
            Some(Err(err)) => {
                tracing::warn!(%err, "couldn't look up a person");
                Viewer::device("")
            }
            _ => Viewer::device(""),
        }
    }

    /// A person's name as it is now, if known.
    pub(super) fn person_name(&self, id: &PersonId) -> Option<String> {
        self.store.person_by_id(id).ok().flatten().map(|p| p.name)
    }

    /// Everyone's name as it is now, by id.
    pub(super) fn person_names(&self) -> HashMap<PersonId, String> {
        match self.store.person_records() {
            Ok(people) => people.into_iter().map(|p| (p.id, p.name)).collect(),
            Err(err) => {
                tracing::warn!(%err, "couldn't read people");
                HashMap::new()
            }
        }
    }

    /// The home computer's own person. Chosen once, the first time: the person called
    /// `local_name` (the Mac account's first name), made if new. From then
    /// on it's the same person, found by id; their name follows
    /// `local_name` if nobody else has it. Being the home computer's person is never
    /// what makes a connection the home computer: only the home computer secret does.
    ///
    /// # Errors
    /// Fails if the database does.
    pub fn owner_person(&self, local_name: &str) -> Result<PersonRecord, HubError> {
        self.owner_person_from(local_name, true)
    }

    /// Like [`Hub::owner_person`]. `from_account`: whether `local_name` is
    /// the Mac account's own name. Only that renames the home computer's person; a
    /// stand-in (the device's name, `Me`) is used only to choose them the
    /// first time.
    ///
    /// # Errors
    /// Fails if the database does.
    pub fn owner_person_from(
        &self,
        local_name: &str,
        from_account: bool,
    ) -> Result<PersonRecord, HubError> {
        let mut owner_id = lock(&self.owner_id);
        if let Some(id) = owner_id.as_ref()
            && let Some(person) = self.store.person_by_id(id)?
        {
            return Ok(person);
        }
        let local_name = local_name.trim();
        let (local_name, from_account) = if local_name.is_empty() {
            ("Me", false)
        } else {
            (local_name, from_account)
        };
        let person = match self.store.owner_person()? {
            Some(person)
                if from_account && person.name != local_name && !self.name_chosen(&person.id) =>
            {
                self.rename_owner_person(&person, local_name)?
            }
            Some(person) => person,
            None => {
                // A first start: the welcome screen asks the owner the rest.
                let first = self.store.nobody_yet()?;
                let person = self.person_named(local_name)?;
                self.store.set_owner_person(&person.id)?;
                self.store
                    .start_profile(&person.id, crate::store::Role::Owner, first)?;
                tracing::info!(person = %person.id, first, "chose the home computer's person");
                person
            }
        };
        // The home computer's person is the owner.
        if self.role_of(&person.id) != crate::store::Role::Owner {
            self.store.set_role(&person.id, crate::store::Role::Owner)?;
        }
        *owner_id = Some(person.id.clone());
        drop(owner_id);
        self.adopt_ownerless(&person);
        self.hand_over_to(&person);
        Ok(person)
    }

    /// Gives the home computer's person the Mac account's name, unless someone else
    /// has it (then they keep theirs, and the log says why).
    fn rename_owner_person(
        &self,
        person: &PersonRecord,
        name: &str,
    ) -> Result<PersonRecord, HubError> {
        if !self.store.rename_person(&person.id, name)? {
            tracing::warn!(
                person = %person.id,
                "the home computer's person keeps their name: someone else has the Mac account's"
            );
            return Ok(person.clone());
        }
        tracing::info!(person = %person.id, "the home computer's person has a new name");
        self.announce_people();
        Ok(self
            .store
            .person_by_id(&person.id)?
            .unwrap_or_else(|| person.clone()))
    }

    /// The home computer's own window as a viewer: the home computer's person, on the home computer.
    /// (Never renames them: oxbot's start does that, see
    /// [`Hub::owner_person_from`].)
    #[must_use]
    pub fn home_computer_viewer(&self, local_name: &str) -> Viewer {
        match self.owner_person_from(local_name, false) {
            Ok(person) => Viewer::person(person.id, person.name, true),
            Err(err) => {
                tracing::warn!(%err, "couldn't find the home computer's person");
                Viewer::home_computer(local_name)
            }
        }
    }

    /// Whether `id` (a person id) is one of the home's administrators.
    #[must_use]
    pub fn is_admin_person(&self, id: &str) -> bool {
        PersonId::new(id).is_ok_and(|id| {
            self.store.is_admin(&id).unwrap_or_else(|err| {
                // Not an administrator rather than one by mistake.
                tracing::warn!(%err, "couldn't read who the administrators are");
                false
            })
        })
    }

    /// Whether `id` is the home computer's own person.
    #[must_use]
    pub fn is_owner_person(&self, id: &str) -> bool {
        self.owner_person_id().is_some_and(|f| f.as_str() == id)
    }

    /// The home computer's person's id, if chosen.
    pub(super) fn owner_person_id(&self) -> Option<PersonId> {
        if let Some(id) = lock(&self.owner_id).clone() {
            return Some(id);
        }
        self.store.owner_person().ok().flatten().map(|p| p.id)
    }

    /// Shared bots nobody is recorded as making become the home computer's
    /// person's (see [`adopt`]).
    fn adopt_ownerless(&self, owner: &PersonRecord) {
        let mut anyone_new = false;
        {
            let mut bots = self.bots.write().unwrap_or_else(PoisonError::into_inner);
            for bot in bots.values_mut().filter(|b| b.owner.is_none()) {
                match adopt(bot, &self.store, Some(owner)) {
                    Ok(new) => anyone_new |= new,
                    Err(err) => {
                        tracing::warn!(bot = %bot.id, %err, "couldn't give a bot its owner");
                    }
                }
            }
        }
        if anyone_new {
            self.announce_people();
        }
    }

    /// Private bots that aren't the owner's become theirs (see
    /// [`hand_over_private_bots`]); for when the owner is first chosen
    /// after the hub started.
    fn hand_over_to(&self, owner: &PersonRecord) {
        let handed = {
            let mut bots = self.bots.write().unwrap_or_else(PoisonError::into_inner);
            let mut list: Vec<Bot> = bots
                .values()
                .filter(|b| needs_hand_over(b, &owner.id, &self.store))
                .cloned()
                .collect();
            if list.is_empty() {
                return;
            }
            let n = hand_over_private_bots(&mut list, &self.store, owner);
            for bot in list {
                bots.insert(bot.id.clone(), bot);
            }
            n
        };
        if handed > 0
            && let Some(hub) = self.me.upgrade()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            rt.spawn(async move { hub.announce_bots().await });
        }
    }

    /// Whether `person` may have private bots: only administrators may.
    pub(super) fn may_keep_private(&self, person: Option<&PersonId>) -> bool {
        person.is_some_and(|p| self.is_admin_person(p.as_str()))
    }

    /// Whether `assistant` is `asker`'s own Assistant: their personal one, or the
    /// home computer's (`assistant`) when they are the home computer's person. Compared by
    /// person id.
    pub(super) fn is_own_assistant(&self, assistant: &BotId, asker: &Viewer) -> bool {
        let Some(person) = asker.id.as_ref() else {
            return false;
        };
        if assistant.as_str() == DEFAULT_BOT {
            return self.owner_person_id().as_ref() == Some(person);
        }
        self.bot(assistant.as_str()).is_ok_and(|b| {
            is_personal_assistant(b.id.as_str()) && b.private && b.owner.as_ref() == Some(person)
        })
    }

    /// Which Assistant `viewer` talks to: the home computer and the home computer's own person
    /// (by id, on the Mac or a phone) use the home computer's; anyone else gets their
    /// own. A name alone never gets the home computer's.
    ///
    /// # Errors
    /// Fails if `viewer` is nobody or their Assistant can't be made.
    pub fn assistant_of(&self, viewer: &Viewer) -> Result<BotId, HubError> {
        let viewer = self.resolve(viewer);
        if viewer.home_computer {
            return Ok(main_assistant());
        }
        match &viewer.id {
            Some(id) if self.owner_person_id().as_ref() == Some(id) => Ok(main_assistant()),
            Some(id) => self.assistant_for_person(id),
            None => Err(HubError::NotAllowed(
                "The Assistant needs to know who it's for.".to_owned(),
            )),
        }
    }

    /// The Assistant of the person called exactly `person` (made if new, see
    /// [`Hub::person_named`]); see [`Hub::assistant_for_person`]. For `oxbot
    /// chat` and tests: connections use [`Hub::assistant_of`].
    ///
    /// # Errors
    /// Fails if `person` is empty or its folder can't be written.
    pub fn assistant_for(&self, person: &str) -> Result<BotId, HubError> {
        let person = person.trim();
        if person.is_empty() {
            return Err(HubError::NotAllowed(
                "The Assistant needs to know who it's for.".to_owned(),
            ));
        }
        let person = self.person_named(person)?;
        self.assistant_for_person(&person.id)
    }

    /// Person `id`'s own Assistant, made the first time they need it. It shares
    /// the home computer's Assistant's instructions, but has its own engine
    /// session and history, so nobody can ask it what someone else asked.
    /// Its id is kept with the person, so it stays theirs if their name
    /// changes. (The home computer's own person uses the home computer's Assistant, `assistant`.)
    ///
    /// # Errors
    /// Fails if there's no such person, its folder belongs to someone else,
    /// or it can't be written.
    pub fn assistant_for_person(&self, id: &PersonId) -> Result<BotId, HubError> {
        let person = self.store.person_by_id(id)?.ok_or_else(|| {
            HubError::NotAllowed("The Assistant needs to know who it's for.".to_owned())
        })?;
        let assistant = person.assistant.clone();
        let mut bots = self.bots.write().unwrap_or_else(PoisonError::into_inner);
        let known = bots.get(&assistant).cloned();
        if let Some(bot) = &known
            && bot.private
            && bot.owner.as_ref() == Some(id)
        {
            return Ok(assistant);
        }
        let dir = self.config.bots_dir.join(assistant.as_str());
        let mut bot = match known {
            Some(bot) => bot,
            None if dir.exists() => Bot::load(&dir)?,
            None => Bot::create_owned(
                &self.config.bots_dir,
                assistant.clone(),
                CENTRAL_NAME,
                "",
                Some(id),
                Some(&person.name),
            )?,
        };
        if bot.owner.as_ref().is_some_and(|owner| owner != id) {
            return Err(HubError::NotAllowed(
                "That Assistant belongs to someone else.".to_owned(),
            ));
        }
        if !bot.private || bot.owner.is_none() {
            bot.private = true;
            bot.owner = Some(id.clone());
            bot.created_by = Some(person.name);
            bot.save()?;
        }
        tracing::info!(bot = %assistant, person = %id, "made an Assistant for a person");
        bots.insert(assistant.clone(), bot);
        Ok(assistant)
    }

    /// Who a new device is for, made safe: trimmed, at most
    /// [`MAX_PERSON`] characters, no brackets or line breaks (names go into
    /// bots' messages as `[Name]`), not a name oxbot uses itself, and spelled
    /// like a person oxbot already knows if it matches exactly one ignoring
    /// case ("sam" pairs as "Sam"). A name that is someone's exactly stays
    /// theirs: "sam" never becomes "Sam" when there is a "sam".
    ///
    /// # Errors
    /// Says what's wrong with the name, or the database failed.
    pub fn device_person(&self, name: &str) -> Result<String, HubError> {
        Ok(self.device_pick(name)?.0)
    }

    /// Like [`Hub::device_person`], with the id of the person it picked if
    /// they're known already (`None`: someone new, made when the device
    /// pairs). The home computer's own person is picked only by their exact name:
    /// "jay" never pairs as the Mac owner "Jay".
    ///
    /// # Errors
    /// Says what's wrong with the name, or the database failed.
    pub fn device_pick(&self, name: &str) -> Result<(String, Option<PersonId>), HubError> {
        let name = checked_name(name, "Say who the device is for.")?;
        let known = self.store.person_records()?;
        if let Some(person) = known.iter().find(|p| p.name == name) {
            if self.store.is_removed(&person.id)? {
                self.room_for_one_more()?;
            }
            return Ok((name, Some(person.id.clone())));
        }
        let lower = name.to_lowercase();
        let mut alike = known
            .into_iter()
            .filter(|p| !p.owner && p.name.to_lowercase() == lower);
        if let (Some(one), None) = (alike.next(), alike.next()) {
            if self.store.is_removed(&one.id)? {
                self.room_for_one_more()?;
            }
            return Ok((one.name, Some(one.id)));
        }
        self.room_for_one_more()?;
        Ok((name, None))
    }

    /// How many people the home's plan allows: 4 on the Family Planner,
    /// 6 with AI (Pro, Max or Ultra) or on one's own computer.
    #[must_use]
    pub fn max_people(&self) -> usize {
        if self.ai_off() {
            MAX_HOUSEHOLD_FREE
        } else {
            MAX_HOUSEHOLD
        }
    }

    /// Refuses if the household list is full. A home with more than its
    /// plan allows (after a downgrade) keeps everyone but adds nobody.
    fn room_for_one_more(&self) -> Result<(), HubError> {
        let max = self.max_people();
        if self.store.household_size()? >= max {
            return Err(HubError::NotAllowed(if max < MAX_HOUSEHOLD {
                format!(
                    "The Family Planner has up to {max} people. Upgrade to Pro for up to \
                     {MAX_HOUSEHOLD}, or remove someone first."
                )
            } else {
                format!("A home has up to {max} people. Remove someone first.")
            }));
        }
        Ok(())
    }

    /// Adds someone to the household list (Settings → People), or brings
    /// back someone taken off it. They pick their own details when they
    /// first open oxbot on their phone.
    ///
    /// # Errors
    /// The name isn't usable, they're already listed, the list is full, or
    /// the database failed.
    pub fn add_household_person(&self, name: &str) -> Result<(), HubError> {
        let name = checked_name(name, "Say who to add.")?;
        if let Some(found) = self.store.person_by_name(&name)?
            && !self.store.is_removed(&found.id)?
        {
            return Err(HubError::NotAllowed(format!(
                "{name} is already in the home."
            )));
        }
        self.room_for_one_more()?;
        let (person, _) = self.store.find_or_create_person(&name)?;
        self.store
            .start_profile(&person.id, crate::store::Role::Adult, true)?;
        tracing::info!(person = %person.id, "added someone to the home");
        self.announce_people();
        Ok(())
    }

    /// Renames someone on the household list (not the owner: they change
    /// their own name in their details).
    ///
    /// # Errors
    /// They aren't listed, are the owner, the new name is unusable or taken,
    /// or the database failed.
    pub fn rename_household_person(&self, name: &str, to: &str) -> Result<(), HubError> {
        let person = self.listed_person(name)?;
        let to = checked_name(to, "Say what to call them.")?;
        if to == person.name {
            return Ok(());
        }
        if !self.store.rename_person(&person.id, &to)? {
            return Err(HubError::NotAllowed(format!(
                "Someone else in the home is called {to}."
            )));
        }
        tracing::info!(person = %person.id, "renamed someone in the home");
        self.announce_people();
        let _ = self.updates.send(ServerMsg::ProfilesChanged);
        Ok(())
    }

    /// Makes someone on the household list an administrator, or not. A
    /// home always keeps at least one. Someone who stops being one hands
    /// their private bots to the home computer's person (as at start).
    ///
    /// # Errors
    /// They aren't listed, they're the last administrator, or the database
    /// failed.
    pub fn set_household_admin(&self, name: &str, on: bool) -> Result<(), HubError> {
        let person = self
            .store
            .person_by_name(name.trim())?
            .filter(|p| !self.store.is_removed(&p.id).unwrap_or(true))
            .ok_or_else(|| HubError::NotAllowed(format!("{} isn't in the home.", name.trim())))?;
        if self.store.is_admin(&person.id)? == on {
            return Ok(());
        }
        if !on && self.store.admin_count()? <= 1 {
            return Err(HubError::NotAllowed(LAST_ADMIN.to_owned()));
        }
        if on && self.role_of(&person.id) == crate::store::Role::Kid {
            return Err(HubError::NotAllowed(format!(
                "{} is under 18: a kid can't be an administrator.",
                person.name
            )));
        }
        self.store.set_admin(&person.id, on)?;
        tracing::info!(person = %person.id, admin = on, "changed who administers the home");
        if !on
            && let Some(owner) = self.store.owner_person()?
            && owner.id != person.id
        {
            self.hand_over_to(&owner);
        }
        self.announce_people();
        let _ = self.updates.send(ServerMsg::ProfilesChanged);
        if let Some(hub) = self.me.upgrade()
            && let Ok(rt) = tokio::runtime::Handle::try_current()
        {
            rt.spawn(async move { hub.announce_bots().await });
        }
        Ok(())
    }

    /// Marks someone on the household list as under 18 (a kid account), or
    /// back to an adult. The owner and administrators can't be kids.
    ///
    /// # Errors
    /// They aren't listed, they're the owner or an administrator, or the
    /// database failed.
    pub fn set_household_kid(&self, name: &str, on: bool) -> Result<(), HubError> {
        use crate::store::Role;
        let person = self
            .store
            .person_by_name(name.trim())?
            .filter(|p| !self.store.is_removed(&p.id).unwrap_or(true))
            .ok_or_else(|| HubError::NotAllowed(format!("{} isn't in the home.", name.trim())))?;
        let role = self.role_of(&person.id);
        if (role == Role::Kid) == on {
            return Ok(());
        }
        if on && (role == Role::Owner || self.store.is_admin(&person.id)?) {
            return Err(HubError::NotAllowed(format!(
                "{} is an administrator: make someone else an administrator first, then \
                 mark them under 18.",
                person.name
            )));
        }
        self.store
            .set_role(&person.id, if on { Role::Kid } else { Role::Adult })?;
        tracing::info!(person = %person.id, kid = on, "changed whether someone is a kid account");
        self.announce_people();
        let _ = self.updates.send(ServerMsg::ProfilesChanged);
        Ok(())
    }

    /// Makes `person` an administrator if the home has none (the first
    /// person in, on a computer with no person of its own).
    fn first_admin(&self, person: &PersonId) {
        match self.store.admin_count() {
            Ok(0) => match self.store.set_admin(person, true) {
                Ok(()) => tracing::info!(%person, "the home's first administrator"),
                Err(err) => tracing::warn!(%err, "couldn't make the first administrator"),
            },
            Ok(_) => {}
            Err(err) => tracing::warn!(%err, "couldn't count the administrators"),
        }
    }

    /// Takes someone (not the owner) off the household list and unpairs
    /// their devices; their bots and history stay. Returns their devices'
    /// ids, so their connections can be closed.
    ///
    /// # Errors
    /// They aren't listed, are the owner, or the database failed.
    pub fn remove_household_person(&self, name: &str) -> Result<Vec<String>, HubError> {
        let person = self.listed_person(name)?;
        if self.store.is_admin(&person.id)? && self.store.admin_count()? <= 1 {
            return Err(HubError::NotAllowed(LAST_ADMIN.to_owned()));
        }
        let devices = self.store.remove_person(&person.id)?;
        tracing::info!(person = %person.id, devices = devices.len(), "took someone off the home's list");
        self.announce_people();
        Ok(devices)
    }

    /// Someone on the household list who isn't the owner.
    fn listed_person(&self, name: &str) -> Result<PersonRecord, HubError> {
        let person = self
            .store
            .person_by_name(name.trim())?
            .filter(|p| !self.store.is_removed(&p.id).unwrap_or(true))
            .ok_or_else(|| HubError::NotAllowed(format!("{} isn't in the home.", name.trim())))?;
        if person.owner {
            return Err(HubError::NotAllowed(
                "The owner changes their own name in their details, and can't be removed."
                    .to_owned(),
            ));
        }
        Ok(person)
    }

    /// The home's owner, vouched for by a cloud home's accounts service
    /// (their sign-in pass): the home computer's person, called `name` when
    /// nobody else is, and an administrator. No one sits at a cloud home, so
    /// its person stands for the owner until they sign in. Returns their id.
    ///
    /// # Errors
    /// Fails if the database does.
    pub fn owner_signed_in(&self, name: &str) -> Result<PersonId, HubError> {
        let owner = self.owner_person_from(name, false)?;
        let name = name.trim();
        if !name.is_empty() && owner.name != name {
            if self.store.rename_person(&owner.id, name)? {
                tracing::info!(person = %owner.id, "the owner signed in: named as they asked");
                let _ = self.updates.send(ServerMsg::ProfilesChanged);
            } else {
                tracing::warn!(person = %owner.id, "the owner's name is someone else's here; kept theirs");
            }
        }
        if !self.store.is_admin(&owner.id)? {
            self.store.set_admin(&owner.id, true)?;
        }
        self.announce_people();
        Ok(owner.id)
    }

    /// Remembers a newly paired device for the person called exactly `person`
    /// (made if new, and every client told; see [`Hub::device_person`]).
    /// `key_hash` is the hash of its key.
    ///
    /// # Errors
    /// Fails if the database does.
    pub fn add_device(
        &self,
        id: &str,
        person: &str,
        device: &str,
        key_hash: &str,
    ) -> Result<DeviceInfo, HubError> {
        let (device, new) = self.store.add_device(id, person, device, key_hash)?;
        if let Some(found) = self.store.person_by_name(person)? {
            self.first_admin(&found.id);
            self.welcome_new_device(&found.id)?;
        }
        if new {
            self.announce_people();
        }
        Ok(device)
    }

    /// Remembers a newly paired device for the person `person` (picked when
    /// its pairing code was shown, see [`Hub::device_pick`]).
    ///
    /// # Errors
    /// Fails if there's no such person or the database fails.
    pub fn add_device_for(
        &self,
        id: &str,
        person: &PersonId,
        device: &str,
        key_hash: &str,
    ) -> Result<DeviceInfo, HubError> {
        let device = self.store.add_device_for(id, person, device, key_hash)?;
        self.first_admin(person);
        self.welcome_new_device(person)?;
        Ok(device)
    }

    /// The paired device whose key has this hash; marks it as seen now.
    ///
    /// # Errors
    /// Fails if the database does (which is not the same as "not paired").
    pub fn device_by_key(&self, key_hash: &str) -> Result<Option<DeviceInfo>, HubError> {
        Ok(self.store.device_by_key(key_hash)?)
    }

    /// Like [`Hub::device_by_key`], with the device's person as a viewer (never
    /// the home computer).
    ///
    /// # Errors
    /// Fails if the database does (which is not the same as "not paired").
    pub fn device_viewer_by_key(
        &self,
        key_hash: &str,
    ) -> Result<Option<(DeviceInfo, Viewer)>, HubError> {
        Ok(self
            .store
            .device_and_person_by_key(key_hash)?
            .map(|(device, id)| {
                let viewer = Viewer::person(id, device.person.clone(), false);
                (device, viewer)
            }))
    }

    /// Every paired device, oldest first.
    ///
    /// # Errors
    /// Fails if the database does.
    pub fn devices(&self) -> Result<Vec<DeviceInfo>, HubError> {
        Ok(self.store.devices()?)
    }

    /// Keeps only each person's newest device (a phone set up again, or a
    /// new phone, replaces the old one). Returns the ids forgotten.
    ///
    /// # Errors
    /// Fails if the database does.
    pub fn keep_newest_devices(&self) -> Result<Vec<String>, HubError> {
        Ok(self.store.keep_newest_devices()?)
    }

    /// Forgets a device. Returns whether it was paired.
    ///
    /// # Errors
    /// Fails if the database does.
    pub fn remove_device(&self, id: &str) -> Result<bool, HubError> {
        Ok(self.store.remove_device(id)?)
    }

    /// Everyone who has sent a message, each with their own color.
    ///
    /// # Errors
    /// Fails if the database fails.
    pub fn people(&self) -> Result<Vec<Person>, HubError> {
        Ok(self.store.people()?)
    }
}

/// What a bot's tool does with names the home doesn't know (Records,
/// Calendar, Meal Plan): held back, never added by the tool itself; the
/// person is asked on a card afterwards ([`Hub::ask_held_people`]).
#[derive(Debug, Default)]
pub(super) struct NewPeople {
    /// Not added: asked on a card.
    pub(super) held: Vec<String>,
}

/// What names held back by a bot's tool were for: the record, event or
/// meal they go on once the person says yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HeldFor {
    /// A note in Records.
    Note(i64),
    /// A calendar event.
    Event(i64),
    /// A meal on the Meal Plan.
    Meal(i64),
}
