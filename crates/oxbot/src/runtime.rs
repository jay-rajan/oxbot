//! Starting and stopping a whole oxbot server: bots, history, browser and the
//! WebSocket. Shared by `oxbot serve` and the desktop app.

use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context as _;
use oxbot_browser::{CamoufoxTool, Tools, ToolsConfig};
use oxbot_core::engine::dev::{dev_env, dev_env_string};
use oxbot_core::{Home, Hub, HubConfig, Store, bot};
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::logs::LogRelay;
use crate::server::{self, AppControls, AppState};

/// Set to `1` to turn on developer tools (comparing AI models).
pub const DEV_TOOLS_ENV: &str = "OXBOT_DEV_TOOLS";
use crate::setup;

/// How to run the server.
#[derive(Debug, Clone)]
pub struct ServerOptions {
    /// Port on `127.0.0.1` (0 picks a free one).
    pub port: u16,
    /// Data folder; `None` uses `OXBOT_HOME` or the default.
    pub home: Option<Home>,
    /// Give bots a browser.
    pub browser: bool,
    /// The log relay to show in the apps.
    pub logs: Option<Arc<LogRelay>>,
    /// Dev mode: serve the built page from this folder, e.g. `ui-dist`
    /// (default: `OXBOT_UI_DIR`).
    pub ui_dir: Option<PathBuf>,
    /// What the desktop app lets the page control.
    pub app: Option<Arc<dyn AppControls>>,
    /// How to post Mac notifications; `None` picks the default (see
    /// [`crate::notify::pick`]).
    pub notifier: Option<Arc<dyn crate::notify::Notifier>>,
    /// The device door's port (0 picks a free one; default `OXBOT_DEVICE_PORT`,
    /// or its old name `OXBOT_GATE_PORT`, or 7879). `None` leaves the door
    /// out: `OXBOT_DEVICE_PORT=off`.
    pub device_port: Option<u16>,
    /// Devices reach this home over the internet (a cloud home), not over
    /// the Mac's network; `None`: the networks listed in Settings → devices.
    pub device_cloud: Option<crate::door::CloudAccess>,
    /// The service that keeps a cloud home's devices list (its accounts
    /// service); used only with `device_cloud`.
    pub device_registry: Option<Arc<dyn crate::door::DeviceRegistry>>,
    /// Where bots' programs run; `None`: the Mac's sandbox. A home on
    /// another system brings its own, held to the same rules.
    pub sandbox: Option<Arc<dyn oxbot_core::ProgramSandbox>>,
    /// Where the household's model key is kept; `None`: the Keychain (a
    /// test copy's key file, or test mode's stand-in).
    pub secrets: Option<Arc<dyn oxbot_llm::SecretStore>>,
    /// Where model requests go instead of `OpenRouter`, with a key its
    /// owner keeps current; `None`: `OpenRouter` with the kept key.
    pub model_service: Option<ModelService>,
    /// Where Explore's ready-made bots come from; `None`: the public repo.
    pub catalog: Option<Arc<dyn crate::ready_bots::CatalogSource>>,
}

/// A model service speaking `OpenRouter`'s API somewhere else, and the key
/// for it. Whoever made it keeps the key current (`KeyCell::set`).
#[derive(Clone)]
pub struct ModelService {
    /// Where requests go.
    pub endpoint: oxbot_llm::Endpoint,
    /// The key sent with them.
    pub key: oxbot_llm::KeyCell,
    /// Where the household's AI allowance and use are read (Settings →
    /// Usage, and pacing), in place of the service's `GET /key`: a cloud
    /// home asks accounts, which answers in shares, not dollars.
    pub usage: Option<Arc<dyn oxbot_core::Account>>,
}

impl std::fmt::Debug for ModelService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ModelService")
            .field("endpoint", &self.endpoint)
            .field("usage", &self.usage.is_some())
            .finish_non_exhaustive()
    }
}

