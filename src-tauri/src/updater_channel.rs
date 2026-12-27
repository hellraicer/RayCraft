//! RayCraft update checker built on the official Tauri updater plugin.
//!
//! The flow:
//!  1. Frontend calls `check_updates()` → returns `UpdateCheckResult` or an
//!     error string `"<kind>: <detail>"` (see [`UpdateErrorKind`]).
//!  2. If an update is available, the `Update` object is cached in a static.
//!     Nothing is downloaded at this point.
//!  3. Only after the user explicitly confirms in the UI, the frontend calls
//!     `perform_update()` → downloads, verifies the minisign signature against
//!     the pubkey in `tauri.conf.json`, and starts the NSIS installer in
//!     `installMode: passive` (`/P /R /UPDATE`): no pages to click, but the
//!     progress window, every question (running MCP server, locked file) and
//!     every error stay visible; RayCraft restarts after a successful install.
//!
//! Feed: one fixed file `latest.json` on the `update-feed` branch of the public
//! repo `hellraicer/RayCraft`, served by raw.githubusercontent.com. It always
//! names the newest release *including* betas, which GitHub's
//! `releases/latest` would skip. No GitHub Pages, no Actions needed.

use log::{info, warn};
use serde::{Deserialize, Serialize};
use std::sync::Mutex;
use std::sync::OnceLock;

// ---------------------------------------------------------------------------
// Runtime type aliases — match main.rs
// ---------------------------------------------------------------------------

#[cfg(feature = "tauri-cef")]
type UpdaterAppHandle = tauri::AppHandle<tauri::Cef>;
#[cfg(not(feature = "tauri-cef"))]
type UpdaterAppHandle = tauri::AppHandle<tauri::Wry>;

// ---------------------------------------------------------------------------
// RayCraft addresses (the only ones the updater talks to)
// ---------------------------------------------------------------------------

/// Fixed feed address. Includes prereleases (`-beta.N`).
pub const RAYCRAFT_FEED_URL: &str =
    "https://raw.githubusercontent.com/hellraicer/RayCraft/update-feed/latest.json";
/// Every installer named by the feed must live below this prefix.
pub const RAYCRAFT_DOWNLOAD_PREFIX: &str = "https://github.com/hellraicer/RayCraft/releases/download/";
/// Release notes fallback (the `tags` endpoint also returns prereleases).
pub const RAYCRAFT_RELEASE_API_PREFIX: &str =
    "https://api.github.com/repos/hellraicer/RayCraft/releases/tags/";
/// Human release page (portable hint, Linux hint, "view on GitHub").
pub const RAYCRAFT_RELEASES_PAGE: &str = "https://github.com/hellraicer/RayCraft/releases";

/// Environment variable read ONLY by test builds (`--features updater-test-feed`
/// or debug builds). Release builds do not contain the code that reads it.
#[cfg_attr(not(any(debug_assertions, feature = "updater-test-feed")), allow(dead_code))]
pub const TEST_FEED_ENV: &str = "RAYCRAFT_UPDATER_TEST_FEED";

// ---------------------------------------------------------------------------
// Types exposed to the frontend
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCheckResult {
    pub update_available: bool,
    pub version: String,
    pub current_version: String,
    pub body: Option<String>,
    pub date: Option<String>,
    pub download_url: Option<String>,
    /// False in portable mode: the UI only points to the release page.
    pub install_supported: bool,
    pub release_url: String,
    /// Identity of exactly this update (version + signature + URL). The UI
    /// hands it back to `perform_update`; a different cached update is refused.
    pub confirm_token: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdaterStatus {
    /// In-app install possible (installed copy, not portable, not Linux).
    pub install_supported: bool,
    pub portable: bool,
    pub releases_url: String,
    /// True when a test build reads a loopback feed (shown in the UI).
    pub test_feed: bool,
}

/// Error classes the frontend maps to translated messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpdateErrorKind {
    FeedUnreachable,
    FeedInvalid,
    NoWindowsBuild,
    InsecureUrl,
    SignatureInvalid,
    DownloadFailed,
    InstallNotSupported,
    NoCachedUpdate,
    /// The cached update is not the one the user confirmed (newer check result).
    UpdateChanged,
    Other,
}

