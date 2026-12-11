//! Approval cards ("red cards"): deciding an engine's permission requests
//! by policy, asking the person the turn acts for, and who may answer.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use oxbot_browser::{MCP_SERVER_NAME, UidCheck};
use oxbot_protocol::{Answer, Approval, ApprovalKind, EventKind, Outcome, ScheduleEdit, ServerMsg};
use serde_json::Value;
use tokio::sync::oneshot;

use super::{Hub, HubError, lock};
use crate::bot::{Bot, Viewer};
use crate::engine::trust::HOST_TOOL_PREFIX;
use crate::engine::{Decision, GateMode, PermissionRequest};
use crate::id::BotId;
use crate::policy::{self, PageFacts, Verdict};
use crate::tools::{SIGN_IN_TOOL, TOOL_SERVER_NAME};

impl Hub {
    /// Whether `viewer` may see (and answer) approval card `id`: the home computer,
    /// the person the card's turn acts for, or (on a bot shared with picked
    /// people) its owner and those people.
    #[must_use]
    pub fn approval_visible(&self, id: u64, viewer: &Viewer) -> bool {
        let card = lock(&self.approvals)
            .get(&id)
            .map(|(a, asker, _)| (a.bot.clone(), asker.clone(), a.also.clone(), a.kid));
        let viewer = self.resolve(viewer);
        card.is_some_and(|(bot, asker, also, kid)| {
            let theirs = asker.is_some() && viewer.id == asker;
            // A kid's card: every administrator, never the kid.
            let parent = kid && viewer.admin;
            (viewer.home_computer || theirs || parent || viewer.is_member(&also))
                && self.bot_for(&bot, &viewer).is_ok()
        })
    }

    /// `viewer` answered card `id`. "Always allow" also saves the card's
    /// rule first, and only if the card offers it to them (see
    /// [`Hub::can_always`]); otherwise the card stays open. Returns whether
    /// the card was open and theirs to answer.
    ///
    /// # Errors
    /// [`HubError::NotAllowed`] if "Always allow" isn't theirs to give, or
    /// the rule couldn't be saved.
    pub fn answer_as(&self, id: u64, answer: Answer, viewer: &Viewer) -> Result<bool, HubError> {
        self.answer_with(id, answer, None, viewer)
    }

    /// Like [`Hub::answer_as`]; on a schedule card, `edit` is the schedule
    /// as `viewer` changed it before pressing Create. It's checked first:
    /// a rule or task that isn't valid leaves the card open.
    ///
    /// # Errors
    /// As [`Hub::answer_as`], or what's wrong with the changed schedule.
    pub fn answer_with(
        &self,
        id: u64,
        answer: Answer,
        edit: Option<ScheduleEdit>,
        viewer: &Viewer,
    ) -> Result<bool, HubError> {
        if !self.approval_visible(id, viewer) {
            return Ok(false);
        }
        if let Some(edit) = edit {
            let kind = lock(&self.approvals).get(&id).map(|(a, _, _)| a.kind);
            if kind == Some(ApprovalKind::Schedule) && answer == Answer::AllowOnce {
                let edit = super::schedules::checked_edit(&edit)?;
                lock(&self.scheduler.edits).insert(id, edit);
            }
        }
        if answer == Answer::AlwaysAllow {
            // The card as oxbot stored it, not as the client describes it.
            let card = lock(&self.approvals).get(&id).map(|(a, _, _)| a.clone());
            let Some(card) = card else {
                return Ok(false);
            };
            self.add_rule_from(&card, viewer)?;
        }
        Ok(self.answer(id, answer))
    }

    /// The user answered an approval card. Returns whether it was still open.
    pub fn answer(&self, id: u64, answer: Answer) -> bool {
        let entry = lock(&self.approvals).remove(&id);
        let Some((_, _, tx)) = entry else {
            lock(&self.scheduler.edits).remove(&id);
            return false;
        };
        if answer != Answer::AllowOnce {
            lock(&self.scheduler.edits).remove(&id);
        }
        let _ = tx.send(answer);
        let _ = self.updates.send(ServerMsg::ApprovalResolved { id });
        true
    }

    /// Approval cards still waiting for the user.
    #[must_use]
    pub fn pending_approvals(&self) -> Vec<Approval> {
        lock(&self.approvals)
            .values()
            .map(|(a, _, _)| a.clone())
            .collect()
    }

