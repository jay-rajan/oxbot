//! Catching up in the background: a silent "sync" push (accounts sends one
//! when the home has something this phone hasn't seen) wakes the app for a
//! few seconds, and the phone's copy fetches what's new, so the app opens on
//! it. Only when no link is open (the page's own link catches up by itself).

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use oxbot_device::Message;
use tauri::{AppHandle, Manager as _};

use super::{Device, lock, now_ms, paired, with_copy};

/// How long without a word before the catch-up counts as done.
const QUIET: Duration = Duration::from_secs(3);
/// The most a catch-up takes (an iPhone gives about 30 s in the background).
const LONGEST: Duration = Duration::from_secs(22);

/// Fetches what's new into the phone's copy; says why not, or how much came.
pub(super) async fn catch_up(app: &AppHandle, device: &Device) -> Result<usize, String> {
    if device.link.lock().await.is_some() {
        return Err("a link is open already".to_owned());
    }
    let paired = paired(app, device).await?.ok_or("not paired")?;
    // Make sure the copy is open (and so knows where each bot is).
    with_copy(app, device, &paired.person, |_| Ok(()));
    let since = lock(&device.copy)
        .as_ref()
        .and_then(|copy| copy.last_seqs().ok())
        .unwrap_or_default();
    let (_, socket) = oxbot_device::connect(&paired)
        .await
        .map_err(|e| e.to_string())?;
    let (mut sink, mut stream) = socket.split();
    // The page's own asks (oxbot-protocol's ClientMsg): the bot list, then
    // each bot from where the copy is.
    let mut asks = vec![serde_json::json!({"type": "list_bots"})];
    asks.extend(
        since.into_iter().map(
            |(bot, since)| serde_json::json!({"type": "subscribe", "bot": bot, "since": since}),
        ),
    );
    for ask in asks {
        sink.send(Message::Text(ask.to_string().into()))
            .await
            .map_err(|e| e.to_string())?;
    }
    let mut heard = 0;
    let ends = tokio::time::Instant::now() + LONGEST;
    loop {
        let wait = QUIET.min(ends.saturating_duration_since(tokio::time::Instant::now()));
        match tokio::time::timeout(wait, stream.next()).await {
            Ok(Some(Ok(Message::Text(text)))) => {
                heard += 1;
                with_copy(app, device, &paired.person, |copy| {
                    copy.record(&text, now_ms())
                });
            }
            Ok(Some(Ok(_))) => {}
            Ok(Some(Err(_)) | None) | Err(_) => break,
        }
        if tokio::time::Instant::now() >= ends {
            break;
        }
    }
    let _ = sink.close().await;
    Ok(heard)
}

/// A sync push came: catches up, then tells the phone it's done (an iPhone
/// waits for that before putting the app back to sleep).
pub(super) fn on_sync(app: &AppHandle) {
    // One at a time: a second push while catching up adds nothing.
    static RUNNING: AtomicBool = AtomicBool::new(false);
    if RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let device = std::sync::Arc::clone(&app.state::<std::sync::Arc<Device>>());
        match catch_up(&app, &device).await {
            Ok(n) => tracing::info!(messages = n, "caught up in the background"),
            Err(err) => tracing::info!(%err, "no background catch-up"),
        }
        RUNNING.store(false, Ordering::SeqCst);
        tauri_plugin_push::sync_done(&app).await;
    });
}
