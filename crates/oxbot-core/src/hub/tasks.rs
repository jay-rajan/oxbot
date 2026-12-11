//! Task plans: a bot plans a multi-step task first (`start_task`), then
//! carries it out one step at a time. oxbot keeps each step's state in the
//! store, so:
//!
//! - the bot is told the step it's on with every message and tool result,
//!   may only finish that one (`step_done`, with what shows it), and
//!   changes course only by saying why (`revise_plan`);
//! - a turn that ends with the step unfinished is sent back to it (at most
//!   [`MAX_NUDGES`] times);
//! - a task that was running when oxbot stopped goes on by itself when it
//!   starts again ([`Hub::resume_tasks`]), at most [`MAX_RESUMES`] times
//!   without getting further;
//! - a step whose action changes something outside (`act`) is marked
//!   attempted when its approved action runs: after a restart the bot must
//!   look whether it went through (`step_check`) before doing it again;
//! - a task can wait until a time (`wait_until`): the scheduler wakes it,
//!   and a sleeping cloud home is woken for it ([`Hub::next_task_wake`]).
//!
//! Every change goes to the app as [`ServerMsg::TaskChanged`], for the
//! planner card. Only with [`super::HubConfig::task_plans`].

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use oxbot_protocol::{
    EventKind, ServerMsg, StepEvidence, StepKind, StepState, TaskStatus, TaskStep, TaskView,
};
use serde_json::Value;

use super::Hub;
use super::engines::ChainOrigin;
use crate::id::BotId;
use crate::store::TaskRecord;
use crate::tools;

/// The household's setting: task plans on (`1`) or off.
pub const PREF_TASK_PLANS: &str = "task_plans";
/// How long a finished task's card stays up in the app.
const SHOWN_AFTER_END_MS: i64 = 30 * 60_000;
/// The most steps a plan has.
const MAX_STEPS: usize = 12;
/// The longest step, in characters.
const MAX_STEP_TEXT: usize = 200;
/// The longest title or note, in characters.
const MAX_TITLE: usize = 100;
/// How many times a turn that left its step unfinished is sent back.
const MAX_NUDGES: u32 = 3;
/// How many restarts a task goes on after without getting further.
const MAX_RESUMES: u32 = 3;
/// The longest a task waits.
const MAX_WAIT_MS: i64 = 90 * 86_400_000;
/// How often a task that should go on tries again while its bot is busy,
/// and how long it waits between tries (an hour in all).
const BUSY_TRIES: u32 = 120;
const BUSY_WAIT: Duration = Duration::from_secs(30);
/// How long after start-up running tasks go on (the engine and the browser
/// get going first).
const RESUME_AFTER: Duration = Duration::from_secs(10);

/// Times each task's turn was sent back since its step last moved.
fn nudges() -> &'static Mutex<HashMap<String, u32>> {
    static NUDGES: OnceLock<Mutex<HashMap<String, u32>>> = OnceLock::new();
    NUDGES.get_or_init(Mutex::default)
}

fn clip(text: &str, max: usize) -> String {
    let one_line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    one_line.chars().take(max).collect()
}

/// What's wrong with a plan's shape, if anything: signing in is a step of
/// its own, and a task that changes something outside is more than that
/// one step (the person follows it on the card, and each step is checked).
fn plan_problem(steps: &[TaskStep]) -> Option<String> {
    const EXAMPLE: &str = "For example: 1 do \"Sign in to the insurer's site\", 2 do \"Open the claim \
        form\", 3 do \"Fill in the claim\", 4 act \"Submit the claim\", 5 check \"See the confirmation\".";
    let signs_in = |t: &str| {
        let t = t.to_ascii_lowercase();
        ["sign in", "sign-in", "signin", "log in", "login", "log-in"].iter().any(|w| t.contains(w))
    };
    let joined = |t: &str| {
        let t = t.to_ascii_lowercase();
        [" and ", ", then ", " then "].iter().any(|w| t.contains(w))
    };
    if let Some(step) = steps.iter().find(|s| signs_in(&s.text) && joined(&s.text)) {
        return Some(format!(
            "Make signing in its own step: \"{}\" does more than that. {EXAMPLE}",
            step.text
        ));
    }
    let acts = steps.iter().any(|s| s.kind == StepKind::Act);
    // The plan leads to the action: after the last act, only checking it.
    if let Some(last) = steps.iter().rposition(|s| s.kind == StepKind::Act)
        && steps[last + 1..].iter().any(|s| s.kind != StepKind::Check)
    {
        return Some(format!(
            "Plan toward the action you take for the person (act): every step gets there, and \
             after it comes only checking it went through (check). {EXAMPLE}"
        ));
    }
    if acts && steps.len() < 3 {
        return Some(format!(
            "A task that submits, sends, books or buys needs its steps, one thing each: getting \
             there, filling it in, the action, and checking it went through. {EXAMPLE}"
        ));
    }
    None
}