    /// Says no to every open card for `bot` because its person sent a
    /// message instead (see [`Hub::send_for`]): the bot is told to read it.
    pub(super) fn deny_for_message(&self, bot: &BotId) {
        let ids: Vec<u64> = lock(&self.approvals)
            .iter()
            .filter(|(_, (a, _, _))| a.bot == bot.as_str() && a.kind != ApprovalKind::KidMessage)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            lock(&self.answered_by_message).insert(id);
            if !self.answer(id, Answer::Deny) {
                lock(&self.answered_by_message).remove(&id);
            }
        }
    }

    /// Denies every open card for `bot` (its turn ended or was cancelled).
    pub(super) fn deny_open_approvals(&self, bot: &BotId) {
        let ids: Vec<(u64, bool)> = lock(&self.approvals)
            .iter()
            // A kid's message waiting for an administrator isn't the turn's.
            .filter(|(_, (a, _, _))| a.bot == bot.as_str() && a.kind != ApprovalKind::KidMessage)
            .map(|(id, (a, _, _))| (*id, is_notice(a.kind)))
            .collect();
        for (id, notice) in ids {
            // A notice closed by oxbot: nobody pressed Stop.
            if notice {
                lock(&self.notices_closed).insert(id);
            }
            if !self.answer(id, Answer::Deny) && notice {
                lock(&self.notices_closed).remove(&id);
            }
        }
    }

    /// `bot`'s engine asks whether it may run a tool: decide, maybe ask the
    /// user, then answer the engine.
    pub(super) async fn permission(self: Arc<Self>, bot: BotId, request: PermissionRequest) {
        let mode = self
            .runtimes
            .lock()
            .await
            .get(&bot)
            .map_or(GateMode::Live, |r| r.gate_mode);
        // In a practice run oxbot's own tools run (the hub answers them
        // with what it records), so the bot gets a normal result.
        // File tools inside the bot's own folder run. A
        // practice run's folder is its own copy,
        // deleted when it ends, so its files are written as live.
        let inside = self
            .run_bot(bot.as_str())
            .is_ok_and(|b| policy::file_call_inside(&request.tool, &request.input, &b.work_dir()));
        let decision =
            if inside || (mode == GateMode::DryRun && request.tool.starts_with(HOST_TOOL_PREFIX)) {
                Decision::Allow
            } else {
                match self.decide_permission(&bot, &request, mode).await {
                    Ok(decision) => decision,
                    Err(err) => Decision::Deny(format!("oxbot couldn't check this: {err}")),
                }
            };
        request.reply.send(decision);
    }

    /// The gate's decision for `request`. In a practice run (`mode`) a
    /// tool that would need the person's OK is only recorded: no card, and
    /// no "Always allow" rule is used.
    #[allow(
        clippy::too_many_lines,
        reason = "the gate's one walk from a request to its decision, each check in turn"
    )]
    async fn decide_permission(
        self: &Arc<Self>,
        bot_id: &BotId,
        request: &PermissionRequest,
        mode: GateMode,
    ) -> Result<Decision, HubError> {
        let bot = self.run_bot(bot_id.as_str())?;
        let uses_browser = request
            .tool
            .starts_with(&format!("mcp__{MCP_SERVER_NAME}__"))
            || request.tool == format!("mcp__{TOOL_SERVER_NAME}__{SIGN_IN_TOOL}");
        // Fail closed: a practice run browses only behind its guard.
        if mode == GateMode::DryRun
            && let Some(no) = self.trial_browser_refusal(bot_id, &request.tool).await
        {
            return Ok(no);
        }
        if let Some(no) = self.plan_first_refusal(bot_id, uses_browser, mode).await {
            return Ok(no);
        }
        if uses_browser && !self.take_browser(bot_id).await? {
            return Ok(Decision::Deny(
                "Your turn ended while you waited for the browser.".to_owned(),
            ));
        }

        let (page, mut labels) = self.labels_of(bot_id, &request.input).await;
        let page_url = page.as_ref().map(|(_, url)| url.as_str());
        if let Some(no) = self.steps_gate(bot_id, request, mode, page_url)? {
            return Ok(no);
        }
        let browser = self.browser_of(&bot);
        if let Some(shared) = &browser
            && let Some(no) = self
                .check_label_live(&shared.browser, request, page_url, &mut labels)
                .await
        {
            return Ok(Decision::Deny(no));
        }
        let facts = match &browser {
            Some(shared) if policy::needs_facts(&request.tool) => shared
                .browser
                .inspect(page_url, &policy::facts_script(&request.input))
                .await
                .map(|v| PageFacts::from_value(&v)),
            _ => None,
        };
        let element = match (
            &browser,
            click_label(&request.tool, &request.input, &labels),
        ) {
            (Some(shared), Some(label)) if policy::wants_element_facts(label) => {
                let (role, name) = policy::role_and_name(label);
                let found = shared.browser.describe(page_url, role, name).await;
                policy::strictest(label, &found).cloned()
            }
            _ => None,
        };
        let tab = browser.as_ref().map(|shared| Arc::clone(&shared.browser));
        let ctx = policy::Context {
            work_dir: &bot.work_dir(),
            page_url,
            facts: facts.as_ref(),
            element: element.as_ref(),
        };
        let verdict = policy::decide(&request.tool, &request.input, ctx, |uid| {
            labels.get(uid).cloned()
        });
        let account = policy::call_account_action(&request.tool, &request.input, ctx, |uid| {
            labels.get(uid).cloned()
        });
        if mode == GateMode::DryRun {
            let label = click_label(&request.tool, &request.input, &labels);
            return self.trial_gate(&bot, request, &verdict, page_url, label, element.as_ref());
        }
        match verdict {
            Verdict::Allow => {
                if self.browse_first(bot_id, request, page_url, &labels).await {
                    return Ok(Decision::Deny(BROWSE_FIRST.to_owned()));
                }
                let decision = self
                    .run_allowed(&bot, account, page_url, request.quiet)
                    .await?;
                if matches!(decision, Decision::Allow) {
                    self.pace_visit(&request.tool, &request.input, page_url)
                        .await;
                }
                Ok(decision)
            }
            Verdict::Deny(message) => {
                self.record(
                    bot_id,
                    EventKind::Blocked {
                        message: format!("oxbot refused: {message}"),
                    },
                )?;
                Ok(Decision::Deny(message))
            }
            Verdict::Ask(mut ask) => {
                // A task step whose action may have gone through before a
                // restart is checked before it runs again (see `tasks`).
                if let Some(no) = self.task_act_refusal(bot_id) {
                    return Ok(Decision::Deny(no));
                }
                // The card says what it sends: the form's filled boxes,
                // read from the page, and the bot's plan step.
                if !request.quiet {
                    if matches!(ask.kind, ApprovalKind::Change | ApprovalKind::Upload)
                        && let (Some(shared), Some(label)) = (
                            &browser,
                            click_label(&request.tool, &request.input, &labels),
                        )
                    {
                        let (role, name) = policy::role_and_name(label);
                        ask.sending = shared
                            .browser
                            .form_summary(page_url, role, name)
                            .await
                            .into_iter()
                            .map(|(label, value)| oxbot_protocol::SentField { label, value })
                            .collect();
                    }
                    ask.step = self.task_step_words(bot_id);
                }
                let decision = self
                    .ask_verdict(&bot, ask, request, tab.as_deref(), page.clone())
                    .await?;
                if matches!(decision, Decision::Allow) {
                    self.task_action_ran(bot_id);
                    self.pace_visit(&request.tool, &request.input, page_url)
                        .await;
                }
                Ok(decision)
            }
        }
    }

    /// Waits so a browser call keeps to the site's pace
    /// ([`super::pace`]): the site is the page a load goes to, or the
    /// page the bot is on.
    async fn pace_visit(&self, tool: &str, input: &Value, page_url: Option<&str>) {
        let Some(step) = super::pace::Step::of(tool) else {
            return;
        };
        // read_sites loads several sites at once: each keeps its pace
        // (waiting until each may be visited, so in all about as long as
        // the longest wait).
        if let Some(urls) = input.get("urls").and_then(Value::as_array) {
            let sites: std::collections::BTreeSet<String> = urls
                .iter()
                .filter_map(Value::as_str)
                .filter_map(oxbot_browser::web_host)
                .map(|h| oxbot_browser::site_of(&h))
                .collect();
            for site in &sites {
                self.pacer.wait(site, step, self.config.pace).await;
            }
            return;
        }
        let target = match step {
            super::pace::Step::Load => input.get("url").and_then(Value::as_str),
            super::pace::Step::Act => page_url,
        };
        let Some(host) = target.and_then(oxbot_browser::web_host) else {
            return;
        };
        self.pacer
            .wait(&oxbot_browser::site_of(&host), step, self.config.pace)
            .await;
    }

    /// The page `bot_id` is on, and the labels of the elements `input`
    /// names (the uid it clicks, the fields it fills), from its element
    /// book.
    async fn labels_of(
        &self,
        bot_id: &BotId,
        input: &Value,
    ) -> (Option<(String, String)>, HashMap<String, String>) {
        let runtimes = self.runtimes.lock().await;
        let r = runtimes.get(bot_id);
        let labels: HashMap<String, String> = r
            .map(|r| {
                request_uids(input)
                    .filter_map(|uid| Some((uid.to_owned(), r.elements.describe(uid)?.to_owned())))
                    .collect()
            })
            .unwrap_or_default();
        (r.and_then(|r| r.page.clone()), labels)
    }

    /// A call the policy lets run. One that acts for the account (adding
    /// to a cart) runs only once the browser is signed in to the site, or
    /// it lands in a guest cart only oxbot's Chrome sees (a card checks the
    /// same in [`Hub::ask_verdict`]).
    async fn run_allowed(
        &self,
        bot: &Bot,
        account: Option<policy::AccountAction>,
        page_url: Option<&str>,
        quiet: bool,
    ) -> Result<Decision, HubError> {
        if let Some(action) = account
            && let Some(no) = self.sign_in_before(bot, action, page_url, quiet).await
        {
            return Ok(no);
        }
        Ok(Decision::Allow)
    }

    /// Checks the element a browser call names before oxbot judges it.
    /// Its label came from text the browser tool returned, which a page
    /// (or the bot's own typing) can shape, so oxbot asks the browser what
    /// the uid really is: one from an earlier snapshot of a page that has
    /// changed is refused (the call would fail; the bot takes a fresh
    /// snapshot), and a label that isn't the element's own role and name,
    /// or that the live page no longer shows, is dropped, so the click asks
    /// as one oxbot can't name. If oxbot can't ask about the uid, a click
    /// on a label that would run is checked by name on the page instead.
    /// Not in the end-to-end test mode, whose stand-in browser tool makes
    /// up its snapshots.
    async fn check_label_live(
        &self,
        browser: &oxbot_browser::Browser,
        request: &PermissionRequest,
        page_url: Option<&str>,
        labels: &mut HashMap<String, String>,
    ) -> Option<String> {
        let (tool, input) = (request.tool.as_str(), &request.input);
        if self.config.e2e {
            return None;
        }
        if tool.starts_with(&format!("mcp__{MCP_SERVER_NAME}__"))
            && let Some(uid) = input.get("uid").and_then(Value::as_str)
        {
            // A list's selection box (Gmail's, beside each email) named like
            // its row: ticking it only selects. The bot is pointed at the row
            // that opens it, rather than the person asked about a tick.
            if tool.ends_with("click")
                && let Some(hint) = labels.get(uid).and_then(|l| row_for_checkbox(l, uid, labels))
            {
                tracing::info!(uid, "clicked a list's selection box: pointed at its row");
                return Some(hint);
            }
            match browser.uid_check(uid).await {
                Some(UidCheck::Gone) => {
                    tracing::info!(uid, "a uid from an earlier snapshot: refused");
                    return Some(STALE_UID.to_owned());
                }
                Some(UidCheck::Live { role, name, shown }) => {
                    // An element oxbot didn't learn from a snapshot: the
                    // page names it, so the click is judged like any other.
                    if shown && !labels.contains_key(uid) {
                        let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
                        labels.insert(
                            uid.to_owned(),
                            format!("{role} \"{}\"", name.replace('"', "'")),
                        );
                        return None;
                    }
                    // Not visible: the bot is told so, rather than the
                    // person asked about something they can't see.
                    if !shown {
                        tracing::info!(uid, %role, "aims at an element the page doesn't show: refused");
                        return Some(HIDDEN_UID.to_owned());
                    }
                    if let Some(label) = labels.get(uid).cloned() {
                        // A label with no name is its role alone ("gridcell").
                        let (label_role, label_name) = if label.contains('"') {
                            policy::role_and_name(&label)
                        } else {
                            (label.trim(), "")
                        };
                        let same_kind = same_role(label_role, &role);
                        // The snapshot gave it no name (a list's cell, as in
                        // Gmail; a calendar's row of days), the page shows the
                        // same kind of element and names it: judged by the
                        // page's name, like any other (a change word still asks).
                        if shown
                            && same_kind
                            && label_name.trim().is_empty()
                            && !name.trim().is_empty()
                        {
                            let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
                            labels.insert(uid.to_owned(), format!("{role} \"{}\"", name.replace('"', "'")));
                            return None;
                        }
                        if !shown || !same_kind || !same_name(label_name, &name) {
                            tracing::info!(
                                target = %label,
                                live_role = %role,
                                live_name = %name.chars().take(60).collect::<String>(),
                                shown,
                                "the page doesn't show what the snapshot named: asking"
                            );
                            labels.remove(uid);
                        }
                    }
                    return None;
                }
                None => {}
            }
        }
        let (Some(label), Some(url)) = (click_label(tool, input, labels), page_url) else {
            return None;
        };
        if !matches!(
            policy::classify_at(Some(label), None, page_url),
            policy::Click::Plain | policy::Click::Query
        ) && !policy::wants_element_facts(label)
        {
            return None;
        }
        let (role, name) = policy::role_and_name(label);
        let (role, name) = (role.to_owned(), name.to_owned());
        if browser.count_named(url, &role, &name).await == Some(0) {
            tracing::info!(target = %label, "the page doesn't show what the snapshot named: asking");
            if let Some(uid) = input.get("uid").and_then(Value::as_str) {
                labels.remove(uid);
            }
        }
        None
    }

    /// Several steps at once (`page_steps`, `browse`): on any website on
    /// the internet. `Some` refusal for one anywhere else.
    fn steps_gate(
        &self,
        bot_id: &BotId,
        request: &PermissionRequest,
        mode: GateMode,
        page_url: Option<&str>,
    ) -> Result<Option<Decision>, HubError> {
        let several = [policy::PAGE_STEPS_TOOL, policy::BROWSE_TOOL]
            .iter()
            .any(|t| request.tool == crate::tools::full_name(t));
        if !several || mode != GateMode::Live {
            return Ok(None);
        }
        let no = if request.tool == crate::tools::full_name(policy::BROWSE_TOOL) {
            super::scripts::browse_not_allowed(request.input["start"].as_str(), page_url)
        } else {
            super::scripts::steps_not_allowed(page_url)
        };
        let Some(no) = no else {
            return Ok(None);
        };
        self.record(
            bot_id,
            EventKind::Blocked {
                message: format!("oxbot refused: {no}"),
            },
        )?;
        Ok(Some(Decision::Deny(no)))
    }

    /// A call the policy says needs the person's OK: a program's card; for
    /// an account action on a site the browser isn't signed in to, the
    /// sign-in card first (see [`Hub::sign_in_before`]); an Always rule, or
    /// (asked quietly, one step of a batch) what would be asked; else the
    /// card.
    async fn ask_verdict(
        &self,
        bot: &Bot,
        ask: policy::Ask,
        request: &PermissionRequest,
        tab: Option<&oxbot_browser::Browser>,
        page: Option<(String, String)>,
    ) -> Result<Decision, HubError> {
        let page_url = page.as_ref().map(|(_, url)| url.as_str());
        if ask.kind == ApprovalKind::Script {
            if request.quiet {
                return Ok(Decision::WouldAsk(format!(
                    "{} {} folder",
                    ask.action,
                    policy::possessive(&bot.name)
                )));
            }
            let program = oxbot_loop::tools::program::card_text(&request.input);
            return self.script_permission(bot, &program).await;
        }
        // Acting for the person's account (a cart, an order, a booking):
        // signed in to the site first, even before an Always rule, or it
        // lands in a guest cart only oxbot's Chrome sees.
        if let Some(action) = ask.account
            && let Some(no) = self
                .sign_in_before(bot, action, page_url, request.quiet)
                .await
        {
            return Ok(no);
        }
        // A click oxbot can't name, on a site the bot isn't signed in to:
        // nothing there is the person's (no account, no money), so it
        // runs without a card. Signed in, it still asks.
        if ask.click == Some(policy::Click::Unknown) && !self.signed_in_at(bot, page_url).await {
            return Ok(Decision::Allow);
        }
        let mut ask = ask;
        if let Some(read) = self.rule_held_back(bot, &ask).await? {
            // The card says why an Always rule didn't apply.
            let note = format!(
                "It has read {read} in this conversation, so oxbot asks even if you said Always."
            );
            ask.detail = Some(match ask.detail.take() {
                Some(detail) => format!("{detail}\n\n({note})"),
                None => note,
            });
        } else if self.allowed_by_rule(bot, &ask, tab, page_url).await? {
            return Ok(Decision::Allow);
        }
        // One step of a batch: it stops here, and the bot asks for this
        // step on its own.
        if request.quiet {
            return Ok(Decision::WouldAsk(format!(
                "{} {} on {}",
                ask.action, ask.target, ask.site
            )));
        }
        self.ask_user(bot, ask, page).await
    }

    /// Shows the user a card for `ask` and turns their answer into the engine's.
    pub(super) async fn ask_user(
        &self,
        bot: &Bot,
        ask: policy::Ask,
        page: Option<(String, String)>,
    ) -> Result<Decision, HubError> {
        let ask = self.with_maker(bot, ask).await;
        let (outcome, id) = self.confirm_card(bot, &ask, page).await?;
        if lock(&self.answered_by_message).remove(&id) {
            return Ok(Decision::Deny(format!(
                "The user didn't allow {} {}: they sent a new message instead. Read it and do \
                 what it says.",
                ask.action, ask.target
            )));
        }
        Ok(match outcome {
            Outcome::Allowed | Outcome::AllowedAlways => Decision::Allow,
            Outcome::TimedOut => Decision::Deny(format!(
                "The user didn't answer within {} minutes, so oxbot said no. Tell them what you \
                 wanted to do, and stop.",
                self.answer_wait(&bot.id, self.config.approval_timeout).as_secs() / 60
            )),
            Outcome::Denied => Decision::Deny(format!(
                "The user said no to: {} {}. Don't try another way; tell them what you wanted to \
                 do, and stop.",
                ask.action, ask.target
            )),
        })
    }

    /// A create-bot card says who the bot will be for: the person whose
    /// turn asked for it (private, the owner only), or everyone (shared).
    async fn with_maker(&self, bot: &Bot, mut ask: policy::Ask) -> policy::Ask {
        if ask.kind != ApprovalKind::CreateBot {
            return ask;
        }
        let asker = self
            .runtimes
            .lock()
            .await
            .get(&bot.id)
            .and_then(|r| r.origin.asker().cloned());
        let name = asker.as_ref().and_then(|id| self.person_name(id));
        // Only the owner's bot can be private: anyone else's card says
        // shared, as the bot will be.
        if ask.private && !self.may_keep_private(asker.as_ref()) {
            ask.private = false;
        }
        ask.action = match (ask.private, name) {
            (true, Some(name)) => format!("create a private bot for {name}"),
            (true, None) => "create a private bot".to_owned(),
            (false, _) => "create a shared bot".to_owned(),
        };
        ask
    }

    /// Shows the person `bot`'s turn acts for (and the home computer) a card for
    /// `ask`, waits for their answer, and records it in `bot`'s chat. No
    /// answer within `approval_timeout` is a no.
    ///
    /// # Errors
    /// Fails if the answer can't be recorded.
    pub(super) async fn confirm(
        &self,
        bot: &Bot,
        ask: &policy::Ask,
        page: Option<(String, String)>,
    ) -> Result<Outcome, HubError> {
        Ok(self.confirm_card(bot, ask, page).await?.0)
    }

    /// Like [`Hub::confirm`], also giving the card's id (a schedule card's
    /// changes are kept by it).
    pub(super) async fn confirm_card(
        &self,
        bot: &Bot,
        ask: &policy::Ask,
        page: Option<(String, String)>,
    ) -> Result<(Outcome, u64), HubError> {
        let bot_id = &bot.id;
        let (id, rx) = self.open_card(bot, ask, page).await;
        let _ = self.updates.send(ServerMsg::Activity {
            bot: bot_id.to_string(),
            text: "Waiting for your OK…".to_owned(),
        });
        tracing::info!(bot = %bot_id, kind = ?ask.kind, "asking the user");
        // A schedule's run waits here: its person hears it needs them.
        self.scheduled_run_waiting(bot_id, "is waiting for your OK");

        let wait = self.answer_wait(bot_id, self.config.approval_timeout);
        let outcome = match tokio::time::timeout(wait, rx).await {
            Ok(Ok(Answer::AllowOnce)) => Outcome::Allowed,
            Ok(Ok(Answer::AlwaysAllow)) => Outcome::AllowedAlways,
            Ok(Ok(Answer::Deny) | Err(_)) => Outcome::Denied,
            Err(_) => {
                self.answer(id, Answer::Deny);
                Outcome::TimedOut
            }
        };
        // Deleting a bot says no to its cards; by the time this one wakes,
        // the bot and its history may be gone. Nothing to add it to then.
        if self.bot(bot_id.as_str()).is_err() {
            return Ok((outcome, id));
        }
        self.record(
            bot_id,
            EventKind::Approval {
                action: ask.action.clone(),
                target: ask.target.clone(),
                site: ask.site.clone(),
                outcome,
            },
        )?;
        Ok((outcome, id))
    }

    /// Shows `bot`'s card `ask` to the people who may answer it, without
    /// waiting: its id, and where the answer comes.
    pub(super) async fn open_card(
        &self,
        bot: &Bot,
        ask: &policy::Ask,
        page: Option<(String, String)>,
    ) -> (u64, oneshot::Receiver<Answer>) {
        let bot_id = &bot.id;
        let screenshot = match self.browser_of(bot) {
            // A new bot, a task for another bot or a schedule has nothing
            // to do with the page on screen.
            _ if matches!(
                ask.kind,
                ApprovalKind::CreateBot
                    | ApprovalKind::GiveTask
                    | ApprovalKind::Schedule
                    | ApprovalKind::ChangeSchedule
                    | ApprovalKind::Script
                    | ApprovalKind::Plan
                    | ApprovalKind::HomeArea
                    | ApprovalKind::BotNote
                    | ApprovalKind::Checkpoint
                    | ApprovalKind::KidMessage
                    | ApprovalKind::AddPerson
            ) =>
            {
                None
            }
            Some(s) => {
                s.browser
                    .screenshot(page.as_ref().map(|(_, u)| u.as_str()))
                    .await
            }
            None => None,
        };
        let asker = match &ask.answerer {
            Some(person) => Some(person.clone()),
            None => self
                .runtimes
                .lock()
                .await
                .get(bot_id)
                .and_then(|r| r.origin.asker().cloned()),
        };
        // A kid's request: the administrators answer it, the kid doesn't.
        let kid = asker
            .as_ref()
            .is_some_and(|p| self.role_of(p) == crate::store::Role::Kid);
        let shown = asker.as_ref().and_then(|id| self.person_name(id));
        let asker = asker.filter(|_| !kid);
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let approval = Approval {
            id,
            bot: bot_id.to_string(),
            kind: ask.kind,
            action: ask.action.clone(),
            target: ask.target.clone(),
            site: ask.site.clone(),
            page: page.map(|(title, url)| if title.is_empty() { url } else { title }),
            detail: ask.detail.clone(),
            sending: ask.sending.clone(),
            step: ask.step.clone(),
            screenshot,
            // Their name, for showing; who gets it is decided by id.
            asker: shown,
            asker_id: asker.as_ref().map(ToString::to_string),
            // Who's offered Always is decided for each client.
            always: false,
            // The Assistant's cards are never remembered.
            rule: ask.rule.clone().filter(|_| {
                matches!(ask.kind, ApprovalKind::Change | ApprovalKind::Script) && !bot.is_central()
            }),
            schedule: ask.schedule.as_deref().cloned(),
            // A bot shared with picked people: any of them, and its owner,
            // may answer what it asks.
            also: if !kid && bot.effective_sharing() == crate::bot::Sharing::People {
                bot.owner
                    .iter()
                    .map(ToString::to_string)
                    .chain(bot.member_ids())
                    .collect()
            } else {
                Vec::new()
            },
            kid,
        };
        let (tx, rx) = oneshot::channel();
        lock(&self.approvals).insert(id, (approval.clone(), asker, tx));
        let _ = self.updates.send(ServerMsg::ApprovalNeeded(approval));
        (id, rx)
    }
}

