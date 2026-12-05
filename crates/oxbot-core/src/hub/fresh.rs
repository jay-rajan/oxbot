//! Fresh starts: a bot that comes back after a long quiet gap starts a new
//! conversation instead of carrying a long old one into every request.
//!
//! - Before a bot's session stops for being idle, the bot gets one quiet
//!   turn to save what it learned to its notes (`remember`). Nothing of
//!   that turn shows in the chat; notes are saved in place.
//! - Its next turn, if it comes after the household's gap ([`PREF_FRESH_AFTER`],
//!   never unless the household sets one), starts a new conversation: its
//!   instructions, its notes and a short recap of the chat so far. If the
//!   quiet turn didn't happen (oxbot was closed, the Mac slept), it runs
//!   first, so nothing learned is lost.
//! - The browser keeps its sign-ins and may keep the bot's tabs: the new
//!   conversation is told to look at the pages again before using them.

use std::sync::Arc;
use std::time::Duration;

use oxbot_engine::TurnInput;
use tokio::sync::oneshot;

use super::engines::ChainOrigin;
use super::{Hub, HubError, lock};
use crate::bot::Bot;
use crate::id::BotId;
use crate::store::now_ms;

/// The household setting: hours a bot may be quiet before its next turn
/// starts a new conversation (`0`: never).
pub const PREF_FRESH_AFTER: &str = "fresh_after_hours";
/// Unless the household changed it: never. A bot keeps one conversation,
/// across idle stops and the home's sleep, and Codex compresses its older
/// part when it grows long, so what was said hours ago (a meal plan's
/// suggestions, then "add them to groceries") is still there. A fresh start
/// kept only a short recap and lost it.
pub const DEFAULT_FRESH_AFTER_HOURS: u32 = 0;
/// The gaps Settings offers, in hours (`0`: never).
pub const FRESH_AFTER_CHOICES: [u32; 7] = [1, 3, 6, 12, 24, 48, 0];

/// The longest a quiet turn may take.
const WRAP_UP_LIMIT: Duration = Duration::from_mins(3);

/// What a bot is told in its quiet turn.
const WRAP_UP: &str = "[oxbot] This conversation is closing; your next one starts fresh with only your \
    instructions, your notes and a short recap of the chat. If someone asked you to remember something, or \
    you learned something lasting about your job, that isn't in your notes yet, save it now with remember (one \
    short fact each); if a note is wrong, remove it with forget. Don't use the browser or any other tool. Then reply with the single word: done.";

impl Hub {
    /// Hours a bot may be quiet before it starts a new conversation (`0`:
    /// never).
    #[must_use]
    pub fn fresh_after_hours(&self) -> u32 {
        self.store
            .pref(PREF_FRESH_AFTER)
            .ok()
            .flatten()
            .and_then(|v| v.trim().parse().ok())
            .filter(|h| FRESH_AFTER_CHOICES.contains(h))
            .unwrap_or(DEFAULT_FRESH_AFTER_HOURS)
    }

    /// Sets the household's gap (one of [`FRESH_AFTER_CHOICES`]).
    ///
    /// # Errors
    /// Fails for another number, or if the store fails.
    pub fn set_fresh_after_hours(&self, hours: u32) -> Result<(), HubError> {
        if !FRESH_AFTER_CHOICES.contains(&hours) {
            return Err(HubError::NotAllowed(
                "Pick 1, 3, 6, 12, 24 or 48 hours, or never.".to_owned(),
            ));
        }
        self.store.set_pref(PREF_FRESH_AFTER, &hours.to_string())?;
        Ok(())
    }

    /// When `bot`'s saved conversation last had a turn, if it has one.
    fn last_turn_ms(&self, bot: &BotId) -> Option<i64> {
        let saved = self.store.session(bot).ok()??;
        self.store.session_last_ms(&saved.id).ok()?
    }

