//! The device door: how phones and laptops (devices) reach the home computer.
//!
//! - It listens on port 7879, TLS only, with a certificate the home computer made for
//!   itself ([`identity`]). A device pins that certificate's fingerprint, which
//!   it got from the pairing QR code.
//! - Pairing: Settings → devices shows a one-time code and its QR code for a
//!   chosen person ([`pairing`]). The device sends it to `POST /pair` and gets
//!   a key back. Every other request needs that key ([`http`]); the home computer
//!   keeps only its hash, and a device always acts as its person.
//! - It's open only while the Mac is on a network the home computer listed in
//!   Settings → devices ([`network`]), and only while a device is paired or a
//!   code is showing. It checks every 30 seconds and whenever something
//!   changes, and only devices with local addresses get in ([`listener`]).
//! - While open, it tells the network where it is (mDNS `_oxbot._tcp`), so
//!   a device finds the home computer after its address changes ([`discovery`]).

pub mod discovery;
pub mod http;
pub mod identity;
pub mod listener;
pub mod network;
pub mod pairing;
pub mod registry;

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::time::Duration;

use anyhow::Context as _;
use axum::Router;
use oxbot_core::{Hub, HubError, Viewer};
use oxbot_protocol::{
    DeviceInfo, DoorNetwork, DoorState, PairReply, PairRequest, PairingCode, ServerMsg,
};
use tokio::net::TcpListener;
use tokio::sync::{broadcast, watch};

pub use http::DeviceAuth;
pub use identity::Identity;
pub use network::{CloudAccess, Probe};
pub use registry::{DeviceRegistry, PassHolder, Pending};

use pairing::{Check, PairingCodes};

/// The device door's usual port.
pub const DEFAULT_DEVICE_PORT: u16 = 7879;

/// The device door's folder in `data_dir` (its certificate), this
/// account's only (0700). It was `gate` before the rename; that folder is
/// moved here once.
///
/// # Errors
/// Fails if the old folder is there and can't be moved.
pub fn folder(data_dir: &std::path::Path) -> std::io::Result<PathBuf> {
    let dir = data_dir.join("door");
    oxbot_device::move_old_name(&data_dir.join("gate"), &dir)?;
    oxbot_core::home::restrict(&dir, oxbot_core::home::PRIVATE_DIR)?;
    Ok(dir)
}
/// How often the door checks which network the Mac is on.
const CHECK_EVERY: Duration = Duration::from_secs(30);
/// Sent on the removals channel to close every device's connection (the door
/// closed).
pub const EVERY_DEVICE: &str = "*";

/// Why pairing failed, as the device is told.
#[derive(Debug, PartialEq, Eq)]
pub enum PairError {
    /// No code is showing on the home computer, or it ran out.
    NoCode,
    /// Wrong code.
    WrongCode,
    /// This device guessed wrong too often and has to wait.
    TooManyTries,
    /// Something went wrong on the home computer.
    HomeComputer(String),
}

impl std::error::Error for PairError {}

impl std::fmt::Display for PairError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoCode => f.write_str(
                "No pairing code is showing on the home computer, or it ran out. Make a new one in Settings → Devices.",
            ),
            Self::WrongCode => f.write_str("That code isn't right. Check it and try again."),
            Self::TooManyTries => f.write_str(
                "That code was wrong too many times from this device. Wait 10 minutes, then try again.",
            ),
            Self::HomeComputer(why) => write!(f, "The home computer couldn't pair just now: {why}"),
        }
    }
}

/// The door while it's open.
struct Open {
    addr: SocketAddr,
    stop: watch::Sender<bool>,
    mdns: Option<mdns_sd::ServiceDaemon>,
}

impl Drop for Open {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
        if let Some(mdns) = self.mdns.take() {
            let _ = mdns.shutdown();
        }
    }
}

