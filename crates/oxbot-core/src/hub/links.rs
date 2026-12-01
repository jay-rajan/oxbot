//! Links a bot gave, checked once its turn ends: in its reply and on its
//! page. A model sometimes writes a link from memory that was never there
//! (a recipe, a hotel, a post) or gives a search page for the thing itself.
//! Each new link is opened plainly from the home
//! ([`oxbot_browser::linkcheck`]); one that's surely broken is taken off the
//! page, the family is told in the chat, and the bot hears of it with its
//! next message, so it learns not to give links it didn't open.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use oxbot_browser::linkcheck::{self, Link};
use oxbot_protocol::{EventKind, ServerMsg};
use serde_json::Value;

use super::Hub;
use crate::id::BotId;

/// A link's result is reused this long.
const KEEP: Duration = Duration::from_hours(12);
/// At most this many links are checked after a turn.
const MOST: usize = 25;
/// This many at once.
const AT_ONCE: usize = 4;

fn cache() -> &'static Mutex<HashMap<String, (Instant, Link)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (Instant, Link)>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

/// What each bot hears with its next message about its broken links.
fn notes() -> &'static Mutex<HashMap<String, String>> {
    static NOTES: OnceLock<Mutex<HashMap<String, String>>> = OnceLock::new();
    NOTES.get_or_init(Mutex::default)
}

/// The web addresses in `text`, in order, each once, without the
/// punctuation around them (Markdown's brackets, a sentence's full stop).
#[must_use]
pub fn urls_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("http") {
        let tail = &rest[at..];
        if !(tail.starts_with("http://") || tail.starts_with("https://")) {
            rest = &rest[at + 4..];
            continue;
        }
        let end = tail
            .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | '`' | ')' | ']' | '}' | '|'))
            .unwrap_or(tail.len());
        let url = tail[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '_']);
        if url.len() > "https://".len() && !out.iter().any(|u| u == url) {
            out.push(url.to_owned());
        }
        rest = &tail[end..];
    }
    out
}

/// Every `link` on a page, in order.
fn page_links(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::Object(map) => {
            if let Some(Value::String(link)) = map.get("link")
                && !out.contains(link)
            {
                out.push(link.clone());
            }
            map.values().for_each(|x| page_links(x, out));
        }
        Value::Array(list) => list.iter().for_each(|x| page_links(x, out)),
        _ => {}
    }
}

/// Takes the broken links off a page; how many it took off.
fn drop_links(v: &mut Value, broken: &HashSet<&str>) -> usize {
    match v {
        Value::Object(map) => {
            let gone = map
                .get("link")
                .and_then(Value::as_str)
                .is_some_and(|l| broken.contains(l));
            if gone {
                map.remove("link");
            }
            usize::from(gone) + map.values_mut().map(|x| drop_links(x, broken)).sum::<usize>()
        }
        Value::Array(list) => list.iter_mut().map(|x| drop_links(x, broken)).sum(),
        _ => 0,
    }
}

/// Checks `links`, reusing what was found lately; the broken ones and why.
async fn broken(links: Vec<String>) -> Vec<(String, &'static str)> {
    let mut found = Vec::new();
    let mut todo = Vec::new();
    {
        let cached = cache().lock().unwrap_or_else(PoisonError::into_inner);
        for link in links.into_iter().take(MOST) {
            match cached.get(&link) {
                Some((at, result)) if at.elapsed() < KEEP => {
                    if let Link::Broken(why) = result {
                        found.push((link, *why));
                    }
                }
                _ => todo.push(link),
            }
        }
    }
    for batch in todo.chunks(AT_ONCE) {
        let mut set = tokio::task::JoinSet::new();
        for link in batch {
            let link = link.clone();
            set.spawn(async move {
                let result = linkcheck::check(linkcheck::shared(), &link).await;
                (link, result)
            });
        }
        while let Some(Ok((link, result))) = set.join_next().await {
            if let Link::Broken(why) = result {
                found.push((link.clone(), why));
            }
            cache()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(link, (Instant::now(), result));
        }
    }
    found
}

impl Hub {
    /// After `bot`'s turn: checks the links in its replies this turn and on
    /// its page, in the background. Practice runs aren't checked.
    pub(super) fn check_links(self: &Arc<Self>, bot: &BotId) {
        if super::trials::is_trial(bot) {
            return;
        }
        let hub = Arc::clone(self);
        let bot = bot.clone();
        tokio::spawn(async move { hub.check_links_now(&bot).await });
    }