    /// How long `bot` has been quiet, if that's past the household's gap:
    /// its next turn starts a new conversation.
    pub(super) fn fresh_due(&self, bot: &BotId) -> Option<Duration> {
        let hours = self.fresh_after_hours();
        if hours == 0 {
            return None;
        }
        let quiet = now_ms().saturating_sub(self.last_turn_ms(bot)?);
        let quiet = Duration::from_millis(u64::try_from(quiet).unwrap_or(0));
        (quiet >= Duration::from_secs(u64::from(hours) * 3600)).then_some(quiet)
    }

    /// Whether `bot`'s conversation had turns since it last saved what it
    /// learned.
    pub(super) fn needs_wrap_up(&self, bot: &BotId) -> bool {
        if super::trials::is_trial(bot) {
            return false;
        }
        let Some(last) = self.last_turn_ms(bot) else {
            return false;
        };
        self.store
            .session_wrapped_up(bot)
            .ok()
            .flatten()
            .is_none_or(|wrapped| wrapped < last)
    }

    /// Before a turn for `bot` with no running session: whether to start a
    /// new conversation (how long it was quiet), after the old one saved
    /// what it learned if it hadn't. The caller has claimed the bot.
    pub(super) async fn fresh_start(
        self: &Arc<Self>,
        bot: &Bot,
        running: bool,
    ) -> Option<Duration> {
        // By the clock, not by how long the session has been open: a home
        // that slept with a conversation open wakes with it still there.
        let quiet = self.fresh_due(&bot.id)?;
        if running && self.runtimes.lock().await.get(&bot.id).is_some_and(|r| r.busy) {
            return None;
        }
        if self.needs_wrap_up(&bot.id) {
            self.wrap_up_claimed(bot).await;
            self.stop_session(&bot.id).await;
        }
        Some(quiet)
    }

    /// Engine events of a quiet turn (see the module docs), handled here;
    /// any other event is given back.
    pub(super) async fn quiet_event(
        self: &Arc<Self>,
        bot: &BotId,
        event: oxbot_engine::EngineEvent,
    ) -> Option<oxbot_engine::EngineEvent> {
        use oxbot_engine::EngineEvent;
        if !self.is_quiet(bot).await {
            return Some(event);
        }
        match event {
            // Nothing shows: what the tools record themselves is the trace.
            EngineEvent::Note(_) | EngineEvent::TextDelta(_) | EngineEvent::Activity(_) => {}
            EngineEvent::Assistant { tool_uses, .. } => self.tools_called(bot, &tool_uses).await,
            EngineEvent::ToolResult { tool_use_id, text } => {
                self.tool_result(bot, &tool_use_id, &text).await;
            }
            EngineEvent::TurnDone { ok, .. } => self.quiet_turn_done(bot, ok).await,
            other => return Some(other),
        }
        None
    }

    /// Whether `bot`'s running turn is a quiet one.
    pub(super) async fn is_quiet(&self, bot: &BotId) -> bool {
        self.runtimes
            .lock()
            .await
            .get(bot)
            .is_some_and(|r| r.quiet.is_some())
    }

    /// A quiet turn ended: the bot is free again, and whoever waits is told.
    pub(super) async fn quiet_turn_done(self: &Arc<Self>, bot: &BotId, ok: bool) {
        self.deny_open_approvals(bot);
        self.cancel_sign_ins(bot);
        if let Some(runtime) = self.runtimes.lock().await.get_mut(bot) {
            runtime.busy = false;
            runtime.permit = None;
            runtime.meter = super::looped::TurnMeter::default();
            Self::release_browser(bot, runtime);
            if let Some(done) = runtime.quiet.take() {
                let _ = done.send(ok);
            }
        }
        self.announce_bots().await;
    }

