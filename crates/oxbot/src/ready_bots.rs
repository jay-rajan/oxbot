//! Downloading Explore's ready-made bots from their repo
//! ([`oxbot_core::catalog::REPO`]) into oxbot's data
//! (`oxbot_core::catalog::keep`): at start, then every [`EVERY`]. GitHub
//! lists the `bots` folder with each file's id, which is its version; only
//! files that changed are fetched again. A file that doesn't pass
//! [`oxbot_core::catalog::check`] is left out (and logged), so a mistake
//! in the repo can't reach a family as a broken bot.
//!
//! `OXBOT_READY_BOTS_URL` replaces the listing's address (tests and
//! development); files then come from that address's own host.

use std::path::Path;
use std::time::Duration;

use oxbot_core::catalog;
use serde::Deserialize;

/// How often the list is read again.
pub const EVERY: Duration = Duration::from_hours(6);

/// One entry of GitHub's folder listing.
#[derive(Debug, Deserialize)]
struct Entry {
    name: String,
    sha: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    size: usize,
    download_url: Option<String>,
}

/// The listing's address.
fn list_url() -> String {
    std::env::var("OXBOT_READY_BOTS_URL")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| format!("https://api.github.com/repos/{}/contents/bots", catalog::REPO))
}

/// Where files may come from: the repo's own raw files, or with
/// `OXBOT_READY_BOTS_URL`, that address's host.
fn allowed(download: &str, list: &str) -> bool {
    let origin = |u: &str| u.splitn(4, '/').take(3).collect::<Vec<_>>().join("/");
    if std::env::var("OXBOT_READY_BOTS_URL").is_ok_and(|u| !u.trim().is_empty()) {
        return origin(download) == origin(list);
    }
    download.starts_with(&format!("https://raw.githubusercontent.com/{}/", catalog::REPO))
}

/// Reads the repo's bots and keeps them; how many there are now.
///
/// # Errors
/// The listing couldn't be read, or the copy couldn't be written. Files
/// that couldn't be fetched keep their last copy.
pub async fn refresh(http: &reqwest::Client, data_dir: &Path) -> anyhow::Result<usize> {
    let list = list_url();
    let entries: Vec<Entry> = http
        .get(&list)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?
        .error_for_status()?
        .bytes()
        .await
        .map_err(anyhow::Error::from)
        .and_then(|b| serde_json::from_slice(&b).map_err(anyhow::Error::from))?;
    let had = catalog::versions(data_dir);
    let cached = data_dir.join(catalog::CACHE_DIR);
    let mut files = Vec::new();
    for e in entries {
        let Some(key) = e.name.strip_suffix(".md") else {
            continue;
        };
        if e.kind != "file" || e.size > catalog::MAX_FILE {
            continue;
        }
        // Unchanged: the copy already here.
        let text = match std::fs::read_to_string(cached.join(&e.name)) {
            Ok(text) if had.get(key) == Some(&e.sha) => text,
            _ => {
                let Some(url) = e.download_url.as_deref().filter(|u| allowed(u, &list)) else {
                    tracing::warn!(file = %e.name, "a ready-made bot from somewhere else; skipped");
                    continue;
                };
                match fetch(http, url).await {
                    Ok(text) => text,
                    Err(err) => {
                        tracing::warn!(file = %e.name, %err, "couldn't fetch a ready-made bot");
                        if let Ok(text) = std::fs::read_to_string(cached.join(&e.name)) {
                            let old = had.get(key).cloned().unwrap_or_default();
                            files.push((key.to_owned(), old, text));
                        }
                        continue;
                    }
                }
            }
        };
        match catalog::check(key, &text) {
            Ok(_) => files.push((key.to_owned(), e.sha, text)),
            Err(why) => tracing::warn!(%why, "a ready-made bot left out"),
        }
    }
    let count = files.len();
    catalog::keep(data_dir, &files)?;
    Ok(count)
}

async fn fetch(http: &reqwest::Client, url: &str) -> anyhow::Result<String> {
    let bytes = http.get(url).send().await?.error_for_status()?.bytes().await?;
    anyhow::ensure!(bytes.len() <= catalog::MAX_FILE, "too large");
    Ok(String::from_utf8(bytes.to_vec())?)
}

/// The client for GitHub: HTTPS with the system's trust store (as the
/// app's updates use), a plain name (GitHub wants one), short timeouts.
#[must_use]
pub fn client() -> reqwest::Client {
    use rustls_platform_verifier::BuilderVerifierExt;
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .and_then(BuilderVerifierExt::with_platform_verifier)
        .map(|b| b.with_no_client_auth());
    let builder = reqwest::Client::builder()
        .user_agent("oxbot")
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30));
    match tls {
        Ok(tls) => builder.tls_backend_preconfigured(tls),
        Err(err) => {
            tracing::warn!(%err, "no TLS for ready-made bots");
            builder
        }
    }
    .build()
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads the real repo: `cargo test -p oxbot ready_bots -- --ignored`.
    #[tokio::test]
    #[ignore = "reaches GitHub"]
    async fn downloads_the_repos_bots() {
        let dir = tempfile::tempdir().unwrap();
        let count = refresh(&client(), dir.path()).await.unwrap();
        assert!(count > 10, "{count}");
        assert_eq!(catalog::all(Some(dir.path())).len(), count);
        // A second time takes the copy for unchanged files.
        assert_eq!(refresh(&client(), dir.path()).await.unwrap(), count);
    }

    #[test]
    fn files_come_only_from_the_repo() {
        let list = list_url();
        assert!(allowed(&format!("https://raw.githubusercontent.com/{}/main/bots/a.md", catalog::REPO), &list));
        assert!(!allowed("https://raw.githubusercontent.com/someone/else/main/bots/a.md", &list));
        assert!(!allowed("https://example.com/a.md", &list));
    }
}
