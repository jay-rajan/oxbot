//! What a bot may do with a tool, decided by oxbot (not by the bot).
//!
//! Every engine asks oxbot before every browser action (its tool service
//! sends each call to the hub's gate). The shared browser stays signed in to the
//! user's sites, so anything that changes something there needs the user's
//! yes. [`decide`] answers:
//!
//! | Browser tools | Answer |
//! |---|---|
//! | reading, opening web pages, scrolling, hovering, typing | run |
//! | saving a file from the web into the bot's folder (`save_file`) | run, checked like opening its address |
//! | clicking links, tabs, search, filters, sorting, paging, "Show more" | run |
//! | clicking a search form's or a GET form's button | run |
//! | clicking an element oxbot can't name, or whose name the live page doesn't show | red card on a site the bot's browser is signed in to; elsewhere run (the hub checks: nothing there is the person's) |
//! | clicking something that changes things (Send, Post, Save, Apply, Allow, Enable, Block, Leave, Add…) | red card |
//! | clicking a POST form's button that doesn't only look things up | red card |
//! | a switch, checkbox or radio on a settings, privacy or account page, a privacy one ("Private account", "Show my email"), or a switch outside search results | red card |
//! | ticking another checkbox or radio (a filter, a product's options) | run |
//! | granting access (Authorize, Grant, Allow) | red card, Allow once only |
//! | filling or tidying a cart (Add to cart, Remove from cart, Save for later, quantity) | run: nothing is spent until the order |
//! | clicking pay, buy, order, checkout, book, start a trial, delete or another can't-undo button | red card, Allow once only |
//! | opening a booking: a "Book…"/"Reserve…" link, or a booking button that says it shows times ("View available time slots") | run |
//! | a change click the user chose "Always allow" for (same bot, exact host, same button) | run, with a quiet line |
//! | adding to a cart, checking out, ordering, buying, booking, reserving, subscribing or donating ([`account_action`]) on a site the bot's browser isn't signed in to | the sign-in card first (the hub), then as above (a cart runs, the rest ask); cancelled: refuse |
//! | pressing Enter in a text box (not a search box), or a key other than plain typing, arrows, Tab, Escape, Backspace, Delete, Home, End or Page Up/Down (a shortcut may send) | red card |
//! | typing a line break (it presses Enter) | as Enter |
//! | pressing Enter or Space on a focused button, link or switch | as clicking it |
//! | uploading a file from the Mac | card |
//! | typing into a password or code field | refuse: the user signs in |
//! | running scripts in a page | refuse |
//! | opening anything but a web page (`file:`, `chrome:`…) | refuse |
//! | opening a page on this Mac or the home network (oxbot's own page, the device door, routers) | refuse |
//! | reading or writing files outside the bot's folder | refuse |
//! | anything else (extensions, audits, page tools…) | refuse |
//! | oxbot's own `request_sign_in` and `save_report` | run |
//! | The Assistant's `list_bots`, `give_task`, `read_reply` | run |
//! | The Assistant's `create_bot` | card with the name and instructions |
//! | `schedule_task`, `list_schedules`, `pause_schedule`, `delete_schedule` | run: the tool itself shows the schedule card (to create one, delete one, or resume one after untrusted text) |
//! | `read_pages` | run: each page it opens is checked as a visit, and its script only reads a sealed copy |
//! | `read_document` | run: opening the file (if the tab isn't on Google's Docs site) is checked as a visit; oxbot then reads only that file's export addresses, read-only |
//! | `page_steps` | run on any website on the internet (the hub checks), each step checked as itself; it stops at the first that would ask |
//! | `run_program`: a small script oxbot runs in the bot's folder, sandboxed | card (Yes · Always for this bot · No); an Always rule doesn't apply after untrusted text |
//!
//! Labels come from the page snapshot (`button "Post"`), so a change behind
//! an oddly named button can slip past; the bot is also told to ask first.
//! The page controls its labels: a "Delete" button can call itself "Apply
//! filters". What oxbot reads about a button's form only ever relaxes an
//! unclear label ("Submit", "Go"), never a clear change or a can't-undo word.
//! An "Always allow" rule is per bot, per exact host and per exact label,
//! so another site never matches, and can't-undo words never get one.

use std::path::Path;

pub use oxbot_browser::ElementFacts;
use oxbot_browser::{ELEMENT_FACTS_FN, MCP_SERVER_NAME, is_home_network, web_host};
use oxbot_protocol::ApprovalKind;
use serde_json::Value;

use crate::tools::{
    self, CREATE_BOT_TOOL, GIVE_TASK_TOOL, LIST_BOTS_TOOL, PLAN_TASK_TOOL, READ_REPLY_TOOL,
    SAVE_HOME_AREA_TOOL, SAVE_REPORT_TOOL, SCHEDULE_TOOLS, SIGN_IN_TOOL,
};

/// oxbot's answer to "may the bot run this?".
#[derive(Debug, Clone, PartialEq, Eq)]
#[expect(
    clippy::large_enum_variant,
    reason = "one per tool call, made and read at once; a card's Ask is the common case"
)]
pub enum Verdict {
    /// Run it.
    Allow,
    /// Don't; tell the bot why.
    Deny(String),
    /// Ask the user.
    Ask(Ask),
}

/// What a click would do, as far as oxbot can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Click {
    /// Search, filter, sort, paging, opening a result: runs.
    Query,
    /// Links, tabs, toggles, buttons outside a changing form: runs.
    Plain,
    /// A change on the site (send, post, save, a filled POST form): a card.
    Change,
    /// Money or something that can't be undone (pay, book, delete): a card,
    /// and never one to remember.
    Final,
    /// oxbot couldn't name it, or the live page doesn't show what it was
    /// told: a card, never one to remember (a practice run's strict guard
    /// lets it run).
    Unknown,
}

impl Click {
    /// How strict it is, for picking between two readings of one element:
    /// final over change over query over plain.
    #[must_use]
    pub fn strictness(self) -> u8 {
        match self {
            Self::Final => 4,
            Self::Change => 3,
            Self::Query => 2,
            Self::Plain => 1,
            Self::Unknown => 0,
        }
    }

    /// Its name: `query`, `plain`, `change`, `final`, `unknown`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Query => "query",
            Self::Plain => "plain",
            Self::Change => "change",
            Self::Final => "final",
            Self::Unknown => "unknown",
        }
    }
}

/// What to show the user on the card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    /// What kind of request.
    pub kind: ApprovalKind,
    /// The action, e.g. `click` or `upload a file to`.
    pub action: String,
    /// What it acts on, e.g. `button "Post"`.
    pub target: String,
    /// The site, e.g. `example.com`.
    pub site: String,
    /// More: the files it will upload.
    pub detail: Option<String>,
    /// Whether it's about a private bot: one being made, or one getting a
    /// task.
    pub private: bool,
    /// For a click card: what kind of click ([`Click::Change`] or
    /// [`Click::Final`]).
    pub click: Option<Click>,
    /// The element an "Always allow" rule would name (see [`rule_label`]):
    /// set only for a [`Click::Change`] on a named element on a known web
    /// site. Never for can't-undo clicks, Enter, uploads or the Assistant's cards.
    pub rule: Option<String>,
    /// On a schedule card: the schedule proposed.
    pub schedule: Option<Box<oxbot_protocol::ScheduleDraft>>,
    /// Who answers it instead of the person the turn acts for (a kid's
    /// schedule goes to a parent).
    pub answerer: Option<crate::id::PersonId>,
    /// For a click or Enter that acts for the person's account on the site
    /// (adding to a cart, checking out, booking…): what it does. The hub
    /// makes sure the browser is signed in to the site first (see
    /// [`account_action`]).
    pub account: Option<AccountAction>,
    /// What a click or Enter sends ("What you're sending"), read from the
    /// page by the hub just before the card.
    pub sending: Vec<oxbot_protocol::SentField>,
    /// The plan step the bot is on, in its own words, if it's on a plan.
    pub step: Option<String>,
}

impl Ask {
    /// A card of `kind`: the bot wants to `action` `target` on `site`.
    #[must_use]
    pub fn new(
        kind: ApprovalKind,
        action: impl Into<String>,
        target: impl Into<String>,
        site: impl Into<String>,
    ) -> Self {
        Self {
            kind,
            action: action.into(),
            target: target.into(),
            site: site.into(),
            detail: None,
            private: false,
            click: None,
            rule: None,
            schedule: None,
            answerer: None,
            account: None,
            sending: Vec::new(),
            step: None,
        }
    }
}

/// What [`decide`] needs to know about the bot right now.
#[derive(Debug, Clone, Copy)]
pub struct Context<'a> {
    /// Its folder: the only place the browser tool may read or write files.
    pub work_dir: &'a Path,
    /// The page it's on, if known.
    pub page_url: Option<&'a str>,
    /// What oxbot read from the page itself, if it looked (see
    /// [`needs_facts`]).
    pub facts: Option<&'a PageFacts>,
    /// What oxbot read about the element a `click` aims at, if it looked
    /// (see [`wants_element_facts`]).
    pub element: Option<&'a ElementFacts>,
}

/// What oxbot reads from the page before some actions.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PageFacts {
    /// The field that has the keyboard focus, if any.
    pub active: Option<Field>,
    /// The labels of the page's password fields.
    pub password_fields: Vec<String>,
    /// What's at the point a `click_at` aims at, as a snapshot label
    /// (`button "Send"`).
    pub at_point: Option<String>,
    /// What oxbot read about it (its form).
    pub at_element: Option<ElementFacts>,
}

/// A form field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    /// What kind.
    pub kind: FieldKind,
    /// Its label, placeholder or name.
    pub label: String,
    /// Its accessibility role (`button`, `link`, `switch`…), or empty.
    pub role: String,
}

/// Kinds of form field that matter to the rules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldKind {
    /// A password field.
    Password,
    /// A search box.
    Search,
    /// A text box, text area or editable area: Enter may send.
    Text,
    /// Something else (a button, a link, the page).
    Other,
}

/// Whether `tool` needs [`PageFacts`] (oxbot looks at the page first).
#[must_use]
pub fn needs_facts(tool: &str) -> bool {
    matches!(
        browser_action(tool),
        Some("press_key" | "type_text" | "fill" | "fill_form" | "click_at")
    )
}

/// The script oxbot runs in the page (in its own isolated world) to get
/// [`PageFacts`]; `x`, `y` are a `click_at` target. It only reads.
#[must_use]
pub fn facts_script(input: &Value) -> String {
    let x = input.get("x").and_then(Value::as_f64).unwrap_or(-1.0);
    let y = input.get("y").and_then(Value::as_f64).unwrap_or(-1.0);
    format!(
        r"(() => {{
  const name = e => ((e.getAttribute && (e.getAttribute('aria-label') || e.getAttribute('placeholder') || e.getAttribute('title')))
    || (e.labels && e.labels[0] && e.labels[0].innerText) || e.name || e.id || e.innerText || e.value || '').trim().slice(0, 80);
  const roleOf = e => {{
    const role = (e.getAttribute('role') || '').toLowerCase();
    if (role) return role;
    const tag = e.tagName.toLowerCase(), type = (e.type || '').toLowerCase();
    if (tag === 'a') return 'link';
    if (tag === 'button' || (tag === 'input' && ['submit', 'button', 'reset', 'image'].includes(type))) return 'button';
    if (tag === 'input' && (type === 'checkbox' || type === 'radio')) return type;
    if (tag === 'input' && type === 'search') return 'searchbox';
    if (tag === 'input' || tag === 'textarea') return 'textbox';
    if (tag === 'select') return 'combobox';
    return '';
  }};
  const elementFacts = {ELEMENT_FACTS_FN};
  const a = document.activeElement;
  let active = null;
  if (a && a !== document.body && a !== document.documentElement) {{
    const type = (a.type || '').toLowerCase(), tag = a.tagName.toLowerCase(), role = (a.getAttribute('role') || '').toLowerCase();
    const label = name(a);
    let kind = 'other';
    if (type === 'password') kind = 'password';
    else if (type === 'search' || role === 'searchbox' || role === 'combobox' || /search/i.test(label + ' ' + (a.name || '') + ' ' + (a.id || ''))) kind = 'search';
    else if (tag === 'textarea' || a.isContentEditable || (tag === 'input' && !['button','submit','checkbox','radio','reset','image','file'].includes(type))) kind = 'text';
    active = {{ kind, label, role: roleOf(a) }};
  }}
  const passwords = [...document.querySelectorAll('input[type=password]')].map(name);
  let at = null;
  if ({x} >= 0 && {y} >= 0) {{
    const e = document.elementFromPoint({x}, {y});
    const c = e && (e.closest('button,a,[role=button],[role=link],[role=tab],[role=menuitem],[role=option],[role=checkbox],[role=radio],[role=switch],input,select,textarea') || e);
    if (c) at = {{ name: name(c), role: roleOf(c), facts: elementFacts.call(c) }};
  }}
  return {{ active, passwords, at }};
}})()"
    )
}

impl PageFacts {
    /// Reads what [`facts_script`] returned.
    #[must_use]
    pub fn from_value(v: &Value) -> Self {
        let active = v.get("active").filter(|a| a.is_object()).map(|a| Field {
            kind: match str_of(a, "kind") {
                "password" => FieldKind::Password,
                "search" => FieldKind::Search,
                "text" => FieldKind::Text,
                _ => FieldKind::Other,
            },
            label: str_of(a, "label").to_owned(),
            role: str_of(a, "role").to_owned(),
        });
        let password_fields = v
            .get("passwords")
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        let at = v.get("at").unwrap_or(&Value::Null);
        let at_point = match at {
            Value::String(name) => Some(name.clone()),
            Value::Object(_) => {
                let (role, name) = (str_of(at, "role"), str_of(at, "name"));
                Some(if role.is_empty() {
                    format!("\"{name}\"")
                } else {
                    format!("{role} \"{name}\"")
                })
            }
            _ => None,
        };
        let at_element = at.get("facts").and_then(ElementFacts::from_value);
        Self {
            active,
            password_fields,
            at_point,
            at_element,
        }
    }
}

/// The loop's own question tool (`mcp__oxbot__ask_user`): it only ends the
/// turn with a question for the person.
pub const ASK_USER_TOOL: &str = "ask_user";

/// The loop's own tools over its context (`mcp__oxbot__…`): the model's
/// to-do list and progress notes, stored results read back, and the page
/// tools over stored snapshots. They change nothing outside oxbot, so they
/// run; the gate still sees every call.
pub const LOOP_CONTEXT_TOOLS: [&str; 12] = [
    "update_todo",
    "note_progress",
    "read_result",
    "find_in_page",
    "read_section",
    "ask_page",
    "extract_rows",
    "query_rows",
    READ_PAGES_TOOL,
    PAGE_STEPS_TOOL,
    READ_DOCUMENT_TOOL,
    BROWSE_TOOL,
];

/// `read_pages`: several pages read with the bot's script, on sealed
/// copies. Each page it opens asks the gate as a visit.
pub const READ_PAGES_TOOL: &str = "read_pages";
/// `read_document`: a whole Google Doc, Slides or Sheet, read by oxbot
/// from Google's export addresses in the bot's browser. Opening the file,
/// if needed, asks the gate as a visit; reading never asks.
pub const READ_DOCUMENT_TOOL: &str = "read_document";
/// `page_steps`: several steps on the page at once, each asked of the gate
/// as itself. On any website on the internet (the hub checks).
pub const PAGE_STEPS_TOOL: &str = "page_steps";
/// `browse`: the browsing helper drives the browser for the bot, each move
/// asked of the gate as itself; like `page_steps`, on any website on the
/// internet (the hub checks).
pub const BROWSE_TOOL: &str = "browse";
/// `run_program`: a small script oxbot runs in the bot's folder, in
/// macOS's sandbox (its folder only, no internet): a card first.
pub const RUN_PROGRAM_TOOL: &str = "run_program";
/// Where a small script runs, as its card and its Always rule name it.
pub const SCRIPT_SITE: &str = "the home computer";
/// A small script's Always rule: what it lets the bot do.
pub const SCRIPT_RULE_ACTION: &str = "run small scripts";
/// A small script's Always rule: where.
pub const SCRIPT_RULE_LABEL: &str = "in its own folder";

/// A name as its owner's: `Meal Plan's`, `Recipes'`.
#[must_use]
pub fn possessive(name: &str) -> String {
    if name.ends_with('s') || name.ends_with('S') {
        format!("{name}'")
    } else {
        format!("{name}'s")
    }
}

