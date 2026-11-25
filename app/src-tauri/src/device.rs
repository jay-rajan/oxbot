//! oxbot on a phone: always a device, never the home computer.
//!
//! The window shows `device.html` (bundled). Unpaired, it offers to scan the
//! home computer's QR code. Paired, it asks this module for the home computer's page and
//! shows it, with `window.oxbotDevice` standing in for the WebSocket: the
//! page's messages travel through [`oxbot_device`]'s TLS link, pinned to the
//! home computer's certificate. The page never holds the key and the phone opens no
//! ports.
//!
//! Away from home, the app shows the last copy of the home computer's page and the
//! phone's own copy of its chats ([`oxbot_device::copy`]), read-only, until
//! the home computer can be reached again.
//!
//! Web links open in the phone's browser, never in the app's window.
//!
//! A rented computer (oxbot's cloud): the owner signs in with their email
//! instead of scanning a code ([`oxbot_device::cloud`]); the answer pairs
//! like a scanned code.

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::Context as _;
use futures_util::{SinkExt as _, StreamExt as _};
use oxbot_device::cloud::SignIn;
use oxbot_device::copy::ChatCopy;
use oxbot_device::{DeviceError, Message, PairLink, Paired};
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager as _, State};

use crate::links::{self, Link};
use tokio::sync::{Mutex, mpsc};

/// How often the link checks the home computer is still there.
const HEARTBEAT: std::time::Duration = std::time::Duration::from_secs(15);
/// How long without a word from the home computer before the link counts as lost.
const SILENCE: std::time::Duration = std::time::Duration::from_secs(35);

/// The app's window. On a Mac (the phone window, for testing) it has its
/// own name, which the Mac app's own window never has.
#[cfg(mobile)]
const WINDOW: &str = "main";
#[cfg(desktop)]
const WINDOW: &str = "phone";

/// oxbot's accounts service (sign-in for a rented computer). A build can
/// point elsewhere with `OXBOT_ACCOUNTS_URL` (a dev cloud); so can the
/// phone window when it starts.
fn accounts_url() -> String {
    #[cfg(desktop)]
    if let Ok(url) = std::env::var("OXBOT_ACCOUNTS_URL") {
        return url;
    }
    option_env!("OXBOT_ACCOUNTS_URL")
        .unwrap_or("https://oxbot-accounts-1041415695754.northamerica-northeast2.run.app")
        .to_owned()
}

/// What the app keeps: the pairing, the open link if any, and the chat copy.
#[derive(Default)]
struct Device {
    paired: Mutex<Option<Paired>>,
    link: Mutex<Option<mpsc::Sender<String>>>,
    copy: std::sync::Mutex<Option<ChatCopy>>,
    /// Held while the Records copies are brought up to date: one at a time.
    syncing: Mutex<()>,
    /// Whether the page now open has been given the phone's copy of the
    /// chats (once per page: a reconnect asks only for what's newer).
    chats_shown: std::sync::atomic::AtomicBool,
    /// Signed in to the cloud but not yet paired (the computer couldn't be
    /// reached): kept to try again, in memory only. The pass in it lasts an
    /// hour and works once.
    signed_in: Mutex<Option<PairLink>>,
}

/// The phone's copies of the family's Records ([`oxbot_device::records`]).
const RECORDS_DIR: &str = "records";

/// The saved pairing's format. A newer app reads older versions.
const SAVED_VERSION: u32 = 1;

/// The saved pairing's file, and its name before the rename (moved once).
const SAVED_FILE: &str = "home-computer.json";
const OLD_SAVED_FILE: &str = "farm.json";

/// [`SAVED_FILE`]: the pairing, with its format's version.
#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    paired: Paired,
}

/// What the page is told about the pairing.
#[derive(Debug, Clone, Serialize)]
struct Status {
    home_computer: String,
    person: String,
}

/// The home computer's page, and whether it's the copy from last time (the home computer
/// can't be reached).
#[derive(Debug, Clone, Serialize)]
struct Page {
    html: String,
    cached: bool,
}

impl From<&Paired> for Status {
    fn from(p: &Paired) -> Self {
        Self {
            home_computer: p.home_computer.name.clone(),
            person: p.person.clone(),
        }
    }
}