/// A card that tells the person what happens unless they stop it (a
/// plan, a check-in), rather than asking.
pub(super) fn is_notice(kind: ApprovalKind) -> bool {
    matches!(kind, ApprovalKind::Plan | ApprovalKind::Checkpoint)
}

/// The element uids a browser request names: `uid`, and each of
/// `fill_form`'s `elements`.
fn request_uids(input: &Value) -> impl Iterator<Item = &str> {
    let one = input.get("uid").and_then(Value::as_str);
    let many = input
        .get("elements")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|e| e.get("uid").and_then(Value::as_str));
    one.into_iter().chain(many)
}

/// The label of the element a `click` aims at, if oxbot knows it.
/// What a bot is told when it uses a uid from a snapshot of a page that
/// has changed since.
const STALE_UID: &str = "That element is from an earlier snapshot, and the page has changed \
     since. Take a fresh snapshot and use a uid from it.";

/// What a bot is told when the element it aims at isn't visible (a page's
/// hidden copy for screen readers, a closed menu's item): nothing to ask
/// the person about, and a click there wouldn't land.
const HIDDEN_UID: &str = "That element isn't visible on the page (it may be a hidden copy, or in \
     a menu that has closed). Take a fresh snapshot and click what the page shows, e.g. the \
     email's row or its subject text.";

