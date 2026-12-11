//! Signed-in sites: each browser's list, signing in from Settings, and
//! the `request_sign_in` cards bots raise.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use oxbot_browser::{CookieMarks, is_home_network, sign_in_address, site_of, web_host};
use oxbot_protocol::{EventKind, ServerMsg, SignInInput, SignInOutcome, SignInRequest, SiteInfo};
use tokio::sync::oneshot;

use super::{Hub, HubError, Shared, lock};
use crate::bot::{Bot, Viewer};
use crate::engine::Decision;
use crate::id::{BotId, BrowserOwner};
use crate::policy::AccountAction;
use crate::store::Role;

/// A site being signed in to from Settings, and the browser's cookies
/// from just before its window opened.
#[derive(Debug)]
pub(super) struct AddingSite {
    /// The host the window opened on.
    host: String,
    /// The cookies before (`None` if they couldn't be read).
    before: Option<CookieMarks>,
}

/// Whether `site` (a main domain), just signed in to through a window,
/// goes on (or stays on) its browser's list. Only if the window left a
/// cookie that wasn't there before it opened, or changed one's value or
/// expiry: an old, unchanged cookie from visiting the site says nothing
/// about this sign-in. A site already on the list
/// stays (the regular check drops it once it has no cookies at all), and
/// so does one on the home network (a router's password box leaves none).
/// If the cookies from before couldn't be read, any cookie will do.
pub(super) fn keep_signed_in_site(
    site: &str,
    listed_before: bool,
    before: Option<&CookieMarks>,
    after: &CookieMarks,
) -> bool {
    if listed_before || is_home_network(&format!("https://{site}/")) {
        return true;
    }
    match before {
        Some(before) => after.changed_since(before, site),
        None => after.has(site),
    }
}

/// Whether the site at `url` still shows the browser signed in: opened
/// out of the bot's sight, it lands off the login pages and asks for
/// nothing (no email, password or code boxes, no sign-in choices).
async fn still_signed_in(shared: &super::Shared, url: &str) -> bool {
    if shared.browser.open_window(url).await.is_err() {
        return false;
    }
    let step = shared.browser.sign_in_state(LOOK_SETTLE).await;
    shared.browser.close_window().await;
    match step {
        Ok(step) => {
            let signed_in = !step.asks_strongly() && !sign_in_address(&step.url);
            tracing::info!(url = %step.url, signed_in, "looked at a saved sign-in");
            signed_in
        }
        Err(_) => false,
    }
}

/// How long the check above lets the site settle (its redirects to a login
/// page, a form drawn by script).
const LOOK_SETTLE: std::time::Duration = std::time::Duration::from_secs(4);

/// When each bot last heard "already signed in" for a site: a second ask
/// within [`ASKED_AGAIN`] shows the card.
static ALREADY: std::sync::LazyLock<std::sync::Mutex<std::collections::HashMap<(String, String), std::time::Instant>>> =
    std::sync::LazyLock::new(Default::default);
const ASKED_AGAIN: std::time::Duration = std::time::Duration::from_mins(10);

/// Whether `bot` heard "already signed in" for `site` lately (and notes
/// that it hears it now if not).
fn asked_again(bot: &BotId, site: &str) -> bool {
    let key = (bot.to_string(), site.to_owned());
    let mut seen = lock(&ALREADY);
    let again = seen.get(&key).is_some_and(|at| at.elapsed() < ASKED_AGAIN);
    if !again {
        seen.insert(key, std::time::Instant::now());
    }
    again
}

/// What oxbot knows of an open sign-in's steps.
#[derive(Debug, Default)]
pub(super) struct Steps {
    /// It goes on from the page the bot is on, as it is (the bot clicked
    /// its way on after an earlier step), not from its address afresh.
    here: bool,
    /// The person has answered a step (sent a form, pressed a choice, or
    /// tapped or pressed Enter on the page).
    answered: bool,
    /// The last step's shape, as logged (see [`step_shape`]).
    shape: String,
    /// When the person last sent anything (typed, tapped, pressed).
    touched: Option<std::time::Instant>,
}

/// A step's shape for the log: its host, its boxes' kinds, how many
/// choices, whether it has a main button. Never labels or values.
fn step_shape(step: &oxbot_browser::SignInStep) -> String {
    let kinds: Vec<&str> = step
        .fields
        .iter()
        .filter_map(|f| f["kind"].as_str())
        .collect();
    let labels = |list: &[serde_json::Value]| -> Vec<String> {
        list.iter().map(|v| v["label"].as_str().unwrap_or("").chars().take(40).collect()).collect()
    };
    format!(
        "{} boxes=[{}] labels={:?} choices={:?} button={:?}",
        web_host(&step.url).unwrap_or_default(),
        kinds.join(","),
        labels(&step.fields),
        labels(&step.choices),
        step.button.as_ref().and_then(|b| b["label"].as_str()).unwrap_or("")
    )
}

/// How often an open sign-in's page is looked at: whether it still asks
/// for something, or the person is signed in.
const STEP_CHECK: std::time::Duration = std::time::Duration::from_secs(2);
/// Looks in a row with nothing to answer before the page goes back to the
/// bot: as it opened (a home page with a Sign in link, a cookie banner)…
const IDLE_AT_START: u32 = 3;
/// …and after the person answered (the site still loading, then a page
/// oxbot can't read: the bot looks).
const IDLE_AFTER_ANSWER: u32 = 5;
/// …and on a page with only loose boxes or buttons (ones oxbot can't name):
/// longer, as the person may be using them…
const IDLE_LOOSE: u32 = 15;
/// …and never while the person sent something this recently.
const TYPING: std::time::Duration = std::time::Duration::from_secs(20);

/// When each bot's sign-ins for a site went back to it unfinished: after
/// [`HANDBACKS`] in [`ASKED_AGAIN`] the card stays with the person (a
/// picture to tap, a robot check), so a bot can't go round in circles.
type HandedBack = std::collections::HashMap<(String, String), Vec<std::time::Instant>>;
static HANDED_BACK: std::sync::LazyLock<std::sync::Mutex<HandedBack>> = std::sync::LazyLock::new(Default::default);
const HANDBACKS: usize = 3;

/// Whether a sign-in for `site` may still go back to `bot`.
fn may_hand_back(bot: &BotId, site: &str) -> bool {
    let key = (bot.to_string(), site.to_owned());
    let mut all = lock(&HANDED_BACK);
    let times = all.entry(key).or_default();
    times.retain(|at| at.elapsed() < ASKED_AGAIN);
    times.len() < HANDBACKS
}

fn handed_back(bot: &BotId, site: &str) {
    lock(&HANDED_BACK)
        .entry((bot.to_string(), site.to_owned()))
        .or_default()
        .push(std::time::Instant::now());
}

