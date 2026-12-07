//! Live pictures of the page a bot is browsing, for the person watching its
//! chat: a device says which chat it has on screen ([`Hub::watch`]), and
//! while that bot browses for someone (not a schedule's run), its page goes
//! to them every [`EVERY`] as a [`ServerMsg::Peek`]. Not kept anywhere; none
//! of a sign-in or payment page; none when nobody watches.

use std::sync::Arc;
use std::time::Duration;

use oxbot_protocol::ServerMsg;

use super::{Hub, engines::Entry, lock};
use crate::id::BotId;

/// How often a watched bot's page is sent (the first one once it has been
/// browsing this long).
const EVERY: Duration = Duration::from_secs(10);

/// Pages never shown live: signing in, paying, account security.
fn private_page(url: &str) -> bool {
    let url = url.to_ascii_lowercase();
    [
        "login", "log-in", "signin", "sign-in", "sign_in", "password", "checkout", "payment",
        "billing", "/pay", "security", "2fa", "otp", "verify",
    ]
    .iter()
    .any(|w| url.contains(w))
}

impl Hub {
    /// Connection `conn` has `bot`'s chat on screen now (`None`: none, or
    /// it closed). A watched bot's live pictures start if they weren't.
    pub fn watch(self: &Arc<Self>, conn: u64, bot: Option<BotId>) {
        {
            let mut watching = lock(&self.watching);
            match &bot {
                Some(b) => watching.insert(conn, b.clone()),
                None => watching.remove(&conn),
            };
        }
        let Some(bot) = bot else { return };
        if !lock(&self.peeking).insert(bot.clone()) {
            return;
        }
        let hub = Arc::clone(self);
        tokio::spawn(async move {
            hub.peek_while_watched(&bot).await;
            lock(&hub.peeking).remove(&bot);
        });
    }

    fn watched(&self, bot: &BotId) -> bool {
        lock(&self.watching).values().any(|b| b == bot)
    }

    /// Sends `bot`'s page to its watchers every [`EVERY`] while it browses
    /// for someone, until nobody watches it.
    async fn peek_while_watched(&self, bot: &BotId) {
        let mut browsing_before = false;
        let mut last_sent = 0u64;
        while self.watched(bot) {
            tokio::time::sleep(EVERY).await;
            let shared = {
                let runtimes = self.runtimes.lock().await;
                runtimes
                    .get(bot)
                    .filter(|r| {
                        r.busy
                            && r.lease.is_some()
                            && r.origin.entry != Entry::Schedule
                            && !r.page_check
                    })
                    .and_then(|r| r.browser.clone())
            };
            let Some(shared) = shared else {
                browsing_before = false;
                continue;
            };
            // Browsing a while (since the last look) before the first one.
            if !std::mem::replace(&mut browsing_before, true) || !self.watched(bot) {
                continue;
            }
            let Ok(Some(shot)) =
                tokio::time::timeout(Duration::from_secs(5), shared.browser.page_shot()).await
            else {
                continue;
            };
            if private_page(&shot.url) {
                continue;
            }
            // The same picture again: nothing new to show.
            let hash = {
                use std::hash::{Hash as _, Hasher as _};
                let mut h = std::collections::hash_map::DefaultHasher::new();
                shot.image.hash(&mut h);
                h.finish()
            };
            if std::mem::replace(&mut last_sent, hash) == hash {
                continue;
            }
            let _ = self.updates.send(ServerMsg::Peek {
                bot: bot.to_string(),
                url: shot.url,
                title: shot.title,
                image: shot.image,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::private_page;

    #[test]
    fn sign_in_and_payment_pages_are_never_shown_live() {
        for url in [
            "https://www.walmart.ca/sign-in?ret=/cart",
            "https://accounts.google.com/signin/v2",
            "https://www.costco.ca/checkout",
            "https://shop.example/account/payment-methods",
        ] {
            assert!(private_page(url), "{url}");
        }
        assert!(!private_page("https://www.walmart.ca/en/cart"));
        assert!(!private_page("https://www.allrecipes.com/recipe/123/dal"));
    }
}
