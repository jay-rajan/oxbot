//! Switching how a bot's page shows (the bot's `page_style` tool when the
//! person asks it; [`oxbot_protocol::ClientMsg::SetPageStyle`] from older
//! apps' Page style setting). There are four: a list (the app's one List
//! page, which draws the `checklist`, `cards` and `plan` layouts alike), a
//! trip (`trail`), a tracker (`calendar`) and a reader. Asking for a list
//! on a page that already shows as one changes nothing; a real change
//! moves its rows to the layout's type (`Store::restyle_page`), every
//! device shows the new page, the chat says so, and the bot hears it with
//! its next message, in a session started with the new type's tools.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

use oxbot_protocol::EventKind;
use serde_json::Value;

use super::{Hub, HubError};
use crate::bot::Viewer;
use crate::id::BotId;
use crate::store::kind_of_layout;
use crate::tools;

/// What a bot whose page changed type hears with its next message; there
/// too until then, its session starts again (with that type's tools)
/// before that message.
fn style_notes() -> &'static Mutex<HashMap<String, String>> {
    static NOTES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    NOTES.get_or_init(Mutex::default)
}

/// The style asked for, by its name or an older layout's: `list` for
/// checklist, cards and plan (one List page in the app), `trail` for a
/// trip, `calendar` for a tracker, `reader`.
fn style_of(asked: &str) -> Option<&'static str> {
    Some(match asked.trim().to_lowercase().as_str() {
        "list" | "checklist" | "cards" | "plan" => "list",
        "trip" | "trail" | "itinerary" => "trail",
        "tracker" | "calendar" | "log" => "calendar",
        "reader" | "documents" => "reader",
        _ => return None,
    })
}

/// Whether a page kept as `kind` and shown as `layout` is the List page.
fn is_list(kind: &str, layout: &str) -> bool {
    kind == "list" && layout == "checklist"
}

/// A layout as the chat says it: "a list", "a trip".
fn named(layout: &str) -> &'static str {
    match layout {
        "trail" => "a trip",
        "calendar" => "a tracker",
        "reader" => "a reader",
        _ => "a list",
    }
}

/// The page's tab name for each style ("Plan" becomes "Trip").
fn tab_name(layout: &str) -> &'static str {
    match layout {
        "trail" => "Trip",
        "reader" => "Reader",
        "calendar" => "Tracker",
        _ => "To-do",
    }
}

/// Whether a page's name is a generic one oxbot may rename with its style
/// (a name the person chose, like "Itinerary", is kept).
fn generic_name(view: Option<&str>) -> bool {
    view.is_none_or(|v| {
        ["plan", "list", "to-do", "todo", "checklist", "cards", "trail", "trip", "reader", "calendar", "tracker", "log", "page", "documents"]
            .contains(&v.trim().to_lowercase().as_str())
    })
}

/// What a style looks like, in a few words, for the person and the bot.
fn looks(layout: &str) -> &'static str {
    match layout {
        "trail" => "day by day, stops in order",
        "reader" => "pages to read",
        "calendar" => "a log by day, with each day's totals",
        _ => "everything on one page: to-dos with tick boxes, grouped by date, open ones first",
    }
}

/// What a list page says when a list is asked for again.
const ALREADY_A_LIST: &str = "already shows as a list: checklists, cards and plans are one List page now, \
    which shows tick boxes, dates, progress and pictures from what's on it";

/// What the type's tools are, for the bot's note.
fn tools_of(kind: &str) -> &'static str {
    match kind {
        "list" => "list_add, list_get and list_remove",
        "plan" => "plan_add, plan_get and plan_remove",
        "log" => "log_add, log_get and log_remove",
        _ => "doc_add, doc_list, doc_read and doc_remove",
    }
}