/// How a look at a sign-in page that asks for nothing ends it, if it does:
/// signed in once the person answered, the page is off the sign-in
/// addresses and the site's cookies moved; else back to the bot after
/// `idle` such looks in a row ([`IDLE_AT_START`], [`IDLE_AFTER_ANSWER`]),
/// if it `may_hand_back`.
#[expect(
    clippy::fn_params_excessive_bools,
    reason = "each is one thing oxbot saw; the tests read best this way"
)]
fn judge_step(
    url: &str,
    answered: bool,
    cookies_moved: bool,
    idle: u32,
    loose: bool,
    may_hand_back: bool,
) -> Option<Ended> {
    if answered && cookies_moved && !sign_in_address(url) {
        return Some(Ended::SignedIn);
    }
    let enough = if loose {
        IDLE_LOOSE
    } else if answered {
        IDLE_AFTER_ANSWER
    } else {
        IDLE_AT_START
    };
    (idle >= enough && may_hand_back).then(|| Ended::HandBack {
        url: url.to_owned(),
        answered,
    })
}

/// What `request_sign_in` tells the bot once the card for `site` ended,
/// and whether it's signed in. `minutes`: how long the person had.
fn sign_in_answer(site: &str, minutes: u64, ended: Ended) -> (bool, String) {
    match ended {
        Ended::SignedIn => (
            true,
            format!(
                "Signed in to {site}: the person answered the sign-in steps, the site's sign-in \
                 pages are done and it set its sign-in cookies. Carry on: open the page you need \
                 and check it shows their account. Only if it still shows you signed out, call \
                 request_sign_in again."
            ),
        ),
        Ended::HandBack {
            url,
            answered: false,
        } => (
            false,
            format!(
                "The sign-in page ({url}) doesn't ask for anything to fill in yet: no email, \
                 password or code boxes, and no choices. It's your page now: take a snapshot and \
                 do what gets to the sign-in form (click its Sign in or Log in link or button, \
                 accept or close a cookie banner or pop-up, pick the right account type). Then \
                 call request_sign_in again for {site}: it carries on from that page, and the \
                 person answers each step themselves. If the page already shows their account \
                 (their name, Sign out, My account), you're signed in: carry on. Never type \
                 passwords or codes yourself, and never ask the person whether they're signed in."
            ),
        ),
        Ended::HandBack {
            url,
            answered: true,
        } => (
            false,
            format!(
                "The person answered the sign-in steps, and the page ({url}) now asks for nothing \
                 oxbot can fill in, but oxbot can't tell yet whether they're signed in. It's your \
                 page now: take a snapshot. If it shows their account (their name, Sign out, My \
                 account, their policies or orders), you're signed in: carry on. If it shows \
                 another step (a Continue or Skip button, a 'trust this device' question, a \
                 pop-up, a Sign in link), click it, and call request_sign_in again for {site} \
                 as soon as a page asks for a password, a code or a choice only they can make. \
                 Never ask the person whether they're signed in: look."
            ),
        ),
        Ended::Person(SignInOutcome::Done) => (
            true,
            format!(
                "The user finished with the sign-in window for {site} (they pressed I'm \
                 signed in, or closed the window). The browser is yours again: open the page \
                 you need (don't reload: the sign-in page is closed), then check you're really \
                 signed in. If the site still shows you signed out, click its own Sign in link \
                 once: many sites sign in on a separate account site (Crave on \
                 account.bellmedia.ca, others with Google or Microsoft) and only learn you're \
                 signed in when it sends you back, which it now does at once. If you're still \
                 signed out after that, say so plainly (sign-ins are kept across restarts, so \
                 don't blame one) and don't ask to sign in again until the user asks you to."
            ),
        ),
        Ended::Person(SignInOutcome::Cancelled) => (
            false,
            "The sign-in was cancelled: the user pressed Cancel, or oxbot restarted. Tell \
             them you stopped because the site needs signing in, and that they can ask you \
             to try again."
                .to_owned(),
        ),
        Ended::Person(SignInOutcome::TimedOut) => (
            false,
            format!("The user didn't sign in within {minutes} minutes. Tell them you stopped."),
        ),
    }
}

/// How a sign-in card ended.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ended {
    /// The person pressed I'm signed in, Cancel, or didn't answer.
    Person(SignInOutcome),
    /// oxbot saw them through: nothing left to answer, off the sign-in
    /// pages, and the site set its sign-in cookies.
    SignedIn,
    /// The page asks for nothing oxbot can show, and oxbot can't tell
    /// whether they're signed in: the bot looks, from that page.
    HandBack {
        /// Where the page is.
        url: String,
        /// The person had answered a step.
        answered: bool,
    },
}

impl Hub {
    /// The sites `owner`'s browser signed in to through oxbot, newest first.
    #[must_use]
    pub fn sites(&self, owner: impl Into<BrowserOwner>) -> Vec<SiteInfo> {
        let owner = owner.into();
        let mut sites = self.store.sites(&owner).unwrap_or_else(|err| {
            tracing::warn!(%err, "couldn't read the signed-in sites");
            Vec::new()
        });
        if let Some(shared) = self.browser_for(&owner) {
            let names: Vec<&str> = sites.iter().map(|s| s.site.as_str()).collect();
            let icons = shared.browser.site_icons(&names);
            for (site, icon) in sites.iter_mut().zip(icons) {
                site.icon = icon;
            }
        }
        sites
    }

    /// `viewer`'s own browser, for Settings → Bots → Websites. Only the owner has
    /// one: everyone else's bots use the home browser.
    ///
    /// # Errors
    /// [`HubError::NotAllowed`] for someone oxbot can't place, or anyone
    /// but the owner.
    pub fn own_browser_of(&self, viewer: &Viewer) -> Result<BrowserOwner, HubError> {
        let viewer = self.resolve(viewer);
        let Some(id) = viewer.id.clone() else {
            return Err(HubError::NotAllowed(
                "oxbot doesn't know whose browser that is.".to_owned(),
            ));
        };
        let owner = BrowserOwner::Person(id);
        self.own_browser_allowed(&owner)?;
        Ok(owner)
    }

    /// The site lists `viewer` gets: the home browser's, then their own
    /// (the owner only: nobody else has a browser of their own), then the
    /// websites with fine-grained control (none any more: sent empty, for
    /// apps that still show the list).
    #[must_use]
    pub fn sites_for(&self, viewer: &Viewer) -> Vec<ServerMsg> {
        let viewer = self.resolve(viewer);
        let mut lists = vec![ServerMsg::Sites {
            sites: self.sites(BrowserOwner::Home),
            owner: None,
            owner_id: None,
        }];
        if let Some(id) = viewer
            .id
            .as_ref()
            .filter(|id| self.is_owner_person(id.as_str()))
        {
            lists.push(ServerMsg::Sites {
                sites: self.sites(BrowserOwner::Person(id.clone())),
                owner: Some(viewer.name.clone()),
                owner_id: Some(id.to_string()),
            });
        }
        lists.push(ServerMsg::FineGrainedSites {
            sites: self.fine_grained_sites(),
        });
        lists
    }

    pub(super) fn announce_sites(&self, shared: &Shared) {
        self.announce(ServerMsg::Sites {
            sites: self.sites(&shared.owner),
            owner: self.owner_label(&shared.owner),
            owner_id: super::owner_id(&shared.owner),
        });
    }