    /// The quiet turn: `bot` saves what it learned to its notes. The caller
    /// has claimed the bot. Returns whether it finished.
    pub(super) async fn wrap_up_claimed(self: &Arc<Self>, bot: &Bot) -> bool {
        if !self.runtimes.lock().await.contains_key(&bot.id) {
            // Its saved conversation, as it was (never a new one).
            match self
                .start_session_with(bot, super::session::SessionOverrides::default())
                .await
            {
                Ok(runtime) => {
                    self.runtimes.lock().await.insert(bot.id.clone(), runtime);
                }
                Err(err) => {
                    tracing::info!(bot = %bot.id, %err, "couldn't wrap up its conversation");
                    return false;
                }
            }
        }
        let (done, ended) = oneshot::channel();
        let sent = {
            let mut runtimes = self.runtimes.lock().await;
            let Some(runtime) = runtimes.get_mut(&bot.id) else {
                return false;
            };
            let origin = ChainOrigin::default();
            let turn = TurnInput {
                text: WRAP_UP.to_owned(),
                user_seq: 0,
                person: None,
                origin: serde_json::to_value(&origin).unwrap_or_default(),
                images: Vec::new(),
            };
            runtime.quiet = Some(done);
            runtime.busy = true;
            // No browsing in this turn: the gate refuses it after a Stop.
            runtime.plan_ok = false;
            runtime.plan_stopped = true;
            runtime.origin = origin;
            runtime.turn_taint = None;
            runtime.last_active = std::time::Instant::now();
            let sent = runtime.session.send(turn).await;
            if sent.is_err() {
                runtime.quiet = None;
                runtime.busy = false;
            }
            sent
        };
        if let Err(err) = sent {
            tracing::info!(bot = %bot.id, %err, "couldn't wrap up its conversation");
            return false;
        }
        let ok = if let Ok(Ok(ok)) = tokio::time::timeout(WRAP_UP_LIMIT, ended).await {
            ok
        } else {
            tracing::info!(bot = %bot.id, "its wrap-up took too long; stopping it");
            let _ = self.cancel(bot.id.as_str()).await;
            false
        };
        if ok {
            tracing::info!(bot = %bot.id, "saved what it learned before going quiet");
            // A stronger model moves what every bot should know up to the
            // family's memory.
            self.sort_notes_into_family(bot).await;
            if let Err(err) = self.store.set_session_wrapped_up(&bot.id, now_ms()) {
                tracing::warn!(bot = %bot.id, %err, "couldn't note the wrap-up");
            }
        }
        ok
    }

    /// Before the home goes to sleep: every bot with a conversation open
    /// saves what it learned (if it chatted since it last did), and its
    /// conversation closes, so nothing is lost while the home sleeps and
    /// the next message after a long gap starts fresh without waiting for
    /// a wrap-up. Bots working, or waiting on someone, are left as they
    /// are. How many wrapped up.
    pub async fn wrap_up_before_sleep(self: &Arc<Self>) -> usize {
        let waiting: std::collections::HashSet<String> = self
            .pending_approvals()
            .into_iter()
            .map(|a| a.bot)
            .chain(self.pending_sign_ins().into_iter().map(|r| r.bot))
            .collect();
        let open: Vec<BotId> = self
            .runtimes
            .lock()
            .await
            .iter()
            .filter(|(id, r)| !r.busy && !waiting.contains(id.as_str()))
            .map(|(id, _)| id.clone())
            .collect();
        let mut wrapped = 0;
        for id in open {
            if lock(&self.starting).contains(&id) {
                continue;
            }
            if self.needs_wrap_up(&id) {
                Arc::clone(self).wrap_up_then_stop(id).await;
                wrapped += 1;
            } else {
                self.stop_session(&id).await;
            }
        }
        if wrapped > 0 {
            tracing::info!(wrapped, "bots saved what they learned before the home sleeps");
        }
        wrapped
    }

    /// From the idle sweep: `bot` saves what it learned, then its session
    /// stops, unless a message came meanwhile.
    pub(super) async fn wrap_up_then_stop(self: Arc<Self>, id: BotId) {
        let Ok(permit) = Arc::clone(&self.turns).acquire_owned().await else {
            return;
        };
        if self.claim(&id).await.is_err() {
            return;
        }
        if let Ok(bot) = self.bot(id.as_str()) {
            self.wrap_up_claimed(&bot).await;
        }
        lock(&self.starting).remove(&id);
        drop(permit);
        let waiting = lock(&self.queued).get(&id).is_some_and(|q| !q.is_empty());
        if waiting {
            // A message came while it wrapped up: it goes now.
            self.run_queued(&id);
            return;
        }
        let idle = self.runtimes.lock().await.get(&id).is_some_and(|r| !r.busy);
        if idle && !lock(&self.starting).contains(&id) {
            tracing::info!(bot = %id, "idle; stopping its session until the next message");
            self.stop_session(&id).await;
        }
    }
}