impl Hub {
    /// Every list-like page is one To-do: a plan (not a trip) or cards
    /// page moves into list items shown as a checklist, keeping days,
    /// times and ticks (`Store::restyle_page`). A plan with dates groups
    /// by week. Runs at start and when a page moves into rows; does
    /// nothing once a page is a To-do. The bot hears it with its next
    /// message, in a session with the list tools.
    pub(super) fn one_to_do(&self, bot: &BotId) {
        let Ok(Some(page)) = self.store.bot_page(bot.as_str()) else { return };
        let plan = page.kind == "plan" && page.layout != "trail";
        let cards = page.kind == "list" && page.layout != "checklist";
        if !plan && !cards {
            return;
        }
        let done = match self.store.restyle_page(bot.as_str(), "checklist") {
            Ok(done) => done,
            Err(err) => {
                tracing::warn!(%bot, %err, "couldn't make the page a To-do");
                return;
            }
        };
        tracing::info!(%bot, from = %done.from, moved = done.moved, "page is now a To-do");
        if plan {
            let dated = self.store.list_items(bot.as_str(), None).is_ok_and(|items| items.iter().any(|i| i.due.is_some()));
            if dated && let Ok(Some(mut page)) = self.store.bot_page(bot.as_str()) {
                let mut extra = if page.extra.is_object() { page.extra.clone() } else { serde_json::json!({}) };
                if extra.get("group").is_none() {
                    extra["group"] = serde_json::json!("week");
                    page.extra = extra;
                    let _ = self.store.set_bot_page(bot.as_str(), &page);
                }
            }
        }
        if done.kind != done.from_kind {
            let note = "[oxbot] Your page is now a To-do (kept as a list): everything on it was moved over, \
                 with its dates, times and ticks, so read it again with list_get. Keep it with list_add, list_get \
                 and list_remove from now on; if your instructions name a plan, cards or other page tools, these \
                 take their place."
                .to_owned();
            style_notes().lock().unwrap_or_else(PoisonError::into_inner).insert(bot.to_string(), note);
        }
        self.page_rows_changed(bot);
    }

    /// [`Hub::one_to_do`] for every bot, at start.
    pub(super) fn all_to_dos(&self) {
        let ids: Vec<BotId> = self.bots.read().unwrap_or_else(PoisonError::into_inner).keys().cloned().collect();
        for id in ids {
            self.one_to_do(&id);
        }
    }

    /// Shows bot `id`'s page as `layout` (a style: `list`, `trip`,
    /// `tracker`, `reader`, or an older layout's name), moving its rows
    /// when that's another type. Whoever may manage the bot.
    ///
    /// # Errors
    /// [`HubError::NotAllowed`] if `viewer` may not change it, it has no
    /// page, it already shows that way (a list asked for on a list), or its
    /// rows can't move (a list without dates can't be a tracker), said
    /// plainly.
    pub async fn set_page_style(&self, id: &str, layout: &str, viewer: &Viewer) -> Result<(), HubError> {
        let viewer = &*self.resolve(viewer);
        let bot = self.bot_to_manage(id, viewer)?;
        let Some(to) = self.style_target(&bot, layout).map_err(HubError::NotAllowed)? else {
            return Ok(());
        };
        self.restyle(&bot, to).map_err(HubError::NotAllowed)?;
        self.announce_bots().await;
        Ok(())
    }

    /// The Page style setting (older apps): with AI on, what `viewer` asks
    /// the bot, so it changes its page and rewrites what's on it to fit
    /// the style (sent as their message by the caller); without AI (the
    /// Family Planner), the rows move as they are, and `None`.
    ///
    /// # Errors
    /// As [`Hub::set_page_style`]: not theirs to change, no page, a style
    /// that doesn't exist, the style it already shows (a checklist, cards
    /// or plan asked for on a list), or rows that can't move.
    pub async fn page_style_request(&self, id: &str, layout: &str, viewer: &Viewer) -> Result<Option<String>, HubError> {
        let resolved = self.resolve(viewer).into_owned();
        let bot = self.bot_to_manage(id, &resolved)?;
        let Some(to) = self.style_target(&bot, layout).map_err(HubError::NotAllowed)? else {
            let already = if style_of(layout) == Some("list") { ALREADY_A_LIST.to_owned() } else { format!("already shows as {}", named(style_of(layout).unwrap_or_default())) };
            return Err(HubError::NotAllowed(format!("{}'s page {already}.", bot.name)));
        };
        if self.ai_off() {
            self.restyle(&bot, to).map_err(HubError::NotAllowed)?;
            self.announce_bots().await;
            return Ok(None);
        }
        Ok(Some(format!(
            "Please change your page to {} ({}), and rewrite what's on it so it fits that style.",
            named(to),
            looks(to)
        )))
    }

