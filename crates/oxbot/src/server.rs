//! `oxbot serve`: a WebSocket server in front of the [`Hub`].
//!
//! Each connection gets a [`ServerMsg::Hello`], then speaks [`ClientMsg`] /
//! [`ServerMsg`] JSON, one message per text frame.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use axum::Router;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Extension, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use futures_util::{SinkExt, StreamExt};
use oxbot_core::bot::{DEFAULT_BOT, is_personal_assistant};
use oxbot_core::engine::{EngineKind, from_wire};
use oxbot_core::hub::{answers, signs_in};
use oxbot_core::id::BrowserOwner;
use oxbot_core::store::Replay;
use oxbot_core::{Hub, Viewer};
use oxbot_protocol::{
    AppSettings, AppUpdate, ClientMsg, DEFAULT_PAGE, EnginesView, KeyLimits, LogLine, MAX_PAGE,
    ModelRow, OpenRouterView, ServerHello, ServerMsg, SetupReport,
};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, mpsc};

use crate::logs::LogRelay;

/// Shared state for every connection.
#[derive(Debug, Clone)]
pub struct AppState {
    /// Runs the bots.
    pub hub: Arc<Hub>,
    /// Name shown to clients, e.g. the Mac's name.
    pub server_name: String,
    /// When the server started (ms since the Unix epoch).
    pub started_ms: i64,
    /// The server's log, relayed to clients.
    pub logs: Option<Arc<LogRelay>>,
    /// Dev mode: serve the page from this folder on every request instead of
    /// the copy baked into the binary, so page edits show on refresh.
    pub ui_dir: Option<PathBuf>,
    /// oxbot's data folder, shown in Settings.
    pub data_dir: PathBuf,
    /// What the desktop app lets the page control (`None` for `oxbot serve`).
    pub app: Option<Arc<dyn AppControls>>,
    /// The Mac account's first name: who the home computer's own person is the first
    /// time oxbot runs (then they're found by id; see
    /// [`Hub::owner_person`]). Devices send as the person they were paired for.
    pub local_person: String,
    /// The `PATH` oxbot's programs use (see [`crate::setup::search_path`]).
    pub search_path: String,
    /// The latest setup check.
    pub setup: Arc<std::sync::RwLock<SetupReport>>,
    /// Whether oxbot's own browser (shipped inside the app) is complete.
    pub browser_ready: bool,
    /// End-to-end test mode: a connection may say who it is with `?as=Name`
    /// (always a device person, never the home computer).
    pub e2e: bool,
    /// The device door phones and laptops connect through (`None` in tests
    /// that don't need it).
    pub door: Option<Arc<crate::door::Door>>,
    /// The home computer secret (see [`crate::secret`]): a connection from this Mac
    /// is the home computer only if it shows this.
    pub home_computer_key: String,
    /// Posts Mac notifications (see [`crate::notify`]); `None` posts none.
    pub notifier: Option<Arc<dyn crate::notify::Notifier>>,
    /// Dictation with this Mac's microphone (see [`crate::dictation`]).
    pub dictation: Arc<crate::dictation::Dictation>,
    /// Numbers connections, so dictation goes back to the one that asked.
    pub next_conn: Arc<std::sync::atomic::AtomicU64>,
    /// The port this server listens on (`OpenRouter`'s sign-in comes back
    /// to it); 0 if unknown.
    pub port: u16,
    /// The household's `OpenRouter` account (`None`: not in this server).
    pub openrouter: Option<Arc<crate::openrouter_auth::OpenRouter>>,
    /// Developer tools (comparing AI models): on only when the app started
    /// with `OXBOT_DEV_TOOLS=1`. Homes never see them.
    pub dev_tools: bool,
    /// Keeps the Mac awake while plugged in (see [`crate::awake`]); `None`
    /// where that doesn't apply (not a Mac, or tests that don't need it).
    pub awake: Option<Arc<crate::awake::KeepAwake>>,
}

/// Settings only the desktop app can change, such as "Launch at login".
pub trait AppControls: Send + Sync + std::fmt::Debug {
    /// Whether oxbot starts at login, if it can tell.
    fn launch_at_login(&self) -> Option<bool>;
    /// Turns starting at login on or off.
    ///
    /// # Errors
    /// Says why it couldn't.
    fn set_launch_at_login(&self, on: bool) -> Result<(), String>;
    /// Whether oxbot's window is on screen; `None` if this can't tell.
    fn window_visible(&self) -> Option<bool> {
        None
    }
    /// Where the app's own update stands; `None` when this app has no
    /// updates (a build without an update key).
    fn update(&self) -> Option<AppUpdate> {
        None
    }
    /// Asks now whether a newer oxbot is out.
    ///
    /// # Errors
    /// Says why it can't.
    fn check_for_update(&self) -> Result<(), String> {
        Err(NO_UPDATES.to_owned())
    }
    /// Installs the downloaded update as soon as the home is quiet.
    ///
    /// # Errors
    /// Says why it can't.
    fn install_update(&self) -> Result<(), String> {
        Err(NO_UPDATES.to_owned())
    }
}

/// Why a server outside the oxbot app has no updates.
const NO_UPDATES: &str = "Updates are only in the oxbot app.";

/// Settings' "Check for updates" (or, with `install`, "Restart to update").
fn update_request(state: &AppState, viewer: &Viewer, install: bool) -> Vec<ServerMsg> {
    let asked = match &state.app {
        None => Err(NO_UPDATES.to_owned()),
        Some(app) if install => app.install_update(),
        Some(app) => app.check_for_update(),
    };
    match asked {
        Ok(()) => vec![ServerMsg::Settings(state.settings_for(viewer))],
        Err(message) => vec![ServerMsg::Error { message }],
    }
}

impl AppState {
    /// The app's settings right now, for the home computer's own person.
    #[must_use]
    pub fn settings(&self) -> AppSettings {
        self.settings_for(&self.home_computer_viewer())
    }

    /// The app's settings as `viewer` gets them.
    #[must_use]
    pub fn settings_for(&self, viewer: &Viewer) -> AppSettings {
        let viewer = &*self.hub.resolve(viewer);
        AppSettings {
            codex_ready: self.hub.engine_ready(EngineKind::Codex).is_ok(),
            version: env!("CARGO_PKG_VERSION").to_owned(),
            data_dir: self.data_dir.display().to_string(),
            launch_at_login: self.app.as_ref().and_then(|a| a.launch_at_login()),
            you: viewer.name.clone(),
            home_computer: viewer.home_computer,
            admin: viewer.sees_all(),
            usage_alerts: self.hub.usage_alerts_on(),
            fresh_after_hours: self.hub.fresh_after_hours(),
            task_plans: self.hub.task_plans_on(),
            home_area: self.hub.home_area_text(),
            week_start: self.hub.week_start(),
            home_country: self.hub.home_country(),
            // The Mac's own microphone: the home computer's alone.
            dictation: viewer.home_computer && self.dictation.available(),
            owner: self.hub.is_owner_viewer(viewer),
            dev_tools: self.dev_tools,
            owner_name: self.hub.owner_display_name(),
            openrouter_ready: self.hub.openrouter_ready(),
            keychain_waiting: self
                .openrouter
                .as_ref()
                .is_some_and(|a| a.waiting_for_keychain()),
            // The Mac's own sleep and the app's own update: the home
            // computer's and the administrators'.
            keep_awake: self
                .awake
                .as_ref()
                .filter(|_| viewer.sees_all())
                .map(|_| self.hub.keep_awake_on()),
            update: self
                .app
                .as_ref()
                .filter(|_| viewer.sees_all())
                .and_then(|a| a.update()),
        }
    }

    /// Settings → Engines as `viewer` gets it: everyone the notice and
    /// whether each engine is ready; the home computer and the
    /// administrators also `OpenRouter`'s account and what was found of Codex.
    #[must_use]
    pub fn engines_for(&self, viewer: &Viewer) -> EnginesView {
        let home_computer = self.hub.resolve(viewer).sees_all();
        let catalog = self.catalog();
        let models = catalog
            .as_ref()
            .map(|(c, _)| c.free_for_loop().map(model_row).collect())
            .unwrap_or_default();
        let paid_models = catalog
            .as_ref()
            .map(|(c, _)| c.paid_for_loop().into_iter().map(model_row).collect())
            .unwrap_or_default();
        let model_lists = catalog
            .as_ref()
            .map(|(c, _)| oxbot_core::model_lists::suggested(c))
            .unwrap_or_default();
        let openrouter = home_computer.then(|| self.openrouter_view(catalog.as_ref()));
        EnginesView {
            codex: home_computer.then(|| self.hub.codex_view()),
            codex_ready: self.hub.engine_ready(EngineKind::Codex).is_ok(),
            notice: oxbot_core::hub::ENGINES_NOTICE.to_owned(),
            owner: self.hub.owner_display_name(),
            openrouter_ready: self.hub.openrouter_ready(),
            models,
            paid_models,
            model_lists,
            openrouter,
        }
    }

    /// `OpenRouter`'s model list as last read, and when.
    fn catalog(&self) -> Option<(oxbot_llm::Catalog, i64)> {
        let (json, ms) = self.hub.model_catalog()?;
        match serde_json::from_str(&json) {
            Ok(catalog) => Some((catalog, ms)),
            Err(err) => {
                tracing::warn!(%err, "the kept model list is unreadable");
                None
            }
        }
    }

    /// Settings → Engines → `OpenRouter`, for the home computer.
    fn openrouter_view(&self, catalog: Option<&(oxbot_llm::Catalog, i64)>) -> OpenRouterView {
        let account = self.openrouter.as_deref();
        let key = account
            .and_then(crate::openrouter_auth::OpenRouter::key_info)
            .map(|k| KeyLimits {
                limit_usd: k.limit_usd,
                remaining_usd: k.remaining_usd,
                usage_daily_usd: k.usage_daily_usd,
                usage_monthly_usd: k.usage_monthly_usd,
                is_free_tier: k.is_free_tier,
                free_used: k.free_daily.map(|q| q.used),
                free_limit: k.free_daily.map(|q| q.limit),
            });
        let (paid_models, filtered_out, models_fetched_ms) =
            catalog.map_or((Vec::new(), 0, 0), |(c, ms)| {
                let filtered = c.models.iter().filter(|m| m.free && !m.fits_loop()).count();
                (
                    c.paid_for_loop().into_iter().map(model_row).collect(),
                    u32::try_from(filtered).unwrap_or(u32::MAX),
                    *ms,
                )
            });
        OpenRouterView {
            signed_in: account.is_some_and(crate::openrouter_auth::OpenRouter::signed_in),
            managed: account.is_some_and(|a| a.key_cell().renews()),
            key_in_file: account.is_some_and(crate::openrouter_auth::OpenRouter::key_in_file),
            key,
            paid_models,
            filtered_out,
            models_fetched_ms,
            prefs: self.hub.engine_prefs(),
            usage: self.hub.openrouter_usage_today(),
            spent_this_month_usd: self.hub.paid_spent_this_month(),
            bots_this_month: self.hub.bot_usage_this_month(),
            data_policy: self
                .hub
                .openrouter_data_policy_blocked()
                .then(|| oxbot_core::hub::DATA_POLICY_HELP.to_owned()),
        }
    }

    /// Tells everyone `OpenRouter` changed (signed in or out, new models):
    /// each gets their own settings and engines view.
    pub fn openrouter_changed(&self) {
        self.hub.announce(ServerMsg::Settings(self.settings()));
        self.hub.announce(ServerMsg::Engines(
            self.engines_for(&self.home_computer_viewer()),
        ));
    }

    /// Reads the key's limit and use again (unless just read) and tells
    /// everyone (Settings → Usage), with this month's use per bot.
    pub async fn refresh_usage(&self) {
        let Some(account) = self.openrouter.clone() else {
            return;
        };
        account.refresh_key_info_if_stale().await;
        self.openrouter_changed();
    }

    /// Reads `OpenRouter`'s model list and the key's limits again, keeps the
    /// list, and tells everyone.
    ///
    /// # Errors
    /// Why the list wasn't read or kept, in words.
    pub async fn refresh_models(&self) -> Result<(), String> {
        let Some(account) = self.openrouter.clone() else {
            return Err("OpenRouter isn't available in this oxbot.".to_owned());
        };
        account.refresh_key_info().await;
        let catalog = account.fetch_models().await;
        let result = match catalog {
            Ok(catalog) => match serde_json::to_string(&catalog) {
                Ok(json) => self
                    .hub
                    .set_model_catalog(&json, crate::runtime::now_ms())
                    .map_err(|e| e.to_string()),
                Err(e) => Err(e.to_string()),
            },
            Err(err) => {
                tracing::warn!(kind = ?err.kind, "couldn't read OpenRouter's model list");
                Err(format!("OpenRouter's model list couldn't be read: {err}"))
            }
        };
        self.openrouter_changed();
        result
    }

    /// Who the home computer's own window is: the home computer's own person. (devices connect
    /// through the device door as the person they were paired for.)
    #[must_use]
    pub fn home_computer_viewer(&self) -> Viewer {
        self.hub.home_computer_viewer(&self.local_person)
    }

    /// The hello each connection gets first. It says test mode only in a
    /// debug build started for tests, so the page gives the tests their
    /// names (`window.send`…) there and nowhere else.
    #[must_use]
    pub fn hello(&self) -> ServerHello {
        let mut hello = ServerHello {
            test: self.e2e && cfg!(debug_assertions),
            ..ServerHello::new(&self.server_name, self.started_ms)
        };
        if self.hub.task_plans_on() {
            hello
                .features
                .push(oxbot_protocol::TASK_PLANS_FEATURE.to_owned());
        }
        hello
    }
}

impl AppState {
    /// Runs the setup check again and keeps the result.
    pub async fn refresh_setup(&self) -> SetupReport {
        self.dictation.check().await;
        let mut report = crate::setup::check(self.browser_ready);
        report
            .checks
            .insert(0, crate::setup::codex_check(&self.hub.codex_view()));
        report.checks.push(crate::setup::mac_helper_check(
            self.dictation.helper().is_some(),
            self.dictation.available(),
            &self.dictation.why_not(),
        ));
        *self
            .setup
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = report.clone();
        if !report.ready() {
            let missing: Vec<&str> = report
                .checks
                .iter()
                .filter(|c| !c.ok)
                .map(|c| c.name.as_str())
                .collect();
            tracing::warn!("setup: missing {}", missing.join(", "));
        }
        report
    }

    fn setup_report(&self) -> SetupReport {
        self.setup
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// State with no log relay and the built-in page.
    #[must_use]
    pub fn new(hub: Arc<Hub>, server_name: impl Into<String>) -> Self {
        Self {
            hub,
            server_name: server_name.into(),
            started_ms: 0,
            logs: None,
            ui_dir: None,
            data_dir: PathBuf::new(),
            app: None,
            local_person: "Me".to_owned(),
            search_path: std::env::var("PATH").unwrap_or_default(),
            setup: Arc::default(),
            browser_ready: false,
            e2e: false,
            door: None,
            home_computer_key: crate::secret::random_hex::<32>(),
            notifier: None,
            dictation: Arc::new(crate::dictation::Dictation::new(None)),
            next_conn: Arc::default(),
            port: 0,
            openrouter: None,
            dev_tools: false,
            awake: None,
        }
    }
}

/// The page (`crates/oxbot/ui-src`, built into `ui-dist/`), baked into the
/// binary.
mod page {
    pub const INDEX_HTML: &str = include_str!("../ui-dist/index.html");
    pub const APP_JS: &str = include_str!("../ui-dist/app.js");
    pub const APP_CSS: &str = include_str!("../ui-dist/app.css");
}

/// The page's Content-Security-Policy on this Mac (`port`: this server's):
/// its own script and stylesheet only, no inline scripts, connections back
/// to this server only (its WebSocket named outright, as older Safari
/// doesn't count `ws:` as `'self'`), and no other page may frame it or
/// take its forms. The report frame (`srcdoc`, which inherits this policy)
/// may use exactly the reports' own stylesheet, allowed by its hash;
/// nothing else inline.
fn page_csp(port: u16) -> String {
    format!(
        "default-src 'self'; script-src 'self'; style-src 'self' {report}; \
         img-src 'self' data: blob:; \
         connect-src 'self' ws://127.0.0.1:{port} ws://localhost:{port}; \
         frame-src 'none'; frame-ancestors 'none'; form-action 'none'; \
         object-src 'none'; base-uri 'none'",
        report = report_style_hash()
    )
}

/// `'sha256-…'` of the reports' own stylesheet (see [`page_csp`]).
fn report_style_hash() -> &'static str {
    static HASH: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    HASH.get_or_init(|| csp_hash(oxbot_core::report::STYLE))
}

/// `'sha256-…'` of `text`, as a CSP source.
fn csp_hash(text: &str) -> String {
    oxbot_device::page::hash(text)
}

/// The page's script and stylesheet, added to both routers so they're
/// reached (and checked) the same way on this Mac and through the device door.
fn with_page_files(router: Router<AppState>) -> Router<AppState> {
    router
        .route(
            "/app.js",
            get(|State(state): State<AppState>| async move {
                page_file(
                    &state,
                    "app.js",
                    "text/javascript; charset=utf-8",
                    page::APP_JS,
                )
                .await
            }),
        )
        .route(
            "/app.css",
            get(|State(state): State<AppState>| async move {
                page_file(&state, "app.css", "text/css; charset=utf-8", page::APP_CSS).await
            }),
        )
}

/// One of the page's files, with its type and the strict policy. In dev
/// mode (`ui_dir`) it's read from that folder on every request, so a
/// rebuilt page shows on refresh.
async fn page_file(
    state: &AppState,
    name: &str,
    content_type: &'static str,
    built_in: &'static str,
) -> Response {
    if let Some(dir) = &state.ui_dir {
        match tokio::fs::read_to_string(dir.join(name)).await {
            Ok(body) => return with_page_headers(content_type, state.port, body),
            Err(err) => {
                tracing::warn!(%err, name, "dev page file not readable; serving the built-in one");
            }
        }
    }
    with_page_headers(content_type, state.port, built_in)
}

