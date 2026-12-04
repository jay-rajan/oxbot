//! Whether a link a bot gave opens. Bots sometimes write a link from memory
//! (a recipe, a hotel, a post) that was never there, or give a search page
//! in place of the thing itself; this checks each one plainly, with a web
//! request from the home, before the family taps it.
//!
//! Only what's sure counts against a link: the site answering "not found"
//! (404, 410, or a page titled so), a site that doesn't exist, or a search
//! page. Sites that turn away requests that aren't a person's browser
//! (403, 429, a robot check) are left alone: the page usually opens fine
//! in a real browser.

use std::time::Duration;

use url::Url;

/// What a check found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Link {
    /// It opens.
    Opens,
    /// It doesn't, and why, in a few words ("page not found").
    Broken(&'static str),
    /// Couldn't tell (the site refused a check, or didn't answer in time).
    Unsure,
}

/// How long a site has to answer.
const WAIT: Duration = Duration::from_secs(8);
/// How much of a page is read, to see if it says "not found".
const READ: usize = 64 * 1024;

/// A client for checks: a browser's name, redirects followed.
#[must_use]
pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (X11; Linux x86_64; rv:139.0) Gecko/20100101 Firefox/139.0")
        .timeout(WAIT)
        .connect_timeout(Duration::from_secs(5))
        .redirect(reqwest::redirect::Policy::limited(8))
        .build()
        .unwrap_or_default()
}

/// One client for every check, made once.
pub fn shared() -> &'static reqwest::Client {
    static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();
    CLIENT.get_or_init(client)
}

/// A search results page rather than the thing itself: a link to "the
/// post" that's really a search for it. Search engines, and searches on
/// sites whose posts have their own addresses.
#[must_use]
pub fn is_search(url: &Url) -> bool {
    let host = url.host_str().unwrap_or_default().trim_start_matches("www.");
    let path = url.path();
    let engine = ["google.", "bing.com", "duckduckgo.com", "search.yahoo.com", "yandex."]
        .iter()
        .any(|e| host.starts_with(e) || host.contains(&format!(".{e}")));
    if engine && (path.starts_with("/search") || path == "/" && url.query().is_some_and(|q| q.contains("q="))) {
        return true;
    }
    let social = ["x.com", "twitter.com", "reddit.com", "instagram.com", "facebook.com", "tiktok.com", "youtube.com", "linkedin.com"];
    social.contains(&host) && (path.starts_with("/search") || path.starts_with("/hashtag") || path.starts_with("/results") || path.starts_with("/explore/tags"))
}

/// Checks `link`.
pub async fn check(http: &reqwest::Client, link: &str) -> Link {
    let Ok(url) = Url::parse(link) else {
        return Link::Broken("not a web address");
    };
    if !matches!(url.scheme(), "http" | "https") {
        return Link::Unsure;
    }
    if is_search(&url) {
        return Link::Broken("a search page, not the page itself");
    }
    let answer = match http.get(url).send().await {
        Ok(answer) => answer,
        Err(err) if no_such_site(&err) => return Link::Broken("the site doesn't exist"),
        Err(_) => return Link::Unsure,
    };
    match answer.status().as_u16() {
        404 | 410 => return Link::Broken("page not found"),
        200..=299 => {}
        _ => return Link::Unsure,
    }
    // Some sites answer "not found" with a 200 page: its title says so.
    let mut body = Vec::new();
    let mut answer = answer;
    while body.len() < READ {
        match answer.chunk().await {
            Ok(Some(chunk)) => body.extend_from_slice(&chunk),
            _ => break,
        }
    }
    if says_not_found(&String::from_utf8_lossy(&body)) {
        return Link::Broken("page not found");
    }
    Link::Opens
}

/// A site's name that doesn't exist (no address for it), as opposed to a
/// slow or refusing one.
fn no_such_site(err: &reqwest::Error) -> bool {
    use std::error::Error as _;
    let mut source = err.source();
    while let Some(e) = source {
        let text = e.to_string().to_ascii_lowercase();
        if text.contains("dns") || text.contains("failed to lookup") || text.contains("name or service not known") || text.contains("no such host") {
            return true;
        }
        source = e.source();
    }
    false
}

/// Whether a page's title (or main heading) says it wasn't found.
#[must_use]
pub fn says_not_found(html: &str) -> bool {
    let lower = html.to_ascii_lowercase();
    let between = |open: &str, close: &str| {
        lower
            .find(open)
            .and_then(|i| lower[i..].find('>').map(|j| i + j + 1))
            .and_then(|start| lower[start..].find(close).map(|end| lower[start..start + end].to_owned()))
    };
    let title = between("<title", "</title>").unwrap_or_default();
    let heading = between("<h1", "</h1>").unwrap_or_default();
    [title, heading].iter().any(|t| {
        let t = t.trim();
        t.contains("page not found")
            || t.contains("404")
            || t.starts_with("not found")
            || t.contains("page doesn't exist")
            || t.contains("page does not exist")
            || t.contains("page you requested could not be found")
            || t.contains("oops")
            || t.contains("something went wrong")
            || t.contains("there is an error")
            || t.contains("there was an error")
            || t.contains("an error occurred")
            || t.contains("no longer available")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_search_isnt_the_page() {
        let s = |u: &str| is_search(&Url::parse(u).unwrap());
        assert!(s("https://x.com/search?q=openai%20gpt&f=live"));
        assert!(s("https://www.google.com/search?q=chicken+tacos+recipe"));
        assert!(s("https://www.reddit.com/search/?q=ixl"));
        assert!(!s("https://x.com/OpenAI/status/1863012345678901234"));
        assert!(!s("https://www.bbcgoodfood.com/recipes/chicken-tacos"));
        assert!(!s("https://www.booking.com/hotel/jp/example.html"));
    }

    #[test]
    fn a_page_that_says_not_found() {
        assert!(says_not_found("<html><head><title>Page Not Found | Example</title></head></html>"));
        assert!(says_not_found("<title>404 - Example</title>"));
        assert!(says_not_found("<title>Example</title><h1 class=x>Sorry, this page doesn't exist</h1>"));
        assert!(says_not_found("<title>Study</title><h1>Oops, there is an error</h1>"));
        assert!(says_not_found("<title>Something went wrong | Example</title>"));
        assert!(!says_not_found("<title>Chicken Tacos Recipe | BBC Good Food</title><h1>Chicken tacos</h1>"));
    }

    #[tokio::test]
    async fn found_missing_and_not_found_pages() {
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
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let (status, body) = if req.starts_with("GET /gone") {
                        ("404 Not Found", "<title>Not here</title>")
                    } else if req.starts_with("GET /soft") {
                        ("200 OK", "<title>Page not found</title>")
                    } else if req.starts_with("GET /locked") {
                        ("403 Forbidden", "<title>Just a moment</title>")
                    } else {
                        ("200 OK", "<title>Tacos</title>")
                    };
                    let reply = format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                    let _ = sock.write_all(reply.as_bytes()).await;
                });
            }
        });
        let http = client();
        let at = |p: &str| format!("http://{addr}{p}");
        assert_eq!(check(&http, &at("/tacos")).await, Link::Opens);
        assert_eq!(check(&http, &at("/gone")).await, Link::Broken("page not found"));
        assert_eq!(check(&http, &at("/soft")).await, Link::Broken("page not found"));
        assert_eq!(check(&http, &at("/locked")).await, Link::Unsure, "a site that turns checks away isn't broken");
        assert_eq!(check(&http, "https://no-such-site-oxbot-check.invalid/x").await, Link::Broken("the site doesn't exist"));
    }
}
