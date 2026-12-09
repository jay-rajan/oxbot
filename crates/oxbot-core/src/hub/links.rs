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
use super::engines::ChainOrigin;
use crate::id::BotId;

/// What a bot is told when links came off its page: put real ones back,
/// now (the list follows, from [`Hub::take_link_note`]).
const FIX_LINKS: &str = "(oxbot: links on your page that didn't open were taken off; they're listed \
     below. For each, find the real page in the browser: open it, see it load, and copy its address from \
     the page. Put those links back on your page, on the same items. Where you can't find the real page, \
     leave that item without a link. Then say in one line what you fixed.)";

/// Bots in a turn putting links back: their links are checked as ever,
/// but they aren't asked again (no loop).
fn fixing() -> &'static Mutex<HashSet<String>> {
    static FIXING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    FIXING.get_or_init(Mutex::default)
}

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

/// At most this many characters of a link in the family's note.
const SHORT: usize = 48;

/// A link as the family reads it: its site and path, without the query,
/// at most [`SHORT`] characters.
fn short_link(link: &str) -> String {
    let rest = link.strip_prefix("https://").or_else(|| link.strip_prefix("http://")).unwrap_or(link);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    let bare = rest.split(['?', '#']).next().unwrap_or(rest).trim_end_matches('/');
    if bare.chars().count() <= SHORT {
        bare.to_owned()
    } else {
        let cut: String = bare.chars().take(SHORT - 1).collect();
        format!("{cut}…")
    }
}

/// Broken links for the family's note: each short, the same ones once
/// with how many ("google.com/search (a search page, not the page itself) ×3").
fn short_list(found: &[(String, &str)]) -> String {
    let mut seen: Vec<(String, &str, usize)> = Vec::new();
    for (link, why) in found {
        let short = short_link(link);
        match seen.iter_mut().find(|(s, w, _)| *s == short && w == why) {
            Some(entry) => entry.2 += 1,
            None => seen.push((short, why, 1)),
        }
    }
    seen.iter()
        .map(|(s, why, n)| if *n > 1 { format!("{s} ({why}) ×{n}") } else { format!("{s} ({why})") })
        .collect::<Vec<_>>()
        .join("; ")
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

/// Why a page item's `link` can't be saved: it surely doesn't open. None
/// when it opens, when the check can't tell, or for no link.
pub(super) async fn refuse_broken(link: &str) -> Option<String> {
    if !link.starts_with("http") {
        return None;
    }
    let (_, why) = broken(vec![link.to_owned()]).await.into_iter().next()?;
    Some(format!(
        "Not saved: {link} doesn't open ({why}). Open the real page in the browser, see it load, and \
         save it with the address it opened at; or save the item without a link."
    ))
}

/// Every web address in a tool call's arguments: its `link`s and any in
/// its text.
fn links_in_args(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(text) => {
            for url in urls_in(text) {
                if !out.contains(&url) {
                    out.push(url);
                }
            }
        }
        Value::Object(map) => map.values().for_each(|x| links_in_args(x, out)),
        Value::Array(list) => list.iter().for_each(|x| links_in_args(x, out)),
        _ => {}
    }
}

/// Why a new link can't go on `bot`'s page: its browser never landed on
/// it. None when it did.
fn refuse_unopened(bot: &BotId, link: &str) -> Option<String> {
    (!oxbot_browser::opened::was_opened(bot.as_str(), link)).then(|| {
        format!(
            "Not saved: {link} wasn't opened in your browser, or it opened with an error (\"Oops\", \
             \"something went wrong\", \"not found\"). Open it, check it's the right page (not an error, \
             a sign-in wall or a home page), and save it with the address the browser shows; or find another \
             page that works; or save the item without a link."
        )
    })
}

impl Hub {
    /// Why a page tool's call can't be saved as it is: a link in it that
    /// isn't on the page yet was never opened in `bot`'s browser, or
    /// surely doesn't open. Links already on the page pass (they were
    /// checked when they went on).
    pub(super) async fn refuse_new_links(&self, bot: &BotId, args: &Value) -> Option<String> {
        if super::trials::is_trial(bot) {
            return None;
        }
        let mut links = Vec::new();
        links_in_args(args, &mut links);
        if links.is_empty() {
            return None;
        }
        let mut on_page = Vec::new();
        if let Some(view) = self
            .bot(bot.as_str())
            .ok()
            .and_then(|b| std::fs::read_to_string(b.view_data_file()).ok())
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        {
            page_links(&view, &mut on_page);
            let mut in_text = Vec::new();
            links_in_args(&view, &mut in_text);
            on_page.extend(in_text);
        }
        for link in links.iter().filter(|l| !on_page.contains(l)) {
            if let Some(why) = refuse_unopened(bot, link) {
                return Some(why);
            }
            if let Some(why) = refuse_broken(link).await {
                return Some(why);
            }
        }
        None
    }