impl UpdateErrorKind {
    pub fn code(self) -> &'static str {
        match self {
            Self::FeedUnreachable => "feed-unreachable",
            Self::FeedInvalid => "feed-invalid",
            Self::NoWindowsBuild => "no-platform",
            Self::InsecureUrl => "insecure-url",
            Self::SignatureInvalid => "signature-invalid",
            Self::DownloadFailed => "download-failed",
            Self::InstallNotSupported => "install-not-supported",
            Self::NoCachedUpdate => "no-cached-update",
            Self::UpdateChanged => "update-changed",
            Self::Other => "other",
        }
    }
}

fn err(kind: UpdateErrorKind, detail: impl std::fmt::Display) -> String {
    format!("{}: {detail}", kind.code())
}

/// Map a plugin error to one of our classes. `during_check` separates a
/// failed feed request from a failed installer download.
pub fn classify_plugin_error(e: &tauri_plugin_updater::Error, during_check: bool) -> UpdateErrorKind {
    use tauri_plugin_updater::Error as E;
    match e {
        E::Reqwest(r) if r.is_decode() => UpdateErrorKind::FeedInvalid,
        E::Reqwest(_) if during_check => UpdateErrorKind::FeedUnreachable,
        E::Reqwest(_) | E::Network(_) => UpdateErrorKind::DownloadFailed,
        // Non-2xx answer (e.g. 404 before the first release) or empty feed.
        E::ReleaseNotFound => UpdateErrorKind::FeedUnreachable,
        E::Serialization(_) | E::Semver(_) | E::UrlParse(_) => UpdateErrorKind::FeedInvalid,
        E::TargetNotFound(_) | E::TargetsNotFound(_) => UpdateErrorKind::NoWindowsBuild,
        E::Minisign(_) | E::Base64(_) | E::SignatureUtf8(_) => UpdateErrorKind::SignatureInvalid,
        E::InsecureTransportProtocol => UpdateErrorKind::InsecureUrl,
        _ => UpdateErrorKind::Other,
    }
}

// ---------------------------------------------------------------------------
// Pure rules (unit-tested)
// ---------------------------------------------------------------------------

/// Semver 2.0 incl. prerelease order: 0.4.0-beta.1 < 0.4.0-beta.2 < 0.4.0.
/// Never a downgrade; equal only when the user forces a reinstall.
pub fn is_offered(current: &semver::Version, remote: &semver::Version, allow_same_version: bool) -> bool {
    if allow_same_version {
        remote >= current
    } else {
        remote > current
    }
}

/// Stable identity of one feed entry: version, minisign signature and URL
/// (FNV-1a 64 over all three). Same input, same token, in every process.
pub fn update_confirm_token(version: &str, signature: &str, download_url: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in [version, signature, download_url] {
        for byte in part.bytes().chain(std::iter::once(0u8)) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    format!("{version}#{hash:016x}")
}

/// `perform_update` installs only the update the user confirmed.
pub fn confirmed_update_matches(cached_token: &str, expected_token: Option<&str>) -> bool {
    matches!(expected_token, Some(t) if !t.is_empty() && t == cached_token)
}

fn is_loopback(url: &url::Url) -> bool {
    matches!(url.host_str(), Some("127.0.0.1") | Some("localhost") | Some("[::1]"))
}

/// Installer URLs: https and inside the RayCraft release downloads. A loopback
/// address is only accepted while a test build reads the loopback test feed.
pub fn validate_download_url(url: &url::Url, local_test_feed: bool) -> Result<(), String> {
    if local_test_feed && is_loopback(url) {
        return Ok(());
    }
    if url.scheme() != "https" {
        return Err(err(UpdateErrorKind::InsecureUrl, format!("download is not https: {url}")));
    }
    if !url.as_str().starts_with(RAYCRAFT_DOWNLOAD_PREFIX) {
        return Err(err(
            UpdateErrorKind::FeedInvalid,
            format!("download is not a RayCraft release asset: {url}"),
        ));
    }
    Ok(())
}

/// Test builds only: a loopback feed from `RAYCRAFT_UPDATER_TEST_FEED`.
#[cfg(any(debug_assertions, feature = "updater-test-feed"))]
fn test_feed_override() -> Option<url::Url> {
    let raw = std::env::var(TEST_FEED_ENV).ok()?;
    let url = url::Url::parse(raw.trim()).ok()?;
    if is_loopback(&url) && matches!(url.scheme(), "http" | "https") {
        Some(url)
    } else {
        warn!("[updater] {TEST_FEED_ENV} ignored: only loopback addresses are allowed");
        None
    }
}

/// Release builds: no override exists.
#[cfg(not(any(debug_assertions, feature = "updater-test-feed")))]
fn test_feed_override() -> Option<url::Url> {
    None
}

fn feed_url() -> (url::Url, bool) {
    match test_feed_override() {
        Some(u) => (u, true),
        None => (RAYCRAFT_FEED_URL.parse().expect("constant feed URL"), false),
    }
}

fn install_supported() -> bool {
    !crate::portable::is_active() && !cfg!(target_os = "linux")
}

// ---------------------------------------------------------------------------
// Static: cached `Update` from the plugin's check
// ---------------------------------------------------------------------------

static CACHED_UPDATE: OnceLock<Mutex<Option<(tauri_plugin_updater::Update, bool)>>> = OnceLock::new();

fn cached_update() -> &'static Mutex<Option<(tauri_plugin_updater::Update, bool)>> {
    CACHED_UPDATE.get_or_init(|| Mutex::new(None))
}