/// The device door. One per home computer.
pub struct Door {
    dir: PathBuf,
    port: u16,
    /// The Mac's name: what phones see unless the home computer picked another.
    mac_name: String,
    hub: Arc<Hub>,
    probe: Probe,
    identity: Mutex<Option<Arc<Identity>>>,
    codes: Mutex<PairingCodes>,
    settings: Mutex<network::Settings>,
    /// The network the Mac is on, as last checked.
    here: Mutex<Option<DoorNetwork>>,
    /// Held while opening or closing, so two at once can't race.
    open: tokio::sync::Mutex<Option<Open>>,
    /// Where it listens while open (readable without waiting).
    addr: Mutex<Option<SocketAddr>>,
    /// The page and WebSocket routes it serves, from [`Door::start`].
    router: Mutex<Option<Router>>,
    /// Device id → open connections.
    online: Mutex<HashMap<String, usize>>,
    /// When a device last connected or sent anything (see [`Door::heard`]).
    heard: Mutex<Option<std::time::Instant>>,
    /// Device ids that were just removed (or [`EVERY_DEVICE`]); their
    /// connections close.
    removed: broadcast::Sender<String>,
    /// What the home computer was last told, to tell it only about changes.
    told: Mutex<Option<DoorState>>,
    watcher: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// Devices reach it over the internet (a cloud home).
    cloud: Option<CloudAccess>,
    /// The service that keeps the list of a cloud home's devices.
    registry: Option<Arc<dyn DeviceRegistry>>,
}

impl std::fmt::Debug for Door {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Door")
            .field("dir", &self.dir)
            .field("port", &self.port)
            .field("addr", &*lock(&self.addr))
            .finish_non_exhaustive()
    }
}