impl ServerOptions {
    /// Defaults: the given port, browser on, the page from `OXBOT_UI_DIR`
    /// if set, otherwise built in.
    #[must_use]
    pub fn new(port: u16) -> Self {
        Self {
            port,
            home: None,
            browser: true,
            logs: None,
            ui_dir: dev_env("OXBOT_UI_DIR").map(PathBuf::from),
            app: None,
            notifier: None,
            device_port: device_port(device_port_setting().as_deref()),
            device_cloud: None,
            device_registry: None,
            sandbox: None,
            secrets: None,
            model_service: None,
            catalog: None,
        }
    }
}

/// `OXBOT_DEVICE_PORT`, or `OXBOT_GATE_PORT` (its name before the rename,
/// still read so existing setups keep working).
fn device_port_setting() -> Option<String> {
    std::env::var("OXBOT_DEVICE_PORT")
        .or_else(|_| std::env::var("OXBOT_GATE_PORT"))
        .ok()
}

/// The device door's port from `OXBOT_DEVICE_PORT`: a number, `off` for no
/// door at all, or unset for 7879.
fn device_port(setting: Option<&str>) -> Option<u16> {
    match setting.map(str::trim) {
        Some("off" | "no" | "none" | "false") => None,
        Some(port) => Some(port.parse().unwrap_or_else(|_| {
            tracing::warn!(port, "OXBOT_DEVICE_PORT isn't a port or `off`; using 7879");
            crate::door::DEFAULT_DEVICE_PORT
        })),
        None => Some(crate::door::DEFAULT_DEVICE_PORT),
    }
}

/// A running server. Call [`RunningServer::stop`] to shut it down cleanly
/// (it stops every bot's session, Codex and the shared Chrome; sign-ins
/// stay).
#[derive(Debug)]
pub struct RunningServer {
    /// Where it listens.
    pub addr: SocketAddr,
    /// The bots.
    pub hub: Arc<Hub>,
    /// Its data folder.
    pub home: Home,
    /// The device door, if this server has one.
    pub door: Option<Arc<crate::door::Door>>,
    /// Notify it to read the ready-made bots again now (e.g. on waking:
    /// a timer doesn't count time asleep).
    pub ready_bots_now: Arc<tokio::sync::Notify>,
    home_computer_key: String,
    stop: oneshot::Sender<()>,
    task: JoinHandle<std::io::Result<()>>,
}

impl RunningServer {
    /// The chat page's address with the home computer secret, e.g.
    /// `http://127.0.0.1:7878/#k=…`. Whoever opens it is the home computer: show it
    /// only in oxbot's own window or to the person at this Mac.
    #[must_use]
    pub fn page_url(&self) -> String {
        format!("http://{}/#k={}", self.addr, self.home_computer_key)
    }

    /// Stops serving, then stops the bots and the browser.
    pub async fn stop(self) {
        tracing::info!("shutting down");
        let _ = self.stop.send(());
        if let Some(door) = &self.door {
            door.stop().await;
        }
        if let Ok(Err(err)) = self.task.await {
            tracing::warn!(%err, "server stopped with an error");
        }
        self.hub.shutdown().await;
    }
}

