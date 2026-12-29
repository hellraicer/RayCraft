//! Sideloaded complex plugins: install, list and remove `.dfplugin` packages.
//!
//! Format, trust model and the (future) plugin protocol are specified in
//! `docs/dev/plugins-sideloaded.md` and ADR-0047. This module covers the host
//! half that exists today: verify a package, pin its publisher, unseal and
//! extract its payload, and keep the result under the app data dir.
//!
//! Nothing here executes the plugin yet — the process transport is the next
//! slice. A package installed by this module is inert on disk until then.

use std::io::Write;
use std::path::{Path, PathBuf};

use dragonfruit_plugin_package as package;
use serde::{Deserialize, Serialize};

const DIR_NAME: &str = "plugins-sideloaded";
/// Per-plugin data, next to [`DIR_NAME`] in the same app data dir. Install,
/// update and downgrade never touch it; only a removal that asks for it does.
const DATA_DIR_NAME: &str = "plugin-data";
/// Environment variable carrying the absolute path of a plugin's data dir.
pub const DATA_DIR_ENV: &str = "DF_PLUGIN_DATA";
const SETTINGS_FILE: &str = "settings.json";
const PACKAGE_FILE: &str = "package.dfplugin";
const MANIFEST_FILE: &str = "manifest.json";
const STATE_FILE: &str = "state.json";
const KEY_FILE: &str = "key";
const PAYLOAD_DIR: &str = "payload";
/// One preset image; the renderer receives it as a data URL.
const MAX_ASSET_BYTES: u64 = 2_500_000;

/// Serializes installs/removals: two concurrent imports of the same id would
/// otherwise interleave in the same directory.
fn dir_lock() -> &'static std::sync::Mutex<()> {
    static LOCK: std::sync::LazyLock<std::sync::Mutex<()>> =
        std::sync::LazyLock::new(|| std::sync::Mutex::new(()));
    &LOCK
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Settings {
    #[serde(default)]
    allow_sideloaded_complex_plugins: bool,
    /// Per plugin: may RayCraft hand out scene data (`sceneRead`, later
    /// `meshRead`)? Absent means no. Kept here, not in the plugin's own
    /// directory (an update replaces it) and not in `plugin-data` (the plugin
    /// writes there).
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    read_permissions: std::collections::BTreeMap<String, ReadPermission>,
}

/// A read permission as granted: for this publisher key and exactly these
/// capabilities. A different key, or a capability added by an update, turns it
/// off until the user agrees again.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReadPermission {
    publisher_fingerprint: String,
    capabilities: Vec<String>,
    #[serde(default)]
    granted_at: String,
}

/// `hostApi` level this build serves: 2 = scene and model meshes.
pub const HOST_API_LEVEL: u32 = 2;

/// Serializes read-modify-write of `settings.json`.
fn settings_lock() -> &'static std::sync::Mutex<()> {
    static LOCK: std::sync::LazyLock<std::sync::Mutex<()>> =
        std::sync::LazyLock::new(|| std::sync::Mutex::new(()));
    &LOCK
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InstalledState {
    publisher_fingerprint: String,
    imported_at: String,
    version: String,
    sealed: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SideloadedInspect {
    pub manifest: package::Manifest,
    pub publisher_fingerprint: String,
    pub sealed: bool,
    /// True when a package with this id is already installed with the same
    /// publisher; the install will replace it.
    pub replaces_existing: bool,
    /// Version of the installed package this import would replace.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub installed_version: Option<String>,
    /// The package is older than the installed one. Reported, not refused: the
    /// UI decides whether to ask.
    pub downgrade: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledSideloadedPlugin {
    pub manifest: package::Manifest,
    pub publisher_fingerprint: String,
    pub imported_at: String,
    pub sealed: bool,
    /// Why this installed plugin is not started (for example a protocol this
    /// build no longer speaks). Absent when it runs normally.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<String>,
    /// The plugin's data dir exists and is not empty, so removing the plugin
    /// should ask whether to keep it.
    pub has_data: bool,
}

/// Outcome of a removal. The plugin itself is gone whenever this is returned.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SideloadedRemoval {
    pub data_deleted: bool,
    /// Why the data dir was asked to go but is still there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_error: Option<String>,
}

/// Why an installed plugin must not be started, or `None` when it may run. The
/// list shows the reason; the runtime and the encoder registry skip the plugin.
pub fn startup_block(manifest: &package::Manifest) -> Option<String> {
    startup_block_within(manifest, package::MIN_PROTOCOL_VERSION, package::PROTOCOL_VERSION)
}

/// [`startup_block`] with explicit protocol bounds, so a test can stand in for a
/// later host.
pub(crate) fn startup_block_within(manifest: &package::Manifest, min: u32, max: u32) -> Option<String> {
    if let Err(err) = package::check_protocol_within(manifest.entry.proto, min, max) {
        return Some(err.to_string());
    }
    host_api_block(manifest)
}

/// `hostApi` above what this build serves. Only for protocol 3 and later: a
/// protocol-2 manifest that beta.9 accepted with any `hostApi` stays usable.
pub(crate) fn host_api_block(manifest: &package::Manifest) -> Option<String> {
    if manifest.entry.proto < 3 {
        return None;
    }
    package::check_host_api(manifest, HOST_API_LEVEL)
        .err()
        .map(|err| err.to_string())
}

/// Directory holding every installed package, ready for the runtime to scan.
pub fn plugin_root<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<PathBuf, String> {
    root_dir(app)
}

/// Every installed plugin's manifest, sorted by id. The encoder registry and the
/// runtime both start from this list.
pub fn installed_packages(root: &Path) -> Vec<package::Manifest> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out: Vec<package::Manifest> = entries
        .flatten()
        .filter(|entry| entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false))
        .filter_map(|entry| {
            let id = entry.file_name().to_string_lossy().to_string();
            installed_manifest(root, &id)
        })
        .collect();
    out.sort_by(|left, right| left.id.cmp(&right.id));
    out
}

