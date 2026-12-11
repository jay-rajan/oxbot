//! Switching how a bot's page shows (Bot settings → Page style, or the
//! bot's `page_style` tool when the person asks it): its rows move to the
//! layout's type (`Store::restyle_page`), every device shows the new
//! page, the chat says so, and the bot hears it with its next message, in
//! a session started with the new type's tools.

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

/// A layout as the chat says it: "a checklist", "cards".
fn named(layout: &str) -> String {
    if layout == "cards" { "cards".to_owned() } else { format!("a {layout}") }
}

/// The page's tab name for each style ("Plan" becomes "Checklist").
fn tab_name(layout: &str) -> &'static str {
    match layout {
        "checklist" => "Checklist",
        "cards" => "Cards",
        "trail" => "Trail",
        "reader" => "Reader",
        "calendar" => "Calendar",
        _ => "Plan",
    }
}

/// Whether a page's name is a generic one oxbot may rename with its style
/// (a name the person chose, like "Itinerary", is kept).
fn generic_name(view: Option<&str>) -> bool {
    view.is_none_or(|v| {
        ["plan", "list", "checklist", "cards", "trail", "reader", "calendar", "log", "page", "documents"]
            .contains(&v.trim().to_lowercase().as_str())
    })
}

/// What a style looks like, in a few words, for the person and the bot.
fn looks(layout: &str) -> &'static str {
    match layout {
        "checklist" => "everything on one page with tick boxes, open things and the soonest dates first",
        "cards" => "each list on its own tab, pictures shown big",
        "plan" => "steps toward a goal, with progress and dates",
        "trail" => "day by day, stops in order",
        "reader" => "pages to read",
        "calendar" => "a log by day, with each day's totals",
        _ => "",
    }
}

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
    /// Shows bot `id`'s page as `layout` (`checklist`, `cards`, `plan`,
    /// `trail`, `reader`, `calendar`), moving its rows when that's another
    /// type. Whoever may manage the bot.
    ///
    /// # Errors
    /// [`HubError::NotAllowed`] if `viewer` may not change it, it has no
    /// page, or its rows can't move (a list without dates can't be a
    /// calendar), said plainly.
    pub async fn set_page_style(&self, id: &str, layout: &str, viewer: &Viewer) -> Result<(), HubError> {
        let viewer = &*self.resolve(viewer);
        let bot = self.bot_to_manage(id, viewer)?;
        self.restyle(&bot, layout).map_err(HubError::NotAllowed)?;
        self.announce_bots().await;
        Ok(())
    }

    /// The Page style setting: with AI on, what `viewer` asks the bot, so
    /// it changes its page and rewrites what's on it to fit the style
    /// (sent as their message by the caller); without AI (the Family
    /// Planner), the rows move as they are, and `None`.
    ///
    /// # Errors
    /// As [`Hub::set_page_style`]: not theirs to change, no page, a style
    /// that doesn't exist, or rows that can't move.
    pub async fn page_style_request(&self, id: &str, layout: &str, viewer: &Viewer) -> Result<Option<String>, HubError> {
        let resolved = self.resolve(viewer).into_owned();
        let bot = self.bot_to_manage(id, &resolved)?;
        if kind_of_layout(layout).is_none() {
            return Err(HubError::NotAllowed(format!("There's no page style called {layout}.")));
        }
        if bot.view.is_none() && self.page_kind(&bot.id).is_none() {
            return Err(HubError::NotAllowed(format!("{} has no page.", bot.name)));
        }
        if self.ai_off() {
            self.set_page_style(id, layout, viewer).await?;
            return Ok(None);
        }
        Ok(Some(format!(
            "Please change your page to {} ({}), and rewrite what's on it so it fits that style.",
            named(layout),
            looks(layout)
        )))
    }

    /// The `page_style` tool, called by `bot` for whoever it's answering
    /// (`asker`): only someone who may manage the bot changes its page.
    pub(super) async fn page_style_tool(&self, bot: &BotId, asker: Option<&crate::id::PersonId>, args: &Value) -> (bool, String) {
        let Ok(b) = self.bot(bot.as_str()) else {
            return (false, "unknown bot".to_owned());
        };
        let Some(asker) = asker else {
            return (false, "Only when a person asks you to in the chat; nothing was changed.".to_owned());
        };
        let viewer = self.person_viewer(Some(asker));
        if !b.manageable_by(&self.resolve(&viewer)) {
            return (false, "Only the person who added you, or the family's owner, can change your page's style; nothing was changed.".to_owned());
        }
        let layout = tools::text_arg(args, "layout").trim().to_owned();
        match self.restyle(&b, &layout) {
            Ok(None) => (true, format!("Your page is already {}.", named(&layout))),
            Ok(Some(_)) => {
                self.announce_bots().await;
                let kind = kind_of_layout(&layout).unwrap_or_default();
                (
                    true,
                    format!(
                        "Your page is now {} ({}): everything on it moved over. Tell the person in a few words what it looks like now. \
                         Your {} tools ({}) are yours from the person's next message; don't change the page again in this reply.",
                        named(&layout),
                        looks(&layout),
                        if kind == "documents" { "document" } else { kind },
                        tools_of(kind)
                    ),
                )
            }
            Err(why) => (false, why),
        }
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
    use crate::store::{BotPage, ListItem, PlanStep, Store};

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

    #[tokio::test]
        async fn a_named_page_keeps_its_name_and_the_setting_asks_the_bot() {
        let (_tmp, hub, id, [jay, _, ann]) = study("study-named");
        hub.update_bot(&id, |b| b.view = Some("Goals".into())).unwrap();
        let jay = Viewer::person(jay, "Jay", false);
        hub.set_page_style(id.as_str(), "checklist", &jay).await.unwrap();
        assert_eq!(hub.bot(id.as_str()).unwrap().view.as_deref(), Some("Goals"), "a name they chose stays");

        // With AI, the setting becomes their request to the bot, which
        // changes the page and rewrites it to fit; nothing moves yet.
        let ask = hub.page_style_request(id.as_str(), "plan", &jay).await.unwrap().unwrap();
        assert!(ask.contains("change your page to a plan") && ask.contains("rewrite"), "{ask}");
        assert_eq!(hub.page_kind(&id).as_deref(), Some("list"));
        // Still only for whoever may manage the bot, and only real styles.
        let ann = Viewer::person(ann, "Ann", false);
        assert!(hub.page_style_request(id.as_str(), "plan", &ann).await.is_err());
        assert!(hub.page_style_request(id.as_str(), "poster", &jay).await.is_err());
    }

#[tokio::test]
    async fn whoever_may_manage_the_bot_changes_its_page_style() {
        let (_tmp, hub, id, [jay, sam, ann]) = study("study-settings");
        let ann = Viewer::person(ann, "Ann", false);
        let err = hub.set_page_style(id.as_str(), "checklist", &ann).await.unwrap_err();
        assert!(matches!(err, HubError::NotAllowed(_)), "{err:?}");
        assert_eq!(hub.page_kind(&id).as_deref(), Some("plan"), "nothing changed");

        let mut updates = hub.updates.subscribe();
        hub.set_page_style(id.as_str(), "checklist", &Viewer::person(sam, "Sam", false)).await.unwrap();
        assert_eq!(hub.page_kind(&id).as_deref(), Some("list"));
        let items = hub.store.list_items(id.as_str(), None).unwrap();
        assert_eq!(
            items.iter().map(|i| (i.title.as_str(), i.status.as_str())).collect::<Vec<_>>(),
            [("Fractions", "done"), ("Decimals", "todo")]
        );
        assert_eq!(
            notes(&hub, &id),
            ["Page is now a checklist: everything on one page with tick boxes, open things and the soonest dates first."]
        );
        assert_eq!(hub.bot(id.as_str()).unwrap().view.as_deref(), Some("Checklist"), "its tab follows the style");
        let mut changed = false;
        while let Ok(msg) = updates.try_recv() {
            changed |= matches!(msg, ServerMsg::BotViewChanged { ref bot } if bot == id.as_str());
        }
        assert!(changed, "the apps showing it hear");
        // Its next message starts a session with the list tools, and says why.
        assert!(Hub::page_style_pending(&id));
        let note = Hub::take_page_style_note(&id).unwrap();
        assert!(note.contains("now a checklist") && note.contains("list_get"), "{note}");

        // The owner may too; the same style again changes nothing.
        let jay = Viewer::person(jay, "Jay", false);
        hub.set_page_style(id.as_str(), "checklist", &jay).await.unwrap();
        assert_eq!(notes(&hub, &id).len(), 1);
        hub.set_page_style(id.as_str(), "cards", &jay).await.unwrap();
        assert!(!Hub::page_style_pending(&id), "the same type: the tools stay");
        assert_eq!(
            notes(&hub, &id).last().map(String::as_str),
            Some("Page is now cards: each list on its own tab, pictures shown big.")
        );
        let err = hub.set_page_style(id.as_str(), "poster", &jay).await.unwrap_err();
        assert!(err.shown().contains("checklist, cards"), "{}", err.shown());
    }

    #[tokio::test]
    async fn the_page_style_tool_works_for_whoever_may_manage_the_bot() {
        let (_tmp, hub, id, [jay, _sam, ann]) = study("study-tool");
        let to = |layout: &str| serde_json::json!({ "layout": layout });
        let (ok, said) = hub.page_style_tool(&id, None, &to("checklist")).await;
        assert!(!ok, "a scheduled turn has nobody asking: {said}");
        let (ok, said) = hub.page_style_tool(&id, Some(&ann), &to("checklist")).await;
        assert!(!ok && said.contains("nothing was changed"), "{said}");
        assert_eq!(hub.page_kind(&id).as_deref(), Some("plan"));

        let (ok, said) = hub.page_style_tool(&id, Some(&jay), &to("checklist")).await;
        assert!(ok, "{said}");
        assert!(said.contains("list_add"), "{said}");
        assert_eq!(hub.page_kind(&id).as_deref(), Some("list"));
        let _ = Hub::take_page_style_note(&id);

        // A list without dates can't be a calendar: said plainly, nothing moved.
        hub.store.put_list_item(id.as_str(), &ListItem { title: "Read ch. 3".into(), ..ListItem::default() }).unwrap();
        let (ok, said) = hub.page_style_tool(&id, Some(&jay), &to("calendar")).await;
        assert!(!ok && said.contains("no date"), "{said}");
        assert_eq!(hub.store.list_items(id.as_str(), None).unwrap().len(), 3);

        // The bot is given the tool with its page's tools, and only then.
        let set = tools::ToolSet { lists: true, ..tools::ToolSet::default() };
        assert!(set.has(tools::PAGE_STYLE_TOOL));
        let names: Vec<String> = tools::specs(set).into_iter().map(|s| s.name).collect();
        assert!(names.contains(&tools::full_name(tools::PAGE_STYLE_TOOL)), "{names:?}");
        assert!(!tools::ToolSet::default().has(tools::PAGE_STYLE_TOOL));
    }
}