    /// The `page_style` tool, called by `bot` for whoever it's answering
    /// (`asker`): only someone who may manage the bot changes its page.
    pub(super) async fn page_style_tool(&self, bot: &BotId, asker: Option<&crate::id::PersonId>, args: &Value) -> (bool, String) {
        let Ok(b) = self.bot(bot.as_str()) else {
            return (false, "unknown bot".to_owned());
        };
        let Some(asker) = asker else {
            return (false, "Only while you answer a person in the chat; nothing was changed.".to_owned());
        };
        let viewer = self.person_viewer(Some(asker));
        if !b.manageable_by(&self.resolve(&viewer)) {
            return (false, "Only the person who added you, or the family's owner, can change your page's style; nothing was changed.".to_owned());
        }
        let wanted = tools::text_arg(args, "layout").trim().to_owned();
        let to = match self.style_target(&b, &wanted) {
            Ok(Some(to)) => to,
            Ok(None) if style_of(&wanted) == Some("list") => {
                return (true, format!("Your page {ALREADY_A_LIST}. Nothing changed; tell the person so in a few words."));
            }
            Ok(None) => return (true, format!("Your page is already {}.", named(style_of(&wanted).unwrap_or_default()))),
            Err(why) => return (false, why),
        };
        match self.restyle(&b, to) {
            Ok(None) => (true, format!("Your page is already {}.", named(to))),
            Ok(Some(_)) => {
                self.announce_bots().await;
                let kind = kind_of_layout(to).unwrap_or_default();
                (
                    true,
                    format!(
                        "Your page is now {} ({}): everything on it moved over. Tell the person in a few words what it looks like now. \
                         Your {} tools ({}) are yours from the person's next message; don't change the page again in this reply.",
                        named(to),
                        looks(to),
                        if kind == "documents" { "document" } else { kind },
                        tools_of(kind)
                    ),
                )
            }
            Err(why) => (false, why),
        }
    }

    /// The layout `bot`'s page moves to for the style `asked`: `None` when
    /// it already shows that way (any list style on a list or plan page:
    /// one List page in the app). A trip asked to be a list keeps its
    /// steps (as a plan); a reader or a tracker becomes a checklist.
    fn style_target(&self, bot: &crate::bot::Bot, asked: &str) -> Result<Option<&'static str>, String> {
        let Some(style) = style_of(asked) else {
            return Err(format!("There's no page style called {asked}. A page shows as a list, a trip, a tracker or a reader."));
        };
        // A page still in its file moves into rows first.
        self.import_page(bot);
        let Some(page) = self.store.bot_page(bot.id.as_str()).ok().flatten() else {
            return Err(format!("{} has no page.", bot.name));
        };
        Ok(match style {
            "list" if is_list(&page.kind, &page.layout) => None,
            "list" => Some("checklist"),
            other if page.layout == other => None,
            other => Some(other),
        })
    }

    /// Shows `bot`'s page as `layout`: `Ok(None)` when it already was;
    /// else the chat's line. The error is said as it is.
    fn restyle(&self, bot: &crate::bot::Bot, layout: &str) -> Result<Option<String>, String> {
        // A page still in its file moves into rows first.
        self.import_page(bot);
        if bot.view.is_none() && self.page_kind(&bot.id).is_none() {
            return Err(format!("{} has no page.", bot.name));
        }
        if self.store.bot_page(bot.id.as_str()).ok().flatten().is_some_and(|p| p.layout == layout) {
            return Ok(None);
        }
        let done = self.store.restyle_page(bot.id.as_str(), layout).map_err(|e| e.to_string())?;
        tracing::info!(bot = %bot.id, from = %done.from, to = layout, moved = done.moved, "page style changed");
        let line = format!("Page is now {}: {}.", named(layout), looks(layout));
        let _ = self.record(&bot.id, EventKind::Note { text: line.clone() });
        // Its tab follows the style, unless the person named the page.
        if generic_name(bot.view.as_deref()) {
            let _ = self.update_bot(&bot.id, |b| b.view = Some(tab_name(layout).to_owned()));
        }
        self.page_rows_changed(&bot.id);
        if done.kind != done.from_kind {
            let note = format!(
                "[oxbot] Your page is now {} (kept as {}): everything on it was moved over, so read it again with {}. \
                 Keep it with those tools from now on; if your instructions name another layout or other page tools, \
                 this one takes their place.",
                named(layout),
                if done.kind == "documents" { "documents".to_owned() } else { format!("a {}", done.kind) },
                match done.kind.as_str() {
                    "list" => "list_get",
                    "plan" => "plan_get",
                    "log" => "log_get",
                    _ => "doc_list",
                },
            );
            style_notes().lock().unwrap_or_else(PoisonError::into_inner).insert(bot.id.to_string(), note);
        }
        Ok(Some(line))
    }

    /// Whether `bot`'s page changed type since its session started: it
    /// starts again before its next message, with the new tools.
    pub(super) fn page_style_pending(bot: &BotId) -> bool {
        style_notes().lock().unwrap_or_else(PoisonError::into_inner).contains_key(bot.as_str())
    }

    /// What `bot` hears with its next message about its page's new type.
    pub(super) fn take_page_style_note(bot: &BotId) -> Option<String> {
        style_notes().lock().unwrap_or_else(PoisonError::into_inner).remove(bot.as_str())
    }
}