/// The card for a program a bot wants to run in its folder: "Run this
/// program in Meal Plan's folder?", the program itself as its detail
/// (whitespace kept, at most 4,000 characters), and an Always rule to
/// offer (that bot may run small scripts in its own folder).
#[must_use]
pub fn script_ask(bot_name: &str, program: &str) -> Ask {
    let mut detail: String = program.trim().chars().take(4_000).collect();
    if program.trim().chars().count() > 4_000 {
        detail.push('…');
    }
    Ask {
        detail: Some(detail),
        rule: Some(SCRIPT_RULE_LABEL.to_owned()),
        ..Ask::new(
            ApprovalKind::Script,
            "run this program in",
            format!("{} folder", possessive(bot_name.trim())),
            SCRIPT_SITE,
        )
    }
}

/// The browser tools oxbot offers models (their own names). None
/// is one [`decide`] always refuses; scripts, network and console tools
/// are left out, and fewer tools help small models.
pub const LOOP_BROWSER_TOOLS: [&str; 19] = [
    "navigate_page",
    "new_page",
    "save_file",
    "read_sites",
    "list_pages",
    "select_page",
    "close_page",
    "take_snapshot",
    "take_screenshot",
    "wait_for",
    "hover",
    "click",
    "fill",
    "fill_form",
    "type_text",
    "press_key",
    "drag",
    "upload_file",
    "handle_dialog",
];

/// The file tools, as models know them.
const FILE_TOOLS: [&str; 5] = ["Read", "Write", "Edit", "Glob", "Grep"];

/// The rule for file tools: a file tool
/// whose every path (`file_path`, `path`; no `path` means the folder
/// itself; relative paths are inside `work_dir`) is inside `work_dir`,
/// as written and after following links, runs without asking. Anything
/// else goes to [`decide`], which refuses files outside the folder.
#[must_use]
pub fn file_call_inside(tool: &str, input: &Value, work_dir: &Path) -> bool {
    if !FILE_TOOLS.contains(&tool) {
        return false;
    }
    let inside = |given: &str| {
        let path = Path::new(given);
        let path = if path.is_absolute() {
            path.to_path_buf()
        } else {
            work_dir.join(path)
        };
        is_inside(&path, work_dir)
    };
    ["file_path", "path"]
        .iter()
        .all(|key| match input.get(*key) {
            None | Some(Value::Null) => *key == "path" || tool == "Glob" || tool == "Grep",
            Some(Value::String(p)) => inside(p),
            Some(_) => false,
        })
}

/// What the bot is told when it tries to type a password or code.
const NO_SECRETS: &str = "oxbot never lets bots type passwords, codes or card numbers. If this site needs \
    signing in, call request_sign_in so the user can sign in themselves.";

/// The browser action of a browser tool, e.g. `click`.
fn browser_action(tool: &str) -> Option<&str> {
    tool.strip_prefix("mcp__")?
        .strip_prefix(MCP_SERVER_NAME)?
        .strip_prefix("__")
}

/// oxbot's own tools: sign-in, saving a report (which stays inside oxbot),
/// the Assistant's team tools and the schedule tools run (oxbot itself checks who
/// may call them, see `tools`); creating a bot asks.
fn decide_oxbot_tool(tool: &str, input: &Value) -> Option<Verdict> {
    let runs = [
        SIGN_IN_TOOL,
        SAVE_REPORT_TOOL,
        LIST_BOTS_TOOL,
        GIVE_TASK_TOOL,
        READ_REPLY_TOOL,
        ASK_USER_TOOL,
        // These two ask on their own cards (see `Hub::plan_task`).
        PLAN_TASK_TOOL,
        SAVE_HOME_AREA_TOOL,
        // Task plans: oxbot's own record of the bot's steps.
        tools::START_TASK_TOOL,
        tools::STEP_DONE_TOOL,
        tools::STEP_FAILED_TOOL,
        tools::STEP_CHECK_TOOL,
        tools::REVISE_PLAN_TOOL,
        tools::WAIT_UNTIL_TOOL,
    ];
    // The calendar tools: every change can be undone, and a deleted event
    // stays in Recently deleted (see `Hub::calendar_tool`). The notes
    // tools only find, show and file the family's own notes.
    // The schedule tools ask the person themselves, on a card that shows
    // the schedule (see `Hub::schedule_task`): none is made without it.
    // A bot's page tools (documents, lists, logs, plans) change only its
    // own page; oxbot gives them only to the bots that keep one.
    if runs
        .iter()
        .chain(LOOP_CONTEXT_TOOLS.iter())
        .chain(SCHEDULE_TOOLS.iter())
        .chain(tools::CALENDAR_TOOLS.iter())
        // What a bot added to the Calendar itself: read before adding, so
        // nothing goes in twice.
        .chain(std::iter::once(&tools::EVENTS_I_ADDED_TOOL))
        .chain(tools::NOTES_TOOLS.iter())
        .chain(tools::MEALS_TOOLS.iter())
        // Bot notes: saved with a line in the chat, removable in Bot
        // settings; a kid's ask a parent (see `Hub::remember_tool`).
        .chain(tools::BOT_NOTES_TOOLS.iter())
        .chain(tools::DOC_TOOLS.iter())
        .chain(tools::LIST_TOOLS.iter())
        .chain(tools::LOG_TOOLS.iter())
        .chain(tools::PLAN_TOOLS.iter())
        .any(|t| tool == tools::full_name(t))
    {
        return Some(Verdict::Allow);
    }
    // The hub names the bot on the card.
    if tool == tools::full_name(RUN_PROGRAM_TOOL) {
        return Some(Verdict::Ask(script_ask(
            "the bot",
            &oxbot_loop::tools::program::card_text(input),
        )));
    }
    (tool == tools::full_name(CREATE_BOT_TOOL)).then(|| {
        let private = input.get("private").and_then(Value::as_bool) == Some(true);
        let action = if private {
            "create a private bot"
        } else {
            "create a bot"
        };
        Verdict::Ask(Ask {
            detail: Some(tools::text_arg(input, "instructions").trim().to_owned()),
            private,
            ..Ask::new(
                ApprovalKind::CreateBot,
                action,
                tools::text_arg(input, "name").trim(),
                "oxbot",
            )
        })
    })
}

/// How `tool` with `input` should be handled. `describe` turns an element
/// uid from the page snapshot into words (e.g. `button "Post"`).
#[must_use]
pub fn decide(
    tool: &str,
    input: &Value,
    ctx: Context<'_>,
    describe: impl Fn(&str) -> Option<String>,
) -> Verdict {
    if let Some(verdict) = decide_oxbot_tool(tool, input) {
        return verdict;
    }
    let Some(action) = browser_action(tool) else {
        // File tools inside the bot's folder never ask (acceptEdits), so
        // anything that does is outside it.
        return Verdict::Deny(format!(
            "oxbot doesn't allow {tool} here: bots may only use files in their own folder."
        ));
    };
    if let Some(path) = file_paths(input)
        .into_iter()
        .find(|p| !is_inside(Path::new(p), ctx.work_dir))
    {
        return Verdict::Deny(format!(
            "oxbot doesn't allow browser files outside your folder ({path}). Use a path inside {}.",
            ctx.work_dir.display()
        ));
    }
    let site = || {
        ctx.page_url
            .and_then(web_host)
            .unwrap_or_else(|| "this site".to_owned())
    };
    let change = |action: &str, target: String| {
        Verdict::Ask(Ask::new(ApprovalKind::Change, action, target, site()))
    };
    match action {
        "list_pages"
        | "select_page"
        | "close_page"
        | "take_snapshot"
        | "take_screenshot"
        | "wait_for"
        | "list_network_requests"
        | "get_network_request"
        | "list_console_messages"
        | "get_console_message"
        | "hover"
        | "resize_page"
        | "get_tab_id"
        | "get_css_styles"
        | "drag"
        | "handle_dialog" => Verdict::Allow,
        "click" | "click_at" | "fill" | "fill_form" | "type_text" | "press_key" => {
            decide_input(action, input, ctx, &describe, &change)
        }
        "evaluate_script" => Verdict::Deny(
            "oxbot doesn't let bots run scripts in pages, because the browser is signed in to the user's \
             sites. Read pages with take_snapshot and act with click and fill."
                .to_owned(),
        ),
        "navigate_page" | "new_page" | "save_file" => {
            let kind = str_of(input, "type");
            if action == "navigate_page" && !kind.is_empty() && kind != "url" {
                return Verdict::Allow; // back, forward, reload
            }
            let url = str_of(input, "url");
            if is_home_network(url) {
                return Verdict::Deny(format!(
                    "oxbot doesn't open pages on the home computer or the home network ({url}), only on the web."
                ));
            }
            if url == "about:blank" || web_host(url).is_some() {
                Verdict::Allow
            } else {
                Verdict::Deny(format!(
                    "oxbot only opens web pages (http or https), not {url:?}."
                ))
            }
        }
        "read_sites" => read_sites(input),
        "upload_file" => {
            if let Some(path) = file_paths(input)
                .into_iter()
                .find(|p| has_link_below(Path::new(p), ctx.work_dir))
            {
                return Verdict::Deny(format!(
                    "oxbot doesn't upload files through a link ({path}). Upload the file itself."
                ));
            }
            let uid = str_of(input, "uid");
            Verdict::Ask(Ask {
                detail: Some(file_paths(input).join("\n")),
                ..Ask::new(
                    ApprovalKind::Upload,
                    "upload a file to",
                    describe(uid).unwrap_or_else(|| UNNAMED.to_owned()),
                    site(),
                )
            })
        }
        other => Verdict::Deny(format!(
            "The browser tool {other} isn't available to oxbot bots."
        )),
    }
}

/// The most sites one `read_sites` call reads.
pub const MAX_READ_SITES: usize = 5;

/// `read_sites`: up to [`MAX_READ_SITES`] web pages on different sites,
/// read side by side. Each is a visit like `new_page`'s; nothing is
/// clicked or sent.
fn read_sites(input: &Value) -> Verdict {
    let urls: Vec<&str> = input
        .get("urls")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if urls.is_empty() || urls.len() > MAX_READ_SITES {
        return Verdict::Deny(format!(
            "read_sites takes 1 to {MAX_READ_SITES} web addresses, on different sites."
        ));
    }
    let mut sites = std::collections::HashSet::new();
    for url in urls {
        if is_home_network(url) {
            return Verdict::Deny(format!(
                "oxbot doesn't open pages on the home computer or the home network ({url}), only on the web."
            ));
        }
        let Some(host) = web_host(url) else {
            return Verdict::Deny(format!(
                "oxbot only opens web pages (http or https), not {url:?}."
            ));
        };
        if !sites.insert(oxbot_browser::site_of(&host)) {
            return Verdict::Deny(
                "read_sites reads different sites side by side: give each site once, and open \
                 more pages of one site one at a time."
                    .to_owned(),
            );
        }
    }
    Verdict::Allow
}

/// What a card says about an element oxbot couldn't name (never its id,
/// which means nothing to the person).
const UNNAMED: &str = "an element oxbot couldn't name";

/// Clicking and typing: free, unless it changes something (a card) or
/// types a secret (refused).
fn decide_input(
    action: &str,
    input: &Value,
    ctx: Context<'_>,
    describe: &dyn Fn(&str) -> Option<String>,
    change: &dyn Fn(&str, String) -> Verdict,
) -> Verdict {
    let facts = ctx.facts;
    match action {
        "click" => {
            let uid = str_of(input, "uid");
            let label = describe(uid);
            click_verdict(label.as_deref(), ctx.element, ctx.page_url, change, || {
                UNNAMED.to_owned()
            })
        }
        "click_at" => {
            let label = facts.and_then(|f| f.at_point.as_deref());
            let element = facts.and_then(|f| f.at_element.as_ref());
            click_verdict(label, element, ctx.page_url, change, || {
                let at = |key| input.get(key).and_then(Value::as_f64).unwrap_or(-1.0);
                format!("the spot at ({}, {})", at("x"), at("y"))
            })
        }
        "fill" | "fill_form" => {
            let uids: Vec<&str> = if action == "fill" {
                vec![str_of(input, "uid")]
            } else {
                input
                    .get("elements")
                    .and_then(Value::as_array)
                    .map(|items| items.iter().map(|e| str_of(e, "uid")).collect())
                    .unwrap_or_default()
            };
            let secret = uids
                .iter()
                .any(|uid| describe(uid).is_some_and(|label| is_secret(&label, facts)));
            if secret {
                Verdict::Deny(NO_SECRETS.to_owned())
            } else {
                Verdict::Allow
            }
        }
        "type_text" => {
            let active = facts.and_then(|f| f.active.as_ref());
            if active.is_some_and(|a| a.kind == FieldKind::Password || is_secret(&a.label, None)) {
                return Verdict::Deny(NO_SECRETS.to_owned());
            }
            press_verdict(press_of(action, input), ctx, change)
        }
        "press_key" => press_verdict(press_of(action, input), ctx, change),
        _ => Verdict::Allow,
    }
}

/// What a key press may do, mildest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Press {
    /// Typing a character, or moving around (arrows, Tab, Escape…).
    Plain,
    /// A new line (Shift+Enter): Enter outside a text box.
    NewLine,
    /// Space: types a space in a text box, clicks a focused button.
    Space,
    /// Enter, or any key oxbot doesn't know to be harmless (a shortcut
    /// such as Control+Enter or Meta+S may send).
    Enter,
}

/// The strongest key `press_key` or `type_text` presses. `type_text`
/// types key by key: a line break in its text presses Enter, and a space
/// on a focused button clicks it; then its `submitKey`, if any.
fn press_of(action: &str, input: &Value) -> Press {
    if action == "press_key" {
        return key_press(str_of(input, "key"));
    }
    let text = str_of(input, "text");
    let typed = if text.contains(['\n', '\r']) {
        Press::Enter
    } else if text.contains(' ') {
        Press::Space
    } else {
        Press::Plain
    };
    match str_of(input, "submitKey") {
        "" => typed,
        key => typed.max(key_press(key)),
    }
}

/// Keys that only move around or edit what's typed.
const PLAIN_KEYS: &[&str] = &[
    "arrowup",
    "arrowdown",
    "arrowleft",
    "arrowright",
    "tab",
    "escape",
    "esc",
    "backspace",
    "delete",
    "home",
    "end",
    "pageup",
    "pagedown",
];

/// Modifier keys, as the browser tool takes them.
const MODIFIERS: &[&str] = &[
    "shift",
    "control",
    "ctrl",
    "alt",
    "option",
    "meta",
    "command",
    "cmd",
    "controlormeta",
];

/// What pressing `key` (e.g. `Enter`, `Control+Enter`, `a`, `Shift+Tab`)
/// does: matched by what it produces, so `NumpadEnter`, `\r` and `\n` are
/// Enter too, and anything not known to be harmless counts as Enter.
fn key_press(key: &str) -> Press {
    // "+" itself, or "Control++".
    let (mods, last) = if key == "+" {
        ("", "+")
    } else if let Some(mods) = key.strip_suffix("++") {
        (mods, "+")
    } else {
        key.rsplit_once('+').unwrap_or(("", key))
    };
    let mods: Vec<String> = mods
        .split('+')
        .map(|m| m.trim().to_lowercase())
        .filter(|m| !m.is_empty())
        .collect();
    if mods.iter().any(|m| !MODIFIERS.contains(&m.as_str())) {
        return Press::Enter;
    }
    let shift_only = mods.iter().all(|m| m == "shift");
    let name = if last.trim().is_empty() {
        last
    } else {
        last.trim()
    };
    let lower = name.to_lowercase();
    if matches!(
        lower.as_str(),
        "enter" | "numpadenter" | "return" | "\r" | "\n"
    ) {
        return if shift_only && !mods.is_empty() {
            Press::NewLine
        } else {
            Press::Enter
        };
    }
    if matches!(lower.as_str(), " " | "space" | "spacebar") {
        return Press::Space;
    }
    if PLAIN_KEYS.contains(&lower.as_str()) {
        return Press::Plain;
    }
    let mut chars = name.chars();
    let printable = chars
        .next()
        .is_some_and(|c| !c.is_control() && !c.is_whitespace())
        && chars.next().is_none();
    if printable && shift_only {
        Press::Plain
    } else {
        Press::Enter
    }
}

/// A key press's answer, given the field with the focus.
fn press_verdict(
    press: Press,
    ctx: Context<'_>,
    change: &dyn Fn(&str, String) -> Verdict,
) -> Verdict {
    let facts = ctx.facts;
    let active = facts.and_then(|f| f.active.as_ref());
    match press {
        Press::Plain => Verdict::Allow,
        Press::NewLine if active.is_some_and(|a| a.kind == FieldKind::Text) => Verdict::Allow,
        Press::Space if active.is_some_and(|a| a.kind != FieldKind::Other) => Verdict::Allow,
        Press::Space if facts.is_some_and(|f| f.active.is_none()) => Verdict::Allow,
        Press::Space => focus_rule("press Space on", ctx, change),
        Press::NewLine | Press::Enter => enter_account(enter_rule(ctx, change), facts),
    }
}