/// A page file's response: its type and the strict policy for a server on
/// `port`.
fn with_page_headers(
    content_type: &'static str,
    port: u16,
    body: impl axum::response::IntoResponse,
) -> Response {
    let csp = HeaderValue::from_str(&page_csp(port))
        .unwrap_or_else(|_| HeaderValue::from_static("default-src 'none'"));
    (
        [
            (header::CONTENT_TYPE, HeaderValue::from_static(content_type)),
            (header::CONTENT_SECURITY_POLICY, csp),
            (header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY")),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
            (
                header::REFERRER_POLICY,
                HeaderValue::from_static("no-referrer"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-cache")),
        ],
        body,
    )
        .into_response()
}

/// The HTTP routes: the page at `/`, the WebSocket at `/ws`, `POST /upload`
/// for files sent with messages, and `GET /hello` for oxbot's own programs
/// to check it's really oxbot (this Mac only: not on the device door).
/// Every one answers only on oxbot's own address ([`require_own_host`]).
pub fn router(state: AppState) -> Router {
    with_page_files(Router::new())
        .route(
            "/",
            get(|State(state): State<AppState>| async move {
                page_file(
                    &state,
                    "index.html",
                    "text/html; charset=utf-8",
                    page::INDEX_HTML,
                )
                .await
            }),
        )
        .route("/ws", get(ws_upgrade))
        // "Sign in with OpenRouter" comes back here: this Mac only.
        .route(
            crate::openrouter_auth::CALLBACK_PATH,
            get(crate::openrouter_auth::callback),
        )
        .route(
            "/upload",
            // The upload streams to disk with its own limit.
            post(upload).layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .route(crate::secret::HELLO_PATH, get(hello))
        // A file to download on this Mac (the page's Download button).
        .route("/download/files/{bot}/{seq}/{id}", get(download_chat_file))
        .route("/download/records/{id}", get(download_record))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            require_own_host,
        ))
        .with_state(state)
}

/// Every request on this Mac must name oxbot's own address in `Host`
/// (`127.0.0.1:{port}` or `localhost:{port}`). A web page that points a
/// name of its own at `127.0.0.1` (DNS rebinding) sends that name instead,
/// and is refused before anything is read.
async fn require_own_host(
    State(state): State<AppState>,
    request: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let host = request
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    if !crate::openrouter_auth::own_host(host, state.port) {
        tracing::warn!("refused a request for another address");
        return (StatusCode::FORBIDDEN, "This isn't oxbot's own address.").into_response();
    }
    next.run(request).await
}

/// `GET /hello?n=<nonce>`: proves this is the oxbot with this data
/// folder's home computer secret, without showing it (see
/// [`crate::secret::hello_proof`]). oxbot's own programs ask before they
/// send the secret, so a stranger on oxbot's port never gets it.
async fn hello(
    State(state): State<AppState>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let Some(nonce) = query.get("n").filter(|n| crate::secret::hello_nonce_ok(n)) else {
        return (StatusCode::BAD_REQUEST, "Say hello with a nonce.").into_response();
    };
    (
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        crate::secret::hello_proof(&state.home_computer_key, nonce),
    )
        .into_response()
}

/// The most one WebSocket message may be: it carries only JSON (files go
/// over `POST /upload`).
const MAX_WS_MESSAGE: usize = 4 * 1024 * 1024;

/// The device door's routes: `POST /pair` for anyone with the code, and the
/// page and WebSocket for paired devices only (see [`crate::door`]).
pub fn door_router(state: AppState, door: &Arc<crate::door::Door>) -> Router {
    with_page_files(Router::new())
        // The phone app fetches `/` once and puts it in its own window, so
        // it gets the page with its script and styles inside (and their
        // hashes in its own policy: see `oxbot_device::page`).
        .route("/", get(|| async { Html(inline_page()) }))
        .route("/ws", get(ws_upgrade))
        // The records this phone keeps a copy of, and each one's file.
        .route("/records", get(kept_records))
        .route("/records/{id}", get(kept_record))
        // A file sent in a chat, whole (a photo shown full screen).
        .route("/files/{bot}/{seq}/{id}", get(chat_file))
        // The asking device signs itself out.
        .route("/sign-out", post(sign_out))
        // Files sent from the phone, like the page's own uploads.
        .route(
            "/upload",
            post(device_upload).layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .layer(axum::middleware::from_fn_with_state(
            Arc::clone(door),
            crate::door::http::require_key,
        ))
        .with_state(state)
        .merge(
            Router::new()
                .route("/pair", post(crate::door::http::pair))
                .with_state(Arc::clone(door)),
        )
}

/// `POST /sign-out`: the asking device signs out. It's unpaired: its key
/// (and a cloud home's wake key for it) stop working. Its person and all
/// their chats and bots stay; a new pairing code (or the owner's sign-in)
/// brings them back.
async fn sign_out(
    State(state): State<AppState>,
    Extension(auth): Extension<crate::door::http::DeviceAuth>,
) -> Response {
    let Some(door) = state.door.clone() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match door.remove(&auth.device.id).await {
        Ok(()) => {
            tracing::info!(device = auth.device.id, "a device signed out");
            StatusCode::OK.into_response()
        }
        Err(err) => (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()).into_response(),
    }
}

/// `GET /records`: the records the asking phone keeps a copy of.
async fn kept_records(
    State(state): State<AppState>,
    Extension(auth): Extension<crate::door::http::DeviceAuth>,
) -> Response {
    match state.hub.records_to_keep(&auth.viewer) {
        Ok(list) => axum::Json(
            list.into_iter()
                .map(|n| oxbot_protocol::KeptRecord {
                    id: n.id,
                    name: n.name,
                    size: n.size,
                    updated_ms: n.updated_ms,
                })
                .collect::<Vec<_>>(),
        )
        .into_response(),
        Err(e) => (StatusCode::FORBIDDEN, e.to_string()).into_response(),
    }
}

/// `GET /records/{id}`: one of those records' file.
async fn kept_record(
    State(state): State<AppState>,
    Extension(auth): Extension<crate::door::http::DeviceAuth>,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Response {
    let path = match state.hub.record_to_keep(&auth.viewer, id) {
        Ok((_, path)) => path,
        Err(e) => return (StatusCode::FORBIDDEN, e.to_string()).into_response(),
    };
    match tokio::fs::read(&path).await {
        Ok(bytes) => ([(header::CONTENT_TYPE, "application/octet-stream")], bytes).into_response(),
        Err(err) => {
            tracing::warn!(%err, "couldn't read a record for a phone");
            (
                StatusCode::NOT_FOUND,
                "That record's file isn't there any more.",
            )
                .into_response()
        }
    }
}

/// `GET /files/{bot}/{seq}/{id}`: a file sent in a chat, whole, for a
/// phone to show (a photo full screen) or hand to the phone's own viewer.
/// Only to someone who sees that bot, as the home computer opens it
/// (`open_file`).
async fn chat_file(
    State(state): State<AppState>,
    Extension(auth): Extension<crate::door::http::DeviceAuth>,
    axum::extract::Path((bot, seq, id)): axum::extract::Path<(String, u64, String)>,
) -> Response {
    let (file, path) = match state.hub.attachment_file(&bot, seq, &id, &auth.viewer) {
        Ok(found) => found,
        Err(e) => return (StatusCode::FORBIDDEN, e.to_string()).into_response(),
    };
    match tokio::fs::read(&path).await {
        Ok(bytes) => ([(header::CONTENT_TYPE, media_type(&file.name))], bytes).into_response(),
        Err(err) => {
            tracing::warn!(%err, "couldn't read a chat file for a phone");
            (StatusCode::NOT_FOUND, "That file isn't there any more.").into_response()
        }
    }
}

/// `GET /download/files/{bot}/{seq}/{id}` on this Mac, with the home
/// computer secret in `X-Oxbot-Key` (as `POST /upload`): a file sent in a
/// chat or handed over by a bot, whole, for the page to download. Only to
/// someone who sees that bot, as the home computer opens it (`open_file`).
async fn download_chat_file(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    axum::extract::Path((bot, seq, id)): axum::extract::Path<(String, u64, String)>,
) -> Response {
    let key = headers.get("x-oxbot-key").and_then(|v| v.to_str().ok());
    let viewer = match local_viewer(&state, &headers, key, query.get("as").map(String::as_str)) {
        Ok(viewer) => viewer,
        Err(refused) => return refused,
    };
    let (file, path) = match state.hub.attachment_file(&bot, seq, &id, &viewer) {
        Ok(found) => found,
        Err(e) => return (StatusCode::FORBIDDEN, e.to_string()).into_response(),
    };
    download_response(&path, media_type(&file.name)).await
}

/// `GET /download/records/{id}` on this Mac, with the home computer secret
/// in `X-Oxbot-Key`: a Records file, whole, for the page to download. Only
/// as the home computer opens it (`open_note`).
async fn download_record(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    axum::extract::Path(id): axum::extract::Path<i64>,
) -> Response {
    let key = headers.get("x-oxbot-key").and_then(|v| v.to_str().ok());
    let viewer = match local_viewer(&state, &headers, key, query.get("as").map(String::as_str)) {
        Ok(viewer) => viewer,
        Err(refused) => return refused,
    };
    let (note, path) = match state.hub.note_file(&viewer, id) {
        Ok(found) => found,
        Err(e) => return (StatusCode::FORBIDDEN, e.to_string()).into_response(),
    };
    download_response(&path, media_type(&note.name)).await
}

/// A file's bytes to download: never shown in place, never cached.
async fn download_response(path: &std::path::Path, content_type: &'static str) -> Response {
    match tokio::fs::read(path).await {
        Ok(bytes) => (
            [
                (header::CONTENT_TYPE, content_type),
                (header::CONTENT_DISPOSITION, "attachment"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (header::CACHE_CONTROL, "no-store"),
            ],
            bytes,
        )
            .into_response(),
        Err(err) => {
            tracing::warn!(%err, "couldn't read a file to download");
            (StatusCode::NOT_FOUND, "That file isn't there any more.").into_response()
        }
    }
}

/// A file's media type from its name, for the common ones a phone shows.
fn media_type(name: &str) -> &'static str {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "pdf" => "application/pdf",
        _ => "application/octet-stream",
    }
}

/// Serves until `shutdown` resolves.
///
/// # Errors
/// Fails if the server stops with an I/O error.
pub async fn serve(
    listener: TcpListener,
    state: AppState,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> std::io::Result<()> {
    let mut state = state;
    // The address checks need the port: the listener's, if not given.
    if state.port == 0 {
        state.port = listener.local_addr()?.port();
    }
    axum::serve(listener, router(state))
        .with_graceful_shutdown(shutdown)
        .await
}

/// The page as one file, its script and stylesheet inside, for phone
/// apps made before they carried their own ([`oxbot_device::page`]).
/// Built once.
fn inline_page() -> &'static str {
    static PAGE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PAGE.get_or_init(|| oxbot_device::page::inline(page::INDEX_HTML, page::APP_JS, page::APP_CSS))
}

async fn ws_upgrade(
    ws: WebSocketUpgrade,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    State(state): State<AppState>,
    device: Option<Extension<crate::door::http::DeviceAuth>>,
    conn: Option<Extension<axum::extract::ConnectInfo<crate::door::listener::ConnBytes>>>,
) -> Response {
    let ws = ws
        .max_message_size(MAX_WS_MESSAGE)
        .max_frame_size(MAX_WS_MESSAGE);
    // Through the device door: the key was checked; always the device's person.
    if let Some(Extension(auth)) = device {
        let viewer = auth.viewer;
        let id = auth.device.id;
        let bytes = conn.map(|Extension(c)| c.0);
        return ws.on_upgrade(move |socket| connection(socket, state, viewer, Some(id), bytes));
    }
    let key = query.get("k").map(String::as_str);
    let viewer = match local_viewer(&state, &headers, key, query.get("as").map(String::as_str)) {
        Ok(viewer) => viewer,
        Err(refused) => return refused,
    };
    ws.on_upgrade(move |socket| connection(socket, state, viewer, None, None))
}

/// Who a request from this Mac (not the device door) is: the home computer if it
/// shows the home computer secret `key`; in test mode, the person it names with
/// `as` (never the home computer's own person). Refused from another website's
/// page, or without either.
///
/// A browser always sends `Origin`, and it must be oxbot's own page at this
/// server's port. A request without one isn't from a page: a program on this
/// Mac (`oxbot chat`), which must show the key (or, in test mode, name a
/// test person).
#[allow(
    clippy::result_large_err,
    reason = "the refusal is the response to send"
)]
fn local_viewer(
    state: &AppState,
    headers: &HeaderMap,
    key: Option<&str>,
    as_name: Option<&str>,
) -> Result<Viewer, Response> {
    // Browsers send an Origin header and let any web page reach localhost.
    // Only the oxbot page itself may connect.
    if let Some(origin) = headers.get(header::ORIGIN)
        && !is_local_origin(origin.to_str().unwrap_or(""), state.port)
    {
        tracing::warn!(?origin, "refused a request from another website");
        return Err((StatusCode::FORBIDDEN, "oxbot only accepts its own page").into_response());
    }
    // Being on this Mac isn't enough to be the home computer: it takes the home computer
    // secret, which only oxbot's own windows and tools have.
    let home_computer =
        key.is_some_and(|k| crate::secret::same(k.trim(), &state.home_computer_key));
    match as_name.map(str::trim) {
        _ if home_computer => Ok(state.home_computer_viewer()),
        // Test mode only (debug builds): the page names its person, made on
        // purpose here (as pairing would) so the connection carries their
        // id. Never the home computer's own person: that takes the key.
        Some(name) if state.e2e && !name.is_empty() => match state.hub.person_named(name) {
            Ok(person) if state.hub.is_owner_person(person.id.as_str()) => {
                tracing::warn!("refused a test connection naming the home computer's person");
                Err((
                    StatusCode::FORBIDDEN,
                    "That person needs the home computer secret.",
                )
                    .into_response())
            }
            Ok(person) => Ok(Viewer::person(person.id, person.name, false)),
            Err(err) => {
                tracing::warn!(%err, "couldn't make a test connection's person");
                Err((StatusCode::INTERNAL_SERVER_ERROR, "no such person").into_response())
            }
        },
        _ => {
            tracing::warn!("refused a local connection without the home computer secret");
            Err((
                StatusCode::UNAUTHORIZED,
                "Open oxbot from its app, or with the link `oxbot serve` printed.",
            )
                .into_response())
        }
    }
}

/// How long an upload may go without sending anything before it's dropped.
const UPLOAD_IDLE: std::time::Duration = std::time::Duration::from_secs(60);

/// `POST /upload?bot=<id>&name=<file name>`, with the file as the body and
/// the home computer secret in `X-Oxbot-Key`: saves a file to send with the next
/// message to that bot. The answer is the file as an [`Attachment`] (JSON),
/// or `{"error": "…"}` in plain words.
///
/// [`Attachment`]: oxbot_protocol::Attachment
async fn upload(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    body: axum::body::Body,
) -> Response {
    let key = headers.get("x-oxbot-key").and_then(|v| v.to_str().ok());
    let viewer = match local_viewer(&state, &headers, key, query.get("as").map(String::as_str)) {
        Ok(viewer) => viewer,
        Err(refused) => return refused,
    };
    upload_as(state, viewer, &headers, &query, body).await
}

/// `POST /upload?bot=<id>&name=<file name>` from a paired phone, over its
/// link: the same as [`upload`], as the phone's person.
async fn device_upload(
    State(state): State<AppState>,
    Extension(auth): Extension<crate::door::http::DeviceAuth>,
    headers: HeaderMap,
    Query(query): Query<HashMap<String, String>>,
    body: axum::body::Body,
) -> Response {
    upload_as(state, auth.viewer, &headers, &query, body).await
}

/// Saves an upload for `viewer` (see [`upload`]).
async fn upload_as(
    state: AppState,
    viewer: Viewer,
    headers: &HeaderMap,
    query: &HashMap<String, String>,
    body: axum::body::Body,
) -> Response {
    use oxbot_core::attach;
    let Some(bot) = query.get("bot").filter(|b| !b.is_empty()) else {
        return upload_error(StatusCode::BAD_REQUEST, "Say which bot the file is for.");
    };
    let bot = if bot == DEFAULT_BOT {
        assistant_for(&state, &viewer)
    } else {
        bot.clone()
    };
    let name = attach::shown_name(query.get("name").map_or("file", String::as_str));
    let (bot_id, inbox) = match state.hub.upload_inbox(&bot, &viewer) {
        Ok(found) => found,
        Err(err @ oxbot_core::HubError::UnknownBot(_)) => {
            return upload_error(StatusCode::NOT_FOUND, &err.to_string());
        }
        Err(err) => return upload_error(StatusCode::FORBIDDEN, &err.to_string()),
    };
    // Files only for a bot they may give tasks, refused before anything is
    // read.
    if let Err(err) = state.hub.may_send(bot_id.as_str(), &viewer) {
        return upload_error(StatusCode::FORBIDDEN, &err.to_string());
    }
    // Too big to take, by what it says it is.
    let length = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    let video = std::path::Path::new(&name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["mov", "mp4", "m4v"].contains(&e.to_ascii_lowercase().as_str()));
    let (cap, what) = if video {
        (attach::MAX_VIDEO, "videos")
    } else {
        (attach::MAX_FILE, "files")
    };
    if let Some(length) = length.filter(|l| *l > cap) {
        return upload_error(
            StatusCode::PAYLOAD_TOO_LARGE,
            &attach::too_big(&name, length, cap, what),
        );
    }
    let id = attach::new_upload_id();
    let (path, file) = match inbox.incoming(&id) {
        Ok(made) => made,
        Err(err) => {
            tracing::warn!(%err, "couldn't save an upload");
            return upload_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "oxbot couldn't save the file.",
            );
        }
    };
    // However this ends (even if the page goes away), the partial file goes.
    let _partial = RemoveOnDrop(path.clone());
    if let Err(refused) = receive(body, file, &name, cap.max(attach::MAX_VIDEO)).await {
        return refused;
    }
    // Checked and converted on its own, so it's never left half done.
    let hub = Arc::clone(&state.hub);
    let job = tokio::spawn(async move {
        hub.accept_upload(&bot_id, &inbox, &viewer, &path, &id, &name)
            .await
    });
    match job.await {
        Ok(Ok(attachment)) => axum::Json(attachment).into_response(),
        Ok(Err(err)) => {
            let status = match err {
                attach::AttachError::TooBig(_) => StatusCode::PAYLOAD_TOO_LARGE,
                attach::AttachError::Unsupported(_) => StatusCode::UNSUPPORTED_MEDIA_TYPE,
                attach::AttachError::Unreadable(_) => StatusCode::UNPROCESSABLE_ENTITY,
                attach::AttachError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
            };
            upload_error(status, &err.to_string())
        }
        Err(_) => upload_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "oxbot couldn't take the file.",
        ),
    }
}

/// Writes an upload's body to `file`, at most `cap` bytes.
#[allow(
    clippy::result_large_err,
    reason = "the refusal is the response to send"
)]
async fn receive(
    body: axum::body::Body,
    file: std::fs::File,
    name: &str,
    cap: u64,
) -> Result<(), Response> {
    use tokio::io::AsyncWriteExt as _;
    let mut file = tokio::fs::File::from_std(file);
    let mut stream = body.into_data_stream();
    let mut written: u64 = 0;
    let failed = |_| {
        upload_error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "oxbot couldn't save the file.",
        )
    };
    loop {
        let chunk = match tokio::time::timeout(UPLOAD_IDLE, stream.next()).await {
            Err(_) => {
                return Err(upload_error(
                    StatusCode::REQUEST_TIMEOUT,
                    "The upload stopped coming in.",
                ));
            }
            Ok(None) => break,
            Ok(Some(Err(_))) => {
                return Err(upload_error(
                    StatusCode::BAD_REQUEST,
                    "The upload was cut off.",
                ));
            }
            Ok(Some(Ok(chunk))) => chunk,
        };
        written += chunk.len() as u64;
        if written > cap {
            return Err(upload_error(
                StatusCode::PAYLOAD_TOO_LARGE,
                &oxbot_core::attach::too_big(name, written, cap, "videos"),
            ));
        }
        file.write_all(&chunk).await.map_err(failed)?;
    }
    file.flush().await.map_err(failed)?;
    Ok(())
}

/// Deletes a file when dropped.
struct RemoveOnDrop(std::path::PathBuf);

impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn upload_error(status: StatusCode, message: &str) -> Response {
    (status, axum::Json(serde_json::json!({ "error": message }))).into_response()
}

/// Whether a browser Origin is the oxbot page on this Mac at `port`:
/// exactly `http://127.0.0.1:{port}` or `http://localhost:{port}`.
fn is_local_origin(origin: &str, port: u16) -> bool {
    origin
        .strip_prefix("http://")
        .is_some_and(|host| crate::openrouter_auth::own_host(host, port))
}

/// What one connection may see and has subscribed to.
#[derive(Debug)]
struct Client {
    /// Who's connected.
    viewer: Viewer,
    /// Their own Assistant's id. They see it as `assistant`, and see no other
    /// the Assistant (see [`Hub::assistant_for`]).
    assistant: String,
    /// The bots they may see, kept up to date from bot-list updates.
    visible: std::collections::HashSet<String>,
    /// Bot id → last `seq` sent.
    subs: HashMap<String, u64>,
    /// The bot whose chat this connection has on screen: it gets that
    /// bot's live page pictures ([`ServerMsg::Peek`]).
    watching: Option<String>,
    /// This connection's number (for dictation).
    conn: u64,
    /// The home computer owner (the home computer, or the home computer's person on their device): gets
    /// comparisons of engines and models.
    owner: bool,
    /// When this connection last ran the setup check (see
    /// [`SETUP_CHECK_EVERY`]).
    setup_checked: Option<std::time::Instant>,
}

/// How often a device's connection may run the Mac's setup check (it
/// starts programs on the Mac); in between it gets the last result. The
/// home computer may check whenever it likes.
const SETUP_CHECK_EVERY: std::time::Duration = std::time::Duration::from_secs(10);

impl Client {
    #[cfg(test)]
    fn new(viewer: Viewer, bots: &[oxbot_protocol::BotInfo]) -> Self {
        Self::with_assistant(viewer, bots, DEFAULT_BOT.to_owned())
    }

    #[cfg(test)]
    fn with_assistant(viewer: Viewer, bots: &[oxbot_protocol::BotInfo], assistant: String) -> Self {
        let mut client = Self::with_visible(viewer, std::collections::HashSet::new(), assistant);
        client.see(bots);
        client
    }

    /// A client for `viewer`, who may see the bots in `visible`.
    fn with_visible(
        viewer: Viewer,
        visible: std::collections::HashSet<String>,
        assistant: String,
    ) -> Self {
        Self {
            viewer,
            assistant,
            visible,
            subs: HashMap::new(),
            watching: None,
            conn: 0,
            owner: false,
            setup_checked: None,
        }
    }

    /// Takes a new bot list: remembers which bots this client may see, and
    /// drops subscriptions to the rest.
    fn see(&mut self, bots: &[oxbot_protocol::BotInfo]) {
        self.visible = bots
            .iter()
            .filter(|b| self.viewer.can_see_info(b))
            // The home computer's Assistant is only for those whose Assistant it is (as the
            // hub's visible_ids says).
            .filter(|b| b.id != DEFAULT_BOT || self.assistant == DEFAULT_BOT)
            .map(|b| b.id.clone())
            .collect();
        let visible = &self.visible;
        self.subs.retain(|bot, _| visible.contains(bot));
    }

    fn sees(&self, bot: &str) -> bool {
        self.visible.contains(bot)
    }

    /// A bot id as this client said it, as the Hub knows it: `assistant`
    /// is their own Assistant.
    fn inner(&self, bot: String) -> String {
        if bot == DEFAULT_BOT {
            self.assistant.clone()
        } else {
            bot
        }
    }

    /// A bot id as the Hub knows it, as this client sees it; `None` for
    /// someone else's Assistant.
    fn outer(&self, bot: &str) -> Option<String> {
        if bot == self.assistant {
            Some(DEFAULT_BOT.to_owned())
        } else if bot == DEFAULT_BOT || is_personal_assistant(bot) {
            None
        } else {
            Some(bot.to_owned())
        }
    }

    /// The message with bot ids as this client says them.
    #[allow(
        clippy::too_many_lines,
        reason = "one arm per message that names a bot"
    )]
    fn inbound(&self, msg: ClientMsg) -> ClientMsg {
        match msg {
            ClientMsg::Subscribe { bot, since } => ClientMsg::Subscribe {
                bot: self.inner(bot),
                since,
            },
            ClientMsg::Watch { bot } => ClientMsg::Watch {
                bot: bot.map(|b| self.inner(b)),
            },
            ClientMsg::OpenBot { bot, limit } => ClientMsg::OpenBot {
                bot: self.inner(bot),
                limit,
            },
            ClientMsg::Older { bot, before, limit } => ClientMsg::Older {
                bot: self.inner(bot),
                before,
                limit,
            },
            ClientMsg::Send {
                bot,
                text,
                files,
                ai_files,
                notes,
                thumbs,
            } => ClientMsg::Send {
                bot: self.inner(bot),
                text,
                files,
                ai_files,
                notes,
                thumbs,
            },
            ClientMsg::DropUpload { bot, id } => ClientMsg::DropUpload {
                bot: self.inner(bot),
                id,
            },
            ClientMsg::OpenFile { bot, seq, id } => ClientMsg::OpenFile {
                bot: self.inner(bot),
                seq,
                id,
            },
            ClientMsg::Cancel { bot } => ClientMsg::Cancel {
                bot: self.inner(bot),
            },
            ClientMsg::SetPrivate { bot, private } => ClientMsg::SetPrivate {
                bot: self.inner(bot),
                private,
            },
            ClientMsg::SetBrowserHidden { bot, hidden } => ClientMsg::SetBrowserHidden {
                bot: self.inner(bot),
                hidden,
            },
            ClientMsg::SetLongContext { bot, on } => ClientMsg::SetLongContext {
                bot: self.inner(bot),
                on,
            },
            ClientMsg::SetLead { bot, lead } => ClientMsg::SetLead {
                bot: self.inner(bot),
                lead,
            },
            ClientMsg::SetSharing {
                bot,
                sharing,
                people,
            } => ClientMsg::SetSharing {
                bot: self.inner(bot),
                sharing,
                people,
            },
            ClientMsg::RenameBot { bot, name } => ClientMsg::RenameBot {
                bot: self.inner(bot),
                name,
            },
            ClientMsg::SetBotInstructions { bot, instructions } => ClientMsg::SetBotInstructions {
                bot: self.inner(bot),
                instructions,
            },
            ClientMsg::SetPageStyle { bot, layout } => ClientMsg::SetPageStyle {
                bot: self.inner(bot),
                layout,
            },
            ClientMsg::DeleteBot { bot } => ClientMsg::DeleteBot {
                bot: self.inner(bot),
            },
            ClientMsg::ListAllowRules { bot } => ClientMsg::ListAllowRules {
                bot: self.inner(bot),
            },
            ClientMsg::RemoveAllowRule { bot, id } => ClientMsg::RemoveAllowRule {
                bot: self.inner(bot),
                id,
            },
            ClientMsg::MoveBot { bot, section } => ClientMsg::MoveBot {
                bot: self.inner(bot),
                section,
            },
            ClientMsg::CreateSection { name, bot } => ClientMsg::CreateSection {
                name,
                bot: bot.map(|b| self.inner(b)),
            },
            ClientMsg::OpenReport {
                bot,
                id,
                utc_offset_min,
            } => ClientMsg::OpenReport {
                bot: self.inner(bot),
                id,
                utc_offset_min,
            },
            ClientMsg::ListReports { bot } => ClientMsg::ListReports {
                bot: self.inner(bot),
            },
            ClientMsg::DeleteReport { bot, id } => ClientMsg::DeleteReport {
                bot: self.inner(bot),
                id,
            },
            ClientMsg::ListSchedules { bot } => ClientMsg::ListSchedules {
                bot: bot.map(|b| self.inner(b)),
            },
            ClientMsg::ListBotNotes { bot } => ClientMsg::ListBotNotes {
                bot: self.inner(bot),
            },
            ClientMsg::AddBotNote { bot, text } => ClientMsg::AddBotNote {
                bot: self.inner(bot),
                text,
            },
            ClientMsg::EditBotNote { bot, id, text } => ClientMsg::EditBotNote {
                bot: self.inner(bot),
                id,
                text,
            },
            ClientMsg::RemoveBotNote { bot, id } => ClientMsg::RemoveBotNote {
                bot: self.inner(bot),
                id,
            },
            other => other,
        }
    }

    /// The engines view with bot ids as this client sees them.
    fn outer_engines(&self, mut view: EnginesView) -> EnginesView {
        if let Some(or) = &mut view.openrouter {
            or.usage.retain_mut(|u| match &u.bot {
                Some(bot) => self.outer(bot).map(|b| u.bot = Some(b)).is_some(),
                None => true,
            });
        }
        view
    }

    /// The message with bot ids as this client sees them, or `None` if it's
    /// about someone else's Assistant.
    fn outbound(&self, msg: ServerMsg) -> Option<ServerMsg> {
        Some(match msg {
            ServerMsg::Event(mut e) => {
                e.bot = self.outer(&e.bot)?;
                ServerMsg::Event(e)
            }
            ServerMsg::History {
                bot,
                mut events,
                first_seq,
                has_older,
            } => {
                let bot = self.outer(&bot)?;
                for e in &mut events {
                    e.bot.clone_from(&bot);
                }
                ServerMsg::History {
                    bot,
                    events,
                    first_seq,
                    has_older,
                }
            }
            ServerMsg::Delta { bot, text } => ServerMsg::Delta {
                bot: self.outer(&bot)?,
                text,
            },
            ServerMsg::Activity { bot, text } => ServerMsg::Activity {
                bot: self.outer(&bot)?,
                text,
            },
            ServerMsg::Peek {
                bot,
                url,
                title,
                image,
            } => ServerMsg::Peek {
                bot: self.outer(&bot)?,
                url,
                title,
                image,
            },
            ServerMsg::Browser { bot, state } => ServerMsg::Browser {
                bot: self.outer(&bot)?,
                state,
            },
            ServerMsg::BotCreated(mut b) => {
                b.id = self.outer(&b.id)?;
                ServerMsg::BotCreated(b)
            }
            ServerMsg::ApprovalNeeded(mut a) => {
                a.bot = self.outer(&a.bot)?;
                ServerMsg::ApprovalNeeded(a)
            }
            ServerMsg::SignInNeeded(mut r) => {
                r.bot = self.outer(&r.bot)?;
                ServerMsg::SignInNeeded(r)
            }
            ServerMsg::AllowRules { bot, rules } => ServerMsg::AllowRules {
                bot: self.outer(&bot)?,
                rules,
            },
            ServerMsg::Report(mut r) => {
                r.bot = self.outer(&r.bot)?;
                ServerMsg::Report(r)
            }
            ServerMsg::Reports { bot, reports } => ServerMsg::Reports {
                bot: self.outer(&bot)?,
                reports,
            },
            ServerMsg::Bots { bots } => ServerMsg::Bots {
                bots: bots
                    .into_iter()
                    .filter_map(|mut b| {
                        b.id = self.outer(&b.id)?;
                        Some(b)
                    })
                    .collect(),
            },
            ServerMsg::Sections {
                sections,
                placed,
                owner_id,
            } => ServerMsg::Sections {
                sections,
                placed: placed
                    .into_iter()
                    .filter_map(|(bot, section)| Some((self.outer(&bot)?, section)))
                    .collect(),
                owner_id,
            },
            other => return self.outbound_engines(other),
        })
    }

    /// [`Client::outbound`] for the engines view, turn meters, schedules
    /// and scheduled runs' lines.
    fn outbound_engines(&self, msg: ServerMsg) -> Option<ServerMsg> {
        Some(match msg {
            ServerMsg::Engines(view) => ServerMsg::Engines(self.outer_engines(view)),
            ServerMsg::Notify {
                bot,
                text,
                waiting,
                person_id,
                outcome,
            } => ServerMsg::Notify {
                bot: self.outer(&bot)?,
                text,
                waiting,
                person_id,
                outcome,
            },
            ServerMsg::Schedules { bot, schedules } => ServerMsg::Schedules {
                bot: bot.and_then(|b| self.outer(&b)),
                // The owner sees schedules in others' Assistants too, under
                // their own ids.
                schedules: schedules
                    .into_iter()
                    .map(|mut s| {
                        if let Some(id) = self.outer(&s.bot) {
                            s.bot = id;
                        }
                        s
                    })
                    .collect(),
            },
            ServerMsg::Meter {
                bot,
                model,
                requests,
                cost_usd,
            } => ServerMsg::Meter {
                bot: self.outer(&bot)?,
                model,
                requests,
                cost_usd,
            },
            other => other,
        })
    }
}