/// The line a new conversation after a quiet gap starts with: how long
/// it was, and (for a bot with the browser) to look at pages again.
#[must_use]
pub(super) fn fresh_line(quiet: Duration, browser: bool) -> String {
    let hours = quiet.as_secs() / 3600;
    let when = match hours {
        0..=1 => "about an hour".to_owned(),
        2..=47 => format!("about {hours} hours"),
        _ => format!("about {} days", hours / 24),
    };
    let mut line = format!(
        "[oxbot] A new conversation: your last one here was {when} ago. What you saved is in your notes, \
         and the chat so far is summed up above."
    );
    if browser {
        line.push_str(
            " The browser keeps its sign-ins and may still have pages open from before: list the pages \
             and take a fresh look before using one, and don't reuse element ids from earlier.",
        );
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fresh_line_says_how_long_and_how_to_use_the_browser() {
        let line = fresh_line(Duration::from_secs(7 * 3600 + 5), true);
        assert!(line.contains("about 7 hours ago"), "{line}");
        assert!(line.contains("list the pages"), "{line}");
        assert!(!fresh_line(Duration::from_hours(72), false).contains("browser"));
        assert!(fresh_line(Duration::from_hours(72), false).contains("about 3 days"));
    }

    use oxbot_codex::{CodexStore as _, ThreadRow};
    use oxbot_engine::EngineKind;

    use crate::HubConfig;
    use crate::store::{SavedSession, Store};

    fn hub(dir: &std::path::Path) -> Arc<Hub> {
        let shop = Bot::create(dir, BotId::new("shop").unwrap(), "Shop", "").unwrap();
        let hub = Hub::new(
            vec![shop],
            Store::open_in_memory().unwrap(),
            HubConfig::new(dir),
        );
        hub.owner_person("Jay").unwrap();
        hub
    }

    /// `shop` has a saved conversation whose last turn was `hours_ago`.
    fn talked(hub: &Hub, hours_ago: i64) {
        let shop = BotId::new("shop").unwrap();
        let saved = SavedSession {
            id: "s1".into(),
            prompt: "p".into(),
        };
        hub.store
            .save_session(&shop, Some(&saved), EngineKind::Codex)
            .unwrap();
        let at = now_ms() - hours_ago * 3_600_000;
        hub.store
            .save_thread(&ThreadRow {
                bot: "shop".into(),
                session: "s1".into(),
                thread_id: "t1".into(),
                model: "m".into(),
                window: 64_000,
                turns: 3,
                created_ms: at,
                updated_ms: at,
                tools: String::new(),
            })
            .unwrap();
    }

    #[tokio::test]
    async fn a_bot_quiet_past_the_gap_starts_fresh_and_never_by_choice() {
        let tmp = tempfile::tempdir().unwrap();
        let hub = hub(tmp.path());
        let shop = BotId::new("shop").unwrap();
        assert_eq!(hub.fresh_after_hours(), DEFAULT_FRESH_AFTER_HOURS);
        // By default a bot never starts over: its conversation goes on.
        talked(&hub, 500);
        assert_eq!(hub.fresh_due(&shop), None, "never, unless the household sets a gap");
        let tmp2 = tempfile::tempdir().unwrap();
        let hub = self::hub(tmp2.path());
        hub.set_fresh_after_hours(6).unwrap();
        // Nothing saved yet: nothing to start over.
        assert_eq!(hub.fresh_due(&shop), None);
        assert!(!hub.needs_wrap_up(&shop));
        talked(&hub, 2);
        assert_eq!(hub.fresh_due(&shop), None, "2 hours is within 6");
        talked(&hub, 7);
        assert!(
            hub.fresh_due(&shop)
                .is_some_and(|q| q >= Duration::from_secs(7 * 3600 - 5))
        );
        hub.set_fresh_after_hours(12).unwrap();
        assert_eq!(hub.fresh_due(&shop), None);
        hub.set_fresh_after_hours(0).unwrap();
        talked(&hub, 500);
        assert_eq!(hub.fresh_due(&shop), None, "never");
        assert!(hub.set_fresh_after_hours(5).is_err());
        assert_eq!(hub.fresh_after_hours(), 0);
    }

    #[tokio::test]
    async fn a_wrap_up_is_needed_once_per_stretch_of_talk() {
        let tmp = tempfile::tempdir().unwrap();
        let hub = hub(tmp.path());
        let shop = BotId::new("shop").unwrap();
        talked(&hub, 1);
        assert!(hub.needs_wrap_up(&shop));
        hub.store.set_session_wrapped_up(&shop, now_ms()).unwrap();
        assert!(!hub.needs_wrap_up(&shop), "saved since its last turn");
        // Another turn after the wrap-up: needed again.
        talked(&hub, 0);
        let later = now_ms() + 1_000;
        hub.store
            .save_thread(&ThreadRow {
                bot: "shop".into(),
                session: "s1".into(),
                thread_id: "t1".into(),
                model: "m".into(),
                window: 64_000,
                turns: 4,
                created_ms: later,
                updated_ms: later,
                tools: String::new(),
            })
            .unwrap();
        assert!(hub.needs_wrap_up(&shop));
    }

    /// A session that hands each turn it's sent to the test.
    struct FakeSession(tokio::sync::mpsc::UnboundedSender<TurnInput>);

    impl oxbot_engine::Session for FakeSession {
        fn id(&self) -> &'static str {
            "s1"
        }
        fn send(
            &mut self,
            turn: TurnInput,
        ) -> futures_util::future::BoxFuture<'_, Result<(), oxbot_engine::EngineError>> {
            let _ = self.0.send(turn);
            Box::pin(async { Ok(()) })
        }
        fn steer(
            &mut self,
            _: String,
        ) -> futures_util::future::BoxFuture<'static, Result<(), oxbot_engine::EngineError>>
        {
            Box::pin(async { Ok(()) })
        }
        fn interrupt(
            &mut self,
        ) -> futures_util::future::BoxFuture<'_, Result<(), oxbot_engine::EngineError>> {
            Box::pin(async { Ok(()) })
        }
        fn shutdown(self: Box<Self>) -> futures_util::future::BoxFuture<'static, ()> {
            Box::pin(async {})
        }
    }

    #[tokio::test]
    async fn the_wrap_up_saves_notes_and_leaves_nothing_else_in_the_chat() {
        use oxbot_engine::{EngineEvent, Resume};
        let tmp = tempfile::tempdir().unwrap();
        let hub = hub(tmp.path());
        let shop = BotId::new("shop").unwrap();
        talked(&hub, 1);
        let (tx, mut turns) = tokio::sync::mpsc::unbounded_channel();
        let runtime = super::super::session::new_runtime(
            Box::new(FakeSession(tx)),
            None,
            &Resume::Resume("s1".into()),
            None,
            std::collections::BTreeMap::new(),
        );
        hub.runtimes.lock().await.insert(shop.clone(), runtime);
        let before = hub.history("shop", 0).unwrap().len();

        let wrapping = tokio::spawn(Arc::clone(&hub).wrap_up_then_stop(shop.clone()));
        let turn = turns.recv().await.unwrap();
        assert!(
            turn.text.contains("save it now with remember"),
            "{}",
            turn.text
        );
        assert!(hub.is_quiet(&shop).await);
        // Another tool is refused; remember works and says so in the chat.
        let jay = hub.home_computer_viewer("Jay");
        let (ok, _) = hub
            .remember_tool(&shop, &jay, "Pickup is at Erin Mills", false)
            .await;
        assert!(ok);
        let mut started = true;
        for event in [
            EngineEvent::TextDelta("done".into()),
            EngineEvent::Assistant {
                text: "done".into(),
                tool_uses: Vec::new(),
            },
            EngineEvent::TurnDone {
                ok: true,
                text: "done".into(),
                duration_ms: 5,
            },
        ] {
            hub.handle(&shop, event, &mut started).await.unwrap();
        }
        wrapping.await.unwrap();

        // Nothing shows: the note is saved in place, with no reply or turn end.
        let added: Vec<_> = hub
            .history("shop", 0)
            .unwrap()
            .into_iter()
            .skip(before)
            .collect();
        assert!(added.is_empty(), "{added:?}");
        assert_eq!(hub.store.bot_notes("shop").unwrap().len(), 1);
        // Wrapped up, and the idle session stopped.
        assert!(!hub.needs_wrap_up(&shop));
        assert!(!hub.runtimes.lock().await.contains_key(&shop));
    }

    #[tokio::test]
    async fn an_old_session_ending_late_leaves_the_new_one_alone() {
        // After a wrap-up the old session closes and a fresh one starts at
        // once; the old one's end, coming after, crashed the home (Dec 4).
        use oxbot_engine::Resume;
        let tmp = tempfile::tempdir().unwrap();
        let hub = hub(tmp.path());
        let shop = BotId::new("shop").unwrap();
        let fake = || {
            let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
            super::super::session::new_runtime(
                Box::new(FakeSession(tx)),
                None,
                &Resume::New("s2".into()),
                None,
                std::collections::BTreeMap::new(),
            )
        };
        let old = fake();
        let (events, rx) = tokio::sync::mpsc::channel(4);
        let pump = tokio::spawn(Arc::clone(&hub).pump(shop.clone(), old.run_id, rx));
        hub.runtimes.lock().await.insert(shop.clone(), old);
        hub.stop_session(&shop).await;
        let new = fake();
        let new_id = new.run_id;
        hub.runtimes.lock().await.insert(shop.clone(), new);
        drop(events);
        pump.await.unwrap();
        assert_eq!(
            hub.runtimes.lock().await.get(&shop).map(|r| r.run_id),
            Some(new_id),
            "the new session stays"
        );

        // Its own end still clears it.
        let (events, rx) = tokio::sync::mpsc::channel(4);
        let pump = tokio::spawn(Arc::clone(&hub).pump(shop.clone(), new_id, rx));
        drop(events);
        pump.await.unwrap();
        assert!(!hub.runtimes.lock().await.contains_key(&shop));
    }

    #[tokio::test]
    async fn before_the_home_sleeps_open_conversations_wrap_up_and_close() {
        use oxbot_engine::{EngineEvent, Resume};
        let tmp = tempfile::tempdir().unwrap();
        let hub = hub(tmp.path());
        let shop = BotId::new("shop").unwrap();
        talked(&hub, 0);
        let (tx, mut turns) = tokio::sync::mpsc::unbounded_channel();
        let runtime = super::super::session::new_runtime(
            Box::new(FakeSession(tx)),
            None,
            &Resume::Resume("s1".into()),
            None,
            std::collections::BTreeMap::new(),
        );
        hub.runtimes.lock().await.insert(shop.clone(), runtime);

        let sleeping = tokio::spawn({
            let hub = Arc::clone(&hub);
            async move { hub.wrap_up_before_sleep().await }
        });
        // The open conversation gets its quiet turn, though it's only
        // seconds old (the home sleeps long before the 15-minute idle stop).
        let turn = turns.recv().await.unwrap();
        assert!(turn.text.contains("save it now with remember"), "{}", turn.text);
        let mut started = true;
        hub.handle(
            &shop,
            EngineEvent::TurnDone { ok: true, text: "done".into(), duration_ms: 5 },
            &mut started,
        )
        .await
        .unwrap();
        assert_eq!(sleeping.await.unwrap(), 1);
        // Saved and closed: the next message after a long gap starts fresh
        // at once, with nothing to wrap up first.
        assert!(!hub.needs_wrap_up(&shop));
        assert!(!hub.runtimes.lock().await.contains_key(&shop));
        // Nothing open, nothing to do.
        assert_eq!(hub.wrap_up_before_sleep().await, 0);
    }
}