    /// Opens a sign-in window on `url` in `owner`'s browser, for signing in
    /// to a site before any bot asks. When the window closes, the site joins
    /// that browser's list.
    ///
    /// # Errors
    /// [`HubError::BrowserBusy`] while a bot is using that browser, or
    /// [`HubError::BadSite`] if `url` isn't a web address.
    pub async fn add_sign_in(
        &self,
        url: &str,
        owner: impl Into<BrowserOwner>,
    ) -> Result<(), HubError> {
        let url = url.trim();
        let url = if url.contains("://") {
            url.to_owned()
        } else {
            format!("https://{url}")
        };
        let host = web_host(&url).ok_or_else(|| HubError::BadSite(url.clone()))?;
        let owner = owner.into();
        self.own_browser_allowed(&owner)?;
        let shared = self.idle_browser(&owner)?;
        let before = self.cookies_before_sign_in(&shared).await;
        *lock(&shared.adding_site) = Some(AddingSite { host, before });
        if let Err(err) = shared.browser.open_window(&url).await {
            // No window, so nothing to add when one closes.
            lock(&shared.adding_site).take();
            return Err(err.into());
        }
        Ok(())
    }

    /// Checks a browser's list against its cookies, drops sites it's no
    /// longer signed in to (say, the window closed before signing in, or
    /// the address was mistyped; never one on the home network), and
    /// tells every client. Returns whether the cookies could be read.
    pub(super) async fn refresh_sites(&self, shared: &Shared) -> bool {
        let checked = match shared.browser.cookie_sites().await {
            Ok(held) => {
                self.keep_sites_with_cookies(shared, held);
                true
            }
            Err(err) => {
                tracing::debug!(%err, "couldn't check the browser's cookies");
                false
            }
        };
        self.announce_sites(shared);
        checked
    }

    /// Drops `shared`'s sites with no cookie in `held` (sites with
    /// cookies), except ones on the home network.
    fn keep_sites_with_cookies(&self, shared: &Shared, mut held: Vec<String>) {
        // Devices on the home network often sign in without cookies
        // (a router's password box): cookies say nothing about them.
        held.extend(
            self.store
                .sites(&shared.owner)
                .unwrap_or_default()
                .into_iter()
                .map(|s| s.site)
                .filter(|s| is_home_network(&format!("https://{s}/"))),
        );
        match self.store.keep_only_sites(&shared.owner, &held) {
            Ok(gone) if !gone.is_empty() => tracing::info!(
                browser = %shared.owner,
                dropped = gone.len(),
                "no sign-in cookies left for some sites; dropped them"
            ),
            Ok(_) => {}
            Err(err) => tracing::warn!(%err, "couldn't drop signed-out sites"),
        }
        if let Err(err) = self.store.site_check_done(&shared.owner) {
            tracing::warn!(%err, "couldn't note the sites were checked");
        }
    }

    /// The browser's cookies just before a sign-in window opens, to compare
    /// with after. `None` if they can't be read (then any cookie counts).
    async fn cookies_before_sign_in(&self, shared: &Shared) -> Option<CookieMarks> {
        match shared.browser.cookie_marks().await {
            Ok(marks) => Some(marks),
            Err(err) => {
                tracing::debug!(%err, "couldn't read the cookies before signing in");
                None
            }
        }
    }

    /// After a sign-in window for `host` closes: the site goes on the list
    /// if [`keep_signed_in_site`] says so, the rest of the list is checked
    /// against the cookies, and every client is told. Returns whether the
    /// site was kept.
    async fn settle_sign_in(
        &self,
        shared: &Shared,
        host: &str,
        before: Option<CookieMarks>,
    ) -> bool {
        let site = site_of(host);
        let listed = self
            .store
            .sites(&shared.owner)
            .unwrap_or_default()
            .iter()
            .any(|s| s.site == site);
        // Both sets of value hashes go as soon as they're compared.
        let (keep, held, after_marks) = match shared.browser.cookie_marks().await {
            Ok(after) => (
                keep_signed_in_site(&site, listed, before.as_ref(), &after),
                Some(after.sites()),
                Some(after),
            ),
            Err(err) => {
                // Can't tell: keep it, as the user says they signed in.
                tracing::debug!(%err, "couldn't read the cookies after signing in");
                (true, None, None)
            }
        };
        // The site the sign-in ended on, when it isn't the one asked for
        // (gmail.com ends on mail.google.com): it holds the sign-in's
        // cookies, so it goes on the list too if the window changed them.
        // Bots' checks go by the page's site, and the list keeps it.
        let ended = match (&after_marks, shared.browser.sign_in_last_url().await) {
            (Some(after), Some(url)) => web_host(&url)
                .map(|host| site_of(&host))
                .filter(|end| *end != site && !is_home_network(&url))
                .filter(|end| {
                    let listed = self
                        .store
                        .sites(&shared.owner)
                        .unwrap_or_default()
                        .iter()
                        .any(|s| s.site == *end);
                    keep_signed_in_site(end, listed, before.as_ref(), after)
                }),
            _ => None,
        };
        drop(before);
        drop(after_marks);
        if let Some(end) = &ended
            && let Err(err) = self.store.add_site(&shared.owner, end)
        {
            tracing::warn!(%err, "couldn't remember the site the sign-in ended on");
        }
        if keep {
            if let Err(err) = self.store.add_site(&shared.owner, &site) {
                tracing::warn!(%err, "couldn't remember the site");
            }
        } else {
            tracing::info!(browser = %shared.owner, "the sign-in window left no new cookies; not adding the site");
        }
        if let Some(held) = held {
            self.keep_sites_with_cookies(shared, held);
        }
        self.announce_sites(shared);
        keep || ended.is_some()
    }

    /// Shows `site` in `owner`'s visible Chrome window, e.g. to check an
    /// account. Closing the window goes back to hidden Chrome.
    ///
    /// # Errors
    /// [`HubError::BrowserBusy`] while a bot is using that browser, or
    /// [`HubError::BadSite`] if `site` isn't on its list.
    pub async fn open_site(
        &self,
        site: &str,
        owner: impl Into<BrowserOwner>,
    ) -> Result<(), HubError> {
        let owner = owner.into();
        self.own_browser_allowed(&owner)?;
        // Only a site on that browser's list, never any address a client sends.
        let known = self
            .store
            .sites(&owner)
            .unwrap_or_default()
            .iter()
            .any(|s| s.site == site);
        if !known {
            return Err(HubError::BadSite(site.to_owned()));
        }
        let shared = self.idle_browser(&owner)?;
        shared
            .browser
            .open_window(&format!("https://{site}"))
            .await?;
        Ok(())
    }

    /// Signs `owner`'s browser out of `site` only.
    ///
    /// # Errors
    /// [`HubError::BrowserBusy`] while a bot is using that browser, or the
    /// browser's error.
    pub async fn sign_out_site(
        &self,
        site: &str,
        owner: impl Into<BrowserOwner>,
    ) -> Result<(), HubError> {
        let owner = owner.into();
        self.own_browser_allowed(&owner)?;
        let shared = self.browser_for(&owner).ok_or(HubError::NoBrowser)?;
        let Ok(_guard) = Arc::clone(&shared.lease).try_lock_owned() else {
            return Err(self.busy_error(&shared));
        };
        shared.browser.sign_out_site(site).await?;
        let removed = self.store.remove_site(&owner, site);
        lock(&shared.last).take();
        self.announce_sites(&shared);
        removed?;
        self.notice_for(
            &owner,
            &format!("Signed out of {site}. Bots will ask you to sign in again if they need it."),
        );
        Ok(())
    }

