//! What a person's phone hears while the app is closed: a scheduled run's
//! result, and anything waiting for them to answer (an OK, a sign-in, a
//! kid's message for a parent). The home decides who, by the same rules as
//! the live updates; Accounts sends it (and honours each phone's
//! notification settings).
//!
//! A push says only the bot's name and what kind of thing happened: what
//! the result says, or what's being asked, shows in the app.

use oxbot_protocol::{ApprovalKind, ServerMsg};

use super::{Hub, answers, signs_in};
use crate::bot::Viewer;

/// The kind of push, for the phone's settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PushKind {
    /// A scheduled run finished, failed or was skipped.
    Result,
    /// An OK or a sign-in.
    Ask,
    /// A kid's message held for a parent.
    Kid,
}

impl PushKind {
    /// As Accounts names it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Result => "result",
            Self::Ask => "ask",
            Self::Kid => "kid",
        }
    }
}

/// One push for one person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Push {
    /// What happened.
    pub kind: PushKind,
    /// The bot's id (a tap opens its chat).
    pub bot: String,
    /// The bot's name.
    pub title: String,
    /// What happened, in a few words (never what the result says).
    pub body: String,
}

impl Hub {
    /// The push `viewer` gets for the update `msg`, if any. A scheduled
    /// run waiting for someone isn't one: its card or sign-in is, and goes
    /// to whoever can answer it.
    #[must_use]
    pub fn push_for(&self, msg: &ServerMsg, viewer: &Viewer) -> Option<Push> {
        let viewer = &*self.resolve(viewer);
        let (kind, bot, body) = match msg {
            ServerMsg::Notify {
                bot,
                waiting: false,
                person_id,
                outcome,
                ..
            } if viewer.is_person(Some(person_id), None) => {
                // How it ended, never what it says (that shows in the app).
                let body = match outcome.as_str() {
                    "failed" => "Its scheduled task didn't finish: open it to see why",
                    "skipped" => "Skipped a scheduled run",
                    _ => "Finished its scheduled task",
                };
                (PushKind::Result, bot, body.to_owned())
            }
            ServerMsg::ApprovalNeeded(card) if answers(card, viewer) => match card.kind {
                ApprovalKind::KidMessage => (
                    PushKind::Kid,
                    &card.bot,
                    "A kid's message is waiting for a parent".to_owned(),
                ),
                ApprovalKind::Schedule => (
                    PushKind::Ask,
                    &card.bot,
                    "Wants your OK to set up a schedule".to_owned(),
                ),
                _ => (PushKind::Ask, &card.bot, "Needs your OK".to_owned()),
            },
            ServerMsg::SignInNeeded(request) if signs_in(request, viewer) => (
                PushKind::Ask,
                &request.bot,
                "Needs you to sign in".to_owned(),
            ),
            _ => return None,
        };
        let shown = self.bot_for(bot, viewer).ok()?;
        Some(Push {
            kind,
            bot: bot.clone(),
            title: shown.name,
            body,
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::{Bot, BotId, HubConfig, Store};
    use oxbot_protocol::Approval;

    fn card(kind: ApprovalKind, asker_id: Option<String>, for_kid: bool) -> ServerMsg {
        ServerMsg::ApprovalNeeded(Approval {
            id: 1,
            bot: "assistant".into(),
            kind,
            action: "click".into(),
            target: "Buy".into(),
            site: "shop.example".into(),
            page: None,
            detail: None,
            sending: Vec::new(),
            step: None,
            screenshot: None,
            asker: None,
            asker_id,
            always: false,
            rule: None,
            schedule: None,
            also: Vec::new(),
            kid: for_kid,
        })
    }

    #[tokio::test]
    async fn each_push_goes_to_who_answers_it_and_says_only_what_kind() {
        let tmp = tempfile::tempdir().unwrap();
        let bots = vec![Bot::create(tmp.path(), BotId::new("assistant").unwrap(), "Study Planner", "").unwrap()];
        let hub = Hub::new(bots, Store::open_in_memory().unwrap(), HubConfig::new(tmp.path()));
        let jay = hub.owner_person("Jay").unwrap();
        let jay_phone = Viewer::person(jay.id.clone(), "Jay", false);
        let sam = Viewer::device("Sam");

        // A scheduled run's result: its person, and nothing of what it said.
        let result = ServerMsg::Notify {
            bot: "assistant".into(),
            text: "Fractions are due Monday".into(),
            waiting: false,
            person_id: jay.id.to_string(),
            outcome: "done".into(),
        };
        let push = hub.push_for(&result, &jay_phone).unwrap();
        assert_eq!(push.kind, PushKind::Result);
        assert_eq!(push.title, "Study Planner");
        assert!(!push.body.contains("Fractions"), "{}", push.body);
        assert_eq!(push.body, "Finished its scheduled task");
        // How it ended shows, so a failed run isn't mistaken for a result.
        let ended = |outcome: &str| ServerMsg::Notify {
            bot: "assistant".into(),
            text: "Study Planner: its scheduled task stopped".into(),
            waiting: false,
            person_id: jay.id.to_string(),
            outcome: outcome.into(),
        };
        assert_eq!(hub.push_for(&ended("failed"), &jay_phone).unwrap().body, "Its scheduled task didn't finish: open it to see why");
        assert_eq!(hub.push_for(&ended("skipped"), &jay_phone).unwrap().body, "Skipped a scheduled run");
        assert_eq!(hub.push_for(&result, &sam), None);

        // Waiting: its card or sign-in is the push, not this line.
        let waiting = ServerMsg::Notify {
            bot: "assistant".into(),
            text: "Study Planner needs you".into(),
            waiting: true,
            person_id: jay.id.to_string(),
            outcome: String::new(),
        };
        assert_eq!(hub.push_for(&waiting, &jay_phone), None);

        // An OK: the person who asked.
        let ok = card(ApprovalKind::Change, Some(jay.id.to_string()), false);
        assert_eq!(hub.push_for(&ok, &jay_phone).unwrap().kind, PushKind::Ask);
        assert_eq!(hub.push_for(&ok, &sam), None);

        // A kid's: the administrators (the owner is one), never the kid.
        let kids = card(ApprovalKind::KidMessage, None, true);
        assert_eq!(hub.push_for(&kids, &jay_phone).unwrap().kind, PushKind::Kid);
        let schedule = card(ApprovalKind::Schedule, None, true);
        let push = hub.push_for(&schedule, &jay_phone).unwrap();
        assert_eq!((push.kind, push.body.as_str()), (PushKind::Ask, "Wants your OK to set up a schedule"));

        // Nothing else is a push.
        assert_eq!(hub.push_for(&ServerMsg::HomeChanged, &jay_phone), None);
    }
}