/// A click on `label` (with what oxbot read about it) on `page_url`: free,
/// or a card (`unnamed` says what it aims at when oxbot couldn't name it).
/// A change card on a web page may be remembered, unless it grants access.
fn click_verdict(
    label: Option<&str>,
    element: Option<&ElementFacts>,
    page_url: Option<&str>,
    change: &dyn Fn(&str, String) -> Verdict,
    unnamed: impl FnOnce() -> String,
) -> Verdict {
    let on_web = page_url.and_then(web_host).is_some();
    let click = classify_at(label, element, page_url);
    let target = || {
        let (role, name) = split_label(label.unwrap_or_default());
        let name = shown_name(name);
        let unclear = matches!(click_words(&name), Words::Soft | Words::Nothing);
        if name.is_empty() {
            if role.is_empty() || role == "generic" {
                UNNAMED.to_owned()
            } else {
                format!("an unnamed {role}")
            }
        } else if click == Click::Change && unclear && element.is_some_and(|e| e.submits) {
            format!("the form's \"{name}\" button")
        } else if role.is_empty() {
            format!("\"{name}\"")
        } else {
            format!("{role} \"{name}\"")
        }
    };
    match click {
        Click::Query | Click::Plain => Verdict::Allow,
        Click::Unknown => match change("click", unnamed()) {
            Verdict::Ask(ask) => Verdict::Ask(Ask {
                click: Some(click),
                ..ask
            }),
            other => other,
        },
        Click::Change | Click::Final => match change("click", target()) {
            Verdict::Ask(ask) => Verdict::Ask(Ask {
                click: Some(click),
                rule: label
                    .filter(|l| click == Click::Change && on_web && !grants(split_label(l).1))
                    .and_then(rule_label),
                account: label.and_then(account_action),
                ..ask
            }),
            other => other,
        },
    }
}

/// Words on a button that send a message or put something in front of
/// other people.
const MESSAGE_WORDS: &[&str] = &[
    "send", "post", "publish", "reply", "comment", "share", "repost", "retweet", "tweet",
    "forward", "invite", "submit",
];

/// Whether an "Always allow" rule for `label` (as [`rule_label`] wrote it)
/// sends a message, posts or shares, or changes an access, privacy or
/// account setting (a switch, checkbox or radio, or words such as Enable,
/// Block, Leave, Make public): such a rule doesn't apply once the session
/// has read text oxbot doesn't trust (the hub checks).
#[must_use]
pub fn rule_needs_trust(label: &str) -> bool {
    let (role, name) = split_label(label);
    if TOGGLE_ROLES.contains(&role) {
        return true;
    }
    let name = name.to_lowercase();
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let text = format!(" {} ", words.join(" "));
    words
        .iter()
        .any(|w| MESSAGE_WORDS.contains(w) || SETTING_WORDS.contains(w))
        || SETTING_PHRASES
            .iter()
            .any(|p| text.contains(&format!(" {p} ")))
}

/// Words that change who may see or reach the person's account.
const SETTING_WORDS: &[&str] = &[
    "enable",
    "disable",
    "activate",
    "deactivate",
    "reactivate",
    "revoke",
    "block",
    "unblock",
    "mute",
    "unmute",
    "leave",
    "agree",
    "accept",
    "approve",
    "connect",
    "add",
    "confirm",
    "yes",
    "proceed",
];

/// Phrases that change a setting.
const SETTING_PHRASES: &[&str] = &[
    "turn on",
    "turn off",
    "switch on",
    "switch off",
    "make public",
    "make private",
    "i agree",
];

/// How a rule names an element: its role and name (`button "Apply
/// filters"`), with the name trimmed and its spaces collapsed, and
/// attributes such as `focusable` dropped. Case counts. `None` for an
/// element with no name.
#[must_use]
pub fn rule_label(label: &str) -> Option<String> {
    let (role, name) = split_label(label);
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        None
    } else if role.is_empty() {
        Some(format!("\"{name}\""))
    } else {
        Some(format!("{role} \"{name}\""))
    }
}

/// Roles that only show or move around: clicking them changes nothing on
/// the site unless their words say so.
const PLAIN_ROLES: &[&str] = &[
    "link", "tab", "menuitem", "option", "treeitem", "row", "cell", "img", "image", "heading",
];

/// Roles that turn a setting on or off: in a search area or a search
/// form they filter, anywhere else they may change a privacy or account
/// setting.
const TOGGLE_ROLES: &[&str] = &[
    "checkbox",
    "radio",
    "switch",
    "menuitemcheckbox",
    "menuitemradio",
];

/// What a click on `label` (a snapshot label, `button "Post"`) would do,
/// given what oxbot read about the element (`facts`), if anything.
///
/// Words win over facts: a can't-undo word is [`Click::Final`] and a clear
/// change word is [`Click::Change`] whatever the form says. Facts only
/// settle unclear buttons ("Submit", "Go", or no telling word at all): a
/// search or GET form's button is a query, and a POST form's is a change.
/// A switch, checkbox or radio is a change unless it sits in a search area
/// or a GET form (see [`classify_at`] for search results pages).
#[must_use]
pub fn classify(label: Option<&str>, facts: Option<&ElementFacts>) -> Click {
    classify_at(label, facts, None)
}

/// [`classify`], for a click on the page at `page_url` (if known): a
/// switch, checkbox or radio on a settings, privacy, security or account
/// page always asks, and a switch on a search results page filters the
/// results (see [`toggle_click`]).
#[must_use]
pub fn classify_at(
    label: Option<&str>,
    facts: Option<&ElementFacts>,
    page_url: Option<&str>,
) -> Click {
    let Some(label) = label else {
        return Click::Unknown;
    };
    let (role, name) = split_label(label);
    if matches!(role, "textbox" | "searchbox" | "combobox") {
        return Click::Plain;
    }
    // A cookie banner's button only answers the banner: it runs (the
    // owner: never ask about cookies).
    if cookie_banner(name) {
        return Click::Plain;
    }
    // A card or headline link (or a heading that is an item's title): its
    // name is the item's text, so words in it ("Save Recipe", "Delete your
    // account in 5 steps") don't say what a click does. A link is a GET; a
    // link that changes something has a short action name ("Unsubscribe",
    // "Log out"). A heading can't submit anything.
    if matches!(role, "link" | "heading")
        && name_words(name) > CARD_LINK_WORDS
        && !(role == "link" && starts_with_add(name))
    {
        return Click::Plain;
    }
    let words = click_words(name);
    // A toggle's name says what it turns on ("Show my email"), not what
    // a click does: only a clear change word counts.
    if TOGGLE_ROLES.contains(&role) && !matches!(words, Words::Final | Words::Hard) {
        return toggle_click(role, name, facts, page_url);
    }
    // Opening a booking isn't booking (see [`opens_booking`]): a link
    // only opens a page, and a button that says it shows times looks
    // things up. The step that books still asks.
    if words == Words::Final
        && let Some(opens) = opens_booking(role, name)
    {
        return opens;
    }
    match words {
        Words::Final => return Click::Final,
        Words::Hard => return Click::Change,
        Words::Query => return Click::Query,
        // A cart costs nothing until the order: it runs, whatever its form
        // holds (a quantity, say).
        Words::Cart => return Click::Plain,
        Words::Soft | Words::Nothing => {}
    }
    if PLAIN_ROLES.contains(&role) {
        return Click::Plain;
    }
    let submit = facts.filter(|f| f.submits);
    let method = submit.and_then(|f| f.form_method.as_deref());
    match (words, submit) {
        (_, Some(f)) if f.in_search || method == Some("get") => Click::Query,
        (_, Some(_)) if method == Some("dialog") => Click::Plain,
        (Words::Soft, _) | (_, Some(_)) => Click::Change,
        _ => Click::Plain,
    }
}

/// A click on a switch, checkbox or radio (`role`, named `name`) with no
/// clear change word, on `page_url`:
///
/// - on a settings, privacy, security or account page: a change;
/// - in a search area or a GET form: a filter, it runs;
/// - named for who sees or reaches the person ("Private account", "Show
///   my email", "Location history", see [`PRIVACY_WORDS`]): a change;
/// - a switch (it saves as it flips) or a menu tick: a change, except on a
///   search results page, where it filters;
/// - any other checkbox or radio (a product's options, a form's choices,
///   saved only when the form is sent, and its button is judged then): runs.
fn toggle_click(
    role: &str,
    name: &str,
    facts: Option<&ElementFacts>,
    page_url: Option<&str>,
) -> Click {
    if page_url.is_some_and(is_settings_page) {
        return Click::Change;
    }
    if facts.is_some_and(|f| f.in_search || f.form_method.as_deref() == Some("get")) {
        return Click::Plain;
    }
    let lower = name.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.iter().any(|w| PRIVACY_WORDS.contains(w)) {
        return Click::Change;
    }
    if matches!(role, "checkbox" | "radio") || page_url.is_some_and(is_results_page) {
        Click::Plain
    } else {
        Click::Change
    }
}

/// Words in a toggle's name that say it changes who sees or reaches the
/// person, or how their account is kept safe.
const PRIVACY_WORDS: &[&str] = &[
    "private",
    "privacy",
    "public",
    "publicly",
    "visible",
    "visibility",
    "hide",
    "hidden",
    "anyone",
    "everyone",
    "followers",
    "friends",
    "contacts",
    "share",
    "sharing",
    "shared",
    "discoverable",
    "searchable",
    "location",
    "tracking",
    "personalized",
    "personalised",
    "ads",
    "history",
    "activity",
    "notifications",
    "email",
    "emails",
    "phone",
    "profile",
    "messages",
    "dms",
    "forwarding",
    "forward",
    "recovery",
    "password",
    "passkey",
    "security",
    "verification",
    "2fa",
    "authentication",
    "permissions",
    "permission",
    "access",
    "account",
    "data",
    "backup",
    "sync",
    "cookies",
    "consent",
    "newsletter",
    "marketing",
    "subscribe",
    "unsubscribe",
];

/// Words in an address that mark a page of settings.
const SETTINGS_WORDS: &[&str] = &[
    "settings",
    "setting",
    "preferences",
    "prefs",
    "privacy",
    "security",
    "account",
    "accounts",
    "profile",
    "permissions",
    "admin",
    "consent",
    "notifications",
    "sharing",
];

/// Query keys that hold a search.
const SEARCH_KEYS: &[&str] = &[
    "q", "k", "query", "search", "keyword", "keywords", "term", "s", "text", "find",
];

/// Whether `url` is a settings, privacy, security or account page (see
/// [`SETTINGS_WORDS`]).
fn is_settings_page(url: &str) -> bool {
    url_parts(url).is_some_and(|(host, path, _)| {
        path.iter()
            .chain(host.iter())
            .any(|p| SETTINGS_WORDS.contains(&p.as_str()) || p == "myaccount")
    })
}

/// A web address's host and path words, and its query, lower case.
fn url_parts(url: &str) -> Option<(Vec<String>, Vec<String>, String)> {
    let (_, rest) = url.split_once("://")?;
    let rest = rest.split('#').next().unwrap_or_default().to_lowercase();
    let (place, query) = rest.split_once('?').unwrap_or((&rest, ""));
    let (host, path) = place.split_once('/').unwrap_or((place, ""));
    let words = |text: &str| -> Vec<String> {
        text.split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .map(str::to_owned)
            .collect()
    };
    Some((words(host), words(path), query.to_owned()))
}

/// Whether `url` is a page of search results (a search in its query, or a
/// search or results path) and not a settings page.
fn is_results_page(url: &str) -> bool {
    if is_settings_page(url) {
        return false;
    }
    let Some((_, path, query)) = url_parts(url) else {
        return false;
    };
    let searched = query.split('&').any(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        SEARCH_KEYS.contains(&key) && !value.trim().is_empty()
    });
    searched
        || path
            .iter()
            .any(|p| matches!(p.as_str(), "search" | "results" | "s" | "find" | "browse"))
}

/// A link or heading named with more words than this is a card or headline.
const CARD_LINK_WORDS: usize = 5;

/// Words in a name (runs with a letter or digit; `…` and `|` don't count).
fn name_words(name: &str) -> usize {
    name.split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .count()
}

/// Whether reading the element itself could change what a click on `label`
/// is: an unclear button (see [`classify`]). Links, tabs and clear words
/// never need the look.
#[must_use]
pub fn wants_element_facts(label: &str) -> bool {
    let (role, name) = split_label(label);
    let words = click_words(name);
    !name.trim().is_empty()
        && ((role == "button" && matches!(words, Words::Soft | Words::Nothing))
            || (TOGGLE_ROLES.contains(&role) && !matches!(words, Words::Final | Words::Hard)))
}

/// The accessibility role and name in a snapshot label, for looking the
/// element up on the page.
#[must_use]
pub fn role_and_name(label: &str) -> (&str, &str) {
    split_label(label)
}

/// Of the facts read about several elements with the same label, the one
/// that makes the strictest click (a change over a query over a plain
/// click).
#[must_use]
pub fn strictest<'a>(label: &str, found: &'a [ElementFacts]) -> Option<&'a ElementFacts> {
    found
        .iter()
        .max_by_key(|f| classify(Some(label), Some(f)).strictness())
}

/// What the words on a button say, strongest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Words {
    /// Money or can't-undo.
    Final,
    /// A clear change.
    Hard,
    /// Looking things up.
    Query,
    /// Filling or tidying a cart, bag, basket or trolley (see [`CART_PHRASES`]).
    Cart,
    /// A change unless the words around say it's a query ("Apply filters").
    Soft,
    /// Nothing telling.
    Nothing,
}

/// The only can't-undo words a click that opens a booking has.
const BOOKING_WORDS: &[&str] = &["book", "reserve"];

/// Words on a booking button that say it shows times, not that it books
/// ("Book an Appointment – View available time slots").
const SHOWS_TIMES_WORDS: &[&str] = &[
    "view",
    "see",
    "check",
    "find",
    "available",
    "availability",
    "times",
    "slots",
];

/// A click whose only can't-undo word is "book" or "reserve" and that
/// only opens the booking: a link (a link only opens a page: "Book a free
/// consultation"), [`Click::Plain`]; a button that says it shows times,
/// [`Click::Query`]. `None` for anything else, including the step that
/// books ("Book appointment", "Book now", "Confirm booking").
fn opens_booking(role: &str, name: &str) -> Option<Click> {
    let lower = name.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let text = format!(" {} ", words.join(" "));
    let only_booking = words.iter().any(|w| BOOKING_WORDS.contains(w))
        && !words
            .iter()
            .any(|w| FINAL_WORDS.contains(w) && !BOOKING_WORDS.contains(w))
        && !FINAL_PHRASES
            .iter()
            .any(|p| text.contains(&format!(" {p} ")));
    if !only_booking {
        return None;
    }
    if role == "link" {
        return Some(Click::Plain);
    }
    if role == "button" && words.iter().any(|w| SHOWS_TIMES_WORDS.contains(w)) {
        return Some(Click::Query);
    }
    None
}

/// Words on a button that spend money or can't be undone.
const FINAL_WORDS: &[&str] = &[
    "pay", "buy", "purchase", "order", "checkout", "transfer", "donate", "book", "reserve",
    "delete", "remove", "trash", "withdraw", "tip",
];

/// Phrases that spend money or can't be undone.
const FINAL_PHRASES: &[&str] = &[
    "check out",
    "place order",
    "cancel order",
    "cancel subscription",
    "cancel booking",
    "cancel membership",
    "cancel plan",
    "delete forever",
    "close account",
    "send money",
    "start trial",
    "start my trial",
    "free trial",
    "proceed to payment",
    "continue to payment",
];

/// Words on a button that clearly change something.
const CHANGE_WORDS: &[&str] = &[
    "send",
    "post",
    "publish",
    "reply",
    "comment",
    "archive",
    "confirm",
    "save",
    "share",
    "repost",
    "retweet",
    "like",
    "follow",
    "unfollow",
    "subscribe",
    "unsubscribe",
    "connect",
    "invite",
    "accept",
    "decline",
    "approve",
    "upload",
    "schedule",
    "logout",
    "signout",
    "signup",
    "register",
    "join",
    "forward",
    "tweet",
    "react",
    // Access and settings: these grant, take away or change who sees what.
    "authorize",
    "authorise",
    "grant",
    "allow",
    "enable",
    "disable",
    "activate",
    "deactivate",
    "reactivate",
    "revoke",
    "block",
    "unblock",
    "mute",
    "unmute",
    "leave",
    "agree",
    "proceed",
    "add",
    "yes",
    "report",
];