// ---------------------------------------------------------------------------
// Tauri commands
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn updater_status_command() -> UpdaterStatus {
    UpdaterStatus {
        install_supported: install_supported(),
        portable: crate::portable::is_active(),
        releases_url: RAYCRAFT_RELEASES_PAGE.to_string(),
        test_feed: feed_url().1,
    }
}

/// Check the RayCraft feed. Only reads the small feed file; never downloads
/// an installer. `channel` is accepted for compatibility: there is one feed.
#[tauri::command]
pub async fn check_updates(
    app_handle: UpdaterAppHandle,
    channel: Option<String>,
    allow_same_version: Option<bool>,
    #[allow(non_snake_case)] allowSameVersion: Option<bool>,
) -> Result<Option<UpdateCheckResult>, String> {
    let _ = channel;
    let allow_same_version = allow_same_version.or(allowSameVersion).unwrap_or(false);
    let (endpoint_url, local_test_feed) = feed_url();
    info!("[updater] check_updates — feed={endpoint_url} test_feed={local_test_feed} allow_same_version={allow_same_version}");

    use tauri_plugin_updater::UpdaterExt;

    #[allow(unused_mut)]
    let mut builder = app_handle
        .updater_builder()
        .endpoints(vec![endpoint_url])
        .map_err(|e| err(classify_plugin_error(&e, true), e))?
        .timeout(std::time::Duration::from_secs(30))
        .version_comparator(move |current, remote: tauri_plugin_updater::RemoteRelease| {
            is_offered(&current, &remote.version, allow_same_version)
        });

    // One universal macOS binary: force the feed key.
    #[cfg(target_os = "macos")]
    {
        builder = builder.target("darwin-universal");
    }

    let updater = builder.build().map_err(|e| err(classify_plugin_error(&e, true), e))?;
    let update = updater.check().await.map_err(|e| {
        let kind = classify_plugin_error(&e, true);
        warn!("[updater] check failed ({}): {e}", kind.code());
        err(kind, e)
    })?;

    let Some(update) = update else {
        info!("[updater] no newer version in the feed");
        return Ok(None);
    };

    validate_download_url(&update.download_url, local_test_feed)?;

    let version = update.version.clone();
    let current_version = update.current_version.clone();
    let mut body = update.body.clone();
    if body.as_ref().map_or(true, |b| b.trim().is_empty()) && !local_test_feed {
        body = fetch_release_notes(&version).await;
    }
    let date = update
        .date
        .and_then(|d| d.format(&time::format_description::well_known::Rfc3339).ok());
    let download_url = Some(update.download_url.to_string());
    let confirm_token =
        update_confirm_token(&version, &update.signature, update.download_url.as_str());
    info!("[updater] update available: {current_version} → {version}");

    let mut cache = cached_update()
        .lock()
        .map_err(|e| err(UpdateErrorKind::Other, format!("cache lock poisoned: {e}")))?;
    *cache = Some((update, local_test_feed));

    Ok(Some(UpdateCheckResult {
        update_available: true,
        release_url: format!("{RAYCRAFT_RELEASES_PAGE}/tag/v{version}"),
        version,
        current_version,
        body,
        date,
        download_url,
        install_supported: install_supported(),
        confirm_token,
    }))
}