fn kind_of(text: &str) -> Option<StepKind> {
    match text.trim().to_ascii_lowercase().as_str() {
        "do" => Some(StepKind::Do),
        "act" => Some(StepKind::Act),
        "ask" => Some(StepKind::Ask),
        "wait" => Some(StepKind::Wait),
        "check" => Some(StepKind::Check),
        _ => None,
    }
}

fn kind_word(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Do => "do",
        StepKind::Act => "act",
        StepKind::Ask => "ask",
        StepKind::Wait => "wait",
        StepKind::Check => "check",
    }
}

/// The steps in `args["steps"]`, numbered from `first`; why not.
fn read_steps(args: &Value, first: u32) -> Result<Vec<TaskStep>, String> {
    let Some(list) = args.get("steps").and_then(Value::as_array) else {
        return Err("Give the steps: a list of {kind, text}.".to_owned());
    };
    let mut steps = Vec::new();
    for item in list {
        let text = clip(
            item.get("text").and_then(Value::as_str).unwrap_or(""),
            MAX_STEP_TEXT,
        );
        if text.is_empty() {
            continue;
        }
        let Some(kind) = item.get("kind").and_then(Value::as_str).and_then(kind_of) else {
            return Err(format!(
                "Step \"{text}\" needs a kind: do, act, ask, wait or check."
            ));
        };
        let n = first + u32::try_from(steps.len()).unwrap_or(0);
        steps.push(TaskStep {
            n,
            kind,
            text,
            state: StepState::Todo,
            evidence: None,
            why: None,
            attempted_ms: None,
        });
    }
    if steps.is_empty() {
        return Err("Give at least one step.".to_owned());
    }
    Ok(steps)
}

/// Whether a step's note says it wasn't done ("couldn't", "requires your
/// approval"): such a step failed, it isn't done.
fn says_not_done(note: &str) -> bool {
    let n = note.to_lowercase();
    [
        "could not",
        "couldn't",
        "cannot",
        "can't",
        "not completed",
        "wasn't completed",
        "unable to",
        "not submitted",
        "requires your approval",
        "requires user approval",
        "needs your approval",
        "failed to",
    ]
    .iter()
    .any(|w| n.contains(w))
}

/// The task as the bot reads it: every step, the one it's on marked.
#[must_use]
pub(super) fn render(task: &TaskView) -> String {
    let mut out = format!("<task title=\"{}\">\n", task.title.replace('"', "'"));
    for s in &task.steps {
        let mark = match s.state {
            StepState::Done => "[x]",
            StepState::Skipped => "[-]",
            StepState::Failed => "[!]",
            StepState::Waiting => "[…]",
            StepState::Attempted => "[?]",
            StepState::Doing => "[>]",
            StepState::Todo => "[ ]",
        };
        let here = if task.current == Some(s.n) {
            "▶ "
        } else {
            ""
        };
        let _ = write!(
            out,
            "{here}{mark} {}. ({}) {}",
            s.n,
            kind_word(s.kind),
            s.text
        );
        if let Some(e) = &s.evidence
            && !e.note.is_empty()
        {
            let _ = write!(out, " — {}", e.note);
        }
        if let Some(why) = &s.why {
            let _ = write!(out, " (why: {why})");
        }
        out.push('\n');
    }
    out.push_str("</task>");
    out
}

/// What the bot is told to do about the step it's on.
fn next_line(task: &TaskView) -> String {
    match task.status {
        TaskStatus::Done => {
            "Every step is done. Give the person your answer: what was done, with the links that show it."
                .to_owned()
        }
        TaskStatus::WaitingTime => "The task is waiting. Stop now: tell the person in one line when it goes on.".to_owned(),
        _ => match task.current_step() {
            Some(s) if s.state == StepState::Attempted => format!(
                "Step {}'s action ran before oxbot stopped, and it isn't known whether it went through. \
                 Look on the site first (a confirmation, a list of submissions), then call step_check. \
                 Don't do it again before that.",
                s.n
            ),
            Some(s) => {
                let how = match s.kind {
                    StepKind::Do | StepKind::Check => "then call step_done with what shows it",
                    StepKind::Act => {
                        "the person is asked before its action runs; once it's done, look that it went through \
                         and call step_done with the page that shows it"
                    }
                    StepKind::Ask => "ask the person in one short question and stop; call step_done once they answer",
                    StepKind::Wait => "call wait_until with when it goes on",
                };
                format!("Now step {}: {}. Do only this step; {how}.", s.n, s.text)
            }
            None => String::new(),
        },
    }
}

impl Hub {
    /// Whether task plans are on in this home (the app shows plan cards):
    /// the household's setting (Settings → Bots, off by default), or on for
    /// tests ([`super::HubConfig::task_plans`]).
    #[must_use]
    pub fn task_plans_on(&self) -> bool {
        self.config.task_plans
            || self
                .store
                .pref(PREF_TASK_PLANS)
                .ok()
                .flatten()
                .is_some_and(|v| v.trim() == "1")
    }