    /// After `bot`'s turn: checks the links in its replies this turn and on
    /// its page, in the background. Practice runs aren't checked.
    pub(super) fn check_links(self: &Arc<Self>, bot: &BotId, origin: ChainOrigin) {
        if super::trials::is_trial(bot) {
            return;
        }
        let hub = Arc::clone(self);
        let bot = bot.clone();
        tokio::spawn(async move {
            // This turn was the one putting links back: never ask twice.
            let was_fixing = fixing().lock().unwrap_or_else(PoisonError::into_inner).remove(bot.as_str());
            if let Some(note_seq) = hub.check_links_now(&bot).await
                && !was_fixing
            {
                hub.fix_links(&bot, origin, note_seq).await;
            }
        });
    }

    /// Asks `bot` to put real links back on its page, once it's free.
    async fn fix_links(self: &Arc<Self>, bot: &BotId, origin: ChainOrigin, note_seq: u64) {
        fixing().lock().unwrap_or_else(PoisonError::into_inner).insert(bot.to_string());
        // The turn is still ending (and may get a page check): wait a little.
        for _ in 0..60 {
            tokio::time::sleep(Duration::from_secs(5)).await;
            match self.continue_task(bot, origin.clone(), note_seq, FIX_LINKS).await {
                Ok(_) => {
                    tracing::info!(%bot, "asked it to put real links back on its page");
                    return;
                }
                Err(super::HubError::Busy(_)) => {}
                Err(err) => {
                    tracing::info!(%bot, %err, "couldn't ask it to put links back");
                    break;
                }
            }
        }
        // Not asked: it hears with its next message instead.
        fixing().lock().unwrap_or_else(PoisonError::into_inner).remove(bot.as_str());
    }

    /// Checks the links; when some came off its page, the seq of the note
    /// saying so.
    async fn check_links_now(&self, bot: &BotId) -> Option<u64> {
        let Ok(page) = self.store.history_page(bot, None, 200) else {
            return None;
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
            return None;
        }
        let found = broken(all).await;
        if found.is_empty() {
            return None;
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
        // The family reads each link short (a search's address can fill a
        // phone's screen); the bot hears them whole, to find the real pages.
        let shown = short_list(&found);
        let text = if taken > 0 {
            format!("Links that don't open, taken off the page: {shown}.")
        } else {
            format!("Links in this reply that don't open: {shown}.")
        };
        let text = if taken > 0 {
            format!("{text} Asking the bot to find the real pages.")
        } else {
            text
        };
        let note = match self.record(bot, EventKind::Note { text }) {
            Ok(note) => Some(note.seq),
            Err(err) => {
                tracing::warn!(%bot, %err, "couldn't note the broken links");
                None
            }
        };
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
        note.filter(|_| taken > 0)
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
    fn a_link_the_bot_never_opened_is_refused() {
        let bot = BotId::new("study-planner-links-test").unwrap();
        let args = json!({"day": "Dec 8", "title": "Fractions practice", "link": "https://www.khanacademy.org/math/made-up-unit"});
        let mut links = Vec::new();
        links_in_args(&args, &mut links);
        assert_eq!(links, vec!["https://www.khanacademy.org/math/made-up-unit"]);
        let why = refuse_unopened(&bot, &links[0]).unwrap();
        assert!(why.contains("wasn't opened in your browser"), "{why}");
        oxbot_browser::opened::note_landed(bot.as_str(), "https://khanacademy.org/math/made-up-unit/");
        assert!(refuse_unopened(&bot, &links[0]).is_none());
        // Links in an item's text count too.
        let mut links = Vec::new();
        links_in_args(&json!({"details": "Watch https://youtu.be/abc then do 10 questions."}), &mut links);
        assert_eq!(links, vec!["https://youtu.be/abc"]);
    }

    #[tokio::test]
    async fn a_link_that_doesnt_open_is_refused_before_it_reaches_the_page() {
        let _ = rustls::crypto::ring::default_provider().install_default();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else { return };
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = [0u8; 2048];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let gone = String::from_utf8_lossy(&buf[..n]).starts_with("GET /gone");
                    let (status, body) = if gone { ("404 Not Found", "<title>Not here</title>") } else { ("200 OK", "<title>Fractions</title>") };
                    let reply = format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                    let _ = sock.write_all(reply.as_bytes()).await;
                });
            }
        });
        let why = refuse_broken(&format!("http://{addr}/gone")).await.unwrap();
        assert!(why.starts_with("Not saved"), "{why}");
        assert_eq!(refuse_broken(&format!("http://{addr}/fractions")).await, None);
        assert_eq!(refuse_broken("").await, None, "no link, nothing to check");
    }

    #[test]
    fn the_familys_note_names_each_broken_link_short() {
        let search = "https://www.google.com/search?q=site%3Ax.com+OpenAI&sca_esv=8669a290c817219c";
        let found = vec![
            (search.to_owned(), "a search page, not the page itself"),
            (format!("{search}&oq=2"), "a search page, not the page itself"),
            ("https://example.com/recipes/a-very-long-path-that-goes-on-and-on-forever".to_owned(), "page not found"),
        ];
        assert_eq!(
            short_list(&found),
            "google.com/search (a search page, not the page itself) ×2; \
             example.com/recipes/a-very-long-path-that-goes-… (page not found)"
        );
    }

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