/// For a click on `label` (uid `uid`): if it's a checkbox named like a
/// row, cell or link on the same snapshot (a list's selection box, as in
/// Gmail), what to tell the bot: click that one to open it.
fn row_for_checkbox(label: &str, uid: &str, labels: &HashMap<String, String>) -> Option<String> {
    let (role, name) = policy::role_and_name(label);
    let key: String = name.chars().take(40).collect();
    if role != "checkbox" || key.chars().count() < 25 {
        return None;
    }
    let (row_uid, _) = labels
        .iter()
        .filter(|(u, _)| u.as_str() != uid)
        .find(|(_, l)| {
            let (r, n) = policy::role_and_name(l);
            READ_ROLES.contains(&r) && n.starts_with(&key)
        })?;
    Some(format!(
        "That checkbox only selects the item; it doesn't open it. To open it, click uid={row_uid} (its row) \
         instead."
    ))
}

/// Elements that show something to open and read (a list's cells and
/// rows, items, links), whose live text may name them when a snapshot
/// didn't. Never buttons or form controls: their own name decides.
const READ_ROLES: &[&str] = &["gridcell", "cell", "row", "listitem", "article", "link", "treeitem"];

/// Whether a snapshot's role and the live page's are the same kind of
/// element: a text box may be named a combobox, textbox or searchbox.
fn same_role(snapshot: &str, live: &str) -> bool {
    const TEXT: &[&str] = &["combobox", "textbox", "searchbox", "search"];
    snapshot == live || (TEXT.contains(&snapshot) && TEXT.contains(&live))
}

