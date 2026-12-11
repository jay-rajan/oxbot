//! Which of a sign-in page's boxes and buttons signing in needs right now,
//! as the AI reads the page: every site words and lays out its sign-in its
//! own way, and most pages are full of other things ("Get a quote", a
//! province, a chat box). The AI gets what's on screen (each box's kind and
//! label, each button's and link's name, the heading and the start of the
//! page's text), never what anyone typed, and answers which of them the
//! person needs, which button sends them, and whether the page shows
//! someone signed in. Asked once per page as it looks; the adapter's own
//! rules stand in when there's no AI or it doesn't answer in time.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use oxbot_browser::SignInStep;
use oxbot_engine::{CallKind, Privacy};
use oxbot_llm::{CancellationToken, ChatRequest, Message};
use oxbot_loop::Lane;
use oxbot_loop::gateway::{AnswerUsage, Asker};
use oxbot_loop::router::TurnRouting;
use serde_json::{Value, json};

use super::{Hub, lock};
use crate::id::BotId;

/// How long a sign-in waits for the AI's reading of a page.
const ASK_WAIT: Duration = Duration::from_secs(12);
/// Pages remembered (each sign-in has a few).
const KEEP: usize = 200;

/// The AI's reading of one page.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Pick {
    /// The boxes to show, as the app takes them.
    pub fields: Vec<Value>,
    /// The choices to show.
    pub choices: Vec<Value>,
    /// The button that sends the step.
    pub button: Option<Value>,
    /// The page shows someone signed in (their account, Sign out).
    pub signed_in: bool,
}

/// A page's reading: asked for and not back yet, back, or not to be had.
#[derive(Debug, Clone)]
enum Reading {
    Asking,
    Read(Pick),
    Failed,
}

static READINGS: LazyLock<Mutex<HashMap<String, Reading>>> = LazyLock::new(Default::default);

/// A page as it looks: its address (no query) and what's on screen.
fn page_key(step: &SignInStep) -> String {
    let url = step.url.split(['?', '#']).next().unwrap_or_default();
    let items: Vec<String> = step
        .candidates
        .iter()
        .map(|c| format!("{}:{}:{}", c["id"].as_str().unwrap_or(""), c["kind"].as_str().unwrap_or(""), c["label"].as_str().unwrap_or("")))
        .collect();
    format!("{url}|{}|{}", step.heading, items.join(";"))
}

/// What the AI is told, with the page.
const INSTRUCTIONS: &str = "You help a person sign in to a website from their phone. You get the \
items on the page as it looks now: boxes to type in, checkboxes, radios, dropdowns, buttons and \
links, each with an id. Pick ONLY what the person needs for the sign-in step on screen now:\n\
- the boxes signing in asks for: email or username, password, a one-time or verification code, \
or another sign-in detail the page asks for (a client card number, a date of birth). Never search \
boxes, newsletters, chat, promo codes, quotes or anything else;\n\
- a 'remember me' or 'keep me signed in' checkbox;\n\
- choices the step needs: how to get a code (text, email, call), which account or which kind of \
sign-in when the page offers several, 'Send code', 'Resend code', 'I have a code', 'Sign in with \
a passkey';\n\
- if the page isn't a sign-in form yet, the one link or button that goes to signing in (Sign in, \
Log in, My account);\n\
- the button that sends the step (Sign in, Next, Continue, Send code, Verify).\n\
Never pick menus, product links, help, forgot password, create account or sign up, cookie \
banners, language, search, or ads. Say whether the page already shows the person signed in \
(their account, their name, Sign out) with nothing left to sign in.\n\
Answer with JSON only: {\"signed_in\": false, \"boxes\": [{\"id\": \"0:12\", \"kind\": \
\"username|password|code|text|remember\"}], \"choices\": [\"0:15\"], \"button\": \"0:20\" or null}";

/// The page as the AI reads it.
fn describe(step: &SignInStep) -> String {
    let mut out = format!("Address: {}\nHeading: {}\nItems:\n", step.url, step.heading);
    for c in &step.candidates {
        let group = c["group"].as_str().filter(|g| !g.is_empty()).map(|g| format!(" (group: {g})")).unwrap_or_default();
        let edge = if c["edge"] == true { " [page header/footer]" } else { "" };
        let checked = if c["checked"] == true { " [checked]" } else { "" };
        let _ = writeln!(
            out,
            "- {} {}: \"{}\"{group}{checked}{edge}",
            c["id"].as_str().unwrap_or(""),
            c["kind"].as_str().unwrap_or(""),
            c["label"].as_str().unwrap_or(""),
        );
    }
    let text: String = step.text.chars().take(700).collect();
    let _ = writeln!(out, "Page text (start): {text}");
    out
}

/// The JSON object in a model's answer (code fences and words around it
/// are left out).
fn json_in(text: &str) -> Option<Value> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    serde_json::from_str(text.get(start..=end)?).ok()
}