/// The manifest of an installed plugin, or `None` when nothing with that id is
/// installed. Used by the runtime to decide whether a request belongs to it.
///
/// Reads `manifest.json` alone: routing only needs identity and capabilities, and
/// a plugin whose state file is unreadable is still the owner of its id.
pub fn installed_manifest(root: &Path, id: &str) -> Option<package::Manifest> {
    let bytes = std::fs::read(installed_dir(root, id).ok()?.join(MANIFEST_FILE)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

fn root_dir<R: tauri::Runtime>(app: &tauri::AppHandle<R>) -> Result<PathBuf, String> {
    let base = crate::portable::app_data_dir(app)
        .map_err(|err| format!("Failed resolving app data dir: {err}"))?;
    let dir = base.join(DIR_NAME);
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("Failed creating '{}': {err}", dir.display()))?;
    Ok(dir)
}

fn read_settings(root: &Path) -> Settings {
    let path = root.join(SETTINGS_FILE);
    std::fs::read_to_string(&path)
        .ok()
        .and_then(|text| serde_json::from_str::<Settings>(&text).ok())
        .unwrap_or_default()
}

/// Writes `settings.json` through a temporary file and a rename, so a crash
/// mid-write leaves the old file or the new one, never half of one.
fn write_settings(root: &Path, settings: &Settings) -> Result<(), String> {
    let path = root.join(SETTINGS_FILE);
    let temp = root.join(format!("{SETTINGS_FILE}.tmp"));
    let text = serde_json::to_string_pretty(settings)
        .map_err(|err| format!("Failed serializing plugin settings: {err}"))?;
    write_private_file(&temp, text.as_bytes())?;
    std::fs::rename(&temp, &path).map_err(|err| {
        let _ = std::fs::remove_file(&temp);
        format!("Failed writing '{}': {err}", path.display())
    })
}

/// Read capabilities a manifest asks for, by their wire names.
pub(crate) fn read_capability_names(manifest: &package::Manifest) -> Vec<String> {
    let mut out = Vec::new();
    if manifest.capabilities.contains(&package::Capability::SceneRead) {
        out.push(dragonfruit_plugin_sdk::read::FEATURE_SCENE_READ.to_string());
    }
    if manifest.capabilities.contains(&package::Capability::MeshRead) {
        out.push(dragonfruit_plugin_sdk::read::FEATURE_MESH_READ.to_string());
    }
    out
}

fn installed_fingerprint(root: &Path, id: &str) -> Option<String> {
    let dir = installed_dir(root, id).ok()?;
    std::fs::read_to_string(dir.join(STATE_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<InstalledState>(&text).ok())
        .map(|state| state.publisher_fingerprint)
}

/// The read permission as the UI shows it.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ReadPermissionView {
    pub plugin_id: String,
    /// RayCraft hands out scene data to this plugin right now.
    pub granted: bool,
    /// The plugin can ask at all (protocol 3, declares `sceneRead`, `hostApi`
    /// this build serves). False means the switch has nothing to control.
    pub applicable: bool,
    /// Read capabilities the installed manifest declares (`sceneRead`, `meshRead`).
    pub capabilities: Vec<String>,
    /// Why `granted` is false although a permission was stored: `keyChanged`
    /// or `newCapability`. Absent otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revoked_because: Option<String>,
}

/// Evaluates plugin `id`'s read permission from disk. Anything unreadable or
/// missing (settings, manifest, install state) means off.
pub(crate) fn read_permission(root: &Path, id: &str) -> ReadPermissionView {
    permission_for(root, id, "sceneRead")
}

pub(crate) fn permission_for(root: &Path, id: &str, capability: &str) -> ReadPermissionView {
    let mut view = ReadPermissionView {
        plugin_id: id.to_string(),
        granted: false,
        applicable: false,
        capabilities: Vec::new(),
        revoked_because: None,
    };
    let Some(manifest) = installed_manifest(root, id) else {
        return view;
    };
    view.capabilities = read_capability_names(&manifest);
    view.applicable = manifest.entry.proto >= 3
        && view.capabilities.iter().any(|name| name == capability)
        && startup_block(&manifest).is_none();
    let Some(stored) = read_settings(root).read_permissions.get(id).cloned() else {
        return view;
    };
    let Some(fingerprint) = installed_fingerprint(root, id) else {
        return view;
    };
    if stored.publisher_fingerprint != fingerprint {
        view.revoked_because = Some("keyChanged".to_string());
    } else if stored.capabilities.iter().any(|name| name == "sceneRead") {
        // Old settings can contain a lone mesh grant. Never revive it, even
        // when the user subsequently enables scene access.
        view.granted = view.applicable
            && view.capabilities.iter().any(|name| name == "sceneRead")
            && stored.capabilities.iter().any(|name| name == capability);
    }
    view
}

/// True when RayCraft may answer a read request from plugin `id` now. Checked
/// before every request; off never reaches the UI.
pub fn read_permitted(root: &Path, id: &str) -> bool {
    read_permission(root, id).granted
}

/// Grants or withdraws plugin `id`'s read permission. Granting records the
/// current key and capabilities; withdrawing deletes the entry.
pub(crate) fn set_read_permission(root: &Path, id: &str, granted: bool) -> Result<ReadPermissionView, String> {
    set_permission_for(root, id, "sceneRead", granted)
}

fn set_permission_for(root: &Path, id: &str, capability: &str, granted: bool) -> Result<ReadPermissionView, String> {
    if !matches!(capability, "sceneRead" | "meshRead") {
        return Err("Unknown read capability".into());
    }
    let _guard = settings_lock()
        .lock()
        .map_err(|_| "Plugin settings lock poisoned.".to_string())?;
    let mut settings = read_settings(root);
    if granted {
        let manifest = installed_manifest(root, id).ok_or_else(|| format!("plugin '{id}' is not installed"))?;
        let capabilities = read_capability_names(&manifest);
        if !capabilities.iter().any(|c| c == capability) || manifest.entry.proto < 3 {
            return Err(format!("plugin '{id}' does not read scene data"));
        }
        if let Some(reason) = startup_block(&manifest) {
            return Err(format!("plugin '{id}' is not started: {reason}"));
        }
        let publisher_fingerprint =
            installed_fingerprint(root, id).ok_or_else(|| format!("plugin '{id}' has no readable install state"))?;
        let scene_granted = capabilities.iter().any(|name| name == "sceneRead")
            && settings.read_permissions.get(id).is_some_and(|old| {
                old.publisher_fingerprint == publisher_fingerprint
                    && old.capabilities.iter().any(|name| name == "sceneRead")
            });
        if capability == "meshRead" && !scene_granted {
            return Err("meshRead requires sceneRead".into());
        }
        let capabilities = capabilities.into_iter().filter(|name| name == capability || scene_granted &&
            settings.read_permissions.get(id).is_some_and(|old|
                old.publisher_fingerprint == publisher_fingerprint && old.capabilities.contains(name)
            )).collect();
        let granted_at = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_default();
        settings.read_permissions.insert(
            id.to_string(),
            ReadPermission {
                publisher_fingerprint,
                capabilities,
                granted_at,
            },
        );
    } else if capability == "sceneRead" {
        settings.read_permissions.remove(id);
    } else if let Some(old) = settings.read_permissions.get_mut(id) {
        old.capabilities.retain(|name| name != capability);
        if old.capabilities.is_empty() {
            settings.read_permissions.remove(id);
        }
    }
    write_settings(root, &settings)?;
    Ok(permission_for(root, id, capability))
}

/// Drops plugin `id`'s read permission, if any. Used on removal.
fn forget_read_permission(root: &Path, id: &str) {
    let Ok(_guard) = settings_lock().lock() else {
        return;
    };
    let mut settings = read_settings(root);
    if settings.read_permissions.remove(id).is_some() {
        if let Err(error) = write_settings(root, &settings) {
            log::warn!("[plugin-sideload] {id}: read permission not removed: {error}");
        }
    }
}

/// Writes a file that only the current user should read. On Unix that means
/// mode 0600; on Windows the inherited ACL of the user's app data dir applies.
fn write_private_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|err| format!("Failed writing '{}': {err}", path.display()))?;
    file.write_all(bytes)
        .map_err(|err| format!("Failed writing '{}': {err}", path.display()))?;
    Ok(())
}

/// `a` must be at least `b`, comparing dotted numeric versions component by
/// component and ignoring any pre-release suffix.
fn version_at_least(current: &str, required: &str) -> bool {
    fn parts(version: &str) -> Vec<u64> {
        version
            .split('-')
            .next()
            .unwrap_or("")
            .split('.')
            .map(|part| part.trim().parse::<u64>().unwrap_or(0))
            .collect()
    }
    let current = parts(current);
    let required = parts(required);
    for index in 0..current.len().max(required.len()) {
        let left = current.get(index).copied().unwrap_or(0);
        let right = required.get(index).copied().unwrap_or(0);
        if left != right {
            return left > right;
        }
    }
    true
}

/// `minAppVersion` against this build. Without a pre-release part (`0.4.0`)
/// exactly the old numeric rule, so every 0.4.0 beta still qualifies; with one
/// (`0.4.0-beta.9`) a semver comparison, so beta.8 is refused. Anything semver
/// cannot read falls back to the old rule.
fn app_version_satisfies(current: &str, required: &str) -> bool {
    let parse = |text: &str| {
        semver::Version::parse(text.trim()).ok().map(|mut version| {
            version.build = semver::BuildMetadata::EMPTY;
            version
        })
    };
    if let (Some(current), Some(required)) = (parse(current), parse(required)) {
        if !required.pre.is_empty() {
            return current >= required;
        }
    }
    version_at_least(current, required)
}

/// `candidate` is older than `installed`: semver when both read as semver,
/// the numeric rule otherwise.
fn is_downgrade(candidate: &str, installed: &str) -> bool {
    match (
        semver::Version::parse(candidate.trim()),
        semver::Version::parse(installed.trim()),
    ) {
        (Ok(candidate), Ok(installed)) => candidate.cmp_precedence(&installed).is_lt(),
        _ => !version_at_least(candidate, installed),
    }
}

/// An installed manifest for the list. One that names a capability this build
/// does not know still shows up, without that capability and with the reason;
/// the runtime reads manifests strictly ([`installed_manifest`]) and never
/// starts it.
fn listable_manifest(bytes: &[u8]) -> Option<(package::Manifest, Option<String>)> {
    if let Ok(manifest) = serde_json::from_slice::<package::Manifest>(bytes) {
        return Some((manifest, None));
    }
    let mut raw: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let list = raw.get_mut("capabilities")?.as_array_mut()?;
    let mut unknown = Vec::new();
    list.retain(|entry| {
        let known = serde_json::from_value::<package::Capability>(entry.clone()).is_ok();
        if !known {
            unknown.push(entry.as_str().unwrap_or("?").to_string());
        }
        known
    });
    if unknown.is_empty() {
        return None;
    }
    let manifest = serde_json::from_value::<package::Manifest>(raw).ok()?;
    Some((
        manifest,
        Some(format!(
            "unknown capability {} (needs a newer RayCraft)",
            unknown
                .iter()
                .map(|name| format!("'{name}'"))
                .collect::<Vec<_>>()
                .join(", ")
        )),
    ))
}

fn read_installed(dir: &Path) -> Option<InstalledSideloadedPlugin> {
    let manifest_bytes = std::fs::read(dir.join(MANIFEST_FILE)).ok()?;
    let (manifest, unknown_reason) = listable_manifest(&manifest_bytes)?;
    let state: InstalledState = std::fs::read_to_string(dir.join(STATE_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())?;
    let disabled_reason = unknown_reason.or_else(|| startup_block(&manifest));
    let has_data = dir
        .parent()
        .and_then(|root| data_dir(root, &manifest.id).ok())
        .map(|data| dir_has_entries(&data))
        .unwrap_or(false);
    Some(InstalledSideloadedPlugin {
        manifest,
        publisher_fingerprint: state.publisher_fingerprint,
        imported_at: state.imported_at,
        sealed: state.sealed,
        disabled_reason,
        has_data,
    })
}

/// `plugin-data/<id>`, the sibling of the plugin root `root`. Only for an id
/// [`installed_dir`] accepts, so it is always a direct child of `plugin-data`.
pub(crate) fn data_dir(root: &Path, id: &str) -> Result<PathBuf, String> {
    package::check_plugin_id(id, package::IdUse::Installed).map_err(|err| err.to_string())?;
    let base = root
        .parent()
        .ok_or_else(|| format!("'{}' has no parent directory", root.display()))?;
    Ok(base.join(DATA_DIR_NAME).join(id))
}

/// Creates plugin `id`'s data dir if needed and returns its absolute path, for
/// the plugin's environment. An error means: start the plugin without it.
pub fn ensure_data_dir(root: &Path, id: &str) -> Result<PathBuf, String> {
    let dir = data_dir(root, id)?;
    std::fs::create_dir_all(&dir)
        .map_err(|err| format!("Failed creating '{}': {err}", dir.display()))?;
    if !dir.is_dir() {
        return Err(format!("'{}' is not a directory", dir.display()));
    }
    std::path::absolute(&dir).map_err(|err| format!("Failed resolving '{}': {err}", dir.display()))
}

/// Present and not empty. Follows a link only to look, never to change.
fn dir_has_entries(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .map(|mut entries| entries.next().is_some())
        .unwrap_or(false)
}

/// Deletes plugin `id`'s data dir: exactly that directory, and only when it is
/// a real directory (not a link or junction) directly under `plugin-data`.
/// Links inside it are removed as links; their targets stay. Missing is fine.
fn remove_data(root: &Path, id: &str) -> Result<bool, String> {
    let dir = data_dir(root, id)?;
    let Ok(metadata) = std::fs::symlink_metadata(&dir) else {
        return Ok(false);
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(format!(
            "'{}' is a link or not a directory, so it was not deleted.",
            dir.display()
        ));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(format!("'{}' is a junction, so it was not deleted.", dir.display()));
        }
    }
    let parent = dir.parent().ok_or("data dir has no parent")?;
    let canonical_parent = parent
        .canonicalize()
        .map_err(|err| format!("Failed resolving '{}': {err}", parent.display()))?;
    let canonical_dir = dir
        .canonicalize()
        .map_err(|err| format!("Failed resolving '{}': {err}", dir.display()))?;
    if canonical_dir.parent() != Some(canonical_parent.as_path()) {
        return Err(format!("'{}' is not inside the plugin data directory; nothing was deleted.", dir.display()));
    }
    // remove_dir_all does not follow symlinks or junctions inside the tree.
    std::fs::remove_dir_all(&dir).map_err(|err| format!("Failed deleting '{}': {err}", dir.display()))?;
    Ok(true)
}

