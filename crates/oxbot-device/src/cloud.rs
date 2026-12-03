//! Signing in to oxbot's cloud, for a rented computer.
//!
//! The family's owner signs in with their email: [`send_code`] has the
//! accounts service email a one-time code, and [`sign_in`] sends it back.
//! The answer is what a pairing QR code holds: the home's certificate to
//! pin, its wake service with this device's own wake key, and a one-time
//! pass in place of a pairing code. [`crate::pair`] then pairs as usual.
//!
//! Someone new asks to start a family portal the same way: their sign-in
//! answers [`SignIn::Waiting`] with a ticket, and [`signup_status`] checks
//! back until oxbot has approved them and their computer is up.

use serde::{Deserialize, Serialize};

use crate::{DeviceError, HomeComputer, PairLink, Wake, post_service, service_message};

/// What [`sign_in`] got.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignIn {
    /// Signed in: pair with this, as with a scanned code.
    Pair(PairLink),
    /// A first sign-in: ask the person's name, then send the same code
    /// again with it (it wasn't used up).
    NeedsName,
    /// Asked to start a family portal: waiting for oxbot's approval. Check
    /// back with [`signup_status`] and this ticket (keep it).
    Waiting {
        /// What to check back with.
        ticket: String,
    },
}

/// Where a request to start a family portal is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignUp {
    /// Still waiting: for approval, or (`approved`) for its computer to start.
    Waiting {
        /// Approved; its computer is starting.
        approved: bool,
    },
    /// Ready: pair with this, as after a sign-in.
    Pair(PairLink),
}

/// Emails a sign-in code to `email`, if it may sign in. The answer is the
/// same either way, so it doesn't tell who has an account.
///
/// # Errors
/// Accounts can't be reached, or says no (too many codes asked for).
pub async fn send_code(accounts: &str, email: &str) -> Result<(), DeviceError> {
    let body = serde_json::to_vec(&serde_json::json!({ "email": email }))
        .map_err(|e| DeviceError::BadReply(e.to_string()))?;
    let (status, answer) = post_service(
        &format!("{}/api/v1/login/start", base(accounts)),
        None,
        Some(body),
    )
    .await?;
    match status {
        200 => Ok(()),
        _ => Err(DeviceError::Refused(service_message(&answer))),
    }
}

/// The sign-in answer, as accounts sends it.
#[derive(Debug, Deserialize)]
struct PendingReply {
    pending: Pending,
}

#[derive(Debug, Deserialize)]
struct Pending {
    ticket: String,
}

#[derive(Debug, Deserialize)]
struct StatusReply {
    status: String,
}

#[derive(Debug, Deserialize)]
struct Finished {
    device: FinishedDevice,
    home: FinishedHome,
}

#[derive(Debug, Deserialize)]
struct FinishedDevice {
    wake_key: String,
}

#[derive(Debug, Deserialize)]
struct FinishedHome {
    wake_url: String,
    fingerprint: String,
    pairing_pass: String,
}

#[derive(Serialize)]
struct Finish<'a> {
    email: &'a str,
    code: &'a str,
    name: &'a str,
    device: &'a str,
    /// A phone number to reach them, given at sign-up (optional).
    #[serde(skip_serializing_if = "str::is_empty")]
    phone: &'a str,
    /// This phone's time zone (`America/Toronto`): a new family's home
    /// keeps its time in it (schedules, "today").
    #[serde(skip_serializing_if = "String::is_empty")]
    time_zone: String,
}

/// Signs in with the emailed `code`, registering this device (`device`,
/// e.g. `Pixel 10`) for the family's owner. `name` is needed only the first
/// time ([`SignIn::NeedsName`] without it), with `phone` if they gave one.
///
/// # Errors
/// Accounts can't be reached, or says no: a wrong or expired code, the
/// computer not ready yet, the plan paused (its reason, in words).
pub async fn sign_in(
    accounts: &str,
    email: &str,
    code: &str,
    name: &str,
    device: &str,
    phone: &str,
) -> Result<SignIn, DeviceError> {
    let bad = |e: &dyn std::fmt::Display| DeviceError::BadReply(e.to_string());
    let body = serde_json::to_vec(&Finish {
        email,
        code,
        name,
        device,
        phone,
        time_zone: iana_time_zone::get_timezone().unwrap_or_default(),
    })
    .map_err(|e| bad(&e))?;
    let (status, answer) = post_service(
        &format!("{}/api/v1/login/finish", base(accounts)),
        None,
        Some(body),
    )
    .await?;
    match status {
        200 => pair_link(&answer).map(SignIn::Pair),
        202 => {
            let reply: PendingReply = serde_json::from_slice(&answer).map_err(|e| bad(&e))?;
            Ok(SignIn::Waiting {
                ticket: reply.pending.ticket,
            })
        }
        422 => Ok(SignIn::NeedsName),
        503 => Err(DeviceError::Busy(service_message(&answer))),
        _ => Err(DeviceError::Refused(service_message(&answer))),
    }
}