/// What the link tells the page.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Wire {
    /// Connected to the home computer.
    Open,
    /// A message from the home computer (JSON text).
    Msg { text: String },
    /// The link closed. `unpaired`: the home computer removed this phone.
    Closed { reason: String, unpaired: bool },
}

/// A file in the app's private folder, which other apps can't read and
/// which isn't backed up (see the Android manifest).
fn data_path(app: &AppHandle, name: &str) -> anyhow::Result<PathBuf> {
    Ok(app
        .path()
        .app_data_dir()
        .context("no app data folder")?
        .join(name))
}

/// Writes all at once: a crash mid-write leaves the old file, never half a
/// new one.
fn write_whole(path: &std::path::Path, bytes: &[u8]) -> anyhow::Result<()> {
    use std::io::Write as _;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    std::fs::rename(&tmp, path)?;
    Ok(())
}

fn save(app: &AppHandle, paired: &Paired) -> anyhow::Result<()> {
    let saved = Saved {
        version: SAVED_VERSION,
        paired: paired.clone(),
    };
    write_whole(&data_path(app, SAVED_FILE)?, &serde_json::to_vec(&saved)?)
}

/// The saved pairing: `Ok(None)` if there's none, an error if it can't be
/// read (so the page can say so instead of quietly asking to pair again).
fn load(app: &AppHandle) -> anyhow::Result<Option<Paired>> {
    let path = data_path(app, SAVED_FILE)?;
    oxbot_device::move_old_name(&data_path(app, OLD_SAVED_FILE)?, &path)
        .context("couldn't read the saved pairing")?;
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).context("couldn't read the saved pairing"),
    };
    if let Ok(saved) = serde_json::from_slice::<Saved>(&bytes) {
        anyhow::ensure!(
            saved.version <= SAVED_VERSION,
            "the saved pairing is from a newer oxbot app; update this one"
        );
        return Ok(Some(saved.paired));
    }
    // Before versions: the pairing on its own. Save it in today's format.
    let paired: Paired =
        serde_json::from_slice(&bytes).context("the saved pairing is damaged; pair again")?;
    let _ = save(app, &paired);
    Ok(Some(paired))
}

/// Forgets the home computer: the pairing, the link, the chat copy and the page.
async fn forget(app: &AppHandle, device: &Device) {
    device.paired.lock().await.take();
    device.link.lock().await.take();
    if let Some(copy) = lock(&device.copy).take() {
        copy.wipe();
    } else if let Ok(path) = data_path(app, "chats.db") {
        let _ = std::fs::remove_file(path);
    }
    for name in [SAVED_FILE, OLD_SAVED_FILE, "page.html"] {
        if let Ok(path) = data_path(app, name) {
            let _ = std::fs::remove_file(path);
        }
    }
    if let Ok(dir) = data_path(app, RECORDS_DIR) {
        oxbot_device::records::wipe(&dir);
    }
}

/// Brings the phone's copies of the family's Records up to date: fetches
/// what's new or changed, removes what's no longer this phone's.
async fn sync_records(
    app: &AppHandle,
    device: &Device,
) -> Result<oxbot_device::records::Synced, String> {
    let _one = device.syncing.lock().await;
    let Some(paired) = paired(app, device).await? else {
        return Err("This phone isn't paired.".to_owned());
    };
    let dir = data_path(app, RECORDS_DIR).map_err(|e| format!("{e:#}"))?;
    let list = oxbot_device::kept_records(&paired)
        .await
        .map_err(|e| e.to_string())?;
    let done = oxbot_device::records::sync(&dir, &list, |id| {
        let paired = paired.clone();
        async move { oxbot_device::kept_record(&paired, id).await }
    })
    .await
    .map_err(|e| e.to_string())?;
    if done.fetched > 0 || done.removed > 0 || !done.failed.is_empty() {
        tracing::info!(
            fetched = done.fetched,
            removed = done.removed,
            failed = done.failed.len(),
            "synced the Records"
        );
    }
    Ok(done)
}

/// The page asks for the Records to be brought up to date (they changed).
#[tauri::command]
async fn records_sync(app: AppHandle, device: State<'_, Arc<Device>>) -> Result<(), String> {
    sync_records(&app, &device).await.map(|_| ())
}