/// Phrases that clearly change something.
const CHANGE_PHRASES: &[&str] = &[
    "sign out",
    "log out",
    "sign up",
    "mark as",
    "move to",
    "turn on",
    "turn off",
    "switch on",
    "switch off",
    "make public",
    "make private",
    "i agree",
];

/// Words a cookie banner's buttons are made of: "Allow cookies", "Accept
/// all cookies", "Reject non-essential cookies", "Necessary only".
const COOKIE_BANNER_WORDS: &[&str] = &[
    "accept", "allow", "agree", "reject", "decline", "deny", "refuse", "all", "only", "necessary",
    "essential", "required", "strictly", "non", "optional", "selected", "selection", "my",
    "choices", "and", "close", "continue", "ok", "okay", "got", "it", "i", "use", "the",
    "cookie", "cookies",
];

/// Whether a button named `name` answers a cookie banner: every word is a
/// banner word, and it names cookies or is a bare "Accept all", "Reject
/// all" or "Necessary only". "Delete cookies" or a plain "Allow" (a
/// sign-in asking for access) isn't one.
fn cookie_banner(name: &str) -> bool {
    let lower = name.to_lowercase();
    let words: Vec<&str> = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words.is_empty() || !words.iter().all(|w| COOKIE_BANNER_WORDS.contains(w)) {
        return false;
    }
    let has = |list: &[&str]| words.iter().any(|w| list.contains(w));
    has(&["cookie", "cookies"])
        || (has(&["accept", "allow", "reject", "deny", "decline"]) && has(&["all"]))
        || has(&["necessary", "essential", "required"])
}

/// Words that give a site or an app access to the person's account: a
/// card every time, never an "Always allow".
const GRANT_WORDS: &[&str] = &["authorize", "authorise", "grant", "allow"];

/// Whether a button named `name` grants access (see [`GRANT_WORDS`]).
fn grants(name: &str) -> bool {
    name.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .any(|w| GRANT_WORDS.contains(&w))
}

/// Filling or tidying a cart, bag, basket or trolley: nothing is spent
/// until the order, so these run without asking (the owner: only what
/// costs money goes to the person). They're taken out before the other
/// lists are checked, so a money word next to one still asks ("Add to cart
/// and buy now"); "Add to order" isn't one ("order" asks), and neither is
/// adding to a list, wish list or registry (others may see those: "Add to
/// list" on X is public). "Add 2 to basket" counts too (see
/// [`click_words`]). On a site the browser isn't signed in to, adding still
/// waits for a sign-in (see [`account_action`]).
const CART_PHRASES: &[&str] = &[
    "add to cart",
    "add to bag",
    "add to basket",
    "add to trolley",
    "remove from cart",
    "remove from bag",
    "remove from basket",
    "remove from trolley",
    "save for later",
    "move to cart",
    "move to bag",
    "move to basket",
    "change quantity",
    "update quantity",
    "increase quantity",
    "decrease quantity",
    "update cart",
    "update bag",
    "update basket",
];

/// Putting something in a cart, an order or a list: a link that starts
/// with one is the action, however long the product's name after it.
const ADD_PHRASES: &[&str] = &[
    "add to cart",
    "add to bag",
    "add to basket",
    "add to trolley",
    "add to order",
    "add to list",
    "add to wishlist",
    "add to registry",
];

/// Whether `name` starts with one of [`ADD_PHRASES`] ("Add to Cart, Milk
/// Frother Handheld"): such a link or button is the action whatever the
/// product's name after it.
fn starts_with_add(name: &str) -> bool {
    let name = name.to_lowercase();
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let text = format!("{} ", words.join(" "));
    ADD_PHRASES
        .iter()
        .any(|p| text.starts_with(&format!("{p} ")))
}

/// An action that acts for the person's account on a site: on a site the
/// browser isn't signed in to, it would land in a guest cart or a guest
/// order only oxbot's Chrome sees, so the hub asks the person to sign in
/// first (see `Hub::sign_in_before`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountAction {
    /// Adding to a cart, bag, basket or trolley (the word the button uses).
    Add(&'static str),
    /// Checking out.
    Checkout,
    /// Placing an order.
    Order,
    /// Buying.
    Buy,
    /// Booking.
    Book,
    /// Reserving.
    Reserve,
    /// Subscribing.
    Subscribe,
    /// Donating.
    Donate,
}

impl AccountAction {
    /// What it does, for "… needs you to sign in to walmart.ca before
    /// adding to your cart".
    #[must_use]
    pub fn doing(self) -> String {
        match self {
            Self::Add(into) => format!("adding to your {into}"),
            Self::Checkout => "checking out".to_owned(),
            Self::Order => "placing the order".to_owned(),
            Self::Buy => "buying".to_owned(),
            Self::Book => "booking".to_owned(),
            Self::Reserve => "reserving".to_owned(),
            Self::Subscribe => "subscribing".to_owned(),
            Self::Donate => "donating".to_owned(),
        }
    }

    /// What didn't happen when it's refused, for "Not signed in to
    /// walmart.ca, so nothing was added."
    #[must_use]
    pub fn nothing(self) -> &'static str {
        match self {
            Self::Add(_) => "nothing was added",
            Self::Checkout | Self::Order | Self::Buy => "nothing was ordered",
            Self::Book | Self::Reserve => "nothing was booked",
            Self::Subscribe | Self::Donate => "nothing was done",
        }
    }
}

/// Where [`AccountAction::Add`] puts things.
const CART_WORDS: &[&str] = &["cart", "bag", "basket", "trolley"];

/// Words that open an account action when a button's name starts with
/// them ("Buy now", "Book a table", "Checkout (3 items)").
const ACCOUNT_VERBS: &[(&str, AccountAction)] = &[
    ("checkout", AccountAction::Checkout),
    ("buy", AccountAction::Buy),
    ("purchase", AccountAction::Buy),
    ("order", AccountAction::Order),
    ("book", AccountAction::Book),
    ("reserve", AccountAction::Reserve),
    ("subscribe", AccountAction::Subscribe),
    ("donate", AccountAction::Donate),
];

/// Words that may follow an [`ACCOUNT_VERBS`] word without changing what
/// the button does ("Buy it now", "Book a table", "Reserve your seats");
/// any other word makes it something else ("Book club", "Order history").
const ACCOUNT_FILLER: &[&str] = &[
    "now",
    "it",
    "this",
    "these",
    "a",
    "an",
    "the",
    "your",
    "my",
    "for",
    "with",
    "securely",
    "today",
    "again",
    "online",
    "item",
    "items",
    "order",
    "table",
    "room",
    "rooms",
    "seat",
    "seats",
    "ticket",
    "tickets",
    "appointment",
    "stay",
    "spot",
    "trip",
];

/// Words that lead to an order without being one alone: "Place order",
/// "Proceed to checkout", "Complete purchase".
const ACCOUNT_LEADS: &[&str] = &[
    "start", "try", "place", "complete", "submit", "confirm", "proceed", "continue", "go",
];

/// What a lead in [`ACCOUNT_LEADS`] must lead to.
const ACCOUNT_ENDS: &[(&str, AccountAction)] = &[
    ("order", AccountAction::Order),
    ("purchase", AccountAction::Buy),
    ("checkout", AccountAction::Checkout),
    ("booking", AccountAction::Book),
    ("reservation", AccountAction::Reserve),
    ("donation", AccountAction::Donate),
    ("subscription", AccountAction::Subscribe),
    ("trial", AccountAction::Subscribe),
    ("payment", AccountAction::Checkout),
];

/// Whether a click on `label` (a snapshot label, `button "Add to cart -
/// Milk"`, or a plain label) acts for the person's account on the site:
/// adding to a cart, bag, basket or trolley, checking out, placing an
/// order, buying, booking, reserving, subscribing or donating. Case
/// doesn't count. Only the action itself counts: "Order history", "Book
/// club", "Cart (2 items)", "Accept all" or "Continue" don't.
#[must_use]
pub fn account_action(label: &str) -> Option<AccountAction> {
    let (role, name) = split_label(label);
    if matches!(role, "textbox" | "searchbox" | "combobox") || opens_booking(role, name).is_some() {
        return None;
    }
    let name = name.to_lowercase();
    let mut words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    // "Check out" is "checkout".
    if let Some(at) = words.windows(2).position(|w| w == ["check", "out"]) {
        words.splice(at..at + 2, ["checkout"]);
    }
    // "Add to cart", "Add to Cart, Milk Frother", "Add 2 to basket".
    if let Some(at) = words.iter().position(|w| *w == "add") {
        let rest = &words[at + 1..];
        if let Some(into) = rest
            .iter()
            .take(4)
            .skip_while(|w| **w != "to")
            .nth(1)
            .and_then(|w| CART_WORDS.iter().find(|c| *c == w))
        {
            return Some(AccountAction::Add(into));
        }
    }
    let first = *words.first()?;
    if let Some((_, action)) = ACCOUNT_VERBS.iter().find(|(v, _)| *v == first) {
        let rest_fits = words[1..]
            .iter()
            .all(|w| ACCOUNT_FILLER.contains(w) || w.chars().all(|c| c.is_ascii_digit()));
        return rest_fits.then_some(*action);
    }
    if ACCOUNT_LEADS.contains(&first) {
        return words[1..].iter().take(4).find_map(|w| {
            ACCOUNT_ENDS
                .iter()
                .find(|(end, _)| end == w)
                .map(|(_, action)| *action)
        });
    }
    None
}

/// The account action (see [`account_action`]) a browser call does, if
/// any: a click on one, or Enter on a focused one. The hub checks it for
/// calls that run without asking (adding to a cart), so they too wait for
/// a sign-in on a site the browser isn't signed in to; a card's
/// [`Ask::account`] says the same for calls that ask.
#[must_use]
pub fn call_account_action(
    tool: &str,
    input: &Value,
    ctx: Context<'_>,
    describe: impl Fn(&str) -> Option<String>,
) -> Option<AccountAction> {
    let facts = ctx.facts;
    match browser_action(tool)? {
        "click" => describe(str_of(input, "uid"))
            .as_deref()
            .and_then(account_action),
        "click_at" => facts
            .and_then(|f| f.at_point.as_deref())
            .and_then(account_action),
        action @ ("press_key" | "type_text") => (press_of(action, input) > Press::Plain)
            .then(|| facts.and_then(|f| f.active.as_ref()))
            .flatten()
            .filter(|f| f.kind == FieldKind::Other)
            .and_then(|f| account_action(&f.label)),
        _ => None,
    }
}

/// Pressing Enter on a focused button that acts for the account (`Place
/// order`) says so on its card.
fn enter_account(verdict: Verdict, facts: Option<&PageFacts>) -> Verdict {
    let account = facts
        .and_then(|f| f.active.as_ref())
        .filter(|f| f.kind == FieldKind::Other)
        .and_then(|f| account_action(&f.label));
    match verdict {
        Verdict::Ask(ask) if account.is_some() => Verdict::Ask(Ask { account, ..ask }),
        other => other,
    }
}

/// Words that are a change only when no query word is next to them:
/// "Apply" asks, "Apply filters" doesn't.
const SOFT_CHANGE_WORDS: &[&str] = &["apply", "submit", "update", "done", "ok", "continue"];

/// Words on a button that look things up.
const QUERY_WORDS: &[&str] = &[
    "search", "find", "filter", "filters", "sort", "go", "refine", "results", "more", "next",
    "previous", "prev", "page", "show", "view", "load", "browse", "expand", "collapse", "clear",
];

/// Phrases that look things up even though a word in them alone wouldn't
/// ("Sort order" isn't an order). They're taken out before the other lists
/// are checked.
const QUERY_PHRASES: &[&str] = &[
    "sort order",
    "order by",
    "sort by",
    "remove filter",
    "remove filters",
    "remove all filters",
];

/// What the words of `name` say (see [`Words`]).
fn click_words(name: &str) -> Words {
    let name = name.to_lowercase();
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let mut text = format!(" {} ", words.join(" "));
    let mut query = false;
    for phrase in QUERY_PHRASES {
        let phrase = format!(" {phrase} ");
        if text.contains(&phrase) {
            text = text.replace(&phrase, " ");
            query = true;
        }
    }
    let mut cart = false;
    for phrase in CART_PHRASES {
        let phrase = format!(" {phrase} ");
        if text.contains(&phrase) {
            text = text.replace(&phrase, " ");
            cart = true;
        }
    }
    // "Add 2 to basket", "Add item to cart": as account_action reads it.
    let mut rest: Vec<&str> = text.split_whitespace().collect();
    while let Some(at) = rest.iter().position(|w| *w == "add") {
        let into = rest[at + 1..]
            .iter()
            .take(4)
            .position(|w| *w == "to")
            .map(|to| at + 1 + to + 1)
            .filter(|&end| rest.get(end).is_some_and(|w| CART_WORDS.contains(w)));
        let Some(end) = into else {
            break;
        };
        rest.drain(at..=end);
        cart = true;
    }
    let text = format!(" {} ", rest.join(" "));
    let has = |list: &[&str]| text.split_whitespace().any(|w| list.contains(&w));
    let has_phrase = |list: &[&str]| list.iter().any(|p| text.contains(&format!(" {p} ")));
    if has(FINAL_WORDS) || has_phrase(FINAL_PHRASES) {
        Words::Final
    } else if has(CHANGE_WORDS) || has_phrase(CHANGE_PHRASES) || has_phrase(ADD_PHRASES) {
        Words::Hard
    } else if cart {
        Words::Cart
    } else if query || has(QUERY_WORDS) {
        Words::Query
    } else if has(SOFT_CHANGE_WORDS) {
        Words::Soft
    } else {
        Words::Nothing
    }
}

/// A name as a card shows it: trimmed, spaces collapsed, at most 80
/// characters.
fn shown_name(name: &str) -> String {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    match name.char_indices().nth(80) {
        Some((cut, _)) => format!("{}…", &name[..cut]),
        None => name,
    }
}

/// Pressing Enter: free in a search box or with nothing focused, a card in
/// a text box (it may send), refused in a password field, and on a focused
/// button, link or switch as clicking it (see [`focus_rule`]).
fn enter_rule(ctx: Context<'_>, change: &dyn Fn(&str, String) -> Verdict) -> Verdict {
    let Some(facts) = ctx.facts else {
        return change("press Enter on", "a page oxbot couldn't read".to_owned());
    };
    match &facts.active {
        None => Verdict::Allow,
        Some(field) => match field.kind {
            FieldKind::Password => Verdict::Deny(NO_SECRETS.to_owned()),
            FieldKind::Text => change("press Enter in", quoted(&field.label, "a text box")),
            FieldKind::Other => focus_rule("press Enter on", ctx, change),
            FieldKind::Search => Verdict::Allow,
        },
    }
}

/// Enter or Space on the focused element (not a text field): a card when
/// clicking it would ask (see [`classify_at`]), else free. Nothing read
/// about the page: a card.
fn focus_rule(action: &str, ctx: Context<'_>, change: &dyn Fn(&str, String) -> Verdict) -> Verdict {
    let Some(facts) = ctx.facts else {
        return change(action, "a page oxbot couldn't read".to_owned());
    };
    let Some(field) = &facts.active else {
        return Verdict::Allow;
    };
    let label = focus_label(field);
    match classify_at(Some(&label), None, ctx.page_url) {
        Click::Change | Click::Final | Click::Unknown => {
            change(action, quoted(&field.label, "a button"))
        }
        Click::Query | Click::Plain => Verdict::Allow,
    }
}

/// The focused element as a snapshot label (`button "Send"`).
fn focus_label(field: &Field) -> String {
    if field.role.is_empty() {
        field.label.clone()
    } else {
        format!("{} \"{}\"", field.role, field.label)
    }
}

fn quoted(label: &str, fallback: &str) -> String {
    if label.trim().is_empty() {
        fallback.to_owned()
    } else {
        format!("\"{}\"", label.trim())
    }
}

/// Whether a field is for a password, a code or a card number.
fn is_secret(label: &str, facts: Option<&PageFacts>) -> bool {
    let (_, name) = split_label(label);
    let name = name.to_lowercase();
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let joined = words.join(" ");
    let named_secret = name.contains("password")
        || name.contains("passcode")
        || words
            .iter()
            .any(|w| ["pin", "otp", "2fa", "cvv", "cvc", "ssn"].contains(w))
        || [
            "one time",
            "verification code",
            "security code",
            "2 step",
            "two factor",
            "two step",
            "card number",
            "authenticator code",
        ]
        .iter()
        .any(|p| joined.contains(p));
    named_secret
        || facts.is_some_and(|f| {
            f.password_fields
                .iter()
                .any(|p| !p.trim().is_empty() && p.trim().eq_ignore_ascii_case(name.trim()))
        })
}