async fn fetch_release_notes(version: &str) -> Option<String> {
    let url = format!("{RAYCRAFT_RELEASE_API_PREFIX}v{version}");
    let client = reqwest::Client::builder().user_agent("RayCraft-updater").build().ok()?;
    let json = client.get(&url).send().await.ok()?.json::<serde_json::Value>().await.ok()?;
    json.get("body").and_then(|v| v.as_str()).filter(|b| !b.trim().is_empty()).map(str::to_string)
}

/// Download and verify the cached update (no install yet). Called only after
/// the user confirmed exactly this update in the UI (`expected_token`).
/// Portable copies never self-update.
#[tauri::command]
pub async fn perform_update(
    on_chunk: tauri::ipc::Channel<PerformUpdateProgress>,
    expected_token: Option<String>,
    #[allow(non_snake_case)] expectedToken: Option<String>,
) -> Result<String, String> {
    if !install_supported() {
        return Err(err(
            UpdateErrorKind::InstallNotSupported,
            "this copy (portable or Linux) is not updated in-app",
        ));
    }
    let expected_token = expected_token.or(expectedToken);
    let cached = {
        let mut cache = cached_update()
            .lock()
            .map_err(|e| err(UpdateErrorKind::Other, format!("cache lock poisoned: {e}")))?;
        let Some((update, _)) = cache.as_ref() else {
            return Err(err(UpdateErrorKind::NoCachedUpdate, "check for updates first"));
        };
        let cached_token =
            update_confirm_token(&update.version, &update.signature, update.download_url.as_str());
        if !confirmed_update_matches(&cached_token, expected_token.as_deref()) {
            // Keep the cache: the UI shows the new update and asks again.
            warn!("[updater] perform_update refused: confirmed {expected_token:?}, cached {cached_token}");
            return Err(err(
                UpdateErrorKind::UpdateChanged,
                format!("the available update changed to {}; confirm again", update.version),
            ));
        }
        cache.take()
    };
    let Some((update, local_test_feed)) = cached else {
        return Err(err(UpdateErrorKind::NoCachedUpdate, "check for updates first"));
    };
    validate_download_url(&update.download_url, local_test_feed)?;

    info!("[updater] perform_update: version={} url={}", update.version, update.download_url);
    let _ = on_chunk.send(PerformUpdateProgress {
        downloaded_bytes: 0,
        total_bytes: None,
        phase: "downloading".into(),
    });

    // The plugin reports the length of each chunk, not the running total.
    // `download` verifies the minisign signature before it returns the bytes.
    // Installing is a separate command, so the UI can check for unsaved work
    // once more right before the installer closes RayCraft.
    let downloaded = std::sync::atomic::AtomicU64::new(0);
    let bytes = update
        .download(
            |chunk_len, total_len| {
                let total = downloaded
                    .fetch_add(chunk_len as u64, std::sync::atomic::Ordering::Relaxed)
                    + chunk_len as u64;
                let _ = on_chunk.send(PerformUpdateProgress {
                    downloaded_bytes: total,
                    total_bytes: total_len,
                    phase: "downloading".into(),
                });
            },
            || {
                info!("[updater] download verified — waiting for the final confirmation");
                let _ = on_chunk.send(PerformUpdateProgress {
                    downloaded_bytes: 0,
                    total_bytes: None,
                    phase: "downloaded".into(),
                });
            },
        )
        .await
        .map_err(|e| {
            let kind = classify_plugin_error(&e, false);
            warn!("[updater] download failed ({}): {e}", kind.code());
            err(kind, e)
        })?;

    let token = update_confirm_token(&update.version, &update.signature, update.download_url.as_str());
    let mut ready = downloaded_update()
        .lock()
        .map_err(|e| err(UpdateErrorKind::Other, format!("download lock poisoned: {e}")))?;
    *ready = Some((update, bytes, token));
    Ok("downloaded".into())
}

static DOWNLOADED_UPDATE: OnceLock<Mutex<Option<(tauri_plugin_updater::Update, Vec<u8>, String)>>> =
    OnceLock::new();

fn downloaded_update() -> &'static Mutex<Option<(tauri_plugin_updater::Update, Vec<u8>, String)>> {
    DOWNLOADED_UPDATE.get_or_init(|| Mutex::new(None))
}