    /// Turns task plans on or off for the household. Bots get the task
    /// tools (or lose them) when their conversation next starts.
    ///
    /// # Errors
    /// Fails if the store fails.
    pub fn set_task_plans(&self, on: bool) -> Result<(), super::HubError> {
        self.store
            .set_pref(PREF_TASK_PLANS, if on { "1" } else { "0" })?;
        tracing::info!(on, "task plans turned {}", if on { "on" } else { "off" });
        Ok(())
    }

    /// Runs one of the task plan tools for `bot`.
    pub(super) async fn task_tool(
        self: &Arc<Self>,
        bot: &BotId,
        tool: &str,
        args: &Value,
    ) -> (bool, String) {
        if !self.task_plans_on() {
            return (false, "Task plans aren't on in this home.".to_owned());
        }
        let result = match tool {
            tools::START_TASK_TOOL => self.start_task(bot, args).await,
            tools::STEP_DONE_TOOL => self.step_done(bot, args),
            tools::STEP_FAILED_TOOL => self.step_failed(bot, args),
            tools::STEP_CHECK_TOOL => self.step_check(bot, args),
            tools::REVISE_PLAN_TOOL => self.revise_plan(bot, args),
            tools::WAIT_UNTIL_TOOL => self.wait_until(bot, args),
            _ => Err(format!("Unknown task tool {tool}.")),
        };
        match result {
            Ok(text) => (true, text),
            Err(text) => (false, text),
        }
    }

    /// Saves `task` and tells the app.
    fn put_task(&self, task: &mut TaskRecord) {
        task.view.updated_ms = crate::store::now_ms_pub();
        if let Err(err) = self.store.put_task(task) {
            tracing::warn!(%err, "couldn't save a task");
        }
        let _ = self.updates.send(ServerMsg::TaskChanged {
            bot: task.view.bot.clone(),
            task: task.view.clone(),
        });
    }

    /// `bot`'s open task, if task plans are on.
    pub(super) fn open_task_of(&self, bot: &BotId) -> Option<TaskRecord> {
        if !self.task_plans_on() {
            return None;
        }
        self.store.open_task(bot.as_str()).ok().flatten()
    }

    /// Every bot's open task, and ones that ended in the last half hour
    /// (their cards stay up a while), for a device that just connected; the
    /// server sends each only to those who see its bot.
    #[must_use]
    pub fn shown_tasks(&self) -> Vec<TaskView> {
        if !self.task_plans_on() {
            return Vec::new();
        }
        let since = crate::store::now_ms_pub() - SHOWN_AFTER_END_MS;
        self.store
            .shown_tasks(since)
            .unwrap_or_default()
            .into_iter()
            .map(|t| t.view)
            .collect()
    }

    /// The line about its task oxbot adds to every message to `bot`.
    pub(super) fn task_line(&self, bot: &BotId) -> Option<String> {
        let task = self.open_task_of(bot)?;
        Some(format!(
            "[oxbot] You're on a task plan. Follow it, one step at a time; change it only with revise_plan. \
             If the person's newest message asks to start over or for a different task, that comes first: \
             start_task with fresh: true. If they ask you to stop, step_failed with why.\n{}\n{}",
            render(&task.view),
            next_line(&task.view)
        ))
    }