/// Loads the bots from `OXBOT_HOME` (or the default data folder) and starts
/// serving on `127.0.0.1:<port>`.
///
/// # Errors
/// Fails if the data folder can't be read or the port is taken.
#[allow(
    clippy::too_many_lines,
    reason = "one straight list of what a server is made of"
)]
pub async fn start(options: ServerOptions) -> anyhow::Result<RunningServer> {
    let home = match options.home {
        Some(home) => home,
        None => Home::from_env().context("no data folder on this system; set OXBOT_HOME")?,
    };
    // Everything oxbot makes from here on is this Mac account's only, and
    // the data folder (made looser by an older oxbot) is tightened.
    private_by_default();
    home.make_private()
        .with_context(|| format!("couldn't make {} private", home.root().display()))?;
    bot::ensure_default(&home.bots_dir())?;
    let bots = bot::load_all(&home.bots_dir())?;
    // A database a newer oxbot upgraded is refused here, with what to do.
    let store = Store::open(&home.db_path())
        .with_context(|| format!("couldn't open {}", home.db_path().display()))?;
    // Programs started from here (codex, npm, the browser tool) look for
    // their tools on this PATH, which works when oxbot was opened from Finder.
    let path = setup::search_path();
    let path_env = vec![("PATH".to_owned(), path.clone())];
    // End-to-end test mode (`/pr_test`): sign-in windows stay hidden, the
    // person can be set, and test connections may say who they are. Debug
    // builds only, like every test setting (see `oxbot_engine::dev`).
    let e2e = oxbot_core::engine::dev::e2e();
    let built = BuiltIn::find(home.root());
    let camoufox = browser_tool(e2e, &built);
    let browser_ready = camoufox.as_ref().is_some_and(CamoufoxTool::available);
    let browser = options.browser.then(|| {
        Tools::new(ToolsConfig {
            env: path_env.clone(),
            camoufox: camoufox.clone(),
            mcp_override: fake_devtools(e2e),
            ..ToolsConfig::in_home(home.root())
        })
    });
    let wanted = SocketAddr::from((Ipv4Addr::LOCALHOST, options.port));
    let listener = tokio::net::TcpListener::bind(wanted)
        .await
        .with_context(|| format!("couldn't listen on {wanted}; is oxbot already running?"))?;
    let addr = listener.local_addr()?;
    let computer_name = server_name();
    // The household's OpenRouter account: its key from the Keychain (test
    // mode: the stand-in's, never the Keychain), shared with the model
    // clients through `openrouter.key_cell()`. It is read in the background
    // once the server runs (below).
    let openrouter = Arc::new(
        {
            let (endpoint, key) = match options.model_service.clone() {
                Some(service) => (service.endpoint, service.key),
                None => (
                    crate::openrouter_auth::endpoint(e2e)
                        .context("OXBOT_OPENROUTER_URL isn't usable")?,
                    oxbot_llm::KeyCell::loading(),
                ),
            };
            crate::openrouter_auth::OpenRouter::with_key(
                endpoint,
                key,
                options
                    .secrets
                    .clone()
                    .unwrap_or_else(|| crate::keychain::secret_store(home.root(), e2e)),
                format!("oxbot on {computer_name}"),
                !e2e,
            )
        }
        .context("couldn't set up the OpenRouter client")?,
    );
    let usage = options.model_service.as_ref().and_then(|s| s.usage.clone());
    if let Some(source) = &usage {
        openrouter.read_usage_from(Arc::clone(source));
    }
    let helper = mac_helper();
    // Small scripts run on oxbot's own Node.js (never one with libraries
    // elsewhere on the Mac, which their sandbox can't reach).
    let mut session_env = path_env;
    if let Some(tool) = &camoufox {
        session_env.push((
            // `oxbot_loop::tools::program::NODE_ENV`.
            "OXBOT_PROGRAM_NODE".to_owned(),
            tool.node.display().to_string(),
        ));
    }
    let config = HubConfig {
        browser,
        extra_env: session_env,
        mac: oxbot_core::attach::MacTools::with_helper(helper.clone()),
        e2e,
        // End-to-end tests' sites are stand-ins: no need to pace them.
        pace: if e2e {
            oxbot_core::Pace::NONE
        } else {
            oxbot_core::Pace::POLITE
        },
        // Bots show the person their plan before they browse. End-to-end
        // tests' scripted bots don't plan.
        plan_first: !e2e,
        // Task plans: only where the home is set up for them (a family
        // trying them; see `hub::tasks`).
        task_plans: std::env::var("OXBOT_TASK_PLANS").is_ok_and(|v| v.trim() == "1"),
        // Codex bots' tools, routing and meter (oxbot-loop), with the
        // household's key.
        openrouter: Some({
            let mut parts =
                oxbot_core::LoopParts::openrouter(openrouter.client(), openrouter.key_cell());
            parts.sandbox.clone_from(&options.sandbox);
            if usage.is_some() {
                parts.account.clone_from(&usage);
            }
            parts
        }),
        // Codex bots: their requests reach OpenRouter's Responses API
        // through oxbot's relay, on the same client and key.
        codex: Some(oxbot_core::CodexParts {
            upstream: Arc::new(openrouter.client().clone()),
            program: dev_env("OXBOT_CODEX").map(PathBuf::from),
            // The Codex inside the app runs, not one installed elsewhere.
            built_in: built_in_codex(&built),
        }),
        // Practice runs and test cases' files.
        data_dir: home.root().to_path_buf(),
        ai_from_service: options.model_service.is_some(),
        ..HubConfig::new(home.bots_dir())
    };
    let hub = Hub::new(bots, store, config);
    hub.start_codex().await;
    // Settings → Activity: oxbot's own calls to OpenRouter.
    openrouter.note_calls_to(&hub);

    let home_computer_key = crate::secret::home_computer_key(home.root())
        .context("couldn't make or read the home computer secret")?;
    let door_dir =
        crate::door::folder(home.root()).context("couldn't use the device door's folder")?;
    let door = options.device_port.map(|port| {
        if let Some(cloud) = options.device_cloud.clone() {
            return crate::door::Door::in_cloud(
                door_dir.clone(),
                port,
                computer_name.clone(),
                Arc::clone(&hub),
                cloud,
                options.device_registry.clone(),
            );
        }
        // Tests have no real network: they get a fixed one to allow.
        let probe = if e2e {
            crate::door::network::fixed_probe("e2e-network", "Test network")
        } else {
            crate::door::network::mac_probe()
        };
        crate::door::Door::new(
            door_dir.clone(),
            port,
            computer_name.clone(),
            Arc::clone(&hub),
            probe,
        )
    });
    // Tests name the home computer's person outright, as an account would.
    let (local_person, from_account) = dev_env_string("OXBOT_PERSON")
        .filter(|p| e2e && !p.trim().is_empty())
        .map_or_else(|| setup::local_person_from(&computer_name), |p| (p, true));
    // Chosen once (the first run), then found by id; renamed only to the
    // account's own name.
    if let Err(err) = hub.owner_person_from(&local_person, from_account) {
        tracing::warn!(%err, "couldn't choose the home computer's person yet");
    }
    let state = AppState {
        hub: Arc::clone(&hub),
        server_name: computer_name.clone(),
        started_ms: now_ms(),
        logs: options.logs,
        ui_dir: options.ui_dir,
        data_dir: home.root().to_owned(),
        app: options.app,
        local_person,
        e2e,
        search_path: path,
        setup: Arc::default(),
        browser_ready,
        door: door.clone(),
        home_computer_key: home_computer_key.clone(),
        notifier: crate::notify::pick(options.notifier, e2e),
        dictation: Arc::new(crate::dictation::Dictation::new(helper)),
        next_conn: Arc::default(),
        port: addr.port(),
        openrouter: Some(openrouter),
        dev_tools: std::env::var_os(DEV_TOOLS_ENV).is_some_and(|v| v == "1"),
        // Schedules run on time: the Mac stays awake on power while the
        // setting is on (test mode: a stand-in, never the real one).
        awake: crate::awake::KeepAwake::for_this_mac(hub.keep_awake_on(), e2e).map(Arc::new),
    };
    state.refresh_setup().await;
    load_key(&state);
    refresh_models_now_and_then(&state);
    let ready_bots_now = Arc::new(tokio::sync::Notify::new());
    refresh_ready_bots_now_and_then(&state, options.catalog.clone(), Arc::clone(&ready_bots_now));
    crate::notify::start(&state);
    // The door opens when the Mac is on an allowed network and a device is
    // paired, and keeps checking.
    if let Some(door) = &door {
        door.start(server::door_router(state.clone(), door)).await;
    }
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(server::serve(listener, state, async {
        let _ = stopped.await;
    }));
    tracing::info!(home = %home.root().display(), browser = options.browser, "oxbot is running: open http://{addr}");
    Ok(RunningServer {
        addr,
        hub,
        home,
        door,
        ready_bots_now,
        home_computer_key,
        stop,
        task,
    })
}

