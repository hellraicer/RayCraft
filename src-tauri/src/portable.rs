//! Portable mode (Hellraicer): keep every runtime file under one root folder
//! instead of the Windows known folders that Tauri's path resolver uses.
//!
//! Active when `DRAGONFRUIT_DATA_DIR` is set (non-empty), or when a file named
//! `portable` sits next to the executable (root = `<exe dir>\data`). Without
//! either the app behaves exactly as before.
//!
//! Layout under the root:
//! - `data/`     replaces `app_data_dir()` (backups, autosave, sideloaded plugins,
//!               update channel, loglevel)
//! - `config/`   replaces `app_config_dir()` (window-state.json)
//! - `logs/`     replaces `app_log_dir()` (dragonfruit.log)
//! - `temp/`     process TEMP/TMP (slice artifacts, undo spill, STL preview)
//! - `webview2/` WebView2 user data folder (localStorage: settings, profiles)
//!
//! Portable copies never update themselves: the RayCraft feed may be read to
//! show a hint with the release page, but `perform_update` refuses to install.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use tauri::{AppHandle, Manager, Runtime};

/// Environment variable that selects the portable root.
pub const ENV_VAR: &str = "DRAGONFRUIT_DATA_DIR";
/// Marker file next to the executable that enables portable mode.
pub const MARKER_FILE: &str = "portable";

static ROOT: OnceLock<Option<PathBuf>> = OnceLock::new();

/// Pure resolution, separated from the process state for tests.
fn resolve_root(env_value: Option<OsString>, exe: Option<&Path>) -> Option<PathBuf> {
    if let Some(value) = env_value.filter(|v| !v.is_empty()) {
        let path = PathBuf::from(value);
        return Some(std::path::absolute(&path).unwrap_or(path));
    }
    let dir = exe?.parent()?;
    dir.join(MARKER_FILE).is_file().then(|| dir.join("data"))
}

/// The portable root, or `None` when portable mode is off. Resolved once.
pub fn root() -> Option<&'static PathBuf> {
    ROOT.get_or_init(|| {
        let exe = std::env::current_exe().ok();
        resolve_root(std::env::var_os(ENV_VAR), exe.as_deref())
    })
    .as_ref()
}

pub fn is_active() -> bool {
    root().is_some()
}

fn data_dir_in(root: &Path) -> PathBuf {
    root.join("data")
}
fn config_dir_in(root: &Path) -> PathBuf {
    root.join("config")
}
fn log_dir_in(root: &Path) -> PathBuf {
    root.join("logs")
}
fn temp_dir_in(root: &Path) -> PathBuf {
    root.join("temp")
}
/// WebView2 user data folder in portable mode.
pub fn webview_data_dir() -> Option<PathBuf> {
    root().map(|r| r.join("webview2"))
}
/// Log directory in portable mode (for the log plugin's `Folder` target).
pub fn log_dir() -> Option<PathBuf> {
    root().map(|r| log_dir_in(r))
}
/// `loglevel` preference file in portable mode.
pub fn log_level_pref_path() -> Option<PathBuf> {
    root().map(|r| data_dir_in(r).join("loglevel"))
}

/// Must be the first call in `main()`, while the process is still
/// single-threaded (edition 2021: `set_var` is safe but not thread-safe).
pub fn init_env() {
    let Some(root) = root() else { return };
    let temp = temp_dir_in(root);
    if let Err(err) = std::fs::create_dir_all(&temp) {
        eprintln!("[portable] cannot create {}: {err}", temp.display());
    } else {
        std::env::set_var("TEMP", &temp);
        std::env::set_var("TMP", &temp);
    }
    // Fallback for any webview built without an explicit data directory
    // (main and splash screen set one in main.rs): Tauri would pass
    // LocalAppData\<identifier> to WebView2, the environment variable overrides
    // that per Microsoft's WebView2 docs. A value set by the caller wins.
    #[cfg(target_os = "windows")]
    if std::env::var_os("WEBVIEW2_USER_DATA_FOLDER").is_none() {
        if let Some(dir) = webview_data_dir() {
            std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", dir);
        }
    }
}

pub fn app_data_dir<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<PathBuf> {
    match root() {
        Some(r) => Ok(data_dir_in(r)),
        None => app.path().app_data_dir(),
    }
}

pub fn app_config_dir<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<PathBuf> {
    match root() {
        Some(r) => Ok(config_dir_in(r)),
        None => app.path().app_config_dir(),
    }
}

pub fn app_log_dir<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<PathBuf> {
    match root() {
        Some(r) => Ok(log_dir_in(r)),
        None => app.path().app_log_dir(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(label: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "df-portable-{label}-{}-{stamp}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn off_without_env_and_marker() {
        let dir = scratch("off");
        let exe = dir.join("dragonfruit-desktop.exe");
        assert_eq!(resolve_root(None, Some(&exe)), None);
        assert_eq!(resolve_root(None, None), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_env_counts_as_unset() {
        let dir = scratch("empty");
        let exe = dir.join("dragonfruit-desktop.exe");
        assert_eq!(resolve_root(Some(OsString::new()), Some(&exe)), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn env_var_selects_root() {
        let dir = scratch("env");
        let got = resolve_root(Some(dir.clone().into_os_string()), None);
        assert_eq!(got, Some(dir.clone()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relative_env_var_is_made_absolute() {
        let got = resolve_root(Some(OsString::from("portable-rel")), None).unwrap();
        assert!(got.is_absolute(), "{}", got.display());
        assert!(got.ends_with("portable-rel"));
    }

    #[test]
    fn marker_next_to_exe_selects_data_folder() {
        let dir = scratch("marker");
        std::fs::write(dir.join(MARKER_FILE), b"").unwrap();
        let exe = dir.join("dragonfruit-desktop.exe");
        assert_eq!(resolve_root(None, Some(&exe)), Some(dir.join("data")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn marker_directory_is_ignored() {
        let dir = scratch("markerdir");
        std::fs::create_dir_all(dir.join(MARKER_FILE)).unwrap();
        let exe = dir.join("dragonfruit-desktop.exe");
        assert_eq!(resolve_root(None, Some(&exe)), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn env_var_wins_over_marker() {
        let dir = scratch("both");
        std::fs::write(dir.join(MARKER_FILE), b"").unwrap();
        let exe = dir.join("dragonfruit-desktop.exe");
        let other = dir.join("elsewhere");
        let got = resolve_root(Some(other.clone().into_os_string()), Some(&exe));
        assert_eq!(got, Some(other));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn layout_under_root() {
        let r = Path::new("E:/root");
        assert_eq!(data_dir_in(r), r.join("data"));
        assert_eq!(config_dir_in(r), r.join("config"));
        assert_eq!(log_dir_in(r), r.join("logs"));
        assert_eq!(temp_dir_in(r), r.join("temp"));
    }
}