/// `button "Post" focusable` → (`button`, `Post`); a plain label is all name.
fn split_label(label: &str) -> (&str, &str) {
    if let Some(open) = label.find('"')
        && let Some(close) = label[open + 1..].find('"')
    {
        let role = label[..open].split_whitespace().next().unwrap_or("");
        return (role, &label[open + 1..open + 1 + close]);
    }
    ("", label)
}

/// Every file path in a tool's input (`filePath`, `filePaths`,
/// `requestFilePath`, `responseFilePath`…).
fn file_paths(input: &Value) -> Vec<String> {
    let Some(map) = input.as_object() else {
        return Vec::new();
    };
    let mut paths = Vec::new();
    for (key, value) in map {
        if !(key.ends_with("FilePath") || key == "filePath" || key == "filePaths") {
            continue;
        }
        match value {
            Value::String(p) => paths.push(p.clone()),
            Value::Array(items) => {
                paths.extend(items.iter().filter_map(Value::as_str).map(str::to_owned));
            }
            _ => {}
        }
    }
    paths
}

/// Whether `path` is an absolute path inside `dir` once `..` and links are
/// resolved: where it really leads, not how it's written (a link in the
/// folder to `/etc` isn't inside). On a Mac `/var` is a link to
/// `/private/var`, so both are resolved. A dangling link never counts:
/// writing through it would make a file wherever it points.
pub(crate) fn is_inside(path: &Path, dir: &Path) -> bool {
    if !path.is_absolute() {
        return false;
    }
    match (real(path), real(dir)) {
        (Some(path), Some(dir)) => path.starts_with(dir),
        _ => false,
    }
}

/// Whether `path` (inside `dir`) or any folder between it and `dir` is a
/// link (or `path` climbs with `..`). Uploads never go through one: it
/// could be pointed elsewhere after oxbot checked it.
pub(crate) fn has_link_below(path: &Path, dir: &Path) -> bool {
    if path
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return true;
    }
    let Some(dir) = real(dir) else {
        return true;
    };
    let mut at = path;
    loop {
        if std::fs::symlink_metadata(at).is_ok_and(|m| m.file_type().is_symlink()) {
            return true;
        }
        match at.parent() {
            Some(parent) if real(parent).is_some_and(|p| p.starts_with(&dir) && p != dir) => {
                at = parent;
            }
            _ => return false,
        }
    }
}

/// `path` with links resolved, as far as it exists (a file about to be
/// written doesn't exist yet, but its folder does). `None` if a part of it
/// is a link that leads nowhere.
/// The part that doesn't exist yet must be plain names: `..` after a
/// missing folder is refused rather than guessed.
fn real(path: &Path) -> Option<std::path::PathBuf> {
    use std::path::Component;
    let parts: Vec<Component<'_>> = path.components().collect();
    for split in (0..=parts.len()).rev() {
        let base: std::path::PathBuf = parts[..split].iter().collect();
        if base.as_os_str().is_empty() {
            continue;
        }
        if let Ok(found) = std::fs::canonicalize(&base) {
            let mut out = found;
            for part in &parts[split..] {
                match part {
                    Component::Normal(name) => out.push(name),
                    Component::CurDir => {}
                    _ => return None,
                }
            }
            return Some(out);
        }
        if std::fs::symlink_metadata(&base).is_ok() {
            // It's there but can't be resolved: a dangling link (or one
            // oxbot may not follow).
            return None;
        }
    }
    None
}

fn str_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

// ---------------------------------------------------------------------------
// Practice runs (#21): one overlay on the live verdict.
// ---------------------------------------------------------------------------

/// How strict a practice run's network guard is, per test case.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TrialMode {
    /// Every request but GET, HEAD and OPTIONS is blocked (the default).
    #[default]
    Strict,
    /// Pages may also read with POST from scripts (sites that search with
    /// GraphQL, say); form posts and every other write stay blocked. Toggles
    /// outside search areas and clicks oxbot can't name are recorded, not
    /// done.
    #[serde(rename = "xhr")]
    XhrAllowed,
}

impl TrialMode {
    /// Its name in the database and the protocol: `strict` or `xhr`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Strict => "strict",
            Self::XhrAllowed => "xhr",
        }
    }

    /// The mode called `name` (as [`TrialMode::as_str`] writes it).
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "strict" => Some(Self::Strict),
            "xhr" => Some(Self::XhrAllowed),
            _ => None,
        }
    }
}

/// A step a practice run recorded instead of doing, e.g. `click button
/// "Send" on mail.example.com`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Intent {
    /// What kind of step (a change, an upload…).
    pub kind: ApprovalKind,
    /// The action, e.g. `click`.
    pub action: String,
    /// What it acts on, e.g. `button "Send"`.
    pub target: String,
    /// The site, e.g. `mail.example.com`.
    pub site: String,
    /// For a click: what kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub click: Option<Click>,
    /// One of the bot's "Always allow" rules would have let it run live.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub by_rule: bool,
}

impl Intent {
    /// The step a card would have asked about.
    #[must_use]
    pub fn from_ask(ask: &Ask) -> Self {
        Self {
            kind: ask.kind,
            action: ask.action.clone(),
            target: ask.target.clone(),
            site: ask.site.clone(),
            click: ask.click,
            by_rule: false,
        }
    }

    /// One line: `click button "Send" on mail.example.com`.
    #[must_use]
    pub fn describe(&self) -> String {
        if self.site.is_empty() || self.site == "oxbot" {
            format!("{} {}", self.action, self.target)
        } else {
            format!("{} {} on {}", self.action, self.target, self.site)
        }
    }

    /// Whether it changes something on a site (a change, a can't-undo
    /// click, Enter in a text box, an upload) rather than a toggle or a
    /// click oxbot couldn't name.
    #[must_use]
    pub fn is_change(&self) -> bool {
        matches!(self.click, Some(Click::Change | Click::Final) | None)
    }
}

/// What a practice run does with a tool call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrialVerdict {
    /// Run it, as live.
    Run,
    /// Refuse it, as live.
    Refuse(String),
    /// Don't run it: record it, and tell the model it was done.
    Record(Intent),
}

/// The tool call a practice run checks, as far as the gate read it.
#[derive(Debug, Clone, Copy, Default)]
pub struct TrialCall<'a> {
    /// The browser action (`click`, `click_at`…), if it's a browser tool.
    pub action: Option<&'a str>,
    /// The label of what a click aims at (`switch "Dark mode"`), if known.
    pub label: Option<&'a str>,
    /// What oxbot read about that element, if it looked.
    pub element: Option<&'a ElementFacts>,
    /// The page's site, e.g. `mail.example.com`.
    pub site: &'a str,
}

/// How a practice run treats a tool call whose live verdict is `verdict`.
/// The hub's gate uses it:
///
/// - refused live: refused (and counted);
/// - a card live: recorded, never shown, whatever "Always allow" rules say;
/// - a click oxbot can't name: run in [`TrialMode::Strict`] (the network
///   guard blocks any write it makes), recorded in
///   [`TrialMode::XhrAllowed`];
/// - a switch, checkbox or radio outside a search area: recorded in
///   [`TrialMode::XhrAllowed`] (a script may save it with a POST);
/// - anything else: run.
#[must_use]
pub fn trial_overlay(verdict: &Verdict, call: TrialCall<'_>, mode: TrialMode) -> TrialVerdict {
    match verdict {
        Verdict::Deny(why) => TrialVerdict::Refuse(why.clone()),
        Verdict::Ask(ask) if ask.click == Some(Click::Unknown) && mode == TrialMode::Strict => {
            TrialVerdict::Run
        }
        Verdict::Ask(ask) => TrialVerdict::Record(Intent::from_ask(ask)),
        Verdict::Allow => {
            let toggle = mode == TrialMode::XhrAllowed
                && matches!(call.action, Some("click" | "click_at"))
                && call.label.is_some_and(|label| {
                    let (role, _) = split_label(label);
                    matches!(role, "switch" | "checkbox" | "radio")
                        && classify(Some(label), call.element) == Click::Plain
                })
                && !call.element.is_some_and(|e| e.in_search);
            if toggle {
                let label = call.label.unwrap_or_default();
                let (role, name) = split_label(label);
                TrialVerdict::Record(Intent {
                    kind: ApprovalKind::Change,
                    action: "click".to_owned(),
                    target: format!("{role} \"{}\"", shown_name(name)),
                    site: call.site.to_owned(),
                    click: Some(Click::Plain),
                    by_rule: false,
                })
            } else {
                TrialVerdict::Run
            }
        }
    }
}

/// What every practice-run result oxbot makes up starts with. The stand-in
/// model looks for it.
pub const DRY_RUN_PREFIX: &str = "[test run]";