/// The directory of plugin `id`: always a direct child of `root`, and only for
/// an id that cannot name anything else (see [`package::check_plugin_id`]).
/// Every path built from an id goes through here.
pub(crate) fn installed_dir(root: &Path, id: &str) -> Result<PathBuf, String> {
    package::check_plugin_id(id, package::IdUse::Installed).map_err(|err| err.to_string())?;
    Ok(root.join(id))
}

fn list_installed(root: &Path) -> Vec<InstalledSideloadedPlugin> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(root) else {
        return out;
    };
    for entry in entries.flatten() {
        if !entry.file_type().map(|kind| kind.is_dir()).unwrap_or(false) {
            continue;
        }
        if let Some(plugin) = read_installed(&entry.path()) {
            out.push(plugin);
        }
    }
    out.sort_by(|left, right| left.manifest.name.cmp(&right.manifest.name));
    out
}

fn inspect_file(path: &Path, root: &Path) -> Result<(Vec<u8>, package::Inspected, bool), String> {
    let bytes = std::fs::read(path).map_err(|err| format!("Failed reading '{}': {err}", path.display()))?;
    let inspected = package::inspect(&bytes).map_err(|err| err.to_string())?;
    if let Some(reason) = host_api_block(&inspected.manifest) {
        return Err(format!("This package cannot be used with this RayCraft: {reason}."));
    }

    let existing = installed_dir(root, &inspected.manifest.id)?;
    let replaces_existing = match read_installed(&existing) {
        Some(installed) => {
            if installed.publisher_fingerprint != inspected.publisher_fingerprint {
                return Err(format!(
                    "'{}' is already installed from a different publisher key. Remove it before importing a package signed by another key.",
                    inspected.manifest.id
                ));
            }
            true
        }
        None => false,
    };

    if !app_version_satisfies(env!("CARGO_PKG_VERSION"), &inspected.manifest.min_app_version) {
        return Err(format!(
            "This package needs RayCraft {} or newer; this build is {}.",
            inspected.manifest.min_app_version,
            env!("CARGO_PKG_VERSION")
        ));
    }

    Ok((bytes, inspected, replaces_existing))
}

/// The installed version an import of `manifest` would replace, and whether the
/// import goes backwards. Reads the install state's version, which is what the
/// installer recorded, falling back to the installed manifest.
fn downgrade_info(root: &Path, manifest: &package::Manifest) -> (Option<String>, bool) {
    let Ok(dir) = installed_dir(root, &manifest.id) else {
        return (None, false);
    };
    let installed_version = std::fs::read_to_string(dir.join(STATE_FILE))
        .ok()
        .and_then(|text| serde_json::from_str::<InstalledState>(&text).ok())
        .map(|state| state.version)
        .or_else(|| installed_manifest(root, &manifest.id).map(|installed| installed.version));
    let downgrade = installed_version
        .as_deref()
        .map(|installed| is_downgrade(&manifest.version, installed))
        .unwrap_or(false);
    (installed_version, downgrade)
}

fn install_from_bytes(
    root: &Path,
    bytes: &[u8],
    inspected: &package::Inspected,
    passphrase: Option<&str>,
) -> Result<InstalledSideloadedPlugin, String> {
    let manifest = &inspected.manifest;
    let payload_zip = match &manifest.payload.seal {
        Some(_) => {
            let passphrase = passphrase
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or("This package is sealed; a passphrase is required.")?;
            package::unseal(bytes, inspected, passphrase).map_err(|err| err.to_string())?
        }
        // Unsealed packages carry the payload ZIP verbatim; the manifest hash
        // covers those exact bytes.
        None => read_unsealed_payload(bytes)?,
    };
    if package::sha256_hex(&payload_zip) != manifest.payload.sha256.to_ascii_lowercase() {
        return Err("Payload does not match the manifest hash.".to_string());
    }

    let staging = root.join(format!("{}.staging", manifest.id));
    if staging.exists() {
        std::fs::remove_dir_all(&staging)
            .map_err(|err| format!("Failed clearing '{}': {err}", staging.display()))?;
    }
    std::fs::create_dir_all(&staging)
        .map_err(|err| format!("Failed creating '{}': {err}", staging.display()))?;

    let write = || -> Result<(), String> {
        std::fs::write(staging.join(PACKAGE_FILE), bytes)
            .map_err(|err| format!("Failed writing package copy: {err}"))?;
        let manifest_bytes = serde_json::to_vec_pretty(manifest)
            .map_err(|err| format!("Failed serializing manifest: {err}"))?;
        std::fs::write(staging.join(MANIFEST_FILE), &manifest_bytes)
            .map_err(|err| format!("Failed writing manifest: {err}"))?;

        let payload_dir = staging.join(PAYLOAD_DIR);
        std::fs::create_dir_all(&payload_dir)
            .map_err(|err| format!("Failed creating payload dir: {err}"))?;
        package::extract_payload(&payload_zip, &payload_dir).map_err(|err| err.to_string())?;

        if let Some(seal) = &manifest.payload.seal {
            let passphrase = passphrase.unwrap_or("");
            let key = package::derive_seal_key(passphrase, seal).map_err(|err| err.to_string())?;
            let hex: String = key.iter().map(|byte| format!("{byte:02x}")).collect();
            write_private_file(&staging.join(KEY_FILE), hex.as_bytes())?;
        }

        let imported_at = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)
            .unwrap_or_else(|_| String::new());
        let state = InstalledState {
            publisher_fingerprint: inspected.publisher_fingerprint.clone(),
            imported_at: imported_at.clone(),
            version: manifest.version.clone(),
            sealed: manifest.payload.seal.is_some(),
        };
        let state_text = serde_json::to_string_pretty(&state)
            .map_err(|err| format!("Failed serializing install state: {err}"))?;
        write_private_file(&staging.join(STATE_FILE), state_text.as_bytes())
    };
    if let Err(err) = write() {
        let _ = std::fs::remove_dir_all(&staging);
        return Err(err);
    }

    let target = installed_dir(root, &manifest.id)?;
    let backup = root.join(format!("{}.old", manifest.id));
    if backup.exists() {
        let _ = std::fs::remove_dir_all(&backup);
    }
    if target.exists() {
        std::fs::rename(&target, &backup)
            .map_err(|err| format!("Failed replacing '{}': {err}", target.display()))?;
    }
    if let Err(err) = std::fs::rename(&staging, &target) {
        let _ = std::fs::rename(&backup, &target);
        return Err(format!("Failed installing '{}': {err}", target.display()));
    }
    let _ = std::fs::remove_dir_all(&backup);

    read_installed(&target).ok_or_else(|| "Installed package is unreadable after install.".to_string())
}

/// Payload bytes of an unsealed package: the manifest hash covers the raw
/// payload ZIP stored in `payload.bin`.
fn read_unsealed_payload(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|err| format!("Package archive is unreadable: {err}"))?;
    let mut entry = archive
        .by_name(package::PAYLOAD_ENTRY)
        .map_err(|_| "Package is missing its payload.".to_string())?;
    let mut out = Vec::new();
    std::io::Read::read_to_end(&mut entry, &mut out)
        .map_err(|err| format!("Failed reading payload: {err}"))?;
    Ok(out)
}

#[tauri::command]
pub async fn sideloaded_plugin_allowance<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
) -> Result<bool, String> {
    let root = root_dir(&app)?;
    Ok(read_settings(&root).allow_sideloaded_complex_plugins)
}

#[tauri::command]
pub async fn sideloaded_plugin_set_allowance<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    allow: bool,
) -> Result<bool, String> {
    let root = root_dir(&app)?;
    let _guard = settings_lock()
        .lock()
        .map_err(|_| "Plugin settings lock poisoned.".to_string())?;
    let mut settings = read_settings(&root);
    settings.allow_sideloaded_complex_plugins = allow;
    write_settings(&root, &settings)?;
    Ok(allow)
}

#[tauri::command]
pub async fn sideloaded_plugin_pick<R: tauri::Runtime>(
    _app: tauri::AppHandle<R>,
) -> Result<Option<String>, String> {
    let picked = tauri::async_runtime::spawn_blocking(|| {
        rfd::FileDialog::new()
            .add_filter("RayCraft plugin", &["dfplugin"])
            .pick_file()
    })
    .await
    .map_err(|err| format!("File picker failed: {err}"))?;
    Ok(picked.map(|path| path.to_string_lossy().to_string()))
}

