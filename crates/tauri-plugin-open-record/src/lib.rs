//! Opens a file kept on the phone (one of the family's Records) in the
//! phone's own apps: on Android, "Open with" lists the apps for that kind of
//! file; on an iPhone, Quick Look shows it, with Share to send it to another
//! app. Nothing on a computer: there the home computer opens its own files.
//!
//! It also downloads one: on Android into the phone's Downloads folder
//! (Android 10 and later; older phones get the share sheet instead), on an
//! iPhone through "Save to Files", where the person picks the folder.
use std::path::Path;

#[cfg(mobile)]
use tauri::Manager as _;
use tauri::{Runtime, plugin::TauriPlugin};

#[cfg(target_os = "ios")]
tauri::ios_plugin_binding!(init_plugin_open_record);

/// The plugin's handle to its native part, kept as app state.
#[cfg(mobile)]
struct Native<R: Runtime>(tauri::plugin::PluginHandle<R>);

/// What the native part is given.
#[cfg(mobile)]
#[derive(serde::Serialize)]
struct OpenArgs<'a> {
    /// The file.
    path: &'a str,
}

/// Opens `path` in the phone's own app for its kind of file.
///
/// # Errors
/// Not on a phone, no app opens that kind of file, or the file can't be read.
pub fn open<R: Runtime>(app: &tauri::AppHandle<R>, path: &Path) -> Result<(), String> {
    #[cfg(mobile)]
    {
        let native = app
            .try_state::<Native<R>>()
            .ok_or("The phone's file opener isn't ready")?;
        let path = path.to_str().ok_or("That file's name can't be read")?;
        native
            .0
            .run_mobile_plugin::<()>("open", OpenArgs { path })
            .map_err(|e| e.to_string())
    }
    #[cfg(not(mobile))]
    {
        let _ = (app, path);
        Err("Opening a kept file is for the phone app".to_owned())
    }
}

/// What the native part is given to download a file.
#[cfg(mobile)]
#[derive(serde::Serialize)]
struct DownloadArgs<'a> {
    /// The file.
    path: &'a str,
    /// The name it's saved under.
    name: &'a str,
}

/// Where a download went, as the native part says.
#[cfg(mobile)]
#[derive(serde::Deserialize)]
struct Downloaded {
    /// `"downloads"` (in the Downloads folder), `"shared"` (the share sheet
    /// was shown: an Android before 10), or `"files"` (an iPhone's Save to
    /// Files was shown).
    #[serde(rename = "where")]
    went: String,
}

/// Downloads `path` as `name`: into the Downloads folder on Android 10 and
/// later (the share sheet before), or Save to Files on an iPhone. Returns
/// where it went: `"downloads"`, `"shared"` or `"files"`.
///
/// # Errors
/// Not on a phone, or the file can't be read or saved.
pub fn download<R: Runtime>(
    app: &tauri::AppHandle<R>,
    path: &Path,
    name: &str,
) -> Result<String, String> {
    #[cfg(mobile)]
    {
        let native = app
            .try_state::<Native<R>>()
            .ok_or("The phone's file saver isn't ready")?;
        let path = path.to_str().ok_or("That file's name can't be read")?;
        native
            .0
            .run_mobile_plugin::<Downloaded>("download", DownloadArgs { path, name })
            .map(|d| d.went)
            .map_err(|e| e.to_string())
    }
    #[cfg(not(mobile))]
    {
        let _ = (app, path, name);
        Err("Downloading a kept file this way is for the phone app".to_owned())
    }
}

/// The plugin, to add to the app's builder.
#[must_use]
pub fn init<R: Runtime>() -> TauriPlugin<R> {
    tauri::plugin::Builder::new("open-record")
        .setup(|app, api| {
            #[cfg(target_os = "android")]
            let handle = api.register_android_plugin("dev.oxbot.openrecord", "OpenRecordPlugin")?;
            #[cfg(target_os = "ios")]
            let handle = api.register_ios_plugin(init_plugin_open_record)?;
            #[cfg(mobile)]
            app.manage(Native(handle));
            #[cfg(not(mobile))]
            let _ = (app, api);
            Ok(())
        })
        .build()
}