/// Files and folders this process makes are its account's alone (umask
/// 077), whatever the umask it was started with.
fn private_by_default() {
    rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o077));
}

/// Reads the kept `OpenRouter` key without holding anything up: a newly
/// built oxbot makes the Keychain ask the person first, and until they
/// answer, bots and Settings → General say so. Then the key's limits.
fn load_key(state: &AppState) {
    let state = state.clone();
    tokio::spawn(async move {
        if let Some(account) = state.openrouter.clone() {
            account.load_kept_key().await;
            state.openrouter_changed();
            if account.signed_in() {
                account.refresh_key_info().await;
                state.openrouter_changed();
            }
        }
    });
}

/// How often `OpenRouter`'s model list is read again.
const MODELS_EVERY: std::time::Duration = std::time::Duration::from_hours(6);

/// Reads `OpenRouter`'s model list (no key needed) at start if the kept
/// one is older than [`MODELS_EVERY`] or lacks the models' parameters,
/// then every [`MODELS_EVERY`]. Not in this crate's tests, which never
/// reach the network.
fn refresh_models_now_and_then(state: &AppState) {
    if cfg!(test) {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        let every_ms = i64::try_from(MODELS_EVERY.as_millis()).unwrap_or(i64::MAX);
        // A list kept by an older oxbot lacks each model's parameters:
        // read it again now.
        let fetched = state.hub.model_catalog().map_or(0, |(json, ms)| {
            let old = serde_json::from_str::<oxbot_llm::Catalog>(&json)
                .is_ok_and(|c| c.lacks_parameters());
            if old { 0 } else { ms }
        });
        let mut wait = std::time::Duration::from_millis(
            u64::try_from((fetched + every_ms - now_ms()).max(0)).unwrap_or(0),
        );
        loop {
            tokio::time::sleep(wait).await;
            if let Err(why) = state.refresh_models().await {
                tracing::warn!(why, "model list not refreshed");
            }
            wait = MODELS_EVERY;
        }
    });
}

