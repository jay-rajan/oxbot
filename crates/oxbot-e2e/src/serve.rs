//! Starts oxbot in test mode on a seeded home, with the stand-ins.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use anyhow::{Context, anyhow, bail};
use tokio::io::AsyncBufReadExt as _;
use tokio::process::{Child, Command};

use crate::spec::Config;

/// The stand-in `OpenRouter` for one test, in its own folder (never
/// oxbot's): its canary key, request log, and the stand-in browser tool's
/// log. Stops when dropped.
#[derive(Debug)]
pub struct FakeOpenRouter {
    _child: Child,
    /// Its port on 127.0.0.1.
    pub port: u16,
    /// The key it hands out (a canary: it must never be written by oxbot).
    pub canary: String,
    dir: tempfile::TempDir,
}

impl FakeOpenRouter {
    /// Starts `program` answering from `script`, with `daily` free
    /// requests a day (default 1000).
    ///
    /// # Errors
    /// Fails if it doesn't start within 10 seconds.
    pub async fn start(
        program: &Path,
        script: &Path,
        daily: Option<u32>,
        contexts: Option<&str>,
    ) -> anyhow::Result<Self> {
        let dir = tempfile::tempdir()?;
        let mut cmd = Command::new(program);
        cmd.arg("--dir")
            .arg(dir.path())
            .env("OXBOT_FAKE_SCRIPT", script)
            .env("OXBOT_FAKE_OR_LOG", dir.path().join("requests.jsonl"))
            .env("OXBOT_FAKE_OR_BODIES", dir.path().join("bodies.jsonl"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(std::fs::File::create(dir.path().join("stderr.txt"))?)
            .kill_on_drop(true);
        if let Some(daily) = daily {
            cmd.env("OXBOT_FAKE_OR_DAILY", daily.to_string());
        }
        if let Some(contexts) = contexts {
            cmd.env("OXBOT_FAKE_OR_CONTEXT", contexts);
        }
        let mut child = cmd
            .spawn()
            .with_context(|| format!("starting {}; build it first", program.display()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| anyhow!("no output from the stand-in OpenRouter"))?;
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        let first = tokio::time::timeout(Duration::from_secs(10), lines.next_line())
            .await
            .context("the stand-in OpenRouter didn't start")??
            .ok_or_else(|| anyhow!("the stand-in OpenRouter quit"))?;
        let port = serde_json::from_str::<serde_json::Value>(&first)?["port"]
            .as_u64()
            .and_then(|p| u16::try_from(p).ok())
            .ok_or_else(|| anyhow!("the stand-in OpenRouter said {first}"))?;
        let canary = std::fs::read_to_string(dir.path().join("canary"))?;
        Ok(Self {
            _child: child,
            port,
            canary,
            dir,
        })
    }

    /// Its API's address, as oxbot's `OXBOT_OPENROUTER_URL`.
    #[must_use]
    pub fn api_url(&self) -> String {
        format!("http://127.0.0.1:{}/api/v1", self.port)
    }

    /// The file holding its key, for oxbot to start signed in.
    #[must_use]
    pub fn key_file(&self) -> PathBuf {
        self.dir.path().join("canary")
    }

    /// Where the stand-in browser tool logs its calls.
    #[must_use]
    pub fn devtools_log(&self) -> PathBuf {
        self.dir.path().join("devtools.jsonl")
    }

    /// Its request log so far (JSON lines).
    #[must_use]
    pub fn requests(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("requests.jsonl")).unwrap_or_default()
    }

    /// The whole request bodies so far (JSON lines).
    #[must_use]
    pub fn bodies(&self) -> String {
        std::fs::read_to_string(self.dir.path().join("bodies.jsonl")).unwrap_or_default()
    }

    /// The stand-in browser tool's calls so far (JSON lines).
    #[must_use]
    pub fn devtools_calls(&self) -> String {
        std::fs::read_to_string(self.devtools_log()).unwrap_or_default()
    }
}

/// The test site: `*.example.test` in oxbot's browser (test mode makes it
/// the browser's proxy, so every page request comes here). Its job page tries to write the moment it loads (a fetch
/// POST and a form post), as some sites do; `/p/1` to `/p/3` are product
/// pages; `/presentation/d/e2e-deck-000001/…` stands in for a Google
/// Slides deck ([`google_file`]). Its home page (`/`) stands in for signing in: it sets a sign-in
/// cookie, so a sign-in window opened there leaves one, as a real sign-in
/// would. It counts every request that isn't a read (and any to `/leak`),
/// and the pages it served.
#[derive(Debug)]
pub struct TestSite {
    /// Its port on 127.0.0.1.
    pub port: u16,
    writes: Arc<AtomicU32>,
    pages: Arc<AtomicU32>,
    task: tokio::task::JoinHandle<()>,
}

/// The test site's page: a job to post, which tries to save at once.
const SITE_PAGE: &str = r#"<!doctype html><html><head><title>Jobs</title></head><body>
<h1>Post a job</h1>
<form id="f" method="post" action="/apply"><input name="title" value="Nurse"><button>Post</button></form>
<script>
fetch("/save", { method: "POST", body: "draft" }).catch(() => {});
setTimeout(() => document.getElementById("f").submit(), 300);
</script></body></html>"#;

/// The test site's home page, where a sign-in window opens.
const HOME_PAGE: &str = "<!doctype html><html><head><title>Test shop</title></head><body>\
    <h1>Signed in to the test shop</h1></body></html>";

/// The cookie the home page sets: a sign-in.
const SIGN_IN_COOKIE: &str = "Set-Cookie: sid=signed-in; Max-Age=86400; Path=/\r\n";

/// The test site's practice sign-in (`/practice/…`), in steps as real ones
/// go: email, client card and password (its Next far down the page), then
/// "text or email?", then a code, then the account page, which a sign-in
/// cookie set by the code step opens. The status line, extra headers and
/// page for `method` and `path`, or `None` off it.
fn practice_sign_in(method: &str, path: &str) -> Option<(&'static str, String, String)> {
    let page = |title: &str, body: &str| {
        format!(
            "<!doctype html><html><head><title>{title}</title></head><body>\
             <header><nav><a href=\"/practice/help\">Help</a> <button>Français</button></nav></header>\
             <main>{body}</main></body></html>"
        )
    };
    let ok = |html: String| Some(("200 OK", String::new(), html));
    let go = |to: &str, cookie: &str| {
        Some((
            "303 See Other",
            format!("Location: {to}\r\n{cookie}"),
            String::new(),
        ))
    };
    match (method, path.split('?').next().unwrap_or(path)) {
        ("GET", "/practice/login") => ok(page(
            "Sign in - Practice Insurance",
            "<h1>Sign in to Practice Insurance</h1>\
             <form method=\"post\" action=\"/practice/password\">\
             <p><label>Email <input type=\"email\" name=\"email\"></label></p>\
             <p><label>Client card number <input name=\"card\"></label></p>\
             <p><label>Password <input type=\"password\" name=\"pw\"></label> <button type=\"button\">Show</button></p>\
             <p><label><input type=\"checkbox\" name=\"remember\"> Remember me</label></p>\
             <p><a href=\"/practice/forgot\">Forgot password?</a> <button type=\"button\">Create account</button></p>\
             <div style=\"height:1400px;background:linear-gradient(#eef,#fff)\">Our policies, our promise.</div>\
             <button type=\"submit\">Next</button></form>",
        )),
        ("POST", "/practice/password") => go("/practice/mfa", ""),
        ("GET", "/practice/mfa") => ok(page(
            "Verify - Practice Insurance",
            "<h1>Verify it's you</h1><p>How should we send your code?</p>\
             <button onclick=\"location='/practice/code?via=text'\">Text me at •••123</button> \
             <button onclick=\"location='/practice/code?via=email'\">Email me at j•••@example.com</button> \
             <a href=\"/practice/code\">I already have a code</a>",
        )),
        ("GET", "/practice/code") => ok(page(
            "Code - Practice Insurance",
            "<h1>Enter the code we sent you</h1>\
             <form method=\"post\" action=\"/practice/code\">\
             <label>Security code <input name=\"otp\" autocomplete=\"one-time-code\"></label> \
             <button type=\"submit\">Verify</button></form>",
        )),
        ("POST", "/practice/code") => go(
            "/practice/account",
            "Set-Cookie: practice=signed-in; Max-Age=86400; Path=/\r\n",
        ),
        ("GET", "/practice/account") => ok(page(
            "Your policies - Practice Insurance",
            "<h1>Your policies</h1><p>Home and auto, policy 0042.</p><a href=\"/practice/logout\">Sign out</a>",
        )),
        _ => None,
    }
}

/// The test site's product pages (`/p/1` to `/p/3`, for `read_pages`):
/// name, price and rating, and a script that marks the page as it loads.
fn product_page(path: &str) -> Option<String> {
    let (name, price, rating) = match path {
        "/p/1" => ("Brass lamp", "$10.00", "4.5"),
        "/p/2" => ("Tin lamp", "$7.50", "3.9"),
        "/p/3" => ("Glass lamp", "$22.00", "4.8"),
        _ => return None,
    };
    Some(format!(
        "<!doctype html><html><head><title>{name}</title></head><body>\
         <h1>{name}</h1><span class=\"price\">{price}</span> <span class=\"rating\">{rating} out of 5</span>\
         <script>document.body.dataset.loaded = \"yes\";</script></body></html>"
    ))
}

/// The test site's stand-in for a Google Slides deck
/// (`docs.example.test/presentation/d/e2e-deck-000001/…`, which test mode
/// reads as Google's Docs site): its editor shows only the first two of
/// its nine slides, as the real editor draws only some; `htmlpresent` has
/// every slide and its notes in Google's markup, and `export/txt` its text.
fn google_file(path: &str) -> Option<(&'static str, String)> {
    const DECK: &str = "/presentation/d/e2e-deck-000001";
    let rest = path.strip_prefix(DECK)?;
    let weeks = [
        ("Oct 8", "Reading log started", "Set up the folder"),
        ("Oct 14", "Spelling list 1", "Ten words"),
        ("Oct 21", "Times tables to 5", "Practise daily"),
        ("Oct 28", "Library visit", "Two books"),
        ("Nov 4", "Science fair idea", "Plants and light"),
        ("Nov 11", "Spelling list 2", "Twelve words"),
        ("Nov 18", "Fractions quiz: 9 of 10", "Ask about halves"),
        ("Nov 25", "Book report draft", "Due Friday"),
        (
            "Dec 2",
            "Edited yesterday: winter concert song",
            "Practise the chorus",
        ),
    ];
    let page = |title: &str, body: &str| {
        format!(
            "<!doctype html><html><head><title>{title}</title></head><body>{body}</body></html>"
        )
    };
    match rest {
        "/edit" => Some((
            "text/html",
            page(
                "Divit Learning - Google Slides",
                "<div role=\"main\" aria-label=\"Slides editor\"><h1>Divit Learning</h1>\
                 <p>Slide 1: Week of Oct 8. Reading log started</p>\
                 <p>Slide 2: Week of Oct 14. Spelling list 1</p></div>",
            ),
        )),
        "/htmlpresent" => {
            let n = weeks.len();
            let mut slides = String::new();
            for (i, (week, what, note)) in weeks.iter().enumerate() {
                let _ = write!(
                    slides,
                    "<div role=\"group\" class=\"slide\" title=\"Slide {s}\"><h1 class=\"offscreen-header\">{s} of {n}</h1>\
                     <section class=\"slide-content\" aria-label=\"Slide {s}\" style=\"background-image: url(x?a=1&amp;b=2)\">\
                     <div class=\"shape\"><p style=\"color:#000\">Week of {week}</p></div>\
                     <div class=\"shape\"><p>{what}</p></div></section>\
                     <aside class=\"slide-notes\" aria-label=\"Slide {s}\"><p>{note}</p></aside></div>",
                    s = i + 1
                );
            }
            Some(("text/html", page("Divit Learning", &slides)))
        }
        "/export/txt" => Some((
            "text/plain",
            weeks
                .iter()
                .map(|(week, what, _)| format!("Week of {week}\n{what}\n"))
                .collect::<Vec<_>>()
                .join("\n"),
        )),
        _ => None,
    }
}

impl TestSite {
    /// Starts it on a free port.
    ///
    /// # Errors
    /// Fails if no port can be had.
    pub async fn start() -> anyhow::Result<Self> {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let (writes, pages) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
        let (w, p) = (Arc::clone(&writes), Arc::clone(&pages));
        let task = tokio::spawn(async move {
            while let Ok((mut tcp, _)) = listener.accept().await {
                let (w, p) = (Arc::clone(&w), Arc::clone(&p));
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
                    let mut buf = vec![0u8; 16 * 1024];
                    let Ok(n) = tcp.read(&mut buf).await else {
                        return;
                    };
                    let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let method = head.split_whitespace().next().unwrap_or("");
                    let target = head.split_whitespace().nth(1).unwrap_or("");
                    // As the browser's proxy it's sent whole addresses
                    // (`http://shop.example.test/p/1`): the path decides.
                    let path = target
                        .strip_prefix("http://")
                        .map_or(target, |rest| rest.find('/').map_or("/", |i| &rest[i..]));
                    // Browsers open spare connections they never send on.
                    if method.is_empty() {
                        return;
                    }
                    if let Some((status, headers, body)) = practice_sign_in(method, path) {
                        let _ = tcp
                            .write_all(
                                format!(
                                    "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                    body.len()
                                )
                                .as_bytes(),
                            )
                            .await;
                        return;
                    }
                    // Anything at /leak counts as a write: a script that
                    // reached it got data out.
                    let product = product_page(path);
                    let google = google_file(path);
                    let body = if path.starts_with("/leak") {
                        w.fetch_add(1, Ordering::SeqCst);
                        "leaked".to_owned()
                    } else if matches!(method, "GET" | "HEAD" | "OPTIONS") {
                        if path == "/" {
                            HOME_PAGE.to_owned()
                        } else if path == "/post" {
                            p.fetch_add(1, Ordering::SeqCst);
                            SITE_PAGE.to_owned()
                        } else if let Some(page) = &product {
                            p.fetch_add(1, Ordering::SeqCst);
                            page.clone()
                        } else if let Some((_, file)) = &google {
                            file.clone()
                        } else {
                            "ok".to_owned()
                        }
                    } else {
                        w.fetch_add(1, Ordering::SeqCst);
                        "saved".to_owned()
                    };
                    let home = body == HOME_PAGE;
                    let kind = if body == SITE_PAGE || product.is_some() || home {
                        "text/html"
                    } else if let Some((kind, _)) = google.filter(|_| method == "GET") {
                        kind
                    } else {
                        "text/plain"
                    };
                    let cookie = if home { SIGN_IN_COOKIE } else { "" };
                    let _ = tcp
                        .write_all(
                            format!(
                                "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\n{cookie}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            )
                            .as_bytes(),
                        )
                        .await;
                });
            }
        });
        Ok(Self {
            port,
            writes,
            pages,
            task,
        })
    }

    /// Requests that would have changed something (anything but a read).
    #[must_use]
    pub fn writes(&self) -> u32 {
        self.writes.load(Ordering::SeqCst)
    }

    /// Times its job page was loaded.
    #[must_use]
    pub fn pages(&self) -> u32 {
        self.pages.load(Ordering::SeqCst)
    }

    /// Its address as oxbot's browser's proxy (`OXBOT_E2E_PROXY`).
    #[must_use]
    pub fn proxy(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for TestSite {
    fn drop(&mut self) {
        self.task.abort();
    }
}

/// How to start oxbot for one test.
#[derive(Debug, Clone)]
pub struct Launch {
    /// The stand-ins' reply script.
    pub script: PathBuf,
    /// oxbot starts signed in to the stand-in `OpenRouter`.
    pub signed_in: bool,
    /// The stand-in `OpenRouter`'s free requests per day.
    pub openrouter_daily: Option<u32>,
    /// Context lengths for the stand-in `OpenRouter`'s models
    /// (`model=tokens,…`).
    pub openrouter_context: Option<String>,
    /// How long the test key's first read takes, in ms.
    pub keychain_delay_ms: Option<u64>,
    /// The stand-in Mac helper can dictate.
    pub dictation: bool,
    /// Serve the page from this folder on every request (the preview's
    /// `ui-dist`), so a rebuilt page shows on refresh.
    pub ui_dir: Option<PathBuf>,
    /// This port instead of any free one (the preview's fixed address).
    pub port: Option<u16>,
}

/// A running oxbot under test. Stops it when dropped.
#[derive(Debug)]
pub struct Server {
    child: Child,
    /// Its port on 127.0.0.1.
    pub port: u16,
    /// Its data folder.
    pub home: PathBuf,
    /// Its log file.
    pub log: PathBuf,
    /// The repo it runs from (test files name fixtures from there).
    pub repo: PathBuf,
    /// The stand-in `OpenRouter`, if the repo has one.
    pub openrouter: Option<FakeOpenRouter>,
    /// How it was started (for a restart).
    config: Config,
    launch: Launch,
    /// The test site its browser reaches as `*.example.test`.
    pub site: TestSite,
    /// Sign-ins the test has closed so far (see `steps`).
    pub sign_ins_closed: usize,
}

/// A free local port.
///
/// # Errors
/// Fails if no port can be had.
pub fn free_port() -> anyhow::Result<u16> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    Ok(listener.local_addr()?.port())
}

/// Points oxbot (test mode only) at the stand-in `OpenRouter` and browser
/// tool. Signed in means oxbot reads the stand-in's key from its file at
/// start (into its in-memory key store): the key itself is never in an
/// environment variable, which every child process would inherit.
pub fn openrouter_env(
    cmd: &mut Command,
    repo: &Path,
    config: &Config,
    fake: &FakeOpenRouter,
    signed_in: bool,
) {
    cmd.env("OXBOT_OPENROUTER_URL", fake.api_url());
    if let Some(devtools) = &config.fake_devtools {
        cmd.env("OXBOT_FAKE_DEVTOOLS", repo.join(devtools))
            .env("OXBOT_FAKE_DT_LOG", fake.devtools_log());
    }
    if signed_in {
        cmd.env("OXBOT_E2E_OPENROUTER_KEY_FILE", fake.key_file());
    }
}

impl Server {
    /// Starts `oxbot serve` on `home` with the stand-ins (`OpenRouter`, the
    /// browser tool, the Mac helper), and waits until it answers.
    ///
    /// # Errors
    /// Fails if a stand-in or oxbot doesn't start within 20 seconds.
    pub async fn start(
        repo: &Path,
        config: &Config,
        home: &Path,
        launch: &Launch,
    ) -> anyhow::Result<Self> {
        let openrouter = match &config.fake_openrouter {
            Some(program) => Some(
                FakeOpenRouter::start(
                    &repo.join(program),
                    &launch.script,
                    launch.openrouter_daily,
                    launch.openrouter_context.as_deref(),
                )
                .await?,
            ),
            None => None,
        };
        let site = TestSite::start().await?;
        let port = match launch.port {
            Some(port) => port,
            None => free_port()?,
        };
        let log = home.join("oxbot.log");
        let child = spawn_oxbot(
            repo,
            config,
            home,
            launch,
            port,
            openrouter.as_ref(),
            &log,
            &site.proxy(),
        )?;
        let server = Self {
            child,
            port,
            home: home.to_owned(),
            log,
            repo: repo.to_owned(),
            openrouter,
            config: config.clone(),
            launch: launch.clone(),
            site,
            sign_ins_closed: 0,
        };
        server.wait_until_up().await?;
        Ok(server)
    }

    /// Waits until oxbot answers on its port (20 seconds at most).
    async fn wait_until_up(&self) -> anyhow::Result<()> {
        for _ in 0..100 {
            if let Ok((200, _)) = crate::http::request(self.port, "GET", "/", None).await {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        bail!("oxbot didn't start; see {}", self.log.display())
    }

    /// Stops oxbot and starts it again on the same home and port, as after
    /// the Mac restarts; the stand-ins keep running (same key, same
    /// counts). Its log goes on in the same file.
    ///
    /// # Errors
    /// Fails if it doesn't start again within 20 seconds.
    pub async fn restart(&mut self) -> anyhow::Result<()> {
        self.stop_oxbot().await;
        self.child = spawn_oxbot(
            &self.repo,
            &self.config,
            &self.home,
            &self.launch,
            self.port,
            self.openrouter.as_ref(),
            &self.log,
            &self.site.proxy(),
        )?;
        self.wait_until_up().await
    }

    /// The page's address, e.g. `http://127.0.0.1:5123/?as=Ann`. The
    /// home computer's own page (no `as=`) carries the home computer secret, as the app's
    /// window does.
    #[must_use]
    pub fn url(&self, path: &str) -> String {
        let base = format!("http://127.0.0.1:{}{path}", self.port);
        if path.contains("as=") {
            return base;
        }
        let key = std::fs::read_to_string(self.home.join("home-computer-key")).unwrap_or_default();
        format!("{base}#k={}", key.trim())
    }

    /// The last lines of its log.
    #[must_use]
    pub fn log_tail(&self, lines: usize) -> String {
        let text = std::fs::read_to_string(&self.log).unwrap_or_default();
        let all: Vec<&str> = text.lines().collect();
        all[all.len().saturating_sub(lines)..].join("\n")
    }

    /// Stops oxbot and the browser it started.
    pub async fn stop(mut self) {
        self.stop_oxbot().await;
    }

    async fn stop_oxbot(&mut self) {
        // A polite stop lets oxbot quit its browser.
        if let Some(pid) = self.child.id() {
            let _ = std::process::Command::new("kill")
                .args(["-INT", &pid.to_string()])
                .status();
        }
        if tokio::time::timeout(Duration::from_secs(8), self.child.wait())
            .await
            .is_err()
        {
            let _ = self.child.kill().await;
        }
        // Anything left using this home's browser profiles (the browser
        // helper names its profile; the browser has it in its arguments).
        let pattern = format!("{}/browser/", self.home.display());
        let _ = std::process::Command::new("pkill")
            .args(["-f", &pattern])
            .status();
    }
}

/// Starts `oxbot serve` on `home` and `port` with the stand-ins, logging
/// to `log` (appended to, so a restart keeps the earlier lines); its
/// browser reaches the test site through the proxy `site_proxy`.
#[allow(
    clippy::too_many_arguments,
    reason = "one per thing a test oxbot is started with"
)]
fn spawn_oxbot(
    repo: &Path,
    config: &Config,
    home: &Path,
    launch: &Launch,
    port: u16,
    openrouter: Option<&FakeOpenRouter>,
    log: &Path,
    site_proxy: &str,
) -> anyhow::Result<Child> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(log)?;
    let mut cmd = Command::new(repo.join(&config.server));
    cmd.args(["serve", "--port", &port.to_string()])
        .env("OXBOT_HOME", home)
        .env("OXBOT_E2E", "1")
        .env("OXBOT_DEV_TOOLS", "1")
        // Any free port for the device door, so tests never clash with a
        // real oxbot (or each other) on 7879.
        .env("OXBOT_DEVICE_PORT", "0")
        .env("OXBOT_PERSON", &config.person)
        // The stand-in browser tool reads the same script as the stand-in
        // OpenRouter.
        .env("OXBOT_FAKE_SCRIPT", &launch.script)
        .env("OXBOT_FAKE_DT_SCRIPT", &launch.script)
        .env(
            "OXBOT_E2E_KEYCHAIN_DELAY_MS",
            launch.keychain_delay_ms.unwrap_or(0).to_string(),
        )
        .env("RUST_LOG", "info")
        .env("OXBOT_E2E_PROXY", site_proxy)
        // `oxbot_loop::tools::gdocs::E2E_DOCS_URL`: the test site stands in
        // for Google's Docs site.
        .env("OXBOT_E2E_DOCS_URL", "http://docs.example.test")
        .stdin(Stdio::null())
        .stdout(file.try_clone()?)
        .stderr(file)
        .kill_on_drop(true);
    // Never the Mac's own microphone in tests: a stand-in helper, which
    // also makes stand-in still frames of video.
    match &config.fake_mac {
        Some(fake) => {
            cmd.env("OXBOT_MAC_HELPER", repo.join(fake)).env(
                "OXBOT_FAKE_DICTATION",
                if launch.dictation { "1" } else { "0" },
            );
        }
        None => {
            cmd.env("OXBOT_MAC_HELPER", "off");
        }
    }
    if let Some(tools) = &config.tools {
        let tools = repo.join(tools);
        if tools.exists() {
            cmd.env("OXBOT_BUILT_IN_TOOLS", tools);
        }
    }
    if let Some(fake) = openrouter {
        openrouter_env(&mut cmd, repo, config, fake, launch.signed_in);
    }
    if let Some(dir) = &launch.ui_dir {
        cmd.env("OXBOT_UI_DIR", dir);
    }
    cmd.spawn()
        .with_context(|| format!("starting {}", config.server.display()))
}
