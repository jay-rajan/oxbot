//! Push notifications for a phone paired with a cloud home: the phone gives
//! accounts its push token, and reads or changes what it's told about.
//! Accounts keeps both on this device (found by its wake key) and checks
//! them before every push; the home never needs to know them.
//!
//! A home that doesn't sleep (a Mac) has no accounts: nothing is pushed.

use serde::{Deserialize, Serialize};

use crate::{DeviceError, HomeComputer, post_service, service_message};

/// Which push service the token is from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    /// Firebase Cloud Messaging, on Android.
    Android,
    /// An iPhone (Firebase hands the push to Apple).
    Ios,
}

/// What this phone is told about, as accounts keeps it. Everything is on
/// until the person turns it off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "four independent switches, as accounts keeps them"
)]
pub struct Notifications {
    /// Notifications at all: off, nothing is sent to this phone.
    #[serde(default = "on")]
    pub all: bool,
    /// A scheduled run finished, failed or was skipped.
    #[serde(default = "on")]
    pub results: bool,
    /// A bot needs an OK, or someone to sign in.
    #[serde(default = "on")]
    pub asks: bool,
    /// A kid's message is held for a parent (admins only).
    #[serde(default = "on")]
    pub kids: bool,
}

const fn on() -> bool {
    true
}

impl Default for Notifications {
    fn default() -> Self {
        Self {
            all: true,
            results: true,
            asks: true,
            kids: true,
        }
    }
}

/// A change to [`Notifications`]: only the switches given change. None
/// given: it only reads them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationsChange {
    /// [`Notifications::all`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub all: Option<bool>,
    /// [`Notifications::results`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub results: Option<bool>,
    /// [`Notifications::asks`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asks: Option<bool>,
    /// [`Notifications::kids`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kids: Option<bool>,
}

/// Accounts' address and this device's wake key, for a cloud home.
fn accounts(home_computer: &HomeComputer) -> Option<(&str, &str)> {
    let wake = home_computer.wake.as_ref()?;
    let base = wake.url.strip_suffix("/api/v1/wake")?;
    Some((base, &wake.key))
}

/// Whether `home_computer` can send this phone notifications (a cloud home).
#[must_use]
pub fn offered(home_computer: &HomeComputer) -> bool {
    accounts(home_computer).is_some()
}

fn not_cloud() -> DeviceError {
    DeviceError::Refused("Notifications are for a family's cloud computer.".to_owned())
}

/// Accounts from before notifications.
fn not_yet() -> DeviceError {
    DeviceError::Refused("oxbot's service doesn't send notifications yet.".to_owned())
}

/// Gives accounts this phone's push `token` (empty: it forgets the one it
/// had, so nothing more is sent here).
///
/// # Errors
/// Not a cloud home, accounts can't be reached, doesn't know this phone
/// ([`DeviceError::Unpaired`]), or refuses, in words.
pub async fn send_token(
    home_computer: &HomeComputer,
    token: &str,
    platform: Platform,
) -> Result<(), DeviceError> {
    let (base, key) = accounts(home_computer).ok_or_else(not_cloud)?;
    let body = serde_json::to_vec(&serde_json::json!({ "token": token, "platform": platform }))
        .map_err(|e| DeviceError::BadReply(e.to_string()))?;
    let (status, answer) =
        post_service(&format!("{base}/api/v1/device/push"), Some(key), Some(body)).await?;
    match status {
        200..=299 => Ok(()),
        401 => Err(DeviceError::Unpaired),
        404 => Err(not_yet()),
        _ => Err(DeviceError::Refused(service_message(&answer))),
    }
}