#[cfg(test)]
mod tests {
    use oxbot_protocol::ServerMsg;

    use super::*;
    use crate::bot::Bot;
    use crate::hub::HubConfig;
    use crate::store::{BotPage, PlanStep, Store};

    /// A hub with Sam's study planner (`name`: the notes for a bot's next
    /// message are kept by bot id, so each test has its own), a plan of
    /// two steps; Jay is the owner, Ann someone else.
    fn study(name: &str) -> (tempfile::TempDir, std::sync::Arc<Hub>, BotId, [crate::id::PersonId; 3]) {
        let tmp = tempfile::tempdir().unwrap();
        let central = Bot::create(tmp.path(), BotId::new("assistant").unwrap(), "Assistant", "").unwrap();
        let id = BotId::new(name.to_owned()).unwrap();
        let bot = Bot::create(tmp.path(), id.clone(), "Math Study Planner", "").unwrap();
        let hub = Hub::new(vec![central, bot], Store::open_in_memory().unwrap(), HubConfig::new(tmp.path()));
        let jay = hub.owner_person("Jay").unwrap();
        let (sam, _) = hub.store.find_or_create_person("Sam").unwrap();
        let (ann, _) = hub.store.find_or_create_person("Ann").unwrap();
        hub.update_bot(&id, |b| {
            b.owner = Some(sam.id.clone());
            b.view = Some("Plan".into());
        })
        .unwrap();
        let page = BotPage {
            kind: "plan".into(),
            layout: "plan".into(),
            title: "Math Study Planner".into(),
            subtitle: String::new(),
            target: None,
            unit: String::new(),
            extra: Value::Null,
        };
        hub.store.set_bot_page(id.as_str(), &page).unwrap();
        for (title, done) in [("Fractions", Some(true)), ("Decimals", Some(false))] {
            let step = PlanStep { day: "2026-12-14".into(), title: title.into(), done, ..PlanStep::default() };
            hub.store.put_plan_step(id.as_str(), &step).unwrap();
        }
        // As at the next start: the plan is a To-do now.
        hub.one_to_do(&id);
        let _ = Hub::take_page_style_note(&id);
        (tmp, hub, id, [jay.id, sam.id, ann.id])
    }

    fn notes(hub: &Hub, id: &BotId) -> Vec<String> {
        hub.store
            .history_page(id, None, 20)
            .unwrap()
            .events
            .into_iter()
            .filter_map(|e| match e.kind {
                EventKind::Note { text } => Some(text),
                _ => None,
            })
            .collect()
    }


    fn layout(hub: &Hub, id: &BotId) -> String {
        hub.store.bot_page(id.as_str()).unwrap().unwrap().layout
    }

    #[tokio::test]
    async fn plans_and_cards_become_one_to_do_and_trips_stay() {
        let (_tmp, hub, id, _) = study("study-migrate");
        // study() made its plan a To-do: steps to dated to-dos, by week.
        let page = hub.store.bot_page(id.as_str()).unwrap().unwrap();
        assert_eq!((page.kind.as_str(), page.layout.as_str()), ("list", "checklist"));
        assert_eq!(page.extra["group"], "week");
        let items = hub.store.list_items(id.as_str(), None).unwrap();
        let got: Vec<(&str, &str, Option<&str>)> = items.iter().map(|i| (i.title.as_str(), i.status.as_str(), i.due.as_deref())).collect();
        assert_eq!(got, [("Fractions", "done", Some("2026-12-14")), ("Decimals", "todo", Some("2026-12-14"))]);
        // Again: nothing to do.
        hub.one_to_do(&id);
        assert!(!Hub::page_style_pending(&id));

        // Cards become a checklist (rows stay); a trip stays a trip.
        let mut page = hub.store.bot_page(id.as_str()).unwrap().unwrap();
        page.layout = "cards".into();
        hub.store.set_bot_page(id.as_str(), &page).unwrap();
        hub.one_to_do(&id);
        assert_eq!(layout(&hub, &id), "checklist");
        assert!(!Hub::page_style_pending(&id), "still a list: the tools stay");
        hub.store.restyle_page(id.as_str(), "trail").unwrap();
        hub.one_to_do(&id);
        assert_eq!(layout(&hub, &id), "trail");
    }