/// Opens record `id` in the phone's own app for its kind of file, from the
/// phone's copy (fetched now if it isn't here yet).
#[tauri::command]
async fn record_open(
    app: AppHandle,
    device: State<'_, Arc<Device>>,
    id: i64,
) -> Result<(), String> {
    let dir = data_path(&app, RECORDS_DIR).map_err(|e| format!("{e:#}"))?;
    let path = if let Some(path) = oxbot_device::records::copy_of(&dir, id) {
        path
    } else {
        let done = sync_records(&app, &device).await?;
        if let Some((_, why)) = done.failed.iter().find(|(f, _)| *f == id) {
            return Err(format!("That record couldn't be fetched: {why}"));
        }
        oxbot_device::records::copy_of(&dir, id).ok_or("That record isn't one this phone keeps.")?
    };
    tauri_plugin_open_record::open(&app, &path)
}

/// A file the page attached, sent to the home computer over the phone's
/// link: for bot `bot`, named `name`, its bytes as base64 `data` (Android's
/// bridge carries text, not raw bytes). The answer is the home computer's
/// (the file as an attachment, JSON) for the page.
#[tauri::command]
async fn device_upload(
    app: AppHandle,
    device: State<'_, Arc<Device>>,
    bot: String,
    name: String,
    data: String,
) -> Result<String, String> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data.as_bytes())
        .map_err(|_| "The file didn't come through.".to_owned())?;
    let Some(paired) = paired(&app, &device).await? else {
        return Err("This phone isn't paired.".to_owned());
    };
    let answer = oxbot_device::upload(&paired, &bot, &name, &bytes)
        .await
        .map_err(|e| match e {
            DeviceError::Refused(why) => why,
            other => format!("The file didn't upload: {other}"),
        })?;
    Ok(String::from_utf8_lossy(&answer).into_owned())
}

fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The pairing, loading it the first time.
async fn paired(app: &AppHandle, device: &Device) -> Result<Option<Paired>, String> {
    let mut paired = device.paired.lock().await;
    if paired.is_none() {
        *paired = load(app).map_err(|e| format!("{e:#}"))?;
    }
    Ok(paired.clone())
}

