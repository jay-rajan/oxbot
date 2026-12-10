//! The device side of the link to the home computer.
//!
//! A device (a phone, or a laptop in device mode) pairs once by reading the
//! home computer's pairing link (the QR code), then connects to the home computer's device door
//! over TLS. The home computer made its own certificate, so instead of trusting
//! certificate authorities the device checks that the certificate's SHA-256
//! matches the fingerprint in the pairing link ("pinning"). Nothing goes
//! anywhere but the home computer.
//!
//! - [`PairLink::parse`] reads `oxbot://pair?h=…&f=…&c=…&n=…`, and
//!   [`PairLink::to_link`] writes it (the home computer uses this crate for both, so
//!   the format has one owner).
//! - [`pair`] sends the code and gets this device's key: a [`Paired`] to keep.
//! - A home that sleeps (a cloud home) has a [`Wake`] service in its link:
//!   before connecting, the device asks it to wake the home and where the
//!   home is now, then connects to the home itself as always.
//! - [`fetch`] gets a page from the home computer; [`connect`] opens the WebSocket.
//! - [`cloud`] signs in to oxbot's cloud (a rented computer): the answer
//!   is a pairing link, as if read from a QR code.
//! - [`push`] gives a cloud home's accounts this phone's push token and
//!   its notification switches.
//! - [`copy::ChatCopy`] keeps the phone's own copy of its chats, for
//!   reading away from home.

pub mod cloud;
pub mod copy;
pub mod page;
pub mod push;
pub mod records;

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt as _, Full, Limited};
use oxbot_protocol::{PairReply, PairRequest};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use tokio_rustls::client::TlsStream;

/// The name the home computer's certificate is made for. The value keeps
/// the old name: certificates already made, and the devices pinned to
/// them, carry it.
pub const CERT_NAME: &str = "oxbot-farm";
/// How long the home computer has to answer a request.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(30);
/// How long the wake service has to wake the home and answer: a resume
/// takes seconds, but the first wake on a new home image pulls it and boots
/// afresh (the service waits up to 150 s for that, behind a 240 s limit).
const WAKE_TIMEOUT: Duration = Duration::from_secs(200);
/// How long the wake service's answer is used before asking again.
const WAKE_KEPT: Duration = Duration::from_secs(60);
/// How long to wait for one address before trying the next.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(4);
/// The most a page may be.
const MAX_BODY: usize = 8 * 1024 * 1024;

/// What went wrong talking to the home computer.
#[derive(Debug, thiserror::Error)]
pub enum DeviceError {
    /// The scanned or pasted link isn't an oxbot pairing link.
    #[error(
        "That isn't an oxbot pairing code. Scan the QR code in Settings → Devices on the home computer."
    )]
    BadLink,
    /// None of the home computer's addresses answered.
    #[error(
        "Can't reach the home computer. Check that this phone is on the same Wi-Fi as the home computer and oxbot is running there."
    )]
    Unreachable,
    /// Something answered, but its certificate isn't the home computer's.
    #[error(
        "Something on this Wi-Fi answered as the home computer but isn't it (its certificate doesn't match), so oxbot didn't connect."
    )]
    WrongHomeComputer,
    /// The home computer doesn't know this device's key (it was removed).
    #[error("The home computer doesn't know this phone any more (it was removed). Pair it again.")]
    Unpaired,
    /// The home computer couldn't answer just now (it's still paired); try again.
    #[error("{0}")]
    Busy(String),
    /// The home computer said no, with its reason.
    #[error("{0}")]
    Refused(String),
    /// The home computer's answer made no sense.
    #[error("The home computer's answer couldn't be read: {0}")]
    BadReply(String),
    /// The WebSocket failed.
    #[error("connection: {0}")]
    WebSocket(#[from] tokio_tungstenite::tungstenite::Error),
}

/// Where the home computer is and how to recognize it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HomeComputer {
    /// Addresses to try, best first, e.g. `192.168.1.20:7879`.
    pub hosts: Vec<String>,
    /// SHA-256 of the home computer's certificate, lowercase hex.
    pub fingerprint: String,
    /// The home computer's name, e.g. `Jay's Mac mini`.
    pub name: String,
    /// For a home that sleeps: who wakes it and says where it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wake: Option<Wake>,
}

/// The service that wakes a home that sleeps (a cloud home) and says where
/// it is now. The device then connects to the home itself, checking its
/// certificate as always; the service never carries the connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wake {
    /// `https://…`; plain `http://` only on this network (a private or
    /// loopback address), for testing.
    pub url: String,
    /// The home's wake key: a secret, kept with the device's own key.
    pub key: String,
}

impl Wake {
    /// Whether `url` is one a device may call.
    fn usable(url: &str) -> bool {
        let Ok(u) = url::Url::parse(url) else {
            return false;
        };
        if !u.username().is_empty() || u.password().is_some() || u.fragment().is_some() {
            return false;
        }
        match u.scheme() {
            "https" => u.host().is_some(),
            "http" => match u.host() {
                Some(url::Host::Ipv4(ip)) => ip.is_private() || ip.is_loopback(),
                Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
                Some(url::Host::Domain(d)) => d.eq_ignore_ascii_case("localhost"),
                None => false,
            },
            _ => false,
        }
    }
}

/// A pairing link, read from the QR code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairLink {
    /// The home computer.
    pub home_computer: HomeComputer,
    /// The one-time code.
    pub code: String,
}