/// Which Assistant `viewer` talks to: the home computer and the home computer's own person (by
/// id, on the Mac or a phone) use the home computer's; anyone else gets their own.
fn assistant_for(state: &AppState, viewer: &Viewer) -> String {
    match state.hub.assistant_of(viewer) {
        Ok(id) => id.to_string(),
        Err(err) => {
            // No Assistant at all rather than someone else's.
            let person = viewer.id.as_ref().map(ToString::to_string);
            tracing::warn!(%err, person, "couldn't make an Assistant for a person");
            String::from("-")
        }
    }
}

/// One client's connection. `device` is the device's id when it came through
/// the device door: it shows as online meanwhile, and is cut off if removed;
/// `bytes` counts what its connection carried (Settings → Activity).
async fn connection(
    socket: WebSocket,
    state: AppState,
    viewer: Viewer,
    device: Option<String>,
    bytes: Option<crate::door::listener::ConnBytes>,
) {
    let door = state.door.clone().filter(|_| device.is_some());
    let mut removals = door.as_ref().map(|d| d.removals());
    // Online until this connection ends, however it ends.
    let _online = match (&door, &device) {
        (Some(door), Some(id)) => Some(door.online(id, viewer.id.as_ref(), bytes)),
        _ => None,
    };
    let conn = state
        .next_conn
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    // Dictation stops with the connection that started it.
    let _dictation = StopDictation(Arc::clone(&state.dictation), conn);
    // Nor does it watch a chat any more once it's gone.
    let _watching = StopWatching(Arc::clone(&state.hub), conn);
    serve_client(
        socket,
        &state,
        viewer,
        conn,
        device.as_deref(),
        removals.as_mut(),
    )
    .await;
}

#[allow(
    clippy::too_many_lines,
    reason = "one connection's life: what it's sent first, then its loop"
)]
async fn serve_client(
    socket: WebSocket,
    state: &AppState,
    viewer: Viewer,
    conn: u64,
    device: Option<&str>,
    mut removals: Option<&mut broadcast::Receiver<String>>,
) {
    let state = state.clone();
    let (mut sink, mut stream) = socket.split();
    // Subscribe before replaying history, so nothing falls in the gap.
    let mut updates = state.hub.subscribe();
    let (out_tx, mut out_rx) = mpsc::channel::<ServerMsg>(64);
    // An administrator sees what the home computer sees.
    let viewer = state.hub.resolve(&viewer).into_owned();
    let assistant = assistant_for(&state, &viewer);
    let visible = state.hub.visible_ids(&viewer);
    let mut client = Client::with_visible(viewer, visible, assistant);
    client.conn = conn;
    client.owner = state.hub.is_owner_viewer(&client.viewer);

    let mut logs = state.logs.as_ref().map(|l| l.subscribe());
    let mut first = vec![
        ServerMsg::Hello(state.hello()),
        ServerMsg::Settings(state.settings_for(&client.viewer)),
    ];
    first.push(ServerMsg::Setup(state.setup_report()));
    first.extend(usage_now(&state));
    if let Ok(people) = state.hub.people() {
        first.push(ServerMsg::People { people });
    }
    // Their own profile (the welcome screen shows if it's due).
    if let Ok(Some(view)) = state.hub.profile_for(&client.viewer) {
        first.push(ServerMsg::Profile(view));
    }
    first.extend(state.hub.sites_for(&client.viewer));
    // Always (even with none), so the page knows where it stands.
    first.extend(state.hub.sections_for(&client.viewer));
    // Only once there are devices, so clients that don't know devices (an older
    // `oxbot chat`) never see the message on a home computer that has none.
    if let Some(door) = state.door.as_ref() {
        let devices = devices_for(&client.viewer, door.devices());
        if !devices.is_empty() {
            first.push(ServerMsg::Devices { devices });
        }
        if client.viewer.sees_all() {
            first.push(ServerMsg::Door(door.state()));
        }
    }
    // The log names every bot, site and person: the home computer's only.
    if let Some(relay) = state.logs.as_ref().filter(|_| client.viewer.home_computer) {
        first.extend(relay.recent().into_iter().map(ServerMsg::Log));
    }
    first.extend(
        state
            .hub
            .pending_approvals()
            .into_iter()
            .filter(|a| client.sees(&a.bot) && answers(a, &client.viewer))
            .map(ServerMsg::ApprovalNeeded),
    );
    // Open task plans of the bots it sees, for their planner cards.
    first.extend(
        state
            .hub
            .shown_tasks()
            .into_iter()
            .filter(|t| client.sees(&t.bot))
            .map(|task| ServerMsg::TaskChanged {
                bot: task.bot.clone(),
                task,
            }),
    );
    first.extend(
        state
            .hub
            .pending_sign_ins()
            .into_iter()
            .filter(|r| client.sees(&r.bot) && signs_in(r, &client.viewer))
            .map(ServerMsg::SignInNeeded),
    );
    for msg in first {
        let Some(msg) = for_viewer(msg, &state, &client.viewer).and_then(|m| client.outbound(m))
        else {
            continue;
        };
        if send(&mut sink, &msg).await.is_err() {
            return;
        }
    }

    loop {
        let outgoing = tokio::select! {
            frame = stream.next() => match frame {
                Some(Ok(Message::Text(text))) => match serde_json::from_str::<ClientMsg>(&text) {
                    Ok(msg) => {
                        if let (Some(door), Some(_)) = (&state.door, device) {
                            door.heard();
                        }
                        handle(msg, &state, &mut client, &out_tx).await
                    }
                    // A message from a newer app this server doesn't know:
                    // let it pass quietly (the app only sends what the
                    // hello's features list, but never an error for it).
                    Err(err) if err.to_string().starts_with("unknown variant") => {
                        tracing::debug!(%err, "a message this server doesn't know; ignored");
                        Vec::new()
                    }
                    Err(err) => vec![ServerMsg::Error { message: format!("bad message: {err}") }],
                },
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => continue, // pings, binary: ignore
            },
            update = updates.recv() => match update {
                Ok(msg) => {
                    let mut out = Vec::new();
                    // The household changed: they may have been made (or
                    // stopped being) an administrator.
                    if matches!(msg, ServerMsg::People { .. }) {
                        out.extend(refresh_admin(&state, &mut client));
                    }
                    out.extend(forward(msg, &mut client));
                    out
                }
                Err(broadcast::error::RecvError::Lagged(n)) => vec![ServerMsg::Error {
                    message: format!("missed {n} updates; subscribe again to catch up"),
                }],
                Err(broadcast::error::RecvError::Closed) => break,
            },
            Some(msg) = out_rx.recv() => vec![msg],
            Some(line) = next_log(logs.as_mut()) => forward(ServerMsg::Log(line), &mut client).into_iter().collect(),
            removed = next_removal(removals.as_deref_mut()) => {
                if device.is_some() && (device == Some(removed.as_str()) || removed == crate::door::EVERY_DEVICE) {
                    tracing::info!(device = removed, "closing a removed device's connection");
                    let _ = sink.send(Message::Close(None)).await;
                    return;
                }
                continue;
            }
        };
        for msg in outgoing {
            let Some(msg) =
                for_viewer(msg, &state, &client.viewer).and_then(|m| client.outbound(m))
            else {
                continue;
            };
            if send(&mut sink, &msg).await.is_err() {
                return;
            }
        }
    }
}

/// The usage alerts still live (so the banner survives a reload).
fn usage_now(state: &AppState) -> Vec<ServerMsg> {
    state
        .hub
        .live_usage_alerts()
        .into_iter()
        .map(ServerMsg::UsageAlert)
        .collect()
}

/// Forgets the chat a connection watched when it ends.
struct StopWatching(Arc<Hub>, u64);

impl Drop for StopWatching {
    fn drop(&mut self) {
        self.0.watch(self.1, None);
    }
}

/// Stops a connection's dictation when it ends.
struct StopDictation(Arc<crate::dictation::Dictation>, u64);

impl Drop for StopDictation {
    fn drop(&mut self) {
        self.0.stop(self.1);
    }
}

/// The next relayed log line; never resolves without a relay. A client that
/// falls behind skips the lines it missed.
async fn next_log(rx: Option<&mut broadcast::Receiver<LogLine>>) -> Option<LogLine> {
    let Some(rx) = rx else {
        return std::future::pending().await;
    };
    loop {
        match rx.recv().await {
            Ok(line) => return Some(line),
            Err(broadcast::error::RecvError::Lagged(_)) => {}
            Err(broadcast::error::RecvError::Closed) => return std::future::pending().await,
        }
    }
}

/// The next removed device's id; never resolves without a door.
async fn next_removal(rx: Option<&mut broadcast::Receiver<String>>) -> String {
    let Some(rx) = rx else {
        return std::future::pending().await;
    };
    loop {
        match rx.recv().await {
            Ok(id) => return id,
            Err(broadcast::error::RecvError::Lagged(_)) => {}
            Err(broadcast::error::RecvError::Closed) => return std::future::pending().await,
        }
    }
}

/// Bot settings: who it's shared with, its name, what it's for, and
/// deleting it. The hub checks that `viewer` may manage it.
async fn handle_bot_settings(msg: ClientMsg, state: &AppState, viewer: &Viewer) -> Vec<ServerMsg> {
    let hub = &state.hub;
    reply(match msg {
        ClientMsg::SetPrivate { bot, private } => hub.set_private(&bot, private, viewer).await,
        ClientMsg::SetBrowserHidden { bot, hidden } => {
            hub.set_browser_hidden(&bot, hidden, viewer).await
        }
        ClientMsg::SetLongContext { bot, on } => hub.set_long_context(&bot, on, viewer).await,
        ClientMsg::SetLead { bot, lead } => hub.set_lead(&bot, lead, viewer).await,
        ClientMsg::SetSharing {
            bot,
            sharing,
            people,
        } => hub.set_sharing(&bot, sharing, &people, viewer).await,
        ClientMsg::RenameBot { bot, name } => hub.rename_bot(&bot, &name, viewer).await,
        ClientMsg::SetBotInstructions { bot, instructions } => {
            hub.set_instructions(&bot, &instructions, viewer).await
        }
        // The bot does it (and rewrites its page to fit), as the person's
        // message; without AI the rows just move.
        ClientMsg::SetPageStyle { bot, layout } => match hub.page_style_request(&bot, &layout, viewer).await {
            Ok(Some(text)) => {
                let (hub, viewer) = (Arc::clone(hub), viewer.clone());
                tokio::spawn(async move {
                    if let Err(err) = hub.send_with_notes(&bot, &text, &[], &[], &[], &viewer).await {
                        tracing::warn!(%err, "couldn't ask the bot to change its page style");
                    }
                });
                Ok(())
            }
            Ok(None) => Ok(()),
            Err(e) => Err(e),
        },
        ClientMsg::DeleteBot { bot } => hub.delete_bot(&bot, viewer).await,
        _ => Ok(()),
    })
}

/// The viewer's own sidebar sections.
fn handle_sections(msg: ClientMsg, state: &AppState, viewer: &Viewer) -> Vec<ServerMsg> {
    match msg {
        ClientMsg::CreateSection { name, bot } => {
            reply(state.hub.create_section(&name, bot.as_deref(), viewer))
        }
        ClientMsg::RenameSection { id, name } => {
            reply(state.hub.rename_section(&id, &name, viewer))
        }
        ClientMsg::DeleteSection { id } => reply(state.hub.delete_section(&id, viewer)),
        ClientMsg::MoveBot { bot, section } => {
            reply(state.hub.move_bot(&bot, section.as_deref(), viewer))
        }
        _ => Vec::new(),
    }
}

/// Handles one client message; returns what to send back right away.
#[allow(clippy::too_many_lines, reason = "one arm per group of messages")]
async fn handle(
    msg: ClientMsg,
    state: &AppState,
    client: &mut Client,
    out: &mpsc::Sender<ServerMsg>,
) -> Vec<ServerMsg> {
    // Whatever path said a bot isn't there, the app hears it the one way.
    handle_inner(msg, state, client, out)
        .await
        .into_iter()
        .map(|m| match m {
            ServerMsg::Error { message } if message.starts_with("no bot called ") => ServerMsg::Notice {
                message: BOT_GONE.to_owned(),
                owner: None,
                owner_id: None,
            },
            m => m,
        })
        .collect()
}

async fn handle_inner(
    msg: ClientMsg,
    state: &AppState,
    client: &mut Client,
    out: &mpsc::Sender<ServerMsg>,
) -> Vec<ServerMsg> {
    // Who they are now: someone may have been made (or stopped being) an
    // administrator since they connected.
    client.viewer = state.hub.resolve(&client.viewer).into_owned();
    let viewer = client.viewer.clone();
    let msg = client.inbound(msg);
    let error = |e: &dyn std::fmt::Display| {
        vec![ServerMsg::Error {
            message: e.to_string(),
        }]
    };
    if !viewer.home_computer && home_computer_only(&msg) {
        return error(&"That can only be done on the home computer.");
    }
    if !viewer.sees_all() && admin_only(&msg) {
        return error(&"Only the home's administrators can do that.");
    }
    // Comparing engines and models: the owner's only (the hub checks).
    let msg = match crate::compare::handle(msg, &state.hub, &viewer, state.dev_tools).await {
        Ok(reply) => return reply,
        Err(other) => other,
    };
    let msg = match handle_home_computer(msg, state, &viewer).await {
        Ok(reply) => return reply,
        Err(other) => other,
    };
    let msg = match handle_messages(msg, state, client, out).await {
        Ok(reply) => return reply,
        Err(other) => other,
    };
    let msg = match handle_engines(msg, state, &viewer).await {
        Ok(reply) => return reply,
        Err(other) => other,
    };
    match msg {
        ClientMsg::ListBots => match state.hub.bots().await {
            Ok(bots) => {
                client.see(&bots);
                forward(ServerMsg::Bots { bots }, client)
                    .into_iter()
                    .collect()
            }
            Err(e) => vec![shown(e)],
        },
        ClientMsg::Subscribe { .. } | ClientMsg::OpenBot { .. } | ClientMsg::Older { .. } => {
            handle_history(msg, state, client)
        }
        // The chat on screen: its bot's live page pictures come here.
        ClientMsg::Watch { bot } => {
            let bot = bot.filter(|b| client.sees(b));
            client.watching.clone_from(&bot);
            state.hub.watch(
                client.conn,
                bot.and_then(|b| oxbot_core::BotId::new(b).ok()),
            );
            Vec::new()
        }
        ClientMsg::Cancel { bot } => match state.hub.bot_for(&bot, &viewer) {
            Ok(_) => reply(state.hub.cancel(&bot).await),
            Err(e) => vec![shown(e)],
        },
        msg @ ClientMsg::CreateBot { .. } => create_bot(state, client, out, msg).await,
        ClientMsg::SetPrivate { .. }
        | ClientMsg::SetBrowserHidden { .. }
        | ClientMsg::SetLongContext { .. }
        | ClientMsg::SetLead { .. }
        | ClientMsg::SetSharing { .. }
        | ClientMsg::RenameBot { .. }
        | ClientMsg::SetBotInstructions { .. }
        | ClientMsg::SetPageStyle { .. }
        | ClientMsg::DeleteBot { .. } => handle_bot_settings(msg, state, &viewer).await,
        ClientMsg::Answer {
            id,
            answer,
            schedule,
        } => match state.hub.answer_with(id, answer, schedule, &viewer) {
            Ok(_) => Vec::new(),
            Err(e) => vec![shown(e)],
        },
        ClientMsg::ListAllowRules { bot } => match state.hub.allow_rules_for(&bot, &viewer) {
            Ok(rules) => vec![ServerMsg::AllowRules { bot, rules }],
            Err(e) => vec![shown(e)],
        },
        ClientMsg::RemoveAllowRule { bot, id } => {
            reply(state.hub.remove_allow_rule(&bot, id, &viewer))
        }
        // Fine-grained control is gone: an app that still sends this
        // changes nothing and hears the empty list.
        ClientMsg::SetFineGrainedSite { site, on } => {
            reply(state.hub.set_fine_grained_site(&site, on, &viewer))
        }
        // Sections are the viewer's own view: anyone oxbot can place.
        ClientMsg::CreateSection { .. }
        | ClientMsg::RenameSection { .. }
        | ClientMsg::DeleteSection { .. }
        | ClientMsg::MoveBot { .. } => handle_sections(msg, state, &viewer),
        ClientMsg::OpenReport { .. }
        | ClientMsg::ListReports { .. }
        | ClientMsg::DeleteReport { .. } => handle_reports(msg, state, client),
        ClientMsg::ListBotNotes { .. }
        | ClientMsg::AddBotNote { .. }
        | ClientMsg::EditBotNote { .. }
        | ClientMsg::RemoveBotNote { .. } => handle_bot_notes(msg, state, client),
        ClientMsg::HomeEvents { .. }
        | ClientMsg::AddEvent { .. }
        | ClientMsg::ChangeEvent { .. }
        | ClientMsg::DeleteEvent { .. }
        | ClientMsg::RestoreEvent { .. }
        | ClientMsg::UndoHomeChange { .. }
        | ClientMsg::DeletedEvents
        | ClientMsg::HomeNotes
        | ClientMsg::ChangeNote { .. }
        | ClientMsg::DeleteNote { .. }
        | ClientMsg::RestoreNote { .. }
        | ClientMsg::HomeMeals { .. }
        | ClientMsg::AddMeal { .. }
        | ClientMsg::ChangeMeal { .. }
        | ClientMsg::RemoveMeal { .. }
        | ClientMsg::Groceries
        | ClientMsg::AddGrocery { .. }
        | ClientMsg::SetGrocery { .. }
        | ClientMsg::RemoveGrocery { .. }
        | ClientMsg::ClearGroceries => handle_home(msg, state, &viewer),
        ClientMsg::OpenNote { id, reveal } => open_note(state, id, reveal, &viewer),
        ClientMsg::ListSchedules { .. }
        | ClientMsg::PauseSchedule { .. }
        | ClientMsg::DeleteSchedule { .. }
        | ClientMsg::E2eAdvanceClock { .. }
        | ClientMsg::SetProfile { .. }
        | ClientMsg::GetProfile
        | ClientMsg::GetMemory { .. }
        | ClientMsg::AddMemory { .. }
        | ClientMsg::RemoveMemory { .. }
        | ClientMsg::GetFamilyMemory
        | ClientMsg::AddFamilyFact { .. }
        | ClientMsg::RemoveFamilyFact { .. } => handle_own(msg, state, &viewer).await,
        other => handle_sign_ins(other, state, &viewer).await,
    }
}

/// The family Home's calendar: everyone in the home sees and changes it
/// (the hub decides who's in the home).
fn handle_home(msg: ClientMsg, state: &AppState, viewer: &Viewer) -> Vec<ServerMsg> {
    let hub = &state.hub;
    let answer = match msg {
        ClientMsg::HomeEvents { from, to } => hub
            .home_events(viewer, &from, &to)
            .map(|events| ServerMsg::HomeEvents { from, to, events }),
        ClientMsg::AddEvent { event } => hub.add_home_event(viewer, *event),
        ClientMsg::ChangeEvent { id, event } => hub.change_home_event(viewer, id, *event),
        ClientMsg::DeleteEvent { id } => hub.delete_home_event(viewer, id),
        ClientMsg::RestoreEvent { id } => hub.restore_home_event(viewer, id),
        ClientMsg::UndoHomeChange { change } => hub.undo_home_change(viewer, change),
        ClientMsg::DeletedEvents => hub
            .deleted_home_events(viewer)
            .map(|events| ServerMsg::DeletedEvents { events }),
        ClientMsg::HomeNotes => hub
            .home_notes(viewer)
            .map(|notes| ServerMsg::HomeNotes { notes }),
        // Everyone showing Records asks again (HomeChanged).
        ClientMsg::ChangeNote { id, note } => match hub.change_home_note(viewer, id, &note) {
            Ok(()) => return Vec::new(),
            Err(e) => Err(e),
        },
        ClientMsg::DeleteNote { id } => match hub.delete_home_note(viewer, id) {
            Ok(()) => return Vec::new(),
            Err(e) => Err(e),
        },
        ClientMsg::RestoreNote { id } => match hub.restore_home_note(viewer, id) {
            Ok(()) => return Vec::new(),
            Err(e) => Err(e),
        },
        ClientMsg::HomeMeals { from, to } => hub
            .home_meals(viewer, &from, &to)
            .map(|meals| ServerMsg::HomeMeals { from, to, meals }),
        ClientMsg::Groceries => hub
            .home_groceries(viewer)
            .map(|items| ServerMsg::Groceries { items }),
        // The rest answer with HomeChanged, to everyone showing the plan.
        ClientMsg::AddMeal { meal } => quiet(hub.add_home_meal(viewer, &meal)),
        ClientMsg::ChangeMeal { id, meal } => quiet(hub.change_home_meal(viewer, id, &meal)),
        ClientMsg::RemoveMeal { id } => quiet(hub.remove_home_meal(viewer, id)),
        ClientMsg::AddGrocery { item } => quiet(hub.add_home_grocery(viewer, &item)),
        ClientMsg::SetGrocery { id, done } => quiet(hub.set_home_grocery(viewer, id, done)),
        ClientMsg::RemoveGrocery { id } => quiet(hub.remove_home_grocery(viewer, id)),
        ClientMsg::ClearGroceries => quiet(hub.clear_home_groceries(viewer)),
        _ => return Vec::new(),
    };
    match answer {
        Ok(msg) => vec![msg],
        Err(e) => vec![shown(e)],
    }
}

/// A change that answers only with [`ServerMsg::HomeChanged`] (to
/// everyone), or its error.
/// A person's memory as the reply, or what went wrong.
fn memory(
    items: Result<Vec<oxbot_protocol::MemoryItem>, oxbot_core::hub::HubError>,
    person: String,
) -> Vec<ServerMsg> {
    match items {
        Ok(items) => vec![ServerMsg::Memory { person, items }],
        Err(e) => reply(Err(e)),
    }
}

/// The family's memory, or why not.
fn family(items: Result<Vec<oxbot_protocol::FamilyFactInfo>, oxbot_core::hub::HubError>) -> Vec<ServerMsg> {
    match items {
        Ok(items) => vec![ServerMsg::FamilyMemory { items }],
        Err(e) => reply(Err(e)),
    }
}