/// Downloads Explore's ready-made bots at start, then every
/// [`crate::ready_bots::EVERY`], and tells open Explores. Not in this
/// crate's tests, which never reach the network.
fn refresh_ready_bots_now_and_then(
    state: &AppState,
    source: Option<Arc<dyn crate::ready_bots::CatalogSource>>,
    now: Arc<tokio::sync::Notify>,
) {
    if cfg!(test) {
        return;
    }
    let state = state.clone();
    tokio::spawn(async move {
        let http = crate::ready_bots::client();
        loop {
            // A failed read is tried again soon (at start the network may
            // not be up yet), not an hour later.
            let mut wait = crate::ready_bots::EVERY;
            match crate::ready_bots::refresh(&http, &state.data_dir, source.as_deref()).await {
                Ok(count) => {
                    tracing::info!(count, "ready-made bots up to date");
                    // Bots from Explore that kept a copy of its instructions
                    // take them from the catalog from now on.
                    state.hub.split_all_instructions();
                    // Made for each viewer on the way out.
                    state.hub.announce(oxbot_protocol::ServerMsg::ReadyBots { bots: Vec::new() });
                }
                Err(err) => {
                    tracing::warn!(%err, "ready-made bots not refreshed; trying again in 30 s");
                    wait = std::time::Duration::from_secs(30);
                }
            }
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = now.notified() => {}
            }
        }
    });
}

