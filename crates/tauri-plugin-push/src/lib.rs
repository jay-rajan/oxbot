//! Push notifications on the phone: whether the phone allows them (and
//! asking), the push token Firebase gives this phone, the phone's own
//! notification settings, and which notification was tapped.
//!
//! - Android: Firebase Messaging (`android/`), with a notification channel
//!   and Android 13's permission.
//! - iPhone: the permission and Apple's registration here (`ios/`); the
//!   Firebase token and taps come from the app's own Firebase piece
//!   (`app/src-tauri/gen/apple/Sources/oxbot-desktop/Push.swift`), which
//!   Xcode builds with Firebase's package.
//!
//! On a computer nothing is offered ([`Permission::Unavailable`]).
#![cfg_attr(
    not(mobile),
    allow(
        clippy::unused_async,
        reason = "async on the phones, where the native part answers later"
    )
)]

use serde::{Deserialize, Serialize};
#[cfg(mobile)]
use tauri::Manager as _;
use tauri::{AppHandle, Runtime, plugin::TauriPlugin};

#[cfg(target_os = "ios")]
tauri::ios_plugin_binding!(init_plugin_push);

/// Whether the phone lets the app show notifications.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Permission {
    /// Allowed.
    Granted,
    /// Turned off for this app: only the phone's settings turn it on again.
    Denied,
    /// Not asked yet (or asking again would show the phone's question).
    Prompt,
    /// Not on this device (a computer, or a build without Firebase).
    Unavailable,
}

/// What the native part reports as it happens.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum Event {
    /// A notification was tapped: the bot it's about, and what kind it is
    /// (`result`, `ask` or `kid`).
    Tap {
        /// The bot's id.
        bot: String,
        /// What happened.
        #[serde(default)]
        kind: String,
    },
    /// Firebase gave this phone a new push token.
    Token {
        /// The token.
        token: String,
    },
    /// A silent push: the home has something new for this phone. The app
    /// catches up, then calls [`sync_done`].
    Sync,
}

/// The plugin's handle to its native part, kept as app state.
#[cfg(mobile)]
struct Native<R: Runtime>(tauri::plugin::PluginHandle<R>);

#[cfg(mobile)]
fn native<R: Runtime>(app: &AppHandle<R>) -> Result<tauri::State<'_, Native<R>>, String> {
    app.try_state::<Native<R>>()
        .ok_or_else(|| "Notifications aren't ready".to_owned())
}

/// What the native part answers about the permission.
#[cfg(mobile)]
#[derive(Deserialize)]
struct PermissionReply {
    state: Permission,
}

/// Whether the phone allows notifications from this app.
///
/// # Errors
/// The native part failed.
pub async fn permission<R: Runtime>(app: &AppHandle<R>) -> Result<Permission, String> {
    #[cfg(mobile)]
    {
        native(app)?
            .0
            .run_mobile_plugin_async::<PermissionReply>("permission", ())
            .await
            .map(|r| r.state)
            .map_err(|e| e.to_string())
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Ok(Permission::Unavailable)
    }
}

/// Asks the phone's question ("Allow notifications?") if it hasn't been
/// answered, and answers where it stands after. Allowed, the phone also
/// registers for pushes.
///
/// # Errors
/// The native part failed.
pub async fn request<R: Runtime>(app: &AppHandle<R>) -> Result<Permission, String> {
    #[cfg(mobile)]
    {
        native(app)?
            .0
            .run_mobile_plugin_async::<PermissionReply>("request", ())
            .await
            .map(|r| r.state)
            .map_err(|e| e.to_string())
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Ok(Permission::Unavailable)
    }
}

/// What the native part answers for the token.
#[cfg(mobile)]
#[derive(Deserialize)]
struct TokenReply {
    token: String,
}

/// This phone's Firebase push token (it may take a few seconds the first
/// time).
///
/// # Errors
/// No token (no network, no Firebase in this build), or not on a phone.
pub async fn token<R: Runtime>(app: &AppHandle<R>) -> Result<String, String> {
    #[cfg(mobile)]
    {
        native(app)?
            .0
            .run_mobile_plugin_async::<TokenReply>("token", ())
            .await
            .map(|r| r.token)
            .map_err(|e| e.to_string())
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Err("Notifications are for the phone app".to_owned())
    }
}