impl PairLink {
    /// Reads `oxbot://pair?h=<host:port>&h=…&f=<fingerprint>&c=<code>&n=<name>`,
    /// plus `w=<wake url>&wk=<wake key>` for a home that sleeps (which may
    /// then leave out `h`: the wake service says where it is).
    ///
    /// # Errors
    /// [`DeviceError::BadLink`] if anything is missing.
    pub fn parse(link: &str) -> Result<Self, DeviceError> {
        let url = url::Url::parse(link.trim()).map_err(|_| DeviceError::BadLink)?;
        if url.scheme() != "oxbot" || url.host_str() != Some("pair") {
            return Err(DeviceError::BadLink);
        }
        let mut hosts = Vec::new();
        let (mut fingerprint, mut code, mut name) = (None, None, None);
        let (mut wake_url, mut wake_key) = (None, None);
        for (k, v) in url.query_pairs() {
            match k.as_ref() {
                "h" if !v.is_empty() => hosts.push(v.into_owned()),
                "f" => fingerprint = Some(v.to_ascii_lowercase()),
                "c" => code = Some(v.into_owned()),
                "n" => name = Some(v.into_owned()),
                "w" => wake_url = Some(v.into_owned()),
                "wk" => wake_key = Some(v.into_owned()),
                _ => {}
            }
        }
        let wake = match (wake_url, wake_key) {
            (None, None) => None,
            (Some(url), Some(key)) if Wake::usable(&url) && !key.is_empty() => {
                Some(Wake { url, key })
            }
            _ => return Err(DeviceError::BadLink),
        };
        let fingerprint = fingerprint
            .filter(|f| f.len() == 64 && f.bytes().all(|b| b.is_ascii_hexdigit()))
            .ok_or(DeviceError::BadLink)?;
        let code = code.filter(|c| !c.is_empty()).ok_or(DeviceError::BadLink)?;
        if hosts.is_empty() && wake.is_none() {
            return Err(DeviceError::BadLink);
        }
        Ok(Self {
            home_computer: HomeComputer {
                hosts,
                fingerprint,
                name: name.unwrap_or_else(|| "oxbot".to_owned()),
                wake,
            },
            code,
        })
    }

    /// The link for the QR code:
    /// `oxbot://pair?h=<host:port>&h=…&f=<fingerprint>&c=<code>&n=<home_computer name>`.
    #[must_use]
    pub fn to_link(&self) -> String {
        let mut url = url::Url::parse("oxbot://pair").unwrap_or_else(|_| unreachable!());
        {
            let mut q = url.query_pairs_mut();
            for host in &self.home_computer.hosts {
                q.append_pair("h", host);
            }
            q.append_pair("f", &self.home_computer.fingerprint);
            q.append_pair("c", &self.code);
            q.append_pair("n", &self.home_computer.name);
            if let Some(wake) = &self.home_computer.wake {
                q.append_pair("w", &wake.url);
                q.append_pair("wk", &wake.key);
            }
        }
        url.to_string()
    }
}

/// A paired device: what it keeps to connect from now on. `key` is a secret:
/// keep it in the platform's secure storage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paired {
    /// The home computer. Pairings saved before the rename call it `farm`.
    #[serde(alias = "farm")]
    pub home_computer: HomeComputer,
    /// This device's id on the home computer.
    pub id: String,
    /// Who this device belongs to.
    pub person: String,
    /// This device's key.
    pub key: String,
}

/// Pairs with the home computer in `link`, calling this device `device`.
///
/// # Errors
/// The home computer can't be reached or isn't the one in the link, or the code is
/// wrong or ran out.
pub async fn pair(link: &PairLink, device: &str) -> Result<Paired, DeviceError> {
    let body = serde_json::to_vec(&PairRequest {
        code: link.code.clone(),
        device: device.to_owned(),
    })
    .map_err(|e| DeviceError::BadReply(e.to_string()))?;
    let (_, reply) = request(&link.home_computer, "POST", "/pair", None, Some(&body)).await?;
    let reply: PairReply =
        serde_json::from_slice(&reply).map_err(|e| DeviceError::BadReply(e.to_string()))?;
    // A cloud home's accounts service gives each device its own wake key.
    let wake = match (&link.home_computer.wake, reply.wake_key) {
        (Some(wake), Some(key)) => Some(Wake {
            url: wake.url.clone(),
            key,
        }),
        (wake, _) => wake.clone(),
    };
    Ok(Paired {
        home_computer: HomeComputer {
            name: reply.home_computer,
            wake,
            ..link.home_computer.clone()
        },
        id: reply.id,
        person: reply.person,
        key: reply.key,
    })
}

/// Gets `path` (e.g. `/`) from the home computer. Returns which address answered and
/// the body.
///
/// # Errors
/// The home computer can't be reached, isn't the right one, or doesn't know this device.
pub async fn fetch(paired: &Paired, path: &str) -> Result<(String, Vec<u8>), DeviceError> {
    request(&paired.home_computer, "GET", path, Some(&paired.key), None).await
}

/// Signs this device out of the home computer: it's unpaired there (its
/// key, and a cloud home's wake key for it, stop working). The person and
/// their chats stay on the home computer. Already removed counts as done.
///
/// # Errors
/// The home computer can't be reached, or refuses.
pub async fn sign_out(paired: &Paired) -> Result<(), DeviceError> {
    match request(
        &paired.home_computer,
        "POST",
        "/sign-out",
        Some(&paired.key),
        Some(b""),
    )
    .await
    {
        Ok(_) | Err(DeviceError::Unpaired) => Ok(()),
        Err(err) => Err(err),
    }
}