    /// Shares `viewer`'s own sign-in to `site` with the home: copies that
    /// site's cookies from their browser into the home one, so shared bots
    /// are signed in too, and lists it there. Their own copy stays, so
    /// their private bots keep working. Every client hears both lists.
    ///
    /// # Errors
    /// [`HubError::NotAllowed`] for someone oxbot can't place, a kid
    /// account (the home browser is everyone's), a site not on their own
    /// list or one their browser holds no cookies for;
    /// [`HubError::BrowserBusy`] while a bot uses either browser,
    /// or the browser's error.
    pub async fn share_site(&self, site: &str, viewer: &Viewer) -> Result<(), HubError> {
        let viewer = self.resolve(viewer);
        let Some(person) = viewer.id.clone() else {
            return Err(HubError::NotAllowed(
                "oxbot doesn't know whose sign-in that is.".to_owned(),
            ));
        };
        if self.role_of(&person) == Role::Kid {
            return Err(HubError::NotAllowed(
                "Ask a grown-up to share a sign-in with everyone at home.".to_owned(),
            ));
        }
        let own = BrowserOwner::Person(person);
        // Only the owner has sign-ins of their own to share.
        self.own_browser_allowed(&own)?;
        // Only a site on their own list, never any address a client sends.
        let site = self
            .store
            .sites(&own)
            .unwrap_or_default()
            .into_iter()
            .map(|s| s.site)
            .find(|s| s == site)
            .ok_or_else(|| {
                HubError::NotAllowed(format!("You aren't signed in to {site} on your own."))
            })?;
        let from = self.browser_for(&own).ok_or(HubError::NoBrowser)?;
        let to = self
            .browser_for(&BrowserOwner::Home)
            .ok_or(HubError::NoBrowser)?;
        let Ok(_from_lease) = Arc::clone(&from.lease).try_lock_owned() else {
            return Err(self.busy_error(&from));
        };
        let Ok(_to_lease) = Arc::clone(&to.lease).try_lock_owned() else {
            return Err(self.busy_error(&to));
        };
        let cookies = from.browser.site_cookies(&site).await?;
        if cookies.is_empty() {
            return Err(HubError::NotAllowed(format!(
                "You're no longer signed in to {site}. Sign in again, then share it."
            )));
        }
        to.browser.add_cookies(cookies).await?;
        self.store.add_site(&BrowserOwner::Home, &site)?;
        tracing::info!(browser = %own, "shared a sign-in with the home browser");
        self.announce_sites(&to);
        self.announce_sites(&from);
        self.notice_for(
            &own,
            &format!("{site} is shared: bots everyone uses are signed in to it too."),
        );
        Ok(())
    }

    /// A bot asks the user to sign in at `url`. Shows its people a card and
    /// waits until they're done, give up, or don't answer in time. Returns
    /// whether they signed in, and what to tell the bot.
    ///
    /// `for_them`: whether the bot acts in the person's account there (their
    /// cart, an order, a booking, their own things). `Some(false)`, only
    /// looking around, gets no card: most sites can be browsed signed out.
    pub async fn request_sign_in(
        &self,
        bot: &BotId,
        url: &str,
        why: &str,
        for_them: Option<bool>,
    ) -> (bool, String) {
        let Some(shared) = self
            .bot(bot.as_str())
            .ok()
            .and_then(|b| self.browser_of(&b))
        else {
            return (false, "This oxbot has no browser.".to_owned());
        };
        let Some(host) = web_host(url).filter(|_| !oxbot_browser::is_home_network(url)) else {
            return (
                false,
                "request_sign_in needs a web address on the internet (https://…), not one on the home computer or the home network.".to_owned(),
            );
        };
        // The list and the cookies go by the main site (www.walmart.ca is
        // walmart.ca): asked by a page's host, it was never found.
        let site = site_of(&host);
        // Signed in before (on the list, its cookies in the browser): never
        // trusted as is, as "remember me" often isn't kept. oxbot looks at
        // the site first; only a page with no sign-in form, off the login
        // pages, skips the card. Asked again soon after, the card anyway.
        if self.signed_in_to(&shared, &site).await
            && !asked_again(bot, &site)
            && still_signed_in(&shared, url).await
        {
            tracing::info!(%bot, %site, "checked the site: still signed in; no sign-in card");
            return (
                true,
                format!(
                    "oxbot just checked {site}: it's still signed in (no sign-in form). Carry on \
                     with what you were doing. If a page still says you're signed out (its Sign \
                     in button where the account should be), call request_sign_in again for it."
                ),
            );
        }
        // Only looking around: no sign-in.
        if for_them == Some(false) {
            tracing::info!(%bot, %site, "a sign-in only to browse; no card");
            return (
                false,
                format!(
                    "No sign-in for {site}: you're only looking around, and that works signed out \
                     (prices, products, recipes, opening hours). Carry on without signing in. Sign \
                     in only to act in the person's own account there (their cart, an order, a \
                     booking, their own things), or if the site refuses to show anything signed out."
                ),
            );
        }
        let minutes = self.answer_wait(bot, self.config.sign_in_timeout).as_secs() / 60;
        // The bot is on the site already (it clicked on after an earlier
        // step): the sign-in goes on from that page, as it is.
        let here = shared
            .browser
            .page_url(None)
            .await
            .and_then(|u| web_host(&u))
            .is_some_and(|h| site_of(&h) == site);
        let ended = self
            .sign_in_card(bot, &shared, url, host.clone(), why, None, here)
            .await;
        sign_in_answer(&site, minutes, ended)
    }