/// Whether a label's name (as the snapshot text carried it: one line, cut
/// to [`MAX_NAME`] characters) is the element's own name.
fn same_name(label: &str, name: &str) -> bool {
    let words = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
    // The page's text may run cells together ("SuMoTu" for "Su Mo Tu").
    let bare = |t: &str| t.chars().filter(|c| !c.is_whitespace()).collect::<String>();
    let (label, name) = (words(label), words(name));
    label == name
        || (!label.is_empty() && bare(&label) == bare(&name))
        || (label.chars().count() >= MAX_NAME && name.starts_with(&label))
        || words_in_order(&label, &name)
}

/// The page's name has every word of `label`, in order, with a little more
/// text around or between them that the snapshot left out (a hidden
/// "Discounted Price", cells run together): "RMT Swedish Massage inc. HST
/// $128.00 60min" is "RMT Swedish Massageinc. HSTDiscounted Price$128.0060min".
/// Only a name of three words or more, and not much more text, so "Delete"
/// is never "Delete account".
fn words_in_order(label: &str, name: &str) -> bool {
    let words: Vec<String> = label
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    let live: String = name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
    let said: usize = words.iter().map(|w| w.chars().count()).sum();
    if words.len() < 3 || live.chars().count() > said * 2 + 24 {
        return false;
    }
    let mut rest = live.as_str();
    for w in &words {
        match rest.find(w.as_str()) {
            Some(at) => rest = &rest[at + w.len()..],
            None => return false,
        }
    }
    true
}

