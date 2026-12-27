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
    /// Token file of the HTTP API (`<data>\api-token`, or `RAYCRAFT_API_TOKEN_FILE`).
    pub token_file: String,
    /// Variables of RayCraft's own environment that change the folders above (or the token).
    /// The MCP client starts the server with its own environment ("env" of its entry), which
    /// RayCraft cannot see; the card says so.
    pub env_overrides: Vec<String>,
}

/// Variables that move the headless folders (scripts/headless/runtimeLayout.ts) or replace
/// the token (scripts/headless/httpGuard.ts).
pub const OVERRIDE_VARS: [&str; 5] = [
    "RAYCRAFT_HEADLESS_DATA",
    "RAYCRAFT_HEADLESS_ROOTS",
    "RAYCRAFT_HEADLESS_TMP",
    "RAYCRAFT_API_TOKEN_FILE",
    "RAYCRAFT_API_TOKEN",
];

/// Programs of the headless folder that run while the MCP server / API (or one of its jobs)
/// is active; the installer checks exactly these (src-tauri/nsis/thumbnail-hooks.nsh).
/// Both the current names and the ones before the rename (`dragonfruit-*`) are listed: an
/// installation that is being updated may still run the old programs.
pub const RUNNING_PROGRAMS: [&str; 6] = [
    "node\\node.exe",
    "bin\\raycraft-cli.exe",
    "bin\\raycraft-mesh-repair.exe",
    "bin\\raycraft-hive.exe",
    "bin\\dragonfruit-cli.exe",
    "bin\\dragonfruit-mesh-repair.exe",
];

fn exe_name(base: &str) -> String {
    if cfg!(windows) {
        format!("{base}.exe")
    } else {
        base.to_string()
    }
}

/// Pure part, separated for tests. `env` reads a variable (empty counts as unset, as in
/// runtimeLayout.ts); the folders follow the same precedence as the server.
pub fn headless_info_for(
    install_dir: &Path,
    app_data_dir: &Path,
    env: &dyn Fn(&str) -> Option<String>,
) -> HeadlessInfo {
    let var = |name: &str| env(name).filter(|v| !v.trim().is_empty());
    let headless = install_dir.join("headless");
    let node = headless.join("node").join(exe_name("node"));
    let script = headless.join(BUNDLE_FILE);
    let data: PathBuf = var("RAYCRAFT_HEADLESS_DATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| app_data_dir.join("headless"));
    let work_dir = var("RAYCRAFT_HEADLESS_ROOTS")
        .unwrap_or_else(|| data.join("arbeit").display().to_string());
    let token_file = var("RAYCRAFT_API_TOKEN_FILE")
        .unwrap_or_else(|| data.join("api-token").display().to_string());
    HeadlessInfo {
        available: node.is_file() && script.is_file(),
        headless_dir: headless.display().to_string(),
        node_exe: node.display().to_string(),
        script: script.display().to_string(),
        api_starter: headless.join("RayCraft-API.cmd").display().to_string(),
        work_dir,
        token_file,
        data_dir: data.display().to_string(),
        env_overrides: OVERRIDE_VARS
            .iter()
            .filter(|name| var(name).is_some())
            .map(|name| name.to_string())
            .collect(),
    }
}

/// True when one of the headless programs of `install_dir` is running: a running .exe
/// cannot be opened for writing (the same probe as the installer). Opening with write
/// access but without truncating changes nothing in the file.
pub fn headless_running_in(install_dir: &Path) -> bool {
    let headless = install_dir.join("headless");
    let in_use = |path: PathBuf| {
        path.is_file()
            && std::fs::OpenOptions::new()
                .append(true)
                .open(&path)
                .is_err()
    };
    // An update renames running programs to "<name>.rc-old<N>" (thumbnail-hooks.nsh);
    // such a copy still runs the old version.
    RUNNING_PROGRAMS.iter().any(|rel| {
        in_use(headless.join(rel))
            || (1..=5).any(|n| in_use(headless.join(format!("{rel}.rc-old{n}"))))
    })
}

fn install_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    exe.parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| "no install folder".to_string())
}