/// The records this phone keeps a copy of (see [`records`]).
///
/// # Errors
/// The home computer can't be reached, refuses, or answers something else.
pub async fn kept_records(paired: &Paired) -> Result<Vec<oxbot_protocol::KeptRecord>, DeviceError> {
    let (_, body) = fetch(paired, "/records").await?;
    serde_json::from_slice(&body).map_err(|e| DeviceError::BadReply(e.to_string()))
}

/// The largest record a phone keeps a copy of.
const MAX_RECORD: usize = 200 * 1024 * 1024;

/// Record `id`'s file. A big one may take minutes on slow Wi-Fi.
///
/// # Errors
/// The home computer can't be reached, or refuses (not this phone's record).
pub async fn kept_record(paired: &Paired, id: i64) -> Result<Vec<u8>, DeviceError> {
    let path = format!("/records/{id}");
    let limits = (MAX_RECORD, Duration::from_secs(600));
    let (_, body) = request_within(
        &paired.home_computer,
        "GET",
        &path,
        Some(&paired.key),
        None,
        limits,
    )
    .await?;
    Ok(body)
}

/// A file sent in bot `bot`'s chat (message `seq`, file `id`), whole: a
/// photo to show full screen. A big one may take a while on slow Wi-Fi.
///
/// # Errors
/// The home computer can't be reached, or refuses (not a bot this person
/// sees, or the file is gone).
pub async fn chat_file(paired: &Paired, bot: &str, seq: u64, id: &str) -> Result<Vec<u8>, DeviceError> {
    let enc = |s: &str| -> String {
        s.bytes()
            .map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect()
    };
    let path = format!("/files/{}/{seq}/{}", enc(bot), enc(id));
    let limits = (MAX_RECORD, Duration::from_secs(300));
    let (_, body) = request_within(&paired.home_computer, "GET", &path, Some(&paired.key), None, limits).await?;
    Ok(body)
}

/// Sends a file for the next message to bot `bot`, as the page's own
/// uploads do (`POST /upload`). The answer is the file as the home computer
/// took it (an `Attachment`, JSON), for the page.
///
/// # Errors
/// The home computer can't be reached, or refuses the file (too big, a
/// kind it can't read, not a bot this person may use): the reason in
/// plain words.
pub async fn upload(
    paired: &Paired,
    bot: &str,
    name: &str,
    bytes: &[u8],
) -> Result<Vec<u8>, DeviceError> {
    let query: String = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("bot", bot)
        .append_pair("name", name)
        .finish();
    let path = format!("/upload?{query}");
    let limits = (64 * 1024, Duration::from_secs(600));
    match request_within(
        &paired.home_computer,
        "POST",
        &path,
        Some(&paired.key),
        Some(bytes),
        limits,
    )
    .await
    {
        Ok((_, body)) => Ok(body),
        // The home computer says why in `{"error": "…"}`.
        Err(DeviceError::Refused(text)) => Err(DeviceError::Refused(
            serde_json::from_str::<serde_json::Value>(&text)
                .ok()
                .and_then(|v| v.get("error")?.as_str().map(str::to_owned))
                .unwrap_or(text),
        )),
        Err(e) => Err(e),
    }
}

/// A WebSocket message.
pub use tokio_tungstenite::tungstenite::Message;

/// A WebSocket to the home computer, through TLS.
pub type Socket = tokio_tungstenite::WebSocketStream<TlsStream<TcpStream>>;

/// Opens the WebSocket to the home computer. Returns which address answered.
///
/// # Errors
/// The home computer can't be reached, isn't the right one, or doesn't know this device.
pub async fn connect(paired: &Paired) -> Result<(String, Socket), DeviceError> {
    use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
    use tokio_tungstenite::tungstenite::http::HeaderValue;
    let (host, tls) = open(&paired.home_computer).await?;
    let mut req = format!("ws://{CERT_NAME}/ws").into_client_request()?;
    let bearer = HeaderValue::from_str(&format!("Bearer {}", paired.key))
        .map_err(|e| DeviceError::BadReply(e.to_string()))?;
    req.headers_mut().insert("authorization", bearer);
    match tokio_tungstenite::client_async(req, tls).await {
        Ok((socket, _)) => Ok((host, socket)),
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) if resp.status().as_u16() == 401 => {
            Err(DeviceError::Unpaired)
        }
        Err(e) => Err(e.into()),
    }
}

/// One HTTP request over a fresh TLS connection.
async fn request(
    home_computer: &HomeComputer,
    method: &str,
    path: &str,
    key: Option<&str>,
    body: Option<&[u8]>,
) -> Result<(String, Vec<u8>), DeviceError> {
    request_within(
        home_computer,
        method,
        path,
        key,
        body,
        (MAX_BODY, ANSWER_TIMEOUT),
    )
    .await
}