/// Names longer than this may be cut in a label.
const MAX_NAME: usize = 900;

/// What a bot is told when it opens a page or follows a link itself.
pub(super) const BROWSE_FIRST: &str = "Use browse to go to pages and find things: give it a short brief (the \
goal, the facts it needs, what to report) and it reports back. You can still use the buttons and fields on the \
page you're on to act on what it found (reply, fill in, book: the person is asked before anything is sent), and \
open pages yourself if browse says it couldn't finish.";

impl Hub {
    /// Whether a bot's own move should go through the browsing helper
    /// instead: opening an address, or following a link (`labels`: the
    /// page's elements), when it would simply run. Not the helper's own
    /// moves (quiet), not off the internet (the helper can't run there),
    /// and not once the helper has given up this turn. Buttons and fields on the page stay the bot's, to act.
    async fn browse_first(
        &self,
        bot_id: &BotId,
        request: &PermissionRequest,
        page_url: Option<&str>,
        labels: &HashMap<String, String>,
    ) -> bool {
        if request.quiet || super::scripts::steps_not_allowed(page_url).is_some() {
            return false;
        }
        let label = click_label(&request.tool, &request.input, labels);
        moves_to_another_page(&request.tool, &request.input, label)
            && self
                .runtimes
                .lock()
                .await
                .get(bot_id)
                .is_none_or(|r| r.helper_gave_up.is_none())
    }
}