/// End-to-end tests only (`OXBOT_E2E=1`): the stand-in browser tool for
/// bots (`OXBOT_FAKE_DEVTOOLS`), with the reply script
/// (`OXBOT_FAKE_DT_SCRIPT`, else `OXBOT_FAKE_SCRIPT`) and log it reads.
fn fake_devtools(e2e: bool) -> Option<oxbot_browser::McpCommand> {
    if !e2e {
        return None;
    }
    let program = dev_env("OXBOT_FAKE_DEVTOOLS")?;
    let script =
        dev_env_string("OXBOT_FAKE_DT_SCRIPT").or_else(|| dev_env_string("OXBOT_FAKE_SCRIPT"));
    let env = script
        .map(|s| ("OXBOT_FAKE_SCRIPT".to_owned(), s))
        .into_iter()
        .chain(dev_env_string("OXBOT_FAKE_DT_LOG").map(|l| ("OXBOT_FAKE_DT_LOG".to_owned(), l)))
        .collect();
    Some(oxbot_browser::McpCommand {
        program: PathBuf::from(program),
        args: Vec::new(),
        env,
    })
}

/// Where oxbot's built-in tools are: its browser (driver and browser),
/// Codex and Node.js. An app with a pack list (`Resources/packs.json`)
/// takes exactly those packs (see [`crate::packs`]); a missing one is
/// logged, never swapped for something else. Otherwise (`oxbot serve`
/// from a checkout, `OXBOT_BUILT_IN_TOOLS` in tests, an app from before
/// packs) they're in one folder: `node`, `codex` and `camoufox` with the
/// browser inside it.
#[derive(Debug, Default)]
struct BuiltIn {
    /// Node.js's folder (`bin/node`).
    node: Option<PathBuf>,
    /// The `codex` program.
    codex: Option<PathBuf>,
    /// The browser's driver (`Resources/tools/camoufox`).
    driver: Option<PathBuf>,
    /// The browser's pack (holding `Camoufox.app`), when kept apart.
    browser: Option<PathBuf>,
    /// Found through a pack list: the browser must be its pack.
    packed: bool,
}

impl BuiltIn {
    fn find(data: &Path) -> Self {
        if let Some(dir) = dev_env("OXBOT_BUILT_IN_TOOLS") {
            return Self::in_folder(Path::new(&dir));
        }
        let Some(resources) = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.parent()?.join("Resources")))
        else {
            return Self::default();
        };
        match crate::packs::read_list(&resources) {
            Ok(Some(list)) => Self::from_packs(&list, data, &resources),
            Ok(None) => Self::in_folder(&resources.join("tools")),
            Err(err) => {
                tracing::error!(%err, "couldn't read the app's pack list; reinstall oxbot");
                Self::default()
            }
        }
    }

    fn in_folder(dir: &Path) -> Self {
        Self {
            node: Some(dir.join("node")),
            codex: Some(dir.join(oxbot_codex::binary::BUILT_IN)),
            driver: Some(dir.join("camoufox")),
            browser: None,
            packed: false,
        }
    }

    fn from_packs(list: &[crate::packs::Pack], data: &Path, resources: &Path) -> Self {
        use crate::packs::{BROWSER, CODEX, NODE};
        let (found, missing) =
            crate::packs::locate_all(list, &data.join("tools"), &resources.join("tools"));
        if missing.is_empty() {
            // This version has all it needs: other versions' packs can go.
            crate::update::tidy(list, &data.join("tools"));
        }
        for pack in missing {
            tracing::error!(pack = %pack.name, version = %pack.version, "a pack this oxbot runs with is missing; reinstall oxbot");
        }
        let at = |name: &str| {
            found
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, dir)| dir.clone())
        };
        Self {
            node: at(NODE),
            codex: at(CODEX).map(|dir| dir.join("bin/codex")),
            driver: Some(resources.join("tools/camoufox")),
            browser: at(BROWSER),
            packed: true,
        }
    }

    /// The browser, if all of it is here.
    fn browser_tool(&self) -> Option<CamoufoxTool> {
        if self.packed && self.browser.is_none() {
            return None;
        }
        let tool = CamoufoxTool {
            node: self.node.as_ref()?.join("bin/node"),
            bundle: self.driver.clone()?,
            browser: self.browser.clone(),
            headless: false,
            proxy: None,
        };
        tool.available().then_some(tool)
    }
}

