//! Wire types shared by the oxbot server and its clients (the terminal client
//! and the Android app).
//!
//! Every message that crosses the network is defined here, once, so the
//! server and the apps can never disagree about its shape. Messages are JSON,
//! one per WebSocket text frame, tagged by a `"type"` field.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

mod compare;
mod net;
mod schedule;
mod task;
pub use compare::{
    BatchEstimate, CaseDraft, CaseResult, ComparePrefs, IntentMatch, JudgeCheck, JudgeView,
    RunInfo, RunVerdict, ScoreRow, Target, TestCaseInfo, TrialIntent, TrialNetwork, TrialReport,
};
pub use net::{
    BOT_USAGE_DAYS, BotUsage, DEFAULT_NET_ROWS, MAX_NET_ROWS, NetKind, NetRow, NetTotals,
};
pub use schedule::{Day, ScheduleDraft, ScheduleEdit, ScheduleInfo, ScheduleRule};
pub use task::{StepEvidence, StepKind, StepState, TaskStatus, TaskStep, TaskView};

/// Version of the wire protocol. Bumped on any breaking change, so an old app
/// can tell the user to update instead of failing in odd ways.
pub const PROTOCOL_VERSION: u32 = 1;

/// The most events one [`ServerMsg::History`] page holds.
pub const MAX_PAGE: u32 = 500;
/// Events per [`ServerMsg::History`] page when the client doesn't say.
pub const DEFAULT_PAGE: u32 = 200;

/// The first message a server sends after a client connects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ServerHello {
    /// Protocol version the server speaks.
    pub protocol_version: u32,
    /// Human-readable server name, e.g. the Mac's name.
    pub server_name: String,
    /// The oxbot version running on the server.
    pub server_version: String,
    /// When this server process started (ms since the Unix epoch). A client
    /// that sees it change knows the server restarted (the page reloads).
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub started_ms: i64,
    /// End-to-end test mode (a debug build started for tests): only then
    /// does the page give the tests their names (`window.send`…).
    #[serde(default)]
    pub test: bool,
    /// Newer messages this server understands, so a newer app sends them
    /// only to a server that does ([`FEATURES`]); none from an older one.
    #[serde(default)]
    pub features: Vec<String>,
}

/// What [`ServerHello::features`] lists: `watch` ([`ClientMsg::Watch`]).
pub const FEATURES: [&str; 4] = ["watch", SIGN_IN_STEPS_FEATURE, SIGN_IN_PAGE_TAPS_FEATURE, PAGE_STYLE_FEATURE];

/// A home that changes a bot's page style ([`ClientMsg::SetPageStyle`]):
/// Bot settings shows the choice.
pub const PAGE_STYLE_FEATURE: &str = "page_style";

/// Listed in [`ServerHello::features`] by a home that keeps task plans
/// ([`ServerMsg::TaskChanged`]): only where it's switched on.
pub const TASK_PLANS_FEATURE: &str = "task_plans";

/// Listed in [`ServerHello::features`] by a home whose sign-ins go in
/// steps: the whole page and what it asks for
/// ([`ClientMsg::SignInFrame`] with `full`), choices
/// ([`SignInInput::Press`]), and oxbot seeing on its own that the person is
/// signed in ([`ServerMsg::SignInResolved`] `signed_in`).
pub const SIGN_IN_STEPS_FEATURE: &str = "sign_in_steps";

/// A home that takes taps on a sign-in's whole-page picture
/// ([`SignInInput::TapPage`]): the device makes the picture tappable.
pub const SIGN_IN_PAGE_TAPS_FEATURE: &str = "sign_in_page_taps";

impl ServerHello {
    /// Builds a hello for this build of oxbot, for a server that started at
    /// `started_ms`.
    #[must_use]
    pub fn new(server_name: impl Into<String>, started_ms: i64) -> Self {
        Self {
            protocol_version: PROTOCOL_VERSION,
            server_name: server_name.into(),
            server_version: env!("CARGO_PKG_VERSION").to_owned(),
            started_ms,
            test: false,
            features: FEATURES.iter().map(|f| (*f).to_owned()).collect(),
        }
    }

    /// Whether a client built for [`PROTOCOL_VERSION`] can talk to this server.
    #[must_use]
    pub fn is_compatible(&self) -> bool {
        self.protocol_version == PROTOCOL_VERSION
    }
}