/// Opens the phone's own notification settings for this app.
///
/// # Errors
/// They couldn't be opened, or not on a phone.
pub async fn open_settings<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    #[cfg(mobile)]
    {
        native(app)?
            .0
            .run_mobile_plugin_async::<()>("openSettings", ())
            .await
            .map_err(|e| e.to_string())
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Err("Notifications are for the phone app".to_owned())
    }
}

/// Where the camera and the photo library stand for this app ("while using
/// the app"): granted, denied, or not asked yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Media {
    /// The camera: scanning a code, taking a photo.
    pub camera: Permission,
    /// The photo library: attaching a picture (always granted on Android,
    /// whose photo picker needs no permission).
    pub photos: Permission,
}

/// Where the camera and photos stand.
///
/// # Errors
/// The native part failed.
pub async fn media<R: Runtime>(app: &AppHandle<R>) -> Result<Media, String> {
    media_call(app, "media").await
}

/// Asks the phone's questions for the camera and photos that haven't been
/// answered yet, and where they stand after.
///
/// # Errors
/// The native part failed.
pub async fn ask_media<R: Runtime>(app: &AppHandle<R>) -> Result<Media, String> {
    media_call(app, "askMedia").await
}

async fn media_call<R: Runtime>(app: &AppHandle<R>, command: &str) -> Result<Media, String> {
    #[cfg(mobile)]
    {
        native(app)?
            .0
            .run_mobile_plugin_async::<Media>(command, ())
            .await
            .map_err(|e| e.to_string())
    }
    #[cfg(not(mobile))]
    {
        let _ = (app, command);
        Ok(Media {
            camera: Permission::Unavailable,
            photos: Permission::Unavailable,
        })
    }
}

/// Opens this app's page in the phone's settings (camera, photos,
/// notifications), to turn on what was refused.
///
/// # Errors
/// It couldn't be opened, or not on a phone.
pub async fn open_app_settings<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    #[cfg(mobile)]
    {
        native(app)?
            .0
            .run_mobile_plugin_async::<()>("openAppSettings", ())
            .await
            .map_err(|e| e.to_string())
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Err("The phone's settings are for the phone app".to_owned())
    }
}

/// The catch-up for a [`Event::Sync`] is done: an iPhone puts the app back
/// to sleep (and stops waiting for it).
pub async fn sync_done<R: Runtime>(app: &AppHandle<R>) {
    #[cfg(mobile)]
    if let Ok(native) = native(app) {
        let _ = native.0.run_mobile_plugin_async::<()>("syncDone", ()).await;
    }
    #[cfg(not(mobile))]
    let _ = app;
}

/// Hears taps and new tokens from now on. A tap from before (the one that
/// opened the app) comes at once.
///
/// # Errors
/// The native part failed, or not on a phone.
pub async fn watch<R: Runtime>(
    app: &AppHandle<R>,
    on_event: impl Fn(Event) + Send + Sync + 'static,
) -> Result<(), String> {
    #[cfg(mobile)]
    {
        #[derive(Serialize)]
        struct Watch {
            handler: tauri::ipc::Channel<serde_json::Value>,
        }
        let handler = tauri::ipc::Channel::new(move |body| {
            // One that doesn't read (from a newer native part) is passed over.
            if let tauri::ipc::InvokeResponseBody::Json(json) = body
                && let Ok(event) = serde_json::from_str::<Event>(&json)
            {
                on_event(event);
            }
            Ok(())
        });
        native(app)?
            .0
            .run_mobile_plugin_async::<()>("watch", Watch { handler })
            .await
            .map_err(|e| e.to_string())
    }
    #[cfg(not(mobile))]
    {
        let _ = (app, on_event);
        Err("Notifications are for the phone app".to_owned())
    }
}

/// What the microphone does as it listens: the words so far (`partial`),
/// the last words (`final`), and that it stopped (`end`, always last).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum Heard {
    /// Listening started.
    Ready,
    /// The words so far.
    Partial {
        /// The words.
        text: String,
    },
    /// The words, done.
    Final {
        /// The words.
        text: String,
    },
    /// It stopped (always the last event).
    End,
}

/// A newer version of the app in its store.
#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
pub struct Update {
    /// There is one, and it can be installed from the app.
    pub available: bool,
    /// Its version (an iPhone's) or version code (Android's), if known.
    #[serde(default)]
    pub version: Option<String>,
}

