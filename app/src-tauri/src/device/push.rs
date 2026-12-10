//! Push notifications, for a phone paired with a family's cloud home (a
//! home that sleeps, with accounts). A Mac home has none.
//!
//! - The page asks the phone's permission at a friendly moment after
//!   pairing ([`push_ask`]), never before; Settings → Notifications shows
//!   where it stands ([`push_state`]) and opens the phone's own settings.
//! - Allowed, the phone's push token goes to accounts with this phone's
//!   wake key ([`oxbot_device::push::send_token`]): when the app starts,
//!   after pairing, and whenever Firebase gives a new one. It's sent only
//!   when it changed (kept in [`TOKEN_FILE`]).
//! - The switches (all, scheduled results, OKs and sign-ins, kids'
//!   messages) live in accounts; the page reads and saves them through
//!   [`push_settings`].
//! - A tapped notification opens its bot's chat: the page hears the tap
//!   through [`push_watch`] (the one that opened the app, too).

use std::sync::Arc;

use oxbot_device::push::{Notifications, NotificationsChange, Platform};
use serde::Serialize;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager as _, State};
use tauri_plugin_push::{Event, Permission};

use super::{Device, data_path, lock, paired, write_whole};

/// The push token last given to accounts for this pairing.
pub(super) const TOKEN_FILE: &str = "push-token";

/// This phone's push service.
const PLATFORM: Platform = if cfg!(target_os = "ios") {
    Platform::Ios
} else {
    Platform::Android
};

/// A tapped notification, for the page.
#[derive(Debug, Clone, Serialize)]
pub(super) struct Tap {
    bot: String,
    kind: String,
}

/// The page's ear for taps, and a tap it hasn't heard yet.
#[derive(Default)]
pub(super) struct Push {
    page: std::sync::Mutex<Option<Channel<Tap>>>,
    pending: std::sync::Mutex<Option<Tap>>,
    /// One token check at a time.
    syncing: tokio::sync::Mutex<()>,
}

/// What Settings → Notifications and the ask need to know.
#[derive(Debug, Clone, Serialize)]
pub(super) struct PushState {
    /// Whether the phone allows notifications from this app.
    permission: Permission,
    /// Whether this phone's home sends any (a cloud home).
    cloud: bool,
}

/// Whether this phone is paired with a home that sends notifications.
async fn cloud(app: &AppHandle, device: &Device) -> Option<oxbot_device::Paired> {
    paired(app, device)
        .await
        .ok()
        .flatten()
        .filter(|p| oxbot_device::push::offered(&p.home_computer))
}

#[tauri::command]
pub(super) async fn push_state(
    app: AppHandle,
    device: State<'_, Arc<Device>>,
) -> Result<PushState, String> {
    let cloud = cloud(&app, &device).await.is_some();
    let permission = tauri_plugin_push::permission(&app).await?;
    Ok(PushState { permission, cloud })
}

/// Asks the phone's permission (its own question, once), and allowed,
/// gives accounts the push token.
#[tauri::command]
pub(super) async fn push_ask(
    app: AppHandle,
    device: State<'_, Arc<Device>>,
) -> Result<Permission, String> {
    let permission = tauri_plugin_push::request(&app).await?;
    if permission == Permission::Granted {
        let device = Arc::clone(&device);
        tauri::async_runtime::spawn(async move { sync_token(&app, &device).await });
    }
    Ok(permission)
}

#[tauri::command]
pub(super) async fn push_open_settings(app: AppHandle) -> Result<(), String> {
    tauri_plugin_push::open_settings(&app).await
}

/// Reads this phone's switches from accounts, changing those in `change`
/// first.
#[tauri::command]
pub(super) async fn push_settings(
    app: AppHandle,
    device: State<'_, Arc<Device>>,
    change: Option<NotificationsChange>,
) -> Result<Notifications, String> {
    let paired = cloud(&app, &device)
        .await
        .ok_or("Notifications are for a family's cloud computer.")?;
    oxbot_device::push::notifications(&paired.home_computer, &change.unwrap_or_default())
        .await
        .map_err(super::cloud_error)
}

/// Where the camera and photos stand for this app.
#[tauri::command]
pub(super) async fn media_state(app: AppHandle) -> Result<tauri_plugin_push::Media, String> {
    tauri_plugin_push::media(&app).await
}

/// Asks the phone's questions for the camera and photos (once, in advance:
/// after pairing, or before scanning a code).
#[tauri::command]
pub(super) async fn media_ask(app: AppHandle) -> Result<tauri_plugin_push::Media, String> {
    tauri_plugin_push::ask_media(&app).await
}

/// Opens this app's page in the phone's settings, to turn on what was
/// refused (the camera, photos).
#[tauri::command]
pub(super) async fn app_settings(app: AppHandle) -> Result<(), String> {
    tauri_plugin_push::open_app_settings(&app).await
}

/// The page hears taps from now on, and at once the one that opened the app.
#[tauri::command]
#[allow(
    clippy::needless_pass_by_value,
    reason = "Tauri hands commands their state by value"
)]
pub(super) fn push_watch(push: State<'_, Arc<Push>>, taps: Channel<Tap>) {
    if let Some(tap) = lock(&push.pending).take() {
        let _ = taps.send(tap);
    }
    *lock(&push.page) = Some(taps);
}