    async fn start_task(self: &Arc<Self>, bot: &BotId, args: &Value) -> Result<String, String> {
        let title = clip(tools::text_arg(args, "title"), MAX_TITLE);
        if title.is_empty() {
            return Err("Give the task a title.".to_owned());
        }
        let mut steps = read_steps(args, 1)?;
        if steps.len() > MAX_STEPS {
            return Err(format!("Plan at most {MAX_STEPS} steps; group small ones."));
        }
        if let Some(problem) = plan_problem(&steps) {
            return Err(problem);
        }
        // The person asked to start over, or for something else: the open
        // task stops and this one replaces it.
        let fresh = args.get("fresh").and_then(Value::as_bool).unwrap_or(false);
        let mut unchecked = None;
        if let Some(mut old) = self.open_task_of(bot) {
            let running = old.view.status == TaskStatus::Running;
            if running && !fresh {
                return Err(format!(
                    "You're already on the task \"{}\". Finish it, or change it with revise_plan. \
                     If the person asked to start over or for a different task, call start_task \
                     again with fresh: true: this one stops and the new plan replaces it.\n{}",
                    old.view.title,
                    render(&old.view)
                ));
            }
            // An action that ran and isn't confirmed: the new plan should look.
            unchecked = old
                .view
                .current_step()
                .filter(|s| s.state == StepState::Attempted)
                .map(|s| s.text.clone());
            // A task left waiting, or one the person started over, gives
            // way to the new one.
            old.view.status = TaskStatus::Stopped;
            old.view.current = None;
            old.view.revised = Some(if running {
                format!("Started over: \"{title}\"")
            } else {
                format!("Replaced by \"{title}\"")
            });
            nudges()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&old.view.id);
            self.put_task(&mut old);
        }
        let origin = self
            .runtimes
            .lock()
            .await
            .get_mut(bot)
            .map(|r| {
                // A plan shown: the bot may browse (see `plans`).
                r.plan_ok = true;
                r.origin.clone()
            })
            .unwrap_or_default();
        steps[0].state = StepState::Doing;
        let now = crate::store::now_ms_pub();
        let mut task = TaskRecord {
            view: TaskView {
                id: format!("task_{}", uuid::Uuid::new_v4().simple()),
                bot: bot.to_string(),
                title: title.clone(),
                status: TaskStatus::Running,
                current: Some(1),
                steps,
                revised: None,
                revision: 0,
                resume_at_ms: None,
                created_ms: now,
                updated_ms: now,
            },
            origin: serde_json::to_string(&origin).unwrap_or_else(|_| "{}".to_owned()),
            resumes: 0,
        };
        self.put_task(&mut task);
        let count = u32::try_from(task.view.steps.len()).unwrap_or(0);
        if let Err(err) = self.record(
            bot,
            EventKind::Task {
                task_id: task.view.id.clone(),
                title,
                steps: count,
            },
        ) {
            tracing::warn!(%err, "couldn't note the task");
        }
        tracing::info!(bot = %bot, steps = count, fresh, "started a task plan");
        let check = unchecked.map_or_else(String::new, |step| {
            format!(
                "The last plan's action \"{step}\" ran but wasn't confirmed: look whether it \
                 went through before doing it again.\n"
            )
        });
        Ok(format!(
            "The person sees your plan. Go ahead now, one step at a time.\n{check}{}\n{}",
            render(&task.view),
            next_line(&task.view)
        ))
    }

    /// `bot`'s open task, or why there's none.
    fn task_for_step(&self, bot: &BotId) -> Result<TaskRecord, String> {
        self.open_task_of(bot)
            .ok_or_else(|| "You have no task plan open. Start one with start_task.".to_owned())
    }

    /// What `args` says shows a step done: a stored page (its address
    /// taken from the store) and/or an address; why not.
    fn evidence(
        &self,
        bot: &BotId,
        args: &Value,
        needs_page: bool,
    ) -> Result<StepEvidence, String> {
        let note = clip(tools::text_arg(args, "note"), MAX_TITLE * 2);
        let page = tools::text_arg(args, "page").trim().to_owned();
        let mut url = tools::text_arg(args, "url").trim().to_owned();
        let page = if page.is_empty() {
            None
        } else {
            match self.store.result_url(bot.as_str(), &page) {
                Ok(Some(stored)) => {
                    if url.is_empty() {
                        url = stored;
                    }
                    Some(page)
                }
                _ => {
                    return Err(format!(
                        "There's no stored page {page}. Give one you read in this task."
                    ));
                }
            }
        };
        if !url.is_empty() && !url.starts_with("https://") && !url.starts_with("http://") {
            return Err("The url must be a page's address (https://…).".to_owned());
        }
        if needs_page && page.is_none() && url.is_empty() {
            return Err(
                "This step needs the page that shows it: give page (r12) or url.".to_owned(),
            );
        }
        Ok(StepEvidence {
            note,
            url: (!url.is_empty()).then_some(url),
            page,
        })
    }

    /// Moves `task` on from its current step: the next one not done, or
    /// the task is done.
    fn advance(task: &mut TaskRecord) {
        let from = task.view.current.unwrap_or(0);
        let next = task
            .view
            .steps
            .iter_mut()
            .find(|s| s.n > from && matches!(s.state, StepState::Todo | StepState::Doing));
        if let Some(step) = next {
            step.state = StepState::Doing;
            task.view.current = Some(step.n);
            task.view.status = TaskStatus::Running;
        } else {
            task.view.current = None;
            task.view.status = TaskStatus::Done;
        }
        task.resumes = 0;
        nudges()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&task.view.id);
    }

    fn step_done(&self, bot: &BotId, args: &Value) -> Result<String, String> {
        let mut task = self.task_for_step(bot)?;
        let Some(step) = task.view.current_step().cloned() else {
            return Err("The task has no step left to do.".to_owned());
        };
        match step.state {
            StepState::Attempted => {
                return Err("This step's action may have gone through before oxbot stopped: look on the site, then call step_check.".to_owned());
            }
            StepState::Doing | StepState::Waiting => {}
            _ => return Err(format!("Step {} isn't open.", step.n)),
        }
        if step.kind == StepKind::Act && step.attempted_ms.is_none() {
            // Its action never ran through oxbot's gate with the person's
            // OK: it isn't done, whatever the page says.
            return Err(
                "This step changes something outside, and its action hasn't run: do it yourself on the page (click the button; the person is asked first), then call step_done. If it can't be done, call step_failed."
                    .to_owned(),
            );
        }
        if says_not_done(tools::text_arg(args, "note")) {
            return Err(
                "Your note says it wasn't done. Call step_failed with why, or change the plan with revise_plan."
                    .to_owned(),
            );
        }
        let needs_page = matches!(step.kind, StepKind::Act | StepKind::Check);
        let evidence = self.evidence(bot, args, needs_page)?;
        if let Some(s) = task.view.steps.iter_mut().find(|s| s.n == step.n) {
            s.state = StepState::Done;
            s.evidence = Some(evidence);
            s.why = None;
        }
        Self::advance(&mut task);
        self.put_task(&mut task);
        Ok(format!(
            "Step {} done.\n{}\n{}",
            step.n,
            render(&task.view),
            next_line(&task.view)
        ))
    }

    fn step_failed(&self, bot: &BotId, args: &Value) -> Result<String, String> {
        let mut task = self.task_for_step(bot)?;
        let why = clip(tools::text_arg(args, "why"), MAX_TITLE * 2);
        let Some(n) = task.view.current else {
            return Err("The task has no step left to do.".to_owned());
        };
        if let Some(s) = task.view.steps.iter_mut().find(|s| s.n == n) {
            s.state = StepState::Failed;
            s.why = Some(why);
        }
        task.view.status = TaskStatus::Failed;
        self.put_task(&mut task);
        Ok(format!(
            "The task stopped at step {n}.\n{}\nTell the person what happened, in a line or two. If another way could work, call revise_plan now: it opens the task again.",
            render(&task.view)
        ))
    }

    fn step_check(&self, bot: &BotId, args: &Value) -> Result<String, String> {
        let mut task = self.task_for_step(bot)?;
        let Some(step) = task.view.current_step().cloned() else {
            return Err("The task has no step left to do.".to_owned());
        };
        if step.state != StepState::Attempted {
            return Err(format!(
                "Step {} has nothing to check; carry on with it.",
                step.n
            ));
        }
        let found = args.get("found").and_then(Value::as_bool).unwrap_or(false);
        if found {
            let evidence = self.evidence(bot, args, true)?;
            if let Some(s) = task.view.steps.iter_mut().find(|s| s.n == step.n) {
                s.state = StepState::Done;
                s.evidence = Some(evidence);
                s.why = None;
            }
            Self::advance(&mut task);
            self.put_task(&mut task);
            return Ok(format!(
                "Step {} went through before the restart: it's done.\n{}\n{}",
                step.n,
                render(&task.view),
                next_line(&task.view)
            ));
        }
        let note = clip(tools::text_arg(args, "note"), MAX_TITLE * 2);
        if let Some(s) = task.view.steps.iter_mut().find(|s| s.n == step.n) {
            s.state = StepState::Doing;
            s.attempted_ms = None;
            s.why = Some(format!("Not found after a restart: {note}"));
        }
        self.put_task(&mut task);
        Ok(format!(
            "It didn't go through: do step {} again (the person is asked again).\n{}",
            step.n,
            render(&task.view)
        ))
    }

    fn revise_plan(&self, bot: &BotId, args: &Value) -> Result<String, String> {
        let why = clip(tools::text_arg(args, "why"), MAX_TITLE * 2);
        // A task that just failed can go on another way.
        let mut task = match self.open_task_of(bot) {
            Some(t) => t,
            None => match self.store.latest_task(bot.as_str()).ok().flatten() {
                Some(t) if t.view.status == TaskStatus::Failed && self.task_plans_on() => t,
                _ => {
                    return Err("You have no task plan open. Start one with start_task.".to_owned());
                }
            },
        };
        if task
            .view
            .current_step()
            .is_some_and(|s| s.state == StepState::Attempted)
        {
            return Err(
                "First check whether the last action went through (step_check).".to_owned(),
            );
        }
        let kept: Vec<TaskStep> = task
            .view
            .steps
            .iter()
            .filter(|s| matches!(s.state, StepState::Done | StepState::Skipped))
            .cloned()
            .collect();
        let first = task.view.steps.iter().map(|s| s.n).max().unwrap_or(0) + 1;
        let mut fresh = read_steps(args, first)?;
        if kept.len() + fresh.len() > MAX_STEPS {
            return Err(format!(
                "Plan at most {MAX_STEPS} steps in all; group small ones."
            ));
        }
        fresh[0].state = StepState::Doing;
        task.view.current = Some(fresh[0].n);
        task.view.steps = kept.into_iter().chain(fresh).collect();
        task.view.status = TaskStatus::Running;
        task.view.resume_at_ms = None;
        task.view.revision += 1;
        task.view.revised = Some(why);
        task.resumes = 0;
        nudges()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&task.view.id);
        self.put_task(&mut task);
        tracing::info!(bot = %bot, revision = task.view.revision, "changed its task plan");
        Ok(format!(
            "The plan changed; the person sees why.\n{}\n{}",
            render(&task.view),
            next_line(&task.view)
        ))
    }

    fn wait_until(&self, bot: &BotId, args: &Value) -> Result<String, String> {
        let mut task = self.task_for_step(bot)?;
        let Some(step) = task.view.current_step().cloned() else {
            return Err("The task has no step left to do.".to_owned());
        };
        if step.kind != StepKind::Wait {
            return Err("Only a wait step waits: add one with revise_plan.".to_owned());
        }
        let at = crate::schedule::local_at_ms(tools::text_arg(args, "at"), &*self.config.zone)?;
        let now = crate::store::now_ms_pub();
        if at <= now {
            return Err(
                "That time has passed: give a time to come, in the home's time.".to_owned(),
            );
        }
        if at - now > MAX_WAIT_MS {
            return Err("A task waits at most 90 days.".to_owned());
        }
        let why = clip(tools::text_arg(args, "why"), MAX_TITLE * 2);
        let when = crate::schedule::when(at, &*self.config.zone);
        if let Some(s) = task.view.steps.iter_mut().find(|s| s.n == step.n) {
            s.state = StepState::Waiting;
            s.why = Some(if why.is_empty() {
                format!("until {when}")
            } else {
                format!("until {when}: {why}")
            });
        }
        task.view.status = TaskStatus::WaitingTime;
        task.view.resume_at_ms = Some(at);
        self.put_task(&mut task);
        tracing::info!(bot = %bot, at, "a task waits");
        Ok(format!(
            "The task waits until {when}; you'll be woken then to go on.\n{}\nStop now: tell the person in one line.",
            render(&task.view)
        ))
    }

    /// The plan step `bot` is on, for its cards: "Step 4: Submit the claim".
    pub(super) fn task_step_words(&self, bot: &BotId) -> Option<String> {
        let task = self.open_task_of(bot)?;
        let step = task.view.current_step()?;
        Some(format!("Step {}: {}", step.n, step.text))
    }

    /// Before a card for an action of `bot`: refused while the step it's
    /// on ran its action before a restart and hasn't been checked.
    pub(super) fn task_act_refusal(&self, bot: &BotId) -> Option<String> {
        let task = self.open_task_of(bot)?;
        let step = task.view.current_step()?;
        (step.state == StepState::Attempted).then(|| {
            format!(
                "Step {}'s action ran before oxbot stopped and may have gone through. Look on the site first, then call step_check; don't do it again before that.",
                step.n
            )
        })
    }

    /// An action of `bot` the person allowed on a card just ran: the step
    /// it's on, if it changes something outside, is marked attempted until
    /// the bot shows it went through.
    pub(super) fn task_action_ran(&self, bot: &BotId) {
        let Some(mut task) = self.open_task_of(bot) else {
            return;
        };
        let Some(n) = task.view.current else { return };
        let now = crate::store::now_ms_pub();
        let marked = task
            .view
            .steps
            .iter_mut()
            .find(|s| s.n == n)
            .is_some_and(|s| {
                if s.kind == StepKind::Act && s.state == StepState::Doing {
                    s.attempted_ms = Some(now);
                    true
                } else {
                    false
                }
            });
        if marked {
            self.put_task(&mut task);
        }
    }

    /// After a turn of `bot` (`ok`: it ended well; `quiet`: something else
    /// goes next, a queued message or a check-in): its task's step left
    /// open is sent back to it. Returns whether it was.
    pub(super) fn task_after_turn(
        self: &Arc<Self>,
        bot: &BotId,
        ok: bool,
        quiet: bool,
        seq: u64,
    ) -> bool {
        // Cut short by oxbot stopping: the task stays running and goes on
        // after the restart.
        if self.stopping.load(std::sync::atomic::Ordering::SeqCst) {
            return false;
        }
        let Some(mut task) = self.open_task_of(bot) else {
            return false;
        };
        if task.view.status != TaskStatus::Running {
            return false;
        }
        // The current step: an attempted action still needs its check.
        let Some(step) = task.view.current_step().cloned() else {
            return false;
        };
        // Stopped, failed, or the step needs the person: the task waits for
        // them (and doesn't go on by itself after a restart).
        if !ok || step.kind == StepKind::Ask {
            task.view.status = TaskStatus::WaitingPerson;
            if step.kind == StepKind::Ask
                && let Some(s) = task.view.steps.iter_mut().find(|s| s.n == step.n)
            {
                s.state = StepState::Waiting;
            }
            self.put_task(&mut task);
            return false;
        }
        if quiet {
            return false;
        }
        let tries = {
            let mut map = nudges().lock().unwrap_or_else(PoisonError::into_inner);
            let n = map.entry(task.view.id.clone()).or_insert(0);
            *n += 1;
            *n
        };
        if tries > MAX_NUDGES {
            // It keeps stopping short: the person decides.
            task.view.status = TaskStatus::WaitingPerson;
            self.put_task(&mut task);
            return false;
        }
        let text = format!(
            "[oxbot] Your task \"{}\" isn't finished. Carry on with it now. If the step can't be done, call step_failed; if the plan no longer fits, call revise_plan; if it needs the person, ask them in one short question.\n{}\n{}",
            task.view.title,
            render(&task.view),
            next_line(&task.view)
        );
        let origin: ChainOrigin = serde_json::from_str(&task.origin).unwrap_or_default();
        let hub = Arc::clone(self);
        let bot = bot.clone();
        tracing::info!(bot = %bot, tries, "its task step is open; sending it back");
        tokio::spawn(async move {
            if let Err(err) = hub.continue_task(&bot, origin, seq, &text).await {
                tracing::info!(bot = %bot, %err, "couldn't send its task back");
            }
        });
        true
    }

    /// At start-up: tasks that were running when oxbot stopped go on by
    /// themselves.
    pub(super) fn resume_tasks(self: &Arc<Self>) {
        if !self.task_plans_on() {
            return;
        }
        // Only tasks left from before this start: one a bot starts now is
        // its own turn's.
        let started = crate::store::now_ms_pub();
        let hub = Arc::downgrade(self);
        tokio::spawn(async move {
            tokio::time::sleep(RESUME_AFTER).await;
            let Some(hub) = hub.upgrade() else { return };
            for task in hub.store.open_tasks().unwrap_or_default() {
                if task.view.status == TaskStatus::Running && task.view.updated_ms < started {
                    hub.go_on_with(task, "oxbot restarted while you were on it");
                }
            }
        });
    }

    /// Each minute (the scheduler): waiting tasks whose time came go on.
    pub fn wake_tasks(self: &Arc<Self>, now: i64) {
        if !self.task_plans_on() {
            return;
        }
        for mut task in self.store.open_tasks().unwrap_or_default() {
            if task.view.status != TaskStatus::WaitingTime
                || task.view.resume_at_ms.is_none_or(|at| at > now)
            {
                continue;
            }
            // The wait step is done: its time came.
            if let Some(n) = task.view.current
                && let Some(s) = task.view.steps.iter_mut().find(|s| s.n == n)
            {
                s.state = StepState::Done;
                s.evidence = Some(StepEvidence {
                    note: s.why.take().unwrap_or_else(|| "Waited".to_owned()),
                    url: None,
                    page: None,
                });
            }
            task.view.resume_at_ms = None;
            Self::advance(&mut task);
            self.put_task(&mut task);
            if task.view.status == TaskStatus::Running {
                self.go_on_with(task, "the time it waited for came");
            }
        }
    }

    /// Starts a turn of `task`'s bot that goes on with it, with a line in
    /// the chat; gives up after [`MAX_RESUMES`] tries without progress.
    fn go_on_with(self: &Arc<Self>, mut task: TaskRecord, reason: &str) {
        let Ok(bot) = BotId::new(&task.view.bot) else {
            return;
        };
        if self.bot(bot.as_str()).is_err() {
            return;
        }
        task.resumes += 1;
        if task.resumes > MAX_RESUMES {
            task.view.status = TaskStatus::Failed;
            task.view.revised = Some("It kept stopping before it got further".to_owned());
            self.put_task(&mut task);
            let _ = self.record(
                &bot,
                EventKind::Note {
                    text: format!(
                        "Stopped \"{}\": it kept stopping before it got further.",
                        task.view.title
                    ),
                },
            );
            return;
        }
        self.put_task(&mut task);
        let step = task.view.current.unwrap_or(0);
        let Ok(note) = self.record(
            &bot,
            EventKind::Note {
                text: format!("Going on with \"{}\" at step {step}.", task.view.title),
            },
        ) else {
            return;
        };
        let text = format!(
            "[oxbot] Go on with your task \"{}\": {reason}. Start from the step you're on; steps marked done are done.\n{}\n{}",
            task.view.title,
            render(&task.view),
            next_line(&task.view)
        );
        let origin: ChainOrigin = serde_json::from_str(&task.origin).unwrap_or_default();
        tracing::info!(bot = %bot, step, reason, "going on with a task");
        // A bot busy with something else gets the task once it's free.
        let hub = Arc::clone(self);
        tokio::spawn(async move {
            for _ in 0..BUSY_TRIES {
                match hub
                    .continue_task(&bot, origin.clone(), note.seq, &text)
                    .await
                {
                    Err(super::HubError::Busy(_)) => tokio::time::sleep(BUSY_WAIT).await,
                    Err(err) => {
                        tracing::info!(bot = %bot, %err, "couldn't go on with a task");
                        return;
                    }
                    Ok(_) => return,
                }
            }
            tracing::info!(bot = %bot, "still busy; the task goes on with its next message");
        });
    }

    /// When the soonest waiting task goes on: a sleeping cloud home is
    /// woken for it.
    pub(super) fn next_task_wake(&self) -> Option<i64> {
        if !self.task_plans_on() {
            return None;
        }
        self.store.next_task_wake().ok().flatten()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plans for several tasks, as a model might write them: which the home
    /// takes, and which it sends back saying why.
    #[test]
    fn plans_sign_in_on_their_own_and_lead_to_the_action() {
        let plan = |steps: &[(&str, &str)]| {
            let steps: Vec<_> = steps.iter().map(|(k, t)| serde_json::json!({"kind": k, "text": t})).collect();
            plan_problem(&read_steps(&serde_json::json!({ "steps": steps }), 1).unwrap())
        };
        // A claim, as it should be: sign in, get there, fill in, submit, check.
        assert_eq!(
            plan(&[
                ("do", "Sign in to RBC Insurance"),
                ("do", "Open the health claim form"),
                ("do", "Fill in the wrist brace claim for Divit"),
                ("act", "Submit the claim"),
                ("check", "See the confirmation number"),
            ]),
            None
        );
        // A cart: sign in, find it, add it, check the cart.
        assert_eq!(
            plan(&[
                ("do", "Log in to walmart.ca"),
                ("do", "Find the 2L milk"),
                ("act", "Add it to the cart"),
                ("check", "See it in the cart"),
            ]),
            None
        );
        // A lookup: no action, any length.
        assert_eq!(plan(&[("do", "Find the library's opening hours")]), None);
        // What happened today: one step that signs in and submits.
        let said = plan(&[("act", "Sign in to RBC Insurance and submit the claim for Divit")]).unwrap();
        assert!(said.contains("signing in its own step"), "{said}");
        // Signing in joined to more, even with the action apart.
        let said = plan(&[
            ("do", "Log in, then open the claim form"),
            ("do", "Fill it in"),
            ("act", "Submit"),
        ])
        .unwrap();
        assert!(said.contains("signing in its own step"), "{said}");
        // An action with too little before it.
        let said = plan(&[("do", "Sign in to the dentist's site"), ("act", "Book the cleaning")]).unwrap();
        assert!(said.contains("needs its steps"), "{said}");
        // Work left after the action: the plan leads to it instead.
        let said = plan(&[
            ("do", "Sign in to the bank"),
            ("act", "Send the transfer"),
            ("do", "Look up next month's bills"),
            ("check", "See the transfer listed"),
        ])
        .unwrap();
        assert!(said.contains("Plan toward the action"), "{said}");
        // Checking after the action is fine, more than once.
        assert_eq!(
            plan(&[
                ("do", "Sign in to the school portal"),
                ("do", "Fill in the field trip form"),
                ("act", "Send the form"),
                ("check", "See it marked sent"),
                ("check", "See the confirmation email"),
            ]),
            None
        );
    }

    #[test]
    fn steps_need_a_kind_and_are_numbered_from_the_first() {
        let args = serde_json::json!({"steps": [
            {"kind": "do", "text": "Read the receipt"},
            {"kind": "act", "text": "Submit the claim"},
            {"kind": "", "text": "  "},
        ]});
        let steps = read_steps(&args, 4).unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!((steps[0].n, steps[1].n), (4, 5));
        assert_eq!(steps[1].kind, StepKind::Act);
        let bad = serde_json::json!({"steps": [{"kind": "maybe", "text": "Pay"}]});
        assert!(read_steps(&bad, 1).unwrap_err().contains("needs a kind"));
    }

    #[test]
    fn a_note_that_says_it_failed_isnt_done() {
        assert!(says_not_done("Submission requires user approval/sign-in."));
        assert!(says_not_done("Form submission could not be completed"));
        assert!(!says_not_done("Confirmation CLM-20931"));
    }

    #[test]
    fn the_task_shows_the_step_its_on() {
        let args = serde_json::json!({"steps": [
            {"kind": "do", "text": "Read the receipt"},
            {"kind": "check", "text": "See the claim listed"},
        ]});
        let mut steps = read_steps(&args, 1).unwrap();
        steps[0].state = StepState::Done;
        steps[0].evidence = Some(StepEvidence {
            note: "$185.40".to_owned(),
            ..Default::default()
        });
        steps[1].state = StepState::Doing;
        let task = TaskView {
            id: "t".to_owned(),
            bot: "b".to_owned(),
            title: "Claim".to_owned(),
            status: TaskStatus::Running,
            steps,
            current: Some(2),
            revised: None,
            revision: 0,
            resume_at_ms: None,
            created_ms: 0,
            updated_ms: 0,
        };
        let text = render(&task);
        assert!(text.contains("[x] 1. (do) Read the receipt — $185.40"));
        assert!(text.contains("▶ [>] 2. (check) See the claim listed"));
        assert!(next_line(&task).starts_with("Now step 2: See the claim listed."));
    }
}