/// A device's name as it says, cleaned up: no control characters, at most
/// 60 characters, "Device" when empty.
fn device_name(said: &str) -> String {
    let name: String = said
        .split(char::is_control)
        .collect::<String>()
        .trim()
        .chars()
        .take(60)
        .collect();
    if name.is_empty() {
        "Device".to_owned()
    } else {
        name
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Door {
    /// A closed door keeping its certificate and settings in `dir`, that
    /// listens on `port` (0 picks a free one) when open. `probe` says which
    /// network the Mac is on ([`network::mac_probe`] for the real one).
    #[must_use]
    pub fn new(
        dir: PathBuf,
        port: u16,
        mac_name: impl Into<String>,
        hub: Arc<Hub>,
        probe: Probe,
    ) -> Arc<Self> {
        Self::build(dir, port, mac_name.into(), hub, probe, None, None)
    }

    /// A closed door like [`Door::new`] for a home devices reach over the
    /// internet (see [`CloudAccess`]), with the service that keeps its
    /// devices' list, if any (see [`DeviceRegistry`]).
    #[must_use]
    pub fn in_cloud(
        dir: PathBuf,
        port: u16,
        mac_name: impl Into<String>,
        hub: Arc<Hub>,
        cloud: CloudAccess,
        registry: Option<Arc<dyn DeviceRegistry>>,
    ) -> Arc<Self> {
        let probe = network::fixed_probe(&cloud.id, &cloud.label);
        Self::build(
            dir,
            port,
            mac_name.into(),
            hub,
            probe,
            Some(cloud),
            registry,
        )
    }

    fn build(
        dir: PathBuf,
        port: u16,
        mac_name: String,
        hub: Arc<Hub>,
        probe: Probe,
        cloud: Option<CloudAccess>,
        registry: Option<Arc<dyn DeviceRegistry>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            settings: Mutex::new(network::Settings::load(&dir)),
            dir,
            port,
            mac_name,
            hub,
            probe,
            identity: Mutex::new(None),
            codes: Mutex::new(PairingCodes::default()),
            here: Mutex::new(None),
            open: tokio::sync::Mutex::new(None),
            addr: Mutex::new(None),
            router: Mutex::new(None),
            online: Mutex::new(HashMap::new()),
            heard: Mutex::new(None),
            removed: broadcast::channel(16).0,
            told: Mutex::new(None),
            watcher: Mutex::new(None),
            cloud,
            registry,
        })
    }

    /// Starts watching the network and opens the door when it should be:
    /// serving `router` (the page and WebSocket) to paired devices.
    pub async fn start(self: &Arc<Self>, router: Router) {
        *lock(&self.router) = Some(router);
        // Homes paired before one device per person: only the newest stays.
        self.forget_older_devices();
        self.refresh().await;
        let door: Weak<Self> = Arc::downgrade(self);
        let watcher = tokio::spawn(async move {
            loop {
                tokio::time::sleep(CHECK_EVERY).await;
                let Some(door) = door.upgrade() else { return };
                door.refresh().await;
            }
        });
        if let Some(old) = lock(&self.watcher).replace(watcher) {
            old.abort();
        }
    }

    /// Closes the door for good (on shutdown).
    pub async fn stop(&self) {
        if let Some(watcher) = lock(&self.watcher).take() {
            watcher.abort();
        }
        lock(&self.router).take();
        self.close_now().await;
    }

    fn identity(&self) -> anyhow::Result<Arc<Identity>> {
        let mut id = lock(&self.identity);
        if let Some(id) = id.as_ref() {
            return Ok(Arc::clone(id));
        }
        let made = Arc::new(Identity::load_or_create(&self.dir)?);
        *id = Some(Arc::clone(&made));
        Ok(made)
    }

    /// The certificate fingerprint devices pin.
    ///
    /// # Errors
    /// Fails if the certificate can't be loaded or made.
    pub fn fingerprint(&self) -> anyhow::Result<String> {
        Ok(self.identity()?.fingerprint.clone())
    }

    /// Where the door listens, while open.
    #[must_use]
    pub fn addr(&self) -> Option<SocketAddr> {
        *lock(&self.addr)
    }

    /// The name phones see.
    #[must_use]
    pub fn name(&self) -> String {
        lock(&self.settings)
            .name()
            .map_or_else(|| self.mac_name.clone(), str::to_owned)
    }

    /// The door as Settings → devices shows it.
    #[must_use]
    pub fn state(&self) -> DoorState {
        let why = if self.addr().is_some() {
            String::new()
        } else {
            self.wanted().1
        };
        self.state_with(why)
    }

    fn state_with(&self, why: String) -> DoorState {
        let here = lock(&self.here).clone();
        let networks = lock(&self.settings).networks(here.as_ref());
        let name = self.name();
        DoorState {
            open: self.addr().is_some(),
            why,
            networks,
            current: here.map(|h| DoorNetwork { here: true, ..h }),
            name,
        }
    }

    /// Whether phones may use network `id`: a listed one, or a cloud home's.
    fn allows(&self, id: &str) -> bool {
        self.cloud.as_ref().is_some_and(|c| c.id == id) || lock(&self.settings).allows(id)
    }

    /// Whether the door should be open now, and if not, why.
    fn wanted(&self) -> (bool, String) {
        let here = lock(&self.here).clone();
        let Some(here) = here else {
            let why = if network::router_hidden() {
                "macOS is hiding the home network from oxbot, so phones can't connect. Turn on oxbot in System Settings → Privacy & Security → Local Network, then try again."
            } else {
                "oxbot can't tell which network the home computer is on, so phones can't connect. Check that Wi-Fi or Ethernet is connected."
            };
            return (false, why.to_owned());
        };
        if !self.allows(&here.id) {
            return (
                false,
                format!(
                    "Phones can't connect: the home computer is on {}, which isn't in the list below.",
                    here.label
                ),
            );
        }
        // If the database can't say, keep phones in rather than shut them out.
        let paired = self.hub.devices().map_or(true, |g| !g.is_empty());
        // With a registry, a device may come with its pass at any time.
        if !paired
            && self.registry.is_none()
            && !lock(&self.codes).is_showing(crate::runtime::now_ms())
        {
            return (false, "No phones are paired yet.".to_owned());
        }
        (true, String::new())
    }

    /// Checks which network the Mac is on, then opens or closes the door to
    /// match. Returns the door's state.
    pub async fn refresh(&self) -> DoorState {
        let probe = Arc::clone(&self.probe);
        let here = tokio::task::spawn_blocking(move || probe())
            .await
            .ok()
            .flatten();
        *lock(&self.here) = here;
        self.apply().await
    }

    /// Opens or closes the door to match the settings and the network last
    /// checked, and tells the home computer if anything changed.
    async fn apply(&self) -> DoorState {
        let (want, mut why) = self.wanted();
        if want {
            if let Err(err) = self.open_now().await {
                tracing::warn!("{err:#}");
                why = format!("The door couldn't open: {err:#}");
            }
        } else {
            self.close_now().await;
        }
        let state = self.state_with(why);
        let changed = lock(&self.told).as_ref() != Some(&state);
        if changed {
            *lock(&self.told) = Some(state.clone());
            self.hub.announce(ServerMsg::Door(state.clone()));
        }
        state
    }

    async fn open_now(&self) -> anyhow::Result<SocketAddr> {
        let mut open = self.open.lock().await;
        if let Some(open) = open.as_ref() {
            return Ok(open.addr);
        }
        let router = lock(&self.router)
            .clone()
            .context("the device door isn't started")?;
        let identity = self.identity()?;
        let tls = identity.tls()?;
        let tcp = TcpListener::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, self.port)))
            .await
            .with_context(|| format!("couldn't open the device door on port {}", self.port))?;
        let (stop, stopped) = watch::channel(false);
        // A cloud home's devices come from anywhere on the internet.
        let any_address = self.cloud.is_some();
        let listener = listener::TlsListener::start(tcp, tls, stopped.clone(), any_address)?;
        let addr = axum::serve::Listener::local_addr(&listener)?;
        tokio::spawn(async move {
            let mut stopped = stopped;
            let served = axum::serve(
                listener,
                router.into_make_service_with_connect_info::<listener::ConnBytes>(),
            )
            .with_graceful_shutdown(async move {
                let _ = stopped.wait_for(|s| *s).await;
            })
            .await;
            if let Err(err) = served {
                tracing::warn!(%err, "the device door stopped with an error");
            }
        });
        // Only once it's really listening, so a failed open leaves nothing behind.
        // In the cloud, nobody on this network looks for it.
        let mdns = if self.cloud.is_some() {
            None
        } else {
            discovery::advertise(&self.name(), addr.port(), &identity.fingerprint)
        };
        *open = Some(Open { addr, stop, mdns });
        *lock(&self.addr) = Some(addr);
        tracing::info!(%addr, "the device door is open");
        Ok(addr)
    }

    async fn close_now(&self) {
        let mut open = self.open.lock().await;
        if open.take().is_some() {
            *lock(&self.addr) = None;
            // Phones connected through it are on their own now.
            let _ = self.removed.send(EVERY_DEVICE.to_owned());
            tracing::info!("the device door is closed");
        }
    }

    /// Lets phones use the network the Mac is on now.
    ///
    /// # Errors
    /// The Mac's network can't be told, or the setting can't be saved.
    pub async fn add_network(&self) -> anyhow::Result<DoorState> {
        self.refresh().await;
        let here = lock(&self.here)
            .clone()
            .context("oxbot can't tell which network the home computer is on. Check that Wi-Fi or Ethernet is connected.")?;
        if lock(&self.settings).add(&here)? {
            tracing::info!(network = here.label, "phones may use a network");
        }
        Ok(self.apply().await)
    }

    /// Stops letting phones use network `id`.
    ///
    /// # Errors
    /// The setting can't be saved.
    pub async fn remove_network(&self, id: &str) -> anyhow::Result<DoorState> {
        if lock(&self.settings).remove(id)? {
            tracing::info!("phones may no longer use a network");
        }
        Ok(self.apply().await)
    }

    /// Sets the name phones see (empty: the Mac's name).
    ///
    /// # Errors
    /// The setting can't be saved.
    pub async fn set_name(&self, name: &str) -> anyhow::Result<DoorState> {
        lock(&self.settings).set_name(Some(name))?;
        // Announce the new name, without dropping anyone.
        if let Some(open) = self.open.lock().await.as_mut() {
            if let Some(old) = open.mdns.take() {
                let _ = old.shutdown();
            }
            if self.cloud.is_none() {
                open.mdns =
                    discovery::advertise(&self.name(), open.addr.port(), &self.fingerprint()?);
            }
        }
        Ok(self.apply().await)
    }

    /// Shows a new pairing code for `person` (made safe, see
    /// [`Hub::device_person`]), opening the door.
    ///
    /// # Errors
    /// The name isn't usable, phones may not use this network, or the door
    /// can't open.
    pub async fn start_pairing(&self, person: &str) -> anyhow::Result<PairingCode> {
        let (person, person_id) = self.hub.device_pick(person)?;
        self.refresh().await;
        let here = lock(&self.here).clone();
        anyhow::ensure!(
            here.is_some_and(|h| self.allows(&h.id)),
            "Phones can't use the network the home computer is on yet. Add it under “Networks phones can use” first."
        );
        let (code, expires_ms) =
            lock(&self.codes).show_for(&person, person_id, crate::runtime::now_ms());
        let state = self.apply().await;
        let Some(addr) = self.addr() else {
            lock(&self.codes).cancel();
            anyhow::bail!("{}", state.why);
        };
        let link = oxbot_device::PairLink {
            home_computer: oxbot_device::HomeComputer {
                hosts: self
                    .cloud
                    .as_ref()
                    .map_or_else(|| discovery::lan_hosts(addr.port()), |c| c.hosts.clone()),
                wake: self.cloud.as_ref().and_then(|c| c.wake.clone()),
                fingerprint: self.fingerprint()?,
                name: self.name(),
            },
            code: code.clone(),
        }
        .to_link();
        let qr_svg = pairing::qr_svg(&link)?;
        tracing::info!("showing a device pairing code");
        Ok(PairingCode {
            person,
            code: pairing::display_code(&code),
            link,
            qr_svg,
            expires_ms,
        })
    }

    /// Stops showing the pairing code (and closes the door if no device is
    /// paired).
    pub async fn cancel_pairing(&self) {
        lock(&self.codes).cancel();
        self.apply().await;
    }

    /// Checks the code a device at `from` typed and pairs it: a new device
    /// record and its key. With a registry, the device is registered there
    /// too (and gets its wake key), and a pass from the registry works in
    /// place of a code.
    ///
    /// # Errors
    /// No code showing, the wrong code, too many wrong codes from `from`,
    /// the registry refusing, or the database failing.
    pub async fn pair(&self, req: &PairRequest, from: IpAddr) -> Result<PairReply, PairError> {
        let id = format!("g-{}", uuid::Uuid::new_v4().simple());
        let device = device_name(&req.device);
        if let Some(registry) = self.registry.clone()
            && registry::is_pass(&req.code)
        {
            let holder = registry
                .redeem(&req.code, &id, &device)
                .await
                .map_err(|e| {
                    tracing::warn!(%e, "couldn't check a pairing pass");
                    PairError::HomeComputer("its accounts service didn't answer".to_owned())
                })?
                .ok_or(PairError::WrongCode)?;
            tracing::info!(owner = holder.owner, "a device paired with a pass");
            if holder.owner {
                let owner = self
                    .hub
                    .owner_signed_in(&holder.person)
                    .map_err(|e| PairError::HomeComputer(e.to_string()))?;
                return self.paired(id, Some(&owner), &holder.person, &device, None);
            }
            return self.paired(id, None, &holder.person, &device, None);
        }
        let (check, person_id) =
            lock(&self.codes).check_for(&req.code, from, crate::runtime::now_ms());
        let person = match check {
            Check::Paired(person) => person,
            Check::NoCode => return Err(PairError::NoCode),
            Check::Blocked => {
                tracing::warn!(%from, "a device guessed pairing codes wrong too often; it waits");
                return Err(PairError::TooManyTries);
            }
            Check::Wrong { closed } => {
                if closed {
                    tracing::warn!(
                        "a pairing code was guessed wrong too often; it stopped working"
                    );
                    self.hub.announce(ServerMsg::PairingClosed);
                }
                return Err(PairError::WrongCode);
            }
        };
        // Registered before the device is kept: without a wake key from
        // the registry it couldn't wake the home later.
        let wake_key = match &self.registry {
            Some(registry) => registry.joined(&id, &person, &device).await.map_err(|e| {
                tracing::warn!(%e, "couldn't register a device with the accounts service");
                PairError::HomeComputer("its accounts service didn't answer".to_owned())
            })?,
            None => None,
        };
        self.paired(id, person_id.as_ref(), &person, &device, wake_key)
    }

    /// Keeps the newly paired device `id` for `person` (by id when picked
    /// as the code was shown; else by name, someone new made now) and makes
    /// its key.
    fn paired(
        &self,
        id: String,
        person_id: Option<&oxbot_core::id::PersonId>,
        person: &str,
        device: &str,
        wake_key: Option<String>,
    ) -> Result<PairReply, PairError> {
        let key = crate::secret::random_hex::<32>();
        let key_hash = oxbot_device::fingerprint(key.as_bytes());
        let device = match person_id {
            Some(person) => self.hub.add_device_for(&id, person, device, &key_hash),
            None => self.hub.add_device(&id, person, device, &key_hash),
        }
        .map_err(|e| PairError::HomeComputer(e.to_string()))?;
        tracing::info!(device = device.id, "a device paired");
        // One device per person: this one replaces their older ones.
        self.forget_older_devices();
        self.hub.announce(ServerMsg::PairingClosed);
        self.announce_devices();
        Ok(PairReply {
            id,
            // Their name as it is now.
            person: device.person,
            home_computer: self.name(),
            key,
            wake_key,
        })
    }

    /// Unpairs every device that isn't its person's newest, closing their
    /// connections.
    fn forget_older_devices(&self) {
        match self.hub.keep_newest_devices() {
            Ok(gone) => {
                for id in gone {
                    tracing::info!(
                        device = id,
                        "an older device of the same person was removed"
                    );
                    self.tell_registry_removed(&id);
                    let _ = self.removed.send(id);
                }
            }
            Err(e) => tracing::warn!(%e, "couldn't remove older devices"),
        }
    }

    /// The paired device holding `key`, if any.
    ///
    /// # Errors
    /// The database failed: that's "try again", not "not paired".
    pub fn check_key(&self, key: &str) -> Result<Option<(DeviceInfo, Viewer)>, HubError> {
        if !crate::secret::usable(key) {
            return Ok(None);
        }
        self.hub
            .device_viewer_by_key(&oxbot_device::fingerprint(key.as_bytes()))
    }

    /// Every paired device, with who's connected now.
    #[must_use]
    pub fn devices(&self) -> Vec<DeviceInfo> {
        let online = lock(&self.online);
        let mut devices = self.hub.devices().unwrap_or_default();
        for device in &mut devices {
            device.online = online.get(&device.id).is_some_and(|n| *n > 0);
        }
        devices
    }

    /// Notes that a device connected or sent something: someone is using
    /// the home now.
    pub fn heard(&self) {
        *lock(&self.heard) = Some(std::time::Instant::now());
    }

    /// Whether a device connected or sent anything within `within`. A
    /// connection left open on a screen nobody touches (a tab, or a phone
    /// that keeps its connection in the background) goes quiet, and
    /// doesn't keep a cloud home awake (`idle.rs` in oxbot-cloud).
    #[must_use]
    pub fn heard_within(&self, within: Duration) -> bool {
        lock(&self.heard).is_some_and(|at| at.elapsed() < within)
    }

    /// Tells the home computer's clients the devices list.
    pub fn announce_devices(&self) {
        self.hub.announce(ServerMsg::Devices {
            devices: self.devices(),
        });
    }

    /// Unpairs a device and closes its connections (and the door, if it was
    /// the last one).
    ///
    /// # Errors
    /// Fails if the database does.
    pub async fn remove(&self, id: &str) -> anyhow::Result<()> {
        let removed = self.hub.remove_device(id)?;
        anyhow::ensure!(removed, "That device isn't paired.");
        self.tell_registry_removed(id);
        let _ = self.removed.send(id.to_owned());
        tracing::info!(device = id, "a device was removed");
        self.announce_devices();
        self.apply().await;
        Ok(())
    }

    /// Tells the registry (if any) that device `id` is gone, in the
    /// background. If it can't be told now, the home's next sync with it
    /// catches up.
    fn tell_registry_removed(&self, id: &str) {
        let (Some(registry), Ok(rt)) =
            (self.registry.clone(), tokio::runtime::Handle::try_current())
        else {
            return;
        };
        let id = id.to_owned();
        rt.spawn(async move {
            if let Err(e) = registry.removed(&id).await {
                tracing::warn!(%e, device = id, "couldn't tell the accounts service a device was removed");
            }
        });
    }

    /// Hears about removed devices (each connection listens for its own, and
    /// for [`EVERY_DEVICE`]).
    #[must_use]
    pub fn removals(&self) -> broadcast::Receiver<String> {
        self.removed.subscribe()
    }

    /// Marks device `id` as connected until the guard is dropped, however the
    /// connection ends. With its connection's byte counts, the connection
    /// is also noted in Settings → Activity (for `person`, the device's).
    #[must_use]
    pub fn online(
        self: &Arc<Self>,
        id: &str,
        person: Option<&oxbot_core::id::PersonId>,
        bytes: Option<listener::ConnBytes>,
    ) -> Online {
        self.heard();
        self.set_online(id, true);
        let noted = bytes.and_then(|bytes| {
            let device = self.devices().into_iter().find(|g| g.id == id)?;
            let network = lock(&self.here)
                .as_ref()
                .map(|h| h.label.clone())
                .unwrap_or_default();
            let visit = self.hub.device_connected(&device, person, &network)?;
            let start = (bytes.written(), bytes.read());
            Some(Noted {
                visit,
                bytes,
                start,
            })
        });
        Online {
            door: Arc::clone(self),
            id: id.to_owned(),
            noted,
        }
    }

    fn set_online(&self, id: &str, connected: bool) {
        {
            let mut online = lock(&self.online);
            let n = online.entry(id.to_owned()).or_default();
            if connected {
                *n += 1;
            } else {
                *n = n.saturating_sub(1);
            }
        }
        self.announce_devices();
    }
}

/// A device's connection, counted as online while this lives.
#[derive(Debug)]
pub struct Online {
    door: Arc<Door>,
    id: String,
    noted: Option<Noted>,
}

/// A connection's row in Settings → Activity, and its byte counts when it
/// began.
#[derive(Debug)]
struct Noted {
    visit: oxbot_core::DeviceVisit,
    bytes: listener::ConnBytes,
    /// (written, read) when the row was made.
    start: (u64, u64),
}

impl Drop for Online {
    fn drop(&mut self) {
        self.door.set_online(&self.id, false);
        if let Some(n) = self.noted.take() {
            // Up: what the home computer sent the device.
            let up = n.bytes.written().saturating_sub(n.start.0);
            let down = n.bytes.read().saturating_sub(n.start.1);
            self.door.hub.device_disconnected(&n.visit, up, down);
        }
    }
}