/// [`request`] with its own limits: the most bytes the answer may have, and
/// how long it may take.
async fn request_within(
    home_computer: &HomeComputer,
    method: &str,
    path: &str,
    key: Option<&str>,
    body: Option<&[u8]>,
    (max_body, answer_timeout): (usize, Duration),
) -> Result<(String, Vec<u8>), DeviceError> {
    let bad = |e: &dyn std::fmt::Display| DeviceError::BadReply(e.to_string());
    let (host, tls) = open(home_computer).await?;
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(tls))
            .await
            .map_err(|e| bad(&e))?;
    // Drives the connection; ends when the answer is read and `sender` drops.
    tokio::spawn(async move {
        if let Err(err) = connection.await {
            tracing::debug!(%err, "the link to the home computer closed");
        }
    });
    let mut req = hyper::Request::builder()
        .method(method)
        .uri(path)
        .header(hyper::header::HOST, CERT_NAME);
    if let Some(key) = key {
        req = req.header(hyper::header::AUTHORIZATION, format!("Bearer {key}"));
    }
    if body.is_some() {
        req = req.header(hyper::header::CONTENT_TYPE, "application/json");
    }
    let req = req
        .body(Full::new(Bytes::copy_from_slice(body.unwrap_or_default())))
        .map_err(|e| bad(&e))?;
    let answer = async {
        let resp = sender.send_request(req).await.map_err(|e| bad(&e))?;
        let status = resp.status().as_u16();
        // A cut-off answer is an error here, never a short page.
        let body = Limited::new(resp.into_body(), max_body)
            .collect()
            .await
            .map_err(|e| bad(&e))?
            .to_bytes()
            .to_vec();
        Ok::<_, DeviceError>((status, body))
    };
    let (status, body) = tokio::time::timeout(answer_timeout, answer)
        .await
        .map_err(|_| bad(&"the home computer took too long to answer"))??;
    match status {
        200 => Ok((host, body)),
        401 => Err(DeviceError::Unpaired),
        503 => Err(DeviceError::Busy(
            String::from_utf8_lossy(&body).trim().to_owned(),
        )),
        _ => Err(DeviceError::Refused(
            String::from_utf8_lossy(&body).trim().to_owned(),
        )),
    }
}

/// Opens TLS to the first of the home computer's addresses that answers, checking the
/// certificate is the pinned one. A home that sleeps is woken first (see
/// [`Wake`]); the addresses its wake service gives come first.
async fn open(home_computer: &HomeComputer) -> Result<(String, TlsStream<TcpStream>), DeviceError> {
    let hosts = match &home_computer.wake {
        None => home_computer.hosts.clone(),
        Some(wake) => {
            let mut hosts = woken(wake).await?;
            for h in &home_computer.hosts {
                if !hosts.contains(h) {
                    hosts.push(h.clone());
                }
            }
            hosts
        }
    };
    let found = open_any(&home_computer.fingerprint, &hosts).await;
    if found.is_err()
        && let Some(wake) = &home_computer.wake
    {
        // The home may have gone to sleep since: ask again next time.
        forget_woken(wake);
    }
    found
}

async fn open_any(
    fingerprint: &str,
    hosts: &[String],
) -> Result<(String, TlsStream<TcpStream>), DeviceError> {
    let connector = connector(fingerprint)?;
    let name = ServerName::try_from(CERT_NAME).map_err(|e| DeviceError::BadReply(e.to_string()))?;
    let mut wrong_home_computer = false;
    for host in hosts {
        let Ok(Ok(tcp)) = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(host)).await
        else {
            tracing::debug!(host, "the home computer didn't answer here");
            continue;
        };
        let _ = tcp.set_nodelay(true);
        match tokio::time::timeout(CONNECT_TIMEOUT, connector.connect(name.clone(), tcp)).await {
            Ok(Ok(tls)) => return Ok((host.clone(), tls)),
            Ok(Err(err)) => {
                tracing::warn!(host, %err, "TLS to the home computer failed");
                wrong_home_computer |= err.to_string().contains("pinned");
            }
            Err(_) => tracing::debug!(host, "TLS to the home computer took too long"),
        }
    }
    Err(if wrong_home_computer {
        DeviceError::WrongHomeComputer
    } else {
        DeviceError::Unreachable
    })
}

/// Addresses wake services gave lately, by wake url: when, and where.
type Woken = std::sync::Mutex<std::collections::HashMap<String, (std::time::Instant, Vec<String>)>>;

fn woken_cache() -> &'static Woken {
    static CACHE: std::sync::OnceLock<Woken> = std::sync::OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn forget_woken(wake: &Wake) {
    woken_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .remove(&wake.url);
}

/// Whether this device missed anything on `home_computer` since it was last
/// connected, asked of its wake service's accounts (without waking it). A
/// home that doesn't sleep, or a wake service that can't say: true.
///
/// # Errors
/// Accounts can't be reached, or refused this device.
pub async fn missed_anything(home_computer: &HomeComputer) -> Result<bool, DeviceError> {
    let Some(wake) = &home_computer.wake else {
        return Ok(true);
    };
    let Some(base) = wake.url.strip_suffix("/api/v1/wake") else {
        return Ok(true);
    };
    let (status, body) =
        post_service(&format!("{base}/api/v1/changes"), Some(&wake.key), None).await?;
    match status {
        200 => serde_json::from_slice::<serde_json::Value>(&body)
            .map(|v| v["changed"].as_bool().unwrap_or(true))
            .map_err(|e| DeviceError::BadReply(e.to_string())),
        401 => Err(DeviceError::Unpaired),
        // Accounts older than this: it can't say.
        404 => Ok(true),
        _ => Err(DeviceError::Refused(service_message(&body))),
    }
}