/// Whether browser tool `tool` with `input` takes the bot to another
/// page: opening an address, or clicking a link (`label` the element's).
/// A reload stays; buttons and fields act on the page.
fn moves_to_another_page(tool: &str, input: &Value, label: Option<&str>) -> bool {
    let Some(action) = tool.strip_prefix(&format!("mcp__{MCP_SERVER_NAME}__")) else {
        return false;
    };
    match action {
        "new_page" => true,
        "navigate_page" => !matches!(input.get("type").and_then(Value::as_str), Some("reload")),
        "click" => label.is_some_and(|l| l.trim_start().starts_with("link")),
        _ => false,
    }
}

fn click_label<'a>(
    tool: &str,
    input: &Value,
    labels: &'a HashMap<String, String>,
) -> Option<&'a str> {
    if tool != format!("mcp__{MCP_SERVER_NAME}__click") {
        return None;
    }
    let uid = input.get("uid").and_then(Value::as_str)?;
    labels.get(uid).map(String::as_str)
}

/// Whether `viewer` should be shown `card`: the home computer, the person the
/// card's turn acts for, or one of the others who may answer it (a bot
/// shared with picked people), by person id (see [`Viewer::is_person`];
/// answering is checked again in [`Hub::approval_visible`]). A card nobody
/// asked for (no person) is the home computer's.
#[must_use]
pub fn answers(card: &Approval, viewer: &Viewer) -> bool {
    if card.kid {
        // A kid's card: every administrator, never the kid.
        return viewer.home_computer || viewer.admin;
    }
    viewer.home_computer
        || viewer.is_person(card.asker_id.as_deref(), card.asker.as_deref())
        || viewer.is_member(&card.also)
}