    /// Shows `bot`'s people a sign-in card for `site` (opening the window
    /// on `url` right away, or going on from the bot's own page if `here`;
    /// the card's button is the fallback), and follows its steps: every
    /// [`STEP_CHECK`] it looks whether the page still asks for something.
    /// Ends when the person is through ([`Ended::SignedIn`]), the page asks
    /// for nothing oxbot can show ([`Ended::HandBack`], the page staying as
    /// the bot's), or the person answers the card or doesn't in time. Then
    /// settles the site's place on the list and notes it in the chat.
    /// `before` is what oxbot held back until they sign in (see
    /// [`Hub::sign_in_before`]).
    #[expect(
        clippy::too_many_arguments,
        reason = "one call site; each is a different thing"
    )]
    async fn sign_in_card(
        &self,
        bot: &BotId,
        shared: &Arc<Shared>,
        url: &str,
        site: String,
        why: &str,
        before: Option<String>,
        here: bool,
    ) -> Ended {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let request = SignInRequest {
            id,
            bot: bot.to_string(),
            url: url.to_owned(),
            site: site.clone(),
            why: why.trim().to_owned(),
            before,
            window_open: false,
            // A person's own browser: only they sign it in, even when
            // others may use the bot (shared with picked people).
            only: match &shared.owner {
                BrowserOwner::Person(id) => Some(id.to_string()),
                BrowserOwner::Home => None,
            },
        };
        let (tx, mut rx) = oneshot::channel();
        lock(&self.sign_ins).insert(id, (request.clone(), tx));
        lock(&self.sign_in_steps).insert(
            id,
            Steps {
                here,
                ..Steps::default()
            },
        );
        let _ = self.updates.send(ServerMsg::SignInNeeded(request));
        let _ = self.updates.send(ServerMsg::Activity {
            bot: bot.to_string(),
            text: format!("Waiting for you to sign in to {site}…"),
        });
        tracing::info!(%bot, browser = %shared.owner, here, "asking the user to sign in");
        self.scheduled_run_waiting(bot, "needs you to sign in");
        let cookies_before = self.cookies_before_sign_in(shared).await;
        // Open the sign-in window right away; the card's button is the fallback.
        if let Err(err) = self.open_sign_in(id).await {
            tracing::warn!(%bot, %err, "couldn't open the sign-in window");
        }

        let wait = tokio::time::sleep(self.answer_wait(bot, self.config.sign_in_timeout));
        tokio::pin!(wait);
        let mut look =
            tokio::time::interval_at(tokio::time::Instant::now() + STEP_CHECK, STEP_CHECK);
        look.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        // The cookies once the first page is up: what the steps change.
        let mut baseline: Option<CookieMarks> = None;
        let mut idle = 0;
        let ended = loop {
            tokio::select! {
                answer = &mut rx => break Ended::Person(match answer {
                    Ok(true) => SignInOutcome::Done,
                    Ok(false) | Err(_) => SignInOutcome::Cancelled,
                }),
                () = &mut wait => {
                    self.resolve_sign_in(id, false);
                    break Ended::Person(SignInOutcome::TimedOut);
                }
                _ = look.tick() => {
                    if let Some(ended) = self.look_at_step(bot, shared, id, &site, &mut baseline, &mut idle).await {
                        // Over without the person's answer: the card goes.
                        if lock(&self.sign_ins).remove(&id).is_some() {
                            let _ = self.updates.send(ServerMsg::SignInResolved {
                                id,
                                signed_in: ended == Ended::SignedIn,
                            });
                        }
                        break ended;
                    }
                }
            }
        };
        lock(&self.sign_in_steps).remove(&id);
        tracing::info!(%bot, ?ended, "the sign-in ended");
        let (done, answered) = match &ended {
            Ended::Person(outcome) => (*outcome == SignInOutcome::Done, false),
            Ended::SignedIn => (true, true),
            Ended::HandBack { answered, .. } => (false, *answered),
        };
        if matches!(ended, Ended::HandBack { .. }) {
            handed_back(bot, &site);
            shared.browser.close_window_keep_page().await;
        } else {
            shared.browser.close_window().await;
        }
        // Handed back after the person answered, they may well be signed in:
        // the site goes on the list if the steps left it new cookies.
        if (done || answered) && self.settle_sign_in(shared, &site, cookies_before).await {
            // Shown on the person's devices now (the app's own line says it
            // too, from its next release).
            self.notice_for(
                &shared.owner,
                &format!(
                    "Signed in to {site}. oxbot remembers this sign-in for your bots; sign out of \
                     it any time in Settings → Bots → Websites."
                ),
            );
        }
        // The chat's line: how it ended for the person (one handed back to
        // the bot isn't over for them yet, so none).
        let outcome = match &ended {
            Ended::Person(outcome) => Some(*outcome),
            Ended::SignedIn => Some(SignInOutcome::Done),
            Ended::HandBack { .. } => None,
        };
        if let Some(outcome) = outcome
            && let Err(err) = self.record(bot, EventKind::SignIn { site, outcome })
        {
            tracing::warn!(%err, "couldn't record the sign-in");
        }
        ended
    }

    /// One look at open sign-in `id`'s page (see [`Hub::sign_in_card`]):
    /// how it ended, if it has. `idle` counts looks in a row that found
    /// nothing to answer; `baseline` is the cookies from the first look.
    async fn look_at_step(
        &self,
        bot: &BotId,
        shared: &Arc<Shared>,
        id: u64,
        site: &str,
        baseline: &mut Option<CookieMarks>,
        idle: &mut u32,
    ) -> Option<Ended> {
        let open = lock(&self.sign_ins)
            .get(&id)
            .is_some_and(|(r, _)| r.window_open);
        if !open {
            return None;
        }
        let mut step = shared
            .browser
            .sign_in_state(std::time::Duration::ZERO)
            .await
            .ok()?;
        // What signing in needs on this page, as the AI reads it (once per
        // page as it looks); the adapter's guess when there's no AI.
        let reading = self.read_sign_in(bot, &step).await;
        if let Some(pick) = &reading {
            pick.apply(&mut step);
        }
        if baseline.is_none() {
            *baseline = shared.browser.cookie_marks().await.ok();
        }
        let shape = step_shape(&step);
        let (answered, typing) = {
            let mut all = lock(&self.sign_in_steps);
            let steps = all.get_mut(&id)?;
            if steps.shape != shape {
                tracing::info!(%bot, step = %shape, answered = steps.answered, "a sign-in step");
                steps.shape = shape;
            }
            (steps.answered, steps.touched.is_some_and(|t| t.elapsed() < TYPING))
        };
        // The page shows them signed in (their account, Sign out), off the
        // sign-in pages, with nothing left to fill in: done, whatever the
        // cookies say.
        let shows_signed_in = reading.as_ref().map_or(step.sign_out, |p| p.signed_in);
        if shows_signed_in && !sign_in_address(&step.url) && !step.asks_strongly() {
            tracing::info!(%bot, url = %step.url, "the page shows them signed in");
            return Some(Ended::SignedIn);
        }
        // Boxes or choices oxbot knows (a password, a code, "Text me"):
        // the person's step.
        if step.asks_strongly() {
            *idle = 0;
            return None;
        }
        // Only loose ones (or none): signed in, if the site says so; else
        // the person may be using them, for a while.
        let loose = step.asks();
        if loose && typing {
            *idle = 0;
        } else {
            *idle += 1;
        }
        // The cookies are read only when they could decide it.
        // Unreadable, they say nothing: the bot looks instead.
        let cookies_moved = if answered && !sign_in_address(&step.url) {
            shared.browser.cookie_marks().await.is_ok_and(|now| {
                let ended_on = web_host(&step.url).map(|h| site_of(&h));
                let moved = |s: &str| match baseline.as_ref() {
                    Some(before) => now.changed_since(before, s),
                    None => now.has(s),
                };
                moved(site) || ended_on.as_deref().is_some_and(moved)
            })
        } else {
            false
        };
        judge_step(
            &step.url,
            answered,
            cookies_moved,
            *idle,
            loose,
            may_hand_back(bot, site),
        )
    }

    /// Whether `shared`'s browser is signed in to `site` (a main domain):
    /// it's on the browser's list (what Settings → Bots → Websites shows), and,
    /// as the list is only checked against the cookies now and then, the
    /// browser still holds cookies for it. If the cookies can't be read,
    /// the list decides.
    pub(super) async fn signed_in_to(&self, shared: &Shared, site: &str) -> bool {
        let listed = self
            .store
            .sites(&shared.owner)
            .unwrap_or_default()
            .iter()
            .any(|s| s.site == site);
        if !listed {
            return false;
        }
        match shared.browser.cookie_sites().await {
            Ok(held) => held.iter().any(|s| s == site),
            Err(err) => {
                tracing::debug!(%err, "couldn't check the browser's cookies; the list decides");
                true
            }
        }
    }

    /// Whether `bot`'s browser is signed in to the site of `page_url`. A
    /// page off the web, or no browser, counts as signed in (oxbot can't
    /// tell, so it stays careful).
    pub(super) async fn signed_in_at(&self, bot: &Bot, page_url: Option<&str>) -> bool {
        let Some(host) = page_url.filter(|u| !is_home_network(u)).and_then(web_host) else {
            return true;
        };
        let Some(shared) = self.browser_of(bot) else {
            return true;
        };
        self.signed_in_to(&shared, &site_of(&host)).await
    }

    /// Before `action` (adding to a cart, checking out, booking…) on the
    /// page at `page_url`, makes sure `bot`'s browser (the one it drives:
    /// the home browser, or its maker's own) is signed in to the page's
    /// site, so nothing lands in a guest cart or a guest order only oxbot's
    /// Chrome sees. Signed in: `None`, and the usual approval follows. Not:
    /// the person is asked to sign in first (one step of a batch only says
    /// it would ask); `None` once they have, else the refusal for the bot.
    /// A page off the web, or no browser, has nothing to check.
    pub(super) async fn sign_in_before(
        &self,
        bot: &Bot,
        action: AccountAction,
        page_url: Option<&str>,
        quiet: bool,
    ) -> Option<Decision> {
        let url = page_url.filter(|u| !is_home_network(u))?;
        let host = web_host(url)?;
        let shared = self.browser_of(bot)?;
        let site = site_of(&host);
        if self.signed_in_to(&shared, &site).await {
            return None;
        }
        let doing = action.doing();
        if quiet {
            return Some(Decision::WouldAsk(format!(
                "sign in to {site} before {doing}"
            )));
        }
        // No sign-in card unless the person asked for their own account
        // there: the bot asks with request_sign_in then.
        Some(Decision::Deny(format!(
            "Not signed in to {site}, so {}: that needs the person's account there. Skip it and \
             carry on with the rest, and tell them at the end. Only if they asked you to use \
             their own account or data on {site} (adding to their cart there, ordering, booking, \
             or checking their things), ask them to sign in with request_sign_in.",
            action.nothing()
        )))
    }

    /// Opens the sign-in window for request `id`, in its bot's browser.
    ///
    /// # Errors
    /// Fails if there's no such request or Chrome can't start.
    pub async fn open_sign_in(&self, id: u64) -> Result<(), HubError> {
        let request = lock(&self.sign_ins).get(&id).map(|(r, _)| r.clone());
        let Some(mut request) = request else {
            return Err(HubError::UnknownBot(format!("sign-in {id}")));
        };
        let shared = self
            .bot(&request.bot)
            .ok()
            .and_then(|b| self.browser_of(&b))
            .ok_or(HubError::NoBrowser)?;
        let here = lock(&self.sign_in_steps).get(&id).is_some_and(|s| s.here);
        if here {
            shared.browser.open_window_here(&request.url).await?;
        } else {
            shared.browser.open_window(&request.url).await?;
        }
        request.window_open = true;
        if let Some(entry) = lock(&self.sign_ins).get_mut(&id) {
            entry.0.window_open = true;
        }
        let _ = self.updates.send(ServerMsg::SignInNeeded(request));
        Ok(())
    }

    /// The page of open sign-in `id` as it looks now, for a device that
    /// can't see the window (see [`ServerMsg::SignInFrame`]).
    ///
    /// # Errors
    /// The sign-in isn't open, or the browser couldn't show it.
    ///
    /// `full`: the whole page, a step to read and answer; else the screen.
    pub async fn sign_in_frame(&self, id: u64, full: bool) -> Result<ServerMsg, HubError> {
        let shared = self.open_sign_in_browser(id)?;
        let frame = shared.browser.sign_in_frame(full).await?;
        let mut step = frame.step;
        // What the AI picked for this page; while it's still reading it,
        // nothing yet (the card says it's looking at the page).
        match self.sign_in_reading(&step) {
            Ok(Some(pick)) => pick.apply(&mut step),
            Ok(None) => {}
            Err(()) => {
                step.fields.clear();
                step.choices.clear();
                step.button = None;
            }
        }
        Ok(ServerMsg::SignInFrame {
            id,
            image: frame.image,
            width: frame.width,
            height: frame.height,
            url: frame.url,
            fields: step
                .fields
                .into_iter()
                .filter_map(|f| serde_json::from_value(f).ok())
                .collect(),
            choices: step
                .choices
                .into_iter()
                .filter_map(|c| serde_json::from_value(c).ok())
                .collect(),
            button: step.button.and_then(|b| serde_json::from_value(b).ok()),
            heading: step.heading,
            full: frame.full,
        })
    }

    /// The person's tap, typing, key or scroll on open sign-in `id`'s
    /// page, from their device.
    ///
    /// # Errors
    /// The sign-in isn't open, or the browser refused it.
    pub async fn sign_in_input(&self, id: u64, input: SignInInput) -> Result<(), HubError> {
        let shared = self.open_sign_in_browser(id)?;
        // What answers a step: oxbot then watches for the person getting
        // through (filling a box alone doesn't).
        let answers = match &input {
            SignInInput::Submit { .. }
            | SignInInput::Press { .. }
            | SignInInput::Tap { .. }
            | SignInInput::TapPage { .. } => true,
            SignInInput::Key { key } => key == "Enter",
            _ => false,
        };
        if let Some(steps) = lock(&self.sign_in_steps).get_mut(&id) {
            steps.answered |= answers;
            steps.touched = Some(std::time::Instant::now());
        }
        let input = serde_json::to_value(input).unwrap_or_default();
        shared.browser.sign_in_input(input).await?;
        Ok(())
    }

    /// The browser of sign-in `id`, once its window is open.
    fn open_sign_in_browser(&self, id: u64) -> Result<Arc<super::Shared>, HubError> {
        let request = lock(&self.sign_ins).get(&id).map(|(r, _)| r.clone());
        let Some(request) = request else {
            return Err(HubError::UnknownBot(format!("sign-in {id}")));
        };
        if !request.window_open {
            return Err(HubError::NotAllowed("Open the sign-in first.".to_owned()));
        }
        self.bot(&request.bot)
            .ok()
            .and_then(|b| self.browser_of(&b))
            .ok_or(HubError::NoBrowser)
    }

    /// Whether `viewer` may see (and answer) sign-in request `id`.
    #[must_use]
    pub fn sign_in_visible(&self, id: u64, viewer: &Viewer) -> bool {
        let card = lock(&self.sign_ins).get(&id).map(|(r, _)| r.clone());
        let viewer = self.resolve(viewer);
        card.is_some_and(|r| self.bot_for(&r.bot, &viewer).is_ok() && signs_in(&r, &viewer))
    }

    /// The user finished (`true`) or gave up on (`false`) a sign-in. Returns
    /// whether it was still open.
    pub fn resolve_sign_in(&self, id: u64, signed_in: bool) -> bool {
        let entry = lock(&self.sign_ins).remove(&id);
        let Some((_, tx)) = entry else { return false };
        let _ = tx.send(signed_in);
        let _ = self.updates.send(ServerMsg::SignInResolved {
            id,
            signed_in: false,
        });
        true
    }

    /// Sign-in requests still waiting for the user.
    #[must_use]
    pub fn pending_sign_ins(&self) -> Vec<SignInRequest> {
        lock(&self.sign_ins)
            .values()
            .map(|(r, _)| r.clone())
            .collect()
    }

    /// A browser's sign-in window closed: requests on it whose window was
    /// open count as done (the user closes it when they've signed in).
    /// A site added from Settings is kept only if the window left new
    /// cookies for it (a cancelled or mistyped sign-in leaves none).
    pub(super) fn sign_in_window_closed(&self, shared: &Arc<Shared>) {
        if let Some(adding) = lock(&shared.adding_site).take()
            && let Some(hub) = self.me.upgrade()
        {
            let shared = Arc::clone(shared);
            tokio::spawn(async move {
                hub.settle_sign_in(&shared, &adding.host, adding.before)
                    .await;
            });
        }
        let ids: Vec<u64> = lock(&self.sign_ins)
            .iter()
            .filter(|(_, (r, _))| {
                r.window_open
                    && self
                        .bot(&r.bot)
                        .is_ok_and(|b| self.browser_owner_of(&b).as_ref() == Some(&shared.owner))
            })
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.resolve_sign_in(id, true);
        }
    }

    pub(super) fn cancel_sign_ins(&self, bot: &BotId) {
        let ids: Vec<u64> = lock(&self.sign_ins)
            .iter()
            .filter(|(_, (r, _))| r.bot == bot.as_str())
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.resolve_sign_in(id, false);
        }
    }
}