/// Deletes the family of a cloud home and everything it has in the cloud,
/// asked by its owner after confirming twice (`confirm`: the word they
/// typed). Accounts checks this device is the owner's; it carries on in the
/// background (the home computer itself is deleted).
///
/// # Errors
/// Not a cloud home, accounts can't be reached, or it refuses (not the
/// owner, or not confirmed), in words.
pub async fn delete_family(home_computer: &HomeComputer, confirm: &str) -> Result<(), DeviceError> {
    let base = home_computer
        .wake
        .as_ref()
        .and_then(|w| w.url.strip_suffix("/api/v1/wake").map(|b| (b, &w.key)));
    let Some((base, key)) = base else {
        return Err(DeviceError::Refused(
            "This home isn't one of oxbot's cloud computers.".to_owned(),
        ));
    };
    let body = serde_json::to_vec(&serde_json::json!({ "confirm": confirm }))
        .map_err(|e| DeviceError::BadReply(e.to_string()))?;
    let (status, answer) = post_service(
        &format!("{base}/api/v1/family/delete"),
        Some(key),
        Some(body),
    )
    .await?;
    match status {
        202 => Ok(()),
        _ => Err(DeviceError::Refused(service_message(&answer))),
    }
}

/// Where the home is, if a wake service said so in the last minute.
fn recently_woken(wake: &Wake) -> Option<Vec<String>> {
    woken_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get(&wake.url)
        .filter(|(at, _)| at.elapsed() < WAKE_KEPT)
        .map(|(_, hosts)| hosts.clone())
}

/// Whether connecting to `home_computer` asks its wake service first (it
/// may be asleep, and starting it takes a while): the page can say so.
#[must_use]
pub fn needs_wake(home_computer: &HomeComputer) -> bool {
    home_computer
        .wake
        .as_ref()
        .is_some_and(|wake| recently_woken(wake).is_none())
}

/// Where the home is, awake: from the last minute, or by asking its wake
/// service (which starts it if it's asleep, and answers once it's ready).
/// One wake at a time: a page and an upload opening together share it.
async fn woken(wake: &Wake) -> Result<Vec<String>, DeviceError> {
    static WAKING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    if let Some(hosts) = recently_woken(wake) {
        return Ok(hosts);
    }
    let _one = WAKING.lock().await;
    if let Some(hosts) = recently_woken(wake) {
        return Ok(hosts);
    }
    let hosts = tokio::time::timeout(WAKE_TIMEOUT, wake_home(wake))
        .await
        .map_err(|_| {
            DeviceError::Busy(
                "Your home is taking too long to wake up. Try again in a minute.".to_owned(),
            )
        })??;
    woken_cache()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(wake.url.clone(), (std::time::Instant::now(), hosts.clone()));
    Ok(hosts)
}

/// What a wake service answers.
#[derive(Debug, Deserialize)]
struct WakeReply {
    hosts: Vec<String>,
}

/// Asks `wake` to wake the home: `POST <url>` with the wake key.
async fn wake_home(wake: &Wake) -> Result<Vec<String>, DeviceError> {
    let (status, body) = post_service(&wake.url, Some(&wake.key), None).await?;
    match status {
        200 => {
            let reply: WakeReply =
                serde_json::from_slice(&body).map_err(|e| DeviceError::BadReply(e.to_string()))?;
            Ok(reply.hosts)
        }
        401 => Err(DeviceError::Unpaired),
        503 | 504 => Err(DeviceError::Busy(service_message(&body))),
        _ => Err(DeviceError::Refused(service_message(&body))),
    }
}

/// The reason in a cloud service's error answer
/// (`{"error": {"message": …}}`), or its text. A web page (a front end's
/// own error) isn't shown to people.
fn service_message(body: &[u8]) -> String {
    if let Some(message) = serde_json::from_slice::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v["error"]["message"].as_str().map(str::to_owned))
    {
        return message;
    }
    let text = String::from_utf8_lossy(body).trim().to_owned();
    if text.starts_with('<') || text.is_empty() {
        "oxbot's service had a problem. Try again in a minute.".to_owned()
    } else {
        text.chars().take(300).collect()
    }
}

/// `POST url` to a cloud service (a wake service, or accounts), with
/// `bearer` and a JSON `body`: its status and answer. Only addresses
/// [`Wake::usable`] allows; `https` is checked against the usual
/// certificate authorities.
async fn post_service(
    url: &str,
    bearer: Option<&str>,
    body: Option<Vec<u8>>,
) -> Result<(u16, Vec<u8>), DeviceError> {
    let bad = |e: &dyn std::fmt::Display| DeviceError::BadReply(e.to_string());
    if !Wake::usable(url) {
        return Err(DeviceError::BadLink);
    }
    let url = url::Url::parse(url).map_err(|e| bad(&e))?;
    let host = url.host_str().ok_or(DeviceError::BadLink)?.to_owned();
    let port = url.port_or_known_default().ok_or(DeviceError::BadLink)?;
    let tcp = tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect((host.as_str(), port)))
        .await
        .map_err(|_| DeviceError::Unreachable)?
        .map_err(|_| DeviceError::Unreachable)?;
    let authority = match url.port() {
        Some(p) => format!("{host}:{p}"),
        None => host.clone(),
    };
    let path = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_owned(),
    };
    let mut req = hyper::Request::builder()
        .method("POST")
        .uri(path)
        .header(hyper::header::HOST, authority);
    if let Some(bearer) = bearer {
        req = req.header(hyper::header::AUTHORIZATION, format!("Bearer {bearer}"));
    }
    if body.is_some() {
        req = req.header(hyper::header::CONTENT_TYPE, "application/json");
    }
    let body = body.unwrap_or_default();
    // Always said, even when empty: Google's front end refuses a POST
    // without it (411), and hyper leaves it out for an empty body.
    let req = req
        .header(hyper::header::CONTENT_LENGTH, body.len())
        .body(Full::new(Bytes::from(body)))
        .map_err(|e| bad(&e))?;
    if url.scheme() == "https" {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = rustls::ClientConfig::builder_with_provider(Arc::new(
            rustls::crypto::ring::default_provider(),
        ))
        .with_safe_default_protocol_versions()
        .map_err(|e| bad(&e))?
        .with_root_certificates(roots)
        .with_no_client_auth();
        let name = ServerName::try_from(host).map_err(|e| bad(&e))?;
        let tls = TlsConnector::from(Arc::new(config))
            .connect(name, tcp)
            .await
            .map_err(|_| DeviceError::Unreachable)?;
        send_once(tls, req).await
    } else {
        send_once(tcp, req).await
    }
}

