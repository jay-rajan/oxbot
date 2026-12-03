//! A service that keeps the list of a cloud home's devices (the cloud's
//! accounts service). With one, the door tells it about each device that
//! pairs or is removed, hands each new device the wake key the service
//! gives it, and takes the service's one-time passes in place of a pairing
//! code. A home computer on its own Wi-Fi has none.

use std::future::Future;
use std::pin::Pin;

/// A boxed future, for the trait's async methods.
pub type Pending<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Who a pass from the service is for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PassHolder {
    /// The person's name.
    pub person: String,
    /// The home's owner (the family's, to the service): their device pairs
    /// as the home computer's person, an administrator.
    pub owner: bool,
}

/// Keeps the service's list of devices in step with the home's.
pub trait DeviceRegistry: Send + Sync + std::fmt::Debug {
    /// Device `id` paired with a code shown for `person`. The answer is
    /// the device's wake key (to hand it), or `None` when the service gives
    /// none. An error fails the pairing: the device can't wake the home
    /// without the service knowing it.
    fn joined<'a>(
        &'a self,
        id: &'a str,
        person: &'a str,
        device: &'a str,
    ) -> Pending<'a, anyhow::Result<Option<String>>>;

    /// A device offers `pass` (from the service) in place of a code, to be
    /// device `id`. `Ok(None)`: not a pass the service gave, or it expired.
    fn redeem<'a>(
        &'a self,
        pass: &'a str,
        id: &'a str,
        device: &'a str,
    ) -> Pending<'a, anyhow::Result<Option<PassHolder>>>;

    /// Device `id` was removed: its wake key should stop working.
    fn removed<'a>(&'a self, id: &'a str) -> Pending<'a, anyhow::Result<()>>;
}

/// Whether `code` looks like a service's pass rather than a pairing code
/// (codes are short; passes are long random strings).
#[must_use]
pub fn is_pass(code: &str) -> bool {
    code.len() >= 32
        && code
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}