/// Whether `viewer` may see and answer sign-in request `r` (besides being
/// able to open its bot): the home computer, or anyone for the home's browser, but a
/// person's own browser only by that person (by id).
#[must_use]
pub fn signs_in(r: &SignInRequest, viewer: &Viewer) -> bool {
    viewer.home_computer
        || r.only
            .as_deref()
            .is_none_or(|id| viewer.is_person(Some(id), None))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn marks(cookies: &[(&str, &str)]) -> CookieMarks {
        let cookies: Vec<serde_json::Value> = cookies
            .iter()
            .map(|(name, domain)| json!({ "name": name, "domain": domain, "path": "/" }))
            .collect();
        CookieMarks::from_cookies(&cookies)
    }

    #[test]
    fn a_new_site_is_kept_only_if_the_window_left_new_cookies() {
        // Visited before: an old cookie, so having one proves nothing.
        let before = marks(&[("prefs", ".bank.example")]);
        let cancelled = before.clone();
        assert!(!keep_signed_in_site(
            "bank.example",
            false,
            Some(&before),
            &cancelled
        ));
        let signed_in = marks(&[("prefs", ".bank.example"), ("session", "bank.example")]);
        assert!(keep_signed_in_site(
            "bank.example",
            false,
            Some(&before),
            &signed_in
        ));
        // A mistyped address leaves no cookie at all.
        assert!(!keep_signed_in_site(
            "bnak.example",
            false,
            Some(&before),
            &signed_in
        ));
    }

    #[test]
    fn a_new_site_is_kept_if_the_window_changed_an_old_cookie() {
        let sid = |value: &str| {
            CookieMarks::from_cookies(&[
                json!({ "name": "sid", "domain": ".bank.example", "path": "/", "value": value }),
            ])
        };
        let before = sid("guest");
        assert!(!keep_signed_in_site(
            "bank.example",
            false,
            Some(&before),
            &sid("guest")
        ));
        assert!(keep_signed_in_site(
            "bank.example",
            false,
            Some(&before),
            &sid("signed-in")
        ));
    }

    #[test]
    fn listed_and_home_network_sites_stay_and_unknown_before_takes_any_cookie() {
        let none = CookieMarks::default();
        let before = marks(&[("sid", ".mail.example")]);
        assert!(
            keep_signed_in_site("mail.example", true, Some(&before), &before),
            "already signed in before"
        );
        assert!(keep_signed_in_site(
            "192.168.1.1",
            false,
            Some(&none),
            &none
        ));
        assert!(keep_signed_in_site(
            "router.local",
            false,
            Some(&none),
            &none
        ));
        // Cookies from before unknown: any cookie for it will do.
        assert!(keep_signed_in_site("mail.example", false, None, &before));
        assert!(!keep_signed_in_site("other.example", false, None, &before));
    }

    #[test]
    fn a_page_asking_nothing_is_signed_in_only_after_an_answer_off_the_sign_in_pages_with_new_cookies()
     {
        let home = "https://www.rbcinsurance.com/my-account/policies";
        assert_eq!(judge_step(home, true, true, 1, false, true), Some(Ended::SignedIn));
        // Not before the person answered (a landing page's own cookies).
        assert_eq!(judge_step(home, false, true, 1, false, true), None);
        // Still on a sign-in address, or no new cookies: not yet…
        assert_eq!(
            judge_step(
                "https://www.rbcinsurance.com/login/mfa",
                true,
                true,
                1,
                false,
                true
            ),
            None
        );
        assert_eq!(judge_step(home, true, false, 1, false, true), None);
        // …and after a while the bot looks.
        assert_eq!(
            judge_step(home, true, false, IDLE_AFTER_ANSWER, false, true),
            Some(Ended::HandBack {
                url: home.to_owned(),
                answered: true
            })
        );
    }

    #[test]
    fn loose_boxes_never_keep_a_signed_in_card_open_and_go_back_to_the_bot_only_later() {
        let home = "https://www.rbcinsurance.com/my-account/policies";
        // An account page with a box oxbot can't name: signed in all the same.
        assert_eq!(
            judge_step(home, true, true, 1, true, true),
            Some(Ended::SignedIn)
        );
        // Not signed in yet: the person has a while to use the boxes.
        assert_eq!(
            judge_step(home, true, false, IDLE_AFTER_ANSWER, true, true),
            None
        );
        assert_eq!(
            judge_step(home, true, false, IDLE_LOOSE, true, true),
            Some(Ended::HandBack {
                url: home.to_owned(),
                answered: true
            })
        );
    }

    #[test]
    fn a_page_with_nothing_to_answer_goes_back_to_the_bot_unless_it_went_back_too_often() {
        let start = "https://www.rbcinsurance.com/";
        assert_eq!(
            judge_step(start, false, false, IDLE_AT_START - 1, false, true),
            None
        );
        assert_eq!(
            judge_step(start, false, false, IDLE_AT_START, false, true),
            Some(Ended::HandBack {
                url: start.to_owned(),
                answered: false
            })
        );
        assert_eq!(
            judge_step(start, false, false, 50, false, false),
            None,
            "the card stays with the person"
        );
        let bot = BotId::new("hand-back-test").unwrap();
        for _ in 0..HANDBACKS {
            assert!(may_hand_back(&bot, "example.org"));
            handed_back(&bot, "example.org");
        }
        assert!(!may_hand_back(&bot, "example.org"));
        assert!(may_hand_back(&bot, "example.com"), "per site");
    }

    #[tokio::test]
    async fn sharing_a_sign_in_copies_it_into_the_home_browser() {
        let tmp = tempfile::tempdir().unwrap();
        let bots = tmp.path().join("bots");
        std::fs::create_dir_all(&bots).unwrap();
        let mut tools = oxbot_browser::ToolsConfig::in_home(&tmp.path().join("home"));
        tools.camoufox = oxbot_browser::CamoufoxTool::in_checkout().map(|mut t| {
            t.headless = true;
            t
        });
        let real = tools.camoufox.is_some();
        let hub = Hub::new(
            vec![],
            crate::store::Store::open_in_memory().unwrap(),
            crate::HubConfig {
                browser: Some(oxbot_browser::Tools::new(tools)),
                ..crate::HubConfig::new(&bots)
            },
        );
        let jay = hub.owner_person("Jay").unwrap();
        let kim = hub.person_named("Kim").unwrap();
        hub.store.set_role(&kim.id, Role::Kid).unwrap();
        let jay_phone = Viewer::person(jay.id.clone(), "Jay", false);
        let mine = BrowserOwner::Person(jay.id.clone());
        let refused = |r: Result<(), HubError>| match r {
            Err(HubError::NotAllowed(why)) => why,
            other => panic!("{other:?}"),
        };
        // Only a site on their own list.
        assert_eq!(
            refused(hub.share_site("bank.example", &jay_phone).await),
            "You aren't signed in to bank.example on your own."
        );
        // Never a kid's: the home browser is everyone's.
        let kims = BrowserOwner::Person(kim.id.clone());
        hub.store.add_site(&kims, "games.example").unwrap();
        let kid = Viewer::person(kim.id.clone(), "Kim", false);
        assert!(refused(hub.share_site("games.example", &kid).await).contains("grown-up"));
        assert_eq!(hub.sites(BrowserOwner::Home), Vec::new());
        if !real {
            eprintln!("The browser isn't built; skipping the copy");
            return;
        }
        // Jay is signed in to the bank in his own browser (a temp profile).
        let own = hub.browser_for(&mine).unwrap();
        own.browser
            .add_cookies(vec![
                json!({"name": "sid", "value": "s3cret", "domain": ".bank.example", "path": "/",
                       "secure": true, "httpOnly": true, "expires": 2_000_000_000}),
                json!({"name": "g", "value": "1", "domain": ".google.com", "path": "/",
                       "secure": true, "expires": 2_000_000_000}),
            ])
            .await
            .unwrap();
        hub.store.add_site(&mine, "bank.example").unwrap();
        let mut updates = hub.subscribe();
        hub.share_site("bank.example", &jay_phone).await.unwrap();
        let home = hub.browser_for(&BrowserOwner::Home).unwrap();
        assert_eq!(home.browser.cookie_sites().await.unwrap(), ["bank.example"]);
        assert_eq!(
            own.browser.cookie_sites().await.unwrap(),
            ["bank.example", "google.com"],
            "the private copy stays"
        );
        let listed =
            |o: BrowserOwner| -> Vec<String> { hub.sites(o).into_iter().map(|s| s.site).collect() };
        assert_eq!(listed(BrowserOwner::Home), ["bank.example"]);
        assert_eq!(listed(mine.clone()), ["bank.example"]);
        // Both lists go out.
        let mut lists = Vec::new();
        while let Ok(msg) = updates.try_recv() {
            if let ServerMsg::Sites { owner_id, .. } = msg {
                lists.push(owner_id);
            }
        }
        assert_eq!(lists, [None, Some(jay.id.to_string())]);
        home.browser.shutdown().await;
        own.browser.shutdown().await;
    }

    #[tokio::test]
    async fn a_page_on_www_counts_as_signed_in_and_browsing_needs_no_sign_in() {
        let tmp = tempfile::tempdir().unwrap();
        let bots = tmp.path().join("bots");
        std::fs::create_dir_all(&bots).unwrap();
        let tools = oxbot_browser::ToolsConfig::in_home(&tmp.path().join("home"));
        let hub = Hub::new(
            vec![],
            crate::store::Store::open_in_memory().unwrap(),
            crate::HubConfig {
                browser: Some(oxbot_browser::Tools::new(tools)),
                ..crate::HubConfig::new(&bots)
            },
        );
        let jay = hub.owner_person("Jay").unwrap();
        let phone = Viewer::person(jay.id.clone(), "Jay", false);
        let groceries = hub
            .create_bot_as("Groceries", "", Some(&phone), false)
            .await
            .unwrap();
        let groceries = BotId::new(&groceries.id).unwrap();
        // Signed in at walmart.ca before (the list keeps the main site);
        // the bot asks from www.walmart.ca. The list alone isn't trusted:
        // oxbot can't look at the site here (no browser), so the card
        // shows and waits for the person.
        hub.store
            .add_site(&BrowserOwner::Home, "walmart.ca")
            .unwrap();
        let waited = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            hub.request_sign_in(
                &groceries,
                "https://www.walmart.ca/en/cart",
                "to fill your cart",
                Some(true),
            ),
        )
        .await;
        assert!(waited.is_err(), "a saved sign-in was trusted unchecked: {waited:?}");
        // Only looking around somewhere else: no card, carry on signed out.
        let (ok, said) = hub
            .request_sign_in(
                &groceries,
                "https://www.costco.ca/",
                "to compare prices",
                Some(false),
            )
            .await;
        assert!(
            !ok && said.starts_with("No sign-in for costco.ca"),
            "{said}"
        );
    }

    #[tokio::test]
    async fn a_private_bot_signs_in_with_its_makers_own_browser() {
        let tmp = tempfile::tempdir().unwrap();
        let bots = tmp.path().join("bots");
        std::fs::create_dir_all(&bots).unwrap();
        let tools = oxbot_browser::ToolsConfig::in_home(&tmp.path().join("home"));
        let hub = Hub::new(
            vec![],
            crate::store::Store::open_in_memory().unwrap(),
            crate::HubConfig {
                browser: Some(oxbot_browser::Tools::new(tools)),
                ..crate::HubConfig::new(&bots)
            },
        );
        let jay = hub.owner_person("Jay").unwrap();
        let phone = Viewer::person(jay.id.clone(), "Jay", false);
        let diary = hub
            .create_bot_as("Diary", "", Some(&phone), true)
            .await
            .unwrap();
        let shared = hub
            .create_bot_as("Recipes", "", Some(&phone), false)
            .await
            .unwrap();
        let browser = |id: &str| hub.browser_of(&hub.bot(id).unwrap()).unwrap().owner.clone();
        assert_eq!(browser(&diary.id), BrowserOwner::Person(jay.id.clone()));
        assert_eq!(browser(&shared.id), BrowserOwner::Home);
    }
}