fn quiet(
    done: Result<(), oxbot_core::hub::HubError>,
) -> Result<ServerMsg, oxbot_core::hub::HubError> {
    done.map(|()| ServerMsg::HomeChanged)
}

/// One's own profile, and schedules: lists, pauses and deletes them (the
/// hub decides who may), and in test mode moves the scheduler's clock.
/// Nobody makes a schedule here: only a bot's schedule card does.
async fn handle_own(msg: ClientMsg, state: &AppState, viewer: &Viewer) -> Vec<ServerMsg> {
    match msg {
        ClientMsg::SetProfile { profile } => match state.hub.set_profile(viewer, &profile) {
            Ok(view) => vec![ServerMsg::Profile(view)],
            Err(e) => reply(Err(e)),
        },
        ClientMsg::GetMemory { person } => memory(state.hub.memory_for(viewer, &person), person),
        ClientMsg::AddMemory { person, text } => {
            memory(state.hub.add_memory(viewer, &person, &text), person)
        }
        ClientMsg::RemoveMemory { person, id } => {
            memory(state.hub.remove_memory(viewer, &person, id), person)
        }
        ClientMsg::GetFamilyMemory => family(state.hub.family_memory()),
        ClientMsg::AddFamilyFact { text } => family(state.hub.add_family_fact(viewer, &text)),
        ClientMsg::RemoveFamilyFact { id } => family(state.hub.remove_family_fact(viewer, id)),
        ClientMsg::GetProfile => match state.hub.profile_for(viewer) {
            Ok(Some(view)) => vec![ServerMsg::Profile(view)],
            Ok(None) => Vec::new(),
            Err(e) => reply(Err(e)),
        },
        ClientMsg::ListSchedules { bot } => match state.hub.schedules_for(viewer, bot.as_deref()) {
            Ok(schedules) => vec![ServerMsg::Schedules { bot, schedules }],
            Err(e) => reply(Err(e)),
        },
        ClientMsg::PauseSchedule { id, paused } => {
            reply(state.hub.pause_schedule_as(id, paused, viewer))
        }
        ClientMsg::DeleteSchedule { id } => reply(state.hub.delete_schedule_as(id, viewer)),
        ClientMsg::E2eAdvanceClock { minutes } if state.e2e => {
            reply(state.hub.advance_test_clock(minutes).await)
        }
        ClientMsg::E2eAdvanceClock { .. } => vec![ServerMsg::Error {
            message: "That's only for tests.".to_owned(),
        }],
        _ => Vec::new(),
    }
}

/// Switching a bot's engine and its own daily limit (the hub decides who
/// may). Gives other messages back.
async fn handle_engines(
    msg: ClientMsg,
    state: &AppState,
    viewer: &Viewer,
) -> Result<Vec<ServerMsg>, ClientMsg> {
    Ok(match msg {
        ClientMsg::SetBotDailyLimit {
            bot,
            daily_requests,
        } => reply(
            state
                .hub
                .set_bot_daily_limit(&bot, daily_requests, viewer)
                .await,
        ),
        ClientMsg::SetEngine {
            bot,
            engine,
            model,
            models,
        } => reply(
            state
                .hub
                .set_engine(&bot, from_wire(engine), model, models, viewer)
                .await,
        ),
        other => return handle_net_log(other, state, viewer),
    })
}

/// Settings → Activity: the rows `viewer` may see (the hub decides: the
/// owner all, others their own bots' and devices', kids none). Gives other
/// messages back.
fn handle_net_log(
    msg: ClientMsg,
    state: &AppState,
    viewer: &Viewer,
) -> Result<Vec<ServerMsg>, ClientMsg> {
    let ClientMsg::ListNetLog {
        kind,
        before_ms,
        limit,
    } = msg
    else {
        return Err(msg);
    };
    Ok(
        match state.hub.net_log_for(viewer, kind, before_ms, limit) {
            Ok(log) => vec![log],
            Err(e) => reply(Err(e)),
        },
    )
}

/// Sending messages (with files), the Mac's dictation, and the setup
/// check. Gives other messages back.
async fn handle_messages(
    msg: ClientMsg,
    state: &AppState,
    client: &mut Client,
    out: &mpsc::Sender<ServerMsg>,
) -> Result<Vec<ServerMsg>, ClientMsg> {
    if matches!(msg, ClientMsg::CheckSetup) {
        let report = if client.viewer.home_computer
            || client
                .setup_checked
                .is_none_or(|at| at.elapsed() >= SETUP_CHECK_EVERY)
        {
            client.setup_checked = Some(std::time::Instant::now());
            state.refresh_setup().await
        } else {
            state.setup_report()
        };
        return Ok(vec![
            ServerMsg::Setup(report),
            // Whether the mic shows may have changed.
            ServerMsg::Settings(state.settings_for(&client.viewer)),
        ]);
    }
    let viewer = &client.viewer;
    Ok(match msg {
        ClientMsg::Send {
            bot,
            text,
            files,
            ai_files,
            notes,
            thumbs,
        } => {
            if let Err(e) = state.hub.bot_for(&bot, viewer) {
                return Ok(reply(Err(e)));
            }
            state.hub.set_upload_thumbs(&bot, &thumbs, &ai_files, viewer);
            // Sending may wait for a free turn slot; don't block this connection.
            tokio::spawn(send_as(
                Arc::clone(&state.hub),
                Outgoing {
                    bot,
                    text,
                    files,
                    ai_files,
                    notes,
                },
                viewer.clone(),
                out.clone(),
            ));
            Vec::new()
        }
        ClientMsg::DropUpload { bot, id } => reply(state.hub.drop_upload(&bot, &id, viewer)),
        ClientMsg::OpenFile { bot, seq, id } => open_file(state, &bot, seq, &id, viewer),
        ClientMsg::Dictate { on } => {
            if on {
                state.dictation.start(client.conn, out.clone());
            } else {
                state.dictation.stop(client.conn);
            }
            Vec::new()
        }
        ClientMsg::ListEngines => vec![ServerMsg::Engines(state.engines_for(viewer))],
        ClientMsg::GetBotView { bot } => match state.hub.bot_view(&bot, viewer) {
            Ok(text) => vec![ServerMsg::BotView { bot, text }],
            Err(e) => reply(Err(e)),
        },
        ClientMsg::EditBotView { bot, edit } => match state.hub.edit_bot_view(&bot, &edit, viewer) {
            Ok(text) => vec![ServerMsg::BotView { bot, text }],
            Err(e) => reply(Err(e)),
        },
        ClientMsg::ListReadyBots => vec![ServerMsg::ReadyBots {
            bots: state.hub.ready_bots_for(viewer),
        }],
        ClientMsg::UpdateReadyBot { bot } => match state.hub.update_ready_bot(&bot, viewer).await {
            Ok(()) => vec![ServerMsg::ReadyBots {
                bots: state.hub.ready_bots_for(viewer),
            }],
            Err(e) => reply(Err(e)),
        },
        other => return Err(other),
    })
}

/// Opens, lists and deletes a bot's research reports. A report goes only
/// to someone who may open its bot (as its chat does); nothing of it is
/// read before that's known.
fn handle_reports(msg: ClientMsg, state: &AppState, client: &Client) -> Vec<ServerMsg> {
    let viewer = &client.viewer;
    let hidden = |bot: &str| {
        vec![ServerMsg::Error {
            message: oxbot_core::HubError::UnknownBot(bot.to_owned()).to_string(),
        }]
    };
    let result = match msg {
        ClientMsg::OpenReport {
            bot,
            id,
            utc_offset_min,
        } => {
            if !client.sees(&bot) {
                return hidden(&bot);
            }
            state
                .hub
                .report_for(&bot, &id, viewer, utc_offset_min.unwrap_or(0))
                .map(|view| vec![ServerMsg::Report(view)])
        }
        ClientMsg::ListReports { bot } => {
            if !client.sees(&bot) {
                return hidden(&bot);
            }
            state
                .hub
                .reports_for(&bot, viewer)
                .map(|reports| vec![ServerMsg::Reports { bot, reports }])
        }
        ClientMsg::DeleteReport { bot, id } => state
            .hub
            .delete_report(&bot, &id, viewer)
            .map(|reports| vec![ServerMsg::Reports { bot, reports }]),
        _ => Ok(Vec::new()),
    };
    result.unwrap_or_else(|e| vec![shown(e)])
}

/// A bot's notes: listed for anyone who sees the bot; added, edited and
/// removed by those who manage it (the change then reaches everyone who
/// sees the bot as a [`ServerMsg::BotNotes`]).
fn handle_bot_notes(msg: ClientMsg, state: &AppState, client: &Client) -> Vec<ServerMsg> {
    let viewer = &client.viewer;
    let hub = &state.hub;
    let bot = match &msg {
        ClientMsg::ListBotNotes { bot }
        | ClientMsg::AddBotNote { bot, .. }
        | ClientMsg::EditBotNote { bot, .. }
        | ClientMsg::RemoveBotNote { bot, .. } => bot.clone(),
        _ => return Vec::new(),
    };
    if !client.sees(&bot) {
        return vec![ServerMsg::Error {
            message: oxbot_core::HubError::UnknownBot(bot).to_string(),
        }];
    }
    let result = match msg {
        ClientMsg::ListBotNotes { bot } => hub
            .bot_notes_for(&bot, viewer)
            .map(|notes| vec![ServerMsg::BotNotes { bot, notes }]),
        ClientMsg::AddBotNote { bot, text } => {
            hub.add_bot_note(&bot, &text, viewer).map(|()| Vec::new())
        }
        ClientMsg::EditBotNote { bot, id, text } => hub
            .edit_bot_note(&bot, id, &text, viewer)
            .map(|()| Vec::new()),
        ClientMsg::RemoveBotNote { bot, id } => {
            hub.remove_bot_note(&bot, id, viewer).map(|()| Vec::new())
        }
        _ => Ok(Vec::new()),
    };
    result.unwrap_or_else(|e| vec![shown(e)])
}

/// Sends a bot's history: replayed events ([`ClientMsg::Subscribe`]) or a
/// page ([`ClientMsg::OpenBot`], [`ClientMsg::Older`]). Subscribing and
/// opening also stream the bot's new events from then on. A subscriber that
/// missed more than a page gets the latest page instead of every event (it
/// pages back as it needs to), so catching up costs the same however long
/// it was away.
fn handle_history(msg: ClientMsg, state: &AppState, client: &mut Client) -> Vec<ServerMsg> {
    let viewer = &client.viewer;
    let result = match msg {
        ClientMsg::Subscribe { bot, since } => state
            .hub
            .replay_for(&bot, since, page_size(Some(MAX_PAGE)), viewer)
            .map(|replay| {
                client.visible.insert(bot.clone());
                match replay {
                    Replay::Events(events) => {
                        let last = events.last().map_or(since, |e| e.seq);
                        client.subs.insert(bot, last);
                        events.into_iter().map(ServerMsg::Event).collect()
                    }
                    Replay::Page(page) => {
                        // Live events follow on from the end of the page.
                        client.subs.insert(bot.clone(), page.last_seq);
                        vec![history(bot, page)]
                    }
                }
            }),
        ClientMsg::OpenBot { bot, limit } => state
            .hub
            .history_page_for(&bot, None, page_size(limit), viewer)
            .map(|page| {
                // Live events follow on from the end of the page.
                client.visible.insert(bot.clone());
                client.subs.insert(bot.clone(), page.last_seq);
                vec![history(bot, page)]
            }),
        ClientMsg::Older { bot, before, limit } => state
            .hub
            .history_page_for(&bot, Some(before), page_size(limit), viewer)
            .map(|page| vec![history(bot, page)]),
        _ => Ok(Vec::new()),
    };
    result.unwrap_or_else(|e| vec![shown(e)])
}

/// How many events a page holds: what the client asked, within reason.
fn page_size(limit: Option<u32>) -> usize {
    let n = limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE);
    usize::try_from(n).unwrap_or(usize::MAX)
}

fn history(bot: String, page: oxbot_core::store::HistoryPage) -> ServerMsg {
    ServerMsg::History {
        bot,
        events: page.events,
        first_seq: page.first_seq,
        has_older: page.has_older,
    }
}

/// The home computer's own jobs: pairing and removing devices, the Mac's setup
/// (Home-computer-only ones are checked by the caller). Gives other messages back.
async fn handle_home_computer(
    msg: ClientMsg,
    state: &AppState,
    viewer: &Viewer,
) -> Result<Vec<ServerMsg>, ClientMsg> {
    let error = |e: &dyn std::fmt::Display| {
        vec![ServerMsg::Error {
            message: e.to_string(),
        }]
    };
    Ok(match msg {
        ClientMsg::StartPairing { .. }
        | ClientMsg::CancelPairing
        | ClientMsg::RemoveDevice { .. }
        | ClientMsg::AddDoorNetwork
        | ClientMsg::RemoveDoorNetwork { .. }
        | ClientMsg::SetDoorName { .. } => {
            let Some(door) = &state.door else {
                return Ok(error(&"This oxbot can't connect devices."));
            };
            match handle_door(msg, door).await {
                Ok(reply) => reply,
                Err(e) => error(&format!("{e:#}")),
            }
        }
        ClientMsg::SetAdmin { name, on } => match state.hub.set_household_admin(&name, on) {
            Ok(()) => Vec::new(),
            Err(e) => vec![shown(e)],
        },
        ClientMsg::SetKid { name, on } => match state.hub.set_household_kid(&name, on) {
            Ok(()) => Vec::new(),
            Err(e) => vec![shown(e)],
        },
        ClientMsg::AddPerson { name } => match state.hub.add_household_person(&name) {
            Ok(()) => Vec::new(),
            Err(e) => vec![shown(e)],
        },
        ClientMsg::RenamePerson { name, to } => {
            match state.hub.rename_household_person(&name, &to) {
                Ok(()) => Vec::new(),
                Err(e) => vec![shown(e)],
            }
        }
        ClientMsg::RemovePerson { name } => {
            // Their devices first, through the door, so their connections close.
            if let Some(door) = &state.door {
                let theirs = state.hub.devices().unwrap_or_default();
                for g in theirs.iter().filter(|g| g.person == name.trim()) {
                    if let Err(e) = door.remove(&g.id).await {
                        tracing::warn!(err = %format!("{e:#}"), "couldn't unpair a device");
                    }
                }
            }
            match state.hub.remove_household_person(&name) {
                Ok(_) => Vec::new(),
                Err(e) => vec![shown(e)],
            }
        }
        ClientMsg::SetLaunchAtLogin { on } => {
            let Some(app) = &state.app else {
                return Ok(error(&"Launch at login is only in the oxbot app."));
            };
            match app.set_launch_at_login(on) {
                Ok(()) => vec![ServerMsg::Settings(state.settings_for(viewer))],
                Err(e) => error(&e),
            }
        }
        ClientMsg::CheckForUpdate => update_request(state, viewer, false),
        ClientMsg::InstallUpdate => update_request(state, viewer, true),
        // Every open calendar changes: everyone gets their settings again.
        ClientMsg::SetWeekStart { day } => match state.hub.set_week_start(day) {
            Ok(()) => {
                state.hub.announce(ServerMsg::Settings(state.settings()));
                Vec::new()
            }
            Err(e) => vec![shown(e)],
        },
        ClientMsg::SetHomeCountry { country } => match state.hub.set_home_country(&country) {
            Ok(()) => {
                state.hub.announce(ServerMsg::Settings(state.settings()));
                Vec::new()
            }
            Err(e) => vec![shown(e)],
        },
        ClientMsg::SetHomeArea { area } => match state.hub.set_home_area(&area) {
            Ok(()) => vec![ServerMsg::Settings(state.settings_for(viewer))],
            Err(e) => vec![shown(e)],
        },
        ClientMsg::SetUsageAlerts { on } => match state.hub.set_usage_alerts(on) {
            Ok(()) => vec![ServerMsg::Settings(state.settings_for(viewer))],
            Err(e) => vec![shown(e)],
        },
        ClientMsg::SetFreshAfter { hours } => match state.hub.set_fresh_after_hours(hours) {
            Ok(()) => vec![ServerMsg::Settings(state.settings_for(viewer))],
            Err(e) => vec![shown(e)],
        },
        ClientMsg::SetTaskPlans { on } => match state.hub.set_task_plans(on) {
            Ok(()) => vec![ServerMsg::Settings(state.settings_for(viewer))],
            Err(e) => vec![shown(e)],
        },
        ClientMsg::SetKeepAwake { on } => {
            let Some(awake) = &state.awake else {
                return Ok(error(
                    &"Keeping the Mac awake is only in the oxbot app on a Mac.",
                ));
            };
            match state.hub.set_keep_awake(on) {
                Ok(()) => {
                    awake.set(on);
                    vec![ServerMsg::Settings(state.settings_for(viewer))]
                }
                Err(e) => vec![shown(e)],
            }
        }
        ClientMsg::OpenRouterSignIn
        | ClientMsg::OpenRouterSignOut
        | ClientMsg::RefreshModels
        | ClientMsg::RefreshUsage
        | ClientMsg::SetEnginePrefs { .. } => handle_openrouter(msg, state).await,
        ClientMsg::FindCodex { path } => match state.hub.find_codex(&path).await {
            Ok(()) => {
                state.openrouter_changed();
                Vec::new()
            }
            Err(e) => vec![shown(e)],
        },
        other => return Err(other),
    })
}

/// The household's `OpenRouter` account: sign in and out, the model list,
/// the settings. The home computer only (checked by the caller).
async fn handle_openrouter(msg: ClientMsg, state: &AppState) -> Vec<ServerMsg> {
    let error = |e: &dyn std::fmt::Display| {
        vec![ServerMsg::Error {
            message: e.to_string(),
        }]
    };
    let account = state.openrouter.clone();
    match msg {
        ClientMsg::OpenRouterSignIn => {
            let Some(account) = account else {
                return error(&"OpenRouter isn't available in this oxbot.");
            };
            match account.start_sign_in(state.port) {
                Ok(url) => vec![ServerMsg::OpenRouterAuth { url }],
                Err(e) => error(&e),
            }
        }
        ClientMsg::OpenRouterSignOut => {
            let Some(account) = account else {
                return Vec::new();
            };
            if account.key_cell().renews() {
                return error(&"This home's AI comes with its plan: there's nothing to sign out of.");
            }
            let done = account.sign_out().await;
            // Codex bots reach OpenRouter on this key.
            state.hub.stop_engine_sessions(EngineKind::Codex).await;
            state.openrouter_changed();
            match done {
                Ok(()) => vec![ServerMsg::Notice {
                    message: format!(
                        "Signed out of OpenRouter. To revoke the key itself, delete \"oxbot on {}\" at openrouter.ai/keys.",
                        state.server_name
                    ),
                    owner: None,
                    owner_id: None,
                }],
                Err(e) => error(&e),
            }
        }
        ClientMsg::RefreshUsage => {
            let state = state.clone();
            tokio::spawn(async move { state.refresh_usage().await });
            Vec::new()
        }
        ClientMsg::RefreshModels => {
            // Reading the list can take a while: don't hold the connection.
            let state = state.clone();
            tokio::spawn(async move {
                if let Err(why) = state.refresh_models().await {
                    tracing::warn!(why, "model list not refreshed");
                }
            });
            Vec::new()
        }
        ClientMsg::SetEnginePrefs { prefs } => match state.hub.set_engine_prefs(prefs) {
            Ok(_) => {
                state.openrouter_changed();
                Vec::new()
            }
            Err(e) => vec![shown(e)],
        },
        _ => Vec::new(),
    }
}

/// A model as listed in Settings → Engines.
fn model_row(m: &oxbot_llm::ModelInfo) -> ModelRow {
    ModelRow {
        id: m.id.clone(),
        name: m.name.clone(),
        context_length: m.context_length,
        usd_per_mtok_in: m.prompt_usd_per_token * 1e6,
        usd_per_mtok_out: m.completion_usd_per_token * 1e6,
    }
}

/// The door's jobs: pairing, removing devices, and which networks phones may
/// use.
async fn handle_door(msg: ClientMsg, door: &crate::door::Door) -> anyhow::Result<Vec<ServerMsg>> {
    Ok(match msg {
        ClientMsg::StartPairing { person } => {
            vec![ServerMsg::Pairing(door.start_pairing(&person).await?)]
        }
        ClientMsg::CancelPairing => {
            door.cancel_pairing().await;
            vec![ServerMsg::PairingClosed]
        }
        ClientMsg::RemoveDevice { id } => {
            door.remove(&id).await?;
            Vec::new()
        }
        ClientMsg::AddDoorNetwork => vec![ServerMsg::Door(door.add_network().await?)],
        ClientMsg::RemoveDoorNetwork { id } => {
            vec![ServerMsg::Door(door.remove_network(&id).await?)]
        }
        ClientMsg::SetDoorName { name } => vec![ServerMsg::Door(door.set_name(&name).await?)],
        _ => Vec::new(),
    })
}

/// What needs the home computer itself: its own microphone and screen,
/// starting at login, where Codex is on it, and signing in to `OpenRouter`
/// (in its browser).
fn home_computer_only(msg: &ClientMsg) -> bool {
    matches!(
        msg,
        ClientMsg::SetLaunchAtLogin { .. }
            | ClientMsg::OpenRouterSignIn
            | ClientMsg::FindCodex { .. }
            | ClientMsg::Dictate { .. }
            | ClientMsg::OpenFile { .. }
            | ClientMsg::OpenNote { .. }
    )
}

/// What the home computer and the home's administrators (on any device)
/// may do: the people and their devices, the networks phones use, the
/// home's settings, updates, and the AI account's settings.
fn admin_only(msg: &ClientMsg) -> bool {
    home_computer_only(msg)
        || matches!(
            msg,
            ClientMsg::StartPairing { .. }
            | ClientMsg::CancelPairing
            | ClientMsg::RemoveDevice { .. }
            | ClientMsg::AddDoorNetwork
            | ClientMsg::RemoveDoorNetwork { .. }
            | ClientMsg::SetDoorName { .. }
            // Who's in the household.
            | ClientMsg::AddPerson { .. }
            | ClientMsg::RenamePerson { .. }
            | ClientMsg::RemovePerson { .. }
            | ClientMsg::SetAdmin { .. }
            | ClientMsg::SetKid { .. }
            | ClientMsg::SetUsageAlerts { .. }
            | ClientMsg::SetFreshAfter { .. }
            | ClientMsg::SetTaskPlans { .. }
            | ClientMsg::SetHomeArea { .. }
            | ClientMsg::SetWeekStart { .. }
            | ClientMsg::SetHomeCountry { .. }
            // The Mac's own sleep.
            | ClientMsg::SetKeepAwake { .. }
            // The app's own updates.
            | ClientMsg::CheckForUpdate
            | ClientMsg::InstallUpdate
            // The household's OpenRouter account and settings.
            | ClientMsg::OpenRouterSignOut
            | ClientMsg::RefreshModels
            | ClientMsg::RefreshUsage
            | ClientMsg::SetEnginePrefs { .. }
            // Fine-grained control (gone; older apps still send it).
            | ClientMsg::SetFineGrainedSite { .. }
        )
}

/// How `/usr/bin/open` shows a file sent in a chat (`kind`, saved at
/// `path`), so it never runs as a program, a script or a page: text in the
/// text editor (`-t`, whatever its name says); a picture, PDF, document,
/// spreadsheet, slides or video whose name ends as its kind's do, in the
/// app macOS picks; anything else only shown in Finder (`-R`).
fn open_how(kind: oxbot_protocol::AttachmentKind, path: &std::path::Path) -> Option<&'static str> {
    use oxbot_protocol::AttachmentKind as Kind;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let known: &[&str] = match kind {
        Kind::Text => return Some("-t"),
        Kind::Image => &[
            "png", "jpg", "jpeg", "gif", "webp", "heic", "heif", "avif", "tif", "tiff", "bmp",
        ],
        Kind::Pdf => &["pdf"],
        Kind::Document => &["docx", "doc", "rtf", "odt"],
        Kind::Sheet => &["xlsx", "xls", "ods"],
        Kind::Slides => &["pptx", "ppt"],
        Kind::Video => &["mov", "mp4", "m4v"],
    };
    if known.contains(&ext.as_str()) {
        None
    } else {
        Some("-R")
    }
}