/// A message from a client (terminal or phone) to the server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ClientMsg {
    /// Ask for the list of bots.
    ListBots,
    /// Settings → Activity: the newest exchanges with the outside, newest
    /// first. Answered with [`ServerMsg::NetLog`].
    ListNetLog {
        /// Only this kind (`None`: every kind).
        #[serde(default)]
        kind: Option<NetKind>,
        /// Only rows older than this (ms since the Unix epoch), for paging
        /// back.
        #[serde(default)]
        #[cfg_attr(feature = "ts", ts(type = "number | null"))]
        before_ms: Option<i64>,
        /// Most rows (default [`DEFAULT_NET_ROWS`], at most
        /// [`MAX_NET_ROWS`]).
        #[serde(default)]
        limit: Option<u32>,
    },
    /// This connection has `bot`'s chat on screen now (`None`: none, or the
    /// app went to the background): it gets that bot's live page pictures
    /// ([`ServerMsg::Peek`]) while it browses.
    Watch {
        /// Bot id.
        #[serde(default)]
        bot: Option<String>,
    },
    /// Start receiving a bot's events. The server first replays stored events
    /// with `seq > since`, then streams new ones. If more than [`MAX_PAGE`]
    /// were missed, it sends one [`ServerMsg::History`] of the latest page
    /// instead (a fresh window: drop what you have, and page back with
    /// [`ClientMsg::Older`]), and streams on from its end.
    Subscribe {
        /// Bot id.
        bot: String,
        /// Last event number the client already has.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        since: u64,
    },
    /// Open a bot: the server answers with one [`ServerMsg::History`] of
    /// its latest `limit` events, then streams new ones as
    /// [`ServerMsg::Event`]s (like [`ClientMsg::Subscribe`] from the end of
    /// that page).
    OpenBot {
        /// Bot id.
        bot: String,
        /// Most events to send; the server's default (200) if absent, and
        /// never more than [`MAX_PAGE`].
        #[serde(default)]
        limit: Option<u32>,
    },
    /// An earlier page of a bot's history, answered with a
    /// [`ServerMsg::History`] of the events just before `before`.
    Older {
        /// Bot id.
        bot: String,
        /// The oldest event number the client has
        /// ([`ServerMsg::History::first_seq`]).
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        before: u64,
        /// Most events to send, as for [`ClientMsg::OpenBot`].
        #[serde(default)]
        limit: Option<u32>,
    },
    /// Send the user's message to a bot, with any files uploaded for it
    /// (`POST /upload`; see [`Attachment`]). The text may be empty when
    /// there are files.
    Send {
        /// Bot id.
        bot: String,
        /// What the user typed.
        text: String,
        /// The upload ids ([`Attachment::id`]) of the files sent with it.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        files: Vec<String>,
        /// Those of `files` the person let the AI read (the whole file is
        /// sent to the AI provider). The rest stay on the home computer,
        /// out of the bot's reach.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        ai_files: Vec<String>,
        /// Records only: what the person said about each file as they
        /// attached it (its title, day, topic...), to file it by.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        notes: Vec<NoteUpload>,
        /// Small pictures of the photos in `ai_files`, for the chat.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        thumbs: Vec<FileThumb>,
    },
    /// Forget a file uploaded for `bot` that won't be sent after all (its
    /// chip was removed): oxbot deletes it.
    DropUpload {
        /// Bot id.
        bot: String,
        /// [`Attachment::id`].
        id: String,
    },
    /// Home computer only: open a file sent in a chat on this Mac (in Preview,
    /// Numbers and so on).
    OpenFile {
        /// Bot id.
        bot: String,
        /// The message it was sent with ([`BotEvent::seq`]).
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        seq: u64,
        /// [`Attachment::id`].
        id: String,
    },
    /// Home computer only: start or stop dictating with this Mac's microphone and
    /// its on-device speech recognition. The text comes back to this
    /// connection only, as [`ServerMsg::Dictation`].
    Dictate {
        /// Start or stop.
        on: bool,
    },
    /// Stop the bot's current turn.
    Cancel {
        /// Bot id.
        bot: String,
    },
    /// Create a new bot. The server picks its id from the name, replies with
    /// [`ServerMsg::BotCreated`] and sends every client an updated
    /// [`ServerMsg::Bots`].
    CreateBot {
        /// Display name, e.g. `Daily News`.
        name: String,
        /// What the bot should do, in the user's words.
        instructions: String,
        /// Only its creator (and the home computer) can see and use it.
        #[serde(default)]
        private: bool,
        /// The engine it runs on; `None` for the server's default (Codex).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        engine: Option<EngineKind>,
        /// Its own models, tried in this order (empty: automatic).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        models: Vec<String>,
        /// Its own page beside its chat, by name (e.g. `Plan`), for a
        /// ready-made bot that has one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        view: Option<String>,
        /// The ready-made bot it's added from, by key, so Explore can show
        /// it's added and offer updates.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ready: Option<String>,
    },
    /// Set a bot's AI model (Free models / Paid models). Its maker or the
    /// home computer. Assistants' are set by the owner. `engine` is always Codex now.
    SetEngine {
        /// Bot id.
        bot: String,
        /// The engine.
        engine: EngineKind,
        /// Its model: an `OpenRouter` model id; empty for the default
        /// (Auto). `None` keeps the one it has. Setting one alone clears
        /// the bot's own list (older pages).
        #[serde(default)]
        model: Option<String>,
        /// Its own models, tried in this order (free and paid ids mixed;
        /// empty: automatic). `None` keeps the list it has.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        models: Option<Vec<String>>,
    },
    /// Ask for Settings → Engines ([`ServerMsg::Engines`]).
    ListEngines,
    /// Ask for Explore's ready-made bots ([`ServerMsg::ReadyBots`]).
    ListReadyBots,
    /// Give a bot added from a ready-made one that one's latest
    /// instructions (and page). Its maker or the home computer. The asker
    /// gets [`ServerMsg::ReadyBots`] again.
    UpdateReadyBot {
        /// Bot id.
        bot: String,
    },
    /// Ask for a bot's page ([`ServerMsg::BotView`]).
    GetBotView {
        /// Bot id.
        bot: String,
    },
    /// Tick or clear items on a bot's page (its data, `view.json`); the
    /// page comes back as [`ServerMsg::BotView`].
    EditBotView {
        /// Bot id.
        bot: String,
        /// What to change.
        edit: ViewEdit,
    },
    /// Start "Sign in with `OpenRouter`": the Mac's browser opens
    /// `OpenRouter`'s page, which comes back to oxbot with a new key. The
    /// home computer only.
    OpenRouterSignIn,
    /// Forget the `OpenRouter` key and stop `OpenRouter` bots. The home computer only.
    OpenRouterSignOut,
    /// Read `OpenRouter`'s model list (and the key's limits) again. The home computer
    /// only.
    RefreshModels,
    /// Read the AI limit and this month's use again (Settings → Usage).
    /// Administrators only.
    RefreshUsage,
    /// Look for Codex again, at `path` if given (else `OXBOT_CODEX`, then
    /// `PATH` and Homebrew's folders), and keep that choice. The home computer only.
    FindCodex {
        /// Where the `codex` program is; empty to look for it.
        #[serde(default)]
        path: String,
    },
    /// Change the household's engine settings. The home computer only.
    SetEnginePrefs {
        /// All of them.
        prefs: EnginePrefs,
    },
    /// Set an `OpenRouter` bot's own cap on model requests a day. Its maker
    /// or the home computer.
    SetBotDailyLimit {
        /// Bot id.
        bot: String,
        /// Requests a day; `None` for the household's default.
        #[serde(default)]
        daily_requests: Option<u32>,
    },
    /// Run a bot's browser hidden (no window) or as a window. A sign-in or
    /// robot check brings a hidden browser forward. Its maker or the home
    /// computer only.
    SetBrowserHidden {
        /// Bot id.
        bot: String,
        /// Hidden or not.
        hidden: bool,
    },
    /// Give a bot longer memory: its conversation is summarized later, so
    /// it keeps more detail and every step costs more. Its maker or the
    /// home computer only.
    SetLongContext {
        /// Bot id.
        bot: String,
        /// Longer memory or the usual.
        on: bool,
    },
    /// Make a bot a lead bot (it can list the home's bots, give them tasks
    /// and create helpers) or an ordinary one. Its maker or the home
    /// computer only; never the Assistant.
    SetLead {
        /// Bot id.
        bot: String,
        /// Lead or not.
        lead: bool,
    },
    /// Make a bot private (only its creator and the home computer see it, and it
    /// uses its creator's own browser) or shared. Its creator or the home computer
    /// only.
    SetPrivate {
        /// Bot id.
        bot: String,
        /// Private or shared.
        private: bool,
    },
    /// Choose who a bot is shared with: everyone in the home, just its
    /// maker, or the people picked (by name, as [`ServerMsg::People`] lists
    /// them). Its maker or the home computer only.
    SetSharing {
        /// Bot id.
        bot: String,
        /// Who.
        sharing: Sharing,
        /// The people picked, for [`Sharing::People`].
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        people: Vec<String>,
    },
    /// Save one's own profile (the welcome screen, Settings → People).
    SetProfile {
        /// It, whole.
        profile: Box<ProfileEdit>,
    },
    /// Ask for one's own profile again ([`ServerMsg::Profile`]).
    GetProfile,
    /// Give a bot a new name. Its creator or the home computer only.
    RenameBot {
        /// Bot id.
        bot: String,
        /// The new name.
        name: String,
    },
    /// Change what a bot is for: its instructions. Whoever may manage it;
    /// not the Assistant. Its AI conversation starts fresh; the chat stays.
    SetBotInstructions {
        /// Bot id.
        bot: String,
        /// The new instructions.
        instructions: String,
    },
    /// Show a bot's page another way: `list` (also `checklist`, `cards` or
    /// `plan`, the older names: one List page in the app, so asking for
    /// one on a list or plan page changes nothing and says so), `trail`
    /// (a trip), `reader` (documents), `calendar` (a tracker, a log by
    /// day). Its rows move when the new layout shows another type; a
    /// refusal (a list without dates can't be a calendar) comes back as
    /// [`ServerMsg::Error`], said plainly. Whoever may manage it. The bots come back
    /// with the new [`BotInfo::page_kind`].
    SetPageStyle {
        /// Bot id.
        bot: String,
        /// The layout.
        layout: String,
    },
    /// Delete a bot and its history (its folder goes to oxbot's trash).
    /// Its creator or the home computer only; the Assistant can't be deleted.
    DeleteBot {
        /// Bot id.
        bot: String,
    },
    /// The user's answer to an [`Approval`].
    Answer {
        /// The approval's id.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: u64,
        /// What they chose.
        answer: Answer,
        /// On a schedule card answered with [`Answer::AllowOnce`]: the
        /// schedule as they changed it ("Change"). Ignored on other cards.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        schedule: Option<ScheduleEdit>,
    },
    /// The Home calendar's events that may happen from day `from` to day
    /// `to` (both `2026-11-16`), answered with [`ServerMsg::HomeEvents`].
    /// Everyone in the home.
    HomeEvents {
        /// First day.
        from: String,
        /// Last day (included).
        to: String,
    },
    /// Add an event to the Home calendar; answered with
    /// [`ServerMsg::HomeSaved`].
    AddEvent {
        /// What it says.
        event: Box<EventInput>,
    },
    /// Change an event; answered with [`ServerMsg::HomeSaved`].
    ChangeEvent {
        /// [`HomeEventInfo::id`].
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
        /// What it says now.
        event: Box<EventInput>,
    },
    /// Delete an event into Recently deleted (30 days); answered with
    /// [`ServerMsg::HomeSaved`].
    DeleteEvent {
        /// [`HomeEventInfo::id`].
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
    },
    /// Bring an event back from Recently deleted.
    RestoreEvent {
        /// [`HomeEventInfo::id`].
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
    },
    /// Undo a change to the Home ([`ServerMsg::HomeSaved::change`], or a
    /// bot's Undo line).
    UndoHomeChange {
        /// The change.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        change: i64,
    },
    /// Recently deleted events, answered with [`ServerMsg::DeletedEvents`].
    DeletedEvents,
    /// The Meal Plan's dishes from day `from` to day `to` (both
    /// `2026-11-16`), answered with [`ServerMsg::HomeMeals`].
    HomeMeals {
        /// First day.
        from: String,
        /// Last day (included).
        to: String,
    },
    /// Plan a dish; everyone showing the plan is told ([`ServerMsg::HomeChanged`]).
    AddMeal {
        /// What it says.
        meal: Box<MealInput>,
    },
    /// Change a planned dish.
    ChangeMeal {
        /// [`MealInfo::id`].
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
        /// What it says now.
        meal: Box<MealInput>,
    },
    /// Take a dish off the plan.
    RemoveMeal {
        /// [`MealInfo::id`].
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
    },
    /// The grocery list, answered with [`ServerMsg::Groceries`].
    Groceries,
    /// Add an item to the grocery list.
    AddGrocery {
        /// What to buy.
        item: GroceryInput,
    },
    /// Tick a grocery item off (or back on).
    SetGrocery {
        /// [`GroceryInfo::id`].
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
        /// Got it.
        done: bool,
    },
    /// Take an item off the grocery list.
    RemoveGrocery {
        /// [`GroceryInfo::id`].
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
    },
    /// Take every ticked-off item off the grocery list.
    ClearGroceries,
    /// Records, answered with [`ServerMsg::HomeNotes`]. Everyone in
    /// the home.
    HomeNotes,
    /// Change a note's title, day, topic, tags or people; everyone showing
    /// Records is told ([`ServerMsg::HomeChanged`]).
    ChangeNote {
        /// [`HomeNoteInfo::id`].
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
        /// What it says now.
        note: Box<NoteInput>,
    },
    /// Delete a note: its file waits 30 days in case it's brought back
    /// ([`ClientMsg::RestoreNote`]).
    DeleteNote {
        /// [`HomeNoteInfo::id`].
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
    },
    /// Bring a deleted note back.
    RestoreNote {
        /// [`HomeNoteInfo::id`].
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
    },
    /// Home computer only: open a note's file on this Mac, or show it in
    /// Finder (`reveal`).
    OpenNote {
        /// [`HomeNoteInfo::id`].
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
        /// Show it in Finder instead.
        #[serde(default)]
        reveal: bool,
    },
    /// Schedules, answered with [`ServerMsg::Schedules`]: one bot's
    /// (`bot`), or every one the client may see (Settings → Schedules).
    ListSchedules {
        /// Bot id; `None` for all.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bot: Option<String>,
    },
    /// Pause or resume a schedule. Its person, the bot's maker or the
    /// owner.
    PauseSchedule {
        /// [`ScheduleInfo::id`].
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
        /// Paused or not.
        paused: bool,
    },
    /// Delete a schedule. Its person, the bot's maker or the owner.
    DeleteSchedule {
        /// [`ScheduleInfo::id`].
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
    },
    /// End-to-end test mode only: move the scheduler's clock forward by
    /// `minutes`, or (`None`) to just past the next schedule's run, and
    /// check schedules at once. Refused outside test mode.
    E2eAdvanceClock {
        /// How far; `None` for the next run.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        minutes: Option<u32>,
    },
    /// The "Always allowed" rules of a bot, answered with
    /// [`ServerMsg::AllowRules`]. Only for those who may manage the bot.
    ListAllowRules {
        /// Bot id.
        bot: String,
    },
    /// Removes one of a bot's "Always allowed" rules: the same click asks
    /// again. Only for those who may manage the bot.
    RemoveAllowRule {
        /// Bot id.
        bot: String,
        /// [`AllowRule::id`].
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
    },
    /// Open one of a bot's research reports: answered with
    /// [`ServerMsg::Report`] (the page to show), for anyone who may open
    /// the bot.
    OpenReport {
        /// Bot id.
        bot: String,
        /// [`ReportInfo::id`].
        id: String,
        /// The viewer's time zone, in minutes east of UTC, for the dates
        /// in the report (UTC if absent).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        utc_offset_min: Option<i32>,
    },
    /// A bot's research reports, answered with [`ServerMsg::Reports`], for
    /// anyone who may open the bot.
    ListReports {
        /// Bot id.
        bot: String,
    },
    /// A bot's notes, answered with [`ServerMsg::BotNotes`], for anyone who
    /// may open the bot.
    ListBotNotes {
        /// Bot id.
        bot: String,
    },
    /// Add a note to a bot's notes. Only for those who may manage the bot;
    /// everyone who sees the bot gets the new [`ServerMsg::BotNotes`].
    AddBotNote {
        /// Bot id.
        bot: String,
        /// The fact, one line.
        text: String,
    },
    /// Rewrite one of a bot's notes (it then no longer says where it was
    /// learned). Only for those who may manage the bot.
    EditBotNote {
        /// Bot id.
        bot: String,
        /// The note's id.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
        /// The new text.
        text: String,
    },
    /// Remove one of a bot's notes. Only for those who may manage the bot.
    RemoveBotNote {
        /// Bot id.
        bot: String,
        /// The note's id.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
    },
    /// Delete one of a bot's reports (its card stays in the chat and says
    /// it was deleted). Only for those who may manage the bot; the answer
    /// is a new [`ServerMsg::Reports`].
    DeleteReport {
        /// Bot id.
        bot: String,
        /// [`ReportInfo::id`].
        id: String,
    },
    /// Turn "Launch at login" on or off (desktop app only). Everyone gets
    /// the new [`ServerMsg::Settings`].
    SetLaunchAtLogin {
        /// On or off.
        on: bool,
    },
    /// Home computer only: turn the alerts at 90% of the household's
    /// `OpenRouter` limits on or off. The asker gets the new
    /// [`ServerMsg::Settings`].
    SetUsageAlerts {
        /// On or off.
        on: bool,
    },
    /// Administrators: after how many hours of quiet a bot's next turn
    /// starts a new conversation (one of 1, 3, 6, 12, 24, 48; 0: never).
    /// The asker gets the new [`ServerMsg::Settings`].
    SetFreshAfter {
        /// Hours.
        hours: u32,
    },
    /// Administrators: turn task plans on or off ([`AppSettings::task_plans`]):
    /// bots plan a task with several steps and carry it out step by step,
    /// with a plan card. The asker gets the new [`ServerMsg::Settings`].
    SetTaskPlans {
        /// On or off.
        on: bool,
    },
    /// Home computer only: turn "Keep the Mac awake while plugged in" on or
    /// off ([`AppSettings::keep_awake`]). The asker gets the new
    /// [`ServerMsg::Settings`].
    SetKeepAwake {
        /// On or off.
        on: bool,
    },
    /// Administrators only: the first day of the week for every calendar
    /// in the home, and for bots. Everyone gets the new
    /// [`ServerMsg::Settings`].
    SetWeekStart {
        /// Sunday or Monday.
        day: WeekStart,
    },
    /// Administrators only: the country the home is in (an ISO code like
    /// `CA`; empty clears it), which bots use for money, units, holidays
    /// and shops. Everyone gets the new [`ServerMsg::Settings`].
    SetHomeCountry {
        /// The ISO code.
        country: String,
    },
    /// Administrators only: set the home's area (city, region), which bots
    /// use for local results; empty clears it. The asker gets the new
    /// [`ServerMsg::Settings`].
    SetHomeArea {
        /// The area, at most 100 characters.
        area: String,
    },
    /// Administrators only: make someone on the household list an
    /// administrator, or not (a home keeps at least one). Everyone gets the
    /// new [`ServerMsg::People`].
    SetAdmin {
        /// Who, by name.
        name: String,
        /// Administrator or not.
        on: bool,
    },
    /// Administrators only: mark someone on the household list as under
    /// 18 (a kid account), or not. A kid's messages are checked, their
    /// files wait for an administrator, and every card from their chats
    /// goes to the administrators. An administrator can't be a kid.
    SetKid {
        /// Who, by name.
        name: String,
        /// Under 18 or not.
        on: bool,
    },
    /// Home computer only: ask now whether a newer oxbot is out (it also
    /// asks on its own every few hours). Progress comes as
    /// [`ServerMsg::Settings`].
    CheckForUpdate,
    /// Home computer only: install the downloaded update as soon as no bot
    /// is busy, instead of waiting for the night.
    InstallUpdate,
    /// Open the sign-in window for a [`SignInRequest`].
    OpenSignIn {
        /// The request's id.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: u64,
    },
    /// The sign-in page of an open [`SignInRequest`] as it looks now, for a
    /// device that isn't the home computer (it can't see the window):
    /// answered with [`ServerMsg::SignInFrame`], to this connection only.
    SignInFrame {
        /// The request's id.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: u64,
        /// The whole page, not just the screen: a step to read and answer
        /// (from a home with [`SIGN_IN_STEPS_FEATURE`]).
        #[serde(default)]
        full: bool,
    },
    /// The person's tap, typing or key on that page.
    SignInInput {
        /// The request's id.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: u64,
        /// What they did.
        input: SignInInput,
    },
    /// The user has signed in for a [`SignInRequest`].
    SignInDone {
        /// The request's id.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: u64,
    },
    /// The user gave up on a [`SignInRequest`].
    CancelSignIn {
        /// The request's id.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: u64,
    },
    /// Sign a browser out of every site (deletes its profile).
    SignOutAll {
        /// Your own browser instead of the home one.
        #[serde(default)]
        mine: bool,
    },
    /// Run the setup check again; the answer is a [`ServerMsg::Setup`].
    CheckSetup,
    /// Show a signed-in site in the visible Chrome window.
    OpenSite {
        /// The site, as [`SiteInfo::site`] names it.
        site: String,
        /// In your own browser instead of the home one.
        #[serde(default)]
        mine: bool,
    },
    /// Open a sign-in window on `url` in the home browser (shared bots'),
    /// so the user signs in to a site before any bot needs it. Closing the
    /// window adds it to the home list. The home computer only. A private
    /// bot gets its maker's own sign-in when it needs one (its
    /// [`SignInRequest`] opens their browser).
    AddSignIn {
        /// The site's address, e.g. `gmail.com` or `https://www.amazon.ca`.
        url: String,
    },
    /// Share one of your own sign-ins with the home: the site's cookies
    /// are copied from your browser into the home one, so shared bots are
    /// signed in too; your copy stays for your private bots. Yours on any
    /// device, never a kid account's. Everyone gets the new home list
    /// ([`ServerMsg::Sites`]) and you your own.
    ShareSite {
        /// The site, as [`SiteInfo::site`] names it on your own list.
        site: String,
    },
    /// Sign a browser out of one site; the others stay signed in.
    SignOutSite {
        /// The site, as [`SiteInfo::site`] names it.
        site: String,
        /// Your own browser instead of the home one.
        #[serde(default)]
        mine: bool,
    },
    /// Home computer only: fine-grained control on a website (`on`): bots there
    /// do one step at a time instead of several at once. The answer is
    /// [`ServerMsg::FineGrainedSites`].
    SetFineGrainedSite {
        /// The site: a main domain (`amazon.ca`) or an address on it.
        site: String,
        /// One step at a time from now on.
        on: bool,
    },
    /// Home computer only: show a pairing code (and QR code) for a new device that
    /// will belong to `person`. Replaces any code still showing. The answer
    /// is [`ServerMsg::Pairing`], then [`ServerMsg::Devices`] once it pairs.
    StartPairing {
        /// Who the device is for, e.g. `Sam`.
        person: String,
    },
    /// What bots should remember about a person. Their own, or anyone's on
    /// the home computer. The answer is [`ServerMsg::Memory`].
    GetMemory {
        /// Their name.
        person: String,
    },
    /// Adds one thing to a person's memory (as [`ClientMsg::GetMemory`]).
    AddMemory {
        /// Their name.
        person: String,
        /// What bots should remember, e.g. `Vegetarian`.
        text: String,
    },
    /// Removes one thing from a person's memory (as [`ClientMsg::GetMemory`]).
    RemoveMemory {
        /// Their name.
        person: String,
        /// The thing's id.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
    },
    /// The family's memory: facts every bot gets with every request. The
    /// answer is [`ServerMsg::FamilyMemory`].
    GetFamilyMemory,
    /// Adds a fact to the family's memory (administrators).
    AddFamilyFact {
        /// The fact, e.g. `Arjun is allergic to peanuts`.
        text: String,
    },
    /// Removes a fact from the family's memory (administrators).
    RemoveFamilyFact {
        /// The fact's id.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
    },
    /// Home computer only: add someone to the household (up to
    /// [`ProfileView::max_people`]),
    /// or bring back someone removed. The answer is [`ServerMsg::People`].
    AddPerson {
        /// What to call them, e.g. `Sam`.
        name: String,
    },
    /// Home computer only: rename someone in the household (not the owner).
    RenamePerson {
        /// Their name now.
        name: String,
        /// Their new name.
        to: String,
    },
    /// Home computer only: take someone (not the owner) off the household
    /// list and unpair their devices. Their bots and history stay.
    RemovePerson {
        /// Their name.
        name: String,
    },
    /// Home computer only: stop showing the pairing code; it stops working.
    CancelPairing,
    /// Home computer only: unpair a device. Its key stops working and it's
    /// disconnected.
    RemoveDevice {
        /// [`DeviceInfo::id`].
        id: String,
    },
    /// Home computer only: let phones use the network this Mac is on now. The
    /// answer is [`ServerMsg::Door`].
    AddDoorNetwork,
    /// Home computer only: stop letting phones use a network.
    RemoveDoorNetwork {
        /// [`DoorNetwork::id`].
        id: String,
    },
    /// Home computer only: the name phones see for this home computer on the network.
    SetDoorName {
        /// e.g. `Jay's Mac mini`; empty goes back to the Mac's name.
        name: String,
    },
    /// Make a sidebar section of your own, last in your list. Sections are
    /// each person's own view: nobody else sees them. Every connection of
    /// yours gets the new [`ServerMsg::Sections`].
    CreateSection {
        /// Its name, e.g. `Kitchen`.
        name: String,
        /// A bot to put in it straight away ("Move to → New section…").
        #[serde(default)]
        bot: Option<String>,
    },
    /// Rename one of your sections.
    RenameSection {
        /// [`SectionInfo::id`].
        id: String,
        /// The new name.
        name: String,
    },
    /// Delete one of your sections. Its bots go back to not being in a
    /// section; no bot is deleted.
    DeleteSection {
        /// [`SectionInfo::id`].
        id: String,
    },
    /// File a bot in one of your sections, or take it out of them. Any bot
    /// you're shown but the Assistant; it changes only your own view, never the bot.
    MoveBot {
        /// Bot id.
        bot: String,
        /// [`SectionInfo::id`], or `None` for not in a section.
        #[serde(default)]
        section: Option<String>,
    },
    // Comparing engines and models (#21): the home computer owner's only.
    /// Thumbs up or down (or neither) on a reply that ended at `seq` (its
    /// `turn_done` event).
    RateTurn {
        /// Bot id.
        bot: String,
        /// The reply's `turn_done` event.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        seq: u64,
        /// Up, down, or `None` to clear it.
        #[serde(default)]
        up: Option<bool>,
    },
    /// The bot's thumbs and the turns already kept as test cases. Answered
    /// with [`ServerMsg::Ratings`].
    ListRatings {
        /// Bot id.
        bot: String,
    },
    /// What the "Test case…" sheet starts with for the turn that ended at
    /// `seq`. Answered with [`ServerMsg::CaseDraft`].
    DraftTestCase {
        /// Bot id.
        bot: String,
        /// The turn's `turn_done` event.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        seq: u64,
    },
    /// Keeps the turn that ended at `seq` as a test case.
    MarkTestCase {
        /// Bot id.
        bot: String,
        /// The turn's `turn_done` event.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        seq: u64,
        /// Its title.
        title: String,
        /// What a good result looks like, one check per line.
        #[serde(default)]
        rubric: String,
        /// How much its runs' pages may send.
        #[serde(default)]
        network: TrialNetwork,
        /// Whether it needs the browser's sign-ins (`None`: oxbot decides).
        #[serde(default)]
        uses_sign_ins: Option<bool>,
    },
    /// Changes a test case.
    UpdateTestCase {
        /// [`TestCaseInfo::id`].
        id: String,
        /// A new title.
        #[serde(default)]
        title: Option<String>,
        /// New checks.
        #[serde(default)]
        rubric: Option<String>,
        /// A new network mode.
        #[serde(default)]
        network: Option<TrialNetwork>,
        /// Hide it, or show it again.
        #[serde(default)]
        archived: Option<bool>,
    },
    /// Deletes a test case and its runs.
    DeleteTestCase {
        /// [`TestCaseInfo::id`].
        id: String,
    },
    /// The bot's test cases. Answered with [`ServerMsg::TestCases`].
    ListTestCases {
        /// Bot id.
        bot: String,
    },
    /// What running `cases` on `targets` would take. Answered with
    /// [`ServerMsg::BatchEstimate`].
    EstimateBatch {
        /// Bot id.
        bot: String,
        /// Test case ids.
        cases: Vec<String>,
        /// Engines and models.
        targets: Vec<Target>,
        /// Runs of each case on each target (1 to 3).
        #[serde(default = "one")]
        repeats: u32,
    },
    /// Runs `cases` on `targets`, one run at a time.
    StartBatch {
        /// Bot id.
        bot: String,
        /// Test case ids.
        cases: Vec<String>,
        /// Engines and models.
        targets: Vec<Target>,
        /// Runs of each case on each target (1 to 3).
        #[serde(default = "one")]
        repeats: u32,
    },
    /// Stops a batch (the run going on stops too).
    StopBatch {
        /// The batch's id.
        id: String,
    },
    /// The bot's runs (of one case, if given). Answered with
    /// [`ServerMsg::Runs`].
    ListRuns {
        /// Bot id.
        bot: String,
        /// Only this case's.
        #[serde(default)]
        case: Option<String>,
    },
    /// One run with what it did, next to the original. Answered with
    /// [`ServerMsg::RunDetail`].
    OpenRun {
        /// The run's id.
        run: String,
    },
    /// The owner's own verdict on a run (`None` clears it).
    SetRunVerdict {
        /// The run's id.
        run: String,
        /// The verdict.
        #[serde(default)]
        verdict: Option<RunVerdict>,
    },
    /// The bot's scoreboard. Answered with [`ServerMsg::Scoreboard`].
    Scoreboard {
        /// Bot id.
        bot: String,
    },
    /// Deletes every practice run (test cases stay).
    DeleteAllRuns,
    /// The comparison settings. Answered with [`ServerMsg::ComparePrefs`].
    ListComparePrefs,
    /// Changes the comparison settings.
    SetComparePrefs(ComparePrefs),
}