/// One HTTP/1.1 request on `io`; its status and body (at most 64 KB).
async fn send_once<T>(
    io: T,
    req: hyper::Request<Full<Bytes>>,
) -> Result<(u16, Vec<u8>), DeviceError>
where
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin + Send + 'static,
{
    let bad = |e: &dyn std::fmt::Display| DeviceError::BadReply(e.to_string());
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(io))
            .await
            .map_err(|e| bad(&e))?;
    tokio::spawn(async move {
        let _ = connection.await;
    });
    let resp = sender.send_request(req).await.map_err(|e| bad(&e))?;
    let status = resp.status().as_u16();
    let body = Limited::new(resp.into_body(), 64 * 1024)
        .collect()
        .await
        .map_err(|e| bad(&e))?
        .to_bytes()
        .to_vec();
    Ok((status, body))
}

fn connector(fingerprint: &str) -> Result<TlsConnector, DeviceError> {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Arc::new(Pinned {
        fingerprint: fingerprint.to_ascii_lowercase(),
        provider: Arc::clone(&provider),
    });
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| DeviceError::BadReply(e.to_string()))?
        .dangerous()
        .with_custom_certificate_verifier(verifier)
        .with_no_client_auth();
    Ok(TlsConnector::from(Arc::new(config)))
}

/// SHA-256 of `bytes` as lowercase hex.
#[must_use]
pub fn fingerprint(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    ring::digest::digest(&ring::digest::SHA256, bytes)
        .as_ref()
        .iter()
        .fold(String::new(), |mut out, b| {
            let _ = write!(out, "{b:02x}");
            out
        })
}

/// Accepts exactly one certificate: the home computer's, by fingerprint. Signatures
/// are still checked, so only the holder of the home computer's key can answer.
#[derive(Debug)]
struct Pinned {
    fingerprint: String,
    provider: Arc<rustls::crypto::CryptoProvider>,
}

impl ServerCertVerifier for Pinned {
    fn verify_server_cert(
        &self,
        end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if fingerprint(end_entity.as_ref()) == self.fingerprint {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General(
                "not the home computer's pinned certificate".to_owned(),
            ))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(
            message,
            cert,
            dss,
            &self.provider.signature_verification_algorithms,
        )
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.provider
            .signature_verification_algorithms
            .supported_schemes()
    }
}