/// Runs `f` on the chat copy, opening it the first time. The copy is a
/// convenience: if it fails, the link carries on without it.
fn with_copy(
    app: &AppHandle,
    device: &Device,
    person: &str,
    f: impl FnOnce(&mut ChatCopy) -> Result<(), oxbot_device::copy::CopyError>,
) {
    let mut copy = lock(&device.copy);
    if copy.is_none() {
        match data_path(app, "chats.db").map(|p| ChatCopy::open(&p, person)) {
            Ok(Ok(opened)) => *copy = Some(opened),
            Ok(Err(e)) => tracing::warn!(%e, "couldn't open the chat copy"),
            Err(e) => tracing::warn!("{e:#}"),
        }
    }
    if let Some(copy) = copy.as_mut()
        && let Err(e) = f(copy)
    {
        tracing::warn!(%e, "the chat copy failed");
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Puts the address that answered first, so it's tried first next time.
async fn remember_host(app: &AppHandle, device: &Device, host: &str) {
    let mut paired = device.paired.lock().await;
    if let Some(p) = paired.as_mut()
        && p.home_computer.hosts.first().map(String::as_str) != Some(host)
    {
        p.home_computer.hosts.retain(|h| h != host);
        p.home_computer.hosts.insert(0, host.to_owned());
        let _ = save(app, p);
    }
}

/// This phone's model, e.g. `Pixel 10 Pro XL`.
#[cfg(mobile)]
fn device_name() -> String {
    std::process::Command::new("getprop")
        .arg("ro.product.model")
        .output()
        .ok()
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Phone".to_owned())
}

/// The phone window on a Mac.
#[cfg(desktop)]
fn device_name() -> String {
    "Mac (phone window)".to_owned()
}

#[tauri::command]
async fn device_status(
    app: AppHandle,
    device: State<'_, Arc<Device>>,
) -> Result<Option<Status>, String> {
    Ok(paired(&app, &device).await?.as_ref().map(Status::from))
}

#[tauri::command]
async fn device_pair(
    app: AppHandle,
    device: State<'_, Arc<Device>>,
    link: String,
) -> Result<Status, String> {
    let link = PairLink::parse(&link).map_err(|e| e.to_string())?;
    pair_with(&app, &device, &link).await
}

/// Pairs with `link` (scanned, or from signing in) and keeps the pairing.
async fn pair_with(app: &AppHandle, device: &Device, link: &PairLink) -> Result<Status, String> {
    let paired = oxbot_device::pair(link, &device_name())
        .await
        .map_err(|e| e.to_string())?;
    save(app, &paired).map_err(|e| format!("couldn't save the pairing: {e:#}"))?;
    let status = Status::from(&paired);
    // A new pairing starts a new copy (it may be another person's).
    if let Some(copy) = lock(&device.copy).take() {
        copy.wipe();
    }
    *device.paired.lock().await = Some(paired);
    Ok(status)
}

/// Whether this build offers "Rent a computer". Only builds given an
/// accounts service (`OXBOT_ACCOUNTS_URL`: a dev cloud, the phone window)
/// do, until oxbot's cloud opens; the others show it as coming soon.
#[tauri::command]
fn cloud_offered() -> bool {
    cfg!(desktop) || option_env!("OXBOT_ACCOUNTS_URL").is_some()
}

/// A rented computer: emails a sign-in code to `email`.
#[tauri::command]
async fn cloud_send_code(email: String) -> Result<(), String> {
    oxbot_device::cloud::send_code(&accounts_url(), email.trim())
        .await
        .map_err(|e| match e {
            DeviceError::Unreachable => {
                "Can't reach oxbot just now. Check this phone is online.".to_owned()
            }
            other => other.to_string(),
        })
}

/// How signing in to the cloud went.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum SignedIn {
    /// A first sign-in: ask the person's name, then sign in again with it
    /// (the same code).
    NeedsName,
    /// Signed in and paired.
    Paired { status: Status },
    /// Signed in, but the computer couldn't be reached: try again with
    /// `cloud_pair_again` (no new code needed).
    NotPaired { reason: String },
}

/// Signs in with the emailed `code` and pairs with the family's computer
/// (waking it). An error: the code (or the sign-in) didn't work.
#[tauri::command]
async fn cloud_sign_in(
    app: AppHandle,
    device: State<'_, Arc<Device>>,
    email: String,
    code: String,
    name: String,
) -> Result<SignedIn, String> {
    let signed = oxbot_device::cloud::sign_in(
        &accounts_url(),
        email.trim(),
        code.trim(),
        name.trim(),
        &device_name(),
    )
    .await
    .map_err(|e| match e {
        DeviceError::Unreachable => {
            "Can't reach oxbot just now. Check this phone is online.".to_owned()
        }
        other => other.to_string(),
    })?;
    let link = match signed {
        SignIn::NeedsName => return Ok(SignedIn::NeedsName),
        SignIn::Pair(link) => link,
    };
    *device.signed_in.lock().await = Some(link.clone());
    match pair_with(&app, &device, &link).await {
        Ok(status) => {
            device.signed_in.lock().await.take();
            Ok(SignedIn::Paired { status })
        }
        Err(reason) => Ok(SignedIn::NotPaired { reason }),
    }
}

/// Signed in, but pairing failed (the computer didn't wake in time): tries
/// again with the same sign-in.
#[tauri::command]
async fn cloud_pair_again(
    app: AppHandle,
    device: State<'_, Arc<Device>>,
) -> Result<Status, String> {
    let link = device
        .signed_in
        .lock()
        .await
        .clone()
        .ok_or("Sign in again.")?;
    let status = pair_with(&app, &device, &link).await?;
    device.signed_in.lock().await.take();
    Ok(status)
}

/// Looks for a QR code in one camera frame. `frame` is the frame's
/// brightness, one character per pixel (code point 0x100 + brightness, so
/// JSON never has to escape it), `width` by
/// `height`. Text, not raw bytes, because Android's bridge between the page
/// and Rust carries only text. Runs on the phone; nothing is sent anywhere.
#[tauri::command]
fn device_scan(frame: &str, width: usize, height: usize) -> Result<Option<String>, String> {
    let luma = frame_bytes(frame, width, height)?;
    let mut image =
        rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| luma[y * width + x]);
    Ok(image
        .detect_grids()
        .into_iter()
        .filter_map(|grid| grid.decode().ok().map(|(_, text)| text))
        .find(|text| text.starts_with("oxbot://pair")))
}

