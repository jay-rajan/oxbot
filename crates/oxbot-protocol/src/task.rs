//! Task plans: a bot's multi-step task, planned first and then carried out
//! one step at a time. The home keeps each step's state, so a task goes on
//! after a restart and can wait for a person or a time. Only when the home
//! has the `task_plans` feature ([`crate::FEATURES`]).

use serde::{Deserialize, Serialize};

/// What a step does, which says how oxbot runs it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    /// Nothing outside changes: read, search, work something out, fill in a
    /// form without sending it.
    Do,
    /// Something outside changes: submit, send, book, buy. Its action asks
    /// the person first, and after a restart the bot checks it didn't
    /// already happen before trying again.
    Act,
    /// Needs the person: a question, a document, a choice.
    Ask,
    /// Waits until a time, then goes on.
    Wait,
    /// Confirms something happened (a confirmation, a status).
    Check,
}

/// Where a step is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum StepState {
    /// Not started.
    Todo,
    /// The step the bot is on.
    Doing,
    /// Done, with what shows it.
    Done,
    /// Couldn't be done ([`TaskStep::why`]).
    Failed,
    /// Left out when the plan changed ([`TaskStep::why`]).
    Skipped,
    /// Waiting for the person or a time.
    Waiting,
    /// Its action ran but isn't confirmed (it may or may not have gone
    /// through): checked before anything else.
    Attempted,
}

/// Where a task is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    /// The bot is working on it (or will, as soon as oxbot is back).
    Running,
    /// Waiting for the person's answer.
    WaitingPerson,
    /// Waiting until [`TaskView::resume_at_ms`].
    WaitingTime,
    /// Every step done.
    Done,
    /// It stopped on a step that failed, or kept failing to go on.
    Failed,
    /// Someone stopped it.
    Stopped,
}

impl TaskStatus {
    /// Whether the task is over.
    #[must_use]
    pub fn ended(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Stopped)
    }
}

/// What shows a step is done.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct StepEvidence {
    /// One line: what was found or done (a confirmation number, a total).
    #[serde(default)]
    pub note: String,
    /// The page it was on, when it opened one this task.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The stored page (`r12`) that shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

/// One step of a task.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TaskStep {
    /// Its number in the task, from 1. Steps added by a change of plan get
    /// new numbers; done ones keep theirs.
    pub n: u32,
    /// What it does.
    pub kind: StepKind,
    /// The step, one line.
    pub text: String,
    /// Where it is.
    pub state: StepState,
    /// What shows it's done.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<StepEvidence>,
    /// Why it failed, was skipped, or what it waits for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// When its action ran ([`StepState::Attempted`]), ms since the Unix
    /// epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub attempted_ms: Option<i64>,
}

/// A bot's task as the app shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "ts", derive(ts_rs::TS))]
pub struct TaskView {
    /// Its id.
    pub id: String,
    /// The bot doing it.
    pub bot: String,
    /// What it's for, a few words.
    pub title: String,
    /// Where it is.
    pub status: TaskStatus,
    /// The steps, in order.
    pub steps: Vec<TaskStep>,
    /// The step it's on ([`TaskStep::n`]); none once it's over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<u32>,
    /// Why the plan last changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revised: Option<String>,
    /// How many times the plan changed.
    #[serde(default)]
    pub revision: u32,
    /// When a waiting task goes on, ms since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "ts", ts(type = "number | null"))]
    pub resume_at_ms: Option<i64>,
    /// When it started.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub created_ms: i64,
    /// When it last changed.
    #[cfg_attr(feature = "ts", ts(type = "number"))]
    pub updated_ms: i64,
}

impl TaskView {
    /// The step it's on.
    #[must_use]
    pub fn current_step(&self) -> Option<&TaskStep> {
        let n = self.current?;
        self.steps.iter().find(|s| s.n == n)
    }

    /// How many steps are done (or left out).
    #[must_use]
    pub fn finished(&self) -> usize {
        self.steps
            .iter()
            .filter(|s| matches!(s.state, StepState::Done | StepState::Skipped))
            .count()
    }
}