    async fn check_links_now(&self, bot: &BotId) {
        let Ok(page) = self.store.history_page(bot, None, 200) else {
            return;
        };
        let mut in_reply: Vec<String> = Vec::new();
        for e in page
            .events
            .iter()
            .rev()
            .take_while(|e| !matches!(e.kind, EventKind::UserMessage { .. }))
        {
            if let EventKind::AssistantMessage { text } = &e.kind {
                for url in urls_in(text) {
                    if !in_reply.contains(&url) {
                        in_reply.push(url);
                    }
                }
            }
        }
        let view_path = self.bot(bot.as_str()).ok().map(|b| b.view_data_file());
        let view: Option<Value> = view_path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok());
        let mut on_page = Vec::new();
        if let Some(v) = &view {
            page_links(v, &mut on_page);
        }
        let mut all = in_reply.clone();
        all.extend(on_page.iter().filter(|l| !in_reply.contains(l)).cloned());
        if all.is_empty() {
            return;
        }
        let found = broken(all).await;
        if found.is_empty() {
            return;
        }
        // Off the page (read again: the family may have ticked meanwhile).
        let gone: HashSet<&str> = found.iter().map(|(l, _)| l.as_str()).collect();
        let mut taken = 0;
        if let Some(path) = view_path.as_ref().filter(|_| on_page.iter().any(|l| gone.contains(l.as_str())))
            && let Some(mut v) = std::fs::read_to_string(path)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        {
            taken = drop_links(&mut v, &gone);
            if taken > 0
                && let Ok(text) = serde_json::to_string_pretty(&v)
                && std::fs::write(path, text).is_ok()
            {
                let _ = self.updates.send(ServerMsg::BotViewChanged { bot: bot.to_string() });
            }
        }
        let list: Vec<String> = found.iter().map(|(l, why)| format!("{l} ({why})")).collect();
        let text = if taken > 0 {
            format!(
                "Links that don't open, taken off the page: {}. Ask the bot again for them if you need them.",
                list.join("; ")
            )
        } else {
            format!("Links in this reply that don't open: {}.", list.join("; "))
        };
        if let Err(err) = self.record(bot, EventKind::Note { text }) {
            tracing::warn!(%bot, %err, "couldn't note the broken links");
        }
        tracing::info!(%bot, broken = found.len(), "links that don't open");
        notes().lock().unwrap_or_else(PoisonError::into_inner).insert(
            bot.to_string(),
            format!(
                "[oxbot] These links you gave last time don't open: {}. Never give a link you didn't open in the \
                 browser and see load in this conversation: copy it from the page itself. For a post (X, Reddit and \
                 the like) link the post's own page, never a search. If you can't find the exact page, say so instead \
                 of linking, and replace any of these that are still on your page.",
                list.join("; ")
            ),
        );
    }

    /// What `bot` hears with its next message about its broken links, once.
    pub(super) fn take_link_note(bot: &BotId) -> Option<String> {
        notes()
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(bot.as_str())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use serde_json::json;

    #[test]
    fn links_are_found_in_a_reply_without_their_punctuation() {
        let text = "Try [this recipe](https://www.bbcgoodfood.com/recipes/tacos). Or https://example.com/a?b=1, \
                    and <https://example.org/x>. Again https://example.com/a?b=1.";
        assert_eq!(
            urls_in(text),
            ["https://www.bbcgoodfood.com/recipes/tacos", "https://example.com/a?b=1", "https://example.org/x"]
        );
        assert_eq!(urls_in("no links, just http talk"), Vec::<String>::new());
    }

    #[test]
    fn a_broken_link_comes_off_the_page_and_the_rest_stay() {
        let mut page = json!({"layout": "trail", "steps": [{"label": "Day 1", "items": [
            {"id": "a", "title": "Hotel A", "link": "https://booking.example/a"},
            {"id": "b", "title": "Hotel B", "link": "https://booking.example/b"}]}],
            "tabs": [{"label": "Stays", "sections": [{"items": [{"id": "c", "title": "Hotel A again", "link": "https://booking.example/a"}]}]}]});
        let mut found = Vec::new();
        page_links(&page, &mut found);
        assert_eq!(found, ["https://booking.example/a", "https://booking.example/b"]);
        let gone: HashSet<&str> = ["https://booking.example/a"].into_iter().collect();
        assert_eq!(drop_links(&mut page, &gone), 2);
        assert!(page["steps"][0]["items"][0].get("link").is_none());
        assert_eq!(page["steps"][0]["items"][1]["link"], "https://booking.example/b");
        assert_eq!(page["steps"][0]["items"][0]["title"], "Hotel A", "the item itself stays");
    }
}