/// Start the installer of the verified download. On Windows the plugin runs
/// NSIS and ends RayCraft. Only for the update the user confirmed.
#[tauri::command]
pub fn install_downloaded_update(
    expected_token: Option<String>,
    #[allow(non_snake_case)] expectedToken: Option<String>,
) -> Result<String, String> {
    if !install_supported() {
        return Err(err(
            UpdateErrorKind::InstallNotSupported,
            "this copy (portable or Linux) is not updated in-app",
        ));
    }
    let expected_token = expected_token.or(expectedToken);
    let ready = {
        let mut ready = downloaded_update()
            .lock()
            .map_err(|e| err(UpdateErrorKind::Other, format!("download lock poisoned: {e}")))?;
        match ready.as_ref() {
            None => return Err(err(UpdateErrorKind::NoCachedUpdate, "download the update first")),
            Some((_, _, token)) if !confirmed_update_matches(token, expected_token.as_deref()) => {
                return Err(err(UpdateErrorKind::UpdateChanged, "the downloaded update is not the confirmed one"));
            }
            Some(_) => {}
        }
        ready.take()
    };
    let Some((update, bytes, _)) = ready else {
        return Err(err(UpdateErrorKind::NoCachedUpdate, "download the update first"));
    };
    info!("[updater] starting installer for {}", update.version);
    // The installer ends RayCraft on purpose: no unclean-exit notice for it.
    crate::diagnostics::session_suspend();
    update.install(&bytes).map_err(|e| {
        crate::diagnostics::session_resume();
        let kind = classify_plugin_error(&e, false);
        warn!("[updater] install failed ({}): {e}", kind.code());
        err(kind, e)
    })?;
    Ok("Update installed successfully".into())
}