fn one() -> u32 {
    1
}

/// Which engine runs a bot: Codex, on `OpenRouter`'s models with the
/// household's account, so anyone in the household may give their bots
/// tasks. (oxbot's own loop, `openrouter`, retired: bots that ran on it
/// moved to Codex.)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum EngineKind {
    /// Codex CLI's agent loop, through oxbot's relay (every bot).
    #[default]
    Codex,
}

/// A change the app makes to a bot's page itself ([`ClientMsg::EditBotView`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ViewEdit {
    /// Tick (or untick) the item with this `id`.
    Tick {
        /// The item's `id`.
        item: String,
        /// Ticked or not.
        done: bool,
    },
    /// Remove the ticked items, or (`all`) every item with a tick box.
    Clear {
        /// Every item with a tick box, not just the ticked ones.
        all: bool,
    },
    /// Add by hand (no AI needed), where the page has open: on `day`
    /// (`YYYY-MM-DD`, a Calendar or Plan page), to step `step` (a trail:
    /// an itinerary's day), to tab `tab` (a cards page), a new page of a
    /// reader's story, else to the first list. Items get a tick box.
    Add {
        /// What it says.
        title: String,
        /// The day it goes on.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        day: Option<String>,
        /// The step (from 0) it goes in.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        step: Option<u32>,
        /// The tab (from 0) it goes in.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        #[cfg_attr(feature = "ts", ts(optional))]
        tab: Option<u32>,
    },
    /// Add a step at the end of a trail (an itinerary's next day).
    AddStep {
        /// Its label, e.g. `Day 4 · Kyoto`.
        label: String,
    },
    /// Remove the item with this `id`.
    Remove {
        /// The item's `id`.
        item: String,
    },
    /// Remove page `index` (from 0) of a reader's story.
    RemovePage {
        /// Which page.
        index: u32,
    },
}

/// A ready-made bot in Explore: what it is, what it does and uses, what it
/// asks first, and the instructions it starts with (from the jay-rajan/oxbot-bots repo).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ReadyBot {
    /// Its key (its file's name), e.g. `homework-tutor`.
    pub key: String,
    /// Its suggested name, e.g. `Homework Tutor`.
    pub name: String,
    /// Its shelf: `School`, `Learning`, `Home`, `Health`, `Fun` or `Work`.
    pub kind: String,
    /// One line, for its card.
    pub blurb: String,
    /// What it does, one step each.
    pub does: Vec<String>,
    /// What it uses: `web`, `photos`, `schedule`, `accounts`, `files`,
    /// `calendar`, `groceries`, `records`.
    pub uses: Vec<String>,
    /// What it asks the first time.
    pub asks: Vec<String>,
    /// Its own page beside its chat, by name (e.g. `Plan`), if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    /// It has a page, which can be kept by hand (every layout): it's useful
    /// without AI, on the Family Planner.
    #[serde(default)]
    pub manual: bool,
    /// The instructions it starts with.
    pub instructions: String,
    /// The version of its file (GitHub's id for it; `own` for a family's
    /// own file), so a bot added from an older one is offered the update.
    #[serde(default)]
    pub version: String,
    /// Bots this home already added from it that the viewer can see.
    /// Always sent, even empty: the app reads it on every card.
    #[serde(default)]
    pub added: Vec<ReadyAdded>,
}

/// A bot the home added from a ready-made one, as Explore shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ReadyAdded {
    /// Bot id.
    pub bot: String,
    /// Its name now.
    pub name: String,
    /// The ready-made bot changed since, and the viewer may update it
    /// ([`ClientMsg::UpdateReadyBot`]).
    #[serde(default)]
    pub update: bool,
}

/// Settings → Engines: which engine does what, and whether it can run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct EnginesView {
    /// The notice everyone sees: where bots' model calls go.
    pub notice: String,
    /// The home computer owner's name.
    pub owner: String,
    /// Whether `OpenRouter` bots can run on this Mac now.
    #[serde(default)]
    pub openrouter_ready: bool,
    /// Free models `OpenRouter` bots can use (tools, a big enough window),
    /// for picking one for a bot.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<ModelRow>,
    /// Paid models bots can use, cheapest first, for a bot's own list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paid_models: Vec<ModelRow>,
    /// Suggested model lists by kind of job, each with only the models on
    /// the live list.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_lists: Vec<ModelList>,
    /// The home computer only: the `OpenRouter` account, models, limits and use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openrouter: Option<OpenRouterView>,
    /// Whether Codex bots can run on this Mac now.
    #[serde(default)]
    pub codex_ready: bool,
    /// The home computer only: what was found of Codex.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub codex: Option<CodexView>,
}

/// Settings → Engines → Codex, for the home computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct CodexView {
    /// Where the `codex` program is, if it was found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Its version, if it said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// Why Codex bots can't run, if they can't.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    /// The path the owner set, if any (else it's looked for).
    #[serde(default)]
    pub configured: String,
}

/// Settings → Engines → `OpenRouter`, for the home computer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct OpenRouterView {
    /// Signed in: oxbot has a key.
    pub signed_in: bool,
    /// The AI comes with the home's plan (a cloud home): its limit is the
    /// plan's, and there's no account to connect or sign out of.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub managed: bool,
    /// The key is kept in a private file in the data folder (a test copy),
    /// not the Keychain. Where it is, never the key.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub key_in_file: bool,
    /// The key's limits and today's use, once read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<KeyLimits>,
    /// Paid models that could run the bots, cheapest first (for the paid
    /// fallback).
    #[serde(default)]
    pub paid_models: Vec<ModelRow>,
    /// Free models left out: no tools, or too small a window.
    #[serde(default)]
    pub filtered_out: u32,
    /// When the model list was read (ms since the Unix epoch; 0: never).
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub models_fetched_ms: i64,
    /// The household's settings.
    pub prefs: EnginePrefs,
    /// Today's use (UTC day), per bot and per person.
    #[serde(default)]
    pub usage: Vec<RouterUsage>,
    /// Paid spending this calendar month (UTC), in US dollars.
    #[serde(default)]
    pub spent_this_month_usd: f64,
    /// This calendar month's (UTC) AI use per bot, the most costly first
    /// (Settings → Usage → By bot).
    #[serde(default)]
    pub bots_this_month: Vec<BotSpend>,
    /// What to change on `OpenRouter`'s site when the account's privacy
    /// settings rule out the free models lately.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_policy: Option<String>,
}

/// The `OpenRouter` key's limits and today's use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct KeyLimits {
    /// Spending limit in US dollars (`None`: none).
    #[serde(default)]
    pub limit_usd: Option<f64>,
    /// What's left of it.
    #[serde(default)]
    pub remaining_usd: Option<f64>,
    /// Spent today (UTC).
    #[serde(default)]
    pub usage_daily_usd: f64,
    /// Spent this calendar month (UTC), when the service says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_monthly_usd: Option<f64>,
    /// The account never bought credits (50 free requests a day, not 1,000).
    #[serde(default)]
    pub is_free_tier: bool,
    /// Free-model requests used today, when `OpenRouter` says.
    #[serde(default)]
    pub free_used: Option<u32>,
    /// Free-model requests allowed a day, when `OpenRouter` says.
    #[serde(default)]
    pub free_limit: Option<u32>,
}

/// A model on the list.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ModelRow {
    /// Its id, e.g. `vendor/model:free`.
    pub id: String,
    /// Its name.
    pub name: String,
    /// Context window in tokens.
    pub context_length: u32,
    /// US dollars per million input tokens (0 for free models).
    #[serde(default)]
    pub usd_per_mtok_in: f64,
    /// US dollars per million output tokens.
    #[serde(default)]
    pub usd_per_mtok_out: f64,
}

/// A suggested model list for one kind of job (a bot's settings and the
/// New bot form offer it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ModelList {
    /// Its key, e.g. `research`.
    pub kind: String,
    /// Its name, e.g. `Research and writing`.
    pub label: String,
    /// What it suits, e.g. `long reading, sources, your voice`.
    pub about: String,
    /// The models, in the order they're tried.
    pub models: Vec<String>,
}

/// The first day of a week, for the whole home (Settings → General).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum WeekStart {
    /// Sunday to Saturday (the default).
    #[default]
    Sunday,
    /// Monday to Sunday.
    Monday,
}

impl WeekStart {
    /// Its name: "Sunday".
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sunday => "Sunday",
            Self::Monday => "Monday",
        }
    }
}

/// One bot's AI use this month.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BotSpend {
    /// Bot id.
    pub bot: String,
    /// Its name as the family sees it ("Sam's Assistant" for a person's
    /// own; its id if it was deleted since).
    pub name: String,
    /// Model requests.
    pub requests: u32,
    /// US dollars (free models: 0).
    pub cost_usd: f64,
}

/// One row of today's `OpenRouter` use: a bot's, or a person's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct RouterUsage {
    /// Bot id (a bot's row).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot: Option<String>,
    /// Person's name (a person's row).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub person: Option<String>,
    /// Model requests.
    pub requests: u32,
    /// Tokens sent.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub prompt_tokens: u64,
    /// Tokens answered.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub completion_tokens: u64,
    /// US dollars (free models: 0).
    pub cost_usd: f64,
    /// The model used most.
    #[serde(default)]
    pub model: String,
}

/// The household's engine settings (Settings → Engines).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(default)]
pub struct EnginePrefs {
    /// Use paid models when every free one failed, within
    /// `paid_monthly_cents` (on; settings stored without it load on, and
    /// an owner's explicit `false` stays).
    pub paid_fallback: bool,
    /// Which paid models, by id.
    pub paid_models: Vec<String>,
    /// Most paid spending a calendar month (UTC), in US cents (default
    /// 1000: $10.00). Settings saved with the old daily cap load with this
    /// default.
    pub paid_monthly_cents: u32,
    /// Each bot's model requests a day, unless it has its own (`None`: no
    /// cap). Settings saved with the old built-in 200 load with no cap.
    #[serde(deserialize_with = "no_old_bot_cap")]
    pub bot_daily_requests: Option<u32>,
    /// Each person's model requests a day (`None`: no cap).
    pub person_daily_requests: Option<u32>,
    /// The model people's own Assistants use (`None`: Auto). Settings saved
    /// before the rename call it `herder_model`.
    #[serde(alias = "herder_model")]
    pub assistant_model: Option<String>,
}

/// A bot cap of 200 was the built-in default, never one an owner chose (no
/// screen sets it): it loads as no cap.
fn no_old_bot_cap<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u32>, D::Error> {
    Ok(Option::<u32>::deserialize(d)?.filter(|&n| n != 200))
}

impl Default for EnginePrefs {
    fn default() -> Self {
        Self {
            paid_fallback: true,
            paid_models: Vec::new(),
            paid_monthly_cents: 1000,
            bot_daily_requests: None,
            person_daily_requests: None,
            assistant_model: None,
        }
    }
}