/// When the app starts: hears taps and new tokens, and gives accounts the
/// token if it changed.
pub(super) fn start(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let heard = app.clone();
        let watched = tauri_plugin_push::watch(&app, move |event| {
            let app = heard.clone();
            match event {
                Event::Tap { bot, kind } => tapped(&app, Tap { bot, kind }),
                Event::Token { .. } => {
                    tauri::async_runtime::spawn(async move {
                        let device = Arc::clone(&app.state::<Arc<Device>>());
                        sync_token(&app, &device).await;
                    });
                }
                Event::Sync => super::catch_up::on_sync(&app),
            }
        })
        .await;
        if let Err(err) = watched {
            tracing::info!(%err, "no push notifications on this device");
            return;
        }
        let device = Arc::clone(&app.state::<Arc<Device>>());
        sync_token(&app, &device).await;
    });
}

/// A tap: to the page if it's listening, else kept until it is.
fn tapped(app: &AppHandle, tap: Tap) {
    let push = app.state::<Arc<Push>>();
    let page = lock(&push.page).clone();
    if let Some(page) = page
        && page.send(tap.clone()).is_ok()
    {
        return;
    }
    *lock(&push.pending) = Some(tap);
}

/// Gives accounts this phone's push token, if it's a cloud home's, the
/// phone allows notifications, and the token isn't the one already given.
pub(super) async fn sync_token(app: &AppHandle, device: &Device) {
    let push = Arc::clone(&app.state::<Arc<Push>>());
    let _one = push.syncing.lock().await;
    let Some(paired) = cloud(app, device).await else {
        return;
    };
    if tauri_plugin_push::permission(app).await != Ok(Permission::Granted) {
        return;
    }
    let token = match tauri_plugin_push::token(app).await {
        Ok(token) => token,
        Err(err) => {
            tracing::warn!(%err, "no push token");
            return;
        }
    };
    let file = data_path(app, TOKEN_FILE).ok();
    let sent = file.as_ref().and_then(|f| std::fs::read_to_string(f).ok());
    if sent.as_deref() == Some(token.as_str()) {
        return;
    }
    match oxbot_device::push::send_token(&paired.home_computer, &token, PLATFORM).await {
        Ok(()) => {
            tracing::info!("gave accounts this phone's push token");
            if let Some(file) = file
                && let Err(err) = write_whole(&file, token.as_bytes())
            {
                tracing::warn!("couldn't keep the push token: {err:#}");
            }
        }
        Err(err) => tracing::warn!(%err, "couldn't give accounts the push token"),
    }
}

/// Signing out: accounts forgets this phone's token, so nothing more is
/// pushed here (best effort: the phone is unpaired either way).
pub(super) async fn clear(paired: &oxbot_device::Paired) {
    if !oxbot_device::push::offered(&paired.home_computer) {
        return;
    }
    let cleared = oxbot_device::push::send_token(&paired.home_computer, "", PLATFORM);
    match tokio::time::timeout(std::time::Duration::from_secs(5), cleared).await {
        Ok(Ok(())) => {}
        Ok(Err(err)) => tracing::info!(%err, "couldn't clear the push token"),
        Err(_) => tracing::info!("clearing the push token took too long"),
    }
}

/// Whether the store (Google Play, the App Store) has a newer version of
/// this app.
#[tauri::command]
pub(super) async fn app_update_check(app: AppHandle) -> Result<tauri_plugin_push::Update, String> {
    tauri_plugin_push::update_check(&app).await
}

/// Starts updating: Google Play's own update screen, or the App Store page.
#[tauri::command]
pub(super) async fn app_update_start(app: AppHandle) -> Result<(), String> {
    tauri_plugin_push::update_start(&app).await
}

/// Whether the phone lets the app use the microphone (only ever while the
/// app is open and in front).
#[tauri::command]
pub(super) async fn speech_state(app: AppHandle) -> Result<Permission, String> {
    tauri_plugin_push::speech(&app).await
}

/// Asks the phone's question for the microphone: the first time someone
/// taps it, never before.
#[tauri::command]
pub(super) async fn speech_ask(app: AppHandle) -> Result<Permission, String> {
    tauri_plugin_push::ask_speech(&app).await
}

/// Listens until the person stops talking (or [`speech_stop`]); the page
/// hears the words on `heard` as they come, then `end`.
#[tauri::command]
pub(super) async fn speech_listen(
    app: AppHandle,
    lang: Option<String>,
    again: Option<bool>,
    heard: Channel<tauri_plugin_push::Heard>,
) -> Result<(), String> {
    tauri_plugin_push::listen(&app, lang, again.unwrap_or(false), move |h| {
        let _ = heard.send(h);
    })
    .await
}

/// Stops listening: the last words come, then `end`.
#[tauri::command]
pub(super) async fn speech_stop(app: AppHandle) -> Result<(), String> {
    tauri_plugin_push::stop_listening(&app).await
}