    #[tokio::test]
    async fn a_named_page_keeps_its_name_and_the_setting_asks_the_bot() {
        let (_tmp, hub, id, [jay, _, ann]) = study("study-named");
        hub.update_bot(&id, |b| b.view = Some("Goals".into())).unwrap();
        let jay = Viewer::person(jay, "Jay", false);
        hub.set_page_style(id.as_str(), "trip", &jay).await.unwrap();
        assert_eq!(layout(&hub, &id), "trail");
        assert_eq!(hub.bot(id.as_str()).unwrap().view.as_deref(), Some("Goals"), "a name they chose stays");

        // With AI, the setting (older apps) becomes their request to the
        // bot, which changes the page and rewrites it to fit; nothing
        // moves yet. A trip asked to be cards is a real change: a list.
        let ask = hub.page_style_request(id.as_str(), "cards", &jay).await.unwrap().unwrap();
        assert!(ask.contains("change your page to a list") && ask.contains("rewrite"), "{ask}");
        assert_eq!(layout(&hub, &id), "trail");
        // On a list, checklist, cards and plan are the same page: the
        // person is told so, and the bot isn't asked.
        hub.set_page_style(id.as_str(), "list", &jay).await.unwrap();
        assert_eq!((hub.page_kind(&id).as_deref(), layout(&hub, &id).as_str()), (Some("list"), "checklist"), "the trip's steps are to-dos");
        for old in ["checklist", "cards", "plan", "list"] {
            let err = hub.page_style_request(id.as_str(), old, &jay).await.unwrap_err();
            assert!(err.shown().contains("already shows as a list"), "{old}: {}", err.shown());
        }
        // Still only for whoever may manage the bot, and only real styles.
        let ann = Viewer::person(ann, "Ann", false);
        assert!(hub.page_style_request(id.as_str(), "trip", &ann).await.is_err());
        assert!(hub.page_style_request(id.as_str(), "poster", &jay).await.is_err());
    }

    #[tokio::test]
    async fn whoever_may_manage_the_bot_changes_its_page_style() {
        let (_tmp, hub, id, [jay, sam, ann]) = study("study-settings");
        let ann = Viewer::person(ann, "Ann", false);
        let err = hub.set_page_style(id.as_str(), "tracker", &ann).await.unwrap_err();
        assert!(matches!(err, HubError::NotAllowed(_)), "{err:?}");
        assert_eq!(hub.page_kind(&id).as_deref(), Some("list"), "nothing changed");

        // A To-do is already a list: a checklist or cards changes nothing.
        let sam = Viewer::person(sam, "Sam", false);
        for old in ["checklist", "cards"] {
            hub.set_page_style(id.as_str(), old, &sam).await.unwrap();
        }
        assert_eq!((hub.page_kind(&id).as_deref(), layout(&hub, &id).as_str()), (Some("list"), "checklist"));
        assert!(notes(&hub, &id).is_empty() && !Hub::page_style_pending(&id));

        // A tracker is a real change: dated steps become a log.
        let mut updates = hub.updates.subscribe();
        hub.set_page_style(id.as_str(), "tracker", &sam).await.unwrap();
        assert_eq!(hub.page_kind(&id).as_deref(), Some("log"));
        assert_eq!(notes(&hub, &id), ["Page is now a tracker: a log by day, with each day's totals."]);
        assert_eq!(hub.bot(id.as_str()).unwrap().view.as_deref(), Some("Tracker"), "its tab follows the style");
        let mut changed = false;
        while let Ok(msg) = updates.try_recv() {
            changed |= matches!(msg, ServerMsg::BotViewChanged { ref bot } if bot == id.as_str());
        }
        assert!(changed, "the apps showing it hear");
        // Its next message starts a session with the log tools, and says why.
        assert!(Hub::page_style_pending(&id));
        let note = Hub::take_page_style_note(&id).unwrap();
        assert!(note.contains("now a tracker") && note.contains("log_get"), "{note}");

        // The owner may too; the same style again changes nothing; any
        // list style makes a log a list (kept as a checklist, which the
        // app draws as its List page).
        let jay = Viewer::person(jay, "Jay", false);
        hub.set_page_style(id.as_str(), "calendar", &jay).await.unwrap();
        assert_eq!(notes(&hub, &id).len(), 1);
        hub.set_page_style(id.as_str(), "cards", &jay).await.unwrap();
        assert_eq!((hub.page_kind(&id).as_deref(), layout(&hub, &id).as_str()), (Some("list"), "checklist"));
        assert_eq!(hub.bot(id.as_str()).unwrap().view.as_deref(), Some("To-do"));
        assert!(notes(&hub, &id).last().is_some_and(|n| n.starts_with("Page is now a list: ")), "{:?}", notes(&hub, &id));
        let _ = Hub::take_page_style_note(&id);
        let err = hub.set_page_style(id.as_str(), "poster", &jay).await.unwrap_err();
        assert!(err.shown().contains("a list, a trip, a tracker or a reader"), "{}", err.shown());
    }