/// What the page adds to each brightness byte (see `device_scan`).
const FRAME_SHIFT: u32 = 0x100;

/// Turns the page's frame text back into one brightness byte per pixel.
fn frame_bytes(frame: &str, width: usize, height: usize) -> Result<Vec<u8>, String> {
    if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
        return Err("bad frame size".to_owned());
    }
    let luma = frame
        .chars()
        .map(|c| {
            u32::from(c)
                .checked_sub(FRAME_SHIFT)
                .and_then(|b| u8::try_from(b).ok())
                .ok_or_else(|| "the frame isn't brightness bytes".to_owned())
        })
        .collect::<Result<Vec<u8>, String>>()?;
    if luma.len() != width * height {
        return Err("the frame's size doesn't match".to_owned());
    }
    Ok(luma)
}

#[tauri::command]
async fn device_forget(app: AppHandle, device: State<'_, Arc<Device>>) -> Result<(), String> {
    forget(&app, &device).await;
    Ok(())
}

/// The home computer's page, or the copy from last time if the home computer can't be
/// reached. `"unpaired"` if the home computer removed this phone.
#[tauri::command]
async fn device_page(app: AppHandle, device: State<'_, Arc<Device>>) -> Result<Page, String> {
    let Some(paired) = paired(&app, &device).await? else {
        return Err("unpaired".to_owned());
    };
    // A new page: it starts from the phone's copy of the chats again.
    device
        .chats_shown
        .store(false, std::sync::atomic::Ordering::SeqCst);
    match oxbot_device::fetch(&paired, "/").await {
        Ok((host, page)) => {
            remember_host(&app, &device, &host).await;
            if let Ok(path) = data_path(&app, "page.html") {
                let _ = write_whole(&path, &page);
            }
            Ok(Page {
                html: String::from_utf8_lossy(&page).into_owned(),
                cached: false,
            })
        }
        Err(DeviceError::Unpaired) => {
            forget(&app, &device).await;
            Err("unpaired".to_owned())
        }
        Err(e) => match data_path(&app, "page.html").map(std::fs::read_to_string) {
            Ok(Ok(html)) => Ok(Page { html, cached: true }),
            _ => Err(e.to_string()),
        },
    }
}

/// Opens the link to the home computer; what arrives goes to `events`. Replaces any
/// link already open.
/// The chats kept on the phone, shown at once (once per page): the page
/// then asks the home computer only for what came after them.
fn show_kept_chats(app: &AppHandle, device: &Device, person: &str, events: &Channel<Wire>) {
    if device
        .chats_shown
        .swap(true, std::sync::atomic::Ordering::SeqCst)
    {
        return;
    }
    let mut kept = Vec::new();
    with_copy(app, device, person, |copy| {
        kept = copy.chats()?;
        Ok(())
    });
    for text in kept {
        let _ = events.send(Wire::Msg { text });
    }
}

