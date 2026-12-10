//! What a session is started with, and what a turn is sent with.

use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Everything an engine needs to start one bot's session. The hub builds
/// it the same way for every engine.
#[derive(Debug, Clone)]
pub struct SessionSpec {
    /// The bot's id.
    pub bot: String,
    /// The bot's own `work/` folder: the only folder its file tools reach.
    pub work_dir: PathBuf,
    /// Where the engine keeps what it saves for itself about the session
    /// (big tool results, context state): `bots/<id>/context`, outside
    /// `work/`. A practice run gets its own.
    pub context_dir: PathBuf,
    /// The bot's knowledge folder for engines that read it from files,
    /// once there is one.
    pub knowledge_dir: Option<PathBuf>,
    /// The bot's system prompt.
    pub system_prompt: String,
    /// Its instructions ask it to keep files (otherwise it writes one only
    /// when the person's message asks).
    pub keeps_files: bool,
    /// A new session, or the saved one to go on with.
    pub resume: Resume,
    /// Which model.
    pub model: ModelChoice,
    /// The browser tool for the bot's owner's Chrome, if it started.
    pub browser: Option<BrowserSpec>,
    /// Which of oxbot's own tools the bot gets.
    pub host_tools: HostTools,
    /// Those tools as the model sees them (the same JSON on every engine).
    pub host_tool_specs: Vec<ToolSpec>,
    /// Whether the bot is private (the loop then asks providers not to
    /// keep data).
    pub privacy: Privacy,
    /// Live, or a practice run.
    pub gate_mode: GateMode,
    /// Environment for the engine's child processes (e.g. a `PATH` that
    /// finds Node.js).
    pub env: Vec<(String, String)>,
    /// The longest an oxbot tool call may wait (a sign-in, a task for
    /// another bot, a card).
    pub tool_wait: Duration,
    /// The chat so far, for an engine that has to start the bot's
    /// conversation over (new tools, another engine): it goes before the
    /// first message, so the bot picks up where it left off.
    pub earlier_chat: Option<String>,
    /// The most prompt tokens the conversation may grow to before the
    /// engine summarizes it ([`CONTEXT_CEILING`], or
    /// [`LONG_CONTEXT_CEILING`] for a bot with longer memory). The model's
    /// own window can make it lower still.
    pub context_ceiling: u64,
}

/// A bot's conversation is condensed once a request carries this many
/// tokens: oxbot summarizes what's older than a few days and keeps the
/// recent days word for word (`hub::condense`). Every call sends the whole
/// conversation (the provider's cache makes the repeated part cheap), so it
/// can't grow without end; but a bot must keep what was said lately, so the
/// limit is high.
pub const CONTEXT_CEILING: u64 = 150_000;

/// The ceiling for a bot its maker gave longer memory (research bots).
pub const LONG_CONTEXT_CEILING: u64 = 300_000;

/// The engine's own summary, a backstop for a single turn that grows far
/// past the ceiling before oxbot can condense between turns: this much
/// above it.
#[must_use]
pub fn engine_compact_at(ceiling: u64) -> u64 {
    ceiling.saturating_add(ceiling / 3)
}

/// Which session to use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resume {
    /// Start a new session with this id (oxbot picked it).
    New(String),
    /// Go on with this saved session.
    Resume(String),
}

impl Resume {
    /// The session id either way.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::New(id) | Self::Resume(id) => id,
        }
    }

    /// Whether this goes on with a saved session.
    #[must_use]
    pub fn is_resume(&self) -> bool {
        matches!(self, Self::Resume(_))
    }
}

/// Which model a session uses.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ModelChoice {
    /// The router picks.
    #[default]
    Auto,
    /// A model id the owner pinned: tried first, with the router's
    /// fallbacks after it.
    Pin(String),
    /// This model and no other: no fallbacks (practice runs that compare
    /// models).
    Only(String),
    /// The bot's own ordered list (free and paid ids mixed): its free
    /// models first, in this order, then the router's other free models,
    /// then its paid ones (only if the owner allows paid models).
    List(Vec<String>),
}