/// oxbot's browser: the Camoufox built into oxbot.app (its driver, on the
/// app's Node.js, and the browser pack), or, in a debug build from a
/// checkout, the one `node scripts/camoufox/build.mjs` made. There is no
/// other browser to fall back to. End-to-end tests run it headless and
/// reach the test site through `OXBOT_E2E_PROXY`.
fn browser_tool(e2e: bool, built: &BuiltIn) -> Option<CamoufoxTool> {
    let found = built.browser_tool().or_else(|| {
        cfg!(debug_assertions)
            .then(CamoufoxTool::in_checkout)
            .flatten()
    });
    let Some(mut tool) = found else {
        tracing::warn!("oxbot's browser is missing; bots will go without one");
        return None;
    };
    tracing::info!(bundle = %tool.bundle.display(), browser = ?tool.browser, "using oxbot's browser");
    if e2e {
        tool.headless = true;
        tool.proxy = dev_env_string("OXBOT_E2E_PROXY");
    }
    Some(tool)
}

/// The Codex shipped with oxbot.app, logged. Without it (`oxbot serve`
/// from a checkout), Codex is looked for on the Mac.
fn built_in_codex(built: &BuiltIn) -> Option<PathBuf> {
    let found = built.codex.clone().filter(|p| p.is_file());
    if let Some(program) = &found {
        tracing::info!(codex = %program.display(), "using the Codex built into the app");
    } else {
        tracing::info!("no built-in Codex; looking for one on this Mac");
    }
    found
}

/// oxbot's Mac helper (`oxbot-mac`: video frames and dictation): next to
/// the program in oxbot.app, or built by `scripts/build-mac-helper.sh`
/// for `oxbot serve` from a checkout. `OXBOT_MAC_HELPER` names another
/// (tests, debug builds), and `OXBOT_MAC_HELPER=off` none.
fn mac_helper() -> Option<PathBuf> {
    let found = dev_env("OXBOT_MAC_HELPER").map_or_else(
        || {
            let exe = std::env::current_exe().ok()?;
            let dir = exe.parent()?;
            [
                dir.join("oxbot-mac"),
                dir.parent()?.join("mac-helper/oxbot-mac"),
            ]
            .into_iter()
            .find(|p| p.is_file())
        },
        |path| {
            let path = PathBuf::from(path);
            (path.as_os_str() != "off" && path.is_file()).then_some(path)
        },
    );
    if let Some(helper) = &found {
        tracing::info!(helper = %helper.display(), "video frames and dictation through the Mac helper");
    } else {
        tracing::info!("no Mac helper: video frames and dictation aren't available");
    }
    found
}

/// The Mac's name, for showing in the apps.
#[must_use]
pub fn server_name() -> String {
    std::process::Command::new("scutil")
        .args(["--get", "ComputerName"])
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "oxbot".to_owned())
}