/// Asked by the update card before an update starts.
#[tauri::command]
pub fn headless_running_command() -> Result<bool, String> {
    Ok(headless_running_in(&install_dir()?))
}

#[tauri::command]
pub fn headless_info_command<R: Runtime>(app: AppHandle<R>) -> Result<HeadlessInfo, String> {
    let data = crate::portable::app_data_dir(&app).map_err(|e| e.to_string())?;
    Ok(headless_info_for(&install_dir()?, &data, &|name| {
        std::env::var(name).ok()
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_follow_the_installation_with_spaces_and_umlauts() {
        let base = std::env::temp_dir().join(format!("raycraft headless ä {}", std::process::id()));
        let install = base.join("Programme Größe").join("RayCraft");
        let data = base.join("Daten ü").join("io.github.hellraicer.raycraft");
        let none = |_: &str| None;
        let info = headless_info_for(&install, &data, &none);
        assert!(!info.available);
        assert!(info.env_overrides.is_empty());
        assert_eq!(PathBuf::from(&info.script), install.join("headless").join(BUNDLE_FILE));
        assert_eq!(PathBuf::from(&info.work_dir), data.join("headless").join("arbeit"));
        assert_eq!(PathBuf::from(&info.token_file), data.join("headless").join("api-token"));

        std::fs::create_dir_all(install.join("headless").join("node")).unwrap();
        std::fs::write(install.join("headless").join("node").join(exe_name("node")), b"x").unwrap();
        std::fs::write(install.join("headless").join(BUNDLE_FILE), b"x").unwrap();
        assert!(headless_info_for(&install, &data, &none).available);
        assert!(!headless_running_in(&install), "a file that is not running is not reported");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn running_check_knows_old_and_new_program_names() {
        for name in [
            "bin\\raycraft-cli.exe",
            "bin\\raycraft-mesh-repair.exe",
            "bin\\dragonfruit-cli.exe",
            "bin\\dragonfruit-mesh-repair.exe",
        ] {
            assert!(RUNNING_PROGRAMS.contains(&name), "{name}");
        }
    }

    #[test]
    fn running_check_sees_a_locked_old_named_program() {
        let base = std::env::temp_dir().join(format!("raycraft headless old {}", std::process::id()));
        let bin = base.join("headless").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let old = bin.join("dragonfruit-cli.exe");
        std::fs::write(&old, b"x").unwrap();
        assert!(!headless_running_in(&base));
        // A read-only file cannot be opened for appending, like a running program.
        let mut perms = std::fs::metadata(&old).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&old, perms.clone()).unwrap();
        assert!(headless_running_in(&base), "old name counts as running");
        #[allow(clippy::permissions_set_readonly_false)]
        perms.set_readonly(false);
        std::fs::set_permissions(&old, perms).unwrap();
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn environment_overrides_are_followed_and_named() {
        let install = Path::new("C:\\RayCraft");
        let data = Path::new("C:\\Daten\\io.github.hellraicer.raycraft");
        let env = |name: &str| match name {
            "RAYCRAFT_HEADLESS_DATA" => Some("D:\\eigen".to_string()),
            "RAYCRAFT_API_TOKEN" => Some("x".repeat(40)),
            "RAYCRAFT_HEADLESS_TMP" => Some("  ".to_string()),
            _ => None,
        };
        let info = headless_info_for(install, data, &env);
        assert_eq!(PathBuf::from(&info.data_dir), PathBuf::from("D:\\eigen"));
        assert_eq!(PathBuf::from(&info.work_dir), PathBuf::from("D:\\eigen").join("arbeit"));
        assert_eq!(PathBuf::from(&info.token_file), PathBuf::from("D:\\eigen").join("api-token"));
        assert_eq!(info.env_overrides, vec!["RAYCRAFT_HEADLESS_DATA", "RAYCRAFT_API_TOKEN"]);
    }
}
