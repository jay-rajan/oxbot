//! Tauri's build step: embeds the config and icons, and the address of
//! oxbot's cloud accounts service for builds that offer it.

fn main() {
    tauri_build::build();
    cloud_accounts_url();
}

/// `OXBOT_ACCOUNTS_URL` for the app (`option_env!` in `device.rs`): from
/// the environment, or from `app/src-tauri/accounts-url` (one line; not in
/// git). An iPhone build compiles inside Xcode, which doesn't pass the
/// environment along, so scripts write the file for it.
fn cloud_accounts_url() {
    println!("cargo:rerun-if-env-changed=OXBOT_ACCOUNTS_URL");
    println!("cargo:rerun-if-changed=accounts-url");
    if std::env::var_os("OXBOT_ACCOUNTS_URL").is_some() {
        return;
    }
    if let Ok(url) = std::fs::read_to_string("accounts-url") {
        let url = url.trim();
        if !url.is_empty() {
            println!("cargo:rustc-env=OXBOT_ACCOUNTS_URL={url}");
        }
    }
}