/// A message from the server to a client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    /// Sent once, right after the connection opens.
    Hello(ServerHello),
    /// The app's settings. Sent after [`ServerMsg::Hello`] and whenever they
    /// change.
    Settings(AppSettings),
    /// Reply to [`ClientMsg::ListNetLog`]: the rows the viewer may see,
    /// newest first, and today's sums.
    NetLog {
        /// The rows, newest first.
        rows: Vec<NetRow>,
        /// Today's sums.
        totals: NetTotals,
        /// Older rows exist (ask again with `before_ms`).
        #[serde(default)]
        more: bool,
        /// AI use per bot over the last [`BOT_USAGE_DAYS`] days, busiest
        /// first: the bots the viewer may see the activity of.
        #[serde(default)]
        bot_usage: Vec<BotUsage>,
    },
    /// Reply to [`ClientMsg::ListBots`], and sent to everyone when the list
    /// changes.
    Bots {
        /// All bots on this server.
        bots: Vec<BotInfo>,
    },
    /// Reply to [`ClientMsg::CreateBot`], for the requester only.
    BotCreated(BotInfo),
    /// A stored, numbered event. Clients remember the highest `seq` they saw
    /// so they can catch up after a reconnect.
    Event(BotEvent),
    /// A page of a bot's stored events, oldest first: the answer to
    /// [`ClientMsg::OpenBot`] (its latest events) or [`ClientMsg::Older`].
    History {
        /// Bot id.
        bot: String,
        /// The events, oldest first.
        events: Vec<BotEvent>,
        /// Number of the oldest event in this page (0 if it's empty): ask
        /// for [`ClientMsg::Older`] events before it.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        first_seq: u64,
        /// Whether there are events before this page.
        has_older: bool,
    },
    /// A live piece of the reply as it's being written. Not stored: the full
    /// text arrives later as an [`EventKind::AssistantMessage`].
    Delta {
        /// Bot id.
        bot: String,
        /// The new text.
        text: String,
    },
    /// The page a bot is browsing now, for whoever has its chat on screen
    /// ([`ClientMsg::Watch`]): every few seconds while it browses for
    /// someone (not a schedule's run). Not stored; never a sign-in or
    /// payment page.
    Peek {
        /// Bot id.
        bot: String,
        /// The page's address.
        url: String,
        /// Its title.
        title: String,
        /// A `data:image/jpeg;base64,…` URL.
        image: String,
    },
    /// What a bot is doing right now, for a live "Working…" line. Not
    /// stored; cleared by the turn's [`EventKind::TurnDone`].
    Activity {
        /// Bot id.
        bot: String,
        /// Short label, e.g. `Thinking…` or `Using browser: navigate_page…`.
        text: String,
    },
    /// A line from the server's log, so the app sees what the terminal
    /// shows. Sent live, plus the recent ones right after [`ServerMsg::Hello`].
    Log(LogLine),
    /// A bot's browser changed state.
    Browser {
        /// Bot id.
        bot: String,
        /// What its browser is doing.
        state: BrowserState,
    },
    /// A bot wants to do something that needs the user's yes. Sent to every
    /// client when it happens, and for each open one on connect.
    ApprovalNeeded(Approval),
    /// An approval was answered or timed out; clients drop the card.
    ApprovalResolved {
        /// The approval's id.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: u64,
    },
    /// A bot needs the user to sign in to a site. Sent to every client when
    /// it happens or changes (the window opened), and for each open one on
    /// connect.
    SignInNeeded(SignInRequest),
    /// The sign-in page as it looks now ([`ClientMsg::SignInFrame`]):
    /// to the connection that asked only.
    SignInFrame {
        /// The request's id.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: u64,
        /// The page as a JPEG, base64.
        image: String,
        /// The page's width and height in its own (CSS) pixels: a tap at
        /// a point of the picture is that point scaled to these.
        width: u32,
        /// See `width`.
        height: u32,
        /// The page's address, to show where it is.
        url: String,
        /// Its sign-in boxes, to fill from the device (none from an older
        /// home computer, or a page without them).
        #[serde(default)]
        fields: Vec<SignInField>,
        /// Its choices: a radio list, or buttons such as "Text me" and
        /// "Email me" ([`SignInInput::Press`]).
        #[serde(default)]
        choices: Vec<SignInChoice>,
        /// Its main button ("Next", "Sign in"): what sending the form
        /// presses.
        #[serde(default)]
        button: Option<SignInButton>,
        /// The page's heading ("Where should we send your code?"), or empty.
        #[serde(default)]
        heading: String,
        /// The picture is the whole page, not just the screen (asked for
        /// with `full`): it's for reading, not for tapping.
        #[serde(default)]
        full: bool,
    },
    /// A sign-in request was answered or timed out; clients drop it.
    SignInResolved {
        /// The request's id.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: u64,
        /// oxbot saw the person signed in (the card can say so).
        #[serde(default)]
        signed_in: bool,
    },
    /// What's installed and what's missing (Codex, Chrome, Node.js).
    /// Sent after [`ServerMsg::Hello`] and after [`ClientMsg::CheckSetup`].
    Setup(SetupReport),
    /// The sites a browser is signed in to: the home browser (shared bots)
    /// or one person's own (their private bots). Sent after
    /// [`ServerMsg::Hello`] (home, then yours) and whenever a list changes.
    Sites {
        /// Newest sign-in first.
        sites: Vec<SiteInfo>,
        /// Whose browser: `None` for home, else the person's name. A client
        /// only gets home and its own person's.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<String>,
        /// Server only, never sent: the owner's person id, which decides
        /// who gets it (names are only shown).
        #[serde(skip)]
        owner_id: Option<String>,
    },
    /// The websites with fine-grained control, where bots do one step at
    /// a time (main domains, sorted). Everywhere else they may do several
    /// steps at once. Sent after [`ServerMsg::Hello`] and whenever it
    /// changes; only the home computer changes it.
    FineGrainedSites {
        /// The sites.
        sites: Vec<String>,
    },
    /// Home computer only: a pairing code is ready to scan or type. Good once,
    /// until `expires_ms`.
    Pairing(PairingCode),
    /// Home computer only: the pairing code was used, cancelled or ran out.
    PairingClosed,
    /// Home computer only: the paired devices. Sent after [`ServerMsg::Hello`] and
    /// whenever one pairs, connects, leaves or is removed.
    Devices {
        /// Oldest first.
        devices: Vec<DeviceInfo>,
    },
    /// Home computer only: whether the device door is open, which networks phones may
    /// use, and the name it shows. Sent with [`ServerMsg::Devices`] and when
    /// any of it changes.
    Door(DoorState),
    /// The people who have sent messages, each with their own color. Sent
    /// after [`ServerMsg::Hello`] and when someone new appears.
    People {
        /// Everyone, in the order oxbot first saw them.
        people: Vec<Person>,
    },
    /// Your own sidebar sections and which bots are in them. Sent after
    /// [`ServerMsg::Hello`] (even with none) and when you change them; only
    /// your own connections get it.
    Sections {
        /// In order.
        sections: Vec<SectionInfo>,
        /// Bot id → the id of the section it's in. Bots not in a section
        /// aren't listed.
        placed: BTreeMap<String, String>,
        /// Server only, never sent: whose sections, which decides who gets
        /// them.
        #[serde(skip)]
        owner_id: Option<String>,
    },
    /// Something the user should know that isn't an error.
    Notice {
        /// The message, for the user.
        message: String,
        /// Whose it is, if it's about one person's own browser: only they
        /// (and the home computer) get it. `None` for everyone.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<String>,
        /// Server only, never sent: the owner's person id, which decides
        /// who gets it (names are only shown).
        #[serde(skip)]
        owner_id: Option<String>,
    },
    /// A bot's "Always allowed" rules: the answer to
    /// [`ClientMsg::ListAllowRules`], and sent again whenever they change.
    /// Only to clients that may manage the bot.
    AllowRules {
        /// Bot id.
        bot: String,
        /// Newest first.
        rules: Vec<AllowRule>,
    },
    /// A research report to show: the answer to [`ClientMsg::OpenReport`],
    /// for the client that asked.
    Report(ReportView),
    /// A bot's research reports: the answer to [`ClientMsg::ListReports`]
    /// and [`ClientMsg::DeleteReport`].
    Reports {
        /// Bot id.
        bot: String,
        /// Newest first.
        reports: Vec<ReportInfo>,
    },
    /// A bot's notes, oldest first: the answer to
    /// [`ClientMsg::ListBotNotes`], and sent to everyone who sees the bot
    /// when they change.
    BotNotes {
        /// Bot id.
        bot: String,
        /// The notes.
        notes: Vec<BotNoteInfo>,
    },
    /// Use passed 90% (or all) of one of the household's
    /// `OpenRouter` limits. Sent to everyone once per level per window, and
    /// on connect for a window's latest alert until the window resets.
    /// Never sent while alerts are off.
    UsageAlert(UsageAlert),
    /// What the Mac heard so far while dictating ([`ClientMsg::Dictate`]),
    /// for the connection that asked only. Each one replaces the last;
    /// `done` ends it.
    Dictation {
        /// Everything heard since dictation started.
        text: String,
        /// Dictation stopped.
        #[serde(default)]
        done: bool,
        /// Why it stopped early, for the user.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    /// A bot's page, as the bot wrote it (Markdown): the answer to
    /// [`ClientMsg::GetBotView`].
    BotView {
        /// Bot id.
        bot: String,
        /// Its page; `None` until the bot has written one.
        text: Option<String>,
    },
    /// Explore's ready-made bots: the answer to [`ClientMsg::ListReadyBots`].
    ReadyBots {
        /// By shelf, then name.
        bots: Vec<ReadyBot>,
    },
    /// Settings → Engines. The home computer gets all of it; everyone else the
    /// notice and whether `OpenRouter` is ready. The answer to
    /// [`ClientMsg::ListEngines`], and sent again when it changes.
    Engines(EnginesView),
    /// The `OpenRouter` sign-in page, for the home computer connection that asked: in
    /// case no browser window opened.
    OpenRouterAuth {
        /// The page's address.
        url: String,
    },
    /// What an `OpenRouter` bot's turn used, for the chat's footer.
    Meter {
        /// Bot id.
        bot: String,
        /// The model that answered (the last one, if several did).
        model: String,
        /// Model requests in the turn.
        requests: u32,
        /// US dollars (free models: 0).
        cost_usd: f64,
    },
    /// The bot's thumbs and the turns kept as test cases (the owner's).
    Ratings {
        /// Bot id.
        bot: String,
        /// `turn_done` event → thumbs up (true) or down.
        #[cfg_attr(feature = "ts", ts(type = "{ [key in number]?: boolean }"))]
        ratings: BTreeMap<u64, bool>,
        /// `turn_done` events already kept as test cases.
        #[cfg_attr(feature = "ts", ts(type = "Array<number>"))]
        cases: Vec<u64>,
    },
    /// Reply to [`ClientMsg::DraftTestCase`].
    CaseDraft(CaseDraft),
    /// The bot's test cases (the owner's).
    TestCases {
        /// Bot id.
        bot: String,
        /// Newest first.
        cases: Vec<TestCaseInfo>,
    },
    /// Reply to [`ClientMsg::EstimateBatch`].
    BatchEstimate(BatchEstimate),
    /// How a batch is getting on (the owner's).
    BatchProgress {
        /// The batch's id.
        batch: String,
        /// Bot id.
        bot: String,
        /// Runs finished.
        done: u32,
        /// Runs in all.
        total: u32,
        /// `queued`, `running`, `paused`, `done` or `stopped`.
        status: String,
        /// Why it's paused.
        #[serde(default)]
        paused_reason: Option<String>,
    },
    /// A run changed (the owner's).
    TrialRun(Box<RunInfo>),
    /// Something a run did, for its own transcript (the owner's; never a
    /// bot's chat).
    TrialEvent {
        /// The run's id.
        run: String,
        /// What happened (`bot` is the run's id).
        event: BotEvent,
    },
    /// The bot's runs (the owner's).
    Runs {
        /// Bot id.
        bot: String,
        /// Newest first.
        runs: Vec<RunInfo>,
    },
    /// One run, next to the original (the owner's).
    RunDetail {
        /// The run.
        run: Box<RunInfo>,
        /// Its transcript.
        events: Vec<BotEvent>,
        /// The original turn, as a run.
        #[serde(default)]
        original: Option<Box<RunInfo>>,
        /// The original turn's events from the chat.
        #[serde(default)]
        original_events: Vec<BotEvent>,
    },
    /// The bot's scoreboard (the owner's).
    Scoreboard {
        /// Bot id.
        bot: String,
        /// One row per engine and model; Codex's first.
        rows: Vec<ScoreRow>,
    },
    /// The comparison settings (the owner's).
    ComparePrefs(ComparePrefs),
    /// Schedules: the answer to [`ClientMsg::ListSchedules`].
    Schedules {
        /// The bot asked about; `None` for all.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bot: Option<String>,
        /// Soonest first.
        schedules: Vec<ScheduleInfo>,
    },
    /// Schedules changed (made, paused, deleted, or one ran): a client
    /// showing a list asks for it again. Says nothing about which.
    SchedulesChanged,
    /// The Home calendar's events: the answer to [`ClientMsg::HomeEvents`].
    HomeEvents {
        /// First day asked for.
        from: String,
        /// Last day asked for.
        to: String,
        /// Earliest first; repeating ones once, as they were first set.
        events: Vec<HomeEventInfo>,
    },
    /// Recently deleted events, latest first: the answer to
    /// [`ClientMsg::DeletedEvents`].
    DeletedEvents {
        /// The events.
        events: Vec<HomeEventInfo>,
    },
    /// A change this client made to the Home, so it can offer Undo.
    HomeSaved {
        /// The change, for [`ClientMsg::UndoHomeChange`].
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        change: i64,
        /// The event.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
        /// `add`, `change`, `delete`, `restore` or `undo`.
        action: String,
        /// The event's title.
        title: String,
        /// The bot that made the change (the Calendar bot, asked in its
        /// chat), sent to everyone who sees it; none for this client's own.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        bot: Option<String>,
    },
    /// Something in the Home changed: a client showing it asks again.
    /// Says nothing about what.
    HomeChanged,
    /// A bot's page changed (the bot rewrote it, or someone ticked an
    /// item): a client showing it asks again ([`ClientMsg::GetBotView`]).
    /// Sent to everyone who sees the bot.
    BotViewChanged {
        /// Bot id.
        bot: String,
    },
    /// A bot's task plan changed: started, a step moved on, the plan
    /// changed, it waits or it ended. Also sent for each bot's open task
    /// when a client subscribes. Only from a home with
    /// [`TASK_PLANS_FEATURE`].
    TaskChanged {
        /// Bot id.
        bot: String,
        /// The task as it is now.
        task: TaskView,
    },
    /// The Meal Plan's dishes: the answer to [`ClientMsg::HomeMeals`].
    HomeMeals {
        /// First day asked for.
        from: String,
        /// Last day asked for.
        to: String,
        /// By day, then breakfast, lunch, dinner.
        meals: Vec<MealInfo>,
    },
    /// The family's memory: the answer to [`ClientMsg::GetFamilyMemory`],
    /// and to everyone after each change to it.
    FamilyMemory {
        /// Oldest first.
        items: Vec<FamilyFactInfo>,
    },
    /// A person's memory: the answer to [`ClientMsg::GetMemory`], and after
    /// each change to it.
    Memory {
        /// Whose (their name).
        person: String,
        /// Oldest first.
        items: Vec<MemoryItem>,
    },
    /// The grocery list: the answer to [`ClientMsg::Groceries`].
    Groceries {
        /// What's still to get first, by aisle.
        items: Vec<GroceryInfo>,
    },
    /// Records: the answer to [`ClientMsg::HomeNotes`].
    HomeNotes {
        /// Latest day first.
        notes: Vec<HomeNoteInfo>,
    },
    /// One's own profile: sent when a person's connection opens, and as the
    /// answer to [`ClientMsg::SetProfile`] and [`ClientMsg::GetProfile`].
    Profile(ProfileView),
    /// Someone's profile or the home area changed: a client showing its own
    /// profile asks for it again.
    ProfilesChanged,
    /// For one person's devices: a scheduled run ended or needs them, e.g.
    /// `Prep: Day 3 plan is ready.`
    Notify {
        /// Bot id.
        bot: String,
        /// The line to show.
        text: String,
        /// It waits for them (an approval request or a sign-in), rather
        /// than ended.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        waiting: bool,
        /// Server only, never sent: whose it is (only their connections
        /// get it).
        #[serde(skip)]
        person_id: String,
        /// Server only, never sent: how the run ended, for its push:
        /// `done`, `failed` or `skipped` (empty while it waits).
        #[serde(skip)]
        outcome: String,
    },
    /// Something the client asked for went wrong.
    Error {
        /// What went wrong, for the user.
        message: String,
    },
}

/// Use passed a level of one of the household's `OpenRouter` limits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct UsageAlert {
    /// oxbot's name for the window, e.g. `openrouter_free_daily` or
    /// `openrouter_bot_daily:<bot>`.
    pub limit: String,
    /// The level passed: 90 or 100 (50 and 80 before Dec 2026).
    pub level: u8,
    /// How much was used when it passed it, from 0 to 1.
    pub used: f64,
    /// When the window resets (ms since the Unix epoch; 0 if unknown).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub resets_at_ms: i64,
    /// Ready to show, e.g. `Free requests today are at 52%. Resets in 2 h
    /// 10 min.`
    pub message: String,
}

/// The app-wide settings shown in the Settings panel.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[allow(
    clippy::struct_excessive_bools,
    reason = "a wire message: each flag is its own JSON field"
)]
pub struct AppSettings {
    /// The oxbot version running.
    pub version: String,
    /// Where oxbot keeps its bots and history.
    pub data_dir: String,
    /// Whether oxbot starts when the user logs in to the Mac; `None` when
    /// this server can't change it (it isn't the desktop app).
    pub launch_at_login: Option<bool>,
    /// Who this client's messages are sent as, e.g. `Jayadev`.
    #[serde(default)]
    pub you: String,
    /// Whether this client is on the home computer itself, which can see, change and
    /// delete every bot, private ones included.
    #[serde(default)]
    pub home_computer: bool,
    /// Whether this client may administer the home: the home computer, or
    /// one of its administrators on any device. They see and manage every
    /// bot, the people and the home's settings.
    #[serde(default)]
    pub admin: bool,
    /// The home's area (city, region) that bots use for local results;
    /// empty when nobody has set it. Administrators change it.
    #[serde(default)]
    pub home_area: String,
    /// The first day of the week for every calendar in the home.
    #[serde(default)]
    pub week_start: WeekStart,
    /// The country the home is in, as an ISO code like `CA`; empty when
    /// nobody has chosen it. Administrators change it.
    #[serde(default)]
    pub home_country: String,
    /// Whether oxbot tells the user when use passes 90% of the
    /// household's `OpenRouter` limits.
    #[serde(default = "yes")]
    pub usage_alerts: bool,
    /// After how many hours of quiet a bot's next turn starts a new
    /// conversation (0: never; see [`ClientMsg::SetFreshAfter`]).
    #[serde(default = "six")]
    pub fresh_after_hours: u32,
    /// Whether task plans are on in this home (off by default): bots plan
    /// a task with several steps and carry it out step by step, and the app
    /// shows a plan card ([`ServerMsg::TaskChanged`]). Off, a bot says its
    /// plan in a line before it starts.
    #[serde(default)]
    pub task_plans: bool,
    /// Whether this client may dictate with the Mac's microphone: the home computer
    /// only, and only where the Mac can recognize speech on-device.
    #[serde(default)]
    pub dictation: bool,
    /// Whether this client is the home computer's owner (the home computer, or the home computer's
    /// person on a device): the only one who compares engines.
    #[serde(default)]
    pub owner: bool,
    /// Whether developer tools (comparing AI models) are on: only when the
    /// app started with `OXBOT_DEV_TOOLS=1`. Off, the page hides Compare,
    /// thumbs and test cases, and the server refuses their messages.
    #[serde(default)]
    pub dev_tools: bool,
    /// The home computer owner's name, e.g. `Jay`.
    #[serde(default)]
    pub owner_name: String,
    /// Whether `OpenRouter` bots can run on this Mac now.
    #[serde(default)]
    pub openrouter_ready: bool,
    /// Whether Codex bots can run on this Mac now.
    #[serde(default)]
    pub codex_ready: bool,
    /// The `OpenRouter` key is still being read: the Mac's Keychain may be
    /// asking the person to allow oxbot.
    #[serde(default)]
    pub keychain_waiting: bool,
    /// Whether oxbot keeps the Mac awake while it's plugged in, so
    /// schedules run on time (the screen still sleeps); `None` when it
    /// doesn't apply: not the home computer, or not a Mac.
    #[serde(default)]
    pub keep_awake: Option<bool>,
    /// The oxbot app's own update, for the home computer; `None` when it
    /// doesn't apply (`oxbot serve`, a build without updates, a device).
    #[serde(default)]
    pub update: Option<AppUpdate>,
}

/// Where the oxbot app's update stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum UpdateState {
    /// Nothing newer (or not checked yet).
    UpToDate,
    /// Asking for the latest version.
    Checking,
    /// Fetching a newer version in the background.
    Downloading,
    /// A newer version is here, waiting to be installed.
    Ready,
    /// Stopping, replacing the app and starting again.
    Installing,
    /// The last check or download failed ([`AppUpdate::message`] says why).
    Failed,
}

/// The oxbot app's update, as Settings shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AppUpdate {
    /// Where it stands.
    pub state: UpdateState,
    /// The newer version, once one is found.
    pub version: Option<String>,
    /// That version's release notes, on the web.
    pub notes_url: Option<String>,
    /// A plain-word line: what it waits for, or what went wrong.
    pub message: Option<String>,
    /// When it last asked for the latest version.
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub checked_ms: Option<i64>,
}

fn yes() -> bool {
    true
}

/// What the person does on a sign-in page from their device
/// ([`ClientMsg::SignInInput`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum SignInInput {
    /// A tap at a point of the page, in its own (CSS) pixels.
    Tap {
        /// From the left.
        x: i32,
        /// From the top.
        y: i32,
    },
    /// Text typed into whatever has focus.
    Text {
        /// The text.
        text: String,
    },
    /// One key: `Enter`, `Tab`, `Backspace`, `Escape` or an arrow.
    Key {
        /// The key's name.
        key: String,
    },
    /// Scrolling down (positive) or up.
    Scroll {
        /// Pixels.
        dy: i32,
    },
    /// The page at a phone's width (its mobile layout, easy to use on a
    /// phone), or at the browser window's own size: the desktop site.
    View {
        /// The desktop site.
        desktop: bool,
    },
    /// Start the sign-in again: pop-ups it opened close, and the site's
    /// sign-in page loads afresh (stuck on a blank Google pop-up, say).
    Restart,
    /// Type into one of the page's sign-in boxes ([`SignInField`]): it
    /// goes into the page only; nothing keeps or logs it.
    Fill {
        /// The box's id.
        field: String,
        /// What goes in it.
        text: String,
    },
    /// Tick (or clear) one of its checkboxes: the site's own "remember me".
    Check {
        /// The box's id.
        field: String,
        /// Ticked.
        on: bool,
    },
    /// Send the form a box is in (its own submit button, else Enter).
    Submit {
        /// The box's id.
        field: String,
    },
    /// Choose one of the page's choices ([`SignInChoice`]), or press its
    /// main button ([`SignInButton`]).
    Press {
        /// The choice's or button's id.
        field: String,
    },
    /// A tap on the whole-page picture (a [`ServerMsg::SignInFrame`] with
    /// `full`), in the page's own (CSS) pixels from its top: the home
    /// scrolls there and taps. A box tapped this way joins the next step's
    /// form. Only to a home with [`SIGN_IN_PAGE_TAPS_FEATURE`].
    TapPage {
        /// From the left.
        x: i32,
        /// From the page's top.
        y: i32,
    },
}