#[tauri::command]
pub async fn sideloaded_plugin_inspect<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    path: String,
) -> Result<SideloadedInspect, String> {
    let root = root_dir(&app)?;
    let (_bytes, inspected, replaces_existing) = inspect_file(Path::new(&path), &root)?;
    Ok(inspect_result(&root, inspected, replaces_existing))
}

fn inspect_result(
    root: &Path,
    inspected: package::Inspected,
    replaces_existing: bool,
) -> SideloadedInspect {
    let (installed_version, downgrade) = if replaces_existing {
        downgrade_info(root, &inspected.manifest)
    } else {
        (None, false)
    };
    SideloadedInspect {
        manifest: inspected.manifest,
        publisher_fingerprint: inspected.publisher_fingerprint,
        sealed: inspected.sealed,
        replaces_existing,
        installed_version,
        downgrade,
    }
}

#[tauri::command]
pub async fn sideloaded_plugin_install<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    path: String,
    passphrase: Option<String>,
) -> Result<InstalledSideloadedPlugin, String> {
    let root = root_dir(&app)?;
    if !read_settings(&root).allow_sideloaded_complex_plugins {
        return Err("Sideloaded complex plugins are turned off in Settings → Plugins.".to_string());
    }
    let _guard = dir_lock()
        .lock()
        .map_err(|_| "Plugin install lock poisoned.".to_string())?;

    let (bytes, inspected, _replaces) = inspect_file(Path::new(&path), &root)?;
    let installed = install_from_bytes(&root, &bytes, &inspected, passphrase.as_deref())?;
    // Make a fresh package's encoder formats available without a restart, as long
    // as nothing has sliced yet: the engine registry is frozen by the first slice.
    crate::plugin_sideload_encoder::register_installed_encoders(&root);
    Ok(installed)
}

/// Opens a file through a sideloaded importer.
///
/// The dropped `File` arrives as a raw body (a scene can be tens of MB and JSON
/// numbers would double it), with the plugin id and file name in headers. Returns
/// the scene container the plugin wrote; the renderer parses it into geometry.
#[tauri::command]
pub async fn sideloaded_plugin_import_file<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    request: tauri::ipc::Request<'_>,
) -> Result<tauri::ipc::Response, String> {
    let bytes = match request.body() {
        tauri::ipc::InvokeBody::Raw(bytes) => bytes.clone(),
        tauri::ipc::InvokeBody::Json(_) => {
            return Err("sideloaded_plugin_import_file expects a raw binary body".to_string());
        }
    };

    let header = |name: &str| -> Result<String, String> {
        let value = request
            .headers()
            .get(name)
            .ok_or_else(|| format!("missing {name} header"))?;
        let text = value
            .to_str()
            .map_err(|error| format!("invalid {name} header: {error}"))?;
        Ok(percent_encoding::percent_decode_str(text)
            .decode_utf8()
            .map_err(|error| format!("invalid {name} header: {error}"))?
            .into_owned())
    };

    let id = header("x-plugin-id")?;
    let file_name = header("x-file-name")?;
    let root = root_dir(&app)?;
    let manifest = installed_manifest(&root, &id)
        .ok_or_else(|| format!("plugin '{id}' is not installed"))?;
    if !manifest
        .capabilities
        .contains(&package::Capability::FileType)
    {
        return Err(format!("plugin '{id}' does not declare fileType"));
    }

    let container = tauri::async_runtime::spawn_blocking(move || {
        crate::plugin_sideload_runtime::import_with_plugin(&root, &id, &manifest, &file_name, &bytes)
    })
    .await
    .map_err(|error| format!("import task failed: {error}"))??;

    Ok(tauri::ipc::Response::new(container))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SideloadedAsset {
    mime: String,
    data_url: String,
}

/// Reads one image out of an installed package's `payload/assets/` and returns it
/// as a data URL. Paths are relative to `assets/`; nothing outside that directory
/// is reachable, and only image types are served.
#[tauri::command]
pub async fn sideloaded_plugin_asset<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    id: String,
    asset_path: String,
) -> Result<SideloadedAsset, String> {
    let root = root_dir(&app)?;
    read_asset(&root, &id, &asset_path)
}

fn read_asset(root: &Path, id: &str, asset_path: &str) -> Result<SideloadedAsset, String> {
    let relative = sanitize_asset_path(asset_path)?;
    let base = installed_dir(root, id)?.join(PAYLOAD_DIR).join("assets");
    let base = base
        .canonicalize()
        .map_err(|_| format!("plugin '{id}' has no assets"))?;
    let path = base.join(&relative);
    let path = path
        .canonicalize()
        .map_err(|_| format!("asset '{asset_path}' not found"))?;
    if !path.starts_with(&base) {
        return Err("asset path escapes the package".to_string());
    }
    let metadata = std::fs::metadata(&path).map_err(|err| err.to_string())?;
    if !metadata.is_file() || metadata.len() > MAX_ASSET_BYTES {
        return Err(format!("asset '{asset_path}' is not a readable image under {MAX_ASSET_BYTES} bytes"));
    }
    let mime = image_mime(&path)
        .ok_or_else(|| format!("asset '{asset_path}' is not an image type this build serves"))?;
    let bytes = std::fs::read(&path).map_err(|err| err.to_string())?;
    use base64::Engine as _;
    Ok(SideloadedAsset {
        mime: mime.to_string(),
        data_url: format!(
            "data:{mime};base64,{}",
            base64::engine::general_purpose::STANDARD.encode(bytes)
        ),
    })
}

/// Relative segments only: no absolute path, no `.`/`..`, no hidden files.
fn sanitize_asset_path(input: &str) -> Result<PathBuf, String> {
    let trimmed = input.trim().replace('\\', "/");
    if trimmed.is_empty() || trimmed.len() > 240 {
        return Err("asset path must be 1..240 characters".to_string());
    }
    let mut out = PathBuf::new();
    for segment in trimmed.split('/') {
        if segment.is_empty() || segment.starts_with('.') {
            return Err("asset path may not contain empty, hidden or dot segments".to_string());
        }
        out.push(segment);
    }
    Ok(out)
}

fn image_mime(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match extension.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        _ => return None,
    })
}

/// The read permission of one installed plugin (Settings → Plugins switch).
#[tauri::command]
pub async fn plugin_read_permission_get<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    plugin_id: String,
    capability: Option<String>,
) -> Result<ReadPermissionView, String> {
    let root = root_dir(&app)?;
    installed_dir(&root, &plugin_id)?;
    Ok(permission_for(&root, &plugin_id, capability.as_deref().unwrap_or("sceneRead")))
}

/// Turns one plugin's read permission on or off. Off takes effect at the
/// plugin's next request, also inside a running job.
#[tauri::command]
pub async fn plugin_read_permission_set<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    plugin_id: String,
    granted: bool,
    capability: Option<String>,
) -> Result<ReadPermissionView, String> {
    let root = root_dir(&app)?;
    match capability {
        None => set_read_permission(&root, &plugin_id, granted),
        Some(name) => set_permission_for(&root, &plugin_id, &name, granted),
    }
}

#[tauri::command]
pub async fn sideloaded_plugin_list<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
) -> Result<Vec<InstalledSideloadedPlugin>, String> {
    let root = root_dir(&app)?;
    Ok(list_installed(&root))
}

#[tauri::command]
pub async fn sideloaded_plugin_remove<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    id: String,
    delete_data: Option<bool>,
) -> Result<SideloadedRemoval, String> {
    let root = root_dir(&app)?;
    let _guard = dir_lock()
        .lock()
        .map_err(|_| "Plugin install lock poisoned.".to_string())?;
    remove_plugin(&root, &id, delete_data.unwrap_or(false))
}

/// Removes the plugin, then (only when asked) its data. Data is kept unless
/// `delete_data`; a failure there leaves the plugin removed and says why.
fn remove_plugin(root: &Path, id: &str, delete_data: bool) -> Result<SideloadedRemoval, String> {
    remove_installed(root, id)?;
    forget_read_permission(root, id);
    if !delete_data {
        return Ok(SideloadedRemoval::default());
    }
    Ok(match remove_data(root, id) {
        Ok(data_deleted) => SideloadedRemoval {
            data_deleted,
            data_error: None,
        },
        Err(error) => {
            log::warn!("[plugin-sideload] {id}: plugin removed, data kept: {error}");
            SideloadedRemoval {
                data_deleted: false,
                data_error: Some(error),
            }
        }
    })
}