#[tauri::command]
async fn device_open(
    app: AppHandle,
    device: State<'_, Arc<Device>>,
    events: Channel<Wire>,
) -> Result<(), String> {
    let device = Arc::clone(&device);
    let Some(paired) = paired(&app, &device).await? else {
        let _ = events.send(Wire::Closed {
            reason: "not paired".to_owned(),
            unpaired: true,
        });
        return Ok(());
    };
    let (tx, mut outgoing) = mpsc::channel::<String>(64);
    *device.link.lock().await = Some(tx.clone());
    show_kept_chats(&app, &device, &paired.person, &events);
    tauri::async_runtime::spawn(async move {
        let socket = match oxbot_device::connect(&paired).await {
            Ok((host, socket)) => {
                remember_host(&app, &device, &host).await;
                // Connected: the Records copies catch up, out of the way.
                let (app, device) = (app.clone(), Arc::clone(&device));
                tauri::async_runtime::spawn(async move {
                    if let Err(err) = sync_records(&app, &device).await {
                        tracing::warn!(%err, "couldn't sync the Records");
                    }
                });
                socket
            }
            Err(e) => {
                let unpaired = matches!(e, DeviceError::Unpaired);
                if unpaired {
                    forget(&app, &device).await;
                } else {
                    // Away from the home computer: the bots and settings
                    // from last time, to go with the chats shown already.
                    let mut kept = Vec::new();
                    with_copy(&app, &device, &paired.person, |copy| {
                        kept = copy.latest()?;
                        Ok(())
                    });
                    for text in kept {
                        let _ = events.send(Wire::Msg { text });
                    }
                }
                let _ = events.send(Wire::Closed {
                    reason: e.to_string(),
                    unpaired,
                });
                return;
            }
        };
        let _ = events.send(Wire::Open);
        let (mut sink, mut stream) = socket.split();
        // A phone that walks out of Wi-Fi range often gets no error, just
        // silence: ping every 15 s and give up after 35 s without a word.
        let mut beat = tokio::time::interval(HEARTBEAT);
        let mut heard = tokio::time::Instant::now();
        let reason = loop {
            tokio::select! {
                frame = stream.next() => {
                    heard = tokio::time::Instant::now();
                    match frame {
                        Some(Ok(Message::Text(text))) => {
                            with_copy(&app, &device, &paired.person, |copy| copy.record(&text, now_ms()));
                            if events.send(Wire::Msg { text: text.to_string() }).is_err() {
                                break "the page went away".to_owned();
                            }
                        }
                        Some(Ok(Message::Close(_))) | None => break "the home computer closed the connection".to_owned(),
                        Some(Err(e)) => break e.to_string(),
                        Some(Ok(_)) => {}
                    }
                }
                out = outgoing.recv() => match out {
                    Some(text) => {
                        if let Err(e) = sink.send(Message::Text(text.into())).await {
                            break e.to_string();
                        }
                    }
                    // Replaced by a newer link, or closed by the page.
                    None => break "closed".to_owned(),
                },
                _ = beat.tick() => {
                    if heard.elapsed() > SILENCE {
                        break "the home computer stopped answering".to_owned();
                    }
                    if let Err(e) = sink.send(Message::Ping(Vec::new().into())).await {
                        break e.to_string();
                    }
                }
            }
        };
        let _ = sink.close().await;
        let _ = events.send(Wire::Closed {
            reason,
            unpaired: false,
        });
    });
    // Only this function's copy and the stored one hold the sender; drop
    // ours so replacing the stored one ends the old link.
    drop(tx);
    Ok(())
}

#[tauri::command]
async fn device_send(device: State<'_, Arc<Device>>, text: String) -> Result<(), String> {
    let link = device.link.lock().await.clone();
    match link {
        Some(tx) => tx.send(text).await.map_err(|_| "not connected".to_owned()),
        None => Err("not connected".to_owned()),
    }
}

#[tauri::command]
async fn device_close(device: State<'_, Arc<Device>>) -> Result<(), String> {
    device.link.lock().await.take();
    Ok(())
}

/// The phone window on a Mac: the Mac's browser.
#[cfg(desktop)]
#[allow(clippy::needless_pass_by_value)] // the phones' versions keep it
fn open_outside(_app: &AppHandle, url: String) {
    links::open_outside(&url);
}

/// Opens `url` (an http(s) address) in Safari, so the app's window stays on
/// oxbot's page.
#[cfg(target_os = "ios")]
fn open_outside(app: &AppHandle, url: String) {
    use tauri_plugin_opener::OpenerExt;
    if let Err(err) = app.opener().open_url(url, None::<&str>) {
        tracing::warn!(%err, "couldn't open a link in Safari");
    }
}

/// Opens `url` (an http(s) address) in the phone's browser, with an
/// Android "view" intent, so the app's window stays on oxbot's page.
#[cfg(target_os = "android")]
fn open_outside(app: &AppHandle, url: String) {
    let Some(window) = app.get_webview_window(WINDOW) else {
        return;
    };
    let _ = window.with_webview(move |webview| {
        webview.jni_handle().exec(move |env, activity, _| {
            if let Err(err) = view_intent(env, activity, &url) {
                tracing::warn!(%err, "couldn't open a link in the browser");
            }
        });
    });
}