/// Opens a file sent in a chat on this Mac's screen, in the app macOS
/// picks for it. Found from the stored message, never from a path the
/// page sends.
fn open_file(state: &AppState, bot: &str, seq: u64, id: &str, viewer: &Viewer) -> Vec<ServerMsg> {
    match state.hub.attachment_file(bot, seq, id, viewer) {
        Ok((file, path)) => {
            // Tests never open windows on the Mac they run on.
            if !state.e2e {
                let how = open_how(file.kind, &path);
                tokio::spawn(async move {
                    let status = tokio::process::Command::new("/usr/bin/open")
                        .args(how)
                        .arg("--")
                        .arg(&path)
                        .stdin(std::process::Stdio::null())
                        .status()
                        .await;
                    if !status.as_ref().is_ok_and(std::process::ExitStatus::success) {
                        tracing::warn!(?status, "couldn't open a file sent in a chat");
                    }
                });
            }
            vec![ServerMsg::Notice {
                message: format!("Opening {} on the home computer.", file.name),
                owner: None,
                owner_id: None,
            }]
        }
        Err(e) => vec![shown(e)],
    }
}

/// Opens a Records file on this Mac's screen (as [`open_file`]), or
/// shows it in Finder.
fn open_note(state: &AppState, id: i64, reveal: bool, viewer: &Viewer) -> Vec<ServerMsg> {
    match state.hub.note_file(viewer, id) {
        Ok((note, path)) => {
            if !state.e2e {
                let how = if reveal {
                    Some("-R")
                } else {
                    let kind = serde_json::from_value(serde_json::Value::String(note.kind.clone()))
                        .unwrap_or(oxbot_protocol::AttachmentKind::Document);
                    open_how(kind, &path)
                };
                tokio::spawn(async move {
                    let status = tokio::process::Command::new("/usr/bin/open")
                        .args(how)
                        .arg("--")
                        .arg(&path)
                        .stdin(std::process::Stdio::null())
                        .status()
                        .await;
                    if !status.as_ref().is_ok_and(std::process::ExitStatus::success) {
                        tracing::warn!(?status, "couldn't open a Records file");
                    }
                });
            }
            vec![ServerMsg::Notice {
                message: format!(
                    "{} {} on the home computer.",
                    if reveal { "Showing" } else { "Opening" },
                    note.fields.title
                ),
                owner: None,
                owner_id: None,
            }]
        }
        Err(e) => vec![shown(e)],
    }
}

/// The New bot form: makes a bot for the client on `engine` (Codex if
/// `None`), once that engine can run (checked before anything is made), and
/// starts it if it was given a description.
async fn create_bot(
    state: &AppState,
    client: &mut Client,
    out_tx: &mpsc::Sender<ServerMsg>,
    msg: ClientMsg,
) -> Vec<ServerMsg> {
    let ClientMsg::CreateBot {
        name,
        instructions,
        private,
        engine,
        models,
        view,
        ready,
    } = msg
    else {
        return Vec::new();
    };
    // From Explore: the ready-made bot's own instructions stay in the
    // catalog; the bot keeps only what the family added (an older app sends
    // the catalog's text, which isn't theirs).
    let template = ready
        .as_deref()
        .and_then(|key| state.hub.ready_bots().into_iter().find(|r| r.key == key));
    let template_name = template.as_ref().map(|r| r.name.clone());
    let builtin = template.map(|r| r.instructions);
    let instructions = match &builtin {
        Some(b) if b.trim() == instructions.trim() => String::new(),
        _ => instructions,
    };
    let (name, instructions) = (name.as_str(), instructions.as_str());
    let viewer = client.viewer.clone();
    let error = |e: &dyn std::fmt::Display| {
        vec![ServerMsg::Error {
            message: e.to_string(),
        }]
    };
    // A list that can't be kept stops it before anything is made.
    let mut models = match oxbot_core::hub::checked_models(models) {
        Ok(models) => models,
        Err(e) => return vec![shown(e)],
    };
    // No list given: one picked from what the bot is for (Auto if nothing
    // fits).
    if models.is_empty()
        && let Some((catalog, _)) = state.catalog()
    {
        let what = builtin.as_deref().unwrap_or(instructions);
        models = oxbot_core::model_lists::models_for_new_bot(&catalog, name, what);
    }
    let wanted = engine.map(from_wire);
    if let Some(kind) = wanted
        && let Err(why) = state.hub.engine_ready(kind)
    {
        return error(&why);
    }
    let info = match state
        .hub
        .create_bot_as(name, instructions, Some(&viewer), private)
        .await
    {
        Ok(info) => info,
        Err(e) => return vec![shown(e)],
    };
    client.visible.insert(info.id.clone());
    let mut out = Vec::new();
    if let Some(wanted) = wanted.filter(|w| *w != from_wire(info.engine))
        && let Err(e) = state
            .hub
            .set_engine(&info.id, wanted, None, None, &viewer)
            .await
    {
        out.push(ServerMsg::Error {
            message: format!("Made {}, but couldn't switch its AI model: {e}", info.name),
        });
    }
    if let Some(view) = view.as_deref()
        && let Err(e) = state.hub.set_bot_view(&info.id, view, &viewer).await
    {
        out.push(ServerMsg::Error {
            message: format!("Made {}, but couldn't give it its {view} page: {e}", info.name),
        });
    }
    if let Some(key) = ready.as_deref()
        && let Ok(id) = oxbot_core::BotId::new(info.id.clone())
        && let Err(e) = state.hub.set_ready_origin(&id, key)
    {
        tracing::warn!(bot = %info.id, %e, "couldn't note which ready-made bot it came from");
    }
    if !models.is_empty()
        && let Err(e) = state.hub.set_bot_models(&info.id, models, &viewer).await
    {
        out.push(ServerMsg::Error {
            message: format!("Made {}, but couldn't give it its models: {e}", info.name),
        });
    }
    let info = match state.hub.bots().await {
        Ok(list) => list.into_iter().find(|b| b.id == info.id).unwrap_or(info),
        Err(_) => info,
    };
    // A bot made with a description starts right away, as its maker. One
    // from a template first says what it thinks it's for (from the name it
    // was given) and asks, before doing anything.
    if !instructions.trim().is_empty() || builtin.is_some() {
        let text = match &template_name {
            Some(t) => first_from_template(t, &info.name),
            None => FIRST_TASK.to_owned(),
        };
        // Not shown in the chat: the bot's reply is the first message there.
        let (hub, bot, from, out) = (Arc::clone(&state.hub), info.id.clone(), viewer.clone(), out_tx.clone());
        tokio::spawn(async move {
            if let Err(e) = hub.send_unseen(&bot, &text, &from).await {
                let _ = out.send(ServerMsg::Error { message: e.to_string() }).await;
            }
        });
    }
    out.splice(
        0..0,
        viewer
            .redact(vec![info])
            .into_iter()
            .map(ServerMsg::BotCreated),
    );
    out
}

/// The first message a new bot gets from its maker, so it starts working
/// instead of waiting to be asked.
/// The first message to a bot just added from a template: the name the
/// family gave it says what they want (a "Goa Trip Planner" from the Trip
/// Planner template plans Goa), so it says what it understood and asks
/// before working, instead of doing a job it guessed (Dec 12: a Goa bot
/// planned the family's Japan trip from their notes).
fn first_from_template(template: &str, name: &str) -> String {
    format!(
        "You were just added from the \"{template}\" template and named \"{name}\". Don't start the work yet. \
         First, in one or two lines, say what you think you're here for, judging by your name: the name is what \
         this family wants (a \"Goa Trip Planner\" plans a trip to Goa, not another trip in your notes). Then ask \
         what you need to know before you start, all in one message, short and numbered, suggesting an answer \
         where you can guess one from your name or what you know about the family. Don't browse, fill your page \
         or set a schedule until they've answered."
    )
}

const FIRST_TASK: &str = "Get started: do your job once now if you can. If you need something \
from me first, ask. If it should repeat (like every morning), offer a schedule.";

/// A message on its way: to `bot`, `text` with the uploaded `files`, of
/// which the AI may read `ai_files`.
struct Outgoing {
    bot: String,
    text: String,
    files: Vec<String>,
    ai_files: Vec<String>,
    /// Records: what the person said about each file.
    notes: Vec<oxbot_protocol::NoteUpload>,
}

/// Sends a message from `from`, reporting a failure to the client.
async fn send_as(hub: Arc<Hub>, msg: Outgoing, from: Viewer, out: mpsc::Sender<ServerMsg>) {
    if let Err(e) = hub
        .send_with_notes(
            &msg.bot,
            &msg.text,
            &msg.files,
            &msg.ai_files,
            &msg.notes,
            &from,
        )
        .await
    {
        let _ = out
            .send(ServerMsg::Error {
                message: e.to_string(),
            })
            .await;
    }
}

/// Handles sign-in cards and the sign-in lists. A card for a bot the
/// viewer can't see is ignored; "mine" means the viewer's own browser
/// (the owner only: the hub refuses anyone else; never home's, even for
/// someone oxbot can't place), else the home one.
async fn handle_sign_ins(msg: ClientMsg, state: &AppState, viewer: &Viewer) -> Vec<ServerMsg> {
    let viewer = &*state.hub.resolve(viewer);
    // Only the owner has a browser of their own: the hub refuses anyone else.
    let owner = |mine: bool| -> Result<BrowserOwner, oxbot_core::HubError> {
        if mine {
            state.hub.own_browser_of(viewer)
        } else {
            Ok(BrowserOwner::Home)
        }
    };
    // The home browser holds everyone's shared sign-ins: only the home computer
    // changes it or opens its sites. Anyone may use their own.
    let home_only_home_computer = |mine: bool| {
        (!mine && !viewer.home_computer).then(|| ServerMsg::Error {
            message: "The websites everyone's bots are signed in to can only be changed on the home computer.".to_owned(),
        })
    };
    // Signing the home out of a site only takes access away: an
    // administrator may do it from any device (a cloud home has no home
    // computer; its families clear sign-ins from their phones).
    let sign_out_refused = |mine: bool| {
        (!mine && !viewer.home_computer && !viewer.admin).then(|| ServerMsg::Error {
            message: "Only an administrator can sign the home out of websites.".to_owned(),
        })
    };
    match msg {
        ClientMsg::SignOutAll { mine } | ClientMsg::SignOutSite { mine, .. }
            if sign_out_refused(mine).is_some() =>
        {
            sign_out_refused(mine).into_iter().collect()
        }
        ClientMsg::OpenSite { mine, .. } if home_only_home_computer(mine).is_some() => {
            home_only_home_computer(mine).into_iter().collect()
        }
        ClientMsg::OpenSignIn { id } if state.hub.sign_in_visible(id, viewer) => {
            reply(state.hub.open_sign_in(id).await)
        }
        ClientMsg::SignInFrame { id, full } if state.hub.sign_in_visible(id, viewer) => {
            match state.hub.sign_in_frame(id, full).await {
                Ok(frame) => vec![frame],
                Err(e) => reply(Err(e)),
            }
        }
        // The page didn't take it (a pop-up over the button, the box gone):
        // a plain note, never the browser's own words in red. The card's
        // next picture shows where the page is.
        ClientMsg::SignInInput { id, input } if state.hub.sign_in_visible(id, viewer) => {
            match state.hub.sign_in_input(id, input).await {
                Err(oxbot_core::HubError::Browser(e)) => {
                    tracing::warn!(%e, "the app showed an error (a sign-in step didn't work on the page)");
                    vec![ServerMsg::Notice {
                        message: "The page didn't take that; the oxbot team has been alerted. Check the picture: if something covers it, tap it there."
                            .to_owned(),
                        owner: None,
                        owner_id: None,
                    }]
                }
                other => reply(other),
            }
        }
        ClientMsg::SignInDone { id } if state.hub.sign_in_visible(id, viewer) => {
            state.hub.resolve_sign_in(id, true);
            Vec::new()
        }
        ClientMsg::CancelSignIn { id } if state.hub.sign_in_visible(id, viewer) => {
            state.hub.resolve_sign_in(id, false);
            Vec::new()
        }
        ClientMsg::SignOutAll { mine } => match owner(mine) {
            Ok(owner) => reply(state.hub.sign_out_all(owner).await),
            Err(e) => reply(Err(e)),
        },
        ClientMsg::OpenSite { site, mine } => match owner(mine) {
            Ok(owner) => reply(state.hub.open_site(&site, owner).await),
            Err(e) => reply(Err(e)),
        },
        ClientMsg::AddSignIn { url } => match home_only_home_computer(false) {
            Some(refused) => vec![refused],
            None => reply(state.hub.add_sign_in(&url, BrowserOwner::Home).await),
        },
        // Their own sign-in, into the home browser: the hub checks it's
        // theirs and that they aren't a kid.
        ClientMsg::ShareSite { site } => reply(state.hub.share_site(&site, viewer).await),
        ClientMsg::SignOutSite { site, mine } => match owner(mine) {
            Ok(owner) => reply(state.hub.sign_out_site(&site, owner).await),
            Err(e) => reply(Err(e)),
        },
        _ => Vec::new(),
    }
}

/// Nothing to send back if it worked, else the error.
fn reply(result: Result<(), oxbot_core::HubError>) -> Vec<ServerMsg> {
    match result {
        Ok(()) => Vec::new(),
        Err(e) => vec![shown(e)],
    }
}

/// What the app's banner knows a gone bot by (ui-src `state/ui.ts`).
const BOT_GONE: &str = "That bot was deleted, or isn't shared with you any more.";

/// What the app shows for a hub error. One the person can act on ("Only an
/// administrator can do that") says so; a fault (the browser, the database,
/// a bot's engine) shows only that something went wrong and the team knows:
/// its own words go to the log, which the cloud alerts on.
fn shown(e: oxbot_core::HubError) -> ServerMsg {
    // A bot that's gone (deleted, or no longer shared): the app's banner
    // says so (it knows these words), never a red pop-up.
    if matches!(e, oxbot_core::HubError::UnknownBot(_)) {
        return ServerMsg::Notice {
            message: BOT_GONE.to_owned(),
            owner: None,
            owner_id: None,
        };
    }
    let message = e.shown();
    if e.is_fault() {
        tracing::warn!(%message, "the app showed an error");
    }
    ServerMsg::Error { message }
}

/// What only the hub can decide for one viewer, just before sending: on a
/// card, whether they're offered "Always allow"; a bot's rules go only to
/// those who may manage it.
fn for_viewer(msg: ServerMsg, state: &AppState, viewer: &Viewer) -> Option<ServerMsg> {
    match msg {
        ServerMsg::ApprovalNeeded(mut a) => {
            a.always = state.hub.can_always(&a, viewer);
            Some(ServerMsg::ApprovalNeeded(a))
        }
        ServerMsg::AllowRules { ref bot, .. } => state.hub.may_manage(bot, viewer).then_some(msg),
        // Settings and the engines view are made for each viewer: one sent
        // to everyone is a cue to send them their own.
        ServerMsg::Settings(_) => Some(ServerMsg::Settings(state.settings_for(viewer))),
        ServerMsg::Engines(_) => Some(ServerMsg::Engines(state.engines_for(viewer))),
        // Which are added depends on who's looking.
        ServerMsg::ReadyBots { .. } => Some(ServerMsg::ReadyBots {
            bots: state.hub.ready_bots_for(viewer),
        }),
        other => Some(other),
    }
}

/// Passes a live update on if this client may see it: never anything about
/// a bot hidden from them, nor another person's sign-ins. Events and reply
/// pieces go only to clients subscribed to that bot (and not twice).
#[allow(clippy::too_many_lines, reason = "one arm per kind of update")]
fn forward(msg: ServerMsg, client: &mut Client) -> Option<ServerMsg> {
    match msg {
        ServerMsg::Event(e) => {
            let last = client.subs.get_mut(&e.bot)?;
            if e.seq <= *last {
                return None;
            }
            *last = e.seq;
            Some(ServerMsg::Event(e))
        }
        ServerMsg::Delta { ref bot, .. } => client.subs.contains_key(bot).then_some(msg),
        // A live page picture: only to a connection with that chat on screen.
        ServerMsg::Peek { ref bot, .. } => {
            (client.watching.as_deref() == Some(bot.as_str()) && client.sees(bot)).then_some(msg)
        }
        // A bot's rules also go only to those who may manage it: see
        // [`for_viewer`].
        ServerMsg::AllowRules { ref bot, .. } if client.sees(bot) => Some(msg),
        // A change the Calendar bot made goes to everyone who sees it, so
        // the calendar shows it with Undo.
        ServerMsg::HomeSaved { bot: Some(ref b), .. } if client.sees(b) => Some(msg),
        // A schedule list (or Settings → Activity) is a direct answer, made
        // for its viewer: never passed on to anyone else.
        ServerMsg::AllowRules { .. }
        | ServerMsg::Schedules { .. }
        | ServerMsg::HomeEvents { .. }
        | ServerMsg::HomeNotes { .. }
        | ServerMsg::HomeMeals { .. }
        | ServerMsg::Groceries { .. }
        | ServerMsg::DeletedEvents { .. }
        | ServerMsg::HomeSaved { .. }
        | ServerMsg::Profile(_)
        | ServerMsg::Memory { .. }
        | ServerMsg::NetLog { .. } => None,
        ServerMsg::Report(ref r) => client.sees(&r.bot).then_some(msg),
        // A page change, or a task plan, goes to everyone who sees its bot.
        ServerMsg::BotViewChanged { ref bot } | ServerMsg::TaskChanged { ref bot, .. } => {
            client.sees(bot).then_some(msg)
        }
        ServerMsg::Bots { bots } => {
            client.see(&bots);
            Some(ServerMsg::Bots {
                bots: client.viewer.redact(bots),
            })
        }
        ServerMsg::BotCreated(ref b) if !client.sees(&b.id) => None,
        // History and report lists are direct answers, listed so one never
        // reaches a client that doesn't see its bot.
        ServerMsg::History { ref bot, .. }
        | ServerMsg::Meter { ref bot, .. }
        | ServerMsg::Activity { ref bot, .. }
        | ServerMsg::Browser { ref bot, .. }
        | ServerMsg::Reports { ref bot, .. }
        | ServerMsg::BotNotes { ref bot, .. } => client.sees(bot).then_some(msg),
        // A card goes to the person whose request raised it, and the home computer.
        ServerMsg::ApprovalNeeded(ref a) => {
            (client.sees(&a.bot) && answers(a, &client.viewer)).then_some(msg)
        }
        // A person's own browser is signed in by them alone (a bot shared
        // with picked people acts with its maker's sign-ins).
        ServerMsg::SignInNeeded(ref r) => {
            (client.sees(&r.bot) && signs_in(r, &client.viewer)).then_some(msg)
        }
        // A person's own sign-ins go to them alone, by id.
        ServerMsg::Sites {
            ref owner,
            ref owner_id,
            ..
        } => (owner.is_none()
            || client
                .viewer
                .is_person(owner_id.as_deref(), owner.as_deref()))
        .then_some(msg),
        // A person's sections are their own view: only their connections
        // get them, by id. Not the home computer: it manages bots, not people's views.
        ServerMsg::Sections { ref owner_id, .. } => client
            .viewer
            .is_person(owner_id.as_deref(), None)
            .then_some(msg),
        // The log names every bot, site and person; pairing is the home computer's
        // job: the home computer's only.
        // Dictation and sign-in pictures go straight to the connection that
        // asked; if they were ever broadcast, only the home computer sees
        // them.
        ServerMsg::Log(_)
        | ServerMsg::OpenRouterAuth { .. }
        | ServerMsg::Dictation { .. }
        | ServerMsg::SignInFrame { .. }
        => client.viewer.home_computer.then_some(msg),
        // Pairing: the home computer's and the administrators'. Everyone
        // else learns only who has a phone.
        ServerMsg::Pairing(_)
        | ServerMsg::PairingClosed
        | ServerMsg::Door(_) => client.viewer.sees_all().then_some(msg),
        ServerMsg::Devices { devices } => Some(ServerMsg::Devices {
            devices: devices_for(&client.viewer, devices),
        }),
        // Comparisons of engines and models: the owner's alone. Practice
        // runs are never a chat's events.
        ServerMsg::Ratings { .. }
        | ServerMsg::CaseDraft(_)
        | ServerMsg::TestCases { .. }
        | ServerMsg::BatchEstimate(_)
        | ServerMsg::BatchProgress { .. }
        | ServerMsg::TrialRun(_)
        | ServerMsg::TrialEvent { .. }
        | ServerMsg::Runs { .. }
        | ServerMsg::RunDetail { .. }
        | ServerMsg::Scoreboard { .. }
        | ServerMsg::ComparePrefs(_) => client.owner.then_some(msg),
        ServerMsg::Notice {
            ref owner,
            ref owner_id,
            ..
        } => (owner.is_none()
            || client.viewer.home_computer
            || client
                .viewer
                .is_person(owner_id.as_deref(), owner.as_deref()))
        .then_some(msg),
        // A scheduled run's line goes to its person's own connections
        // alone, by id (not the home computer's: it isn't theirs), for a bot they see.
        ServerMsg::Notify {
            ref bot,
            ref person_id,
            ..
        } => (client.sees(bot) && client.viewer.is_person(Some(person_id), None)).then_some(msg),
        // Nothing about any one bot or person. Every variant is listed, so a
        // new one has to decide who gets it.
        ServerMsg::Hello(_)
        | ServerMsg::Settings(_)
        | ServerMsg::BotCreated(_)
        | ServerMsg::ApprovalResolved { .. }
        | ServerMsg::SignInResolved { .. }
        // Only cues to ask again; they say nothing about which.
        | ServerMsg::SchedulesChanged
        | ServerMsg::HomeChanged
        | ServerMsg::ProfilesChanged
        | ServerMsg::Setup(_)
        | ServerMsg::People { .. }
        // Which websites have fine-grained control: always none now.
        | ServerMsg::FineGrainedSites { .. }
        // The household's limits: an alert names at most a bot, by the
        // name everyone sees in the list.
        | ServerMsg::UsageAlert(_)
        // Made for each viewer in [`for_viewer`].
        | ServerMsg::Engines(_)
        // The same for everyone.
        | ServerMsg::ReadyBots { .. }
        // Only ever an answer to the client that asked.
        | ServerMsg::BotView { .. }
        // Everyone in the home sees the family's memory.
        | ServerMsg::FamilyMemory { .. }
        | ServerMsg::Error { .. } => Some(msg),
    }
}

/// After a change to the household: if this client became (or stopped
/// being) an administrator, what they see changes, and they're told.
fn refresh_admin(state: &AppState, client: &mut Client) -> Vec<ServerMsg> {
    let fresh = state.hub.resolve(&client.viewer).into_owned();
    if fresh.admin == client.viewer.admin {
        return Vec::new();
    }
    client.viewer = fresh;
    client.visible = state.hub.visible_ids(&client.viewer);
    let mut out = vec![ServerMsg::Settings(state.settings_for(&client.viewer))];
    if let Some(door) = state.door.as_ref() {
        out.push(ServerMsg::Devices {
            devices: devices_for(&client.viewer, door.devices()),
        });
        if client.viewer.sees_all() {
            out.push(ServerMsg::Door(door.state()));
        }
    }
    out
}

/// The devices list as `viewer` gets it: all of it for the home computer
/// and administrators; for anyone else only who has a phone, one entry per
/// person with nothing about the phone itself.
fn devices_for(
    viewer: &Viewer,
    devices: Vec<oxbot_protocol::DeviceInfo>,
) -> Vec<oxbot_protocol::DeviceInfo> {
    if viewer.sees_all() {
        return devices;
    }
    let mut people: Vec<String> = devices.into_iter().map(|d| d.person).collect();
    people.sort();
    people.dedup();
    people
        .into_iter()
        .map(|person| oxbot_protocol::DeviceInfo {
            id: String::new(),
            person,
            name: String::new(),
            paired_ms: 0,
            last_seen_ms: 0,
            online: false,
        })
        .collect()
}