/// The user cancelled after the download: forget the bytes.
#[tauri::command]
pub fn discard_downloaded_update() {
    if let Ok(mut ready) = downloaded_update().lock() {
        *ready = None;
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PerformUpdateProgress {
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub phase: String,
}

// ---------------------------------------------------------------------------
// Channel preference (kept for the settings UI; one feed serves both)
// ---------------------------------------------------------------------------

#[tauri::command]
pub fn get_saved_update_channel(app_handle: UpdaterAppHandle) -> String {
    let path = crate::portable::app_data_dir(&app_handle).map(|p| p.join("update-channel.txt"));
    match path {
        Ok(p) if p.exists() => std::fs::read_to_string(&p)
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| s == "stable" || s == "dev")
            .unwrap_or_else(|| "stable".to_string()),
        _ => "stable".to_string(),
    }
}

#[tauri::command]
pub fn save_update_channel(app_handle: UpdaterAppHandle, channel: String) -> Result<(), String> {
    if channel != "stable" && channel != "dev" {
        return Err(format!("Invalid channel '{channel}'. Must be 'stable' or 'dev'."));
    }
    let path = crate::portable::app_data_dir(&app_handle)
        .map_err(|e| format!("Failed to resolve app data dir: {e}"))?
        .join("update-channel.txt");
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Failed to create app data dir: {e}"))?;
    }
    std::fs::write(&path, &channel).map_err(|e| format!("Failed to write channel preference: {e}"))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod raycraft_updater_tests {
    use super::*;
    use base64::Engine as _;

    const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/updater");

    fn v(s: &str) -> semver::Version {
        semver::Version::parse(s).unwrap()
    }

    fn fixture(name: &str) -> Vec<u8> {
        std::fs::read(format!("{FIXTURES}/{name}")).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    fn fixture_str(name: &str) -> String {
        String::from_utf8(fixture(name)).unwrap().trim().to_string()
    }

    fn conf() -> serde_json::Value {
        let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tauri.conf.json")).unwrap();
        serde_json::from_str(&raw).unwrap()
    }

    fn conf_pubkey() -> String {
        conf()["plugins"]["updater"]["pubkey"].as_str().unwrap().to_string()
    }

    /// Exactly what tauri-plugin-updater 2.x `verify_signature` does.
    fn verify(data: &[u8], sig_b64: &str, pub_b64: &str) -> Result<(), String> {
        let dec = |s: &str| -> Result<String, String> {
            let bytes = base64::engine::general_purpose::STANDARD.decode(s).map_err(|e| e.to_string())?;
            String::from_utf8(bytes).map_err(|e| e.to_string())
        };
        let pk = minisign_verify::PublicKey::decode(&dec(pub_b64)?).map_err(|e| e.to_string())?;
        let sig = minisign_verify::Signature::decode(&dec(sig_b64)?).map_err(|e| e.to_string())?;
        pk.verify(data, &sig, true).map_err(|e| e.to_string())
    }

    #[test]
    fn install_is_bound_to_the_confirmed_update() {
        let url = "https://github.com/hellraicer/RayCraft/releases/download/v0.4.0-beta.2/x.exe";
        let beta2 = update_confirm_token("0.4.0-beta.2", "sigA", url);
        assert_eq!(beta2, update_confirm_token("0.4.0-beta.2", "sigA", url), "stable");
        assert!(beta2.starts_with("0.4.0-beta.2#"));
        // Newer version, other signature or other file: not the confirmed update.
        let beta3 = update_confirm_token("0.4.0-beta.3", "sigA", url);
        let resigned = update_confirm_token("0.4.0-beta.2", "sigB", url);
        let other_file = update_confirm_token("0.4.0-beta.2", "sigA", &format!("{url}2"));
        for other in [&beta3, &resigned, &other_file] {
            assert_ne!(&beta2, other);
            assert!(!confirmed_update_matches(other, Some(&beta2)));
        }
        assert!(confirmed_update_matches(&beta2, Some(&beta2)));
        assert!(!confirmed_update_matches(&beta2, None), "no token, no install");
        assert!(!confirmed_update_matches(&beta2, Some("")));
        assert_eq!(UpdateErrorKind::UpdateChanged.code(), "update-changed");
    }

    #[test]
    fn semver_prerelease_order_and_no_downgrade() {
        let b1 = v("0.4.0-beta.1");
        let b2 = v("0.4.0-beta.2");
        let rel = v("0.4.0");
        assert!(b1 < b2 && b2 < rel);
        assert!(is_offered(&b1, &b2, false));
        assert!(is_offered(&b1, &rel, false));
        assert!(is_offered(&b2, &rel, false));
        assert!(!is_offered(&b2, &b1, false), "no downgrade");
        assert!(!is_offered(&rel, &b2, false), "no downgrade from release to beta");
        assert!(!is_offered(&b1, &b1, false), "same version is not an update");
        assert!(is_offered(&b1, &b1, true), "forced reinstall of the same version");
        assert!(!is_offered(&b2, &b1, true), "forced reinstall never downgrades");
        // 10 > 9 numerically, not lexically
        assert!(is_offered(&v("0.4.0-beta.9"), &v("0.4.0-beta.10"), false));
    }

    #[test]
    fn current_version_parses_as_semver() {
        let version = conf()["version"].as_str().unwrap().to_string();
        assert_eq!(v(&version).to_string(), version);
    }

    #[test]
    fn only_raycraft_https_addresses() {
        for u in [RAYCRAFT_FEED_URL, RAYCRAFT_DOWNLOAD_PREFIX, RAYCRAFT_RELEASE_API_PREFIX, RAYCRAFT_RELEASES_PAGE] {
            assert!(u.starts_with("https://"), "{u}");
            assert!(u.contains("hellraicer/RayCraft"), "{u}");
        }
        assert!(!RAYCRAFT_FEED_URL.contains("releases/latest"));
        let endpoints = conf()["plugins"]["updater"]["endpoints"].clone();
        assert_eq!(endpoints, serde_json::json!([RAYCRAFT_FEED_URL]));
        let src = include_str!("updater_channel.rs").to_lowercase();
        let needle = ["open-resin", "-alliance"].concat();
        assert!(!src.contains(&needle), "upstream address left in updater");
        assert!(!src.contains(&["enable_upstream", "_updates"].concat()));
    }

    #[test]
    fn download_url_rules() {
        let ok: url::Url = format!("{RAYCRAFT_DOWNLOAD_PREFIX}v0.4.0-beta.2/RayCraft_0.4.0-beta.2_x64-setup.exe")
            .parse()
            .unwrap();
        assert!(validate_download_url(&ok, false).is_ok());
        let http: url::Url = "http://github.com/hellraicer/RayCraft/releases/download/v1/x.exe".parse().unwrap();
        assert!(validate_download_url(&http, false).unwrap_err().starts_with("insecure-url"));
        let foreign: url::Url = "https://github.com/someone/else/releases/download/v1/x.exe".parse().unwrap();
        assert!(validate_download_url(&foreign, false).unwrap_err().starts_with("feed-invalid"));
        let local: url::Url = "http://127.0.0.1:8765/x.exe".parse().unwrap();
        assert!(validate_download_url(&local, false).is_err(), "loopback only with the test feed");
        assert!(validate_download_url(&local, true).is_ok());
    }

    #[test]
    fn release_config_has_no_backdoor() {
        let c = conf();
        let upd = &c["plugins"]["updater"];
        assert!(upd.get("dangerousInsecureTransportProtocol").is_none());
        assert!(upd.get("dangerousAcceptInvalidCerts").is_none());
        assert!(upd.get("dangerousAcceptInvalidHostnames").is_none());
        // Passive keeps the progress window and the installer's questions/errors visible;
        // "quiet" would hide them (and answer every question with its silent default).
        assert_eq!(upd["windows"]["installMode"], "passive", "installer must stay visible, never quiet");
        let cargo = include_str!("../Cargo.toml");
        let default_line = cargo.lines().find(|l| l.starts_with("default = ")).unwrap();
        assert!(!default_line.contains("updater-test-feed"));
    }

    #[test]
    fn broken_feed_is_reported_as_invalid() {
        // Same parse the plugin does on the feed body.
        let garbage = serde_json::from_str::<serde_json::Value>("<html>404</html>");
        let e: tauri_plugin_updater::Error = garbage.unwrap_err().into();
        assert_eq!(classify_plugin_error(&e, true), UpdateErrorKind::FeedInvalid);
        assert_eq!(
            classify_plugin_error(&tauri_plugin_updater::Error::ReleaseNotFound, true),
            UpdateErrorKind::FeedUnreachable
        );
        let no_win = tauri_plugin_updater::Error::TargetNotFound("windows-x86_64".into());
        assert_eq!(classify_plugin_error(&no_win, true), UpdateErrorKind::NoWindowsBuild);
        assert_eq!(err(UpdateErrorKind::FeedInvalid, "x"), "feed-invalid: x");
    }

    #[test]
    fn unreachable_feed_is_reported_as_unreachable() {
        // Port 9 on loopback: nothing listens → connection refused.
        // The plugin installs this provider in the app; the test does it itself.
        let _ = rustls::crypto::ring::default_provider().install_default();
        let e = tauri::async_runtime::block_on(async {
            reqwest_updater::Client::new()
                .get("http://127.0.0.1:9/latest.json")
                .timeout(std::time::Duration::from_secs(5))
                .send()
                .await
                .unwrap_err()
        });
        let e: tauri_plugin_updater::Error = e.into();
        assert_eq!(classify_plugin_error(&e, true), UpdateErrorKind::FeedUnreachable);
        assert_eq!(classify_plugin_error(&e, false), UpdateErrorKind::DownloadFailed);
    }

    #[test]
    fn real_pubkey_accepts_its_own_signature() {
        // payload.bin signed with the real RayCraft key (sign_real.ps1).
        let data = fixture("payload.bin");
        verify(&data, &fixture_str("payload.bin.sig.raycraft"), &conf_pubkey()).expect("real signature");
        assert_eq!(fixture_str("raycraft.pub"), conf_pubkey());
    }

    #[test]
    fn tampered_file_is_rejected() {
        let mut data = fixture("payload.bin");
        data[0] ^= 0x01;
        let e = verify(&data, &fixture_str("payload.bin.sig.raycraft"), &conf_pubkey()).unwrap_err();
        let plugin_err: tauri_plugin_updater::Error =
            minisign_verify::Error::InvalidSignature.into();
        assert_eq!(classify_plugin_error(&plugin_err, false), UpdateErrorKind::SignatureInvalid);
        assert!(!e.is_empty());
    }

    #[test]
    fn foreign_key_signature_is_rejected() {
        // Signed with a throwaway key that was deleted after signing.
        let data = fixture("payload.bin");
        let foreign_sig = fixture_str("payload.bin.sig.throwaway");
        let foreign_pub = fixture_str("throwaway.pub");
        verify(&data, &foreign_sig, &foreign_pub).expect("throwaway pair is consistent");
        assert!(verify(&data, &foreign_sig, &conf_pubkey()).is_err(), "foreign key must be rejected");
        assert!(verify(&data, &fixture_str("payload.bin.sig.raycraft"), &foreign_pub).is_err());
    }

    #[test]
    fn garbage_signature_is_rejected() {
        let data = fixture("payload.bin");
        assert!(verify(&data, "not base64!", &conf_pubkey()).is_err());
        let fake = base64::engine::general_purpose::STANDARD.encode("untrusted comment: x\nAAAA\n");
        assert!(verify(&data, &fake, &conf_pubkey()).is_err());
    }
}