#[cfg(test)]
mod checkbox_tests {
    use super::*;

    #[test]
    fn a_list_checkbox_points_at_its_row_and_a_form_checkbox_does_not() {
        let mut labels = HashMap::new();
        labels.insert("u1".to_owned(), "row \"Okafor, Michael, Greetings, Nov 29, Hello 3B Families\"".to_owned());
        labels.insert("u2".to_owned(), "checkbox \"Okafor, Michael, Greetings, Nov 29, Hello 3B Families\"".to_owned());
        labels.insert("u3".to_owned(), "checkbox \"I agree to the terms\"".to_owned());
        let hint = row_for_checkbox(&labels["u2"], "u2", &labels).unwrap();
        assert!(hint.contains("uid=u1"), "{hint}");
        assert!(row_for_checkbox(&labels["u3"], "u3", &labels).is_none());
        assert!(row_for_checkbox(&labels["u1"], "u1", &labels).is_none());
    }

    #[test]
    fn a_name_the_page_runs_together_is_the_same_name() {
        assert!(same_name("Su Mo Tu We Th Fr Sa", "SuMoTuWeThFrSa"));
        assert!(same_name("Skills  practised", "Skills practised"));
        assert!(!same_name("Delete", "Download"));
        assert!(!same_name("", "Anything"), "no name isn't any name");
        // A booking page's checkbox, with a hidden "Discounted Price" and
        // its cells run together (massage.zenoti.com).
        assert!(same_name(
            "RMT Swedish Massage inc. HST $128.00 60min",
            "RMT Swedish Massageinc. HSTDiscounted Price$128.0060min"
        ));
        assert!(!same_name("Delete", "Delete account"), "one word is never more");
        assert!(!same_name("Book 60 min massage", "Cancel 60 min massage booking"), "words out of order aren't it");
        assert!(
            !same_name("Pay $128 now", "Pay $128 now and also sign up for the monthly membership with auto renewal every month"),
            "much more text is another thing"
        );
    }
}

#[cfg(test)]
mod browse_first_tests {
    use super::*;

    #[test]
    fn a_bot_goes_to_other_pages_through_the_helper_and_acts_on_its_page_itself() {
        let tool = |t: &str| format!("mcp__{MCP_SERVER_NAME}__{t}");
        let none = serde_json::json!({});
        // Opening an address, or a link: through browse.
        assert!(moves_to_another_page(
            &tool("navigate_page"),
            &serde_json::json!({"type": "url", "url": "https://mail.google.com/"}),
            None
        ));
        assert!(moves_to_another_page(&tool("navigate_page"), &serde_json::json!({"type": "back"}), None));
        assert!(moves_to_another_page(&tool("new_page"), &serde_json::json!({"url": "https://x.example/"}), None));
        assert!(moves_to_another_page(&tool("click"), &none, Some("link \"Greetings\"")));
        // A reload, buttons and fields: the bot's own, to act.
        assert!(!moves_to_another_page(&tool("navigate_page"), &serde_json::json!({"type": "reload"}), None));
        assert!(!moves_to_another_page(&tool("click"), &none, Some("button \"Reply\"")));
        assert!(!moves_to_another_page(&tool("click"), &none, None));
        assert!(!moves_to_another_page(&tool("fill"), &none, Some("textbox \"Message\"")));
        assert!(!moves_to_another_page(&tool("take_snapshot"), &none, None));
        assert!(!moves_to_another_page("mcp__oxbot__browse", &none, None));
        assert!(BROWSE_FIRST.starts_with("Use browse"));
    }
}