/// `activity.startActivity(new Intent(ACTION_VIEW, Uri.parse(url)))`, in a
/// new task.
#[cfg(target_os = "android")]
fn view_intent(
    env: &mut jni::JNIEnv<'_>,
    activity: &jni::objects::JObject<'_>,
    url: &str,
) -> jni::errors::Result<()> {
    use jni::objects::JValue;
    /// `Intent.FLAG_ACTIVITY_NEW_TASK`.
    const NEW_TASK: i32 = 0x1000_0000;
    let text = env.new_string(url)?;
    let uri = env
        .call_static_method(
            "android/net/Uri",
            "parse",
            "(Ljava/lang/String;)Landroid/net/Uri;",
            &[JValue::Object(&text)],
        )?
        .l()?;
    let action = env.new_string("android.intent.action.VIEW")?;
    let intent = env.new_object(
        "android/content/Intent",
        "(Ljava/lang/String;Landroid/net/Uri;)V",
        &[JValue::Object(&action), JValue::Object(&uri)],
    )?;
    env.call_method(
        &intent,
        "addFlags",
        "(I)Landroid/content/Intent;",
        &[JValue::Int(NEW_TASK)],
    )?;
    env.call_method(
        activity,
        "startActivity",
        "(Landroid/content/Intent;)V",
        &[JValue::Object(&intent)],
    )?;
    Ok(())
}

/// Opens the device window.
pub fn run() -> anyhow::Result<()> {
    let builder = tauri::Builder::default().plugin(tauri_plugin_open_record::init());
    // Safari opens web links on an iPhone (see `open_outside`).
    #[cfg(target_os = "ios")]
    let builder = builder.plugin(tauri_plugin_opener::init());
    builder
        .manage(Arc::new(Device::default()))
        // The window is made here, not in the config, to keep it on
        // oxbot's page: web links (a report's sources, links in a chat)
        // open in the phone's browser instead.
        .setup(|app| {
            let handle = app.handle().clone();
            let own = tauri::Url::parse("http://tauri.localhost/")?;
            let window = tauri::WebviewWindowBuilder::new(
                app,
                WINDOW,
                tauri::WebviewUrl::App("device.html".into()),
            );
            // A phone's size, on a Mac.
            #[cfg(desktop)]
            let window = window.inner_size(400.0, 820.0);
            window
                .title("oxbot")
                .on_navigation(move |to| {
                    // The app's own pages: tauri.localhost on Android (http or
                    // https), tauri://localhost on an iPhone.
                    if to.host_str() == Some("tauri.localhost")
                        || (to.scheme() == "tauri" && to.host_str() == Some("localhost"))
                    {
                        return true;
                    }
                    match links::decide(to, &own) {
                        Link::Stay => true,
                        Link::Outside(url) => {
                            open_outside(&handle, url);
                            false
                        }
                        Link::Block => false,
                    }
                })
                .build()?;
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            device_status,
            device_pair,
            device_scan,
            device_forget,
            device_page,
            device_open,
            device_send,
            device_close,
            records_sync,
            record_open,
            device_upload,
            cloud_offered,
            cloud_send_code,
            cloud_sign_in,
            cloud_pair_again
        ])
        .run(tauri::generate_context!())
        .context("couldn't run the app")
}

#[cfg(test)]
mod tests {
    use super::frame_bytes;

    fn text(bytes: &[u8]) -> String {
        bytes
            .iter()
            .map(|b| char::from_u32(u32::from(*b) + 0x100).unwrap())
            .collect()
    }

    #[test]
    fn a_frame_reads_back_as_its_brightness() {
        assert_eq!(
            frame_bytes(&text(&[0, 31, 128, 255]), 2, 2),
            Ok(vec![0, 31, 128, 255])
        );
    }

    #[test]
    fn a_frame_of_the_wrong_size_or_text_is_refused() {
        assert!(frame_bytes(&text(&[1, 2, 3]), 2, 2).is_err());
        assert!(frame_bytes("ab", 2, 1).is_err());
        assert!(frame_bytes("", 0, 0).is_err());
    }
}