/// Now, in ms since the Unix epoch.
#[must_use]
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_database_from_a_newer_oxbot_stops_the_start_with_a_clear_error() {
        let tmp = tempfile::tempdir().unwrap();
        let home = Home::new(tmp.path());
        drop(Store::open(&home.db_path()).unwrap());
        // As a newer oxbot would leave it.
        rusqlite::Connection::open(home.db_path())
            .unwrap()
            .execute_batch("PRAGMA user_version = 1000")
            .unwrap();
        let options = ServerOptions {
            home: Some(home),
            browser: false,
            device_port: None,
            ..ServerOptions::new(0)
        };
        let err = start(options).await.unwrap_err();
        let text = format!("{err:#}");
        assert!(text.contains("oxbot.db"), "{text}");
        assert!(text.contains("newer oxbot"), "{text}");
    }

    #[tokio::test]
    async fn starts_serves_the_page_and_stops() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let tmp = tempfile::tempdir().unwrap();
        let options = ServerOptions {
            home: Some(Home::new(tmp.path())),
            browser: false,
            device_port: None,
            ..ServerOptions::new(0)
        };
        let server = start(options).await.unwrap();
        assert!(
            tmp.path().join("bots/assistant").is_dir(),
            "default bot created"
        );
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode =
                |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(tmp.path()), 0o700, "the data folder is private");
            assert_eq!(mode(&tmp.path().join("bots")), 0o700);
            assert_eq!(mode(&tmp.path().join("oxbot.db")), 0o600);
        }

        let mut tcp = tokio::net::TcpStream::connect(server.addr).await.unwrap();
        tcp.write_all(
            format!(
                "GET / HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
                server.addr
            )
            .as_bytes(),
        )
        .await
        .unwrap();
        let mut page = String::new();
        tcp.read_to_string(&mut page).await.unwrap();
        assert!(page.contains("<title>oxbot</title>"));

        let addr = server.addr;
        server.stop().await;
        assert!(
            tokio::net::TcpStream::connect(addr).await.is_err(),
            "stopped listening"
        );
    }

    /// An app laid out as a release makes it: the driver inside, packs
    /// found through packs.json, in oxbot's folder or inside the app.
    #[test]
    fn an_app_finds_its_tools_through_its_packs() {
        use crate::packs::{self, Pack};
        let tmp = tempfile::tempdir().unwrap();
        let resources = tmp.path().join("oxbot.app/Contents/Resources");
        let data = tmp.path().join("data");
        let driver = resources.join("tools/camoufox");
        std::fs::create_dir_all(&driver).unwrap();
        for f in ["bundle.json", "runtime.mjs", "service.mjs", "mcp.mjs"] {
            std::fs::write(driver.join(f), "").unwrap();
        }
        let list = |name: &str, version: &str| Pack {
            name: name.into(),
            version: version.into(),
            sha256: String::new(),
            size: 0,
        };
        let (browser, codex, node) = (
            list(packs::BROWSER, "158-1"),
            list(packs::CODEX, "0.148.0"),
            list(packs::NODE, "24"),
        );
        // Node and Codex inside the app; the browser in oxbot's folder.
        for (pack, dir) in [
            (&node, resources.join("tools/node")),
            (&codex, resources.join("tools/codex")),
            (&browser, data.join("tools/browser-158-1")),
        ] {
            std::fs::create_dir_all(&dir).unwrap();
            packs::mark(&dir, pack).unwrap();
        }
        std::fs::create_dir_all(resources.join("tools/node/bin")).unwrap();
        std::fs::write(resources.join("tools/node/bin/node"), "").unwrap();
        std::fs::create_dir_all(data.join("tools/browser-158-1/Camoufox.app")).unwrap();
        let all = [browser.clone(), codex, node];
        let built = BuiltIn::from_packs(&all, &data, &resources);
        let tool = built.browser_tool().expect("the browser");
        assert_eq!(tool.bundle, driver);
        assert_eq!(tool.browser, Some(data.join("tools/browser-158-1")));
        assert_eq!(built.codex, Some(resources.join("tools/codex/bin/codex")));
        // Another browser version isn't taken for the one the app runs.
        let mut newer = all.clone();
        newer[0] = list(packs::BROWSER, "159-1");
        let built = BuiltIn::from_packs(&newer, &data, &resources);
        assert!(
            built.browser_tool().is_none(),
            "no browser, never another one"
        );
    }
}