/// Changes what this phone is told about (only the switches in `change`;
/// none: nothing changes), and answers what it is now.
///
/// # Errors
/// As [`send_token`].
pub async fn notifications(
    home_computer: &HomeComputer,
    change: &NotificationsChange,
) -> Result<Notifications, DeviceError> {
    let (base, key) = accounts(home_computer).ok_or_else(not_cloud)?;
    // Only reading: an empty body.
    let body = if *change == NotificationsChange::default() {
        None
    } else {
        Some(serde_json::to_vec(change).map_err(|e| DeviceError::BadReply(e.to_string()))?)
    };
    let (status, answer) = post_service(
        &format!("{base}/api/v1/device/notifications"),
        Some(key),
        body,
    )
    .await?;
    match status {
        200 => serde_json::from_slice(&answer).map_err(|e| DeviceError::BadReply(e.to_string())),
        401 => Err(DeviceError::Unpaired),
        404 => Err(not_yet()),
        _ => Err(DeviceError::Refused(service_message(&answer))),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::panic, reason = "test")]
    use super::*;
    use crate::Wake;

    /// A stand-in accounts: answers every request with `status` and `body`,
    /// and hands each request it got (head and body) to the test.
    async fn accounts_service(
        status: u16,
        body: &'static str,
    ) -> (HomeComputer, tokio::sync::mpsc::Receiver<String>) {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                // The whole request: its head, then as much body as it says.
                let mut got = Vec::new();
                let mut buf = vec![0; 4096];
                loop {
                    let n = s.read(&mut buf).await.unwrap();
                    got.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&got).to_ascii_lowercase();
                    if let Some(end) = text.find("\r\n\r\n") {
                        let len = text
                            .lines()
                            .find_map(|l| l.strip_prefix("content-length:"))
                            .and_then(|v| v.trim().parse::<usize>().ok())
                            .unwrap_or(0);
                        if got.len() >= end + 4 + len {
                            break;
                        }
                    }
                    if n == 0 {
                        break;
                    }
                }
                let _ = tx.send(String::from_utf8_lossy(&got).into_owned()).await;
                let answer = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                s.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        let home = HomeComputer {
            hosts: Vec::new(),
            fingerprint: "ab".into(),
            name: "The Rajans".into(),
            wake: Some(Wake {
                url: format!("http://{addr}/api/v1/wake"),
                key: "wake-secret".into(),
            }),
        };
        (home, rx)
    }

    fn body_of(request: &str) -> serde_json::Value {
        let body = request.split("\r\n\r\n").nth(1).unwrap_or("");
        if body.is_empty() {
            serde_json::Value::Null
        } else {
            serde_json::from_str(body).unwrap()
        }
    }

    #[tokio::test]
    async fn the_token_goes_to_accounts_with_the_wake_key() {
        let (home, mut asked) = accounts_service(200, r#"{"ok":true}"#).await;
        send_token(&home, "fcm-token-1", Platform::Android)
            .await
            .unwrap();
        let request = asked.recv().await.unwrap();
        assert!(
            request.starts_with("POST /api/v1/device/push "),
            "{request}"
        );
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer wake-secret")
        );
        assert_eq!(
            body_of(&request),
            serde_json::json!({"token": "fcm-token-1", "platform": "android"})
        );

        // An empty token clears it; an iPhone says so.
        send_token(&home, "", Platform::Ios).await.unwrap();
        let request = asked.recv().await.unwrap();
        assert_eq!(
            body_of(&request),
            serde_json::json!({"token": "", "platform": "ios"})
        );
    }

    #[tokio::test]
    async fn a_phone_accounts_forgot_is_unpaired() {
        let (home, _) = accounts_service(401, r#"{"error":{"code":401,"message":"no"}}"#).await;
        assert!(matches!(
            send_token(&home, "t", Platform::Ios).await,
            Err(DeviceError::Unpaired)
        ));
        assert!(matches!(
            notifications(&home, &NotificationsChange::default()).await,
            Err(DeviceError::Unpaired)
        ));
    }

    #[tokio::test]
    async fn accounts_from_before_notifications_says_so_in_words() {
        let (home, _) = accounts_service(404, r#"{"detail":"Not Found"}"#).await;
        let err = notifications(&home, &NotificationsChange::default())
            .await
            .unwrap_err();
        assert_eq!(
            err.to_string(),
            "oxbot's service doesn't send notifications yet."
        );
    }

    #[tokio::test]
    async fn reading_sends_nothing_and_answers_the_switches() {
        let (home, mut asked) = accounts_service(
            200,
            r#"{"all":true,"results":false,"asks":true,"kids":true}"#,
        )
        .await;
        let now = notifications(&home, &NotificationsChange::default())
            .await
            .unwrap();
        assert_eq!(
            now,
            Notifications {
                all: true,
                results: false,
                asks: true,
                kids: true
            }
        );
        let request = asked.recv().await.unwrap();
        assert!(
            request.starts_with("POST /api/v1/device/notifications "),
            "{request}"
        );
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer wake-secret")
        );
        assert!(
            request.to_ascii_lowercase().contains("content-length: 0"),
            "{request}"
        );
        assert_eq!(body_of(&request), serde_json::Value::Null);
    }

    #[tokio::test]
    async fn a_change_sends_only_the_switch_changed() {
        // Accounts leaving a switch out (an older one): it counts as on.
        let (home, mut asked) = accounts_service(200, r#"{"all":true,"results":false}"#).await;
        let change = NotificationsChange {
            results: Some(false),
            ..NotificationsChange::default()
        };
        let now = notifications(&home, &change).await.unwrap();
        assert!(!now.results && now.all && now.asks && now.kids);
        let request = asked.recv().await.unwrap();
        assert_eq!(body_of(&request), serde_json::json!({"results": false}));
    }

    #[tokio::test]
    async fn a_mac_home_has_no_notifications() {
        let home = HomeComputer {
            hosts: vec!["192.168.1.20:7879".into()],
            fingerprint: "ab".into(),
            name: "Mac".into(),
            wake: None,
        };
        assert!(!offered(&home));
        assert!(matches!(
            send_token(&home, "t", Platform::Android).await,
            Err(DeviceError::Refused(_))
        ));
    }
}