/// Moves a file or folder saved under the name it had before the rename
/// (Farm, Gate) to its new name, once: only when `new` isn't there yet.
/// Nothing is ever deleted: if both are there, both stay and `new` is used.
/// A link under the old name is never moved: it could put a file from
/// anywhere in the place of a secret.
///
/// # Errors
/// Fails if `old` is there and can't be moved, or is a link.
pub fn move_old_name(old: &std::path::Path, new: &std::path::Path) -> std::io::Result<()> {
    let Ok(found) = std::fs::symlink_metadata(old) else {
        return Ok(());
    };
    if std::fs::symlink_metadata(new).is_ok() {
        return Ok(());
    }
    if found.file_type().is_symlink() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{} is a link; not moved", old.display()),
        ));
    }
    std::fs::rename(old, new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pairing_saved_before_the_rename_still_reads() {
        let old = r#"{"farm":{"hosts":["10.0.0.2:7879"],"fingerprint":"ab","name":"Mac"},"id":"g1","person":"Sam","key":"k"}"#;
        let paired: Paired = serde_json::from_str(old).unwrap();
        assert_eq!(paired.home_computer.hosts, ["10.0.0.2:7879"]);
        assert!(
            serde_json::to_string(&paired)
                .unwrap()
                .contains("\"home_computer\"")
        );
    }

    #[test]
    fn an_old_name_moves_once_and_nothing_is_lost() {
        let tmp = tempfile::tempdir().unwrap();
        let (old, new) = (
            tmp.path().join("farm-key"),
            tmp.path().join("home-computer-key"),
        );
        // Nothing there: nothing to do.
        move_old_name(&old, &new).unwrap();
        assert!(!new.exists());
        // Only the old name: it moves.
        std::fs::write(&old, "a").unwrap();
        move_old_name(&old, &new).unwrap();
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "a");
        assert!(!old.exists());
        // Both: both stay, the new one as it was.
        std::fs::write(&old, "b").unwrap();
        move_old_name(&old, &new).unwrap();
        assert_eq!(std::fs::read_to_string(&new).unwrap(), "a");
        assert_eq!(std::fs::read_to_string(&old).unwrap(), "b");
        // A folder moves the same way.
        let (old_dir, new_dir) = (tmp.path().join("gate"), tmp.path().join("door"));
        std::fs::create_dir(&old_dir).unwrap();
        std::fs::write(old_dir.join("x"), "c").unwrap();
        move_old_name(&old_dir, &new_dir).unwrap();
        assert_eq!(std::fs::read_to_string(new_dir.join("x")).unwrap(), "c");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_under_the_old_name_is_never_moved() {
        let tmp = tempfile::tempdir().unwrap();
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::write(&elsewhere, "not oxbot's").unwrap();
        let (old, new) = (
            tmp.path().join("farm-key"),
            tmp.path().join("home-computer-key"),
        );
        std::os::unix::fs::symlink(&elsewhere, &old).unwrap();
        assert!(move_old_name(&old, &new).is_err());
        assert!(std::fs::symlink_metadata(&new).is_err(), "nothing moved");
        // A dangling link already under the new name counts as there.
        let (old, new) = (tmp.path().join("gate"), tmp.path().join("door"));
        std::fs::create_dir(&old).unwrap();
        std::os::unix::fs::symlink(tmp.path().join("gone"), &new).unwrap();
        move_old_name(&old, &new).unwrap();
        assert!(old.is_dir(), "left where it was");
    }

    const FP: &str = "ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12ab12";

    #[test]
    fn reads_a_pairing_link() {
        let link = format!(
            "oxbot://pair?h=192.168.1.20%3A7879&h=Jays-Mac.local%3A7879&f={}&c=K7QMR3XP&n=Jay%27s+Mac",
            FP.to_uppercase()
        );
        let link = PairLink::parse(&link).unwrap();
        assert_eq!(
            link.home_computer.hosts,
            ["192.168.1.20:7879", "Jays-Mac.local:7879"]
        );
        assert_eq!(link.home_computer.fingerprint, FP);
        assert_eq!(link.home_computer.name, "Jay's Mac");
        assert_eq!(link.code, "K7QMR3XP");
    }

    #[test]
    fn refuses_links_that_arent_oxbot_pairing_links() {
        for bad in [
            "https://example.com/pair?h=1.2.3.4:1&c=x",
            &format!("oxbot://pair?f={FP}&c=K7QM"),
            "oxbot://pair?h=1.2.3.4:7879&f=short&c=K7QM",
            &format!("oxbot://pair?h=1.2.3.4:7879&f={FP}"),
            "not a link",
        ] {
            assert!(PairLink::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_link_reads_back_as_it_was_written() {
        let link = PairLink {
            home_computer: HomeComputer {
                hosts: vec!["192.168.1.20:7879".into(), "Jays-Mac.local:7879".into()],
                fingerprint: FP.into(),
                name: "Jay's Mac".into(),
                wake: None,
            },
            code: "K7QMR3XP".into(),
        };
        assert_eq!(PairLink::parse(&link.to_link()).unwrap(), link);
    }

    /// A wake service on this computer: answers each request with
    /// `status` and `body`, and hands back what it was asked.
    #[tokio::test]
    async fn signing_in_gives_a_pairing_link_with_this_devices_wake_key() {
        let fp = "ab".repeat(32);
        let answer: &'static str = Box::leak(
            format!(
                r#"{{"device":{{"id":"d1","wake_key":"own-key"}},"home":{{"wake_url":"http://127.0.0.1:9/api/v1/wake","fingerprint":"{fp}","pairing_pass":"{}"}}}}"#,
                "p".repeat(43)
            )
            .into_boxed_str(),
        );
        let (url, mut asked) = wake_service(200, answer).await;
        let accounts = url.trim_end_matches("/api/v1/wake");
        let got = cloud::sign_in(accounts, "a@b.c", "123456", "", "Mac", "")
            .await
            .unwrap();
        let cloud::SignIn::Pair(link) = got else {
            panic!("no link: {got:?}")
        };
        assert_eq!(link.code, "p".repeat(43));
        assert_eq!(link.home_computer.fingerprint, fp);
        assert_eq!(link.home_computer.hosts, Vec::<String>::new());
        let wake = link.home_computer.wake.unwrap();
        assert_eq!(
            (wake.url.as_str(), wake.key.as_str()),
            ("http://127.0.0.1:9/api/v1/wake", "own-key")
        );
        let sent = asked.recv().await.unwrap();
        assert!(sent.starts_with("POST /api/v1/login/finish "), "{sent}");
        assert!(sent.contains(r#""code":"123456""#), "{sent}");

        // Someone new waits for approval, then checks back.
        let (url, _) = wake_service(202, r#"{"pending":{"ticket":"t-1"}}"#).await;
        let accounts = url.trim_end_matches("/api/v1/wake");
        let got = cloud::sign_in(accounts, "a@b.c", "123456", "Asha", "Pixel", "")
            .await
            .unwrap();
        assert_eq!(
            got,
            cloud::SignIn::Waiting {
                ticket: "t-1".into()
            }
        );
        let (url, mut asked) = wake_service(202, r#"{"status":"setting_up"}"#).await;
        let accounts = url.trim_end_matches("/api/v1/wake");
        let got = cloud::signup_status(accounts, "t-1", "Pixel")
            .await
            .unwrap();
        assert_eq!(got, cloud::SignUp::Waiting { approved: true });
        let sent = asked.recv().await.unwrap();
        assert!(sent.starts_with("POST /api/v1/signup/status "), "{sent}");
        let (url, _) = wake_service(200, answer).await;
        let accounts = url.trim_end_matches("/api/v1/wake");
        let got = cloud::signup_status(accounts, "t-1", "Pixel")
            .await
            .unwrap();
        assert!(matches!(got, cloud::SignUp::Pair(link) if link.code == "p".repeat(43)));

        // A first sign-in without a name is asked for one.
        let (url, _) = wake_service(422, r#"{"error":{"code":422,"message":"name?"}}"#).await;
        let accounts = url.trim_end_matches("/api/v1/wake");
        let got = cloud::sign_in(accounts, "a@b.c", "123456", "", "Mac", "")
            .await
            .unwrap();
        assert_eq!(got, cloud::SignIn::NeedsName);

        // A wrong code: accounts' reason, in words.
        let (url, _) = wake_service(
            401,
            r#"{"error":{"code":401,"message":"That code isn't right."}}"#,
        )
        .await;
        let accounts = url.trim_end_matches("/api/v1/wake");
        let err = cloud::sign_in(accounts, "a@b.c", "000000", "", "Mac", "")
            .await
            .unwrap_err();
        assert_eq!(err.to_string(), "That code isn't right.");

        // Only https, or http on this network.
        let err = cloud::send_code("http://example.com", "a@b.c")
            .await
            .unwrap_err();
        assert!(matches!(err, DeviceError::BadLink));
    }

    async fn wake_service(
        status: u16,
        body: &'static str,
    ) -> (String, tokio::sync::mpsc::Receiver<String>) {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let (tx, rx) = tokio::sync::mpsc::channel(4);
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                let mut buf = vec![0; 4096];
                let n = s.read(&mut buf).await.unwrap();
                let _ = tx
                    .send(String::from_utf8_lossy(&buf[..n]).into_owned())
                    .await;
                let answer = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                s.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        (format!("http://{addr}/api/v1/wake"), rx)
    }

    #[tokio::test]
    async fn the_wake_service_says_where_the_home_is() {
        let (url, mut asked) = wake_service(200, r#"{"hosts":["203.0.113.7:443"]}"#).await;
        let wake = Wake {
            url,
            key: "wake-secret".into(),
        };
        assert_eq!(wake_home(&wake).await.unwrap(), ["203.0.113.7:443"]);
        let request = asked.recv().await.unwrap();
        assert!(request.starts_with("POST /api/v1/wake "), "{request}");
        let request = request.to_ascii_lowercase();
        assert!(request.contains("authorization: bearer wake-secret"));
        // Google's front end refuses a POST without it.
        assert!(request.contains("content-length: 0"), "{request}");
    }

    #[test]
    fn a_front_ends_error_page_isnt_shown() {
        let page = b"<!DOCTYPE html><html><title>Error 411 (Length Required)</title>";
        assert_eq!(
            service_message(page),
            "oxbot's service had a problem. Try again in a minute."
        );
        assert_eq!(
            service_message(br#"{"error":{"code":503,"message":"Waking."}}"#),
            "Waking."
        );
    }

    #[tokio::test]
    async fn a_home_still_waking_says_so() {
        let (url, _) = wake_service(
            503,
            r#"{"error":{"code":503,"message":"Your home is waking up."}}"#,
        )
        .await;
        let wake = Wake {
            url,
            key: "k".into(),
        };
        match wake_home(&wake).await {
            Err(DeviceError::Busy(m)) => assert_eq!(m, "Your home is waking up."),
            other => panic!("{other:?}"),
        }
        let (url, _) = wake_service(401, r#"{"error":{"code":401,"message":"no"}}"#).await;
        let wake = Wake {
            url,
            key: "k".into(),
        };
        assert!(matches!(wake_home(&wake).await, Err(DeviceError::Unpaired)));
    }

    #[test]
    fn a_sleeping_home_links_its_wake_service() {
        let link = PairLink {
            home_computer: HomeComputer {
                hosts: Vec::new(),
                fingerprint: FP.into(),
                name: "The Rajans".into(),
                wake: Some(Wake {
                    url: "https://accounts.example/api/v1/wake".into(),
                    key: "wake-secret".into(),
                }),
            },
            code: "K7QMR3XP".into(),
        };
        assert_eq!(PairLink::parse(&link.to_link()).unwrap(), link);
        // Plain http only on this network; a wake url needs its key.
        for (url, ok) in [
            ("http://192.168.2.10:8000/api/v1/wake", true),
            ("http://127.0.0.1:8000/api/v1/wake", true),
            ("http://accounts.example/api/v1/wake", false),
            ("http://8.8.8.8/api/v1/wake", false),
            ("ftp://accounts.example/wake", false),
        ] {
            let l = format!("oxbot://pair?f={FP}&c=K7QM&w={url}&wk=k");
            assert_eq!(PairLink::parse(&l).is_ok(), ok, "{url}");
        }
        assert!(
            PairLink::parse(&format!("oxbot://pair?f={FP}&c=K7QM&w=https://a.example/w")).is_err()
        );
    }
}