async fn send<S>(sink: &mut S, msg: &ServerMsg) -> Result<(), S::Error>
where
    S: SinkExt<Message> + Unpin,
{
    // Our own types always serialize.
    let text = serde_json::to_string(msg).unwrap_or_default();
    sink.send(Message::Text(text.into())).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxbot_protocol::{BotEvent, EventKind};

    #[test]
    fn a_bot_from_a_template_asks_what_its_name_means_before_working() {
        let text = super::first_from_template("Trip Planner", "Goa Trip Planner");
        assert!(text.contains("\"Trip Planner\" template") && text.contains("named \"Goa Trip Planner\""), "{text}");
        assert!(text.contains("Don't start the work yet") && text.contains("numbered"), "{text}");
        assert!(!text.contains("do your job once now"), "{text}");
    }

    #[test]
    fn a_sent_file_opens_as_a_document_or_only_shows_in_finder() {
        use oxbot_protocol::AttachmentKind as Kind;
        let p = std::path::Path::new;
        assert_eq!(open_how(Kind::Pdf, p("/w/inbox/d/1-bill.pdf")), None);
        assert_eq!(open_how(Kind::Image, p("/w/inbox/d/1-photo.JPG")), None);
        assert_eq!(open_how(Kind::Document, p("/w/inbox/d/1-memo.docx")), None);
        assert_eq!(
            open_how(Kind::Text, p("/w/inbox/d/1-run.command")),
            Some("-t")
        );
        // Anything else is only shown: never run.
        for (kind, path) in [
            (Kind::Pdf, "/w/inbox/d/1-bill.app"),
            (Kind::Image, "/w/inbox/d/1-photo.command"),
            (Kind::Video, "/w/inbox/d/1-clip"),
            (Kind::Sheet, "/w/inbox/d/1-a.webarchive"),
            (Kind::Slides, "/w/inbox/d/1-a.terminal"),
        ] {
            assert_eq!(open_how(kind, p(path)), Some("-R"), "{path}");
        }
    }

    #[test]
    fn the_page_policy_allows_the_report_stylesheet() {
        // The page's policy allows the reports' stylesheet by its hash.
        assert!(super::page_csp(7878).contains("style-src 'self' 'sha256-"));
    }

    #[test]
    fn the_page_connects_only_home_and_is_never_framed() {
        let csp = super::page_csp(7878);
        assert!(
            csp.contains("connect-src 'self' ws://127.0.0.1:7878 ws://localhost:7878;"),
            "{csp}"
        );
        assert!(!csp.contains("ws: ") && !csp.contains("wss:"), "{csp}");
        for part in [
            "frame-ancestors 'none'",
            "form-action 'none'",
            "object-src 'none'",
        ] {
            assert!(csp.contains(part), "{csp}");
        }
    }

    /// The `'sha256-…'` sources in `csp`'s `directive`.
    fn hashes_in<'a>(csp: &'a str, directive: &str) -> Vec<&'a str> {
        csp.split(';')
            .map(str::trim)
            .find_map(|d| d.strip_prefix(directive))
            .unwrap_or("")
            .split_whitespace()
            .filter(|s| s.starts_with("'sha256-"))
            .collect()
    }

    #[test]
    fn the_phones_page_allows_exactly_its_own_script_and_styles() {
        let page = super::inline_page();
        let start = page
            .find("<meta http-equiv=\"Content-Security-Policy\" content=\"")
            .expect("the policy is in the page");
        let csp = &page[start..].split('"').nth(3).unwrap();
        // Before anything it covers.
        assert!(start < page.find("<script").unwrap() && start < page.find("<style").unwrap());
        let between = |open: &str, close: &str| {
            let from = page.find(open).unwrap() + open.len();
            &page[from..from + page[from..].find(close).unwrap()]
        };
        let script = between("<script type=\"module\">", "</script>");
        let style = between("<style>", "</style>");
        // HTML turns \r\n into \n, which would change what the phone hashes.
        assert!(!script.contains('\r') && !style.contains('\r'));
        assert_eq!(hashes_in(csp, "script-src"), [csp_hash(script)]);
        assert_eq!(
            hashes_in(csp, "style-src"),
            [csp_hash(style).as_str(), report_style_hash()]
        );
        assert!(csp.starts_with("default-src 'none';"), "{csp}");
        assert!(
            csp.contains("connect-src 'self' ipc: http://ipc.localhost;"),
            "{csp}"
        );
        assert!(csp.contains("img-src 'self' data: blob:;"), "{csp}");
        assert!(!csp.contains("unsafe"), "{csp}");
    }

    #[test]
    fn the_phone_gets_the_page_with_its_script_and_styles_inside() {
        let html = "<head>\n<script type=\"module\" crossorigin src=\"./app.js\"></script>\n<link rel=\"stylesheet\" crossorigin href=\"./app.css\">\n</head><div id=\"root\"></div>\n";
        let page = oxbot_device::page::inline(html, "let s = '</script>';", "a{color:red}");
        assert!(
            page.contains("<script type=\"module\">let s = '<\\/script>';</script>"),
            "{page}"
        );
        assert!(page.contains("<style>a{color:red}</style>"), "{page}");
        assert!(
            !page.contains("app.js") && !page.contains("app.css"),
            "{page}"
        );
        assert!(page.contains("<div id=\"root\">"));
        // The built page is one file too.
        assert!(!super::inline_page().contains("src=\"./app.js\""));
    }

    fn event(bot: &str, seq: u64) -> ServerMsg {
        ServerMsg::Event(BotEvent {
            bot: bot.into(),
            seq,
            ts_ms: 0,
            kind: EventKind::UserMessage {
                text: String::new(),
                from: None,
                files: vec![],
            },
        })
    }

    #[test]
    fn only_the_local_page_may_open_a_websocket() {
        assert!(is_local_origin("http://127.0.0.1:7878", 7878));
        assert!(is_local_origin("http://localhost:7878", 7878));
        assert!(!is_local_origin("https://evil.example", 7878));
        assert!(!is_local_origin("http://127.0.0.1.evil.example", 7878));
        assert!(!is_local_origin("http://localhost.evil.example:80", 7878));
        assert!(!is_local_origin("null", 7878));
        // Another program's page on this Mac: another port.
        assert!(!is_local_origin("http://127.0.0.1:8080", 7878));
        assert!(!is_local_origin("http://localhost:7879", 7878));
        assert!(!is_local_origin("http://127.0.0.1", 7878));
        assert!(!is_local_origin("http://127.0.0.1:7878/", 7878));
    }

    fn info(id: &str, created_by: Option<&str>, private: bool) -> oxbot_protocol::BotInfo {
        oxbot_protocol::BotInfo {
            id: id.into(),
            name: id.into(),
            busy: false,
            last_seq: 0,
            last_reply_seq: 0,
            browser_state: oxbot_protocol::BrowserState::Off,
            central: false,
            created_by: created_by.map(Into::into),
            private,
            ..Default::default()
        }
    }

    #[test]
    fn practice_runs_reach_the_owner_alone_and_never_a_chat() {
        let trial = || ServerMsg::TrialEvent {
            run: "r_1".into(),
            event: BotEvent {
                bot: "r_1".into(),
                seq: 1,
                ts_ms: 0,
                kind: EventKind::DryRun {
                    action: "click".into(),
                    target: "button \"Post\"".into(),
                    site: "jobs.example.test".into(),
                    click: None,
                },
            },
        };
        let mut sam = Client::new(Viewer::device("Sam"), &[]);
        assert!(forward(trial(), &mut sam).is_none());
        // Even the home computer connection gets them only as the owner.
        let mut home_computer = Client::new(Viewer::home_computer("Jay"), &[]);
        assert!(forward(trial(), &mut home_computer).is_none());
        home_computer.owner = true;
        assert!(forward(trial(), &mut home_computer).is_some());
        // A practice run's key is never a bot anyone is subscribed to.
        home_computer.subs.insert("jobs".to_owned(), 0);
        assert!(forward(event("t--0123456789abcdef", 1), &mut home_computer).is_none());
    }

    #[test]
    fn forward_skips_other_bots_and_replayed_events() {
        let mut client = Client::new(Viewer::home_computer("Jay"), &[]);
        client.subs.insert("a".to_owned(), 2);
        assert!(
            forward(event("b", 1), &mut client).is_none(),
            "not subscribed"
        );
        assert!(
            forward(event("a", 2), &mut client).is_none(),
            "already replayed"
        );
        assert!(forward(event("a", 3), &mut client).is_some());
        assert_eq!(client.subs["a"], 3);
    }

    #[test]
    fn a_live_page_picture_goes_only_to_the_chat_on_screen() {
        let mut client = Client::new(
            Viewer::home_computer("Jay"),
            &[info("shop", None, false), info("news", None, false)],
        );
        let peek = |bot: &str| ServerMsg::Peek {
            bot: bot.to_owned(),
            url: "https://www.walmart.ca/en/cart".to_owned(),
            title: "Cart".to_owned(),
            image: "data:image/jpeg;base64,AA".to_owned(),
        };
        assert!(forward(peek("shop"), &mut client).is_none(), "no chat on screen");
        client.watching = Some("shop".to_owned());
        assert!(forward(peek("shop"), &mut client).is_some());
        assert!(forward(peek("news"), &mut client).is_none(), "another bot's");
    }

    #[test]
    fn the_log_is_the_home_computers_and_a_persons_notice_is_theirs() {
        let log = || {
            ServerMsg::Log(oxbot_protocol::LogLine {
                level: "info".into(),
                target: "oxbot_core".into(),
                message: "asking the user to sign in site=bank.example browser=Sam".into(),
                ts_ms: 0,
            })
        };
        let notice = |owner: Option<&str>| ServerMsg::Notice {
            message: "Signed out of bank.example.".into(),
            owner: owner.map(str::to_owned),
            owner_id: None,
        };
        let mut home_computer = Client::new(Viewer::home_computer("Jay"), &[]);
        let mut sam = Client::new(Viewer::device("Sam"), &[]);
        let mut ann = Client::new(Viewer::device("Ann"), &[]);
        assert!(forward(log(), &mut home_computer).is_some());
        assert!(forward(log(), &mut ann).is_none());
        assert!(forward(notice(Some("Sam")), &mut sam).is_some());
        assert!(forward(notice(Some("Sam")), &mut home_computer).is_some());
        assert!(forward(notice(Some("Sam")), &mut ann).is_none());
        assert!(forward(notice(None), &mut ann).is_some());
    }

    #[test]
    fn everyone_learns_who_has_a_phone_and_only_admins_which() {
        let phone = |id: &str, person: &str| oxbot_protocol::DeviceInfo {
            id: id.into(),
            person: person.into(),
            name: "Pixel".into(),
            paired_ms: 1,
            last_seen_ms: 2,
            online: true,
        };
        let all = vec![phone("a", "Sam"), phone("b", "Sam"), phone("c", "Ann")];
        assert_eq!(devices_for(&Viewer::home_computer("Jay"), all.clone()), all);
        let seen = devices_for(&Viewer::device("Ben"), all);
        assert_eq!(
            seen.iter().map(|d| d.person.as_str()).collect::<Vec<_>>(),
            ["Ann", "Sam"]
        );
        assert!(seen.iter().all(|d| d.id.is_empty() && d.name.is_empty() && !d.online));
    }

    #[test]
    fn nothing_about_a_private_bot_reaches_anyone_else() {
        let bots = [
            info("mine", Some("Sam"), true),
            info("shared", Some("Sam"), false),
        ];
        let mut ann = Client::new(Viewer::device("Ann"), &bots);
        let mut home_computer = Client::new(Viewer::home_computer("Jay"), &bots);
        let list = ServerMsg::Bots {
            bots: bots.to_vec(),
        };
        let mut busy = list.clone();
        if let ServerMsg::Bots { bots } = &mut busy {
            bots[0].busy = true;
            bots[0].last_reply_seq = 9;
        }
        let Some(ServerMsg::Bots { bots: seen }) = forward(busy, &mut ann) else {
            panic!("a list")
        };
        assert_eq!(seen.len(), 1, "a private bot isn't listed, not even by name");
        assert_eq!(seen[0].id, "shared");
        assert!(!ann.sees("mine"));
        let Some(ServerMsg::Bots { bots: seen }) = forward(list, &mut home_computer) else {
            panic!("a list")
        };
        assert_eq!(seen.len(), 2, "the home computer sees every bot");

        let activity = ServerMsg::Activity {
            bot: "mine".into(),
            text: "Thinking…".into(),
        };
        assert!(forward(activity.clone(), &mut ann).is_none());
        assert!(forward(activity, &mut home_computer).is_some());

        let sams = ServerMsg::Sites {
            sites: vec![],
            owner: Some("Sam".into()),
            owner_id: None,
        };
        assert!(
            forward(sams.clone(), &mut ann).is_none(),
            "someone else's sign-ins"
        );
        assert!(forward(sams, &mut Client::new(Viewer::device("Sam"), &bots)).is_some());
        let home = ServerMsg::Sites {
            sites: vec![],
            owner: None,
            owner_id: None,
        };
        assert!(forward(home, &mut ann).is_some());

        // A report never reaches someone who doesn't see its bot.
        let report = ServerMsg::Report(oxbot_protocol::ReportView {
            bot: "mine".into(),
            id: "r_1".into(),
            title: "SECRET".into(),
            created_ms: 0,
            html: "SECRET".into(),
        });
        assert!(forward(report.clone(), &mut ann).is_none());
        assert!(forward(report, &mut home_computer).is_some());
        let list = ServerMsg::Reports {
            bot: "mine".into(),
            reports: vec![],
        };
        assert!(forward(list.clone(), &mut ann).is_none());
        assert!(forward(list, &mut home_computer).is_some());

        // A bot made private later drops out of the list and the subscriptions.
        ann.subs.insert("shared".into(), 0);
        ann.see(&[info("shared", Some("Sam"), true)]);
        assert!(ann.subs.is_empty() && !ann.sees("shared"));
    }

    fn card(bot: &str, asker: Option<&str>) -> ServerMsg {
        ServerMsg::ApprovalNeeded(oxbot_protocol::Approval {
            id: 1,
            bot: bot.into(),
            kind: oxbot_protocol::ApprovalKind::Change,
            action: "click".into(),
            target: "Buy".into(),
            site: "shop.example".into(),
            page: None,
            detail: None,
            sending: Vec::new(),
            step: None,
            screenshot: None,
            asker: asker.map(Into::into),
            asker_id: None,
            always: false,
            rule: None,
            schedule: None,
            also: Vec::new(),
            kid: false,
        })
    }

    #[test]
    fn a_bot_shared_with_picked_people_reaches_them_and_its_sign_ins_its_maker() {
        let (jay, sam, ann) = (
            oxbot_core::id::PersonId::random(),
            oxbot_core::id::PersonId::random(),
            oxbot_core::id::PersonId::random(),
        );
        let garden = oxbot_protocol::BotInfo {
            owner: Some(jay.to_string()),
            sharing: oxbot_protocol::Sharing::People,
            members: vec!["Sam".into()],
            member_ids: vec![sam.to_string()],
            ..info("garden", Some("Jay"), true)
        };
        let bots = [garden];
        let client = |id: &oxbot_core::id::PersonId, name: &str| {
            Client::new(Viewer::person(id.clone(), name, false), &bots)
        };
        let (mut j, mut s, mut a) = (
            client(&jay, "Jay"),
            client(&sam, "Sam"),
            client(&ann, "Ann"),
        );
        assert!(j.sees("garden") && s.sees("garden") && !a.sees("garden"));
        // The list as each gets it: Sam may use it, not change it; Ann
        // doesn't get it at all.
        let Some(ServerMsg::Bots { bots: for_sam }) = forward(
            ServerMsg::Bots {
                bots: bots.to_vec(),
            },
            &mut s,
        ) else {
            panic!("a list")
        };
        assert!(!for_sam[0].locked && for_sam[0].can_task && !for_sam[0].can_manage);
        let Some(ServerMsg::Bots { bots: for_ann }) = forward(
            ServerMsg::Bots {
                bots: bots.to_vec(),
            },
            &mut a,
        ) else {
            panic!("a list")
        };
        assert!(for_ann.is_empty(), "not even listed");
        let json = serde_json::to_string(&for_sam).unwrap();
        assert!(
            !json.contains(sam.as_str()) && !json.contains(jay.as_str()),
            "no ids are sent"
        );
        // Its cards go to its people.
        let ServerMsg::ApprovalNeeded(mut card) = card("garden", Some("Ann")) else {
            panic!("a card")
        };
        card.asker_id = Some(ann.to_string());
        card.also = vec![jay.to_string(), sam.to_string()];
        let card = ServerMsg::ApprovalNeeded(card);
        assert!(forward(card.clone(), &mut s).is_some() && forward(card.clone(), &mut j).is_some());
        assert!(forward(card, &mut a).is_none(), "Ann can't open it");
        // Its browser is Jay's: only Jay signs it in.
        let sign_in = ServerMsg::SignInNeeded(oxbot_protocol::SignInRequest {
            id: 1,
            bot: "garden".into(),
            url: "https://x.example/".into(),
            site: "x.example".into(),
            why: String::new(),
            window_open: false,
            before: None,
            only: Some(jay.to_string()),
        });
        assert!(forward(sign_in.clone(), &mut j).is_some());
        assert!(forward(sign_in, &mut s).is_none());
    }

    #[test]
    fn a_scheduled_runs_line_goes_to_its_person_alone_and_lists_go_nowhere() {
        let sam = oxbot_core::id::PersonId::random();
        let bots = [info("shared", None, false), info("bank", Some("Ann"), true)];
        let mut real = Client::new(Viewer::person(sam.clone(), "Sam", false), &bots);
        let mut home_computer = Client::new(Viewer::home_computer("Jay"), &bots);
        let mut by_name = Client::new(Viewer::device("Sam"), &bots);
        let line = |bot: &str| ServerMsg::Notify {
            bot: bot.into(),
            text: "Shared: done".into(),
            waiting: false,
            person_id: sam.to_string(),
            outcome: "done".into(),
        };
        let sent = forward(line("shared"), &mut real).unwrap();
        let json = serde_json::to_string(&sent).unwrap();
        assert!(
            !json.contains(sam.as_str()),
            "the person's id is never sent"
        );
        assert!(
            forward(line("shared"), &mut home_computer).is_none(),
            "not the home computer's"
        );
        assert!(
            forward(line("shared"), &mut by_name).is_none(),
            "a name alone"
        );
        assert!(
            forward(line("bank"), &mut real).is_none(),
            "a bot they can't open"
        );
        let list = ServerMsg::Schedules {
            bot: None,
            schedules: vec![],
        };
        assert!(
            forward(list, &mut home_computer).is_none(),
            "made for one viewer"
        );
        assert!(forward(ServerMsg::SchedulesChanged, &mut real).is_some());
    }

    #[tokio::test]
    async fn a_profile_is_its_persons_alone() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state(tmp.path());
        let (out, _rx) = mpsc::channel(8);
        let sam = state.hub.person_named("Sam").unwrap();
        let mut sam = Client::new(Viewer::person(sam.id, "Sam", false), &[]);
        let edit = oxbot_protocol::ProfileEdit {
            name: "Sam".into(),
            color: oxbot_core::store::PEOPLE_COLORS[2].into(),
            food: "vegan".into(),
            food_use: true,
            ..oxbot_protocol::ProfileEdit::default()
        };
        let replies = handle(
            ClientMsg::SetProfile {
                profile: Box::new(edit),
            },
            &state,
            &mut sam,
            &out,
        )
        .await;
        let [ServerMsg::Profile(view)] = &replies[..] else {
            panic!("{replies:?}")
        };
        assert_eq!(view.food, "vegan");
        // Never passed on to anyone else's connection.
        let mut home_computer = Client::new(Viewer::home_computer("Jay"), &[]);
        assert!(forward(ServerMsg::Profile(view.clone()), &mut home_computer).is_none());
        assert!(forward(ServerMsg::ProfilesChanged, &mut home_computer).is_some());
        let replies = handle(ClientMsg::GetProfile, &state, &mut sam, &out).await;
        assert!(matches!(&replies[..], [ServerMsg::Profile(v)] if v.food == "vegan"));
    }

    #[tokio::test]
    async fn the_clock_moves_only_in_test_mode() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state(tmp.path());
        let (out, _rx) = mpsc::channel(8);
        let mut home_computer = Client::new(state.home_computer_viewer(), &[]);
        let replies = handle(
            ClientMsg::E2eAdvanceClock { minutes: Some(60) },
            &state,
            &mut home_computer,
            &out,
        )
        .await;
        assert!(
            matches!(&replies[..], [ServerMsg::Error { message }] if message.contains("only for tests"))
        );
        let replies = handle(
            ClientMsg::ListSchedules { bot: None },
            &state,
            &mut home_computer,
            &out,
        )
        .await;
        assert!(
            matches!(&replies[..], [ServerMsg::Schedules { schedules, .. }] if schedules.is_empty())
        );
    }

    #[test]
    fn a_card_goes_to_who_asked_and_the_home_computer() {
        let bots = [info("shared", None, false)];
        let mut jay = Client::new(Viewer::device("Jay"), &bots);
        let mut sam = Client::new(Viewer::device("Sam"), &bots);
        let mut home_computer = Client::new(Viewer::home_computer("Jay"), &bots);
        assert!(forward(card("shared", Some("Jay")), &mut jay).is_some());
        assert!(forward(card("shared", Some("Jay")), &mut home_computer).is_some());
        assert!(
            forward(card("shared", Some("Jay")), &mut sam).is_none(),
            "Sam can't answer Jay's card"
        );
        assert!(
            forward(card("shared", None), &mut sam).is_none(),
            "nobody asked: the home computer's"
        );
        assert!(forward(card("shared", None), &mut home_computer).is_some());
    }

    #[test]
    fn a_persons_sites_notices_and_cards_go_to_them_by_id() {
        let sam = oxbot_core::id::PersonId::random();
        let mut real = Client::new(Viewer::person(sam.clone(), "Samuel", false), &[]);
        let mut lookalike = Client::new(
            Viewer::person(oxbot_core::id::PersonId::random(), "Sam", false),
            &[],
        );
        let mut by_name = Client::new(Viewer::device("Sam"), &[]);
        let sites = ServerMsg::Sites {
            sites: vec![],
            owner: Some("Sam".into()),
            owner_id: Some(sam.to_string()),
        };
        let notice = ServerMsg::Notice {
            message: "Signed out.".into(),
            owner: Some("Sam".into()),
            owner_id: Some(sam.to_string()),
        };
        for msg in [sites, notice] {
            assert!(forward(msg.clone(), &mut real).is_some(), "theirs, renamed");
            assert!(forward(msg.clone(), &mut lookalike).is_none(), "same name");
            assert!(forward(msg, &mut by_name).is_none(), "a name alone");
        }
        let bots = [info("shared", None, false)];
        let mut real = Client::new(Viewer::person(sam.clone(), "Samuel", false), &bots);
        let mut lookalike = Client::new(
            Viewer::person(oxbot_core::id::PersonId::random(), "Sam", false),
            &bots,
        );
        let ServerMsg::ApprovalNeeded(mut theirs) = card("shared", Some("Sam")) else {
            panic!("a card")
        };
        theirs.asker_id = Some(sam.to_string());
        let theirs = ServerMsg::ApprovalNeeded(theirs);
        assert!(forward(theirs.clone(), &mut real).is_some());
        assert!(forward(theirs, &mut lookalike).is_none());
    }

    /// A server like [`a_test_connection_names_its_person_on_purpose`]'s,
    /// in test mode; its state and address.
    async fn test_mode_server(dir: &std::path::Path) -> (AppState, std::net::SocketAddr) {
        let hub = Hub::new(
            vec![],
            oxbot_core::Store::open_in_memory().unwrap(),
            oxbot_core::HubConfig {
                enrol_named_viewers: false,
                ..oxbot_core::HubConfig::new(dir)
            },
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = AppState {
            e2e: true,
            port: addr.port(),
            ..AppState::new(hub, "test-mac")
        };
        state.hub.owner_person_from("Jay", true).unwrap();
        tokio::spawn(serve(listener, state.clone(), std::future::pending()));
        (state, addr)
    }

    /// A raw request (`head` lines after the request line); the reply.
    async fn raw(addr: std::net::SocketAddr, line: &str, head: &str) -> String {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let mut tcp = tokio::net::TcpStream::connect(addr).await.unwrap();
        tcp.write_all(format!("{line} HTTP/1.1\r\n{head}Connection: close\r\n\r\n").as_bytes())
            .await
            .unwrap();
        let mut reply = String::new();
        tcp.read_to_string(&mut reply).await.unwrap();
        reply
    }

    #[tokio::test]
    async fn only_test_mode_gives_the_page_its_test_names() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, _) = test_mode_server(tmp.path()).await;
        assert!(state.hello().test, "a debug build in test mode");
        let normal = AppState {
            e2e: false,
            ..state
        };
        assert!(!normal.hello().test);
    }

    #[tokio::test]
    async fn a_test_connection_never_names_the_home_computers_person() {
        let tmp = tempfile::tempdir().unwrap();
        let (_state, addr) = test_mode_server(tmp.path()).await;
        assert!(
            tokio_tungstenite::connect_async(format!("ws://{addr}/ws?as=Jay"))
                .await
                .is_err(),
            "the owner takes the key"
        );
        assert!(
            tokio_tungstenite::connect_async(format!("ws://{addr}/ws?as=Ann"))
                .await
                .is_ok()
        );
    }

    #[tokio::test]
    async fn only_oxbots_own_address_and_page_get_an_answer() {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
        let tmp = tempfile::tempdir().unwrap();
        let (state, addr) = test_mode_server(tmp.path()).await;
        let port = addr.port();
        let key = state.home_computer_key.clone();
        let upgrade = "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
        // Another name for 127.0.0.1 (DNS rebinding), or the right name on
        // another port: refused on every route, before anything is read.
        for host in [
            "evil.example",
            "evil.example:{port}",
            "localhost:1",
            "127.0.0.1",
        ] {
            let host = host.replace("{port}", &port.to_string());
            for line in [
                "GET /".to_owned(),
                "GET /app.js".to_owned(),
                format!("GET /ws?k={key}"),
                format!("GET /hello?n={}", "a".repeat(32)),
                "POST /upload?bot=assistant&name=a.txt".to_owned(),
            ] {
                let reply = raw(addr, &line, &format!("Host: {host}\r\n{upgrade}")).await;
                assert!(reply.starts_with("HTTP/1.1 403"), "{host} {line}: {reply}");
            }
        }
        for host in [format!("127.0.0.1:{port}"), format!("localhost:{port}")] {
            let reply = raw(addr, "GET /", &format!("Host: {host}\r\n")).await;
            assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
            let headers = reply.to_ascii_lowercase();
            assert!(headers.contains("x-frame-options: deny"), "{reply}");
            assert!(headers.contains("frame-ancestors 'none'"), "{reply}");
        }

        // The page at another port (another program's page) can't connect,
        // even with the key; its own can.
        let with_origin = |origin: &str| {
            let mut req = format!("ws://{addr}/ws?k={key}")
                .into_client_request()
                .unwrap();
            req.headers_mut().insert("Origin", origin.parse().unwrap());
            req
        };
        for origin in [
            format!("http://127.0.0.1:{}", port + 1),
            format!("http://localhost:{}", port + 1),
            "http://127.0.0.1".to_owned(),
            format!("https://127.0.0.1:{port}"),
            format!("http://127.0.0.1.evil.example:{port}"),
            "null".to_owned(),
        ] {
            assert!(
                tokio_tungstenite::connect_async(with_origin(&origin))
                    .await
                    .is_err(),
                "{origin}"
            );
        }
        for origin in [
            format!("http://127.0.0.1:{port}"),
            format!("http://localhost:{port}"),
        ] {
            assert!(
                tokio_tungstenite::connect_async(with_origin(&origin))
                    .await
                    .is_ok(),
                "{origin}"
            );
        }
        // No Origin (a program, not a page): only with the key.
        assert!(
            tokio_tungstenite::connect_async(format!("ws://{addr}/ws?k={key}"))
                .await
                .is_ok()
        );
        assert!(
            tokio_tungstenite::connect_async(format!("ws://{addr}/ws"))
                .await
                .is_err()
        );
        // An upload from the wrong page is refused too.
        let reply = raw(
            addr,
            "POST /upload?bot=assistant&name=a.txt",
            &format!(
                "Host: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{}\r\nX-Oxbot-Key: {key}\r\nContent-Length: 1\r\n",
                port + 1
            ),
        )
        .await;
        assert!(reply.starts_with("HTTP/1.1 403"), "{reply}");
    }

    #[tokio::test]
    async fn the_page_downloads_a_record_only_with_the_key() {
        use oxbot_core::store::{Actor, DayFrom, NewNote, NoteFields};
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("oxbot.db");
        let hub = Hub::new(
            vec![],
            oxbot_core::Store::open(&db).unwrap(),
            oxbot_core::HubConfig {
                enrol_named_viewers: false,
                ..oxbot_core::HubConfig::new(tmp.path())
            },
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let state = AppState {
            port: addr.port(),
            ..AppState::new(hub, "test-mac")
        };
        let jay = state.hub.owner_person_from("Jay", true).unwrap();
        tokio::spawn(serve(listener, state.clone(), std::future::pending()));
        // A record, as Records files one.
        let root = state.hub.notes_root();
        std::fs::create_dir_all(root.join("2026/Bills")).unwrap();
        std::fs::write(root.join("2026/Bills/Hydro.pdf"), b"%PDF hydro").unwrap();
        let id = oxbot_core::Store::open(&db)
            .unwrap()
            .add_note(
                NewNote {
                    fields: NoteFields {
                        title: "Hydro".into(),
                        day: "2026-12-01".into(),
                        day_from: DayFrom::Upload,
                        topic: "Bills".into(),
                        tags: vec![],
                        people: vec![],
                        summary: String::new(),
                    },
                    file: "2026/Bills/Hydro.pdf".into(),
                    name: "Hydro.pdf".into(),
                    kind: "pdf".into(),
                    size: 10,
                    private: true,
                },
                &Actor::Person(jay.id),
            )
            .unwrap()
            .id;
        let port = addr.port();
        let key = state.home_computer_key.clone();
        let line = format!("GET /download/records/{id}");
        // With the key: the file, to download.
        let reply = raw(
            addr,
            &line,
            &format!("Host: 127.0.0.1:{port}\r\nX-Oxbot-Key: {key}\r\n"),
        )
        .await;
        assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
        assert!(
            reply
                .to_ascii_lowercase()
                .contains("content-disposition: attachment"),
            "{reply}"
        );
        assert!(reply.ends_with("%PDF hydro"), "{reply}");
        // Without it, or from another page: nothing.
        let reply = raw(addr, &line, &format!("Host: 127.0.0.1:{port}\r\n")).await;
        assert!(reply.starts_with("HTTP/1.1 401"), "{reply}");
        let reply = raw(
            addr,
            &line,
            &format!(
                "Host: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{}\r\nX-Oxbot-Key: {key}\r\n",
                port + 1
            ),
        )
        .await;
        assert!(reply.starts_with("HTTP/1.1 403"), "{reply}");
        // A chat file that isn't there: refused, not found.
        let reply = raw(
            addr,
            "GET /download/files/assistant/1/nope",
            &format!("Host: 127.0.0.1:{port}\r\nX-Oxbot-Key: {key}\r\n"),
        )
        .await;
        assert!(reply.starts_with("HTTP/1.1 403"), "{reply}");
    }

    #[tokio::test]
    async fn hello_proves_this_is_the_oxbot_with_the_key() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, addr) = test_mode_server(tmp.path()).await;
        let host = format!("Host: 127.0.0.1:{}\r\n", addr.port());
        let nonce = crate::secret::random_hex::<16>();
        let reply = raw(addr, &format!("GET /hello?n={nonce}"), &host).await;
        assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
        let body = reply.split("\r\n\r\n").nth(1).unwrap();
        assert!(crate::secret::hello_proof_ok(
            &state.home_computer_key,
            &nonce,
            body
        ));
        assert!(!body.contains(&state.home_computer_key));
        for bad in [
            "/hello",
            "/hello?n=short",
            "/hello?n=%2F%2F%2F%2F%2F%2F%2F%2F%2F%2F%2F%2F%2F%2F%2F%2F",
        ] {
            let reply = raw(addr, &format!("GET {bad}"), &host).await;
            assert!(reply.starts_with("HTTP/1.1 400"), "{bad}: {reply}");
        }
    }

    #[tokio::test]
    async fn a_device_runs_the_setup_check_at_most_every_ten_seconds() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state(tmp.path());
        let (out, _rx) = mpsc::channel(4);
        let sam = Viewer::device("Sam");
        let mut client = client_for(&state, &sam);
        let first = handle(ClientMsg::CheckSetup, &state, &mut client, &out).await;
        assert!(matches!(
            &first[..],
            [ServerMsg::Setup(_), ServerMsg::Settings(_)]
        ));
        let checked = client.setup_checked.unwrap();
        let again = handle(ClientMsg::CheckSetup, &state, &mut client, &out).await;
        assert!(matches!(
            &again[..],
            [ServerMsg::Setup(_), ServerMsg::Settings(_)]
        ));
        assert_eq!(
            client.setup_checked,
            Some(checked),
            "the last result, not a new check"
        );
        // The home computer checks whenever it asks.
        let home = state.home_computer_viewer();
        let mut client = client_for(&state, &home);
        handle(ClientMsg::CheckSetup, &state, &mut client, &out).await;
        let first = client.setup_checked.unwrap();
        handle(ClientMsg::CheckSetup, &state, &mut client, &out).await;
        assert!(client.setup_checked.unwrap() > first);
    }

    #[tokio::test]
    async fn a_test_connection_names_its_person_on_purpose() {
        let tmp = tempfile::tempdir().unwrap();
        let hub = Hub::new(
            vec![],
            oxbot_core::Store::open_in_memory().unwrap(),
            oxbot_core::HubConfig {
                enrol_named_viewers: false,
                ..oxbot_core::HubConfig::new(tmp.path())
            },
        );
        let state = AppState {
            e2e: true,
            ..AppState::new(hub, "test-mac")
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(serve(listener, state.clone(), std::future::pending()));
        let (_ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws?as=Ann"))
            .await
            .unwrap();
        let ann = state.hub.resolve(&Viewer::device("Ann")).into_owned();
        assert!(ann.id.is_some(), "made when the page connected");
    }

    #[tokio::test]
    async fn only_the_home_computer_and_admins_keep_the_mac_awake() {
        let tmp = tempfile::tempdir().unwrap();
        let base = state(tmp.path());
        let awake = Arc::new(crate::awake::KeepAwake::start(
            crate::awake::Holder::Pretend,
            base.hub.keep_awake_on(),
            std::time::Duration::from_millis(10),
        ));
        let state = AppState {
            awake: Some(Arc::clone(&awake)),
            ..base
        };
        // On by default, and only the home computer (and administrators) see it.
        assert_eq!(state.settings().keep_awake, Some(true));
        assert!(awake.is_on());
        let sam = Viewer::device("Sam");
        assert_eq!(state.settings_for(&sam).keep_awake, None);
        assert!(admin_only(&ClientMsg::SetKeepAwake { on: false }));
        let (out, _rx) = mpsc::channel(4);
        let mut phone = Client::new(sam, &[]);
        let replies = handle(
            ClientMsg::SetKeepAwake { on: false },
            &state,
            &mut phone,
            &out,
        )
        .await;
        assert!(
            matches!(&replies[..], [ServerMsg::Error { message }] if message.contains("administrators"))
        );
        assert!(state.hub.keep_awake_on());
        // The home computer turns it off: kept, and the program stops.
        let mac = state.home_computer_viewer();
        let replies = handle_home_computer(ClientMsg::SetKeepAwake { on: false }, &state, &mac)
            .await
            .unwrap();
        assert!(matches!(&replies[..], [ServerMsg::Settings(s)] if s.keep_awake == Some(false)));
        assert!(!state.hub.keep_awake_on());
        assert!(!awake.is_on());
        // Not a Mac (no keep-awake here): it doesn't apply.
        let none = AppState {
            awake: None,
            ..state.clone()
        };
        assert_eq!(none.settings().keep_awake, None);
        assert!(
            handle_home_computer(ClientMsg::SetKeepAwake { on: true }, &none, &mac)
                .await
                .is_ok_and(|r| matches!(&r[..], [ServerMsg::Error { .. }]))
        );
    }

    fn state(dir: &std::path::Path) -> AppState {
        let hub = Hub::new(
            vec![],
            oxbot_core::Store::open_in_memory().unwrap(),
            oxbot_core::HubConfig::new(dir),
        );
        AppState {
            local_person: "Jay".to_owned(),
            ..AppState::new(hub, "test-mac")
        }
    }

    #[tokio::test]
    async fn a_device_named_like_the_home_computers_person_is_not_the_home_computer() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state(tmp.path());
        let home_computer = state.home_computer_viewer();
        assert!(home_computer.home_computer && home_computer.id.is_some());
        assert_eq!(assistant_for(&state, &home_computer), DEFAULT_BOT);

        // Another person's device that calls itself "Jay".
        let sam = state.hub.resolve(&Viewer::device("Sam")).into_owned();
        let lookalike = Viewer {
            name: "Jay".into(),
            ..sam.clone()
        };
        let assistant = assistant_for(&state, &lookalike);
        assert_ne!(assistant, DEFAULT_BOT, "not the home computer's Assistant");
        assert_eq!(assistant, assistant_for(&state, &sam), "Sam's own");
        assert!(
            !state.settings_for(&lookalike).home_computer,
            "no home computer rights"
        );
        // The home computer's person's own phone (same id, no secret) isn't the home computer either.
        let phone = Viewer {
            home_computer: false,
            ..home_computer.clone()
        };
        assert_eq!(assistant_for(&state, &phone), DEFAULT_BOT);
        assert!(!state.settings_for(&phone).home_computer);
    }

    #[tokio::test]
    async fn my_own_browser_is_never_home_for_someone_oxbot_cant_place() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state(tmp.path());
        for msg in [
            ClientMsg::SignOutAll { mine: true },
            ClientMsg::OpenSite {
                site: "bank.example".into(),
                mine: true,
            },
        ] {
            let replies = handle_sign_ins(msg, &state, &Viewer::device("")).await;
            assert!(
                matches!(&replies[..], [ServerMsg::Error { message }] if message.contains("whose browser")),
                "{replies:?}"
            );
        }
    }

    #[tokio::test]
    async fn an_administrators_phone_may_sign_the_home_out_of_a_site_but_no_one_elses() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, sam, _) = signed_in_state(tmp.path()).await;
        let refused = |replies: &[ServerMsg]| matches!(replies, [ServerMsg::Error { message }] if message.contains("Only an administrator"));
        let out = || ClientMsg::SignOutSite {
            site: "shop.example".into(),
            mine: false,
        };
        // Sam's phone, before Sam is an administrator.
        assert!(refused(&handle_sign_ins(out(), &state, &sam).await));
        assert!(refused(
            &handle_sign_ins(ClientMsg::SignOutAll { mine: false }, &state, &sam).await
        ));
        state.hub.set_household_admin(&sam.name, true).unwrap();
        let replies = handle_sign_ins(out(), &state, &sam).await;
        assert!(!refused(&replies), "{replies:?}");
        // Opening a site needs a window on the home computer still.
        let open = ClientMsg::OpenSite {
            site: "shop.example".into(),
            mine: false,
        };
        let replies = handle_sign_ins(open, &state, &sam).await;
        assert!(
            matches!(&replies[..], [ServerMsg::Error { message }] if message.contains("home computer")),
            "{replies:?}"
        );
    }

    #[test]
    fn each_person_sees_only_their_own_assistant_as_assistant() {
        let anns = oxbot_core::bot::personal_assistant_id("Ann").to_string();
        let sams = oxbot_core::bot::personal_assistant_id("Sam").to_string();
        let mut assistants = [
            info(DEFAULT_BOT, None, false),
            info(&anns, Some("Ann"), true),
            info(&sams, Some("Sam"), true),
        ];
        for h in &mut assistants {
            h.central = true;
        }
        let bots = [assistants.to_vec(), vec![info("recipes", None, false)]].concat();
        let ann = Client::with_assistant(Viewer::device("Ann"), &bots, anns.clone());
        let home_computer =
            Client::with_assistant(Viewer::home_computer("Jay"), &bots, DEFAULT_BOT.to_owned());

        let Some(ServerMsg::Bots { bots: seen }) =
            ann.outbound(ServerMsg::Bots { bots: bots.clone() })
        else {
            panic!("a list")
        };
        let ids: Vec<&str> = seen.iter().map(|b| b.id.as_str()).collect();
        assert_eq!(ids, [DEFAULT_BOT, "recipes"]);
        let Some(ServerMsg::Bots { bots: seen }) = home_computer.outbound(ServerMsg::Bots { bots })
        else {
            panic!("a list")
        };
        assert_eq!(seen.iter().filter(|b| b.central).count(), 1);

        // What Ann says to `assistant` goes to her own Assistant, and back.
        let ClientMsg::Send { bot, .. } = ann.inbound(ClientMsg::Send {
            bot: DEFAULT_BOT.into(),
            text: "hi".into(),
            files: vec![],
            ai_files: vec![],
            notes: vec![],
            thumbs: Vec::new(),
        }) else {
            panic!("a send")
        };
        assert_eq!(bot, anns);
        let Some(ServerMsg::Event(e)) = ann.outbound(event(&anns, 1)) else {
            panic!("her Assistant's event")
        };
        assert_eq!(e.bot, DEFAULT_BOT);
        assert!(ann.outbound(event(&sams, 1)).is_none(), "not Sam's");
        assert!(
            ann.outbound(event(DEFAULT_BOT, 1)).is_none(),
            "not the home computer's"
        );
        assert!(home_computer.outbound(event(&anns, 1)).is_none());
    }

    /// A server with Sam's shared bot `shop`; Jay is the home computer's person.
    fn shop_state(dir: &std::path::Path) -> AppState {
        let store = oxbot_core::Store::open_in_memory().unwrap();
        let sam = store.find_or_create_person("Sam").unwrap().0.id;
        store.find_or_create_person("Jay").unwrap();
        let mut shop =
            oxbot_core::Bot::create(dir, oxbot_core::BotId::new("shop").unwrap(), "Shop", "")
                .unwrap();
        shop.owner = Some(sam);
        shop.created_by = Some("Sam".into());
        shop.save().unwrap();
        let hub = Hub::new(vec![shop], store, oxbot_core::HubConfig::new(dir));
        AppState::new(hub, "test-mac")
    }

    fn save_card(asker: &str) -> oxbot_protocol::Approval {
        oxbot_protocol::Approval {
            asker: Some(asker.into()),
            rule: Some("button \"Save\"".into()),
            ..match card("shop", None) {
                ServerMsg::ApprovalNeeded(a) => a,
                _ => unreachable!(),
            }
        }
    }

    fn offered(state: &AppState, card: oxbot_protocol::Approval, viewer: &Viewer) -> bool {
        match for_viewer(ServerMsg::ApprovalNeeded(card), state, viewer) {
            Some(ServerMsg::ApprovalNeeded(a)) => a.always,
            other => panic!("a card, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn always_is_offered_only_to_those_who_manage_the_bot() {
        let tmp = tempfile::tempdir().unwrap();
        let state = shop_state(tmp.path());
        let sam = state.hub.resolve(&Viewer::device("Sam")).into_owned();
        let jay = state.hub.resolve(&Viewer::device("Jay")).into_owned();
        let with_id = |asker: &Viewer| oxbot_protocol::Approval {
            asker_id: asker.id.as_ref().map(ToString::to_string),
            ..save_card(&asker.name)
        };
        // Sam's own card on Sam's bot: offered to Sam and the home computer.
        assert!(offered(&state, with_id(&sam), &Viewer::device("Sam")));
        assert!(offered(
            &state,
            with_id(&sam),
            &Viewer::home_computer("Jay")
        ));
        // Jay's card on Sam's bot: Jay may only allow it once.
        assert!(!offered(&state, with_id(&jay), &Viewer::device("Jay")));
        // A card that names no rule (pay, Enter, upload) is never offered.
        let plain = oxbot_protocol::Approval {
            rule: None,
            ..with_id(&sam)
        };
        assert!(!offered(&state, plain, &Viewer::home_computer("Jay")));
        // The rule itself is never sent.
        let json = serde_json::to_string(&with_id(&sam)).unwrap();
        assert!(!json.contains("Save"), "{json}");

        // Rule lists go only to those who manage the bot.
        let rules = || ServerMsg::AllowRules {
            bot: "shop".into(),
            rules: Vec::new(),
        };
        assert!(for_viewer(rules(), &state, &Viewer::device("Sam")).is_some());
        assert!(for_viewer(rules(), &state, &Viewer::home_computer("Jay")).is_some());
        assert!(for_viewer(rules(), &state, &Viewer::device("Jay")).is_none());
    }

    #[tokio::test]
    async fn rules_are_listed_and_removed_only_by_those_who_manage_the_bot() {
        let tmp = tempfile::tempdir().unwrap();
        let state = shop_state(tmp.path());
        let (out, _rx) = mpsc::channel(4);
        let bots = [info("shop", Some("Sam"), false)];
        let mut jay = Client::new(Viewer::device("Jay"), &bots);
        let mut sam = Client::new(Viewer::device("Sam"), &bots);
        let list = || ClientMsg::ListAllowRules { bot: "shop".into() };
        let refused = handle(list(), &state, &mut jay, &out).await;
        assert!(
            matches!(&refused[..], [ServerMsg::Error { .. }]),
            "{refused:?}"
        );
        let remove = ClientMsg::RemoveAllowRule {
            bot: "shop".into(),
            id: 1,
        };
        let refused = handle(remove.clone(), &state, &mut jay, &out).await;
        assert!(
            matches!(&refused[..], [ServerMsg::Error { .. }]),
            "{refused:?}"
        );
        let listed = handle(list(), &state, &mut sam, &out).await;
        assert!(
            matches!(&listed[..], [ServerMsg::AllowRules { bot, rules }] if bot == "shop" && rules.is_empty()),
            "{listed:?}"
        );
        assert_eq!(handle(remove, &state, &mut sam, &out).await, []);
        // Always on a card that isn't open (or isn't theirs) does nothing.
        let answer = ClientMsg::Answer {
            id: 99,
            answer: oxbot_protocol::Answer::AlwaysAllow,
            schedule: None,
        };
        assert_eq!(handle(answer, &state, &mut sam, &out).await, []);
    }

    #[test]
    fn rule_requests_for_assistant_go_to_your_own_assistant() {
        let ann = Client::with_assistant(Viewer::device("Ann"), &[], "assistant--ann-1".into());
        let ClientMsg::ListAllowRules { bot } = ann.inbound(ClientMsg::ListAllowRules {
            bot: DEFAULT_BOT.into(),
        }) else {
            panic!("a list request")
        };
        assert_eq!(bot, "assistant--ann-1");
        let ClientMsg::RemoveAllowRule { bot, id } = ann.inbound(ClientMsg::RemoveAllowRule {
            bot: DEFAULT_BOT.into(),
            id: 4,
        }) else {
            panic!("a remove request")
        };
        assert_eq!((bot.as_str(), id), ("assistant--ann-1", 4));
        let Some(ServerMsg::AllowRules { bot, .. }) = ann.outbound(ServerMsg::AllowRules {
            bot: "assistant--ann-1".into(),
            rules: Vec::new(),
        }) else {
            panic!("her Assistant's rules")
        };
        assert_eq!(bot, DEFAULT_BOT);
    }

    #[test]
    fn a_persons_sections_go_to_them_alone_with_assistant_ids_as_they_see_them() {
        let sam = oxbot_core::id::PersonId::random();
        let anns = oxbot_core::bot::personal_assistant_id("Ann").to_string();
        let sams = oxbot_core::bot::personal_assistant_id("Sam").to_string();
        let sections = ServerMsg::Sections {
            sections: vec![oxbot_protocol::SectionInfo {
                id: "s_1".into(),
                name: "Kitchen".into(),
            }],
            placed: [
                ("recipes".to_owned(), "s_1".to_owned()),
                (sams.clone(), "s_1".to_owned()),
                (anns.clone(), "s_1".to_owned()),
                (DEFAULT_BOT.to_owned(), "s_1".to_owned()),
            ]
            .into(),
            owner_id: Some(sam.to_string()),
        };
        let mut real =
            Client::with_assistant(Viewer::person(sam.clone(), "Sam", false), &[], sams.clone());
        let mut home_computer = Client::new(
            Viewer::person(oxbot_core::id::PersonId::random(), "Jay", true),
            &[],
        );
        let mut by_name = Client::new(Viewer::device("Sam"), &[]);
        let mut nobody = Client::new(Viewer::home_computer(""), &[]);
        assert!(
            forward(sections.clone(), &mut home_computer).is_none(),
            "not even the home computer"
        );
        assert!(forward(sections.clone(), &mut by_name).is_none());
        assert!(forward(sections.clone(), &mut nobody).is_none());
        let msg = forward(sections, &mut real).unwrap();
        let Some(ServerMsg::Sections { placed, .. }) = real.outbound(msg) else {
            panic!("sections")
        };
        let bots: Vec<&str> = placed.keys().map(String::as_str).collect();
        assert_eq!(
            bots,
            [DEFAULT_BOT, "recipes"],
            "their own Assistant as assistant; no other the Assistant"
        );

        // `assistant` in a message means their own Assistant.
        let ClientMsg::MoveBot { bot, .. } = real.inbound(ClientMsg::MoveBot {
            bot: DEFAULT_BOT.into(),
            section: None,
        }) else {
            panic!("a move")
        };
        assert_eq!(bot, sams);
        let ClientMsg::CreateSection { bot, .. } = real.inbound(ClientMsg::CreateSection {
            name: "K".into(),
            bot: Some(DEFAULT_BOT.into()),
        }) else {
            panic!("a new section")
        };
        assert_eq!(bot.as_deref(), Some(sams.as_str()));
    }

    #[tokio::test]
    async fn sections_need_no_home_computer_rights() {
        let tmp = tempfile::tempdir().unwrap();
        let state = state(tmp.path());
        let ann = state.hub.resolve(&Viewer::device("Ann")).into_owned();
        for msg in [
            ClientMsg::CreateSection {
                name: "Kitchen".into(),
                bot: None,
            },
            ClientMsg::MoveBot {
                bot: "nobody".into(),
                section: None,
            },
        ] {
            assert!(!home_computer_only(&msg));
        }
        let (out, _rx) = mpsc::channel(4);
        let assistant = assistant_for(&state, &ann);
        let mut client =
            Client::with_visible(ann.clone(), std::collections::HashSet::new(), assistant);
        let replies = handle(
            ClientMsg::CreateSection {
                name: "Kitchen".into(),
                bot: None,
            },
            &state,
            &mut client,
            &out,
        )
        .await;
        assert!(replies.is_empty(), "{replies:?}");
        let Some(ServerMsg::Sections { sections, .. }) = state.hub.sections_for(&ann) else {
            panic!("sections")
        };
        assert_eq!(sections.len(), 1);
        let replies = handle(
            ClientMsg::MoveBot {
                bot: DEFAULT_BOT.into(),
                section: None,
            },
            &state,
            &mut client,
            &out,
        )
        .await;
        assert!(
            matches!(&replies[..], [ServerMsg::Error { message }] if message.contains("Assistant")),
            "{replies:?}"
        );
    }

    const BANK_REPORT: &str = "r_0123456789abcdef0123456789abcdef";
    const ASSISTANT_REPORT: &str = "r_fedcba9876543210fedcba9876543210";

    fn a_report(id: &str, title: &str) -> oxbot_core::report::Report {
        oxbot_core::report::Report {
            id: id.into(),
            created_ms: 0,
            asked_by: None,
            question: "research my bank".into(),
            title: title.into(),
            summary: "One line.".into(),
            markdown: "Fees are low [1].".into(),
            sources: vec![oxbot_core::report::Source {
                n: 1,
                url: "https://bank.example.com/fees".into(),
                title: "Fees".into(),
                site: "example.com".into(),
                read_ms: 0,
            }],
            links: vec![],
        }
    }

    /// A server with Sam's private bot `bank` and a report in it, and a
    /// report in Ann's own Assistant.
    fn bank_state(dir: &std::path::Path) -> AppState {
        let store = oxbot_core::Store::open_in_memory().unwrap();
        let sam = store.find_or_create_person("Sam").unwrap().0.id;
        store.find_or_create_person("Jay").unwrap();
        let (ann, _) = store.find_or_create_person("Ann").unwrap();
        let mut bank =
            oxbot_core::Bot::create(dir, oxbot_core::BotId::new("bank").unwrap(), "Bank", "")
                .unwrap();
        bank.owner = Some(sam);
        bank.created_by = Some("Sam".into());
        bank.private = true;
        bank.save().unwrap();
        store
            .add_report(&bank.id, &mut a_report(BANK_REPORT, "SECRET-REPORT"))
            .unwrap();
        store
            .add_report(
                &ann.assistant,
                &mut a_report(ASSISTANT_REPORT, "Ann's research"),
            )
            .unwrap();
        let central = oxbot_core::Bot::create(
            dir,
            oxbot_core::BotId::new(DEFAULT_BOT).unwrap(),
            "Assistant",
            "",
        )
        .unwrap();
        let hub = Hub::new(vec![central, bank], store, oxbot_core::HubConfig::new(dir));
        AppState::new(hub, "test-mac")
    }

    fn client_for(state: &AppState, viewer: &Viewer) -> Client {
        let viewer = state.hub.resolve(viewer).into_owned();
        let assistant = assistant_for(state, &viewer);
        let visible = state.hub.visible_ids(&viewer);
        Client::with_visible(viewer, visible, assistant)
    }

    #[tokio::test]
    async fn a_report_opens_only_for_those_who_see_its_bot() {
        let tmp = tempfile::tempdir().unwrap();
        let state = bank_state(tmp.path());
        let (out, _rx) = mpsc::channel(4);
        let open = |bot: &str, id: &str| ClientMsg::OpenReport {
            bot: bot.into(),
            id: id.into(),
            utc_offset_min: Some(60),
        };
        for viewer in [Viewer::home_computer("Jay"), Viewer::device("Sam")] {
            let mut client = client_for(&state, &viewer);
            let got = handle(open("bank", BANK_REPORT), &state, &mut client, &out).await;
            let [ServerMsg::Report(view)] = &got[..] else {
                panic!("a report: {got:?}")
            };
            assert_eq!(view.bot, "bank");
            assert!(view.html.contains("SECRET-REPORT"));
            assert!(view.html.contains("href=\"https://bank.example.com/fees\""));
            let listed = handle(
                ClientMsg::ListReports { bot: "bank".into() },
                &state,
                &mut client,
                &out,
            )
            .await;
            assert!(
                matches!(&listed[..], [ServerMsg::Reports { reports, .. }] if reports.len() == 1),
                "{listed:?}"
            );
        }
        let mut ann = client_for(&state, &Viewer::device("Ann"));
        for msg in [
            open("bank", BANK_REPORT),
            ClientMsg::ListReports { bot: "bank".into() },
            ClientMsg::DeleteReport {
                bot: "bank".into(),
                id: BANK_REPORT.into(),
            },
        ] {
            let got = handle(msg, &state, &mut ann, &out).await;
            // A bot hidden from Ann reads as gone, the same as a deleted one.
            assert!(matches!(&got[..], [ServerMsg::Notice { message, .. }] if message == BOT_GONE), "{got:?}");
            assert!(!format!("{got:?}").contains("SECRET"), "{got:?}");
        }
        // An id from another bot finds nothing.
        let got = handle(open(DEFAULT_BOT, BANK_REPORT), &state, &mut ann, &out).await;
        assert!(
            matches!(&got[..], [ServerMsg::Error { message }] if message.contains("deleted")),
            "{got:?}"
        );
        // `assistant` is Ann's own Assistant, there and back.
        let got = handle(open(DEFAULT_BOT, ASSISTANT_REPORT), &state, &mut ann, &out).await;
        let [ServerMsg::Report(view)] = &got[..] else {
            panic!("her Assistant's report: {got:?}")
        };
        let Some(ServerMsg::Report(view)) = ann.outbound(ServerMsg::Report(view.clone())) else {
            panic!("passed on")
        };
        assert_eq!(view.bot, DEFAULT_BOT);
        assert!(view.html.contains("By Assistant"));
        // The home computer's page doesn't see Ann's Assistant at all.
        let mut home_computer = client_for(&state, &Viewer::home_computer("Jay"));
        let anns = assistant_for(&state, &ann.viewer);
        let got = handle(
            open(&anns, ASSISTANT_REPORT),
            &state,
            &mut home_computer,
            &out,
        )
        .await;
        assert!(home_computer.outbound(got[0].clone()).is_none(), "{got:?}");

        // Deleting is for those who manage the bot.
        let mut sam = client_for(&state, &Viewer::device("Sam"));
        let got = handle(
            ClientMsg::DeleteReport {
                bot: "bank".into(),
                id: BANK_REPORT.into(),
            },
            &state,
            &mut sam,
            &out,
        )
        .await;
        assert!(
            matches!(&got[..], [ServerMsg::Reports { reports, .. }] if reports.is_empty()),
            "{got:?}"
        );
        let got = handle(open("bank", BANK_REPORT), &state, &mut sam, &out).await;
        assert!(
            matches!(&got[..], [ServerMsg::Error { message }] if message == "That report was deleted."),
            "{got:?}"
        );
    }

    /// A server with every engine rule on: Recipes (shared, Codex) and
    /// Sam's own Notes (`OpenRouter`); Jay is the home computer's person.
    fn engines_state(dir: &std::path::Path) -> (AppState, Viewer) {
        engines_state_with(dir, None)
    }

    /// [`engines_state`] with the bots' model requests on `openrouter`.
    fn engines_state_with(
        dir: &std::path::Path,
        openrouter: Option<oxbot_core::LoopParts>,
    ) -> (AppState, Viewer) {
        use oxbot_core::{Bot, BotId};
        let store = oxbot_core::Store::open(&dir.join("oxbot.db")).unwrap();
        let (sam, _) = store.find_or_create_person("Sam").unwrap();
        let notes = Bot::create_owned(
            dir,
            BotId::new("notes").unwrap(),
            "Notes",
            "",
            Some(&sam.id),
            Some("Sam"),
        )
        .unwrap();
        notes.save().unwrap();
        let bots = vec![
            Bot::create(dir, BotId::new("assistant").unwrap(), "Assistant", "").unwrap(),
            Bot::create(dir, BotId::new("recipes").unwrap(), "Recipes", "").unwrap(),
            notes,
        ];
        let config = oxbot_core::HubConfig {
            openrouter,
            ..oxbot_core::HubConfig::new(dir)
        };
        let hub = Hub::new(bots, store, config);
        let state = AppState {
            local_person: "Jay".to_owned(),
            ..AppState::new(hub, "test-mac")
        };
        // Chooses Jay as the home computer's person.
        let _ = state.home_computer_viewer();
        let sam = Viewer::person(sam.id, "Sam", false);
        (state, sam)
    }

    #[tokio::test]
    async fn anyone_may_task_the_bots_they_see_and_engines_are_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, sam) = engines_state(tmp.path());
        let home_computer = state.home_computer_viewer();
        let jay_phone = Viewer {
            home_computer: false,
            ..home_computer.clone()
        };
        let bots = state.hub.bots().await.unwrap();
        let can_task = |viewer: &Viewer| {
            let mut client = Client::new(viewer.clone(), &bots);
            let Some(ServerMsg::Bots { bots }) =
                forward(ServerMsg::Bots { bots: bots.clone() }, &mut client)
            else {
                panic!("bots")
            };
            let json = serde_json::to_string(&bots).unwrap();
            assert!(!json.contains("task_owner"), "{json}");
            bots.into_iter()
                .filter(|b| b.id != "assistant")
                .map(|b| (b.id, b.can_task))
                .collect::<Vec<_>>()
        };
        let all = vec![("notes".to_owned(), true), ("recipes".to_owned(), true)];
        assert_eq!(can_task(&home_computer), all);
        assert_eq!(can_task(&jay_phone), all);
        assert_eq!(can_task(&sam), all);
        // The engine is listed for everyone.
        assert!(
            bots.iter()
                .all(|b| b.engine == oxbot_protocol::EngineKind::Codex)
        );

        let settings = state.settings_for(&sam);
        assert!(!settings.owner && settings.owner_name == "Jay");
        assert!(!settings.openrouter_ready);
        assert!(state.settings_for(&jay_phone).owner);
        assert!(state.settings_for(&home_computer).owner);
    }

    #[tokio::test]
    async fn bots_are_made_and_switched_only_on_an_engine_that_can_run() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, sam) = engines_state(tmp.path());
        let (out, _rx) = mpsc::channel(4);
        let mut client = Client::with_visible(
            sam.clone(),
            state.hub.visible_ids(&sam),
            assistant_for(&state, &sam),
        );
        // No OpenRouter here: bots can't run, and nothing changes.
        let to_codex = ClientMsg::SetEngine {
            bot: "notes".into(),
            engine: oxbot_protocol::EngineKind::Codex,
            model: None,
            models: None,
        };
        assert!(!home_computer_only(&to_codex));
        let replies = handle(to_codex, &state, &mut client, &out).await;
        assert!(
            matches!(&replies[..], [ServerMsg::Error { message }] if message.starts_with("The home's AI account (OpenRouter) isn't connected")),
            "{replies:?}"
        );
        assert_eq!(state.hub.engine_of_bot("notes"), Some(EngineKind::Codex));
        let make = ClientMsg::CreateBot {
            name: "Diary".into(),
            instructions: String::new(),
            private: true,
            engine: Some(oxbot_protocol::EngineKind::Codex),
            models: Vec::new(),
            view: None,
            ready: None,
        };
        let replies = handle(make, &state, &mut client, &out).await;
        assert!(
            matches!(&replies[..], [ServerMsg::Error { message }] if message.starts_with("The home's AI account (OpenRouter) isn't connected")),
            "{replies:?}"
        );
        assert!(state.hub.bot("diary").is_err(), "nothing made");

        // Everyone gets the notice: where the bots' model calls go.
        let view = state.engines_for(&sam);
        assert_eq!(view.notice, oxbot_core::hub::ENGINES_NOTICE);
        assert!(
            view.notice
                .contains("goes only to OpenRouter (or a model on this computer)")
        );
        assert!(
            view.codex.is_none() && view.openrouter.is_none(),
            "the home computer's only"
        );
        let json = serde_json::to_string(&ServerMsg::Engines(view)).unwrap();
        assert!(!json.to_lowercase().contains("claude"), "{json}");
    }

    const FAKE_KEY: &str = "sk-or-v1-test-feedfacecafe0123";

    /// [`engines_state`] signed in to a stand-in `OpenRouter` nobody
    /// answers on, listening on a real port.
    #[tokio::test]
    async fn an_administrators_phone_runs_the_home_but_not_the_macs_own_things() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, sam, _) = signed_in_state(tmp.path()).await;
        let (out, _rx) = mpsc::channel(8);
        let mut phone = Client::with_visible(
            sam.clone(),
            state.hub.visible_ids(&sam),
            assistant_for(&state, &sam),
        );
        let refused = handle(
            ClientMsg::SetUsageAlerts { on: false },
            &state,
            &mut phone,
            &out,
        )
        .await;
        assert!(
            matches!(&refused[..], [ServerMsg::Error { message }] if message.contains("administrators"))
        );
        assert!(!state.settings_for(&sam).admin);
        assert!(state.engines_for(&sam).openrouter.is_none());

        state.hub.set_household_admin(&sam.name, true).unwrap();
        // The same connection, without reconnecting.
        let replies = handle(
            ClientMsg::SetUsageAlerts { on: false },
            &state,
            &mut phone,
            &out,
        )
        .await;
        assert!(
            matches!(&replies[..], [ServerMsg::Settings(s)] if s.admin && !s.home_computer && !s.usage_alerts),
            "{replies:?}"
        );
        assert!(phone.viewer.admin);
        assert!(state.engines_for(&sam).openrouter.is_some());
        // Signing in to OpenRouter happens in the Mac's browser.
        let mac_only = handle(ClientMsg::OpenRouterSignIn, &state, &mut phone, &out).await;
        assert!(
            matches!(&mac_only[..], [ServerMsg::Error { message }] if message.contains("home computer"))
        );
    }

    async fn signed_in_state(
        dir: &std::path::Path,
    ) -> (AppState, Viewer, Arc<oxbot_llm::MemorySecrets>) {
        let (mut state, sam) = engines_state(dir);
        let secrets = Arc::new(oxbot_llm::MemorySecrets::new());
        oxbot_llm::SecretStore::save(
            &*secrets,
            &oxbot_llm::ApiKey::new(FAKE_KEY.to_owned()).unwrap(),
        )
        .unwrap();
        let stand_in = oxbot_llm::Endpoint::loopback(
            "http://127.0.0.1:9/api/v1",
            oxbot_llm::Provider::OpenRouter,
        )
        .unwrap();
        state.openrouter = Some(Arc::new(
            crate::openrouter_auth::OpenRouter::new(
                stand_in,
                secrets.clone(),
                "oxbot on test-mac".into(),
                false,
            )
            .unwrap(),
        ));
        if let Some(account) = &state.openrouter {
            account.load_kept_key().await;
        }
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        state.port = listener.local_addr().unwrap().port();
        tokio::spawn(serve(listener, state.clone(), std::future::pending()));
        (state, sam, secrets)
    }

    #[tokio::test]
    async fn a_slow_keychain_holds_up_neither_the_page_nor_the_rest() {
        let tmp = tempfile::tempdir().unwrap();
        let (secrets, answer) = crate::openrouter_auth::tests::SlowSecrets::new();
        let stand_in = oxbot_llm::Endpoint::loopback(
            "http://127.0.0.1:9/api/v1",
            oxbot_llm::Provider::OpenRouter,
        )
        .unwrap();
        let account = Arc::new(
            crate::openrouter_auth::OpenRouter::new(
                stand_in,
                secrets,
                "oxbot on test-mac".into(),
                false,
            )
            .unwrap(),
        );
        let parts = oxbot_core::LoopParts::openrouter(account.client(), account.key_cell());
        let (mut state, _) = engines_state_with(tmp.path(), Some(parts));
        state.openrouter = Some(Arc::clone(&account));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        state.port = listener.local_addr().unwrap().port();
        tokio::spawn(serve(listener, state.clone(), std::future::pending()));
        let loading = tokio::spawn({
            let account = Arc::clone(&account);
            async move { account.load_kept_key().await }
        });

        // The Keychain's dialog is up: the page is served all the same,
        // and bots say what they wait for.
        let own = format!("localhost:{}", state.port);
        let (status, _) = get_page(state.port, "/", &own).await;
        assert_eq!(status, 200);
        let settings = state.settings_for(&state.home_computer_viewer());
        assert!(settings.keychain_waiting && !settings.openrouter_ready);
        assert_eq!(
            state.hub.engine_ready(EngineKind::Codex),
            Err(oxbot_llm::KEYCHAIN_WAITING.to_owned())
        );
        assert!(!loading.is_finished());

        // Allowed: everything goes on.
        answer.send(()).unwrap();
        loading.await.unwrap();
        let settings = state.settings_for(&state.home_computer_viewer());
        assert!(!settings.keychain_waiting && settings.openrouter_ready);
        assert!(state.hub.openrouter_ready());
    }

    /// A raw GET to the server: (status, body).
    async fn get_page(port: u16, path: &str, host: &str) -> (u16, String) {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let mut tcp = tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .unwrap();
        tcp.write_all(
            format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .await
        .unwrap();
        let mut reply = String::new();
        tcp.read_to_string(&mut reply).await.unwrap();
        let status = reply[9..12].parse().unwrap();
        (status, reply)
    }

    #[tokio::test]
    async fn only_admins_change_the_ai_account_and_the_key_never_reaches_a_page() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, sam, _) = signed_in_state(tmp.path()).await;
        let (out, _rx) = mpsc::channel(4);
        let home_computer = state.home_computer_viewer();
        for msg in [
            ClientMsg::OpenRouterSignIn,
            ClientMsg::OpenRouterSignOut,
            ClientMsg::RefreshModels,
            ClientMsg::SetEnginePrefs {
                prefs: oxbot_protocol::EnginePrefs::default(),
            },
            ClientMsg::FindCodex {
                path: "/tmp/not-codex".into(),
            },
        ] {
            assert!(admin_only(&msg));
            let mut client = Client::with_visible(
                sam.clone(),
                state.hub.visible_ids(&sam),
                assistant_for(&state, &sam),
            );
            let replies = handle(msg, &state, &mut client, &out).await;
            assert!(
                matches!(&replies[..], [ServerMsg::Error { message }] if message == "That can only be done on the home computer." || message == "Only the home's administrators can do that."),
                "{replies:?}"
            );
        }
        // Sam gets no account details; the home computer does, but never the key.
        assert!(state.engines_for(&sam).openrouter.is_none());
        let view = state.engines_for(&home_computer);
        assert!(view.openrouter.as_ref().unwrap().signed_in);
        // A memory store is no key file: the page keeps the Keychain words.
        assert!(!view.openrouter.as_ref().unwrap().key_in_file);
        for json in [
            serde_json::to_string(&ServerMsg::Engines(view)).unwrap(),
            serde_json::to_string(&ServerMsg::Settings(state.settings_for(&home_computer)))
                .unwrap(),
            format!("{state:?}"),
        ] {
            assert!(!json.contains("feedfacecafe"), "{json}");
        }

        let mut client = Client::with_visible(
            home_computer.clone(),
            state.hub.visible_ids(&home_computer),
            assistant_for(&state, &home_computer),
        );
        let replies = handle(ClientMsg::OpenRouterSignIn, &state, &mut client, &out).await;
        let [ServerMsg::OpenRouterAuth { url }] = &replies[..] else {
            panic!("{replies:?}")
        };
        let callback = format!("localhost%3A{}%2Fopenrouter%2Fcallback", state.port);
        assert!(url.contains(&callback), "{url}");
        assert!(url.contains("key_label=oxbot+on+test-mac"), "{url}");
    }

    #[tokio::test]
    async fn the_sign_in_callback_takes_only_oxbots_own_address_and_a_live_state() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, _, _) = signed_in_state(tmp.path()).await;
        let own = format!("localhost:{}", state.port);
        let (status, _) = get_page(
            state.port,
            "/openrouter/callback?code=c&state=s",
            "evil.example",
        )
        .await;
        assert_eq!(status, 403, "another address (DNS rebinding)");
        let (status, page) =
            get_page(state.port, "/openrouter/callback?code=c&state=s", &own).await;
        assert_eq!(status, 400);
        assert!(
            page.contains("This sign-in link isn't valid any more."),
            "{page}"
        );
        assert!(
            page.to_ascii_lowercase()
                .contains("cache-control: no-store"),
            "{page}"
        );
        assert!(
            page.to_ascii_lowercase()
                .contains("referrer-policy: no-referrer"),
            "{page}"
        );
        // A real sign-in: a wrong guess leaves it waiting; its own state
        // reaches the exchange (the stand-in refuses) and is used up.
        let url = state
            .openrouter
            .as_ref()
            .unwrap()
            .start_sign_in(state.port)
            .unwrap();
        let live = url
            .split("state=")
            .nth(1)
            .unwrap()
            .split('&')
            .next()
            .unwrap();
        let (status, page) =
            get_page(state.port, "/openrouter/callback?code=c&state=wrong", &own).await;
        assert_eq!(status, 400);
        assert!(page.contains("isn't valid any more"), "{page}");
        let (status, page) = get_page(
            state.port,
            &format!("/openrouter/callback?code=c&state={live}"),
            &own,
        )
        .await;
        assert_eq!(status, 400);
        assert!(page.contains("didn't accept this sign-in"), "{page}");
        let (status, page) = get_page(
            state.port,
            &format!("/openrouter/callback?code=c&state={live}"),
            &own,
        )
        .await;
        assert_eq!(status, 400, "single use: {page}");
    }

    #[tokio::test]
    async fn signing_out_forgets_the_key_and_prefs_are_the_home_computers() {
        let tmp = tempfile::tempdir().unwrap();
        let (state, _, secrets) = signed_in_state(tmp.path()).await;
        let home_computer = state.home_computer_viewer();
        let (out, _rx) = mpsc::channel(4);
        let mut client = Client::with_visible(
            home_computer.clone(),
            state.hub.visible_ids(&home_computer),
            assistant_for(&state, &home_computer),
        );
        let prefs = oxbot_protocol::EnginePrefs {
            paid_fallback: false,
            ..oxbot_protocol::EnginePrefs::default()
        };
        let replies = handle(
            ClientMsg::SetEnginePrefs {
                prefs: prefs.clone(),
            },
            &state,
            &mut client,
            &out,
        )
        .await;
        assert!(replies.is_empty(), "{replies:?}");
        assert_eq!(state.hub.engine_prefs(), prefs);
        let replies = handle(ClientMsg::OpenRouterSignOut, &state, &mut client, &out).await;
        assert!(
            matches!(&replies[..], [ServerMsg::Notice { message, .. }] if message.contains("openrouter.ai/keys")),
            "{replies:?}"
        );
        assert!(oxbot_llm::SecretStore::load(&*secrets).unwrap().is_none());
        assert!(
            !state
                .engines_for(&home_computer)
                .openrouter
                .unwrap()
                .signed_in
        );
    }
}