    #[tokio::test]
    async fn the_page_style_tool_works_for_whoever_may_manage_the_bot() {
        let (_tmp, hub, id, [jay, _sam, ann]) = study("study-tool");
        let to = |layout: &str| serde_json::json!({ "layout": layout });
        let (ok, said) = hub.page_style_tool(&id, None, &to("trip")).await;
        assert!(!ok, "a scheduled turn has nobody asking: {said}");
        let (ok, said) = hub.page_style_tool(&id, Some(&ann), &to("trip")).await;
        assert!(!ok && said.contains("nothing was changed"), "{said}");
        assert_eq!(layout(&hub, &id), "checklist");

        // Checklist, cards or a list on a To-do: the same page.
        for old in ["checklist", "cards", "list"] {
            let (ok, said) = hub.page_style_tool(&id, Some(&jay), &to(old)).await;
            assert!(ok && said.contains("already shows as a list") && said.contains("Nothing changed"), "{old}: {said}");
        }
        assert_eq!((hub.page_kind(&id).as_deref(), layout(&hub, &id).as_str()), (Some("list"), "checklist"));
        assert_eq!(notes(&hub, &id), Vec::<String>::new());

        // A trip is a real change, and back to a list again.
        let (ok, said) = hub.page_style_tool(&id, Some(&jay), &to("trip")).await;
        assert!(ok && said.contains("now a trip") && said.contains("plan_add"), "{said}");
        assert_eq!(layout(&hub, &id), "trail");
        let (ok, said) = hub.page_style_tool(&id, Some(&jay), &to("list")).await;
        assert!(ok && said.contains("now a list"), "{said}");
        assert_eq!(layout(&hub, &id), "checklist");
        assert!(Hub::page_style_pending(&id), "steps to to-dos: the list tools");
        let _ = Hub::take_page_style_note(&id);

        // An undated to-do can't be on a tracker: said plainly, nothing moved.
        hub.store.put_list_item(id.as_str(), &crate::store::ListItem { title: "Read ch. 3".into(), status: "todo".into(), ..Default::default() }).unwrap();
        let (ok, said) = hub.page_style_tool(&id, Some(&jay), &to("tracker")).await;
        assert!(!ok && said.contains("no date"), "{said}");
        assert_eq!(hub.store.list_items(id.as_str(), None).unwrap().len(), 3);

        // The bot is given the tool with its page's tools, and only then,
        // with the four styles.
        let set = tools::ToolSet { lists: true, ..tools::ToolSet::default() };
        assert!(set.has(tools::PAGE_STYLE_TOOL));
        let specs = tools::specs(set);
        let spec = specs.iter().find(|s| s.name == tools::full_name(tools::PAGE_STYLE_TOOL)).unwrap();
        assert_eq!(spec.parameters["properties"]["layout"]["enum"], serde_json::json!(["list", "trip", "tracker", "reader"]));
        assert!(!tools::ToolSet::default().has(tools::PAGE_STYLE_TOOL));
    }
}
