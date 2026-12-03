//! The oxbot app.
//!
//! - On a Mac it is the home computer (or shows an `oxbot serve` already running):
//!   see [`desktop`]. It updates itself: see [`update`].
//! - On a phone it is only ever a device: a window onto the home computer. The server,
//!   the bots and Chrome aren't even compiled in. See [`device`].
//! - Built with the `phone-window` feature (`scripts/phone-window.sh`), the
//!   Mac shows the phone app instead, in a window: for testing the phone's
//!   screens. Never released.

#[cfg(all(desktop, not(feature = "phone-window")))]
mod desktop;
#[cfg(any(mobile, feature = "phone-window"))]
mod device;
mod links;
#[cfg(all(desktop, not(feature = "phone-window")))]
mod update;

/// Runs the app until it quits.
#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(all(desktop, not(feature = "phone-window")))]
    let result = desktop::run();
    #[cfg(any(mobile, feature = "phone-window"))]
    let result = device::run();
    if let Err(err) = result {
        tracing::error!("oxbot couldn't start: {err:#}");
        eprintln!("oxbot couldn't start: {err:#}");
        std::process::exit(1);
    }
}