#[derive(Serialize)]
struct Check<'a> {
    ticket: &'a str,
    device: &'a str,
}

/// Checks a request to start a family portal (the `ticket` from
/// [`SignIn::Waiting`]), registering this device (`device`) for its owner
/// once it's ready. The ticket is used up then.
///
/// # Errors
/// Accounts can't be reached, or says no: not approved, or the request
/// ended (its reason, in words).
pub async fn signup_status(
    accounts: &str,
    ticket: &str,
    device: &str,
) -> Result<SignUp, DeviceError> {
    let bad = |e: &dyn std::fmt::Display| DeviceError::BadReply(e.to_string());
    let body = serde_json::to_vec(&Check { ticket, device }).map_err(|e| bad(&e))?;
    let (status, answer) = post_service(
        &format!("{}/api/v1/signup/status", base(accounts)),
        None,
        Some(body),
    )
    .await?;
    match status {
        200 => pair_link(&answer).map(SignUp::Pair),
        202 => {
            let reply: StatusReply = serde_json::from_slice(&answer).map_err(|e| bad(&e))?;
            Ok(SignUp::Waiting {
                approved: reply.status == "setting_up",
            })
        }
        503 => Err(DeviceError::Busy(service_message(&answer))),
        _ => Err(DeviceError::Refused(service_message(&answer))),
    }
}

/// The pairing link in a sign-in's answer.
fn pair_link(answer: &[u8]) -> Result<PairLink, DeviceError> {
    let bad = |e: &dyn std::fmt::Display| DeviceError::BadReply(e.to_string());
    let done: Finished = serde_json::from_slice(answer).map_err(|e| bad(&e))?;
    let fingerprint = done.home.fingerprint.to_ascii_lowercase();
    if fingerprint.len() != 64 || !fingerprint.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad(&"no certificate for the computer"));
    }
    if !Wake::usable(&done.home.wake_url) || done.device.wake_key.is_empty() {
        return Err(bad(&"no way to wake the computer"));
    }
    Ok(PairLink {
        home_computer: HomeComputer {
            // The wake service says where it is.
            hosts: Vec::new(),
            fingerprint,
            name: "your computer".to_owned(),
            wake: Some(Wake {
                url: done.home.wake_url,
                key: done.device.wake_key,
            }),
        },
        code: done.home.pairing_pass,
    })
}

/// The oldest app version accounts still serves (an app older than it
/// asks the person to update), e.g. `0.3.0`. Empty: no minimum.
///
/// # Errors
/// Accounts can't be reached, or answers something else.
pub async fn min_version(accounts: &str) -> Result<String, DeviceError> {
    #[derive(Deserialize)]
    struct Reply {
        min_version: String,
    }
    let (status, answer) = post_service(
        &format!("{}/api/v1/app/version", base(accounts)),
        None,
        None,
    )
    .await?;
    if status != 200 {
        return Err(DeviceError::Refused(service_message(&answer)));
    }
    let reply: Reply =
        serde_json::from_slice(&answer).map_err(|e| DeviceError::BadReply(e.to_string()))?;
    Ok(reply.min_version)
}

/// Whether app version `have` is older than `min` (both like `0.3.0`;
/// missing or odd parts count as 0). An empty `min` is no minimum.
#[must_use]
pub fn older(have: &str, min: &str) -> bool {
    let parts = |v: &str| -> Vec<u64> {
        v.trim()
            .split('.')
            .map(|p| {
                p.chars()
                    .take_while(char::is_ascii_digit)
                    .collect::<String>()
                    .parse()
                    .unwrap_or(0)
            })
            .collect()
    };
    if min.trim().is_empty() {
        return false;
    }
    let (a, b) = (parts(have), parts(min));
    let n = a.len().max(b.len());
    let at = |v: &[u64], i: usize| v.get(i).copied().unwrap_or(0);
    (0..n)
        .map(|i| (at(&a, i), at(&b, i)))
        .find(|(x, y)| x != y)
        .is_some_and(|(x, y)| x < y)
}

fn base(accounts: &str) -> &str {
    accounts.trim_end_matches('/')
}

#[cfg(test)]
mod tests {
    #[test]
    fn an_app_older_than_the_minimum_is_told_to_update() {
        assert!(super::older("0.3.0", "0.3.1"));
        assert!(super::older("0.9.9", "1.0"));
        assert!(!super::older("0.3.0", "0.3.0"));
        assert!(!super::older("0.10.0", "0.9.0"));
        assert!(!super::older("0.3.0", ""));
    }
}