/// One of a sign-in page's choices ([`ServerMsg::SignInFrame`]): a radio
/// ("Text •••123") or a button ("Email me", "I have a code").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SignInChoice {
    /// Which, for [`SignInInput::Press`].
    pub id: String,
    /// `radio` or `button`.
    pub kind: String,
    /// What it says.
    pub label: String,
    /// A radio's group (its name on the page), or empty.
    #[serde(default)]
    pub group: String,
    /// A radio that's chosen.
    #[serde(default)]
    pub checked: bool,
}

/// A sign-in page's main button ([`ServerMsg::SignInFrame`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SignInButton {
    /// Which, for [`SignInInput::Press`].
    pub id: String,
    /// What it says ("Next").
    #[serde(default)]
    pub label: String,
}

/// A sign-in box on the page ([`ServerMsg::SignInFrame`]), for a device to
/// show as its own field. Never its value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SignInField {
    /// Which box, for [`SignInInput::Fill`] and the rest.
    pub id: String,
    /// `username` (an email, phone or user name), `password`, `code` (a
    /// one-time, verification or CAPTCHA code), `text` (another box of the
    /// sign-in form: a client card number, a date of birth) or `remember`
    /// (the site's own "remember me" checkbox).
    pub kind: String,
    /// Its label on the page, if it has one ("Email address").
    #[serde(default)]
    pub label: String,
    /// Something is in it already.
    #[serde(default)]
    pub filled: bool,
    /// A checkbox that's ticked.
    #[serde(default)]
    pub checked: bool,
}

/// A bot asking the user to sign in to a site in the shared browser.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SignInRequest {
    /// Id to answer it with.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub id: u64,
    /// Bot id.
    pub bot: String,
    /// The sign-in page.
    pub url: String,
    /// Its site, e.g. `mail.google.com`.
    pub site: String,
    /// Why the bot needs it, in its words.
    pub why: String,
    /// What oxbot stopped the bot doing until the site is signed in to,
    /// e.g. `adding to your cart` (the card says "… needs you to sign in
    /// to walmart.ca before adding to your cart"). `None` when the bot
    /// asked by itself.
    #[serde(default)]
    pub before: Option<String>,
    /// Whether the sign-in window is open now.
    pub window_open: bool,
    /// Server only, never sent: the one person (besides the home computer) who may
    /// see and answer it, when the browser is theirs and others may use
    /// the bot (a bot shared with picked people signs in as its maker).
    #[serde(skip)]
    pub only: Option<String>,
}

/// How a sign-in request ended, as stored in the chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum SignInOutcome {
    /// The user signed in.
    Done,
    /// The user gave up.
    Cancelled,
    /// Nobody answered in time.
    TimedOut,
}

/// The result of oxbot's setup check.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SetupReport {
    /// Every check, in order.
    pub checks: Vec<SetupCheck>,
}

impl SetupReport {
    /// Whether everything oxbot needs is there (optional checks don't count).
    #[must_use]
    pub fn ready(&self) -> bool {
        self.checks.iter().all(|c| c.ok || c.optional)
    }
}

/// One of a person's sidebar sections.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SectionInfo {
    /// Its id, e.g. `s_0123456789abcdef`.
    pub id: String,
    /// Its name, e.g. `Kitchen`.
    pub name: String,
}

/// A site the user signed in to through oxbot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SiteInfo {
    /// Its main domain, e.g. `google.com` (for a sign-in at
    /// accounts.google.com) or `substack.com`.
    pub site: String,
    /// When the user last signed in (ms since the Unix epoch).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub signed_in_ms: i64,
    /// The site's icon, as Chrome saved it (a `data:image/png` URL), if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
}

/// One thing oxbot needs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SetupCheck {
    /// Stable id, e.g. `codex`, `chrome`, `node`.
    pub id: String,
    /// What it is, e.g. `Codex`.
    pub name: String,
    /// Whether it's there.
    pub ok: bool,
    /// What oxbot found, or what's wrong, in plain words.
    pub detail: String,
    /// What to do about it, if it's missing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
    /// Nice to have, not needed (e.g. video and dictation).
    #[serde(default)]
    pub optional: bool,
}

/// A code that pairs one device with the home computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PairingCode {
    /// Who the device will belong to.
    pub person: String,
    /// What to type on the device, e.g. `K7QM-3XRP`.
    pub code: String,
    /// Everything the device needs (addresses, the home computer's certificate
    /// fingerprint, the code), as an `oxbot://pair?...` link. The QR code
    /// holds this.
    pub link: String,
    /// The QR code of `link`, as an SVG drawing.
    pub qr_svg: String,
    /// When the code stops working (ms since the Unix epoch).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub expires_ms: i64,
}

/// A phone or laptop paired with the home computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DeviceInfo {
    /// Its id.
    pub id: String,
    /// Who it belongs to; they act as this person.
    pub person: String,
    /// The device's name, e.g. `Pixel 10 Pro XL`.
    pub name: String,
    /// When it paired (ms since the Unix epoch).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub paired_ms: i64,
    /// When it last connected (ms since the Unix epoch).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub last_seen_ms: i64,
    /// Connected right now.
    pub online: bool,
}

/// A network phones may use to reach the home computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DoorNetwork {
    /// The router's hardware address, e.g. `a4:2b:b0:12:34:56`. A café's
    /// Wi-Fi can copy a network's name, not this.
    pub id: String,
    /// What to call it: the Wi-Fi name if the Mac can read it, else its
    /// address range, e.g. `192.168.1.x`.
    pub label: String,
    /// The Mac is on it now.
    #[serde(default)]
    pub here: bool,
}

/// The device door, as Settings → devices shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct DoorState {
    /// Phones can connect right now.
    pub open: bool,
    /// Why it's closed, in plain words (empty when open).
    #[serde(default)]
    pub why: String,
    /// Networks phones may use.
    pub networks: Vec<DoorNetwork>,
    /// The network the Mac is on now, if it can tell (listed or not).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<DoorNetwork>,
    /// The name phones see.
    pub name: String,
}

/// What a device sends to pair: `POST /pair` on the device door.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PairRequest {
    /// The code from the home computer's screen.
    pub code: String,
    /// The device's name, e.g. `Pixel 10 Pro XL`.
    pub device: String,
}

/// The home computer's answer to a good [`PairRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct PairReply {
    /// The new device's id.
    pub id: String,
    /// Who it belongs to.
    pub person: String,
    /// The home computer's name, e.g. `Jay's Mac mini`.
    /// (`farm` from a home computer that isn't updated yet.)
    #[serde(alias = "farm")]
    pub home_computer: String,
    /// The device's key: sent once, kept by the device, shown on every
    /// connection as `Authorization: Bearer <key>`.
    pub key: String,
    /// A cloud home's wake key for this device (from its accounts
    /// service), in place of the one in the pairing link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake_key: Option<String>,
}

/// How a Home calendar event repeats.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct EventRepeat {
    /// `day`, `week`, `month` or `year`.
    pub every: String,
    /// Its last day (`2027-06-30`), if it has one.
    #[serde(default)]
    pub until: Option<String>,
}

/// A planned dish as a person writes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MealInput {
    /// Its day, `2026-11-17`.
    pub day: String,
    /// `breakfast`, `lunch` or `dinner`.
    pub slot: String,
    /// What it is ("Chicken tacos").
    pub title: String,
    /// More: a recipe link, what to prep, who's cooking.
    #[serde(default)]
    pub notes: String,
    /// Who it's for, by name; none: everyone.
    #[serde(default)]
    pub people: Vec<String>,
}

/// A planned dish on the Meal Plan.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MealInfo {
    /// Its id.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub id: i64,
    /// What it says.
    pub meal: MealInput,
    /// Who planned it (a person's or bot's name).
    pub made_by: String,
}

/// A grocery item as a person writes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct GroceryInput {
    /// What to buy.
    pub name: String,
    /// How much ("2 L"), if said.
    #[serde(default)]
    pub qty: String,
    /// Where in the store ("Dairy"); empty: oxbot doesn't know.
    #[serde(default)]
    pub aisle: String,
}

/// One fact in the family's memory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FamilyFactInfo {
    /// Its id.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub id: i64,
    /// The fact, e.g. `Arjun is allergic to peanuts`.
    pub text: String,
    /// Where it came from: a bot's name, or `None` when a person added it.
    pub from: Option<String>,
}

/// One thing bots should remember about a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct MemoryItem {
    /// Its id.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub id: i64,
    /// What to remember, e.g. `Vegetarian`.
    pub text: String,
}

/// An item on the grocery list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct GroceryInfo {
    /// Its id.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub id: i64,
    /// What it says.
    pub item: GroceryInput,
    /// Got (ticked off).
    pub done: bool,
    /// The dish it's for, if any.
    #[serde(default)]
    pub for_meal: String,
    /// Who added it.
    pub added_by: String,
}

/// A note as a person writes it (or changes it).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct NoteInput {
    /// What it is ("Akhila's blood test"); empty: the file's name.
    #[serde(default)]
    pub title: String,
    /// Its day, `2026-11-17`; empty: none given (the document's, if the
    /// AI reads it, or else the day it was uploaded).
    #[serde(default)]
    pub day: String,
    /// Its topic ("Medical"); empty: Unsorted.
    #[serde(default)]
    pub topic: String,
    /// Words to find it by.
    #[serde(default)]
    pub tags: Vec<String>,
    /// Who it's about, by name.
    #[serde(default)]
    pub people: Vec<String>,
}

/// What a person said about one file they attached in Records.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct NoteUpload {
    /// The upload ([`Attachment::id`]).
    pub id: String,
    /// What they said about it.
    pub note: NoteInput,
}

/// A record a phone keeps a copy of (the device door's `GET /records`):
/// enough to tell whether its copy is current.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeptRecord {
    /// [`HomeNoteInfo::id`].
    pub id: i64,
    /// Its file's name as uploaded (`Report card.pdf`): the phone keeps it
    /// under this name, so the app that opens it sees the right kind.
    pub name: String,
    /// Its size in bytes.
    pub size: u64,
    /// When it last changed: a copy older than this is fetched again.
    pub updated_ms: i64,
}

/// A note in Records: a file the family keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HomeNoteInfo {
    /// Its id.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub id: i64,
    /// What it is.
    pub title: String,
    /// Its day, `2026-11-17`.
    pub day: String,
    /// Where the day came from: `you`, `document` or `upload`.
    pub day_from: String,
    /// Its topic; empty: Unsorted.
    pub topic: String,
    /// Words to find it by.
    pub tags: Vec<String>,
    /// Who it's about, by name.
    pub people: Vec<String>,
    /// A line about what's in it.
    pub summary: String,
    /// Where it's kept, below the Records folder
    /// (`2026/Medical/2026-11-17 Blood test.pdf`).
    pub file: String,
    /// Its name as uploaded.
    pub name: String,
    /// What kind of file.
    pub kind: AttachmentKind,
    /// Its size in bytes.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub size: u64,
    /// Kept private: the AI never read it.
    pub private: bool,
    /// When it was uploaded.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub uploaded_ms: i64,
    /// Who uploaded it.
    pub uploaded_by: String,
}

/// An event as a person writes it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct EventInput {
    /// What it is.
    pub title: String,
    /// When it starts, local time (`2026-11-17T17:30`), or its day
    /// (`2026-11-20`) when it's all day.
    pub starts: String,
    /// When it ends, the same way.
    #[serde(default)]
    pub ends: Option<String>,
    /// Where.
    #[serde(default)]
    pub place: String,
    /// Who it's for, by name.
    #[serde(default)]
    pub people: Vec<String>,
    /// More about it.
    #[serde(default)]
    pub notes: String,
    /// How it repeats.
    #[serde(default)]
    pub repeat: Option<EventRepeat>,
    /// Minutes before, to remind its people.
    #[serde(default)]
    pub remind_min: Option<u32>,
}

/// An event on the Home calendar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct HomeEventInfo {
    /// Its id.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub id: i64,
    /// What it says.
    pub event: EventInput,
    /// Whether it's all day.
    pub all_day: bool,
    /// What it came from (`meal:12`, `note:5`), if not added by hand.
    #[serde(default)]
    pub source: String,
    /// Who added it (a person's or bot's name).
    pub made_by: String,
    /// Who changed it last.
    pub changed_by: String,
    /// When it was last changed.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub updated_ms: i64,
    /// When it was deleted (Recently deleted).
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub deleted_ms: Option<i64>,
}

/// Someone who sends messages, with the color they keep.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Person {
    /// Their name, e.g. `Jayadev`.
    pub name: String,
    /// Their color, e.g. `#2F6FEB`.
    pub color: String,
    /// `owner`, `adult` or `kid` (empty from an older oxbot).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub role: String,
    /// Their photo, a small `data:image/…` URL, if they chose one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo: Option<String>,
    /// An administrator: sees and manages every bot, the people and the
    /// home's settings, from any device.
    #[serde(default)]
    pub admin: bool,
}

/// One's own profile, as Settings → People and the welcome screen show it.
/// Only its person gets it (the home area is everyone's).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[allow(
    clippy::struct_excessive_bools,
    reason = "a wire message: each flag is its own JSON field"
)]
pub struct ProfileView {
    /// Their name.
    pub name: String,
    /// Their color.
    pub color: String,
    /// The colors to choose from.
    pub colors: Vec<String>,
    /// Their photo, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub photo: Option<String>,
    /// `owner`, `adult` or `kid`.
    pub role: String,
    /// Food needs.
    pub food: String,
    /// Bots may use them.
    pub food_use: bool,
    /// Languages.
    pub languages: String,
    /// Bots may use them.
    pub languages_use: bool,
    /// Notes for bots.
    pub notes: String,
    /// Bots may use them.
    pub notes_use: bool,
    /// The home's area, e.g. `Toronto, ON` (the owner sets it).
    pub home_area: String,
    /// Bots may use it.
    pub home_area_use: bool,
    /// Whether this client may change the home area (the owner).
    pub can_edit_area: bool,
    /// Show the welcome screen: they haven't filled this in yet.
    pub welcome: bool,
    /// They're the owner and haven't confirmed they're 18 or older and
    /// accept the terms yet.
    pub owner_confirm: bool,
    /// The home's AI comes from oxbot's own service (a rented computer):
    /// the owner accepts oxbot's terms only, not an AI account's.
    #[serde(default)]
    pub ai_from_service: bool,
    /// The home's plan has no AI (a cloud home on the Family Planner): bots
    /// can't be asked; pages are kept by hand.
    #[serde(default)]
    pub ai_off: bool,
    /// A cloud home's plan, in words, e.g. "Pro", "Max" or "Family Planner"
    /// (shown under oxbot's name); none for a home on a Mac.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub plan: Option<String>,
    /// How many people the home's plan allows on its household list (4 on
    /// the Family Planner, 6 otherwise).
    #[serde(default = "six")]
    pub max_people: u32,
}

/// The household limit an older home computer didn't send.
const fn six() -> u32 {
    6
}

/// One's own profile as saved from the welcome screen or Settings →
/// People ([`ClientMsg::SetProfile`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "a wire message: each flag is its own JSON field"
)]
pub struct ProfileEdit {
    /// Their name.
    pub name: String,
    /// Their color, one of [`ProfileView::colors`].
    pub color: String,
    /// A small `data:image/jpeg;base64,…` (or PNG) picture; `None` for none.
    pub photo: Option<String>,
    /// Food needs.
    pub food: String,
    /// Bots may use them.
    pub food_use: bool,
    /// Languages.
    pub languages: String,
    /// Bots may use them.
    pub languages_use: bool,
    /// Notes for bots.
    pub notes: String,
    /// Bots may use them.
    pub notes_use: bool,
    /// The home's area (the owner only; others' is ignored).
    pub home_area: Option<String>,
    /// Bots may use it (the owner only).
    pub home_area_use: Option<bool>,
    /// The owner confirms they're 18 or older and accept `OpenRouter`'s
    /// terms (needed once, from the owner).
    pub owner_confirmed: bool,
}

/// One line from the server's log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct LogLine {
    /// `info`, `warn` or `error`.
    pub level: String,
    /// Where it came from, e.g. `oxbot_browser` or `codex_stderr`.
    pub target: String,
    /// The message, with any fields appended as `key=value`.
    pub message: String,
    /// When, in milliseconds since the Unix epoch.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub ts_ms: i64,
}

/// What the shared browser is doing. Every bot uses the same Chrome, which
/// keeps the user's sign-ins.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum BrowserState {
    /// This server gives bots no browser.
    Disabled,
    /// Not running; starts when a bot needs it.
    #[default]
    Off,
    /// Running, hidden.
    Ready,
    /// The sign-in window is open for the user.
    SigningIn,
}