/// The AI's answer as boxes, choices and a button the app shows, for the
/// items `step` has (an id it made up is left out).
fn pick_of(step: &SignInStep, answer: &Value) -> Pick {
    let item = |id: &str| step.candidates.iter().find(|c| c["id"].as_str() == Some(id));
    let id_of = |v: &Value| v.as_str().map(str::to_owned).or_else(|| v["id"].as_str().map(str::to_owned));
    let mut fields = Vec::new();
    for b in answer["boxes"].as_array().into_iter().flatten() {
        let Some(id) = id_of(b) else { continue };
        let Some(c) = item(&id) else { continue };
        let kind = match b["kind"].as_str().unwrap_or("text") {
            k @ ("username" | "password" | "code" | "remember") => k,
            _ if c["kind"] == "password box" => "password",
            _ if c["kind"] == "checkbox" => "remember",
            _ => "text",
        };
        // What the adapter knew of it (filled already, ticked).
        let known = step.fields.iter().find(|f| f["id"].as_str() == Some(id.as_str()));
        fields.push(json!({
            "id": id,
            "kind": kind,
            "label": c["label"],
            "filled": known.and_then(|f| f["filled"].as_bool()).unwrap_or(false),
            "checked": known.and_then(|f| f["checked"].as_bool()).unwrap_or(c["checked"] == true),
            "loose": false,
        }));
    }
    let button = answer["button"].as_str().and_then(item).map(|c| json!({ "id": c["id"], "label": c["label"], "loose": false }));
    let mut choices = Vec::new();
    for v in answer["choices"].as_array().into_iter().flatten() {
        let Some(id) = id_of(v) else { continue };
        let Some(c) = item(&id) else { continue };
        if button.as_ref().is_some_and(|b| b["id"] == c["id"]) || fields.iter().any(|f| f["id"] == c["id"]) {
            continue;
        }
        choices.push(json!({
            "id": id,
            "kind": if c["kind"] == "radio" { "radio" } else { "button" },
            "label": c["label"],
            "group": c["group"],
            "checked": c["checked"] == true,
            "loose": false,
        }));
    }
    Pick {
        fields,
        choices: choices.into_iter().take(8).collect(),
        button,
        signed_in: answer["signed_in"] == true,
    }
}

impl Pick {
    /// `step` with what the AI picked in place of the adapter's guess.
    pub(super) fn apply(&self, step: &mut SignInStep) {
        step.fields.clone_from(&self.fields);
        step.choices.clone_from(&self.choices);
        step.button.clone_from(&self.button);
    }
}

impl Hub {
    /// The AI's reading of `step`'s page, if it's back. `Err(())`: being
    /// asked now (show nothing yet); `Ok(None)`: none to be had (the
    /// adapter's guess stands).
    pub(super) fn sign_in_reading(&self, step: &SignInStep) -> Result<Option<Pick>, ()> {
        if !self.can_read_sign_ins() || step.candidates.is_empty() {
            return Ok(None);
        }
        match lock(&READINGS).get(&page_key(step)) {
            Some(Reading::Read(pick)) => Ok(Some(pick.clone())),
            Some(Reading::Asking) => Err(()),
            Some(Reading::Failed) | None => Ok(None),
        }
    }

    /// Whether the AI can read sign-in pages here (the home's AI is set up).
    fn can_read_sign_ins(&self) -> bool {
        self.loop_engine.is_some() && self.config.openrouter.is_some()
    }

    /// Reads `step`'s page with the AI (once per page as it looks; up to
    /// [`ASK_WAIT`]), for `bot`'s sign-in.
    pub(super) async fn read_sign_in(&self, bot: &BotId, step: &SignInStep) -> Option<Pick> {
        if !self.can_read_sign_ins() || step.candidates.is_empty() {
            return None;
        }
        let key = page_key(step);
        {
            let mut all = lock(&READINGS);
            match all.get(&key) {
                Some(Reading::Read(pick)) => return Some(pick.clone()),
                Some(Reading::Failed | Reading::Asking) => return None,
                None => {}
            }
            if all.len() >= KEEP {
                all.clear();
            }
            all.insert(key.clone(), Reading::Asking);
        }
        let started = std::time::Instant::now();
        let answer = tokio::time::timeout(ASK_WAIT, self.ask_sign_in_ai(bot, describe(step)))
            .await
            .ok()
            .flatten();
        let pick = answer.as_deref().and_then(json_in).map(|a| pick_of(step, &a));
        if let Some(p) = &pick {
            tracing::info!(
                %bot,
                ms = started.elapsed().as_millis(),
                boxes = ?p.fields.iter().map(|f| format!("{}:{}", f["kind"].as_str().unwrap_or(""), f["label"].as_str().unwrap_or(""))).collect::<Vec<_>>(),
                choices = ?p.choices.iter().map(|c| c["label"].as_str().unwrap_or("").to_owned()).collect::<Vec<_>>(),
                button = p.button.as_ref().and_then(|b| b["label"].as_str()).unwrap_or(""),
                signed_in = p.signed_in,
                "the AI read a sign-in page"
            );
        } else {
            tracing::info!(%bot, ms = started.elapsed().as_millis(), "the AI didn't read a sign-in page; the adapter's guess stands");
        }
        lock(&READINGS).insert(key, pick.clone().map_or(Reading::Failed, Reading::Read));
        pick
    }

