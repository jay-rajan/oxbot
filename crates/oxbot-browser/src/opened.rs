//! The pages each bot's browser landed on: the address a tab showed once
//! it loaded (after any redirects), including in-app moves (a single-page
//! site changing its address). A link goes on a bot's page only if the bot
//! opened it and saw it load, and this is how oxbot knows it did.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use url::Url;

/// How long a landing counts.
const KEEP: Duration = Duration::from_hours(24);
/// The most landings kept per bot.
const MOST: usize = 500;

type Landed = HashMap<String, VecDeque<(Instant, String)>>;

fn landed() -> &'static Mutex<Landed> {
    static LANDED: OnceLock<Mutex<Landed>> = OnceLock::new();
    LANDED.get_or_init(Mutex::default)
}

/// `user`'s browser tab landed on `url`.
pub fn note_landed(user: &str, url: &str) {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return;
    }
    let mut all = landed().lock().unwrap_or_else(PoisonError::into_inner);
    let mine = all.entry(user.to_owned()).or_default();
    mine.retain(|(at, u)| at.elapsed() < KEEP && u != url);
    mine.push_back((Instant::now(), url.to_owned()));
    while mine.len() > MOST {
        mine.pop_front();
    }
}

/// `url` loaded in `user`'s browser but showed an error: it doesn't count
/// as opened.
pub fn note_error_page(user: &str, url: &str) {
    let mut all = landed().lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(mine) = all.get_mut(user) {
        mine.retain(|(_, u)| u != url);
    }
}

/// Whether `user`'s browser landed on `link` lately.
#[must_use]
pub fn was_opened(user: &str, link: &str) -> bool {
    let all = landed().lock().unwrap_or_else(PoisonError::into_inner);
    all.get(user).is_some_and(|mine| {
        mine.iter()
            .any(|(at, url)| at.elapsed() < KEEP && same_page(link, url))
    })
}

/// An address set out for comparing: no `www.`, no trailing slash, no
/// fragment (that's apart, see [`same_page`]).
fn base(url: &Url) -> String {
    let host = url.host_str().unwrap_or_default().trim_start_matches("www.");
    let path = url.path().trim_end_matches('/');
    let query = url.query().map(|q| format!("?{q}")).unwrap_or_default();
    format!("{host}{path}{query}")
}

/// Whether `link` is the page the browser showed at `opened`: the same
/// address, give or take `www.`, `http`, a trailing slash or an in-page
/// anchor. A fragment that's an app's own address (Gmail's
/// `#inbox/…`) has to match.
#[must_use]
pub fn same_page(link: &str, opened: &str) -> bool {
    let (Ok(a), Ok(b)) = (Url::parse(link), Url::parse(opened)) else {
        return false;
    };
    if base(&a) != base(&b) {
        return false;
    }
    a.fragment()
        .filter(|f| f.contains('/'))
        .is_none_or(|f| b.fragment() == Some(f))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_page_give_or_take_its_spelling() {
        assert!(same_page("https://www.ixl.com/math/grade-4/fractions/", "https://ixl.com/math/grade-4/fractions"));
        assert!(same_page("http://example.com/a#part-2", "https://example.com/a"));
        assert!(same_page(
            "https://mail.google.com/mail/u/0/#inbox/FMfcg",
            "https://mail.google.com/mail/u/0/#inbox/FMfcg"
        ));
        assert!(!same_page(
            "https://mail.google.com/mail/u/0/#inbox/FMfcg",
            "https://mail.google.com/mail/u/0/#inbox"
        ));
        assert!(!same_page("https://www.youtube.com/watch?v=abc", "https://www.youtube.com/watch?v=xyz"));
        assert!(!same_page("https://khanacademy.org/math/made-up", "https://khanacademy.org/math"));
    }

    #[test]
    fn only_pages_this_bot_landed_on() {
        note_landed("study-planner-test", "https://www.khanacademy.org/math/cc-fourth-grade-math");
        assert!(was_opened("study-planner-test", "https://khanacademy.org/math/cc-fourth-grade-math/"));
        assert!(!was_opened("study-planner-test", "https://www.khanacademy.org/math/cc-fourth-grade-math/made-up"));
        assert!(!was_opened("another-bot-test", "https://www.khanacademy.org/math/cc-fourth-grade-math"));
        // It loaded, but said "Oops, there is an error".
        note_error_page("study-planner-test", "https://www.khanacademy.org/math/cc-fourth-grade-math");
        assert!(!was_opened("study-planner-test", "https://khanacademy.org/math/cc-fourth-grade-math"));
    }
}