/// What kind of thing an [`Approval`] is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum ApprovalKind {
    /// Uploading a file from the Mac to a site.
    Upload,
    /// A change on a site, e.g. clicking Send or Post (shown in red).
    Change,
    /// The Assistant (the central bot) wants to create a new bot.
    CreateBot,
    /// The Assistant wants to pass a task to someone's private bot, after reading
    /// web pages or other bots' replies (which may have asked it to).
    GiveTask,
    /// A bot proposes a schedule ([`Approval::schedule`]): Create, Change
    /// or Don't.
    Schedule,
    /// A bot wants to delete a schedule, or resume one after reading
    /// something oxbot doesn't trust.
    ChangeSchedule,
    /// A bot wants to run a small script (a program) in its own folder,
    /// with no internet: Yes, Always for this bot, or No. The program is
    /// [`Approval::detail`].
    Script,
    /// A bot's plan as it starts its first web visit in a task: the site
    /// ([`Approval::site`]), the plan ([`Approval::target`]) and the place
    /// it's for ([`Approval::detail`]). A notice: the bot goes ahead
    /// unless the person presses Stop (a deny); a reply in the chat
    /// changes the plan.
    Plan,
    /// A bot wants to save the home's area (`Toronto, ON`, in
    /// [`Approval::target`]) for every bot in the home. Only the owner
    /// answers it.
    HomeArea,
    /// A bot wants to save a note ([`Approval::target`]) while a kid is
    /// chatting with it: a parent answers.
    BotNote,
    /// A long task checking in: the bot took [`Approval::target`]
    /// ("50 steps") and wrote where it is in the chat. It keeps going
    /// unless the person presses Stop (a deny) within the seconds in
    /// [`Approval::detail`] ("60").
    Checkpoint,
    /// A kid's message waits for an administrator: it has files (in
    /// [`Approval::detail`]), or oxbot's check held it (why, in
    /// [`Approval::target`]). Allow sends it to the bot; Don't drops it.
    KidMessage,
    /// A bot named someone the home doesn't know (a record's, an event's or
    /// a meal's people): add them to the family's people? The names are in
    /// [`Approval::target`], what for in [`Approval::detail`]. No answer is
    /// a no.
    AddPerson,
}

/// Maximum notes a bot keeps.
pub const MAX_BOT_NOTES: usize = 40;
/// Maximum characters in one bot note.
pub const MAX_BOT_NOTE_TEXT: usize = 200;
/// The most facts in the family's memory.
pub const MAX_FAMILY_FACTS: usize = 60;

/// One of a bot's notes, as Bot settings shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BotNoteInfo {
    /// Its id.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub id: i64,
    /// The fact.
    pub text: String,
    /// Where the bot had been reading when it saved this (e.g.
    /// `walmart.ca`): not checked by anyone yet. `None`: from the chat, or
    /// edited by a person since.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    /// When it was saved or last edited (ms since the Unix epoch).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub added_ms: i64,
}

/// One line of "What you're sending" on an [`Approval`]: a filled box or
/// choice of the form a click or Enter sends, read from the page by oxbot
/// (secrets show as "(hidden)", long numbers as their last 4 digits).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct SentField {
    /// The box's label on the page.
    pub label: String,
    /// What's in it.
    pub value: String,
}

/// Something a bot wants to do that needs the user's yes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Approval {
    /// Id to answer it with.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub id: u64,
    /// Bot id.
    pub bot: String,
    /// What kind of request this is.
    pub kind: ApprovalKind,
    /// The action in a few words, e.g. `upload a file to`.
    pub action: String,
    /// What it acts on, e.g. `button "Choose file"`.
    pub target: String,
    /// The site, e.g. `example.com`.
    pub site: String,
    /// The page it's on, if known: its title or address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// More about it: the files it will upload, or the text it typed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// What a click or Enter sends: its form's filled boxes and choices,
    /// read from the page by oxbot (empty when it sends no form).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sending: Vec<SentField>,
    /// The bot's own words for it: the plan step it's on, when the bot is
    /// on a task plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// A picture of the page right now, as a `data:image/...` URL.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub screenshot: Option<String>,
    /// The person whose request led to this card. Only they and the home computer
    /// see and answer it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asker: Option<String>,
    /// Server only, never sent: the asker's person id, which decides who
    /// gets the card (the name is only shown).
    #[serde(skip)]
    pub asker_id: Option<String>,
    /// Whether this client is offered [`Answer::AlwaysAllow`]. Decided by
    /// the server for each client.
    #[serde(default, skip_serializing_if = "is_false")]
    pub always: bool,
    /// Server only, never sent: the element an "Always allow" rule would
    /// name (`button "Save"`), set only on cards that may offer one.
    #[serde(skip)]
    pub rule: Option<String>,
    /// On a schedule card: the schedule proposed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<ScheduleDraft>,
    /// Server only, never sent: other people who may see and answer it
    /// (person ids), besides its asker and the home computer.
    #[serde(skip)]
    pub also: Vec<String>,
    /// Server only, never sent: it came from a kid's chat, so every
    /// administrator sees and answers it (and the kid doesn't).
    #[serde(skip)]
    pub kid: bool,
}

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_false(b: &bool) -> bool {
    !*b
}

/// One "Always allowed" rule: a bot may do `action` on `label` on `site`
/// without asking.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct AllowRule {
    /// Id to remove it with.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub id: i64,
    /// The exact host, e.g. `www.example.com`.
    pub site: String,
    /// e.g. `click`.
    pub action: String,
    /// The element, e.g. `button "Apply filters"`.
    pub label: String,
    /// Who set it, by name as it is now (`None`: the home computer).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    /// When, in milliseconds since the Unix epoch.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub created_ms: i64,
}

/// A research report as a client shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ReportView {
    /// Bot id.
    pub bot: String,
    /// [`ReportInfo::id`].
    pub id: String,
    /// Its title.
    pub title: String,
    /// When it was saved, in milliseconds since the Unix epoch.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub created_ms: i64,
    /// The whole report as one HTML document, made safe by the server: no
    /// scripts, no images, links only to its sources. Shown in a sandboxed
    /// frame.
    pub html: String,
}

/// One research report in a bot's list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct ReportInfo {
    /// Its id, e.g. `r_3f…`.
    pub id: String,
    /// Its title.
    pub title: String,
    /// One line about it.
    pub summary: String,
    /// When it was saved, in milliseconds since the Unix epoch.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub created_ms: i64,
    /// How many sources it cites.
    pub sources: u32,
}

/// A file sent with a message. It's saved in the bot's folder under
/// `inbox/`, and the bot opens it with its Read tool.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct Attachment {
    /// Its upload id (random hex).
    pub id: String,
    /// Its name as shown, e.g. `bill.pdf` (cleaned by the server).
    pub name: String,
    /// Its size in bytes, as uploaded.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub size: u64,
    /// What kind of file it is.
    pub kind: AttachmentKind,
    /// Where it's saved, relative to the bot's work folder, e.g.
    /// `inbox/2026-11-02/1-bill.pdf`.
    pub path: String,
    /// What the bot reads instead, relative to the work folder: a text copy
    /// of a Word file, a smaller copy of a photo, or a video's folder of
    /// still frames.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readable: Option<String>,
    /// How many still frames were taken (videos only).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub frames: u32,
    /// A few words about what oxbot did with it, for its chip, e.g. `as
    /// text` or `3 still frames`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Kept private: saved on the home computer outside the bot's folder,
    /// never read by the AI (the person didn't let it).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private: bool,
    /// Filed in Records as this note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(type = "number | null", optional))]
    pub filed: Option<i64>,
    /// A small picture of it for the chat (`data:image/jpeg;base64,...`),
    /// made by the device that sent it; photos the AI may read only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(optional))]
    pub thumb: Option<String>,
}

/// A small picture of a photo being sent ([`Attachment::thumb`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct FileThumb {
    /// The upload id ([`Attachment::id`]).
    pub id: String,
    /// `data:image/jpeg;base64,...`, at most [`MAX_THUMB`] characters.
    pub data: String,
}

/// The longest [`FileThumb::data`] kept, in characters.
pub const MAX_THUMB: usize = 60_000;

#[allow(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde's skip_serializing_if passes a reference"
)]
fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// What kind of file an [`Attachment`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum AttachmentKind {
    /// A photo or picture: PNG, JPEG, GIF, WebP or HEIC.
    Image,
    /// A PDF.
    Pdf,
    /// Plain text: notes, Markdown, CSV, JSON, code.
    Text,
    /// A Word file (`.docx`, `.doc`), RTF or `.odt` (read as text).
    Document,
    /// A spreadsheet: `.xlsx`, `.xls` or `.ods` (read as text).
    Sheet,
    /// Slides: a `.pptx` deck (read as text).
    Slides,
    /// A video (read as still frames).
    Video,
}

/// The user's answer to an [`Approval`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// Do it, this once.
    AllowOnce,
    /// Do it, and from now on let this bot do the same thing on the same
    /// site without asking. Only on cards that offer it
    /// ([`Approval::always`]); the server refuses it on others.
    AlwaysAllow,
    /// Don't.
    Deny,
}

/// What happened to an approval, as stored in the chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The user allowed it.
    Allowed,
    /// The user allowed it, and the same click from now on.
    AllowedAlways,
    /// The user said no.
    Denied,
    /// Nobody answered in time.
    TimedOut,
}

/// Who a bot is shared with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "lowercase")]
pub enum Sharing {
    /// Everyone in the home (a shared bot; the home's browser).
    #[default]
    Everyone,
    /// Just its maker (a private bot; the maker's own browser).
    Me,
    /// Its maker and the people picked: they see it and its chat, give it
    /// tasks and answer its approval requests. It acts with its maker's
    /// websites (the maker's own browser).
    People,
}

/// What a client needs to show a bot in a list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[allow(
    clippy::struct_excessive_bools,
    reason = "a wire message: each flag is its own JSON field"
)]
pub struct BotInfo {
    /// Bot id, e.g. `assistant`.
    pub id: String,
    /// Display name.
    pub name: String,
    /// Whether the bot is in the middle of a turn.
    pub busy: bool,
    /// Number of the bot's latest stored event (0 if none).
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub last_seq: u64,
    /// Number of the bot's latest reply (0 if none), so a client can mark
    /// bots with replies the user hasn't seen.
    #[serde(default)]
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub last_reply_seq: u64,
    /// What its browser is doing.
    pub browser_state: BrowserState,
    /// Whether this is the central bot (the Assistant), which can create
    /// bots and give them tasks.
    #[serde(default)]
    pub central: bool,
    /// Who it belongs to (a person's name, as it is now).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<String>,
    /// Only its creator (and the home computer) can see and use it.
    #[serde(default)]
    pub private: bool,
    /// Whether the client's person may rename it, delete it or change who
    /// sees it. Decided by the server for each client.
    #[serde(default)]
    pub can_manage: bool,
    /// Whether it's someone else's private bot, which won't open for the
    /// client's person. Decided by the server for each client.
    #[serde(default)]
    pub locked: bool,
    /// The owner's person id, for the server's checks. Never sent.
    #[serde(skip)]
    pub owner: Option<String>,
    /// The engine it runs on.
    #[serde(default)]
    pub engine: EngineKind,
    /// Its model as shown, if one is pinned (an `OpenRouter` model id).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Its own models, tried in this order (empty: automatic, or the
    /// pinned [`BotInfo::model`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub models: Vec<String>,
    /// Whether the client's person may give it tasks (not someone else's
    /// private bot). Decided by the server for each client.
    #[serde(default = "yes")]
    pub can_task: bool,
    /// What it's for: its instructions, as its maker wrote them. Empty for
    /// a locked bot (decided by the server for each client).
    #[serde(default)]
    pub instructions: String,
    /// The bot's own cap on model requests a day, if it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily_requests: Option<u32>,
    /// Whether its browser runs hidden (see [`ClientMsg::SetBrowserHidden`]).
    #[serde(default)]
    pub browser_hidden: bool,
    /// Longer memory (see [`ClientMsg::SetLongContext`]).
    #[serde(default)]
    pub long_context: bool,
    /// A lead bot (see [`ClientMsg::SetLead`]); the Assistant is
    /// [`BotInfo::central`] instead.
    #[serde(default)]
    pub lead: bool,
    /// The lead bot that created it: it's listed under that lead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper_of: Option<String>,
    /// Its own page beside its chat, by name (e.g. `Plan`); none: chat only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub view: Option<String>,
    /// What its page keeps and how it shows it, e.g. `documents · reader`
    /// (its data as rows); none: a page file, or no page.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_kind: Option<String>,
    /// Added from Explore: it knows its job already (oxbot's instructions,
    /// never sent), and [`BotInfo::instructions`] are only what the family
    /// added on top.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ready_made: bool,
    /// Who it's shared with ([`BotInfo::private`] is anything but
    /// everyone).
    #[serde(default)]
    pub sharing: Sharing,
    /// The people picked ([`Sharing::People`]), by name as they are now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub members: Vec<String>,
    /// Their person ids, for the server's checks. Never sent.
    #[serde(skip)]
    pub member_ids: Vec<String>,
}

/// One stored event in a bot's history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct BotEvent {
    /// Bot id.
    pub bot: String,
    /// Event number, counting from 1 per bot, with no gaps.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub seq: u64,
    /// When it happened, in milliseconds since the Unix epoch.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub ts_ms: i64,
    /// What happened.
    #[serde(flatten)]
    pub kind: EventKind,
}

/// What happened in a [`BotEvent`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum EventKind {
    /// The user's message.
    UserMessage {
        /// What the user typed (may be empty when files were sent).
        text: String,
        /// Who sent it, e.g. `Jayadev` (missing in old history).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<String>,
        /// The files sent with it (missing in old history).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        files: Vec<Attachment>,
    },
    /// A complete piece of the bot's reply.
    AssistantMessage {
        /// The text.
        text: String,
    },
    /// Files the bot saved and named in the reply just before, for the
    /// person to open or save (shown under that reply).
    BotFiles {
        /// The files, in its work folder.
        files: Vec<Attachment>,
    },
    /// The bot used a tool, e.g. wrote a file.
    ToolUse {
        /// Tool name, e.g. `Write`.
        name: String,
        /// One line about what it did, e.g. `notes.md`.
        summary: String,
    },
    /// An approval was answered (shown as a red line).
    Approval {
        /// The action, e.g. `upload a file to`.
        action: String,
        /// What it acted on.
        target: String,
        /// The site.
        site: String,
        /// What happened.
        outcome: Outcome,
    },
    /// A sign-in request ended.
    SignIn {
        /// The site, e.g. `mail.google.com`.
        site: String,
        /// How it ended.
        outcome: SignInOutcome,
    },
    /// A card wasn't needed: one of the user's "Always allowed" rules
    /// let it through (shown as a quiet line).
    AllowedByRule {
        /// The action, e.g. `click`.
        action: String,
        /// What it acted on, e.g. `button "Apply filters"`.
        target: String,
        /// The site.
        site: String,
    },
    /// The bot saved a research report: a card in the chat that opens it
    /// (see [`ClientMsg::OpenReport`]). The event's time is the report's.
    Report {
        /// [`ReportInfo::id`].
        id: String,
        /// Its title.
        title: String,
        /// One line about it.
        summary: String,
        /// How many sources it cites.
        sources: u32,
    },
    /// The page the bot ended on, after a turn that browsed: a picture so
    /// the person sees where it got to (and what it read). Never sent to
    /// the AI.
    PageShot {
        /// The page's address.
        url: String,
        /// Its title.
        title: String,
        /// A `data:image/jpeg;base64,…` URL.
        image: String,
    },
    /// oxbot refused something the bot tried (shown as a red line).
    Blocked {
        /// What was refused and why, for the user.
        message: String,
    },
    /// The turn finished.
    TurnDone {
        /// Whether it finished without error.
        ok: bool,
        /// How long it took.
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        duration_ms: u64,
    },
    /// A plain line from oxbot about the bot (shown as a quiet line, not
    /// the bot's words), e.g. that it moved to another engine.
    Note {
        /// The line.
        text: String,
    },
    /// The bot started a task plan here: the app shows the plan's card
    /// ([`ServerMsg::TaskChanged`] keeps it up to date).
    Task {
        /// The task's id.
        task_id: String,
        /// What it's for.
        title: String,
        /// How many steps it planned.
        #[serde(default)]
        steps: u32,
    },
    /// A note in Records, as a card: one just filed, or one the
    /// bot found for someone. Opens it (the note may have changed since).
    HomeNote {
        /// [`HomeNoteInfo::id`].
        #[cfg_attr(feature = "ts", ts(type = "number"))]
        id: i64,
        /// Its title then.
        title: String,
        /// Its day then.
        day: String,
        /// Where it's kept then, below the Records folder.
        file: String,
        /// Kept private.
        #[serde(default)]
        private: bool,
    },
    /// The turn failed or the bot stopped.
    Error {
        /// What went wrong, for the user.
        message: String,
    },
    /// A practice run recorded a step instead of doing it (only in a
    /// run's own transcript, never a chat).
    DryRun {
        /// The action, e.g. `click`.
        action: String,
        /// What it acts on.
        target: String,
        /// The site.
        site: String,
        /// For a click: what kind.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        click: Option<String>,
    },
    /// A practice run's browser stopped a request that would have changed
    /// something (only in a run's own transcript).
    NetBlocked {
        /// Its method, e.g. `POST`.
        method: String,
        /// Its host.
        host: String,
    },
}