/// Whether the phone's store (Google Play, the App Store) has a newer
/// version of this app.
///
/// # Errors
/// The native part didn't answer.
pub async fn update_check<R: Runtime>(app: &AppHandle<R>) -> Result<Update, String> {
    #[cfg(mobile)]
    {
        native(app)?
            .0
            .run_mobile_plugin_async::<Update>("updateCheck", ())
            .await
            .map_err(|e| e.to_string())
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Ok(Update::default())
    }
}

/// Starts the update: Google Play's own update screen, or the App Store's
/// page for the app.
///
/// # Errors
/// There's no newer version, or the store didn't answer.
pub async fn update_start<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    #[cfg(mobile)]
    {
        native(app)?
            .0
            .run_mobile_plugin_async::<()>("updateStart", ())
            .await
            .map_err(|e| e.to_string())
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Err("Updates come from the store on a phone.".to_owned())
    }
}

/// Whether the phone lets the app use the microphone (and, on an iPhone,
/// speech recognition): only ever while the app is open and in front.
///
/// # Errors
/// The native part didn't answer.
pub async fn speech<R: Runtime>(app: &AppHandle<R>) -> Result<Permission, String> {
    #[cfg(mobile)]
    {
        Ok(native(app)?
            .0
            .run_mobile_plugin_async::<PermissionReply>("speech", ())
            .await
            .map_err(|e| e.to_string())?
            .state)
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Ok(Permission::Unavailable)
    }
}

/// Asks the phone's question for the microphone (on an iPhone, and speech
/// recognition), the first time someone taps it; where it stands after.
///
/// # Errors
/// The native part didn't answer.
pub async fn ask_speech<R: Runtime>(app: &AppHandle<R>) -> Result<Permission, String> {
    #[cfg(mobile)]
    {
        Ok(native(app)?
            .0
            .run_mobile_plugin_async::<PermissionReply>("askSpeech", ())
            .await
            .map_err(|e| e.to_string())?
            .state)
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Ok(Permission::Unavailable)
    }
}

/// Listens until the person stops talking (or [`stop_listening`]), turning
/// speech into words on the phone; `on_heard` hears them as they come.
///
/// # Errors
/// The microphone isn't allowed, or the phone can't listen now.
pub async fn listen<R: Runtime>(
    app: &AppHandle<R>,
    lang: Option<String>,
    again: bool,
    on_heard: impl Fn(Heard) + Send + Sync + 'static,
) -> Result<(), String> {
    #[cfg(mobile)]
    {
        #[derive(Serialize)]
        struct Listen {
            handler: tauri::ipc::Channel<serde_json::Value>,
            lang: Option<String>,
            again: bool,
        }
        let handler = tauri::ipc::Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(json) = body
                && let Ok(heard) = serde_json::from_str::<Heard>(&json)
            {
                on_heard(heard);
            }
            Ok(())
        });
        native(app)?
            .0
            .run_mobile_plugin_async::<()>(
                "listen",
                Listen {
                    handler,
                    lang,
                    again,
                },
            )
            .await
            .map_err(|e| e.to_string())
    }
    #[cfg(not(mobile))]
    {
        let _ = (app, lang, again, on_heard);
        Err("The microphone is for the phone app".to_owned())
    }
}

/// Stops listening: the last words come as `final`, then `end`.
///
/// # Errors
/// The native part didn't answer.
pub async fn stop_listening<R: Runtime>(app: &AppHandle<R>) -> Result<(), String> {
    #[cfg(mobile)]
    {
        native(app)?
            .0
            .run_mobile_plugin_async::<()>("stopListening", ())
            .await
            .map_err(|e| e.to_string())
    }
    #[cfg(not(mobile))]
    {
        let _ = app;
        Ok(())
    }
}

/// The plugin, to add to the app's builder.
#[must_use]
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    tauri::plugin::Builder::new("push")
        .setup(|app, api| {
            #[cfg(target_os = "android")]
            let handle = api.register_android_plugin("dev.oxbot.push", "PushPlugin")?;
            #[cfg(target_os = "ios")]
            let handle = api.register_ios_plugin(init_plugin_push)?;
            #[cfg(mobile)]
            app.manage(Native(handle));
            #[cfg(not(mobile))]
            let _ = (app, api);
            Ok(())
        })
        .build()
}