/// Deletes plugin `id`'s directory, and only when that is a real directory
/// directly under `root`: not a link or junction, and not anything an odd id
/// could resolve to outside the root.
fn remove_installed(root: &Path, id: &str) -> Result<(), String> {
    let dir = installed_dir(root, id)?;
    let Ok(metadata) = std::fs::symlink_metadata(&dir) else {
        return Ok(());
    };
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(format!("'{}' is not a plugin directory; nothing was removed.", dir.display()));
    }
    let canonical_root = root
        .canonicalize()
        .map_err(|err| format!("Failed resolving '{}': {err}", root.display()))?;
    let canonical_dir = dir
        .canonicalize()
        .map_err(|err| format!("Failed resolving '{}': {err}", dir.display()))?;
    if canonical_dir.parent() != Some(canonical_root.as_path()) {
        return Err(format!("'{}' is not inside the plugin directory; nothing was removed.", dir.display()));
    }
    std::fs::remove_dir_all(&dir).map_err(|err| format!("Failed removing '{}': {err}", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn version_comparison_accepts_equal_and_newer_builds() {
        assert!(version_at_least("0.3.0", "0.3.0"));
        assert!(version_at_least("0.4.0", "0.3.9"));
        assert!(version_at_least("1.0", "0.9.9"));
        assert!(!version_at_least("0.3.0", "0.4.0"));
        assert!(!version_at_least("0.3.0", "0.3.1"));
    }

    #[test]
    fn prerelease_suffix_is_ignored() {
        assert!(version_at_least("0.3.0-beta.4", "0.3.0"));
        assert!(!version_at_least("0.2.9-beta", "0.3.0"));
    }

    fn test_key(seed: u8) -> package::PluginSigningKey {
        package::signing_key_from_seed([seed; 32])
    }

    fn test_manifest(key: &package::PluginSigningKey, min_app_version: &str) -> package::Manifest {
        package::Manifest {
            format_version: package::FORMAT_VERSION,
            id: "alphabeta.test".to_string(),
            name: "Test Plugin".to_string(),
            version: "1.0.0".to_string(),
            vendor: package::Vendor {
                name: "AlphaBeta".to_string(),
                homepage: None,
            },
            min_app_version: min_app_version.to_string(),
            capabilities: vec![package::Capability::SlicerEncoder],
            entry: package::Entry {
                kind: package::EntryKind::Process,
                proto: package::PROTOCOL_VERSION,
                transport: package::Transport::Shm,
            },
            publisher: package::Publisher {
                key: package::publisher_key_for(key),
            },
            payload: package::PayloadRef {
                sha256: String::new(),
                bytes: 0,
                seal: None,
            },
            formats: vec![package::FormatDecl {
                id: "apf".to_string(),
                extensions: vec![".apf".to_string()],
                display_name: None,
                layers: None,
                requires_area_stats: false,
                multi_tank: false,
                format_versions: Vec::new(),
                file_extension_from_version: false,
            }],
            network: None,
            file_types: Vec::new(),
            printer_presets: Vec::new(),
            material_templates: Vec::new(),
            material_settings: Default::default(),
            job_metadata_payloads: Vec::new(),
            host_api: None,
            actions: None,
        }
    }

    fn test_package(seed: u8, passphrase: Option<&str>, min_app_version: &str) -> Vec<u8> {
        let key = test_key(seed);
        let mut files = BTreeMap::new();
        files.insert("bin/test/plugin".to_string(), b"#!/bin/sh\n".to_vec());
        let payload = package::build_payload_zip(&files).expect("payload");
        let manifest = test_manifest(&key, min_app_version);
        package::build_package(
            &manifest,
            &payload,
            passphrase,
            [9u8; 24],
            [8u8; 16],
            &key,
        )
        .expect("package")
    }

    fn temp_root(label: &str) -> PathBuf {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!("df-sideload-{label}-{stamp}"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("temp root");
        root
    }

    fn install(root: &Path, bytes: &[u8], passphrase: Option<&str>) -> Result<InstalledSideloadedPlugin, String> {
        let inspected = package::inspect(bytes).map_err(|err| err.to_string())?;
        install_from_bytes(root, bytes, &inspected, passphrase)
    }

    #[test]
    fn installs_a_sealed_package_and_records_it() {
        let root = temp_root("sealed");
        let bytes = test_package(5, Some("s3cret"), "0.1.0");
        let installed = install(&root, &bytes, Some("s3cret")).expect("install");

        assert_eq!(installed.manifest.id, "alphabeta.test");
        assert!(installed.sealed);
        assert!(!installed.publisher_fingerprint.is_empty());

        let dir = root.join("alphabeta.test");
        assert!(dir.join(PACKAGE_FILE).exists());
        assert!(dir.join(MANIFEST_FILE).exists());
        assert!(dir.join(STATE_FILE).exists());
        assert!(dir.join(KEY_FILE).exists());
        assert!(dir.join(PAYLOAD_DIR).join("bin/test/plugin").exists());
        assert!(!root.join("alphabeta.test.staging").exists());

        let listed = list_installed(&root);
        assert_eq!(listed.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn sealed_package_needs_its_passphrase() {
        let root = temp_root("passphrase");
        let bytes = test_package(5, Some("s3cret"), "0.1.0");

        assert!(install(&root, &bytes, None).is_err());
        assert!(install(&root, &bytes, Some("wrong")).is_err());
        assert!(!root.join("alphabeta.test").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_different_publisher_cannot_take_over_an_id() {
        let root = temp_root("pin");
        install(&root, &test_package(5, None, "0.1.0"), None).expect("first install");

        let impostor = test_package(6, None, "0.1.0");
        let temp_file = root.join("impostor.dfplugin");
        std::fs::write(&temp_file, &impostor).expect("write");
        let error = inspect_file(&temp_file, &root).expect_err("must refuse");
        assert!(error.contains("different publisher"), "unexpected: {error}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn reinstalling_the_same_publisher_replaces_the_directory() {
        let root = temp_root("replace");
        let first = test_package(5, None, "0.1.0");
        install(&root, &first, None).expect("first install");
        let marker = installed_dir(&root, "alphabeta.test").expect("dir").join("stale-marker");
        std::fs::write(&marker, b"x").expect("marker");

        install(&root, &first, None).expect("second install");
        assert!(!marker.exists(), "replacement must not keep stale files");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn presets_and_templates_survive_install() {
        use std::collections::BTreeMap;

        let key = test_key(5);
        let payload = package::build_payload_zip(&BTreeMap::new()).expect("payload");
        let manifest = package::Manifest {
            printer_presets: vec![serde_json::json!({ "presetId": "example.full-printer", "manufacturer": "Example", "name": "Echo Printer" })],
            material_templates: vec![serde_json::json!({ "name": "Echo Standard Resin" })],
            ..test_manifest(&key, "0.1.0")
        };
        let bytes = package::build_package(&manifest, &payload, None, [9u8; 24], [8u8; 16], &key)
            .expect("package");

        let root = temp_root("presets");
        install(&root, &bytes, None).expect("install");

        let installed = installed_manifest(&root, "alphabeta.test").expect("manifest");
        assert_eq!(installed.printer_presets.len(), 1);
        assert_eq!(installed.printer_presets[0]["presetId"], "example.full-printer");
        assert_eq!(installed.material_templates.len(), 1);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_package_needing_a_newer_app_is_refused() {
        let root = temp_root("minapp");
        let bytes = test_package(5, None, "99.0.0");
        let inspected = package::inspect(&bytes).expect("inspect");
        assert!(!version_at_least(env!("CARGO_PKG_VERSION"), &inspected.manifest.min_app_version));
        let temp_file = root.join("pkg.dfplugin");
        std::fs::write(&temp_file, &bytes).expect("write");
        let error = inspect_file(&temp_file, &root).expect_err("must refuse");
        assert!(error.contains("or newer"), "unexpected: {error}");
        let _ = std::fs::remove_dir_all(&root);
    }

    fn install_asset(root: &Path, plugin_id: &str, relative: &str, bytes: &[u8]) {
        let path = root.join(plugin_id).join(PAYLOAD_DIR).join("assets").join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("asset dir");
        std::fs::write(path, bytes).expect("asset");
    }

    #[test]
    fn serves_a_preset_image_as_a_data_url() {
        let root = temp_root("asset");
        install_asset(&root, "alphabeta.test", "printers/alpha.png", b"\x89PNG\r\n\x1a\n");

        let asset = read_asset(&root, "alphabeta.test", "printers/alpha.png").expect("asset");
        assert_eq!(asset.mime, "image/png");
        assert!(asset.data_url.starts_with("data:image/png;base64,"));

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn refuses_asset_paths_outside_the_package() {
        let root = temp_root("asset-escape");
        install_asset(&root, "alphabeta.test", "alpha.png", b"\x89PNG\r\n\x1a\n");
        std::fs::write(root.join("outside.png"), b"\x89PNG\r\n\x1a\n").expect("outside");

        for path in ["../outside.png", "printers/../../outside.png", "/etc/passwd", ".hidden.png", ""] {
            assert!(
                read_asset(&root, "alphabeta.test", path).is_err(),
                "'{path}' must be refused"
            );
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn refuses_assets_that_are_not_images() {
        let root = temp_root("asset-type");
        install_asset(&root, "alphabeta.test", "notes.txt", b"hello");
        assert!(read_asset(&root, "alphabeta.test", "notes.txt").is_err());
        assert!(read_asset(&root, "alphabeta.test", "missing.png").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    fn copy_tree(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).expect("copy target");
        for entry in std::fs::read_dir(from).expect("copy source").flatten() {
            let target = to.join(entry.file_name());
            if entry.file_type().expect("file type").is_dir() {
                copy_tree(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), &target).expect("copy file");
            }
        }
    }

    /// Starts the echo plugin for a network request and encodes two fixed RLE
    /// layers with the full plugin, both from installed folders under `root`.
    /// Writes `echo_network.json` and `kodiert/full_two_layers.exf` to `output`.
    fn start_echo_and_encode_full(root: &Path, output: &Path) {
        use crate::plugin_sideload_runtime as runtime;
        use dragonfruit_plugin_sdk as sdk;

        runtime::initialize(root.to_path_buf());
        let echo = runtime::handle_network_request(r#"{"pluginId":"example.echo","operation":"printer/status"}"#)
            .expect("echo routed");
        assert_eq!(echo.status, 200, "echo body: {}", echo.body);
        std::fs::write(output.join("echo_network.json"), echo.body.to_string()).expect("echo out");
        runtime::shutdown_all();

        let manifest = installed_manifest(root, "example.full").expect("full installed");
        let job = serde_json::to_value(dragonfruit_slicing_engine::types::SliceJobV3 {
            output_format: ".exf".to_string(),
            width_px: 4096,
            height_px: 2560,
            total_layers: 2,
            ..Default::default()
        })
        .expect("job json");
        let mut session =
            runtime::EncodeSession::start(root, "example.full", &manifest, ".exf", job, 2, 1024 * 1024)
                .expect("encode session");
        let layers: [&[(u32, u8)]; 2] = [&[(4096, 0), (12, 255)], &[(4108, 0)]];
        for (index, runs) in layers.iter().enumerate() {
            let mut wire = Vec::new();
            sdk::write_runs(runs.iter().copied(), &mut wire);
            session
                .send_layer(sdk::SlotKind::Rle, 0, index as u32, &wire)
                .expect("send layer");
        }
        let encoded_dir = output.join("kodiert");
        std::fs::create_dir_all(&encoded_dir).expect("encoded dir");
        let encoded = encoded_dir.join("full_two_layers.exf");
        session.finish(&encoded).expect("finish");
        let bytes = std::fs::read(&encoded).expect("read encoded");
        assert!(bytes.ends_with(b"layers=2"), "footer");

    }

    /// Release gate against frozen packages from an older build: every
    /// `*.dfplugin` in `DF_ALT_HOST_IN` goes through the real import path
    /// (`inspect_file` + `install_from_bytes`) into a temporary root, then the
    /// echo plugin answers a network request and the full plugin encodes two
    /// fixed RLE layers. The install directories and the encoded container are
    /// copied to `DF_ALT_HOST_OUT` so a script can hash and compare them across
    /// host versions. `DF_ALT_HOST_PASSPHRASE` unseals the packages.
    ///
    /// Ignored by default (it needs the frozen files); run it alone, because it
    /// points the process-wide runtime root at its temporary directory.
    #[test]
    #[ignore]
    fn alt_host_packages_install_start_and_encode() {
        use crate::plugin_sideload_runtime as runtime;
        use dragonfruit_plugin_sdk as sdk;

        let input = PathBuf::from(std::env::var("DF_ALT_HOST_IN").expect("DF_ALT_HOST_IN"));
        let output = PathBuf::from(std::env::var("DF_ALT_HOST_OUT").expect("DF_ALT_HOST_OUT"));
        let passphrase = std::env::var("DF_ALT_HOST_PASSPHRASE").ok();
        let _ = std::fs::remove_dir_all(&output);
        std::fs::create_dir_all(&output).expect("output dir");

        let root = temp_root("alt-host");
        let mut packages: Vec<PathBuf> = std::fs::read_dir(&input)
            .expect("input dir")
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().map(|ext| ext == "dfplugin").unwrap_or(false))
            .collect();
        packages.sort();
        assert!(!packages.is_empty(), "no .dfplugin in {}", input.display());

        let mut ids = Vec::new();
        for path in &packages {
            let (bytes, inspected, _) = inspect_file(path, &root).expect("inspect");
            let installed = install_from_bytes(&root, &bytes, &inspected, passphrase.as_deref())
                .unwrap_or_else(|err| panic!("install {}: {err}", path.display()));
            ids.push(installed.manifest.id.clone());
        }
        let listed: Vec<String> = list_installed(&root).into_iter().map(|p| p.manifest.id).collect();
        for id in &ids {
            assert!(listed.contains(id), "{id} missing from the list");
            copy_tree(&installed_dir(&root, id).expect("dir"), &output.join("installordner").join(id));
        }

        start_echo_and_encode_full(&root, &output);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Release gate for plugins that are already installed: copies an install
    /// folder of an older build (`DF_ALT_INSTALL_IN`, one subfolder per plugin
    /// id) into a temporary root, lists every plugin without a disabled reason,
    /// then starts echo and encodes with full. Results go to `DF_ALT_HOST_OUT`.
    ///
    /// Ignored by default (it needs the old install folder); run it alone, because
    /// it points the process-wide runtime root at its temporary directory.
    #[test]
    #[ignore]
    fn alt_install_folder_is_listed_startable_and_encodes() {
        let input = PathBuf::from(std::env::var("DF_ALT_INSTALL_IN").expect("DF_ALT_INSTALL_IN"));
        let output = PathBuf::from(std::env::var("DF_ALT_HOST_OUT").expect("DF_ALT_HOST_OUT"));
        let _ = std::fs::remove_dir_all(&output);
        std::fs::create_dir_all(&output).expect("output dir");

        let root = temp_root("alt-install");
        copy_tree(&input, &root);
        let listed = list_installed(&root);
        let mut ids: Vec<String> = listed.iter().map(|p| p.manifest.id.clone()).collect();
        ids.sort();
        assert_eq!(ids, ["example.echo", "example.full"], "both plugins listed");
        for plugin in &listed {
            assert_eq!(plugin.disabled_reason, None, "{} is disabled", plugin.manifest.id);
        }

        start_echo_and_encode_full(&root, &output);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An installed read plugin without running anything: manifest and state.
    fn fake_installed(root: &Path, id: &str, capabilities: &[&str], proto: u32, fingerprint: &str) {
        let dir = root.join(id);
        std::fs::create_dir_all(&dir).expect("dir");
        let mut manifest = crate::plugin_test_support::manifest(id, Vec::new());
        manifest.entry.proto = proto;
        manifest.host_api = Some(1);
        let mut json = serde_json::to_value(&manifest).expect("json");
        json["capabilities"] = serde_json::json!(capabilities);
        std::fs::write(dir.join(MANIFEST_FILE), serde_json::to_vec_pretty(&json).expect("bytes")).expect("manifest");
        let state = InstalledState {
            publisher_fingerprint: fingerprint.to_string(),
            imported_at: String::new(),
            version: "1.0.0".to_string(),
            sealed: false,
        };
        std::fs::write(dir.join(STATE_FILE), serde_json::to_vec(&state).expect("state")).expect("state");
    }

    #[test]
    fn mesh_requires_scene_in_both_orders_and_after_upgrade() {
        let root = temp_root("mesh-dependency");
        let id = "a.reader";
        let mesh = || permission_for(&root, id, "meshRead");
        fake_installed(&root, id, &["sceneRead"], 3, "fp");
        set_read_permission(&root, id, true).unwrap();
        fake_installed(&root, id, &["sceneRead", "meshRead"], 3, "fp");
        assert!(read_permitted(&root, id) && !mesh().granted);
        assert!(set_permission_for(&root, id, "meshRead", true).unwrap().granted);
        set_permission_for(&root, id, "meshRead", false).unwrap();
        assert!(read_permitted(&root, id) && !mesh().granted);
        set_permission_for(&root, id, "meshRead", true).unwrap();
        let both = read_settings(&root);
        let off = set_read_permission(&root, id, false).unwrap();
        assert!(!off.granted && off.revoked_because.is_none() && !mesh().granted);
        assert!(set_permission_for(&root, id, "meshRead", true).is_err());
        assert!(!read_settings(&root).read_permissions.contains_key(id));
        let mut legacy = both;
        legacy.read_permissions.get_mut(id).unwrap().capabilities.retain(|c| c == "meshRead");
        write_settings(&root, &legacy).unwrap();
        assert!(!mesh().granted && read_permission(&root, id).revoked_because.is_none());
        assert!(set_read_permission(&root, id, true).unwrap().granted);
        assert!(!mesh().granted);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn read_permission_is_off_by_default_and_bound_to_key_and_capabilities() {
        let root = temp_root("read-permission");
        fake_installed(&root, "a.reader", &["sceneRead"], 3, "fp-1");
        assert!(!read_permitted(&root, "a.reader"), "off by default");
        let view = read_permission(&root, "a.reader");
        assert!(view.applicable && !view.granted && view.capabilities == ["sceneRead"]);

        let view = set_read_permission(&root, "a.reader", true).expect("grant");
        assert!(view.granted);
        assert!(read_permitted(&root, "a.reader"));
        let stored = std::fs::read_to_string(root.join(SETTINGS_FILE)).expect("settings");
        assert!(stored.contains("fp-1") && stored.contains("readPermissions"), "{stored}");
        assert!(!root.join("a.reader").join(SETTINGS_FILE).exists(), "nothing in the plugin folder");
        assert!(!root.join(format!("{SETTINGS_FILE}.tmp")).exists(), "temporary file renamed");

        // The allowance switch keeps the permission.
        {
            let mut settings = read_settings(&root);
            settings.allow_sideloaded_complex_plugins = true;
            write_settings(&root, &settings).expect("write");
        }
        assert!(read_permitted(&root, "a.reader"));

        // Another key: off.
        fake_installed(&root, "a.reader", &["sceneRead"], 3, "fp-2");
        let view = read_permission(&root, "a.reader");
        assert_eq!((view.granted, view.revoked_because.as_deref()), (false, Some("keyChanged")));

        // Same key, new capability after an update: off.
        fake_installed(&root, "a.reader", &["sceneRead"], 3, "fp-1");
        assert!(read_permitted(&root, "a.reader"));
        fake_installed(&root, "a.reader", &["sceneRead", "meshRead"], 3, "fp-1");
        let view = read_permission(&root, "a.reader");
        assert!(view.granted);
        assert!(!permission_for(&root, "a.reader", "meshRead").granted);
        assert!(set_permission_for(&root, "a.reader", "meshRead", true).unwrap().granted);
        assert!(read_permitted(&root, "a.reader"));
        assert!(!set_permission_for(&root, "a.reader", "meshRead", false).unwrap().granted);
        assert!(read_permitted(&root, "a.reader"));

        // Withdraw deletes the entry; removal deletes it too.
        fake_installed(&root, "a.reader", &["sceneRead"], 3, "fp-1");
        set_read_permission(&root, "a.reader", false).expect("withdraw");
        assert!(read_settings(&root).read_permissions.is_empty());
        set_read_permission(&root, "a.reader", true).expect("grant");
        remove_plugin(&root, "a.reader", false).expect("remove");
        assert!(read_settings(&root).read_permissions.is_empty());
        assert!(!read_permitted(&root, "a.reader"));

        // A broken file is "everything off", never a panic.
        fake_installed(&root, "a.reader", &["sceneRead"], 3, "fp-1");
        set_read_permission(&root, "a.reader", true).expect("grant");
        std::fs::write(root.join(SETTINGS_FILE), b"{ not json").expect("break");
        assert!(!read_permitted(&root, "a.reader"));
        assert!(!read_settings(&root).allow_sideloaded_complex_plugins);

        // Nothing to switch for a plugin that does not read.
        fake_installed(&root, "a.encoder", &["slicerEncoder"], 2, "fp-1");
        assert!(!read_permission(&root, "a.encoder").applicable);
        assert!(set_read_permission(&root, "a.encoder", true).is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn host_api_is_enforced_for_protocol_3_only() {
        let key = test_key(5);
        let mut manifest = test_manifest(&key, "0.1.0");
        manifest.entry.proto = 3;
        manifest.capabilities = vec![package::Capability::SceneRead, package::Capability::MeshRead];
        manifest.host_api = Some(2);
        assert_eq!(startup_block(&manifest), None);
        manifest.host_api = Some(3);
        let reason = startup_block(&manifest).expect("hostApi 3 refused");
        assert!(reason.contains("hostApi 3") && reason.contains("newer RayCraft"), "{reason}");
        manifest.capabilities = vec![package::Capability::SceneRead];
        manifest.host_api = Some(1);
        assert_eq!(startup_block(&manifest), None);
        // beta.9 accepted protocol-2 manifests with any hostApi; they stay usable.
        manifest.entry.proto = 2;
        manifest.capabilities = vec![package::Capability::SlicerEncoder];
        manifest.host_api = Some(7);
        assert_eq!(startup_block(&manifest), None);

        // At import only a future hostApi is refused.
        let root = temp_root("host-api-import");
        let bytes = package_with(5, |m| {
            m.entry.proto = 3;
            m.capabilities = vec![package::Capability::SceneRead, package::Capability::MeshRead];
            m.host_api = Some(2);
        });
        inspect_path(&root, &bytes).expect("hostApi 2 accepted");
        let bytes = package_with(5, |m| {
            m.entry.proto = 3;
            m.capabilities = vec![package::Capability::SceneRead, package::Capability::MeshRead];
            m.host_api = Some(3);
        });
        let error = inspect_path(&root, &bytes).expect_err("refused");
        assert!(error.contains("cannot be used with this RayCraft") && error.contains("hostApi 3"), "{error}");
        let old = package_with(5, |m| {
            m.entry.proto = 2;
            m.host_api = Some(7);
        });
        inspect_path(&root, &old).expect("old manifest still importable");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_installed_folder_with_an_unknown_capability_stays_listed_with_a_reason() {
        let root = temp_root("unknown-capability");
        fake_installed(&root, "a.future", &["sceneRead", "printFarm"], 3, "fp-1");
        let listed = list_installed(&root);
        assert_eq!(listed.len(), 1);
        let reason = listed[0].disabled_reason.clone().expect("reason");
        assert!(reason.contains("'printFarm'"), "{reason}");
        assert!(installed_manifest(&root, "a.future").is_none(), "the runtime never starts it");
        assert!(!read_permitted(&root, "a.future"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn min_app_version_compares_pre_releases_only_when_it_names_one() {
        // Without a pre-release part: today's rule, every 0.4.0 beta qualifies.
        assert!(app_version_satisfies("0.4.0-beta.8", "0.4.0"));
        assert!(app_version_satisfies("0.4.0-beta.1", "0.4.0"));
        assert!(!app_version_satisfies("0.3.9", "0.4.0"));
        // With one: semver, numeric identifiers compared as numbers.
        assert!(!app_version_satisfies("0.4.0-beta.8", "0.4.0-beta.9"));
        assert!(app_version_satisfies("0.4.0-beta.9", "0.4.0-beta.9"));
        assert!(app_version_satisfies("0.4.0-beta.10", "0.4.0-beta.9"));
        assert!(app_version_satisfies("0.4.0", "0.4.0-beta.9"));
        assert!(app_version_satisfies("0.4.1-beta.1", "0.4.0-beta.9"));
        assert!(!app_version_satisfies("0.3.9", "0.4.0-beta.1"));
        // Unreadable: the old rule.
        assert_eq!(app_version_satisfies("0.4.0-beta.8", "0.4"), version_at_least("0.4.0-beta.8", "0.4"));
        assert_eq!(app_version_satisfies("0.4.0-beta.8", "x"), version_at_least("0.4.0-beta.8", "x"));
    }

    fn package_with(seed: u8, edit: impl FnOnce(&mut package::Manifest)) -> Vec<u8> {
        let key = test_key(seed);
        let mut files = BTreeMap::new();
        files.insert("bin/test/plugin".to_string(), b"#!/bin/sh\n".to_vec());
        let payload = package::build_payload_zip(&files).expect("payload");
        let mut manifest = test_manifest(&key, "0.1.0");
        edit(&mut manifest);
        package::build_package(&manifest, &payload, None, [9u8; 24], [8u8; 16], &key).expect("package")
    }

    fn inspect_path(root: &Path, bytes: &[u8]) -> Result<SideloadedInspect, String> {
        let temp_file = root.join("candidate.dfplugin");
        std::fs::write(&temp_file, bytes).expect("write");
        let (_bytes, inspected, replaces) = inspect_file(&temp_file, root)?;
        Ok(inspect_result(root, inspected, replaces))
    }

    #[test]
    fn inspect_reports_the_installed_version_and_a_downgrade() {
        let root = temp_root("downgrade");
        let fresh = inspect_path(&root, &package_with(5, |_| {})).expect("inspect");
        assert!(!fresh.replaces_existing && !fresh.downgrade && fresh.installed_version.is_none());

        install(&root, &package_with(5, |m| m.version = "1.2.0".to_string()), None).expect("install");
        let older = inspect_path(&root, &package_with(5, |m| m.version = "1.1.9".to_string())).expect("older");
        assert_eq!(older.installed_version.as_deref(), Some("1.2.0"));
        assert!(older.replaces_existing && older.downgrade);
        let same = inspect_path(&root, &package_with(5, |m| m.version = "1.2.0".to_string())).expect("same");
        assert!(!same.downgrade);
        let newer = inspect_path(&root, &package_with(5, |m| m.version = "1.3.0-rc.1".to_string())).expect("newer");
        assert!(!newer.downgrade);
        let pre = inspect_path(&root, &package_with(5, |m| m.version = "1.2.0-rc.1".to_string())).expect("pre");
        assert!(pre.downgrade, "1.2.0-rc.1 is older than 1.2.0");

        let json = serde_json::to_value(&older).expect("json");
        assert_eq!(json["installedVersion"], "1.2.0");
        assert_eq!(json["downgrade"], true);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn host_api_survives_install_and_an_old_manifest_keeps_its_bytes() {
        let root = temp_root("host-api");
        install(&root, &package_with(5, |m| m.host_api = Some(1)), None).expect("install");
        let installed = installed_manifest(&root, "alphabeta.test").expect("manifest");
        assert_eq!(installed.host_api, Some(1));
        let text = std::fs::read_to_string(root.join("alphabeta.test").join(MANIFEST_FILE)).expect("read");
        assert!(text.contains("\"hostApi\": 1"), "{text}");

        let plain = package_with(5, |_| {});
        let inspected = package::inspect(&plain).expect("inspect");
        install(&root, &plain, None).expect("reinstall");
        let written = std::fs::read(root.join("alphabeta.test").join(MANIFEST_FILE)).expect("read");
        assert_eq!(written, serde_json::to_vec_pretty(&inspected.manifest).expect("json"));
        assert!(!String::from_utf8_lossy(&written).contains("hostApi"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An installed manifest the import would refuse today: written by hand, as a
    /// beta.8 host might have left it.
    fn place_installed(root: &Path, dir_name: &str, edit: impl FnOnce(&mut package::Manifest)) {
        let key = test_key(5);
        let mut manifest = test_manifest(&key, "0.1.0");
        manifest.id = dir_name.to_string();
        edit(&mut manifest);
        let dir = root.join(dir_name);
        std::fs::create_dir_all(&dir).expect("dir");
        std::fs::write(dir.join(MANIFEST_FILE), serde_json::to_vec_pretty(&manifest).expect("json")).expect("manifest");
        let state = InstalledState {
            publisher_fingerprint: "ab".to_string(),
            imported_at: "2026-12-01T00:00:00Z".to_string(),
            version: manifest.version.clone(),
            sealed: false,
        };
        std::fs::write(dir.join(STATE_FILE), serde_json::to_string_pretty(&state).expect("state")).expect("state");
    }

    #[test]
    fn an_installed_plugin_outside_the_protocol_range_stays_listed_with_a_reason() {
        let root = temp_root("proto-range");
        place_installed(&root, "old.proto", |m| m.entry.proto = 1);
        place_installed(&root, "new.proto", |m| m.entry.proto = 99);
        place_installed(&root, "fine.proto", |_| {});

        let listed = list_installed(&root);
        assert_eq!(listed.len(), 3, "every installed plugin stays visible");
        for plugin in &listed {
            let reason = plugin.disabled_reason.as_deref();
            match plugin.manifest.id.as_str() {
                "fine.proto" => assert_eq!(reason, None),
                "old.proto" => assert!(reason.expect("reason").contains("protocol 1"), "{reason:?}"),
                "new.proto" => assert!(reason.expect("reason").contains("protocol 99"), "{reason:?}"),
                other => panic!("unexpected {other}"),
            }
        }
        let fine = serde_json::to_value(listed.iter().find(|p| p.manifest.id == "fine.proto").expect("fine"))
            .expect("json");
        assert!(fine.get("disabledReason").is_none(), "absent when the plugin runs");

        // A later host speaking protocol 3 would start a protocol-2 plugin.
        let fine_manifest = installed_manifest(&root, "fine.proto").expect("manifest");
        assert_eq!(startup_block_within(&fine_manifest, package::MIN_PROTOCOL_VERSION, 3), None);
        let old_manifest = installed_manifest(&root, "old.proto").expect("manifest");
        assert!(startup_block_within(&old_manifest, package::MIN_PROTOCOL_VERSION, 3).is_some());

        assert!(remove_installed(&root, "old.proto").is_ok());
        assert!(!root.join("old.proto").exists());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn removal_only_deletes_a_direct_plugin_directory() {
        let base = temp_root("remove");
        let root = base.join("plugins-sideloaded");
        std::fs::create_dir_all(&root).expect("root");
        std::fs::write(base.join("keep.txt"), b"app data").expect("sibling");
        place_installed(&root, "alphabeta.test", |_| {});

        for id in ["..", ".", "", "con", "nul.x", "a/b", "..\\", "trailing."] {
            assert!(remove_installed(&root, id).is_err(), "'{id}' must be refused");
        }
        assert!(root.exists() && base.join("keep.txt").exists(), "nothing above the plugin root goes");
        assert!(root.join("alphabeta.test").exists());

        // A file where a plugin directory would be is not removed either.
        std::fs::write(root.join("stray"), b"x").expect("stray");
        assert!(remove_installed(&root, "stray").is_err());
        assert!(root.join("stray").exists());

        // Unusual but harmless ids an older build may have installed stay usable.
        for id in [".hidden", "x.old", "x.staging"] {
            place_installed(&root, id, |_| {});
        }
        let listed: Vec<String> = list_installed(&root).into_iter().map(|p| p.manifest.id).collect();
        for id in [".hidden", "x.old", "x.staging", "alphabeta.test"] {
            assert!(listed.iter().any(|l| l == id), "{id} must be listed: {listed:?}");
            remove_installed(&root, id).unwrap_or_else(|err| panic!("remove {id}: {err}"));
            assert!(!root.join(id).exists(), "{id} removed");
        }
        assert!(remove_installed(&root, "not.installed").is_ok(), "missing is not an error");
        assert!(base.join("keep.txt").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// `<base>/plugins-sideloaded` and `<base>/plugin-data`, as in the app data dir.
    fn app_data_layout(label: &str) -> (PathBuf, PathBuf) {
        let base = temp_root(label);
        let root = base.join(DIR_NAME);
        std::fs::create_dir_all(&root).expect("root");
        (base, root)
    }

    fn write_data(root: &Path, id: &str) -> PathBuf {
        let dir = ensure_data_dir(root, id).expect("data dir");
        std::fs::write(dir.join("history.json"), b"[1,2,3]").expect("data file");
        dir
    }

    fn listed_has_data(root: &Path, id: &str) -> bool {
        list_installed(root)
            .into_iter()
            .find(|plugin| plugin.manifest.id == id)
            .map(|plugin| plugin.has_data)
            .expect("listed")
    }

    #[test]
    fn plugin_data_survives_update_reinstall_and_downgrade() {
        let (base, root) = app_data_layout("data-update");
        install(&root, &package_with(5, |m| m.version = "1.0.0".into()), None).expect("install");
        assert!(!listed_has_data(&root, "alphabeta.test"), "no data yet");
        let data = write_data(&root, "alphabeta.test");
        assert_eq!(data, base.join(DATA_DIR_NAME).join("alphabeta.test"));
        assert!(data.is_absolute());
        assert!(listed_has_data(&root, "alphabeta.test"));

        for version in ["1.1.0", "1.1.0", "0.9.0"] {
            install(&root, &package_with(5, |m| m.version = version.into()), None).expect("reinstall");
            assert_eq!(std::fs::read(data.join("history.json")).expect("data kept"), b"[1,2,3]", "{version}");
        }
        let json = serde_json::to_value(&list_installed(&root)[0]).expect("json");
        assert_eq!(json["hasData"], true);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn removal_keeps_data_unless_asked_and_deletes_only_that_dir() {
        let (base, root) = app_data_layout("data-remove");
        let bytes = package_with(5, |_| {});
        install(&root, &bytes, None).expect("install");
        let data = write_data(&root, "alphabeta.test");
        let other = write_data(&root, "other.plugin");
        std::fs::write(base.join("keep.txt"), b"app data").expect("sibling");

        let kept = remove_plugin(&root, "alphabeta.test", false).expect("remove");
        assert!(!kept.data_deleted && kept.data_error.is_none());
        assert!(!root.join("alphabeta.test").exists());
        assert!(data.join("history.json").exists(), "kept by default");

        install(&root, &bytes, None).expect("install again");
        assert!(listed_has_data(&root, "alphabeta.test"), "data is found again after reinstall");
        let deleted = remove_plugin(&root, "alphabeta.test", true).expect("remove");
        assert!(deleted.data_deleted && deleted.data_error.is_none(), "{deleted:?}");
        assert!(!data.exists() && !root.join("alphabeta.test").exists());
        assert!(other.join("history.json").exists() && base.join("keep.txt").exists());
        assert!(base.join(DATA_DIR_NAME).is_dir() && root.is_dir());

        // Nothing installed and no data: still fine.
        let none = remove_plugin(&root, "alphabeta.test", true).expect("remove missing");
        assert!(!none.data_deleted && none.data_error.is_none());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn dangerous_ids_never_reach_the_data_dir() {
        let (base, root) = app_data_layout("data-ids");
        write_data(&root, "alphabeta.test");
        std::fs::write(base.join("keep.txt"), b"app data").expect("sibling");
        for id in ["..", ".", "", "con", "a/b", "..\\", "trailing.", "../plugins-sideloaded"] {
            assert!(data_dir(&root, id).is_err(), "'{id}' must be refused");
            assert!(ensure_data_dir(&root, id).is_err(), "'{id}' must be refused");
            assert!(remove_plugin(&root, id, true).is_err(), "'{id}' must be refused");
        }
        assert!(base.join("keep.txt").exists() && root.is_dir());
        assert!(base.join(DATA_DIR_NAME).join("alphabeta.test").join("history.json").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    /// A directory link: a junction on Windows (no admin rights needed), a
    /// symlink elsewhere.
    fn link_dir(link: &Path, target: &Path) {
        #[cfg(windows)]
        {
            let status = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .stdout(std::process::Stdio::null())
                .status()
                .expect("mklink");
            assert!(status.success(), "mklink /J failed");
        }
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).expect("symlink");
    }

    #[test]
    fn deleting_data_follows_no_link_or_junction() {
        let (base, root) = app_data_layout("data-junction");
        let outside = base.join("outside");
        std::fs::create_dir_all(outside.join("deep")).expect("outside");
        std::fs::write(outside.join("precious.txt"), b"keep me").expect("file");
        std::fs::write(outside.join("deep").join("more.txt"), b"keep me too").expect("file");

        // A junction inside the data dir goes as a link; its target stays whole.
        install(&root, &package_with(5, |_| {}), None).expect("install");
        let data = write_data(&root, "alphabeta.test");
        link_dir(&data.join("linked"), &outside);
        assert!(data.join("linked").join("precious.txt").exists(), "link works");
        let removal = remove_plugin(&root, "alphabeta.test", true).expect("remove");
        assert!(removal.data_deleted, "{removal:?}");
        assert!(!data.exists());
        assert_eq!(std::fs::read(outside.join("precious.txt")).expect("target kept"), b"keep me");
        assert_eq!(std::fs::read(outside.join("deep").join("more.txt")).expect("target kept"), b"keep me too");

        // The data dir itself a junction: not deleted, the plugin still removed.
        install(&root, &package_with(5, |_| {}), None).expect("install");
        link_dir(&data, &outside);
        assert!(listed_has_data(&root, "alphabeta.test"));
        let removal = remove_plugin(&root, "alphabeta.test", true).expect("plugin removed");
        assert!(!removal.data_deleted);
        assert!(removal.data_error.as_deref().unwrap_or("").contains("not deleted"), "{removal:?}");
        assert!(!root.join("alphabeta.test").exists(), "plugin is gone");
        assert!(outside.join("precious.txt").exists() && outside.join("deep").join("more.txt").exists());
        // Unlink only (remove_dir on a junction removes the link), then clean up.
        std::fs::remove_dir(&data).expect("unlink");
        assert!(outside.join("precious.txt").exists());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn a_data_dir_that_cannot_be_created_is_reported_not_fatal() {
        let (base, root) = app_data_layout("data-blocked");
        // A file where plugin-data should be.
        std::fs::write(base.join(DATA_DIR_NAME), b"in the way").expect("blocker");
        assert!(ensure_data_dir(&root, "alphabeta.test").is_err());
        install(&root, &package_with(5, |_| {}), None).expect("install unaffected");
        assert!(!listed_has_data(&root, "alphabeta.test"));
        // No data dir to delete: the removal just succeeds.
        let removal = remove_plugin(&root, "alphabeta.test", true).expect("removed");
        assert!(!removal.data_deleted && removal.data_error.is_none(), "{removal:?}");
        assert!(base.join(DATA_DIR_NAME).is_file());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn paths_are_only_built_from_safe_ids() {
        let root = temp_root("id-paths");
        assert!(installed_dir(&root, "..").is_err());
        assert!(installed_dir(&root, "x.old").is_ok());
        assert!(installed_manifest(&root, "..").is_none());
        assert!(read_asset(&root, "..", "a.png").is_err());
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn allowance_round_trips_and_defaults_off() {
        let root = temp_root("allowance");
        assert!(!read_settings(&root).allow_sideloaded_complex_plugins);
        write_settings(
            &root,
            &Settings {
                allow_sideloaded_complex_plugins: true,
                ..Default::default()
            },
        )
        .expect("write");
        assert!(read_settings(&root).allow_sideloaded_complex_plugins);
        let _ = std::fs::remove_dir_all(&root);
    }
}