/// A research report's look: system fonts and oxbot's colors, light and
/// dark, readable on a phone and a Mac. Here so both the home computer and
/// the phone app can allow exactly this stylesheet (by its hash) in the
/// report frame.
pub const REPORT_STYLE: &str = ":root{--bg:#FFFFFF;--ink:#111111;--muted:#555555;--line:#E4E4E0;\
--soft:#F4F4F2;--accent:#D61F1F;color-scheme:light dark}\
@media (prefers-color-scheme:dark){:root{--bg:#181C22;--ink:#F2F2F0;--muted:#A2A7AF;\
--line:#2F353E;--soft:#20252D;--accent:#FF6060}}\
*{box-sizing:border-box}html{-webkit-text-size-adjust:100%}\
body{margin:0;background:var(--bg);color:var(--ink);\
font:16px/1.6 -apple-system,BlinkMacSystemFont,\"Segoe UI\",system-ui,sans-serif;overflow-wrap:anywhere}\
main{max-width:46rem;margin:0 auto;padding:20px 18px 48px}\
header{border-bottom:1px solid var(--line);padding-bottom:12px;margin-bottom:16px}\
h1{font-size:1.5rem;line-height:1.25;margin:0 0 6px}\
h2{font-size:1.2rem;margin:1.6em 0 .5em}h3{font-size:1.05rem;margin:1.4em 0 .4em}\
.meta{color:var(--muted);font-size:.85rem;margin:0}\
.asked{margin:8px 0 0;font-size:.95rem}.asked span{color:var(--muted);font-size:.8rem;\
text-transform:uppercase;letter-spacing:.06em;margin-right:6px}\
a{color:var(--accent)}sup.cite{font-size:.72em;line-height:0}sup.cite a{text-decoration:none}\
code{font:.88em ui-monospace,\"SF Mono\",Menlo,monospace;background:var(--soft);padding:0 4px;border-radius:4px}\
pre{background:var(--soft);padding:10px 12px;border-radius:8px;overflow-x:auto}pre code{padding:0;background:none}\
blockquote{margin:1em 0;padding:0 14px;border-left:3px solid var(--line);color:var(--muted)}\
.tbl{overflow-x:auto;margin:1em 0}table{border-collapse:collapse;min-width:100%;font-size:.92rem}\
th,td{border-bottom:1px solid var(--line);padding:7px 10px;text-align:left;vertical-align:top}\
th{background:var(--soft);font-weight:600}\
hr{border:0;border-top:1px solid var(--line);margin:1.5em 0}\
.sources{border-top:1px solid var(--line);margin-top:28px}\
.sources ol{padding-left:1.4em;font-size:.9rem}.sources li{margin:0 0 10px}\
.sources li:target{background:var(--soft);border-radius:6px}\
.st{font-weight:600}.site,.read{color:var(--muted);font-size:.82rem}";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bots_have_no_daily_cap_unless_one_was_chosen() {
        let saved = |json: &str| serde_json::from_str::<EnginePrefs>(json).unwrap();
        assert_eq!(EnginePrefs::default().bot_daily_requests, None);
        // The old built-in 200, as homes saved it: no cap now.
        assert_eq!(
            saved(r#"{"bot_daily_requests":200}"#).bot_daily_requests,
            None
        );
        assert_eq!(
            saved(r#"{"bot_daily_requests":50}"#).bot_daily_requests,
            Some(50)
        );
        assert_eq!(
            saved(r#"{"bot_daily_requests":null}"#).bot_daily_requests,
            None
        );
        assert_eq!(saved("{}").bot_daily_requests, None);
    }

    #[test]
    fn activity_messages_have_the_shape_the_page_reads() {
        let ask: ClientMsg = serde_json::from_str(r#"{"type":"list_net_log"}"#).unwrap();
        assert_eq!(
            ask,
            ClientMsg::ListNetLog {
                kind: None,
                before_ms: None,
                limit: None
            }
        );
        let ask: ClientMsg = serde_json::from_str(
            r#"{"type":"list_net_log","kind":"website","before_ms":5,"limit":50}"#,
        )
        .unwrap();
        assert!(matches!(
            ask,
            ClientMsg::ListNetLog {
                kind: Some(NetKind::Website),
                before_ms: Some(5),
                limit: Some(50)
            }
        ));
        let row = NetRow {
            id: 1,
            ts_ms: 2,
            kind: NetKind::Ai,
            who: "Scout".into(),
            bot: Some("scout".into()),
            person: Some("Sam".into()),
            host: "openrouter.ai".into(),
            label: "asked the AI".into(),
            bytes_up: 10,
            bytes_down: 20,
            cost_usd: Some(0.5),
            swapped: BTreeMap::from([("email".to_owned(), 2)]),
            ms: 900,
            outcome: "ok".into(),
            other_hosts: 0,
            count: 3,
        };
        let msg = ServerMsg::NetLog {
            rows: vec![row],
            totals: NetTotals::default(),
            more: true,
            bot_usage: vec![BotUsage {
                bot: "scout".into(),
                name: "Scout".into(),
                requests: 3,
                prompt_tokens: 30_000,
                cached_tokens: 27_000,
                completion_tokens: 900,
                cost_usd: 0.0,
            }],
        };
        let v = serde_json::to_value(&msg).unwrap();
        assert_eq!(v["type"], "net_log");
        assert_eq!(v["rows"][0]["kind"], "ai");
        assert_eq!(v["rows"][0]["swapped"]["email"], 2);
        assert_eq!(v["totals"]["today_cost_usd"], 0.0);
        assert_eq!(serde_json::from_value::<ServerMsg>(v).unwrap(), msg);
        for kind in [
            NetKind::Ai,
            NetKind::Website,
            NetKind::Device,
            NetKind::Oxbot,
        ] {
            assert_eq!(NetKind::from_name(kind.as_str()), Some(kind));
        }
    }

    #[test]
    fn bot_flags_default_to_off_and_the_owner_is_never_sent() {
        let old: BotInfo = serde_json::from_str(
            r#"{"id":"a","name":"A","busy":false,"last_seq":0,"browser_state":"off"}"#,
        )
        .unwrap();
        assert!(!old.can_manage && !old.locked && old.owner.is_none());
        let info = BotInfo {
            id: "a".into(),
            owner: Some("p_0123456789abcdef".into()),
            locked: true,
            ..BotInfo::default()
        };
        let json = serde_json::to_string(&info).unwrap();
        assert!(json.contains(r#""locked":true"#), "{json}");
        assert!(!json.contains("p_0123"), "{json}");
    }

    #[test]
    fn engines_ride_along_and_who_may_task_stays_on_the_server() {
        let old: BotInfo = serde_json::from_str(
            r#"{"id":"a","name":"A","busy":false,"last_seq":0,"browser_state":"off"}"#,
        )
        .unwrap();
        assert!(old.can_task, "an older server let everyone task");
        assert_eq!(old.engine, EngineKind::Codex);
        let info = BotInfo {
            id: "a".into(),
            ..BotInfo::default()
        };
        let json = serde_json::to_string(&info).unwrap();
        assert!(json.contains(r#""engine":"codex""#), "{json}");

        // An older page's switch (it said who may task it): the extra field
        // is ignored.
        let msg: ClientMsg = serde_json::from_str(
            r#"{"type":"set_engine","bot":"a","engine":"codex","confirm_owner_only":true}"#,
        )
        .unwrap();
        assert_eq!(
            msg,
            ClientMsg::SetEngine {
                bot: "a".into(),
                engine: EngineKind::Codex,
                model: None,
                models: None,
            }
        );
        // A bot's own list, in order; an empty one is automatic.
        let msg: ClientMsg = serde_json::from_str(
            r#"{"type":"set_engine","bot":"a","engine":"codex","models":["x/b:free","x/paid"]}"#,
        )
        .unwrap();
        assert_eq!(
            msg,
            ClientMsg::SetEngine {
                bot: "a".into(),
                engine: EngineKind::Codex,
                model: None,
                models: Some(vec!["x/b:free".into(), "x/paid".into()]),
            }
        );
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"set_engine","bot":"a","engine":"codex","models":[]}"#)
                .unwrap();
        assert!(matches!(msg, ClientMsg::SetEngine { models: Some(m), .. } if m.is_empty()));
        let plain = serde_json::to_string(&ClientMsg::SetEngine {
            bot: "a".into(),
            engine: EngineKind::Codex,
            model: Some(String::new()),
            models: None,
        })
        .unwrap();
        assert!(!plain.contains("models"), "{plain}");
        assert!(
            serde_json::from_str::<ClientMsg>(
                r#"{"type":"set_engine","bot":"a","engine":"claude"}"#
            )
            .is_err(),
            "Claude is no longer an engine"
        );
        assert!(
            serde_json::from_str::<ClientMsg>(
                r#"{"type":"set_engine","bot":"a","engine":"openrouter"}"#
            )
            .is_err(),
            "oxbot's own loop retired"
        );
        let msg: ClientMsg = serde_json::from_str(
            r#"{"type":"create_bot","name":"X","instructions":"","engine":"codex"}"#,
        )
        .unwrap();
        assert!(matches!(
            msg,
            ClientMsg::CreateBot {
                engine: Some(EngineKind::Codex),
                ..
            }
        ));
        assert_eq!(
            serde_json::to_string(&ClientMsg::ListEngines).unwrap(),
            r#"{"type":"list_engines"}"#
        );
        let view = ServerMsg::Engines(EnginesView {
            codex: None,
            codex_ready: false,
            notice: "n".into(),
            owner: "Jay".into(),
            openrouter_ready: false,
            models: Vec::new(),
            paid_models: Vec::new(),
            model_lists: Vec::new(),
            openrouter: None,
        });
        let json = serde_json::to_string(&view).unwrap();
        assert!(json.starts_with(r#"{"type":"engines","#), "{json}");
        assert!(
            !json.contains("models") && !json.contains("openrouter\""),
            "{json}"
        );
    }

    #[test]
    fn openrouter_messages_are_snake_case_and_prefs_default_safely() {
        for (msg, tag) in [
            (ClientMsg::OpenRouterSignIn, "open_router_sign_in"),
            (ClientMsg::OpenRouterSignOut, "open_router_sign_out"),
            (ClientMsg::RefreshModels, "refresh_models"),
            (ClientMsg::RefreshUsage, "refresh_usage"),
        ] {
            assert_eq!(
                serde_json::to_string(&msg).unwrap(),
                format!(r#"{{"type":"{tag}"}}"#)
            );
        }
        // The app reads `added` on every card: it's sent even empty.
        let ready = serde_json::to_value(ReadyBot::default()).unwrap();
        assert_eq!(ready["added"], serde_json::json!([]));
        assert_eq!(
            serde_json::to_string(&ClientMsg::SetWeekStart {
                day: WeekStart::Monday
            })
            .unwrap(),
            r#"{"type":"set_week_start","day":"monday"}"#
        );
        // Missing settings take the defaults: paid models on (within the
        // monthly limit). Toggles since removed (asking every provider not
        // to keep data, removing personal details) are ignored.
        let msg: ClientMsg = serde_json::from_str(
            r#"{"type":"set_engine_prefs","prefs":{"no_data_collection":true,"remove_personal_details":false}}"#,
        )
        .unwrap();
        let ClientMsg::SetEnginePrefs { prefs } = msg else {
            panic!("prefs")
        };
        assert!(prefs.paid_fallback, "on unless turned off");
        assert!(!serde_json::to_string(&prefs).unwrap().contains("personal"));
        let off: EnginePrefs = serde_json::from_str(r#"{"paid_fallback":false}"#).unwrap();
        assert!(!off.paid_fallback, "an owner's explicit off stays");
        assert_eq!(
            (prefs.bot_daily_requests, prefs.paid_monthly_cents),
            (None, 1000)
        );
        // Settings saved before the monthly budget (a daily cap) still
        // load, with the monthly default.
        let old: EnginePrefs =
            serde_json::from_str(r#"{"paid_fallback":true,"paid_daily_cents":500}"#).unwrap();
        assert!(old.paid_fallback);
        assert_eq!(old.paid_monthly_cents, 1000);
        assert!(!serde_json::to_string(&old).unwrap().contains("daily_cents"));
        // Settings saved before the Assistant was renamed still load its model.
        let renamed: EnginePrefs =
            serde_json::from_str(r#"{"herder_model":"openai/gpt-oss-120b"}"#).unwrap();
        assert_eq!(
            renamed.assistant_model.as_deref(),
            Some("openai/gpt-oss-120b")
        );
        let limit: ClientMsg =
            serde_json::from_str(r#"{"type":"set_bot_daily_limit","bot":"a"}"#).unwrap();
        assert_eq!(
            limit,
            ClientMsg::SetBotDailyLimit {
                bot: "a".into(),
                daily_requests: None
            }
        );
        let hidden: ClientMsg =
            serde_json::from_str(r#"{"type":"set_browser_hidden","bot":"a","hidden":true}"#)
                .unwrap();
        assert_eq!(
            hidden,
            ClientMsg::SetBrowserHidden {
                bot: "a".into(),
                hidden: true
            }
        );
        let meter = serde_json::to_string(&ServerMsg::Meter {
            bot: "scout".into(),
            model: "e2e/tool-model:free".into(),
            requests: 3,
            cost_usd: 0.0,
        })
        .unwrap();
        assert!(meter.starts_with(r#"{"type":"meter","#), "{meter}");
        let auth = serde_json::to_string(&ServerMsg::OpenRouterAuth { url: "u".into() }).unwrap();
        assert_eq!(auth, r#"{"type":"open_router_auth","url":"u"}"#);
    }

    #[test]
    fn hello_round_trips_through_json() {
        let hello = ServerHello::new("jays-mac", 1);
        let json = serde_json::to_string(&hello).unwrap();
        let back: ServerHello = serde_json::from_str(&json).unwrap();
        assert_eq!(back, hello);
        assert!(back.is_compatible());
    }

    #[test]
    fn other_protocol_version_is_incompatible() {
        let hello = ServerHello {
            protocol_version: PROTOCOL_VERSION + 1,
            ..ServerHello::new("x", 1)
        };
        assert!(!hello.is_compatible());
    }

    #[test]
    fn opening_a_bot_needs_only_its_id() {
        let msg: ClientMsg = serde_json::from_str(r#"{"type":"open_bot","bot":"a"}"#).unwrap();
        assert_eq!(
            msg,
            ClientMsg::OpenBot {
                bot: "a".into(),
                limit: None
            }
        );
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"older","bot":"a","before":201,"limit":50}"#).unwrap();
        assert_eq!(
            msg,
            ClientMsg::Older {
                bot: "a".into(),
                before: 201,
                limit: Some(50)
            }
        );
        let page = ServerMsg::History {
            bot: "a".into(),
            events: vec![],
            first_seq: 0,
            has_older: false,
        };
        let json = serde_json::to_string(&page).unwrap();
        assert_eq!(
            json,
            r#"{"type":"history","bot":"a","events":[],"first_seq":0,"has_older":false}"#
        );
        assert_eq!(serde_json::from_str::<ServerMsg>(&json).unwrap(), page);
    }

    #[test]
    fn create_bot_needs_only_a_name_and_instructions() {
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"create_bot","name":"X","instructions":""}"#).unwrap();
        assert_eq!(
            msg,
            ClientMsg::CreateBot {
                name: "X".into(),
                instructions: String::new(),
                private: false,
                engine: None,
                models: Vec::new(),
                view: None,
                ready: None,
            }
        );
        let msg: ClientMsg = serde_json::from_str(
            r#"{"type":"create_bot","name":"X","instructions":"","models":["x/a:free"]}"#,
        )
        .unwrap();
        assert!(matches!(msg, ClientMsg::CreateBot { models, .. } if models == ["x/a:free"]));
    }

    #[test]
    fn sign_in_actions_mean_the_home_browser_unless_mine() {
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"add_sign_in","url":"gmail.com"}"#).unwrap();
        assert_eq!(
            msg,
            ClientMsg::AddSignIn {
                url: "gmail.com".into(),
            }
        );
        // An older page's "mine" is ignored: Settings signs in at home.
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"add_sign_in","url":"gmail.com","mine":true}"#)
                .unwrap();
        assert_eq!(
            msg,
            ClientMsg::AddSignIn {
                url: "gmail.com".into(),
            }
        );
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"share_site","site":"bank.example"}"#).unwrap();
        assert_eq!(
            msg,
            ClientMsg::ShareSite {
                site: "bank.example".into()
            }
        );
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"sign_out_site","site":"x.com","mine":true}"#).unwrap();
        assert_eq!(
            msg,
            ClientMsg::SignOutSite {
                site: "x.com".into(),
                mine: true
            }
        );
        let json = serde_json::to_string(&ServerMsg::Sites {
            sites: vec![],
            owner: None,
            owner_id: None,
        })
        .unwrap();
        assert_eq!(json, r#"{"type":"sites","sites":[]}"#);
    }

    #[test]
    fn person_ids_never_leave_the_server() {
        let json = serde_json::to_string(&ServerMsg::Sites {
            sites: vec![],
            owner: Some("Sam".into()),
            owner_id: Some("p_0123456789abcdef".into()),
        })
        .unwrap();
        assert_eq!(json, r#"{"type":"sites","sites":[],"owner":"Sam"}"#);
        let json = serde_json::to_string(&ServerMsg::Notice {
            message: "Hi".into(),
            owner: None,
            owner_id: Some("p_0123456789abcdef".into()),
        })
        .unwrap();
        assert!(!json.contains("p_0123"), "{json}");
        let card = Approval {
            id: 1,
            bot: "b".into(),
            kind: ApprovalKind::Change,
            action: "click".into(),
            target: "Buy".into(),
            site: "shop.example".into(),
            page: None,
            detail: None,
            sending: Vec::new(),
            step: None,
            screenshot: None,
            asker: Some("Sam".into()),
            asker_id: Some("p_0123456789abcdef".into()),
            always: false,
            rule: Some("button \"Buy\"".into()),
            schedule: None,
            also: Vec::new(),
            kid: false,
        };
        let json = serde_json::to_string(&card).unwrap();
        assert!(
            !json.contains("p_0123") && json.contains("\"asker\":\"Sam\""),
            "{json}"
        );
        assert!(
            !json.contains("always") && !json.contains("rule"),
            "the rule stays on the server and a card that doesn't offer Always says nothing: {json}"
        );
        let back: Approval = serde_json::from_str(&json).unwrap();
        assert_eq!((back.asker_id, back.rule, back.always), (None, None, false));
        let offered = serde_json::to_string(&Approval {
            always: true,
            ..card
        })
        .unwrap();
        assert!(offered.contains(r#""always":true"#), "{offered}");
    }

    #[test]
    fn browser_state_is_snake_case_and_per_bot() {
        let json = serde_json::to_string(&ServerMsg::Browser {
            bot: "news".into(),
            state: BrowserState::Ready,
        })
        .unwrap();
        assert_eq!(json, r#"{"type":"browser","bot":"news","state":"ready"}"#);
    }

    #[test]
    fn answers_and_outcomes_are_snake_case() {
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"answer","id":4,"answer":"allow_once"}"#).unwrap();
        assert_eq!(
            msg,
            ClientMsg::Answer {
                id: 4,
                answer: Answer::AllowOnce,
                schedule: None,
            }
        );
        let json = serde_json::to_string(&EventKind::Approval {
            action: "upload a file to".into(),
            target: "button".into(),
            site: "example.com".into(),
            outcome: Outcome::Denied,
        })
        .unwrap();
        assert!(json.contains(r#""kind":"approval""#) && json.contains(r#""outcome":"denied""#));
        let always: ClientMsg =
            serde_json::from_str(r#"{"type":"answer","id":4,"answer":"always_allow"}"#).unwrap();
        assert_eq!(
            always,
            ClientMsg::Answer {
                id: 4,
                answer: Answer::AlwaysAllow,
                schedule: None,
            }
        );
        assert_eq!(
            serde_json::to_string(&Outcome::AllowedAlways).unwrap(),
            r#""allowed_always""#
        );
    }

    #[test]
    fn allow_rules_go_back_and_forth() {
        let list: ClientMsg =
            serde_json::from_str(r#"{"type":"list_allow_rules","bot":"shop"}"#).unwrap();
        assert_eq!(list, ClientMsg::ListAllowRules { bot: "shop".into() });
        let remove: ClientMsg =
            serde_json::from_str(r#"{"type":"remove_allow_rule","bot":"shop","id":3}"#).unwrap();
        assert_eq!(
            remove,
            ClientMsg::RemoveAllowRule {
                bot: "shop".into(),
                id: 3
            }
        );
        let json = serde_json::to_string(&ServerMsg::AllowRules {
            bot: "shop".into(),
            rules: vec![AllowRule {
                id: 3,
                site: "www.example.com".into(),
                action: "click".into(),
                label: "button \"Save\"".into(),
                by: None,
                created_ms: 5,
            }],
        })
        .unwrap();
        assert_eq!(
            json,
            r#"{"type":"allow_rules","bot":"shop","rules":[{"id":3,"site":"www.example.com","action":"click","label":"button \"Save\"","created_ms":5}]}"#
        );
        let line = serde_json::to_string(&EventKind::AllowedByRule {
            action: "click".into(),
            target: "button \"Save\"".into(),
            site: "www.example.com".into(),
        })
        .unwrap();
        assert!(line.contains(r#""kind":"allowed_by_rule""#), "{line}");
    }

    #[test]
    fn reports_go_back_and_forth() {
        let open: ClientMsg =
            serde_json::from_str(r#"{"type":"open_report","bot":"cafes","id":"r_1"}"#).unwrap();
        assert_eq!(
            open,
            ClientMsg::OpenReport {
                bot: "cafes".into(),
                id: "r_1".into(),
                utc_offset_min: None
            }
        );
        let local: ClientMsg = serde_json::from_str(
            r#"{"type":"open_report","bot":"cafes","id":"r_1","utc_offset_min":-300}"#,
        )
        .unwrap();
        assert!(matches!(
            local,
            ClientMsg::OpenReport {
                utc_offset_min: Some(-300),
                ..
            }
        ));
        let list: ClientMsg =
            serde_json::from_str(r#"{"type":"list_reports","bot":"cafes"}"#).unwrap();
        assert_eq!(
            list,
            ClientMsg::ListReports {
                bot: "cafes".into()
            }
        );
        let delete: ClientMsg =
            serde_json::from_str(r#"{"type":"delete_report","bot":"cafes","id":"r_1"}"#).unwrap();
        assert_eq!(
            delete,
            ClientMsg::DeleteReport {
                bot: "cafes".into(),
                id: "r_1".into()
            }
        );
        let view = ServerMsg::Report(ReportView {
            bot: "cafes".into(),
            id: "r_1".into(),
            title: "Coffee".into(),
            created_ms: 5,
            html: "<p>x</p>".into(),
        });
        let json = serde_json::to_string(&view).unwrap();
        assert_eq!(
            json,
            r#"{"type":"report","bot":"cafes","id":"r_1","title":"Coffee","created_ms":5,"html":"<p>x</p>"}"#
        );
        assert_eq!(serde_json::from_str::<ServerMsg>(&json).unwrap(), view);
        let event = serde_json::to_string(&BotEvent {
            bot: "cafes".into(),
            seq: 4,
            ts_ms: 5,
            kind: EventKind::Report {
                id: "r_1".into(),
                title: "Coffee".into(),
                summary: "Cafe A wins.".into(),
                sources: 2,
            },
        })
        .unwrap();
        assert_eq!(
            event,
            r#"{"bot":"cafes","seq":4,"ts_ms":5,"kind":"report","id":"r_1","title":"Coffee","summary":"Cafe A wins.","sources":2}"#
        );
    }

    #[test]
    fn settings_say_when_launch_at_login_is_unavailable() {
        let json = serde_json::to_string(&ServerMsg::Settings(AppSettings {
            codex_ready: false,
            version: "0.1.0".into(),
            data_dir: "/d".into(),
            launch_at_login: None,
            you: "Jay".into(),
            home_computer: true,
            admin: true,
            home_area: String::new(),
            week_start: WeekStart::Sunday,
            home_country: String::new(),
            usage_alerts: true,
            fresh_after_hours: 6,
            task_plans: false,
            dictation: false,
            owner: true,
            dev_tools: false,
            owner_name: "Jay".into(),
            openrouter_ready: false,
            keychain_waiting: false,
            keep_awake: None,
            update: None,
        }))
        .unwrap();
        assert!(json.contains(r#""launch_at_login":null"#));
        let back: ServerMsg = serde_json::from_str(&json).unwrap();
        let ServerMsg::Settings(back) = back else {
            panic!("settings")
        };
        assert_eq!(back.launch_at_login, None);
    }

    #[test]
    fn settings_from_an_older_server_have_usage_alerts_on() {
        let settings: AppSettings = serde_json::from_str(
            r#"{"version":"0.1.0","data_dir":"/d","launch_at_login":null,"you":"Jay","home_computer":true}"#,
        )
        .unwrap();
        assert!(settings.usage_alerts);
    }

    #[test]
    fn a_usage_alert_is_tagged_and_flat() {
        let json = serde_json::to_string(&ServerMsg::UsageAlert(UsageAlert {
            limit: "openrouter_free_daily".into(),
            level: 50,
            used: 0.52,
            resets_at_ms: 1000,
            message: "Free AI questions today are at 52%.".into(),
        }))
        .unwrap();
        assert_eq!(
            json,
            r#"{"type":"usage_alert","limit":"openrouter_free_daily","level":50,"used":0.52,"resets_at_ms":1000,"message":"Free AI questions today are at 52%."}"#
        );
        // An older server's alert still reads (its models are ignored).
        let old: ServerMsg = serde_json::from_str(
            r#"{"type":"usage_alert","limit":"five_hour","level":80,"used":0.8,"resets_at_ms":1,"models":["Sonnet 4.5"],"message":"m"}"#,
        )
        .unwrap();
        assert!(matches!(old, ServerMsg::UsageAlert(a) if a.level == 80));
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"set_usage_alerts","on":false}"#).unwrap();
        assert_eq!(msg, ClientMsg::SetUsageAlerts { on: false });
    }

    #[test]
    fn old_user_messages_have_no_sender() {
        let kind: EventKind =
            serde_json::from_str(r#"{"kind":"user_message","text":"hi"}"#).unwrap();
        assert_eq!(
            kind,
            EventKind::UserMessage {
                text: "hi".into(),
                from: None,
                files: vec![]
            }
        );
        let json = serde_json::to_string(&EventKind::UserMessage {
            text: "hi".into(),
            from: Some("Jay".into()),
            files: vec![],
        })
        .unwrap();
        assert_eq!(json, r#"{"kind":"user_message","text":"hi","from":"Jay"}"#);
    }

    #[test]
    fn files_ride_along_with_a_message_and_old_clients_still_fit() {
        // An old client's send, and old history, have no files.
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"send","bot":"a","text":"hi"}"#).unwrap();
        assert!(matches!(msg, ClientMsg::Send { ref files, .. } if files.is_empty()));
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"send","bot":"a","text":"","files":["f1"]}"#).unwrap();
        assert!(matches!(msg, ClientMsg::Send { ref files, .. } if files == &["f1"]));

        let sent = EventKind::UserMessage {
            text: "what's due?".into(),
            from: Some("Jay".into()),
            files: vec![Attachment {
                thumb: None,
                id: "0a1b".into(),
                name: "bill.pdf".into(),
                size: 1234,
                kind: AttachmentKind::Pdf,
                path: "inbox/2026-11-02/1-bill.pdf".into(),
                readable: None,
                frames: 0,
                note: None,
                private: false,
                filed: None,
            }],
        };
        let json = serde_json::to_string(&sent).unwrap();
        assert_eq!(
            json,
            r#"{"kind":"user_message","text":"what's due?","from":"Jay","files":[{"id":"0a1b","name":"bill.pdf","size":1234,"kind":"pdf","path":"inbox/2026-11-02/1-bill.pdf"}]}"#
        );
        assert_eq!(serde_json::from_str::<EventKind>(&json).unwrap(), sent);
        let video = Attachment {
            thumb: None,
            kind: AttachmentKind::Video,
            readable: Some("inbox/2026-11-02/2-clip.mov.frames".into()),
            frames: 3,
            note: Some("3 still frames".into()),
            ..match sent {
                EventKind::UserMessage { mut files, .. } => files.remove(0),
                _ => unreachable!(),
            }
        };
        let json = serde_json::to_string(&video).unwrap();
        assert!(
            json.contains(r#""frames":3"#) && json.contains(r#""kind":"video""#),
            "{json}"
        );
        assert_eq!(serde_json::from_str::<Attachment>(&json).unwrap(), video);
    }

    #[test]
    fn dictation_and_opening_files_are_snake_case() {
        let msg: ClientMsg = serde_json::from_str(r#"{"type":"dictate","on":true}"#).unwrap();
        assert_eq!(msg, ClientMsg::Dictate { on: true });
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"open_file","bot":"a","seq":4,"id":"f1"}"#).unwrap();
        assert!(matches!(msg, ClientMsg::OpenFile { seq: 4, .. }));
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"drop_upload","bot":"a","id":"f1"}"#).unwrap();
        assert!(matches!(msg, ClientMsg::DropUpload { .. }));
        let json = serde_json::to_string(&ServerMsg::Dictation {
            text: "call the plumber".into(),
            done: false,
            error: None,
        })
        .unwrap();
        assert_eq!(
            json,
            r#"{"type":"dictation","text":"call the plumber","done":false}"#
        );
        let old: AppSettings =
            serde_json::from_str(r#"{"version":"1","data_dir":"/d","launch_at_login":null}"#)
                .unwrap();
        assert!(!old.dictation, "no mic unless the server says so");
    }

    #[test]
    fn sections_go_without_whose_they_are() {
        let msg = ServerMsg::Sections {
            sections: vec![SectionInfo {
                id: "s_1".into(),
                name: "Kitchen".into(),
            }],
            placed: [("recipes".to_owned(), "s_1".to_owned())].into(),
            owner_id: Some("p_0123456789abcdef".into()),
        };
        let json = serde_json::to_string(&msg).unwrap();
        assert_eq!(
            json,
            r#"{"type":"sections","sections":[{"id":"s_1","name":"Kitchen"}],"placed":{"recipes":"s_1"}}"#
        );
        let back: ServerMsg = serde_json::from_str(&json).unwrap();
        assert!(matches!(back, ServerMsg::Sections { owner_id: None, .. }));
    }

    #[test]
    fn section_messages_are_snake_case_with_optional_parts() {
        let out = ClientMsg::MoveBot {
            bot: "recipes".into(),
            section: None,
        };
        assert_eq!(
            serde_json::to_string(&out).unwrap(),
            r#"{"type":"move_bot","bot":"recipes","section":null}"#
        );
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"move_bot","bot":"recipes"}"#).unwrap();
        assert_eq!(msg, out, "no section means out of sections");
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"create_section","name":"Kitchen"}"#).unwrap();
        assert_eq!(
            msg,
            ClientMsg::CreateSection {
                name: "Kitchen".into(),
                bot: None
            }
        );
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"rename_section","id":"s_1","name":"Home"}"#).unwrap();
        assert!(matches!(msg, ClientMsg::RenameSection { .. }));
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"delete_section","id":"s_1"}"#).unwrap();
        assert_eq!(msg, ClientMsg::DeleteSection { id: "s_1".into() });
    }

    #[test]
    fn pairing_messages_are_snake_case() {
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"start_pairing","person":"Sam"}"#).unwrap();
        assert_eq!(
            msg,
            ClientMsg::StartPairing {
                person: "Sam".into()
            }
        );
        let msg: ClientMsg =
            serde_json::from_str(r#"{"type":"rename_person","name":"Sam","to":"Sammy"}"#).unwrap();
        assert_eq!(
            msg,
            ClientMsg::RenamePerson {
                name: "Sam".into(),
                to: "Sammy".into()
            }
        );
        let msg: ClientMsg = serde_json::from_str(r#"{"type":"remove_device","id":"g1"}"#).unwrap();
        assert_eq!(msg, ClientMsg::RemoveDevice { id: "g1".into() });
        let json = serde_json::to_string(&ServerMsg::PairingClosed).unwrap();
        assert_eq!(json, r#"{"type":"pairing_closed"}"#);
    }

    #[test]
    fn sign_in_messages_are_snake_case() {
        let msg: ClientMsg = serde_json::from_str(r#"{"type":"sign_in_done","id":2}"#).unwrap();
        assert_eq!(msg, ClientMsg::SignInDone { id: 2 });
        let msg: ClientMsg = serde_json::from_str(r#"{"type":"sign_out_all"}"#).unwrap();
        assert_eq!(msg, ClientMsg::SignOutAll { mine: false });
        let json = serde_json::to_string(&ServerMsg::Browser {
            bot: "x".into(),
            state: BrowserState::SigningIn,
        })
        .unwrap();
        assert!(json.contains(r#""state":"signing_in""#));
    }

    #[test]
    fn setup_is_ready_only_when_every_check_passes() {
        let check = |ok| SetupCheck {
            id: "chrome".into(),
            name: "Google Chrome".into(),
            ok,
            detail: String::new(),
            fix: None,
            optional: false,
        };
        assert!(
            SetupReport {
                checks: vec![check(true)]
            }
            .ready()
        );
        assert!(
            !SetupReport {
                checks: vec![check(true), check(false)]
            }
            .ready()
        );
    }

    #[test]
    fn client_messages_are_tagged_by_type() {
        let msg = ClientMsg::Send {
            bot: "assistant".into(),
            text: "hi".into(),
            files: vec![],
            ai_files: vec![],
            notes: vec![],
            thumbs: Vec::new(),
        };
        assert_eq!(
            serde_json::to_string(&msg).unwrap(),
            r#"{"type":"send","bot":"assistant","text":"hi"}"#
        );
    }

    #[test]
    fn events_flatten_their_kind() {
        let msg = ServerMsg::Event(BotEvent {
            bot: "assistant".into(),
            seq: 3,
            ts_ms: 1,
            kind: EventKind::ToolUse {
                name: "Write".into(),
                summary: "notes.md".into(),
            },
        });
        let json = serde_json::to_string(&msg).unwrap();
        assert_eq!(
            json,
            r#"{"type":"event","bot":"assistant","seq":3,"ts_ms":1,"kind":"tool_use","name":"Write","summary":"notes.md"}"#
        );
        let back: ServerMsg = serde_json::from_str(&json).unwrap();
        assert_eq!(back, msg);
    }
}
