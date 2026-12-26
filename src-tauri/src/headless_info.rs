//! Where the headless MCP server / HTTP API of this installation live, for the
//! settings card "MCP und API". Only reports paths; it starts nothing, writes no
//! client configuration and never talks to the servers.

use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Runtime};

/// File name of the bundle inside `<install>\headless\` (scripts/headless/runtimeLayout.ts).
pub const BUNDLE_FILE: &str = "raycraft-headless.mjs";

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HeadlessInfo {
    /// The installation carries the headless part (node.exe and the bundle exist).
    pub available: bool,
    pub headless_dir: String,
    pub node_exe: String,
    pub script: String,
    /// `RayCraft-API.cmd` (starts the API on 127.0.0.1 with a token, by hand only).
    pub api_starter: String,
    /// Data folder of the headless part (`<app data>\headless`).
    pub data_dir: String,
    /// Default allowed folder for models and results (`<data>\arbeit`).
    pub work_dir: String,
    /// Default token file of the HTTP API (`<data>\api-token`).
    pub token_file: String,
}

fn exe_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

/// Pure part, separated for tests.
pub fn headless_info_for(install_dir: &Path, app_data_dir: &Path) -> HeadlessInfo {
    let headless = install_dir.join("headless");
    let node = headless.join("node").join(exe_name("node"));
    let script = headless.join(BUNDLE_FILE);
    let data: PathBuf = app_data_dir.join("headless");
    HeadlessInfo {
        available: node.is_file() && script.is_file(),
        headless_dir: headless.display().to_string(),
        node_exe: node.display().to_string(),
        script: script.display().to_string(),
        api_starter: headless.join("RayCraft-API.cmd").display().to_string(),
        work_dir: data.join("arbeit").display().to_string(),
        token_file: data.join("api-token").display().to_string(),
        data_dir: data.display().to_string(),
    }
}

#[tauri::command]
pub fn headless_info_command<R: Runtime>(app: AppHandle<R>) -> Result<HeadlessInfo, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let install_dir = exe
        .parent()
        .ok_or_else(|| "no install folder".to_string())?
        .to_path_buf();
    let data = crate::portable::app_data_dir(&app).map_err(|e| e.to_string())?;
    Ok(headless_info_for(&install_dir, &data))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_follow_the_installation_with_spaces_and_umlauts() {
        let base = std::env::temp_dir().join(format!("raycraft headless ä {}", std::process::id()));
        let install = base.join("Programme Größe").join("RayCraft");
        let data = base.join("Daten ü").join("io.github.hellraicer.raycraft");
        let info = headless_info_for(&install, &data);
        assert!(!info.available);
        assert_eq!(PathBuf::from(&info.script), install.join("headless").join(BUNDLE_FILE));
        assert_eq!(PathBuf::from(&info.work_dir), data.join("headless").join("arbeit"));
        assert_eq!(PathBuf::from(&info.token_file), data.join("headless").join("api-token"));

        std::fs::create_dir_all(install.join("headless").join("node")).unwrap();
        std::fs::write(install.join("headless").join("node").join(exe_name("node")), b"x").unwrap();
        std::fs::write(install.join("headless").join(BUNDLE_FILE), b"x").unwrap();
        assert!(headless_info_for(&install, &data).available);
        let _ = std::fs::remove_dir_all(&base);
    }
}