impl ModelChoice {
    /// The model named, if any.
    #[must_use]
    pub fn named(&self) -> Option<&str> {
        match self {
            Self::Auto => None,
            Self::Pin(name) | Self::Only(name) => Some(name),
            Self::List(list) => list.first().map(String::as_str),
        }
    }
}

/// How to run the browser tool (`chrome-devtools-mcp`) for one bot.
#[derive(Debug, Clone, PartialEq)]
pub struct BrowserSpec {
    /// The command the engine's tool service runs.
    pub mcp: McpCommand,
}

/// A program to run as an MCP server over stdio.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct McpCommand {
    /// The program.
    pub program: PathBuf,
    /// Its arguments.
    pub args: Vec<String>,
    /// Its whole environment besides `PATH`.
    pub env: Vec<(String, String)>,
}

/// Which of oxbot's own tools a bot gets.
#[allow(
    clippy::struct_excessive_bools,
    reason = "one switch per group of tools"
)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HostTools {
    /// It's an Assistant: the team tools.
    pub central: bool,
    /// It has a browser: `save_report`.
    pub browser: bool,
    /// It's the Home's Calendar bot: the calendar tools.
    pub calendar: bool,
    /// It may add events to the family Calendar (`add_event`): every bot
    /// at home, never a trial run.
    pub add_event: bool,
    /// It's the Home's Records bot: the notes tools.
    pub notes: bool,
    /// It's the Home's Meal Plan bot: the meal plan and grocery tools.
    pub meals: bool,
    /// It's the Home's Groceries bot: the grocery tools.
    pub groceries: bool,
    /// It may add to the family's grocery list (`add_groceries`, and
    /// `grocery_list` to look first): a bot from Explore that uses
    /// Groceries, and the family's own bots.
    pub add_groceries: bool,
    /// Its page is kept as documents: the document tools.
    pub documents: bool,
    /// Its page is kept as lists: the list tools.
    pub lists: bool,
    /// Its page is kept as a log: the log tools.
    pub logs: bool,
    /// Its page is kept as a plan: the plan tools.
    pub plans: bool,
    /// Task plans are on in this home: the task tools (`start_task`…).
    pub tasks: bool,
}

/// One tool as a model sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ToolSpec {
    /// Its name.
    pub name: String,
    /// What it does, for the model.
    pub description: String,
    /// Its arguments, as JSON Schema.
    pub parameters: Value,
}

/// Whether a bot is private to one person.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Privacy {
    /// Shared.
    #[default]
    Standard,
    /// Private: model requests ask providers not to keep data.
    Private,
}

/// Whether tools really run.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum GateMode {
    /// They do.
    #[default]
    Live,
    /// A practice run: changes are only recorded.
    DryRun,
}

/// One turn for a session.
#[derive(Debug, Clone, PartialEq)]
pub struct TurnInput {
    /// The message, already marked by the hub (who sent it, files).
    pub text: String,
    /// The number of the chat event that holds it.
    pub user_seq: u64,
    /// The person the task chain acts for, by id (for the meter and what
    /// the bot knows about them), if known.
    pub person: Option<String>,
    /// Who started the task chain, as the hub writes it. Engines keep it
    /// and hand it back on resume, never read it.
    pub origin: Value,
    /// Photos sent with the message that the AI may see, by absolute path
    /// in the bot's folder: they go to the model with the words, so it
    /// sees them without opening a file.
    pub images: Vec<std::path::PathBuf>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_and_model_choice() {
        assert_eq!(Resume::New("a".into()).id(), "a");
        assert!(Resume::Resume("b".into()).is_resume());
        assert_eq!(
            ModelChoice::Pin("e2e/y:free".into()).named(),
            Some("e2e/y:free")
        );
        assert_eq!(
            ModelChoice::Only("e2e/x:free".into()).named(),
            Some("e2e/x:free")
        );
        assert_eq!(ModelChoice::Auto.named(), None);
        assert_eq!(
            ModelChoice::List(vec!["e2e/a:free".into(), "e2e/paid".into()]).named(),
            Some("e2e/a:free")
        );
        assert_eq!(ModelChoice::List(Vec::new()).named(), None);
    }
}