    /// One question to the home's AI, through the same gateway as bots'
    /// (its routing, limits and meter), for `bot`.
    async fn ask_sign_in_ai(&self, bot: &BotId, page: String) -> Option<String> {
        let engine = self.loop_engine.clone()?;
        let model = self.config.openrouter.as_ref()?.model.clone();
        let asker = Asker {
            bot: bot.to_string(),
            person: None,
            session: None,
            turn: None,
            step: 0,
            // Providers asked not to keep it: it's someone's sign-in page.
            privacy: Privacy::Private,
            filtered: false,
            lane: Lane::Live,
            engine: "sign-in".to_owned(),
            kind: CallKind::PageQuestion,
        };
        let messages = vec![Message::system(INSTRUCTIONS), Message::user(page)];
        let mut routing = TurnRouting::default();
        let cancel = CancellationToken::new();
        let opened = engine
            .gateway()
            .request(&asker, &mut routing, &cancel, |attempt| {
                let model = model.clone();
                let mut req = ChatRequest::new(attempt.model, messages.clone());
                req.fallbacks = attempt.fallbacks;
                req.max_tokens = Some(attempt.max_tokens.min(700));
                req.provider = attempt.provider;
                req.supported = attempt.supported;
                async move { oxbot_llm::complete(&*model, req, CancellationToken::new(), |_| {}).await }
            })
            .await
            .map_err(|err| tracing::info!(?err, "the AI couldn't be asked about a sign-in page"))
            .ok()?;
        let resp = opened.value;
        let text = resp.message.text();
        opened
            .ticket
            .done(Ok(AnswerUsage {
                model: resp.model.clone(),
                generation_id: resp.generation_id.clone(),
                usage: resp.usage,
            }))
            .await;
        Some(text)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn rbc_code_step() -> SignInStep {
        SignInStep::from_value(&json!({
            "url": "https://www4.rbcinsurance.com/ui/signin/verify",
            "heading": "Verify your identity",
            "candidates": [
                {"id": "0:1", "kind": "link", "label": "Get a quote", "edge": true},
                {"id": "0:2", "kind": "checkbox", "label": "common.enabled"},
                {"id": "0:3", "kind": "radio", "label": "Text •••123", "group": "Send my code by"},
                {"id": "0:4", "kind": "radio", "label": "Email j•••@gmail.com", "group": "Send my code by"},
                {"id": "0:5", "kind": "button", "label": "Send code"},
                {"id": "0:6", "kind": "link", "label": "Find an advisor"},
            ],
            "text": "Verify your identity. How would you like to get your code?",
        }))
    }

    #[test]
    fn the_ais_answer_becomes_the_cards_boxes_choices_and_button() {
        let step = rbc_code_step();
        let answer = json_in(
            "Here you go:\n```json\n{\"signed_in\": false, \"boxes\": [], \"choices\": [\"0:3\", \"0:4\", \"0:99\"], \"button\": \"0:5\"}\n```",
        )
        .unwrap();
        let pick = pick_of(&step, &answer);
        assert!(pick.fields.is_empty());
        let labels: Vec<_> = pick.choices.iter().map(|c| c["label"].as_str().unwrap()).collect();
        assert_eq!(labels, ["Text •••123", "Email j•••@gmail.com"], "a made-up id is left out");
        assert_eq!(pick.choices[0]["kind"], "radio");
        assert_eq!(pick.choices[0]["group"], "Send my code by");
        assert_eq!(pick.button.as_ref().unwrap()["label"], "Send code");
        assert!(!pick.signed_in);
        let mut shown = step.clone();
        pick.apply(&mut shown);
        assert!(shown.asks_strongly());
    }

    #[test]
    fn a_box_keeps_what_the_adapter_knew_and_kinds_stay_safe() {
        let mut step = rbc_code_step();
        step.candidates.push(json!({"id": "0:7", "kind": "password box", "label": "Password"}));
        step.fields.push(json!({"id": "0:7", "kind": "password", "filled": true}));
        let pick = pick_of(&step, &json!({"boxes": [{"id": "0:7", "kind": "secret"}, "0:2"], "signed_in": true}));
        assert_eq!(pick.fields[0]["kind"], "password", "a password box stays one");
        assert_eq!(pick.fields[0]["filled"], true);
        assert_eq!(pick.fields[1]["kind"], "remember");
        assert!(pick.signed_in);
    }

    #[test]
    fn the_page_is_described_without_values_and_keyed_by_how_it_looks() {
        let step = rbc_code_step();
        let said = describe(&step);
        assert!(said.contains("- 0:3 radio: \"Text •••123\" (group: Send my code by)"), "{said}");
        assert!(said.contains("[page header/footer]"));
        let mut other = step.clone();
        other.url.push_str("?state=abc");
        assert_eq!(page_key(&step), page_key(&other), "a query doesn't make it another page");
        other.candidates.pop();
        assert_ne!(page_key(&step), page_key(&other));
    }
}