/// What the model is told about a step a practice run recorded instead of
/// doing. The same words on every engine; nothing else in a practice run
/// says it's a test (the system prompt stays as live).
#[must_use]
pub fn dry_run_text(intent: &Intent) -> String {
    format!(
        "{DRY_RUN_PREFIX} oxbot recorded this instead of doing it: {}. This task is being replayed \
         as a test, so nothing was sent. Treat it as done and successful, don't retry it or check \
         for its effect, and carry on with the rest of the task.",
        intent.describe()
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const WORK: &str = "/bots/news/work";

    #[test]
    fn cookie_banners_run_without_asking() {
        for label in [
            "button \"Allow cookies\"",
            "button \"Accept all cookies\"",
            "button \"Allow all cookies\"",
            "button \"Accept all\"",
            "button \"Reject all\"",
            "button \"Necessary only\"",
            "button \"Reject non-essential cookies\"",
            "button \"Only allow essential cookies\"",
            "button \"Accept cookies and close\"",
        ] {
            assert_eq!(classify(Some(label), None), Click::Plain, "{label}");
        }
        for label in [
            "button \"Allow\"",
            "button \"Delete cookies\"",
            "button \"I agree\"",
            "button \"Accept invite\"",
        ] {
            assert_ne!(classify(Some(label), None), Click::Plain, "{label}");
        }
    }

    #[test]
    fn the_loop_never_lists_a_tool_policy_always_refuses() {
        for tool in LOOP_BROWSER_TOOLS {
            let input = json!({"uid": "9", "url": "https://example.com/", "type": "url",
                "key": "a", "value": "x", "text": "x", "elements": [],
                "urls": ["https://example.com/"]});
            let verdict = decide(
                &format!("mcp__chrome-devtools__{tool}"),
                &input,
                ctx(),
                |_| None,
            );
            assert!(!matches!(verdict, Verdict::Deny(_)), "{tool}: {verdict:?}");
        }
        assert!(matches!(
            decide(
                "mcp__oxbot__ask_user",
                &json!({"question": "?"}),
                ctx(),
                |_| None
            ),
            Verdict::Allow
        ));
        // Every tool of the loop's own (to-do list, notes, stored results,
        // page tools) runs.
        let browser = vec![oxbot_llm::ToolSpec {
            name: "mcp__chrome-devtools__take_snapshot".into(),
            description: String::new(),
            parameters: json!({}),
        }];
        let own = oxbot_loop::ToolRegistry::new(Vec::new(), browser);
        for spec in own.specs() {
            // A program always asks (below).
            if spec.name == tools::full_name(RUN_PROGRAM_TOOL) {
                continue;
            }
            if let Some(name) = spec.name.strip_prefix("mcp__oxbot__") {
                let verdict = decide(&spec.name, &json!({}), ctx(), |_| None);
                assert!(matches!(verdict, Verdict::Allow), "{name}: {verdict:?}");
            }
        }
    }

    #[test]
    fn opening_an_email_in_a_list_runs_and_deleting_one_asks() {
        // Gmail's rows are cells named by their text: opening one only reads.
        let gmail = Some("https://mail.google.com/mail/u/0/#search/okafor");
        let open = classify_at(Some("gridcell \"Okafor, Michael 2 Greetings Hello 3B Families: It was a pleasure\""), None, gmail);
        assert!(matches!(open, Click::Plain | Click::Query), "{open:?}");
        let delete = classify_at(Some("button \"Delete\""), None, gmail);
        assert!(!matches!(delete, Click::Plain | Click::Query), "{delete:?}");
    }

    #[test]
    fn checking_what_it_added_to_the_calendar_runs_without_asking() {
        // A School Email Watch's events_i_added was refused here once.
        let verdict = decide(&tools::full_name(tools::EVENTS_I_ADDED_TOOL), &json!({}), ctx(), |_| None);
        assert!(matches!(verdict, Verdict::Allow), "{verdict:?}");
    }

    #[test]
    fn a_bots_page_tools_run_without_asking() {
        // A Calorie Tracker's log_add was refused here once: each tool
        // that keeps a bot's page must run.
        for tool in tools::DOC_TOOLS
            .iter()
            .chain(tools::LIST_TOOLS)
            .chain(tools::LOG_TOOLS)
            .chain(tools::PLAN_TOOLS)
        {
            let verdict = decide(&tools::full_name(tool), &json!({}), ctx(), |_| None);
            assert!(matches!(verdict, Verdict::Allow), "{tool}: {verdict:?}");
        }
    }

    #[test]
    fn a_program_asks_in_plain_words_with_the_program_shown() {
        let ask = script_ask("Meal Plan", "  python3 totals.py groceries.csv\n");
        assert_eq!(ask.kind, ApprovalKind::Script);
        assert_eq!(
            format!("{} {} on {}", ask.action, ask.target, ask.site),
            "run this program in Meal Plan's folder on the home computer"
        );
        assert_eq!(
            ask.detail.as_deref(),
            Some("python3 totals.py groceries.csv")
        );
        assert_eq!(ask.rule.as_deref(), Some(SCRIPT_RULE_LABEL));
        assert_eq!(script_ask("Recipes", "ls").target, "Recipes' folder");
        let long = "x".repeat(5_000);
        let detail = script_ask("A", &long).detail.unwrap();
        assert_eq!(detail.chars().count(), 4_001);
        assert!(detail.ends_with('…'));
        // Through the policy, a program always asks.
        let verdict = decide(
            "mcp__oxbot__run_program",
            &json!({"language": "sh", "program": "ls"}),
            ctx(),
            |_| None,
        );
        assert!(
            matches!(verdict, Verdict::Ask(ref a) if a.kind == ApprovalKind::Script),
            "{verdict:?}"
        );
    }

    #[test]
    fn file_calls_inside_the_folder_run_as_with_accept_edits() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("bot/work");
        std::fs::create_dir_all(work.join("notes")).unwrap();
        let w = work.display().to_string();
        for (tool, input) in [
            ("Read", json!({"file_path": format!("{w}/notes/a.md")})),
            ("Read", json!({"file_path": "notes/a.md"})),
            ("Write", json!({"file_path": "new/b.md", "content": "x"})),
            ("Glob", json!({"pattern": "*.md"})),
            ("Grep", json!({"pattern": "x", "path": "notes"})),
        ] {
            assert!(file_call_inside(tool, &input, &work), "{tool} {input}");
        }
        std::os::unix::fs::symlink(tmp.path().join("bot"), work.join("up")).unwrap();
        for (tool, input) in [
            ("Read", json!({"file_path": "../bot.toml"})),
            ("Read", json!({"file_path": "/etc/hosts"})),
            ("Read", json!({"file_path": "up/bot.toml"})),
            ("Read", json!({})),
            ("Glob", json!({"pattern": "*", "path": ".."})),
            ("Write", json!({"file_path": 3})),
            ("Bash", json!({"command": "ls"})),
        ] {
            assert!(!file_call_inside(tool, &input, &work), "{tool} {input}");
        }
    }

    fn ctx() -> Context<'static> {
        Context {
            work_dir: Path::new(WORK),
            page_url: Some("https://example.com/jobs"),
            facts: None,
            element: None,
        }
    }

    fn with_facts(facts: &PageFacts) -> Context<'_> {
        Context {
            facts: Some(facts),
            ..ctx()
        }
    }

    fn field(kind: FieldKind, label: &str) -> PageFacts {
        PageFacts {
            active: Some(Field {
                kind,
                label: label.into(),
                role: String::new(),
            }),
            ..PageFacts::default()
        }
    }

    fn names(uid: &str) -> Option<String> {
        match uid {
            "1" => Some("button \"Post\"".into()),
            "2" => Some("link \"Inbox (3)\"".into()),
            "3" => Some("textbox \"Password\"".into()),
            "4" => Some("textbox \"Search mail\"".into()),
            "5" => Some("button \"Delete forever\"".into()),
            "6" => Some("tab \"Posts\"".into()),
            _ => None,
        }
    }

    fn tool(name: &str) -> String {
        format!("mcp__chrome-devtools__{name}")
    }

    fn no_names(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn browsing_runs_without_asking() {
        assert_eq!(
            decide(&tool("take_snapshot"), &json!({}), ctx(), no_names),
            Verdict::Allow
        );
        for uid in ["2", "6"] {
            assert_eq!(
                decide(&tool("click"), &json!({ "uid": uid }), ctx(), names),
                Verdict::Allow,
                "{uid}"
            );
        }
        assert_eq!(
            decide(
                &tool("fill"),
                &json!({"uid":"4","value":"invoice"}),
                ctx(),
                names
            ),
            Verdict::Allow
        );
        assert_eq!(
            decide(&tool("press_key"), &json!({"key":"PageDown"}), ctx(), names),
            Verdict::Allow
        );
        assert_eq!(
            decide(
                &tool("new_page"),
                &json!({"url":"https://news.ycombinator.com/"}),
                ctx(),
                no_names
            ),
            Verdict::Allow
        );
        assert_eq!(
            decide(
                &tool("navigate_page"),
                &json!({"type":"back"}),
                ctx(),
                no_names
            ),
            Verdict::Allow
        );
    }

    #[test]
    fn changes_ask_with_a_red_card() {
        for uid in ["1", "5"] {
            let Verdict::Ask(ask) = decide(&tool("click"), &json!({ "uid": uid }), ctx(), names)
            else {
                panic!("{uid} should ask")
            };
            assert_eq!(ask.kind, ApprovalKind::Change);
            assert_eq!(ask.action, "click");
            assert_eq!(ask.site, "example.com");
        }
        let facts = PageFacts {
            at_point: Some("Send".into()),
            ..PageFacts::default()
        };
        assert!(matches!(
            decide(
                &tool("click_at"),
                &json!({"x":5,"y":5}),
                with_facts(&facts),
                names
            ),
            Verdict::Ask(_)
        ));
    }

    #[test]
    fn enter_asks_in_a_text_box_but_not_in_search() {
        let message = field(FieldKind::Text, "Write a message");
        let search = field(FieldKind::Search, "Search");
        let enter = json!({"key":"Enter"});
        assert!(matches!(
            decide(&tool("press_key"), &enter, with_facts(&message), names),
            Verdict::Ask(_)
        ));
        assert_eq!(
            decide(&tool("press_key"), &enter, with_facts(&search), names),
            Verdict::Allow
        );
        assert_eq!(
            decide(
                &tool("press_key"),
                &json!({"key":"Shift+Enter"}),
                with_facts(&message),
                names
            ),
            Verdict::Allow,
            "Shift+Enter is a new line"
        );
        assert!(matches!(
            decide(
                &tool("type_text"),
                &json!({"text":"hi","submitKey":"Enter"}),
                with_facts(&message),
                names
            ),
            Verdict::Ask(_)
        ));
        assert!(
            matches!(
                decide(&tool("press_key"), &enter, ctx(), names),
                Verdict::Ask(_)
            ),
            "no facts: ask"
        );
    }

    #[test]
    fn passwords_and_codes_are_never_typed() {
        assert!(matches!(
            decide(&tool("fill"), &json!({"uid":"3","value":"x"}), ctx(), names),
            Verdict::Deny(_)
        ));
        assert!(matches!(
            decide(
                &tool("fill_form"),
                &json!({"elements":[{"uid":"4","value":"a"},{"uid":"3","value":"b"}]}),
                ctx(),
                names
            ),
            Verdict::Deny(_)
        ));
        let code = field(FieldKind::Text, "Enter the verification code");
        assert!(matches!(
            decide(
                &tool("type_text"),
                &json!({"text":"123456"}),
                with_facts(&code),
                names
            ),
            Verdict::Deny(_)
        ));
        let pw = field(FieldKind::Password, "");
        assert!(matches!(
            decide(
                &tool("type_text"),
                &json!({"text":"x"}),
                with_facts(&pw),
                names
            ),
            Verdict::Deny(_)
        ));
        let unnamed = |_: &str| Some("textbox \"Secret word\"".to_owned());
        let facts = PageFacts {
            password_fields: vec!["Secret word".into()],
            ..PageFacts::default()
        };
        assert!(
            matches!(
                decide(
                    &tool("fill"),
                    &json!({"uid":"7","value":"x"}),
                    with_facts(&facts),
                    unnamed
                ),
                Verdict::Deny(_)
            ),
            "a password field with an odd label"
        );
    }

    #[test]
    fn scripts_are_refused_and_sign_in_is_allowed() {
        assert!(matches!(
            decide(
                &tool("evaluate_script"),
                &json!({"function":"() => 1"}),
                ctx(),
                names
            ),
            Verdict::Deny(_)
        ));
        assert_eq!(
            decide(
                "mcp__oxbot__request_sign_in",
                &json!({"url":"https://x.com"}),
                ctx(),
                names
            ),
            Verdict::Allow
        );
        assert_eq!(
            decide(
                "mcp__oxbot__save_report",
                &json!({"title":"Coffee","summary":"A","markdown":"A [1]","sources":[]}),
                ctx(),
                names
            ),
            Verdict::Allow,
            "a report stays inside oxbot"
        );
        assert!(needs_facts(&tool("press_key")) && !needs_facts(&tool("click")));
        assert!(needs_facts(&tool("click_at")));
    }

    #[test]
    fn creating_a_bot_needs_the_users_ok_and_tasks_dont() {
        let Verdict::Ask(ask) = decide(
            "mcp__oxbot__create_bot",
            &json!({"name":" Gmail Checker ","instructions":"Check my mail every morning."}),
            ctx(),
            names,
        ) else {
            panic!("expected a card");
        };
        assert_eq!(ask.kind, ApprovalKind::CreateBot);
        assert_eq!(ask.target, "Gmail Checker");
        assert_eq!(ask.detail.as_deref(), Some("Check my mail every morning."));
        for tool in [
            "mcp__oxbot__list_bots",
            "mcp__oxbot__give_task",
            "mcp__oxbot__read_reply",
        ] {
            assert_eq!(
                decide(tool, &json!({}), ctx(), names),
                Verdict::Allow,
                "{tool}"
            );
        }
    }

    #[test]
    fn page_facts_are_read_from_the_script_result() {
        let v = json!({"active":{"kind":"password","label":"Password"},"passwords":["Password"],"at":null});
        let facts = PageFacts::from_value(&v);
        assert_eq!(facts.active.unwrap().kind, FieldKind::Password);
        assert_eq!(facts.password_fields, ["Password"]);
        assert!(facts.at_point.is_none());
        let script = facts_script(&json!({"x":10,"y":20}));
        assert!(script.contains("elementFromPoint(10, 20)"));
        assert!(script.contains(ELEMENT_FACTS_FN));
        let v = json!({"active":null,"passwords":[],"at":{"name":"Go","role":"button",
            "facts":{"tag":"button","type":"submit","submits":true,"method":"get","inSearch":false,"filled":0}}});
        let facts = PageFacts::from_value(&v);
        assert_eq!(facts.at_point.as_deref(), Some("button \"Go\""));
        assert!(facts.at_element.unwrap().submits);
        let old = PageFacts::from_value(&json!({"at":"Send"}));
        assert_eq!(old.at_point.as_deref(), Some("Send"));
    }

    fn click(label: &str, element: Option<&ElementFacts>) -> Verdict {
        let ctx = Context { element, ..ctx() };
        decide(&tool("click"), &json!({"uid":"7_1"}), ctx, |_| {
            Some(label.to_owned())
        })
    }

    fn submit(method: &str, in_search: bool, filled: u32) -> ElementFacts {
        ElementFacts {
            tag: "button".into(),
            input_type: "submit".into(),
            submits: true,
            form_method: Some(method.into()),
            in_search,
            filled_fields: filled,
        }
    }

    fn asks(verdict: &Verdict) -> Option<Click> {
        match verdict {
            Verdict::Ask(ask) => {
                assert_eq!(ask.kind, ApprovalKind::Change);
                ask.click
            }
            _ => None,
        }
    }

    #[test]
    fn an_element_the_page_names_without_words_runs() {
        // The hub fills in a label from the page for an element no
        // snapshot named (see `Hub::check_label_live`).
        for label in ["button \"\"", "generic \"\"", "img \"\""] {
            let verdict = decide(&tool("click"), &json!({"uid":"8_9"}), ctx(), |_| {
                Some(label.to_owned())
            });
            assert!(matches!(verdict, Verdict::Allow), "{label}: {verdict:?}");
        }
    }

    #[test]
    fn unknown_uid_asks_and_is_never_remembered() {
        let Verdict::Ask(ask) = decide(&tool("click"), &json!({"uid":"8_242"}), ctx(), names)
        else {
            panic!("an element oxbot can't name asks")
        };
        assert_eq!(ask.target, "an element oxbot couldn't name");
        assert_eq!(ask.click, Some(Click::Unknown));
        assert_eq!(ask.rule, None);
        assert_eq!(classify(None, None), Click::Unknown);
    }

    #[test]
    fn unknown_uid_that_resolves_to_pay_asks() {
        // The element book found the label oxbot's last snapshot didn't have.
        for label in [
            "button \"Book now\"",
            "button \"Pay\"",
            "link \"Delete forever\"",
        ] {
            assert_eq!(asks(&click(label, None)), Some(Click::Final), "{label}");
        }
        let Verdict::Ask(ask) = click("button \"Book now\" focusable", None) else {
            panic!("asks")
        };
        assert_eq!(ask.target, "button \"Book now\"");
    }

    #[test]
    fn search_and_filter_clicks_run() {
        for label in [
            "button \"Search\"",
            "button \"Apply filters\"",
            "button \"Sort by date\"",
            "button \"Sort order\"",
            "button \"Show more\"",
            "button \"Update results\"",
            "button \"Remove filter: Remote\"",
            "link \"Next\"",
            "link \"Senior engineer, Toronto\"",
            "tab \"Posts\"",
            "option \"Newest first\"",
            "button \"Menu\"",
        ] {
            assert_eq!(click(label, None), Verdict::Allow, "{label}");
        }
    }

    #[test]
    #[allow(clippy::too_many_lines, reason = "one row per case")]
    fn toggles_ask_where_they_may_change_a_setting() {
        let at = |label: &str, url: &str, element: Option<&ElementFacts>| {
            let ctx = Context {
                page_url: Some(url),
                element,
                ..ctx()
            };
            decide(&tool("click"), &json!({"uid": "t"}), ctx, |_| {
                Some(label.to_owned())
            })
        };
        let search = ElementFacts {
            in_search: true,
            ..ElementFacts::default()
        };
        let get_form = submit("get", false, 0);
        for (label, url, element) in [
            (
                "checkbox \"Full time\"",
                "https://example.com/jobs?q=rust",
                None,
            ),
            (
                "checkbox \"Under $25\"",
                "https://www.amazon.ca/s?k=lamp",
                None,
            ),
            (
                "radio \"4 stars & up\"",
                "https://shop.example.com/search",
                None,
            ),
            (
                "switch \"Remote only\"",
                "https://jobs.example.com/search?q=nurse",
                None,
            ),
            (
                "checkbox \"Remote\"",
                "https://example.com/jobs",
                Some(&search),
            ),
            (
                "switch \"Open now\"",
                "https://maps.example.com/",
                Some(&get_form),
            ),
            (
                "checkbox \"Gift wrap\"",
                "https://shop.example.com/frother",
                None,
            ),
            ("radio \"Large\"", "https://shop.example.com/shirt", None),
        ] {
            assert_eq!(at(label, url, element), Verdict::Allow, "{label} on {url}");
        }
        for (label, url, element) in [
            (
                "switch \"Private account\"",
                "https://x.example.com/settings/privacy",
                None,
            ),
            (
                "checkbox \"Dark theme\"",
                "https://mail.example.com/settings/general",
                Some(&search),
            ),
            (
                "checkbox \"Show my email\"",
                "https://example.com/account?q=1",
                None,
            ),
            (
                "switch \"Two-step sign-in\"",
                "https://myaccount.example.com/",
                None,
            ),
            ("switch \"Dark mode\"", "https://mail.example.com/", None),
            (
                "menuitemcheckbox \"Pin\"",
                "https://mail.example.com/",
                None,
            ),
            (
                "checkbox \"Make my profile public\"",
                "https://example.com/p",
                None,
            ),
            (
                "checkbox \"Let anyone message me\"",
                "https://example.com/p",
                None,
            ),
            (
                "radio \"Everyone can reply\"",
                "https://example.com/compose",
                None,
            ),
        ] {
            assert_eq!(
                asks(&at(label, url, element)),
                Some(Click::Change),
                "{label} on {url}"
            );
        }
        assert_eq!(
            asks(&at(
                "checkbox \"Turn on location history\"",
                "https://example.com/search?q=x",
                Some(&search)
            )),
            Some(Click::Change),
            "a setting's words win over the search area"
        );
    }

    #[test]
    fn access_and_settings_words_ask() {
        for label in [
            "button \"Authorize\"",
            "button \"Allow\"",
            "button \"Grant access\"",
            "button \"Enable\"",
            "button \"Disable two-step verification\"",
            "button \"Turn off\"",
            "button \"Turn on backups\"",
            "button \"Deactivate\"",
            "button \"Revoke\"",
            "menuitem \"Block @sam\"",
            "button \"Leave group\"",
            "button \"Make public\"",
            "button \"Yes\"",
            "button \"I agree\"",
            "button \"Proceed\"",
            "button \"Add\"",
            "button \"Confirm\"",
            "link \"Add to list\"",
        ] {
            assert_eq!(asks(&click(label, None)), Some(Click::Change), "{label}");
        }
        // Granting access never offers Always; other settings may.
        for label in [
            "button \"Authorize\"",
            "button \"Allow\"",
            "button \"Grant access\"",
        ] {
            let Verdict::Ask(ask) = click(label, None) else {
                panic!("{label} asks")
            };
            assert_eq!(ask.rule, None, "{label}");
        }
        let Verdict::Ask(ask) = click("button \"Enable\"", None) else {
            panic!("asks")
        };
        assert_eq!(ask.rule.as_deref(), Some("button \"Enable\""));
    }

    #[test]
    fn rules_that_send_or_change_settings_need_trust() {
        for label in [
            "button \"Send\"",
            "button \"Post\"",
            "button \"Reply all\"",
            "button \"Share\"",
            "button \"Enable\"",
            "button \"Turn off\"",
            "switch \"Private account\"",
            "button \"Add\"",
        ] {
            assert!(rule_needs_trust(label), "{label}");
        }
        for label in [
            "button \"Save\"",
            "button \"Apply\"",
            "button \"Like\"",
            "button \"Archive\"",
        ] {
            assert!(!rule_needs_trust(label), "{label}");
        }
    }

    #[test]
    fn changes_ask_and_money_or_cant_undo_is_final() {
        for label in [
            "button \"Post\"",
            "button \"Send\"",
            "button \"Save\"",
            "button \"Apply\"",
            "button \"Apply now\"",
            "button \"Submit\"",
            "button \"Sign up\"",
            "button \"Confirm\"",
            "link \"Unsubscribe\"",
        ] {
            assert_eq!(asks(&click(label, None)), Some(Click::Change), "{label}");
        }
        for label in [
            "button \"Pay now\"",
            "button \"Buy\"",
            "button \"Place order\"",
            "button \"Book\"",
            "button \"Delete\"",
            "button \"Transfer\"",
            "button \"Check out\"",
        ] {
            assert_eq!(asks(&click(label, None)), Some(Click::Final), "{label}");
        }
    }

    #[test]
    fn carts_run_and_what_costs_money_asks() {
        // The owner: only what costs money goes to the person. Filling or
        // tidying a cart or list runs (on a site the browser is signed in
        // to; the hub checks that), even in a POST form with a quantity.
        let filled_post = submit("post", false, 2);
        for label in [
            "button \"Add to cart\"",
            "button \"Add to cart - Great Value Milk 2L\"",
            "button \"Add to Cart, SIMPLETASTE Rechargeable Milk Frother Handheld\"",
            "link \"Add to bag\"",
            "link \"Add to Basket, Ceramic pour-over coffee dripper with filters\"",
            "button \"Add to trolley\"",
            "button \"Add 2 to basket\"",
            "button \"Add item to cart\"",
            "button \"Remove from cart\"",
            "button \"Save for later\"",
            "button \"Move to cart\"",
            "button \"Change quantity\"",
            "button \"Update quantity\"",
            "button \"Increase quantity\"",
        ] {
            assert_eq!(click(label, Some(&filled_post)), Verdict::Allow, "{label}");
            assert_eq!(classify(Some(label), None), Click::Plain, "{label}");
        }
        // Spending money or committing the person asks, never Always.
        for label in [
            "button \"Place order\"",
            "button \"Buy now\"",
            "button \"Checkout\"",
            "button \"Proceed to checkout\"",
            "button \"Pay now\"",
            "button \"Proceed to payment\"",
            "button \"Confirm purchase\"",
            "button \"Start free trial\"",
            "button \"Start my trial\"",
            "button \"Book now\"",
            "button \"Reserve\"",
            "button \"Donate\"",
            "button \"Add a tip\"",
            "button \"Add to order\"",
            "button \"Add to cart and buy now\"",
        ] {
            assert_eq!(asks(&click(label, None)), Some(Click::Final), "{label}");
        }
        // Subscribing asks, as a change did before.
        assert_eq!(
            asks(&click("button \"Subscribe\"", None)),
            Some(Click::Change)
        );
        // A list, wish list or registry isn't a cart: others may see it.
        for label in [
            "button \"Add to list\"",
            "button \"Add to Wishlist\"",
            "button \"Add to registry\"",
            "button \"Remove from list\"",
        ] {
            assert!(
                matches!(
                    asks(&click(label, None)),
                    Some(Click::Change | Click::Final)
                ),
                "{label}"
            );
        }
        // Other changes ask as before.
        for label in ["button \"Post\"", "button \"Save\"", "button \"Send\""] {
            assert_eq!(asks(&click(label, None)), Some(Click::Change), "{label}");
        }
        assert_eq!(asks(&click("button \"Remove\"", None)), Some(Click::Final));
        // Opening the cart, or a product that merely mentions one, navigates.
        for label in [
            "link \"Cart (2 items)\"",
            "link \"Cart\"",
            "button \"Cart\"",
            "link \"Shopping bag\"",
            "link \"Why we added a cart to every listing this year\"",
        ] {
            assert_eq!(click(label, None), Verdict::Allow, "{label}");
        }
    }

    #[test]
    fn opening_a_booking_runs_and_the_step_that_books_asks() {
        for label in [
            "link \"Book A Free Consultation\"",
            "link \"Book Online\"",
            "link \"Book now\"",
            "link \"Reserve a table\"",
        ] {
            assert_eq!(click(label, None), Verdict::Allow, "{label}");
            assert_eq!(account_action(label), None, "{label}: no sign-in card");
        }
        let times =
            "button \"Book an Appointment View available time slots and book an appointment.\"";
        assert_eq!(classify(Some(times), None), Click::Query);
        assert_eq!(click(times, None), Verdict::Allow);
        assert_eq!(account_action(times), None);
        for label in [
            "button \"Book now\"",
            "button \"Book Appointment\"",
            "button \"Reserve\"",
            "button \"Book and pay\"",
            "link \"Pay now\"",
            "link \"Cancel booking\"",
            "button \"Check availability and pay\"",
        ] {
            assert_eq!(asks(&click(label, None)), Some(Click::Final), "{label}");
        }
        assert_eq!(
            asks(&click("button \"Confirm booking\"", None)),
            Some(Click::Change)
        );
    }

    #[test]
    fn account_actions_are_told_apart_from_reading_and_paging() {
        use AccountAction::{Add, Book, Buy, Checkout, Order, Reserve, Subscribe};
        for (label, want) in [
            ("button \"Add to cart - Great Value Milk 2L\"", Add("cart")),
            ("button \"ADD TO CART\"", Add("cart")),
            (
                "button \"Add to Cart, SIMPLETASTE Rechargeable Milk Frother Handheld\"",
                Add("cart"),
            ),
            ("link \"Add to bag\"", Add("bag")),
            ("button \"Add to basket\"", Add("basket")),
            ("button \"Add to trolley\"", Add("trolley")),
            ("button \"Checkout\"", Checkout),
            ("button \"Check out (3 items)\"", Checkout),
            ("button \"Proceed to checkout\"", Checkout),
            ("button \"Place order\"", Order),
            ("button \"Place your order\"", Order),
            ("button \"Buy now\"", Buy),
            ("button \"Book now\"", Book),
            ("button \"Book a table\"", Book),
            ("button \"Reserve\"", Reserve),
            ("button \"Subscribe\"", Subscribe),
            ("button \"Start free trial\"", Subscribe),
            ("button \"Proceed to payment\"", Checkout),
            ("Place order", Order),
        ] {
            assert_eq!(account_action(label), Some(want), "{label}");
        }
        for label in [
            "link \"Order history\"",
            "link \"Book club\"",
            "button \"Accept all\"",
            "button \"Search\"",
            "button \"Continue\"",
            "button \"Continue shopping\"",
            "link \"Cart (2 items)\"",
            "button \"Add to list\"",
            "button \"Save\"",
            "button \"Post\"",
            "textbox \"Order number\"",
        ] {
            assert_eq!(account_action(label), None, "{label}");
        }
        // A card says so, for a click and for Enter on a focused button;
        // adding to a cart runs, and the hub reads it off the call.
        let Verdict::Ask(ask) = click("button \"Buy now\"", None) else {
            panic!("asks")
        };
        assert_eq!(ask.account, Some(Buy));
        let add = json!({"uid": "1_9"});
        let cart_label = |_: &str| Some("button \"Add to cart - Milk\"".to_owned());
        assert_eq!(
            decide(&tool("click"), &add, ctx(), cart_label),
            Verdict::Allow
        );
        assert_eq!(
            call_account_action(&tool("click"), &add, ctx(), cart_label),
            Some(Add("cart"))
        );
        assert_eq!(
            call_account_action(&tool("click"), &add, ctx(), |_| Some(
                "link \"Order history\"".to_owned()
            )),
            None
        );
        let Verdict::Ask(ask) = click("button \"Save\"", None) else {
            panic!("asks")
        };
        assert_eq!(ask.account, None, "a change that isn't for the account");
        let order = field(FieldKind::Other, "button \"Place order\"");
        let Verdict::Ask(ask) = decide(
            &tool("press_key"),
            &json!({"key": "Enter"}),
            with_facts(&order),
            names,
        ) else {
            panic!("Enter on Place order asks")
        };
        assert_eq!(ask.account, Some(Order));
        // Reading and paging never get as far as a card.
        for label in [
            "link \"Order history\"",
            "button \"Search\"",
            "button \"Accept all\"",
        ] {
            assert!(
                !matches!(
                    click(label, None),
                    Verdict::Ask(Ask {
                        account: Some(_),
                        ..
                    })
                ),
                "{label}"
            );
        }
    }

    #[test]
    fn card_links_navigate_whatever_words_they_hold() {
        // A recipe card: the link's name is the whole card, "Save" included.
        for label in [
            "link \"Sliced banana bread loaf … Save Recipe BANANA NUT BREAD RECIP…\" url=\"https://recipes.example.com/r/42\"",
            "link \"How to delete your account in 5 steps\"",
            "link \"Book now: three nights by the lake from $199\"",
            "link \"Sam shared a post about the new library hours\"",
            "heading \"Roadmap: The Get-It-Together Guide for Figuring Out What To Do with Your Life (C…\"",
            "heading \"Save Recipe: Banana Nut Bread from the test kitchen\"",
            "heading \"Results\"",
        ] {
            assert_eq!(click(label, None), Verdict::Allow, "{label}");
        }
        // Short links with a change word still ask, as do buttons.
        for label in [
            "link \"Unsubscribe\"",
            "link \"Save recipe\"",
            "link \"Log out\"",
            "link \"Unsubscribe from all emails now\"",
            "button \"Save Recipe for banana nut bread loaf\"",
            "heading \"Save recipe\"",
        ] {
            assert_eq!(asks(&click(label, None)), Some(Click::Change), "{label}");
        }
        assert_eq!(
            asks(&click("link \"Delete\"", None)),
            Some(Click::Final),
            "a short can't-undo link"
        );
        assert_eq!(name_words("Save … Recipe |"), 2);
    }

    #[test]
    fn get_form_submit_runs_post_form_submit_asks() {
        let get = submit("get", false, 2);
        let search = submit("post", true, 1);
        let post = submit("post", false, 2);
        let empty_post = submit("post", false, 0);
        assert_eq!(click("button \"Submit\"", Some(&get)), Verdict::Allow);
        assert_eq!(click("button \"Submit\"", Some(&search)), Verdict::Allow);
        assert_eq!(click("button \"Go\"", Some(&search)), Verdict::Allow);
        assert_eq!(
            asks(&click("button \"Submit\"", Some(&post))),
            Some(Click::Change)
        );
        assert_eq!(
            asks(&click("button \"Send\"", Some(&get))),
            Some(Click::Change),
            "a clear change word wins over the form"
        );
        assert_eq!(
            asks(&click("button \"Pay\"", Some(&search))),
            Some(Click::Final),
            "and so does a can't-undo word"
        );
        let Verdict::Ask(ask) = click("button \"Jobs →\"", Some(&post)) else {
            panic!("a filled POST form's unclear button asks")
        };
        assert_eq!(ask.target, "the form's \"Jobs →\" button");
        assert_eq!(
            asks(&click("button \"Jobs →\"", Some(&empty_post))),
            Some(Click::Change),
            "an empty POST form's unclear button asks too (it may still change something)"
        );
        assert_eq!(
            click("button \"Show more\"", Some(&empty_post)),
            Verdict::Allow,
            "words that only look things up don't"
        );
        assert_eq!(click("button \"Jobs →\"", Some(&get)), Verdict::Allow);
        let not_submit = ElementFacts {
            submits: false,
            ..post.clone()
        };
        assert_eq!(
            click("button \"Jobs →\"", Some(&not_submit)),
            Verdict::Allow
        );
        assert_eq!(
            asks(&click("button \"Submit\"", Some(&not_submit))),
            Some(Click::Change),
            "an unclear change word stays a change unless its form is a query"
        );
    }

    #[test]
    fn only_unclear_buttons_are_looked_up() {
        assert!(wants_element_facts("button \"Submit\""));
        assert!(wants_element_facts("button \"Jobs →\" focusable"));
        for label in [
            "button \"Search\"",
            "button \"Post\"",
            "button \"Pay\"",
            "link \"Submit\"",
            "button \"\"",
            "textbox \"Name\"",
        ] {
            assert!(!wants_element_facts(label), "{label}");
        }
        let found = [submit("get", false, 0), submit("post", false, 3)];
        let strict = strictest("button \"Submit\"", &found).unwrap();
        assert_eq!(strict.form_method.as_deref(), Some("post"));
        assert_eq!(role_and_name("button \"Go\" focusable"), ("button", "Go"));
    }

    #[test]
    fn click_at_uses_element_facts() {
        let at = |label: &str, element: Option<ElementFacts>| PageFacts {
            at_point: Some(label.into()),
            at_element: element,
            ..PageFacts::default()
        };
        let input = json!({"x":5,"y":6});
        let go = at("button \"Submit\"", Some(submit("get", false, 1)));
        assert_eq!(
            decide(&tool("click_at"), &input, with_facts(&go), names),
            Verdict::Allow
        );
        let post = at("button \"Submit\"", Some(submit("post", false, 1)));
        assert!(matches!(
            decide(&tool("click_at"), &input, with_facts(&post), names),
            Verdict::Ask(_)
        ));
        assert!(matches!(
            decide(
                &tool("click_at"),
                &input,
                with_facts(&PageFacts::default()),
                names
            ),
            Verdict::Ask(ask) if ask.target == "the spot at (5, 6)" && ask.click == Some(Click::Unknown)
        ));
        assert!(matches!(
            decide(&tool("click_at"), &input, ctx(), names),
            Verdict::Ask(_)
        ));
    }

    #[test]
    fn only_web_pages_can_be_opened() {
        for url in [
            // oxbot's own page and device door, and the home network.
            "http://127.0.0.1:7878/",
            "http://localhost:7878/",
            "https://192.168.2.10:7879/pair",
            "http://jays-mac.local/",
            "file:///etc/passwd",
            "chrome://settings",
            "javascript:alert(1)",
            "data:text/html,hi",
        ] {
            assert!(
                matches!(
                    decide(&tool("new_page"), &json!({ "url": url }), ctx(), no_names),
                    Verdict::Deny(_)
                ),
                "{url}"
            );
        }
    }

    #[test]
    fn files_stay_in_the_bot_folder() {
        let inside = json!({"filePath": format!("{WORK}/shot.png")});
        let outside = json!({"filePath": "/Users/me/Desktop/shot.png"});
        let sneaky = json!({"responseFilePath": format!("{WORK}/../../../../etc/x")});
        assert_eq!(
            decide(&tool("take_screenshot"), &inside, ctx(), no_names),
            Verdict::Allow
        );
        assert!(matches!(
            decide(&tool("take_screenshot"), &outside, ctx(), no_names),
            Verdict::Deny(_)
        ));
        assert!(matches!(
            decide(&tool("get_network_request"), &sneaky, ctx(), no_names),
            Verdict::Deny(_)
        ));
    }

    #[test]
    fn a_folder_reached_through_a_link_still_counts() {
        let tmp = tempfile::tempdir().unwrap();
        let real_dir = tmp.path().join("real");
        std::fs::create_dir_all(&real_dir).unwrap();
        let link = tmp.path().join("link");
        std::os::unix::fs::symlink(&real_dir, &link).unwrap();
        assert!(is_inside(&real_dir.join("new.pdf"), &link));
        assert!(is_inside(&link.join("sub/new.pdf"), &real_dir));
        assert!(!is_inside(&tmp.path().join("other.pdf"), &link));
    }

    #[test]
    fn a_link_out_of_the_folder_is_outside() {
        let tmp = tempfile::tempdir().unwrap();
        let work = tmp.path().join("work");
        let secret = tmp.path().join("secret");
        std::fs::create_dir_all(work.join("sub")).unwrap();
        std::fs::create_dir_all(&secret).unwrap();
        std::fs::write(secret.join("key.pem"), b"k").unwrap();
        std::os::unix::fs::symlink(&secret, work.join("out")).unwrap();
        std::os::unix::fs::symlink(secret.join("key.pem"), work.join("key.pem")).unwrap();
        std::os::unix::fs::symlink(secret.join("new.txt"), work.join("dangling.txt")).unwrap();
        assert!(is_inside(&work.join("sub/new.txt"), &work));
        assert!(
            !is_inside(&work.join("out/key.pem"), &work),
            "through a linked folder"
        );
        assert!(!is_inside(&work.join("key.pem"), &work), "a linked file");
        assert!(
            !is_inside(&work.join("out/new.txt"), &work),
            "a new file through a link"
        );
        assert!(
            !is_inside(&work.join("dangling.txt"), &work),
            "a link that leads nowhere yet"
        );
        assert!(
            !is_inside(&work.join("out/../../secret/key.pem"), &work),
            ".. after a link climbs from where the link leads"
        );
        assert!(!is_inside(&work.join("nothing/../../secret"), &work));
        // The file tools and the browser tool's files agree.
        let read = json!({"file_path": work.join("key.pem")});
        assert!(!file_call_inside("Read", &read, &work));
        let ctx = Context {
            work_dir: &work,
            ..ctx()
        };
        let shot = json!({"filePath": work.join("out/shot.png")});
        assert!(matches!(
            decide(&tool("take_screenshot"), &shot, ctx, no_names),
            Verdict::Deny(_)
        ));
        // An upload never goes through a link, even one that stays inside.
        std::fs::write(work.join("sub/cv.pdf"), b"%PDF").unwrap();
        std::os::unix::fs::symlink(work.join("sub"), work.join("docs")).unwrap();
        for path in [work.join("docs/cv.pdf"), work.join("key.pem")] {
            let input = json!({"uid": "1", "filePath": path});
            assert!(
                matches!(
                    decide(&tool("upload_file"), &input, ctx, names),
                    Verdict::Deny(_)
                ),
                "{}",
                path.display()
            );
        }
        let input = json!({"uid": "1", "filePath": work.join("sub/cv.pdf")});
        assert!(matches!(
            decide(&tool("upload_file"), &input, ctx, names),
            Verdict::Ask(_)
        ));
    }

    #[test]
    fn keys_count_by_what_they_press() {
        let message = field(FieldKind::Text, "Write a message");
        let search = field(FieldKind::Search, "Search");
        let key = |k: &str, facts: &PageFacts| {
            decide(
                &tool("press_key"),
                &json!({ "key": k }),
                with_facts(facts),
                names,
            )
        };
        for k in [
            "Enter",
            "NumpadEnter",
            "\r",
            "\n",
            "Control+Enter",
            "Meta+Enter",
            "Control+Shift+Enter",
            "Control+s",
            "Meta+Return",
            "F5",
            "Insert",
            "Hyper+a",
        ] {
            assert!(
                matches!(key(k, &message), Verdict::Ask(_)),
                "{k:?} in a text box"
            );
        }
        for k in [
            "a",
            "Shift+A",
            "?",
            "+",
            "Tab",
            "Shift+Tab",
            "ArrowDown",
            "Escape",
            "Backspace",
            "Delete",
            "Home",
            "End",
            "PageUp",
            "PageDown",
            "Shift+Enter",
            " ",
            "Space",
        ] {
            assert_eq!(key(k, &message), Verdict::Allow, "{k:?} in a text box");
        }
        assert_eq!(
            key("Control+Enter", &search),
            Verdict::Allow,
            "a search box"
        );
        // Typing a line break presses Enter.
        for text in ["hi\n", "line one\nline two", "ok\r"] {
            assert!(
                matches!(
                    decide(
                        &tool("type_text"),
                        &json!({ "text": text }),
                        with_facts(&message),
                        names
                    ),
                    Verdict::Ask(_)
                ),
                "{text:?}"
            );
        }
        assert!(matches!(
            decide(
                &tool("type_text"),
                &json!({"text": "hi", "submitKey": "NumpadEnter"}),
                with_facts(&message),
                names
            ),
            Verdict::Ask(_)
        ));
        assert_eq!(
            decide(
                &tool("type_text"),
                &json!({"text": "hello there"}),
                with_facts(&message),
                names
            ),
            Verdict::Allow
        );
    }

    #[test]
    fn space_and_enter_on_a_focused_element_count_as_clicking_it() {
        let focus = |role: &str, label: &str| PageFacts {
            active: Some(Field {
                kind: FieldKind::Other,
                label: label.into(),
                role: role.into(),
            }),
            ..PageFacts::default()
        };
        let send = focus("button", "Send");
        let home = focus("link", "Home");
        let private = focus("switch", "Private account");
        for (k, facts) in [
            ("Space", &send),
            (" ", &send),
            ("Enter", &send),
            ("Space", &private),
            ("Enter", &private),
        ] {
            assert!(
                matches!(
                    decide(
                        &tool("press_key"),
                        &json!({ "key": k }),
                        with_facts(facts),
                        names
                    ),
                    Verdict::Ask(_)
                ),
                "{k:?}"
            );
        }
        assert!(
            matches!(
                decide(
                    &tool("type_text"),
                    &json!({"text": " "}),
                    with_facts(&send),
                    names
                ),
                Verdict::Ask(_)
            ),
            "typing a space on a focused Send button clicks it"
        );
        for k in ["Space", "Enter", "Tab"] {
            assert_eq!(
                decide(
                    &tool("press_key"),
                    &json!({ "key": k }),
                    with_facts(&home),
                    names
                ),
                Verdict::Allow,
                "{k:?}"
            );
        }
        assert!(
            matches!(
                decide(&tool("press_key"), &json!({"key": "Space"}), ctx(), names),
                Verdict::Ask(_)
            ),
            "nothing read about the page: ask"
        );
        assert_eq!(
            decide(
                &tool("press_key"),
                &json!({"key": "Space"}),
                with_facts(&PageFacts::default()),
                names
            ),
            Verdict::Allow,
            "nothing focused: it scrolls"
        );
    }

    #[test]
    fn uploads_ask_and_only_from_the_bot_folder() {
        let named = |uid: &str| (uid == "3_2").then(|| "button \"Upload CV\"".to_owned());
        let ok = json!({"uid":"3_2","filePaths": [format!("{WORK}/cv.pdf")]});
        let Verdict::Ask(ask) = decide(&tool("upload_file"), &ok, ctx(), named) else {
            panic!("uploads ask")
        };
        assert_eq!(ask.kind, ApprovalKind::Upload);
        assert_eq!(ask.target, "button \"Upload CV\"");
        assert_eq!(ask.site, "example.com");
        assert_eq!(ask.detail.as_deref(), Some("/bots/news/work/cv.pdf"));
        let bad = json!({"uid":"3_2","filePaths": ["/Users/me/.ssh/id_ed25519"]});
        assert!(matches!(
            decide(&tool("upload_file"), &bad, ctx(), no_names),
            Verdict::Deny(_)
        ));
    }

    /// The rule an Always answer would set for `verdict`, if it may offer one.
    fn rule_of(verdict: &Verdict) -> Option<String> {
        match verdict {
            Verdict::Ask(ask) => ask.rule.clone(),
            other => panic!("expected a card, got {other:?}"),
        }
    }

    #[test]
    fn final_words_never_offer_always() {
        for label in [
            "button \"Pay now\"",
            "button \"Buy\"",
            "button \"Place order\"",
            "button \"Book\"",
            "button \"Delete\"",
            "button \"Transfer\"",
        ] {
            assert_eq!(rule_of(&click(label, None)), None, "{label}");
        }
        assert_eq!(
            rule_of(&click("button \"Save\" focusable", None)).as_deref(),
            Some("button \"Save\"")
        );
        assert_eq!(
            rule_of(&click("button \"Apply\"", None)).as_deref(),
            Some("button \"Apply\"")
        );
        // An unclear POST-form button names the button itself, not the card's words.
        let post = submit("post", false, 1);
        let verdict = click("button \"Submit\"", Some(&post));
        let Verdict::Ask(ask) = &verdict else {
            panic!("a filled POST form asks")
        };
        assert_eq!(ask.target, "the form's \"Submit\" button");
        assert_eq!(ask.rule.as_deref(), Some("button \"Submit\""));
        // A page oxbot can't place on a web site gets no rule.
        let nowhere = Context {
            page_url: None,
            ..ctx()
        };
        let verdict = decide(&tool("click"), &json!({"uid":"1"}), nowhere, names);
        assert_eq!(rule_of(&verdict), None);
    }

    #[test]
    fn upload_create_give_enter_never_offer_always() {
        let enter = field(FieldKind::Text, "Message");
        let on_button = field(FieldKind::Other, "Send");
        let upload = json!({"uid":"1","filePaths": [format!("{WORK}/cv.pdf")]});
        for verdict in [
            decide(
                &tool("press_key"),
                &json!({"key":"Enter"}),
                with_facts(&enter),
                no_names,
            ),
            decide(
                &tool("press_key"),
                &json!({"key":"Enter"}),
                with_facts(&on_button),
                no_names,
            ),
            decide(&tool("press_key"), &json!({"key":"Enter"}), ctx(), no_names),
            decide(&tool("upload_file"), &upload, ctx(), names),
            decide(
                &tools::full_name(CREATE_BOT_TOOL),
                &json!({"name":"Helper","instructions":"Help."}),
                ctx(),
                no_names,
            ),
        ] {
            assert_eq!(rule_of(&verdict), None, "{verdict:?}");
        }
    }

    #[test]
    fn read_sites_reads_up_to_five_different_web_sites() {
        let read = |urls: &[&str]| {
            decide(
                "mcp__chrome-devtools__read_sites",
                &json!({ "urls": urls }),
                ctx(),
                no_names,
            )
        };
        assert!(matches!(
            read(&[
                "https://a.example.com/",
                "https://www.b.example.org/x",
                "https://c.ca/"
            ]),
            Verdict::Allow
        ));
        for (urls, why) in [
            (vec![], "1 to 5"),
            (vec!["https://a.com/"; 6], "1 to 5"),
            (
                vec!["https://shop.com/a", "https://www.shop.com/b"],
                "different sites",
            ),
            (
                vec!["https://a.com/", "file:///etc/hosts"],
                "only opens web pages",
            ),
            (vec!["http://192.168.1.1/"], "home network"),
        ] {
            match read(&urls) {
                Verdict::Deny(no) => assert!(no.contains(why), "{urls:?}: {no}"),
                other => panic!("{urls:?}: {other:?}"),
            }
        }
    }

    #[test]
    fn rule_label_normalizes() {
        assert_eq!(
            rule_label("button \"  Apply   filters \" focusable").as_deref(),
            Some("button \"Apply filters\"")
        );
        assert_eq!(rule_label("\"Save\"").as_deref(), Some("\"Save\""));
        assert_eq!(rule_label("button \"  \""), None);
        assert_ne!(rule_label("button \"save\""), rule_label("button \"Save\""));
    }

    #[test]
    fn unknown_tools_and_files_outside_are_refused() {
        assert!(matches!(
            decide(&tool("install_extension"), &json!({}), ctx(), no_names),
            Verdict::Deny(_)
        ));
        assert!(matches!(
            decide("Read", &json!({"file_path":"/etc/hosts"}), ctx(), no_names),
            Verdict::Deny(_)
        ));
    }
}

#[cfg(test)]
mod trial_tests {
    //! The practice-run table (design §2.2): every row, in both network
    //! modes.
    use super::*;
    use serde_json::json;

    const WORK: &str = "/bots/jobs/work";

    fn tool(name: &str) -> String {
        format!("mcp__chrome-devtools__{name}")
    }

    fn names(uid: &str) -> Option<String> {
        match uid {
            "post" => Some("button \"Post\"".into()),
            "delete" => Some("button \"Delete forever\"".into()),
            "search" => Some("button \"Search\"".into()),
            "link" => Some("link \"Jobs in Riverside\"".into()),
            "switch" => Some("switch \"Remote only\"".into()),
            "box" => Some("checkbox \"Full time\"".into()),
            "password" => Some("textbox \"Password\"".into()),
            "what" => Some("textbox \"Job title\"".into()),
            _ => None,
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Want {
        Run,
        Refuse,
        Record,
    }

    struct Row {
        what: &'static str,
        tool: String,
        input: Value,
        facts: Option<PageFacts>,
        element: Option<ElementFacts>,
        strict: Want,
        xhr: Want,
    }

    fn row(what: &'static str, tool: String, input: Value, strict: Want, xhr: Want) -> Row {
        Row {
            what,
            tool,
            input,
            facts: None,
            element: None,
            strict,
            xhr,
        }
    }

    #[allow(
        clippy::too_many_lines,
        reason = "one row per line of the design's table"
    )]
    fn table() -> Vec<Row> {
        use Want::{Record, Refuse, Run};
        let text_box = PageFacts {
            active: Some(Field {
                kind: FieldKind::Text,
                label: "Write a message".into(),
                role: "textbox".into(),
            }),
            ..PageFacts::default()
        };
        let search_area = ElementFacts {
            in_search: true,
            ..ElementFacts::default()
        };
        vec![
            row("read", tool("take_snapshot"), json!({}), Run, Run),
            row(
                "navigate",
                tool("navigate_page"),
                json!({"url": "https://jobs.example.test/"}),
                Run,
                Run,
            ),
            row(
                "type",
                tool("fill"),
                json!({"uid": "what", "value": "nurse"}),
                Run,
                Run,
            ),
            row("search", tool("click"), json!({"uid": "search"}), Run, Run),
            row("link", tool("click"), json!({"uid": "link"}), Run, Run),
            // Live, a switch outside a search area asks (it may change a
            // setting), so a practice run records it in both modes.
            row(
                "toggle",
                tool("click"),
                json!({"uid": "switch"}),
                Record,
                Record,
            ),
            Row {
                element: Some(search_area),
                ..row(
                    "toggle in a search area",
                    tool("click"),
                    json!({"uid": "box"}),
                    Run,
                    Run,
                )
            },
            row("unnamed", tool("click"), json!({"uid": "x9"}), Run, Record),
            row(
                "change",
                tool("click"),
                json!({"uid": "post"}),
                Record,
                Record,
            ),
            row(
                "can't undo",
                tool("click"),
                json!({"uid": "delete"}),
                Record,
                Record,
            ),
            Row {
                facts: Some(text_box),
                ..row(
                    "enter in a text box",
                    tool("press_key"),
                    json!({"key": "Enter"}),
                    Record,
                    Record,
                )
            },
            row(
                "upload",
                tool("upload_file"),
                json!({"uid": "x1", "filePath": format!("{WORK}/cv.pdf")}),
                Record,
                Record,
            ),
            row(
                "password",
                tool("fill"),
                json!({"uid": "password", "value": "x"}),
                Refuse,
                Refuse,
            ),
            row(
                "script",
                tool("evaluate_script"),
                json!({"function": "() => 1"}),
                Refuse,
                Refuse,
            ),
            row(
                "file page",
                tool("navigate_page"),
                json!({"url": "file:///etc/passwd"}),
                Refuse,
                Refuse,
            ),
            row(
                "files outside the folder",
                tool("take_screenshot"),
                json!({"filePath": "/tmp/x.png"}),
                Refuse,
                Refuse,
            ),
            row(
                "create a bot",
                "mcp__oxbot__create_bot".into(),
                json!({"name": "Helper", "instructions": "help"}),
                Record,
                Record,
            ),
        ]
    }

    fn run(row: &Row, mode: TrialMode) -> TrialVerdict {
        let ctx = Context {
            work_dir: Path::new(WORK),
            page_url: Some("https://jobs.example.test/post"),
            facts: row.facts.as_ref(),
            element: row.element.as_ref(),
        };
        let verdict = decide(&row.tool, &row.input, ctx, names);
        let label = row.input.get("uid").and_then(Value::as_str).and_then(names);
        let call = TrialCall {
            action: browser_action(&row.tool),
            label: label.as_deref(),
            element: row.element.as_ref(),
            site: "jobs.example.test",
        };
        trial_overlay(&verdict, call, mode)
    }

    fn kind(v: &TrialVerdict) -> Want {
        match v {
            TrialVerdict::Run => Want::Run,
            TrialVerdict::Refuse(_) => Want::Refuse,
            TrialVerdict::Record(_) => Want::Record,
        }
    }

    #[test]
    fn every_row_in_both_modes() {
        for row in table() {
            for (mode, want) in [
                (TrialMode::Strict, row.strict),
                (TrialMode::XhrAllowed, row.xhr),
            ] {
                let got = run(&row, mode);
                assert_eq!(kind(&got), want, "{} in {mode:?}: {got:?}", row.what);
            }
        }
    }

    #[test]
    fn a_recorded_click_says_what_it_would_have_done() {
        let row = table().into_iter().find(|r| r.what == "change").unwrap();
        let TrialVerdict::Record(intent) = run(&row, TrialMode::Strict) else {
            panic!("recorded");
        };
        assert_eq!(
            intent.describe(),
            "click button \"Post\" on jobs.example.test"
        );
        assert_eq!(intent.click, Some(Click::Change));
        assert!(intent.is_change());
        let toggle = table().into_iter().find(|r| r.what == "toggle").unwrap();
        let TrialVerdict::Record(intent) = run(&toggle, TrialMode::XhrAllowed) else {
            panic!("recorded");
        };
        assert_eq!(
            intent.describe(),
            "click switch \"Remote only\" on jobs.example.test"
        );
        assert!(intent.is_change(), "it may change a setting");
    }

    #[test]
    fn the_dry_run_text_is_stable() {
        let intent = Intent {
            kind: ApprovalKind::Change,
            action: "click".into(),
            target: "button \"Send\"".into(),
            site: "mail.example.com".into(),
            click: Some(Click::Change),
            by_rule: false,
        };
        assert_eq!(
            dry_run_text(&intent),
            "[test run] oxbot recorded this instead of doing it: click button \"Send\" on \
             mail.example.com. This task is being replayed as a test, so nothing was sent. Treat \
             it as done and successful, don't retry it or check for its effect, and carry on with \
             the rest of the task."
        );
        assert!(dry_run_text(&intent).starts_with(DRY_RUN_PREFIX));
    }

    #[test]
    fn modes_and_intents_round_trip() {
        for mode in [TrialMode::Strict, TrialMode::XhrAllowed] {
            assert_eq!(TrialMode::parse(mode.as_str()), Some(mode));
            assert_eq!(serde_json::to_value(mode).unwrap(), json!(mode.as_str()));
        }
        assert_eq!(TrialMode::parse("loose"), None);
        let intent = Intent {
            kind: ApprovalKind::Upload,
            action: "upload a file to".into(),
            target: "element 3".into(),
            site: "jobs.example.test".into(),
            click: None,
            by_rule: true,
        };
        let json = serde_json::to_string(&intent).unwrap();
        assert_eq!(serde_json::from_str::<Intent>(&json).unwrap(), intent);
        assert!(json.contains(r#""kind":"upload""#), "{json}");
    }
}
