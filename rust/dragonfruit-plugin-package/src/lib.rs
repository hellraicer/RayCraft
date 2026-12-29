//! `.dfplugin` package parsing, verification and sealing.
//!
//! The format is specified in `docs/dev/plugins-sideloaded.md`. In short: a ZIP
//! holding a plaintext signed manifest, a detached Ed25519 signature over that
//! manifest's exact bytes, and an AEAD-sealed payload ZIP.
//!
//! The manifest is plaintext so the import UI can show publisher, capabilities
//! and app range *before* asking for a key. The payload is the only part that is
//! sealed, and the seal is distribution control, not DRM.
//!
//! Licensed **MIT OR Apache-2.0**: a vendor's packaging tool links this crate to
//! write the format, so it must not drag AGPL terms into their build. It contains
//! no host code — only the format, its verification and its sealing.

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::path::Path;

use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{Key, XChaCha20Poly1305, XNonce};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const FORMAT_VERSION: u32 = 1;
/// Wire protocol the host speaks to the plugin process. Owned by the SDK so the
/// two cannot drift; re-exported here because the manifest validates against it.
pub use dragonfruit_plugin_sdk::PROTOCOL_VERSION;
/// Oldest wire protocol the host still speaks. Protocol 1 had another ring
/// layout, so a protocol-1 package cannot run on this host.
pub const MIN_PROTOCOL_VERSION: u32 = 2;
/// The manifest and the wire must name the same capabilities and transports, so
/// they are one definition rather than two that drift.
pub use dragonfruit_plugin_sdk::{Capability, Transport};

pub const MANIFEST_ENTRY: &str = "dfplugin.json";
pub const SIGNATURE_ENTRY: &str = "signature.ed25519";
pub const PAYLOAD_ENTRY: &str = "payload.bin";

const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
const MAX_PAYLOAD_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_PAYLOAD_FILE_BYTES: u64 = 512 * 1024 * 1024;
/// Payload roots a package may ship. Anything else is a packaging mistake or an
/// attempt to drop files somewhere the host does not expect.
const ALLOWED_PAYLOAD_ROOTS: &[&str] = &["bin/", "lib/", "assets/"];
const ALLOWED_PAYLOAD_FILES: &[&str] = &["README.md"];

const NONCE_BYTES: usize = 24;
const KEY_BYTES: usize = 32;
const SALT_BYTES: usize = 16;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum EntryKind {
    Process,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Vendor {
    pub name: String,
    #[serde(default)]
    pub homepage: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub kind: EntryKind,
    pub proto: u32,
    #[serde(default = "default_transport")]
    pub transport: Transport,
}

fn default_transport() -> Transport {
    Transport::Shm
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Publisher {
    /// Base64 Ed25519 public key. Trust on first use: the host pins a
    /// fingerprint per plugin id and refuses a silent key change.
    pub key: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Seal {
    pub alg: String,
    pub kdf: String,
    pub salt: String,
    pub m: u32,
    pub t: u32,
    pub p: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PayloadRef {
    pub sha256: String,
    pub bytes: u64,
    #[serde(default)]
    pub seal: Option<Seal>,
}

/// What the encoder wants per layer. RLE is the cheap path: the engine already
/// rasterises to runs and a run stream is far smaller than a PNG of the same
/// layer. PNG stays the default for formats that need pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LayerKind {
    Png,
    Rle,
    /// One byte per pixel, at the job's source resolution.
    #[serde(rename = "mask")]
    RawMask,
}

/// One selectable output version of a format. `id` is the value stored in a
/// printer profile's `display.formatVersion`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormatVersionDecl {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub is_default: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormatDecl {
    pub id: String,
    pub extensions: Vec<String>,
    #[serde(default)]
    pub display_name: Option<String>,
    #[serde(default)]
    pub layers: Option<LayerKind>,
    /// Ask the engine for per-layer connected-component area stats. Batch encodes
    /// receive them in the job; a streaming mask or RLE session does not have them.
    #[serde(default)]
    pub requires_area_stats: bool,
    /// The format can carry more than one material, which is what makes the printer
    /// profile's Material Mode control meaningful for it.
    #[serde(default)]
    pub multi_tank: bool,
    /// Output versions the printer profile's Format Version dropdown offers.
    #[serde(default)]
    pub format_versions: Vec<FormatVersionDecl>,
    /// When true the selected version is used as the output file extension (e.g.
    /// `exf` / `exm` for one container with two layouts).
    #[serde(default)]
    pub file_extension_from_version: bool,
}

impl FormatDecl {
    pub fn layer_kind(&self) -> LayerKind {
        self.layers.unwrap_or(LayerKind::Png)
    }
}

/// The operation names a declared network mode uses. Every field is optional and
/// falls back to the canonical name, so a package that follows the protocol
/// declares nothing but its mode.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NetworkOperationsDecl {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub connect: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discover: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub materials: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub materials_edit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub printer_data: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webcam_info: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plates_list: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pause: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub resume: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cancel: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delete_plate: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub emergency_stop: Option<String>,
    /// Chunked upload: `begin`, `chunk`, `end` phases on one operation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upload: Option<String>,
}

impl NetworkOperationsDecl {
    /// The operation name for `key`, or the protocol's canonical name.
    pub fn resolve(&self, key: &str) -> String {
        let declared = match key {
            "connect" => &self.connect,
            "discover" => &self.discover,
            "materials" => &self.materials,
            "materialsEdit" => &self.materials_edit,
            "printerData" => &self.printer_data,
            "status" => &self.status,
            "webcamInfo" => &self.webcam_info,
            "platesList" => &self.plates_list,
            "start" => &self.start,
            "pause" => &self.pause,
            "resume" => &self.resume,
            "cancel" => &self.cancel,
            "deletePlate" => &self.delete_plate,
            "emergencyStop" => &self.emergency_stop,
            "upload" => &self.upload,
            _ => &None,
        };
        declared
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .unwrap_or(key)
            .to_string()
    }

    fn overrides(&self) -> [(&'static str, &Option<String>); 15] {
        [
            ("connect", &self.connect),
            ("discover", &self.discover),
            ("materials", &self.materials),
            ("materialsEdit", &self.materials_edit),
            ("printerData", &self.printer_data),
            ("status", &self.status),
            ("webcamInfo", &self.webcam_info),
            ("platesList", &self.plates_list),
            ("start", &self.start),
            ("pause", &self.pause),
            ("resume", &self.resume),
            ("cancel", &self.cancel),
            ("deletePlate", &self.delete_plate),
            ("emergencyStop", &self.emergency_stop),
            ("upload", &self.upload),
        ]
    }
}

/// Per-format material settings the package declares, in the same schema compiled
/// plugins hand the material pane: tabs, sections, cards and fields, or a
/// differential object (`$inherit`) that starts from another mode.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct MaterialSettingsDecl {
    /// Output format (`.exf`) to a standalone settings contract.
    pub by_output: BTreeMap<String, serde_json::Value>,
    /// Output format to settings mode (`default`, `twostage`, …) to a contract or a
    /// differential object.
    pub by_output_and_mode: BTreeMap<String, BTreeMap<String, serde_json::Value>>,
}

/// How the monitor panel should treat a slow or flaky printer. Mirrors
/// `PluginMonitoringUiPolicy`; every field is optional and the UI applies its own
/// default for the ones left out.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NetworkMonitoringDecl {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub busy_response_grace_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inconclusive_reachability_max_polls: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub supports_webcam_stream_slot_reset: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webcam_max_consecutive_timeouts: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webcam_timeout_cooldown_ms: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub webcam_failure_cooldown_ms: Option<u32>,
}

/// On-device material listing and editing for a declared mode. The fields are the
/// same model compiled plugins build in TypeScript (`RemoteMaterialPrimaryField`):
/// the host renders the edit dialog from them and sends the draft back unchanged.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteMaterialsDecl {
    pub primary_fields: Vec<serde_json::Value>,
    #[serde(default)]
    pub basic_sections: Vec<serde_json::Value>,
    #[serde(default)]
    pub advanced_sections: Vec<serde_json::Value>,
}

/// A scene payload the host bakes into the job metadata when a settings path asks
/// for it. Mirrors `PluginJobMetadataPayloadDefinition` on the renderer side; the
/// host implements the kinds it knows and skips the rest.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobMetadataPayloadDecl {
    pub setting_path: String,
    pub payload_path: String,
    pub payload: String,
}

/// A network backend the package hosts. The renderer turns this into the same
/// adapter shape the compiled plugins register: the mode shows up in the printer
/// profile's Network Support list and every panel calls `plugin_network_request`
/// with the declared operation names.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkDecl {
    /// The plugin that answers the operations. Must be this manifest's id: a
    /// package cannot route the UI's calls to another plugin's handler.
    pub plugin_id: String,
    /// Lowercase slug stored in a printer profile's `networkSupport`.
    pub mode: String,
    /// Shown in the Network Support list. Defaults to the manifest name.
    #[serde(default)]
    pub display_name: Option<String>,
    /// `*.local` names the discovery panel tries before it scans the subnet.
    #[serde(default)]
    pub hostnames: Vec<String>,
    #[serde(default)]
    pub operations: NetworkOperationsDecl,
    /// Presence turns on on-device material listing; the fields also turn on editing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote_materials: Option<RemoteMaterialsDecl>,
    /// Monitor panel timing for a backend whose printer answers slowly.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub monitoring: Option<NetworkMonitoringDecl>,
}

impl NetworkDecl {
    pub fn resolved_display_name<'a>(&'a self, manifest: &'a Manifest) -> &'a str {
        self.display_name.as_deref().unwrap_or(&manifest.name)
    }
}

/// An extension the package can open. Declared here, not discovered at runtime:
/// the host matches a dropped file by extension before it starts anything.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileTypeDecl {
    /// Lowercase, leading dot.
    pub extension: String,
    pub display_name: String,
    /// True when the payload is a scene (models, supports, transforms) rather
    /// than a single mesh.
    #[serde(default)]
    pub is_scene_file: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub format_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    pub vendor: Vendor,
    pub min_app_version: String,
    pub capabilities: Vec<Capability>,
    pub entry: Entry,
    pub publisher: Publisher,
    pub payload: PayloadRef,
    #[serde(default)]
    pub formats: Vec<FormatDecl>,
    #[serde(default)]
    pub network: Option<NetworkDecl>,
    #[serde(default)]
    pub file_types: Vec<FileTypeDecl>,
    /// Printer presets and material templates the package contributes. Opaque
    /// here on purpose: the host stores them and the renderer normalises them with
    /// the same code the simple-plugin tier uses, so there is one validator.
    #[serde(default)]
    pub printer_presets: Vec<serde_json::Value>,
    #[serde(default)]
    pub material_templates: Vec<serde_json::Value>,
    /// Material pane schema per output format; see [`MaterialSettingsDecl`].
    #[serde(default)]
    pub material_settings: MaterialSettingsDecl,
    /// Scene data the host bakes into a job when a settings path asks for it.
    #[serde(default)]
    pub job_metadata_payloads: Vec<JobMetadataPayloadDecl>,
    /// Lowest host interface level the package needs (read contract v1 = 1).
    /// Optional and, in this build, only carried and reported, not enforced.
    /// Left out of the JSON when absent, so older manifests keep their bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host_api: Option<u32>,
    /// Actions contract v2: the plugin's menu with typed options. Opaque here
    /// and never a reason to refuse a package; the host checks it with
    /// [`actions_menu`] and hides the menu when it is unusable. Older hosts
    /// ignore the field. Left out of the JSON when absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actions: Option<serde_json::Value>,
}

/// The checked menu of `manifest.actions` for a host serving
/// `host_features`. `None` without the field; `Some(Err)` when it is unusable
/// (`actions-manifest-invalid`): show no menu, keep the package.
pub fn actions_menu(
    manifest: &Manifest,
    host_features: &[&str],
) -> Option<Result<dragonfruit_plugin_sdk::actions::Menu, Vec<String>>> {
    let actions = manifest.actions.as_ref()?;
    let capabilities: Vec<&str> = manifest
        .capabilities
        .iter()
        .map(|capability| match capability {
            Capability::SceneRead => "sceneRead",
            Capability::MeshRead => "meshRead",
            _ => "",
        })
        .filter(|name| !name.is_empty())
        .collect();
    Some(dragonfruit_plugin_sdk::actions::parse_menu(actions, &capabilities, host_features))
}

/// A package whose manifest parsed and whose signature verified. The payload is
/// still sealed here; `unseal` is the step that needs the passphrase.
#[derive(Debug, Clone)]
pub struct Inspected {
    pub manifest: Manifest,
    /// Hex SHA-256 of the publisher key — what the UI shows for comparison and
    /// what the host pins per plugin id.
    pub publisher_fingerprint: String,
    pub sealed: bool,
}

#[derive(Debug)]
pub enum PackageError {
    Io(String),
    Zip(String),
    Json(String),
    Unsupported(String),
    Invalid(String),
    /// The manifest asks for a capability this build does not know.
    UnknownCapability(String),
    SignatureInvalid,
    Sealed,
    WrongKey,
    HashMismatch,
}

impl std::fmt::Display for PackageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(detail) => write!(f, "I/O error: {detail}"),
            Self::Zip(detail) => write!(f, "Package archive is not a readable ZIP: {detail}"),
            Self::Json(detail) => write!(f, "Manifest is not valid JSON: {detail}"),
            Self::Unsupported(detail) => write!(f, "Unsupported: {detail}"),
            Self::Invalid(detail) => write!(f, "Invalid package: {detail}"),
            Self::UnknownCapability(name) => write!(
                f,
                "Unsupported capability '{name}': this RayCraft build does not know it; the package needs a newer RayCraft"
            ),
            Self::SignatureInvalid => write!(f, "Manifest signature does not verify"),
            Self::Sealed => write!(f, "Package is sealed; a passphrase is required"),
            Self::WrongKey => write!(f, "Passphrase does not unseal this package"),
            Self::HashMismatch => write!(f, "Payload hash does not match the manifest"),
        }
    }
}

impl std::error::Error for PackageError {}

fn zip_err(err: zip::result::ZipError) -> PackageError {
    PackageError::Zip(err.to_string())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn read_entry<R: Read + std::io::Seek>(
    archive: &mut zip::ZipArchive<R>,
    name: &str,
    max_bytes: u64,
) -> Result<Vec<u8>, PackageError> {
    let mut file = archive
        .by_name(name)
        .map_err(|_| PackageError::Invalid(format!("missing {name}")))?;
    if file.size() > max_bytes {
        return Err(PackageError::Invalid(format!("{name} is too large")));
    }
    let mut out = Vec::with_capacity(file.size() as usize);
    file.read_to_end(&mut out)
        .map_err(|err| PackageError::Io(err.to_string()))?;
    Ok(out)
}

fn decode_key(manifest: &Manifest) -> Result<VerifyingKey, PackageError> {
    let raw = base64::engine::general_purpose::STANDARD
        .decode(manifest.publisher.key.trim())
        .map_err(|_| PackageError::Invalid("publisher key is not base64".to_string()))?;
    let bytes: [u8; 32] = raw
        .try_into()
        .map_err(|_| PackageError::Invalid("publisher key must be 32 bytes".to_string()))?;
    VerifyingKey::from_bytes(&bytes)
        .map_err(|_| PackageError::Invalid("publisher key is not a valid Ed25519 key".to_string()))
}

/// One settings contract: keys stay within the format charset and the value is a
/// JSON object small enough that a manifest still reads as a manifest.
fn validate_material_settings_entry(
    output: &str,
    source: &serde_json::Value,
) -> Result<(), PackageError> {
    let format = output.trim();
    if format.is_empty()
        || format.len() > 32
        || !format.chars().all(|ch| {
            ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '.' | '-' | '_')
        })
    {
        return Err(PackageError::Invalid(format!(
            "materialSettings output '{output}' may only contain a-z, 0-9, '.', '-' and '_'"
        )));
    }
    if !source.is_object() {
        return Err(PackageError::Invalid(format!(
            "materialSettings['{format}'] must be a JSON object"
        )));
    }
    if source.to_string().len() > 128 * 1024 {
        return Err(PackageError::Invalid(format!(
            "materialSettings['{format}'] is larger than 128 KiB"
        )));
    }
    Ok(())
}

/// `proto` lies in `min..=max`. Takes the bounds so a test can show what a
/// later host (say protocol 3) would accept.
pub fn protocol_in_range(proto: u32, min: u32, max: u32) -> bool {
    (min..=max).contains(&proto)
}

/// The protocol check the host applies at import and before every start.
pub fn check_protocol(proto: u32) -> Result<(), PackageError> {
    check_protocol_within(proto, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION)
}

/// [`check_protocol`] with explicit bounds.
pub fn check_protocol_within(proto: u32, min: u32, max: u32) -> Result<(), PackageError> {
    if protocol_in_range(proto, min, max) {
        return Ok(());
    }
    let known = if min == max {
        format!("{max}")
    } else {
        format!("{min} to {max}")
    };
    Err(PackageError::Unsupported(format!(
        "protocol {proto} (this build speaks protocol {known})"
    )))
}

/// `hostApi` level a manifest's capabilities need: `sceneRead` 1, `meshRead` 2
/// (read contract v1). `None` when it reads nothing.
pub fn required_host_api(manifest: &Manifest) -> Option<u32> {
    if manifest.capabilities.contains(&Capability::MeshRead) {
        Some(dragonfruit_plugin_sdk::read::HOST_API_MESH_READ)
    } else if manifest.capabilities.contains(&Capability::SceneRead) {
        Some(dragonfruit_plugin_sdk::read::HOST_API_SCENE_READ)
    } else {
        None
    }
}

/// Protocol-3 read capabilities: `entry.proto` 3 or later, `meshRead` only
/// together with `sceneRead`, and a `hostApi` that covers them.
fn check_read_capabilities(manifest: &Manifest) -> Result<(), PackageError> {
    let Some(needed) = required_host_api(manifest) else {
        return Ok(());
    };
    if manifest.entry.proto < 3 {
        return Err(PackageError::Invalid(
            "sceneRead/meshRead need entry.proto 3: protocol 2 has no read jobs".to_string(),
        ));
    }
    if manifest.capabilities.contains(&Capability::MeshRead)
        && !manifest.capabilities.contains(&Capability::SceneRead)
    {
        return Err(PackageError::Invalid(
            "meshRead needs sceneRead: a mesh is asked for at a scene revision".to_string(),
        ));
    }
    match manifest.host_api {
        Some(level) if level >= needed => Ok(()),
        Some(level) => Err(PackageError::Invalid(format!(
            "hostApi {level} is too low for the declared read capabilities (they need {needed})"
        ))),
        None => Err(PackageError::Invalid(format!(
            "sceneRead/meshRead need hostApi (here {needed}: 1 = scene, 2 = scene and meshes)"
        ))),
    }
}

/// The `hostApi` check a host applies at import and before a job: the package
/// may not need more than `host_level` (beta.10: 1). Not part of [`inspect`],
/// so a manifest that was importable before stays readable.
pub fn check_host_api(manifest: &Manifest, host_level: u32) -> Result<(), PackageError> {
    match manifest.host_api {
        Some(level) if level > host_level => Err(PackageError::Unsupported(format!(
            "hostApi {level} (this RayCraft serves up to {host_level}); the package needs a newer RayCraft"
        ))),
        _ => Ok(()),
    }
}

/// Where a plugin id is being checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdUse {
    /// A package being imported: every rule applies.
    Import,
    /// An id that is already installed, or one that is about to become a path
    /// under the plugin root. Only the rules that keep the path inside its own
    /// directory apply, so an older install with an unusual but harmless id
    /// (a leading dot, a `.old` suffix) stays visible and removable.
    Installed,
}

/// Windows device names, reserved with or without an extension.
const RESERVED_DEVICE_NAMES: &[&str] = &["con", "prn", "aux", "nul", "conin$", "conout$"];

/// The one plugin id check: used at import, at removal and wherever an id
/// becomes a path.
///
/// Always: 1..120 characters of `a-z`, `0-9`, `.`, `_`, `-`; not `.` or `..`; no
/// trailing dot (Windows drops it and would name another directory); no Windows
/// device name, also not with an extension (`con`, `com1.x`). At import also: no
/// leading dot and no `.staging` / `.old` suffix, which name the installer's own
/// working directories.
pub fn check_plugin_id(id: &str, usage: IdUse) -> Result<(), PackageError> {
    if id.is_empty() || id.len() > 120 {
        return Err(PackageError::Invalid(
            "id must be 1..120 characters".to_string(),
        ));
    }
    if !id
        .chars()
        .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '.' | '_' | '-'))
    {
        return Err(PackageError::Invalid(
            "id may only contain a-z, 0-9, '.', '_' and '-'".to_string(),
        ));
    }
    if id == "." || id == ".." {
        return Err(PackageError::Invalid(format!("id '{id}' is not a name")));
    }
    if id.ends_with('.') {
        return Err(PackageError::Invalid(format!(
            "id '{id}' must not end with '.'"
        )));
    }
    let stem = id.split('.').next().unwrap_or(id);
    let device = RESERVED_DEVICE_NAMES.contains(&stem)
        || (stem.len() == 4
            && (stem.starts_with("com") || stem.starts_with("lpt"))
            && stem.as_bytes()[3].is_ascii_digit());
    if device {
        return Err(PackageError::Invalid(format!(
            "id '{id}' is a reserved Windows device name"
        )));
    }
    if usage == IdUse::Import {
        if id.starts_with('.') {
            return Err(PackageError::Invalid(format!(
                "id '{id}' must not start with '.'"
            )));
        }
        if id.ends_with(".staging") || id.ends_with(".old") {
            return Err(PackageError::Invalid(format!(
                "id '{id}' must not end with '.staging' or '.old'"
            )));
        }
    }
    Ok(())
}

fn validate(manifest: &Manifest) -> Result<(), PackageError> {
    if manifest.format_version != FORMAT_VERSION {
        return Err(PackageError::Unsupported(format!(
            "formatVersion {} (this build knows {FORMAT_VERSION})",
            manifest.format_version
        )));
    }
    check_protocol(manifest.entry.proto)?;
    check_plugin_id(&manifest.id, IdUse::Import)?;
    if manifest.name.trim().is_empty() || manifest.name.len() > 120 {
        return Err(PackageError::Invalid(
            "name must be 1..120 characters".to_string(),
        ));
    }
    if manifest.version.trim().is_empty() || manifest.version.len() > 48 {
        return Err(PackageError::Invalid(
            "version must be 1..48 characters".to_string(),
        ));
    }
    if manifest.capabilities.is_empty() {
        return Err(PackageError::Invalid(
            "a package must declare at least one capability".to_string(),
        ));
    }
    // Only manifests that name the protocol-3 read capabilities are checked
    // here; such manifests could not be imported before, so no installed or
    // older package is affected.
    check_read_capabilities(manifest)?;
    if manifest.printer_presets.len() > 64 {
        return Err(PackageError::Invalid(
            "a package may contribute at most 64 printer presets".to_string(),
        ));
    }
    if manifest.material_templates.len() > 256 {
        return Err(PackageError::Invalid(
            "a package may contribute at most 256 material templates".to_string(),
        ));
    }
    if manifest
        .printer_presets
        .iter()
        .chain(manifest.material_templates.iter())
        .any(|entry| !entry.is_object())
    {
        return Err(PackageError::Invalid(
            "presets and templates must be JSON objects".to_string(),
        ));
    }
    if !manifest.file_types.is_empty() && !manifest.capabilities.contains(&Capability::FileType) {
        return Err(PackageError::Invalid(
            "fileTypes are declared but the fileType capability is not".to_string(),
        ));
    }
    for file_type in &manifest.file_types {
        if !file_type.extension.starts_with('.')
            || file_type.extension.len() < 2
            || file_type.extension.len() > 16
        {
            return Err(PackageError::Invalid(format!(
                "file type extension '{}' must start with '.' and be 2..16 characters",
                file_type.extension
            )));
        }
        if file_type.extension != file_type.extension.to_ascii_lowercase() {
            return Err(PackageError::Invalid(format!(
                "file type extension '{}' must be lowercase",
                file_type.extension
            )));
        }
        if file_type.display_name.trim().is_empty() {
            return Err(PackageError::Invalid(format!(
                "file type '{}' needs a display name",
                file_type.extension
            )));
        }
    }
    if manifest.job_metadata_payloads.len() > 8 {
        return Err(PackageError::Invalid(
            "jobMetadataPayloads may declare at most 8 entries".to_string(),
        ));
    }
    for payload in &manifest.job_metadata_payloads {
        for (label, path) in [
            ("settingPath", &payload.setting_path),
            ("payloadPath", &payload.payload_path),
        ] {
            if path.is_empty()
                || path.len() > 96
                || !path
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
            {
                return Err(PackageError::Invalid(format!(
                    "jobMetadataPayloads {label} '{path}' must be a dotted path of letters, digits, '.', '_' or '-'"
                )));
            }
        }
        if payload.payload.is_empty()
            || payload.payload.len() > 32
            || !payload
                .payload
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
        {
            return Err(PackageError::Invalid(format!(
                "jobMetadataPayloads kind '{}' may only contain a-z, 0-9 and '-'",
                payload.payload
            )));
        }
    }
    if manifest.material_settings.by_output.len() > 8
        || manifest.material_settings.by_output_and_mode.len() > 8
    {
        return Err(PackageError::Invalid(
            "materialSettings may declare at most 8 output formats".to_string(),
        ));
    }
    for (output, source) in &manifest.material_settings.by_output {
        validate_material_settings_entry(output, source)?;
    }
    for (output, modes) in &manifest.material_settings.by_output_and_mode {
        if modes.len() > 8 {
            return Err(PackageError::Invalid(format!(
                "materialSettings['{output}'] may declare at most 8 modes"
            )));
        }
        for (mode, source) in modes {
            if mode.is_empty()
                || mode.len() > 32
                || !mode
                    .chars()
                    .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
            {
                return Err(PackageError::Invalid(format!(
                    "materialSettings mode '{mode}' may only contain a-z, 0-9 and '-'"
                )));
            }
            validate_material_settings_entry(output, source)?;
        }
    }
    if let Some(network) = &manifest.network {
        if !manifest
            .capabilities
            .contains(&Capability::NetworkOperations)
        {
            return Err(PackageError::Invalid(
                "a network block is declared but the networkOperations capability is not"
                    .to_string(),
            ));
        }
        if network.plugin_id != manifest.id {
            return Err(PackageError::Invalid(format!(
                "network.pluginId '{}' must be the package's own id '{}'",
                network.plugin_id, manifest.id
            )));
        }
        let mode = network.mode.trim();
        if mode.is_empty() || mode.len() > 48 {
            return Err(PackageError::Invalid(
                "network.mode must be 1..48 characters".to_string(),
            ));
        }
        if !mode
            .chars()
            .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-')
            || mode.starts_with('-')
            || mode.ends_with('-')
        {
            return Err(PackageError::Invalid(
                "network.mode may only contain a-z, 0-9 and '-', and must not start or end with '-'"
                    .to_string(),
            ));
        }
        if let Some(display_name) = &network.display_name {
            if display_name.trim().is_empty() || display_name.len() > 64 {
                return Err(PackageError::Invalid(
                    "network.displayName must be 1..64 characters".to_string(),
                ));
            }
        }
        if network.hostnames.len() > 8 {
            return Err(PackageError::Invalid(
                "network.hostnames may list at most 8 names".to_string(),
            ));
        }
        for hostname in &network.hostnames {
            let hostname = hostname.trim();
            if hostname.is_empty() || hostname.len() > 253 {
                return Err(PackageError::Invalid(
                    "network.hostnames entries must be 1..253 characters".to_string(),
                ));
            }
            if !hostname
                .chars()
                .all(|ch| ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '.' | '-'))
            {
                return Err(PackageError::Invalid(format!(
                    "network hostname '{hostname}' may only contain a-z, 0-9, '.' and '-'"
                )));
            }
        }
        if let Some(remote) = &network.remote_materials {
            if remote.primary_fields.is_empty() || remote.primary_fields.len() > 128 {
                return Err(PackageError::Invalid(
                    "network.remoteMaterials.primaryFields must have 1..128 entries".to_string(),
                ));
            }
            if remote.basic_sections.len() > 32 || remote.advanced_sections.len() > 32 {
                return Err(PackageError::Invalid(
                    "network.remoteMaterials may declare at most 32 sections per kind".to_string(),
                ));
            }
            if remote
                .primary_fields
                .iter()
                .chain(remote.basic_sections.iter())
                .chain(remote.advanced_sections.iter())
                .any(|entry| !entry.is_object())
            {
                return Err(PackageError::Invalid(
                    "network.remoteMaterials entries must be JSON objects".to_string(),
                ));
            }
        }
        if let Some(monitoring) = &network.monitoring {
            let bounded = |value: Option<u32>, max: u32, label: &str| -> Result<(), PackageError> {
                match value {
                    Some(value) if value > max => Err(PackageError::Invalid(format!(
                        "network.monitoring.{label} must be at most {max}"
                    ))),
                    _ => Ok(()),
                }
            };
            bounded(
                monitoring.busy_response_grace_ms,
                120_000,
                "busyResponseGraceMs",
            )?;
            bounded(
                monitoring.inconclusive_reachability_max_polls,
                100,
                "inconclusiveReachabilityMaxPolls",
            )?;
            bounded(
                monitoring.webcam_max_consecutive_timeouts,
                100,
                "webcamMaxConsecutiveTimeouts",
            )?;
            bounded(
                monitoring.webcam_timeout_cooldown_ms,
                600_000,
                "webcamTimeoutCooldownMs",
            )?;
            bounded(
                monitoring.webcam_failure_cooldown_ms,
                600_000,
                "webcamFailureCooldownMs",
            )?;
        }
        for (key, operation) in network.operations.overrides() {
            let Some(operation) = operation else { continue };
            let operation = operation.trim();
            if operation.is_empty() || operation.len() > 64 {
                return Err(PackageError::Invalid(format!(
                    "network operation '{key}' must be 1..64 characters"
                )));
            }
            if !operation.chars().all(|ch| {
                ch.is_ascii_lowercase()
                    || ch.is_ascii_digit()
                    || matches!(ch, '_' | '.' | '-' | '/')
            }) {
                return Err(PackageError::Invalid(format!(
                    "network operation '{key}' may only contain a-z, 0-9, '_', '.', '-' and '/'"
                )));
            }
        }
    }
    for format in &manifest.formats {
        if format.extensions.is_empty() {
            return Err(PackageError::Invalid(format!(
                "format '{}' declares no extensions",
                format.id
            )));
        }
        for extension in &format.extensions {
            if !extension.starts_with('.') || extension.len() < 2 || extension.len() > 16 {
                return Err(PackageError::Invalid(format!(
                    "format extension '{extension}' must start with '.' and be 2..16 characters"
                )));
            }
        }
    }
    Ok(())
}

/// Names a capability this build does not know, before the typed parse would
/// fail with a generic JSON error. Only the import path calls this: installed
/// manifests are read with the plain struct, which is not made any stricter.
fn check_capability_names(manifest_bytes: &[u8]) -> Result<(), PackageError> {
    let raw: serde_json::Value = serde_json::from_slice(manifest_bytes)
        .map_err(|err| PackageError::Json(err.to_string()))?;
    let Some(list) = raw
        .get("capabilities")
        .and_then(serde_json::Value::as_array)
    else {
        return Ok(());
    };
    for entry in list {
        if let Some(name) = entry.as_str() {
            if serde_json::from_value::<Capability>(entry.clone()).is_err() {
                return Err(PackageError::UnknownCapability(name.to_string()));
            }
        }
    }
    Ok(())
}

/// Parse and verify a package without touching the payload.
pub fn inspect(bytes: &[u8]) -> Result<Inspected, PackageError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(zip_err)?;
    let manifest_bytes = read_entry(&mut archive, MANIFEST_ENTRY, MAX_MANIFEST_BYTES)?;
    let signature_bytes = read_entry(&mut archive, SIGNATURE_ENTRY, 1024)?;

    check_capability_names(&manifest_bytes)?;
    let manifest: Manifest = serde_json::from_slice(&manifest_bytes)
        .map_err(|err| PackageError::Json(err.to_string()))?;
    validate(&manifest)?;

    let key = decode_key(&manifest)?;
    let signature =
        Signature::from_slice(&signature_bytes).map_err(|_| PackageError::SignatureInvalid)?;
    key.verify_strict(&manifest_bytes, &signature)
        .map_err(|_| PackageError::SignatureInvalid)?;

    Ok(Inspected {
        publisher_fingerprint: sha256_hex(&key.to_bytes()),
        sealed: manifest.payload.seal.is_some(),
        manifest,
    })
}

fn derive_key(passphrase: &str, seal: &Seal) -> Result<[u8; KEY_BYTES], PackageError> {
    if seal.alg != "xchacha20poly1305" {
        return Err(PackageError::Unsupported(format!(
            "seal algorithm '{}'",
            seal.alg
        )));
    }
    if seal.kdf != "argon2id" {
        return Err(PackageError::Unsupported(format!(
            "seal kdf '{}'",
            seal.kdf
        )));
    }
    let salt = base64::engine::general_purpose::STANDARD
        .decode(seal.salt.trim())
        .map_err(|_| PackageError::Invalid("seal salt is not base64".to_string()))?;
    let params = Params::new(seal.m, seal.t, seal.p, Some(KEY_BYTES))
        .map_err(|err| PackageError::Invalid(format!("seal parameters: {err}")))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0u8; KEY_BYTES];
    argon
        .hash_password_into(passphrase.as_bytes(), &salt, &mut key)
        .map_err(|err| PackageError::Invalid(format!("key derivation failed: {err}")))?;
    Ok(key)
}

/// Derive the seal key a package's `seal` block describes.
///
/// The host keeps it after a successful import (owner-only file in the plugin's
/// directory) so a later re-extract does not re-prompt. Exposed rather than
/// inlined into `unseal` for exactly that reason.
pub fn derive_seal_key(passphrase: &str, seal: &Seal) -> Result<[u8; KEY_BYTES], PackageError> {
    derive_key(passphrase, seal)
}

/// Unseal the payload and check it against the manifest hash. Returns the
/// plaintext payload ZIP bytes.
pub fn unseal(
    bytes: &[u8],
    inspected: &Inspected,
    passphrase: &str,
) -> Result<Vec<u8>, PackageError> {
    let seal = inspected
        .manifest
        .payload
        .seal
        .as_ref()
        .ok_or(PackageError::Sealed)?;
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(zip_err)?;
    let sealed = read_entry(&mut archive, PAYLOAD_ENTRY, MAX_PAYLOAD_BYTES)?;

    if sealed.len() <= NONCE_BYTES {
        return Err(PackageError::Invalid("payload is truncated".to_string()));
    }
    let (nonce, ciphertext) = sealed.split_at(NONCE_BYTES);
    let key = derive_key(passphrase, seal)?;
    let cipher = XChaCha20Poly1305::new(Key::from_slice(&key));
    let plaintext = cipher
        .decrypt(XNonce::from_slice(nonce), ciphertext)
        .map_err(|_| PackageError::WrongKey)?;

    if plaintext.len() as u64 != inspected.manifest.payload.bytes {
        return Err(PackageError::HashMismatch);
    }
    if sha256_hex(&plaintext) != inspected.manifest.payload.sha256.to_ascii_lowercase() {
        return Err(PackageError::HashMismatch);
    }
    Ok(plaintext)
}

/// True when a payload entry is allowed to be written out.
pub fn payload_entry_allowed(name: &str) -> bool {
    if name.contains("..") || name.starts_with('/') || name.contains('\\') {
        return false;
    }
    ALLOWED_PAYLOAD_FILES.contains(&name)
        || ALLOWED_PAYLOAD_ROOTS
            .iter()
            .any(|root| name.starts_with(root) && name.len() > root.len())
}

/// Extract a plaintext payload ZIP into `dest`, refusing anything outside the
/// allowed roots or with traversal in the name. Returns the written paths,
/// relative to `dest`.
pub fn extract_payload(payload_zip: &[u8], dest: &Path) -> Result<Vec<String>, PackageError> {
    let mut archive = zip::ZipArchive::new(Cursor::new(payload_zip)).map_err(zip_err)?;
    let mut written = Vec::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).map_err(zip_err)?;
        let name = entry.name().expect("entry name").to_string();
        if entry.is_dir() {
            continue;
        }
        if !payload_entry_allowed(&name) {
            return Err(PackageError::Invalid(format!(
                "payload entry '{name}' is not allowed"
            )));
        }
        if entry.size() > MAX_PAYLOAD_FILE_BYTES {
            return Err(PackageError::Invalid(format!(
                "payload entry '{name}' is too large"
            )));
        }
        let target = dest.join(&name);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).map_err(|err| PackageError::Io(err.to_string()))?;
        }
        let mut out = Vec::with_capacity(entry.size() as usize);
        entry
            .read_to_end(&mut out)
            .map_err(|err| PackageError::Io(err.to_string()))?;
        std::fs::write(&target, &out).map_err(|err| PackageError::Io(err.to_string()))?;
        written.push(name);
    }
    Ok(written)
}

/// Build a payload ZIP from `(path, bytes)` pairs. Paths are validated with the
/// same rules `extract_payload` enforces, so a package cannot be built that the
/// host would refuse.
pub fn build_payload_zip(files: &BTreeMap<String, Vec<u8>>) -> Result<Vec<u8>, PackageError> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in files {
        if !payload_entry_allowed(name) {
            return Err(PackageError::Invalid(format!(
                "payload entry '{name}' is not allowed"
            )));
        }
        writer.start_file(name.as_str(), options).map_err(zip_err)?;
        writer
            .write_all(bytes)
            .map_err(|err| PackageError::Io(err.to_string()))?;
    }
    let cursor = writer.finish().map_err(zip_err)?;
    Ok(cursor.into_inner())
}

/// Seal `payload_zip` with `passphrase`, returning the ciphertext (nonce
/// prefixed) and the manifest fields that describe it.
pub fn seal_payload(
    payload_zip: &[u8],
    passphrase: &str,
    nonce: [u8; NONCE_BYTES],
    salt: [u8; SALT_BYTES],
) -> Result<(Vec<u8>, Seal), PackageError> {
    let params = Params::new(64 * 1024, 3, 1, Some(KEY_BYTES))
        .map_err(|err| PackageError::Invalid(format!("seal parameters: {err}")))?;
    let seal = Seal {
        alg: "xchacha20poly1305".to_string(),
        kdf: "argon2id".to_string(),
        salt: base64::engine::general_purpose::STANDARD.encode(salt),
        m: 64 * 1024,
        t: 3,
        p: 1,
    };
    let _ = params;
    let key = derive_key(passphrase, &seal)?;
    let cipher = XChaCha20Poly1305::new(Key::from_slice(&key));
    let ciphertext = cipher
        .encrypt(XNonce::from_slice(&nonce), payload_zip)
        .map_err(|_| PackageError::Invalid("sealing failed".to_string()))?;
    let mut sealed = Vec::with_capacity(NONCE_BYTES + ciphertext.len());
    sealed.extend_from_slice(&nonce);
    sealed.extend_from_slice(&ciphertext);
    Ok((sealed, seal))
}

/// Assemble a complete `.dfplugin` archive: fills `payload` in the manifest,
/// signs the serialized manifest, and writes the three entries.
///
/// `nonce`/`salt` are caller-supplied so packaging is deterministic in tests.
pub fn build_package(
    manifest: &Manifest,
    payload_zip: &[u8],
    passphrase: Option<&str>,
    nonce: [u8; NONCE_BYTES],
    salt: [u8; SALT_BYTES],
    signing_key: &SigningKey,
) -> Result<Vec<u8>, PackageError> {
    let mut manifest = manifest.clone();
    manifest.format_version = FORMAT_VERSION;
    manifest.payload = PayloadRef {
        sha256: sha256_hex(payload_zip),
        bytes: payload_zip.len() as u64,
        seal: None,
    };

    let (payload_bytes, seal) = match passphrase {
        Some(passphrase) => {
            let (sealed, seal) = seal_payload(payload_zip, passphrase, nonce, salt)?;
            (sealed, Some(seal))
        }
        None => (payload_zip.to_vec(), None),
    };
    manifest.payload.seal = seal;
    validate(&manifest)?;

    let manifest_bytes =
        serde_json::to_vec_pretty(&manifest).map_err(|err| PackageError::Json(err.to_string()))?;
    let signature = signing_key.sign(&manifest_bytes);

    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    writer
        .start_file(MANIFEST_ENTRY, options)
        .map_err(zip_err)?;
    writer
        .write_all(&manifest_bytes)
        .map_err(|err| PackageError::Io(err.to_string()))?;
    writer
        .start_file(SIGNATURE_ENTRY, options)
        .map_err(zip_err)?;
    writer
        .write_all(&signature.to_bytes())
        .map_err(|err| PackageError::Io(err.to_string()))?;
    writer.start_file(PAYLOAD_ENTRY, options).map_err(zip_err)?;
    writer
        .write_all(&payload_bytes)
        .map_err(|err| PackageError::Io(err.to_string()))?;
    let cursor = writer.finish().map_err(zip_err)?;
    Ok(cursor.into_inner())
}

/// Seal with a fresh random nonce and salt.
///
/// This is the entry point a packaging tool should use: reusing a nonce under the
/// same key breaks XChaCha20-Poly1305 outright, and a predictable salt weakens
/// the Argon2id derivation. `build_package` takes both explicitly for
/// reproducible builds and tests only.
pub fn build_package_sealed(
    manifest: &Manifest,
    payload_zip: &[u8],
    passphrase: &str,
    signing_key: &SigningKey,
) -> Result<Vec<u8>, PackageError> {
    let mut nonce = [0u8; NONCE_BYTES];
    let mut salt = [0u8; SALT_BYTES];
    getrandom::getrandom(&mut nonce).map_err(|err| PackageError::Io(err.to_string()))?;
    getrandom::getrandom(&mut salt).map_err(|err| PackageError::Io(err.to_string()))?;
    build_package(
        manifest,
        payload_zip,
        Some(passphrase),
        nonce,
        salt,
        signing_key,
    )
}

/// Public key bytes as base64, for embedding in a manifest.
pub fn publisher_key_base64(key: &VerifyingKey) -> String {
    base64::engine::general_purpose::STANDARD.encode(key.to_bytes())
}

/// Re-exported so packaging tools and tests can hold a key without depending on
/// the exact `ed25519-dalek` version this crate resolves.
pub use ed25519_dalek::SigningKey as PluginSigningKey;

/// Deterministic key from a 32-byte seed. For tests and the reference packer;
/// a real vendor generates and stores a keypair.
pub fn signing_key_from_seed(seed: [u8; 32]) -> PluginSigningKey {
    PluginSigningKey::from_bytes(&seed)
}

/// Public key an existing signing key publishes, base64, ready for a manifest.
pub fn publisher_key_for(key: &PluginSigningKey) -> String {
    publisher_key_base64(&key.verifying_key())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSPHRASE: &str = "correct horse battery staple";
    const SEED: [u8; 32] = [7u8; 32];

    fn signing_key() -> SigningKey {
        SigningKey::from_bytes(&SEED)
    }

    fn manifest_for(key: &SigningKey) -> Manifest {
        Manifest {
            format_version: FORMAT_VERSION,
            id: "alphabeta.alphaprint".to_string(),
            name: "AlphaPrint Format".to_string(),
            version: "1.0.0".to_string(),
            vendor: Vendor {
                name: "AlphaBeta".to_string(),
                homepage: None,
            },
            min_app_version: "0.4.0".to_string(),
            capabilities: vec![Capability::SlicerEncoder],
            entry: Entry {
                kind: EntryKind::Process,
                proto: PROTOCOL_VERSION,
                transport: Transport::Shm,
            },
            publisher: Publisher {
                key: publisher_key_base64(&key.verifying_key()),
            },
            payload: PayloadRef {
                sha256: String::new(),
                bytes: 0,
                seal: None,
            },
            formats: vec![FormatDecl {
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
            material_settings: MaterialSettingsDecl::default(),
            job_metadata_payloads: Vec::new(),
            host_api: None,
            actions: None,
        }
    }

    /// Signs `manifest_bytes` as they are and wraps them in a package, so a test
    /// can hand `inspect` JSON the typed struct could not produce.
    fn package_from_manifest_bytes(key: &SigningKey, manifest_bytes: &[u8]) -> Vec<u8> {
        let signature = key.sign(manifest_bytes);
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in [
            (MANIFEST_ENTRY, manifest_bytes),
            (SIGNATURE_ENTRY, signature.to_bytes().as_slice()),
            (PAYLOAD_ENTRY, payload().as_slice()),
        ] {
            writer.start_file(name, options).expect("start");
            writer.write_all(data).expect("write");
        }
        writer.finish().expect("finish").into_inner()
    }

    #[test]
    fn refuses_protocol_1_4_and_99_and_accepts_2_and_3() {
        let key = signing_key();
        for (proto, accepted) in [(1u32, false), (2, true), (3, true), (4, false), (99, false), (0, false)] {
            let mut manifest = manifest_for(&key);
            manifest.entry.proto = proto;
            let bytes = package_from_manifest_bytes(
                &key,
                &serde_json::to_vec_pretty(&manifest).expect("json"),
            );
            let result = inspect(&bytes);
            if accepted {
                result.expect("protocol 2 and 3 are accepted");
            } else {
                let error = result.expect_err("refused");
                assert!(matches!(error, PackageError::Unsupported(_)), "{error}");
                assert!(
                    error.to_string().contains(&format!("protocol {proto}")),
                    "{error}"
                );
            }
        }
    }

    #[test]
    fn the_protocol_range_is_a_function_of_its_bounds() {
        assert!(protocol_in_range(2, MIN_PROTOCOL_VERSION, PROTOCOL_VERSION));
        assert!(!protocol_in_range(
            1,
            MIN_PROTOCOL_VERSION,
            PROTOCOL_VERSION
        ));
        assert!(!protocol_in_range(
            4,
            MIN_PROTOCOL_VERSION,
            PROTOCOL_VERSION
        ));
        // A later host speaking protocol 3 still takes a protocol-2 package.
        assert!(protocol_in_range(2, MIN_PROTOCOL_VERSION, 3));
        assert!(protocol_in_range(3, MIN_PROTOCOL_VERSION, 3));
        assert!(check_protocol_within(2, 2, 3).is_ok());
        assert!(check_protocol_within(4, 2, 3)
            .expect_err("4")
            .to_string()
            .contains("2 to 3"));
        assert_eq!((MIN_PROTOCOL_VERSION, PROTOCOL_VERSION), (2, 3));
    }

    #[test]
    fn an_unknown_capability_is_refused_by_name() {
        let key = signing_key();
        let mut value = serde_json::to_value(manifest_for(&key)).expect("value");
        value["capabilities"] = serde_json::json!(["slicerEncoder", "printFarm"]);
        let bytes =
            package_from_manifest_bytes(&key, &serde_json::to_vec_pretty(&value).expect("json"));
        match inspect(&bytes) {
            Err(PackageError::UnknownCapability(name)) => assert_eq!(name, "printFarm"),
            other => panic!("expected UnknownCapability, got {other:?}"),
        }
        let message = PackageError::UnknownCapability("printFarm".to_string()).to_string();
        assert!(
            message.contains("'printFarm'") && message.contains("newer RayCraft"),
            "{message}"
        );
    }

    #[test]
    fn plugin_ids_that_name_paths_are_refused() {
        for id in [
            ".",
            "..",
            "x.old",
            "x.staging",
            ".hidden",
            "trailing.",
            "con",
            "con.txt",
            "nul",
            "aux.plugin",
            "prn",
            "com1",
            "lpt9.x",
            "a/b",
            "a\\b",
            "Upper",
            "",
            "a b",
        ] {
            assert!(
                check_plugin_id(id, IdUse::Import).is_err(),
                "'{id}' must be refused at import"
            );
        }
        for id in [
            "alphabeta.test",
            "example.full",
            "a",
            "a-b_c.d",
            "com",
            "com10",
            "console",
            "a..b",
        ] {
            check_plugin_id(id, IdUse::Import).unwrap_or_else(|err| panic!("'{id}': {err}"));
        }
        // Already installed: unusual but harmless ids stay usable.
        for id in [".hidden", "x.old", "x.staging"] {
            check_plugin_id(id, IdUse::Installed).unwrap_or_else(|err| panic!("'{id}': {err}"));
        }
        for id in [".", "..", "trailing.", "con", "com1.x", "a/b", ""] {
            assert!(
                check_plugin_id(id, IdUse::Installed).is_err(),
                "'{id}' must stay refused"
            );
        }

        let key = signing_key();
        let mut manifest = manifest_for(&key);
        manifest.id = "..".to_string();
        let bytes =
            package_from_manifest_bytes(&key, &serde_json::to_vec_pretty(&manifest).expect("json"));
        assert!(matches!(inspect(&bytes), Err(PackageError::Invalid(_))));
    }

    fn read_manifest(key: &SigningKey, capabilities: Vec<Capability>, proto: u32, host_api: Option<u32>) -> Manifest {
        let mut manifest = manifest_for(key);
        manifest.capabilities = capabilities;
        manifest.formats.clear();
        manifest.entry.proto = proto;
        manifest.host_api = host_api;
        manifest
    }

    fn inspect_manifest(key: &SigningKey, manifest: &Manifest) -> Result<Inspected, PackageError> {
        inspect(&package_from_manifest_bytes(key, &serde_json::to_vec_pretty(manifest).expect("json")))
    }

    #[test]
    fn read_capabilities_need_protocol_3_and_a_matching_host_api() {
        let key = signing_key();
        let scene = vec![Capability::SceneRead];
        let both = vec![Capability::SceneRead, Capability::MeshRead];
        for (capabilities, proto, host_api, accepted, needle) in [
            (scene.clone(), 3, Some(1), true, ""),
            (scene.clone(), 3, Some(2), true, ""),
            (both.clone(), 3, Some(2), true, ""),
            (scene.clone(), 2, Some(1), false, "proto 3"),
            (scene.clone(), 3, None, false, "need hostApi"),
            (both.clone(), 3, Some(1), false, "too low"),
            (vec![Capability::MeshRead], 3, Some(2), false, "needs sceneRead"),
        ] {
            let manifest = read_manifest(&key, capabilities.clone(), proto, host_api);
            match inspect_manifest(&key, &manifest) {
                Ok(inspected) => {
                    assert!(accepted, "{capabilities:?} proto {proto} hostApi {host_api:?}");
                    assert_eq!(inspected.manifest.capabilities, capabilities);
                }
                Err(error) => {
                    assert!(!accepted, "{capabilities:?}: {error}");
                    assert!(error.to_string().contains(needle), "{error}");
                }
            }
        }
        let text = String::from_utf8(serde_json::to_vec(&read_manifest(&key, both, 3, Some(2))).unwrap()).unwrap();
        assert!(text.contains(r#""capabilities":["sceneRead","meshRead"]"#), "{text}");
    }

    #[test]
    fn the_host_api_check_is_separate_and_older_manifests_stay_importable() {
        let key = signing_key();
        let mesh = read_manifest(&key, vec![Capability::SceneRead, Capability::MeshRead], 3, Some(2));
        assert_eq!(required_host_api(&mesh), Some(2));
        assert!(check_host_api(&mesh, 1).expect_err("beta.10 serves 1").to_string().contains("newer RayCraft"));
        assert!(check_host_api(&mesh, 2).is_ok());
        // A protocol-2 manifest with any hostApi (only carried in beta.9) still
        // imports: nothing about it got stricter.
        let mut old = manifest_for(&key);
        old.entry.proto = 2;
        old.host_api = Some(7);
        let inspected = inspect_manifest(&key, &old).expect("old manifest");
        assert_eq!(required_host_api(&inspected.manifest), None);
        // An installed manifest is read with the plain struct: still parses.
        let parsed: Manifest = serde_json::from_slice(&serde_json::to_vec(&old).unwrap()).expect("installed");
        assert_eq!(parsed.entry.proto, 2);
        // A protocol-3 package without read capabilities is fine too.
        let mut encoder3 = manifest_for(&key);
        encoder3.entry.proto = 3;
        inspect_manifest(&key, &encoder3).expect("protocol-3 encoder");
    }

    /// The frozen beta.9 packages (step 0) when they are on this machine.
    #[test]
    fn frozen_beta9_proto2_packages_are_still_accepted() {
        let dir = std::env::var_os("RAYCRAFT_ALT_PACKAGES")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/r18_beta10/alt"));
        let mut seen = 0;
        for name in ["echo_beta9_proto2.dfplugin", "full_beta9_proto2.dfplugin"] {
            let Ok(bytes) = std::fs::read(dir.join(name)) else { continue };
            let inspected = inspect(&bytes).unwrap_or_else(|error| panic!("{name}: {error}"));
            assert_eq!(inspected.manifest.entry.proto, 2, "{name}");
            seen += 1;
        }
        eprintln!("frozen packages checked: {seen}");
    }

    #[test]
    fn host_api_is_optional_and_absent_from_old_manifests() {
        let key = signing_key();
        let manifest = manifest_for(&key);
        let old_bytes = serde_json::to_vec_pretty(&manifest).expect("json");
        assert!(!String::from_utf8_lossy(&old_bytes).contains("hostApi"));
        let reparsed: Manifest = serde_json::from_slice(&old_bytes).expect("parse");
        assert_eq!(reparsed.host_api, None);
        assert_eq!(
            serde_json::to_vec_pretty(&reparsed).expect("json"),
            old_bytes
        );

        let with = Manifest {
            host_api: Some(1),
            ..manifest_for(&key)
        };
        let bytes = build_package(
            &with,
            &payload(),
            None,
            [1u8; NONCE_BYTES],
            [2u8; SALT_BYTES],
            &key,
        )
        .expect("package");
        let inspected = inspect(&bytes).expect("inspect");
        assert_eq!(inspected.manifest.host_api, Some(1));
        let text = serde_json::to_string(&inspected.manifest).expect("json");
        assert!(text.contains("\"hostApi\":1"), "{text}");
    }

    #[test]
    fn actions_are_optional_and_a_broken_menu_never_refuses_the_package() {
        let key = signing_key();
        let old = serde_json::to_vec_pretty(&manifest_for(&key)).expect("json");
        assert!(!String::from_utf8_lossy(&old).contains("actions"), "old manifests keep their bytes");
        assert!(actions_menu(&manifest_for(&key), &["actions2"]).is_none());

        let mut capabilities = manifest_for(&key).capabilities;
        capabilities.push(Capability::SceneRead);
        for (actions, usable) in [
            (
                serde_json::json!({"contractVersion": 2, "groups": [{"id": "g", "title": {"en": "G", "de": "G"}}],
                    "items": [{"id": "a", "group": "g", "title": {"en": "A", "de": "A"}, "category": "analysis",
                        "requires": ["sceneRead"], "scopes": ["all"]}]}),
                true,
            ),
            (serde_json::json!({"contractVersion": 99, "garbage": true}), false),
            (serde_json::json!("not even an object"), false),
        ] {
            let mut with = Manifest {
                actions: Some(actions),
                capabilities: capabilities.clone(),
                host_api: Some(1),
                ..manifest_for(&key)
            };
            with.entry.proto = 3;
            let bytes = build_package(&with, &payload(), None, [1u8; NONCE_BYTES], [2u8; SALT_BYTES], &key)
                .expect("package");
            let inspected = inspect(&bytes).expect("a menu never refuses the package");
            let menu = actions_menu(&inspected.manifest, &["actions2"]).expect("field kept");
            assert_eq!(menu.is_ok(), usable, "{menu:?}");
        }
    }

    fn payload() -> Vec<u8> {
        let mut files = BTreeMap::new();
        files.insert("bin/linux/alphaprint".to_string(), b"#!/bin/sh\n".to_vec());
        files.insert("README.md".to_string(), b"AlphaPrint plugin\n".to_vec());
        build_payload_zip(&files).expect("payload")
    }

    fn make_package(passphrase: Option<&str>) -> Vec<u8> {
        let key = signing_key();
        build_package(
            &manifest_for(&key),
            &payload(),
            passphrase,
            [1u8; NONCE_BYTES],
            [2u8; SALT_BYTES],
            &key,
        )
        .expect("package")
    }

    fn network_manifest(mode: &str, plugin_id: &str) -> Manifest {
        let key = signing_key();
        let mut manifest = manifest_for(&key);
        manifest.capabilities = vec![Capability::NetworkOperations];
        manifest.network = Some(NetworkDecl {
            plugin_id: plugin_id.to_string(),
            mode: mode.to_string(),
            display_name: Some("Echo Network".to_string()),
            hostnames: vec!["echo.local".to_string()],
            operations: NetworkOperationsDecl::default(),
            remote_materials: None,
            monitoring: None,
        });
        manifest
    }

    fn material_settings_manifest() -> Manifest {
        manifest_for(&signing_key())
    }

    fn remote_network_manifest(fields: usize) -> Manifest {
        let mut manifest = network_manifest("echo-net", "alphabeta.alphaprint");
        let primary_fields = (0..fields)
            .map(|index| serde_json::json!({ "key": format!("field{index}"), "defaultValue": 1 }))
            .collect();
        manifest.network.as_mut().expect("network").remote_materials = Some(RemoteMaterialsDecl {
            primary_fields,
            basic_sections: vec![
                serde_json::json!({ "id": "print", "title": "Print", "keys": [] }),
            ],
            advanced_sections: Vec::new(),
        });
        manifest
    }

    #[test]
    fn accepts_a_remote_material_schema() {
        validate(&remote_network_manifest(3)).expect("valid remote materials");
    }

    #[test]
    fn rejects_an_empty_remote_material_schema() {
        assert!(matches!(
            validate(&remote_network_manifest(0)),
            Err(PackageError::Invalid(_))
        ));
    }

    #[test]
    fn rejects_more_than_one_hundred_twenty_eight_remote_fields() {
        assert!(matches!(
            validate(&remote_network_manifest(129)),
            Err(PackageError::Invalid(_))
        ));
    }

    #[test]
    fn rejects_remote_material_entries_that_are_not_objects() {
        let mut manifest = remote_network_manifest(1);
        manifest
            .network
            .as_mut()
            .expect("network")
            .remote_materials
            .as_mut()
            .expect("remote")
            .basic_sections = vec![serde_json::json!("print")];
        assert!(matches!(validate(&manifest), Err(PackageError::Invalid(_))));
    }

    #[test]
    fn accepts_a_material_settings_schema() {
        let mut manifest = material_settings_manifest();
        manifest.material_settings.by_output.insert(
            ".exf".to_string(),
            serde_json::json!({ "fields": [{ "key": "exposureSec", "kind": "number", "defaultValue": 2.5 }] }),
        );
        manifest.material_settings.by_output_and_mode.insert(
            ".exf".to_string(),
            BTreeMap::from([(
                "twostage".to_string(),
                serde_json::json!({ "$inherit": "default", "fields": [] }),
            )]),
        );
        validate(&manifest).expect("valid material settings");
    }

    #[test]
    fn rejects_a_settings_contract_that_is_not_an_object() {
        let mut manifest = material_settings_manifest();
        manifest
            .material_settings
            .by_output
            .insert(".exf".to_string(), serde_json::json!([1, 2]));
        assert!(matches!(validate(&manifest), Err(PackageError::Invalid(_))));
    }

    #[test]
    fn rejects_more_than_eight_output_formats() {
        let mut manifest = material_settings_manifest();
        for index in 0..9 {
            manifest
                .material_settings
                .by_output
                .insert(format!(".fmt{index}"), serde_json::json!({ "fields": [] }));
        }
        assert!(matches!(validate(&manifest), Err(PackageError::Invalid(_))));
    }

    #[test]
    fn rejects_a_settings_mode_outside_the_charset() {
        let mut manifest = material_settings_manifest();
        manifest.material_settings.by_output_and_mode.insert(
            ".exf".to_string(),
            BTreeMap::from([("Two Stage".to_string(), serde_json::json!({ "fields": [] }))]),
        );
        assert!(matches!(validate(&manifest), Err(PackageError::Invalid(_))));
    }

    #[test]
    fn accepts_a_declared_network_mode() {
        validate(&network_manifest("echo-net", "alphabeta.alphaprint"))
            .expect("valid network block");
    }

    #[test]
    fn rejects_a_network_mode_that_is_not_a_slug() {
        assert!(matches!(
            validate(&network_manifest("Echo Network", "alphabeta.alphaprint")),
            Err(PackageError::Invalid(_))
        ));
        assert!(matches!(
            validate(&network_manifest("-echo", "alphabeta.alphaprint")),
            Err(PackageError::Invalid(_))
        ));
    }

    #[test]
    fn rejects_a_network_block_without_the_capability() {
        let mut manifest = network_manifest("echo-net", "alphabeta.alphaprint");
        manifest.capabilities = vec![Capability::SlicerEncoder];
        assert!(matches!(validate(&manifest), Err(PackageError::Invalid(_))));
    }

    #[test]
    fn rejects_a_network_block_naming_another_plugin() {
        assert!(matches!(
            validate(&network_manifest("echo-net", "someone.else")),
            Err(PackageError::Invalid(_))
        ));
    }

    #[test]
    fn rejects_network_operation_names_outside_the_charset() {
        let mut manifest = network_manifest("echo-net", "alphabeta.alphaprint");
        manifest
            .network
            .as_mut()
            .expect("network")
            .operations
            .connect = Some("Connect Me".to_string());
        assert!(matches!(validate(&manifest), Err(PackageError::Invalid(_))));

        let mut manifest = network_manifest("echo-net", "alphabeta.alphaprint");
        manifest
            .network
            .as_mut()
            .expect("network")
            .operations
            .status = Some("printer/status".to_string());
        validate(&manifest).expect("a namespaced operation name is allowed");
    }

    #[test]
    fn undeclared_operations_resolve_to_their_protocol_names() {
        let operations = NetworkOperationsDecl::default();
        assert_eq!(operations.resolve("connect"), "connect");
        assert_eq!(operations.resolve("materialsEdit"), "materialsEdit");

        let operations = NetworkOperationsDecl {
            connect: Some("net/connect".to_string()),
            ..Default::default()
        };
        assert_eq!(operations.resolve("connect"), "net/connect");
        assert_eq!(operations.resolve("discover"), "discover");
    }

    #[test]
    fn inspects_a_signed_package_and_reports_fingerprint() {
        let bytes = make_package(Some(PASSPHRASE));
        let inspected = inspect(&bytes).expect("inspect");
        assert_eq!(inspected.manifest.id, "alphabeta.alphaprint");
        assert!(inspected.sealed);
        assert_eq!(
            inspected.publisher_fingerprint,
            sha256_hex(&signing_key().verifying_key().to_bytes())
        );
    }

    #[test]
    fn rejects_a_tampered_manifest() {
        let bytes = make_package(None);
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("zip");
        let mut entries: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for index in 0..archive.len() {
            let mut entry = archive.by_index(index).expect("entry");
            let name = entry.name().expect("entry name").to_string();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).expect("read");
            entries.insert(name, data);
        }
        let manifest = entries.get_mut(MANIFEST_ENTRY).expect("manifest");
        let text = String::from_utf8(manifest.clone()).expect("utf8");
        *manifest = text.replace("\"1.0.0\"", "\"1.0.1\"").into_bytes();

        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in &entries {
            writer.start_file(name.as_str(), options).expect("start");
            writer.write_all(data).expect("write");
        }
        let tampered = writer.finish().expect("finish").into_inner();
        assert!(matches!(
            inspect(&tampered),
            Err(PackageError::SignatureInvalid)
        ));
    }

    #[test]
    fn unseals_with_the_right_passphrase_only() {
        let bytes = make_package(Some(PASSPHRASE));
        let inspected = inspect(&bytes).expect("inspect");

        let wrong = unseal(&bytes, &inspected, "not the passphrase");
        assert!(
            matches!(wrong, Err(PackageError::WrongKey)),
            "wrong key accepted"
        );

        let plaintext = unseal(&bytes, &inspected, PASSPHRASE).expect("unseal");
        assert_eq!(sha256_hex(&plaintext), inspected.manifest.payload.sha256);
    }

    #[test]
    fn rejects_a_payload_that_does_not_match_its_hash() {
        let key = signing_key();
        let mut manifest = manifest_for(&key);
        let payload_zip = payload();
        let (sealed, seal) = seal_payload(
            &payload_zip,
            PASSPHRASE,
            [3u8; NONCE_BYTES],
            [4u8; SALT_BYTES],
        )
        .expect("seal");
        manifest.payload = PayloadRef {
            sha256: sha256_hex(b"something else"),
            bytes: payload_zip.len() as u64,
            seal: Some(seal),
        };
        let manifest_bytes = serde_json::to_vec_pretty(&manifest).expect("json");
        let signature = key.sign(&manifest_bytes);
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for (name, data) in [
            (MANIFEST_ENTRY, manifest_bytes.as_slice()),
            (SIGNATURE_ENTRY, signature.to_bytes().as_slice()),
            (PAYLOAD_ENTRY, sealed.as_slice()),
        ] {
            writer.start_file(name, options).expect("start");
            writer.write_all(data).expect("write");
        }
        let bytes = writer.finish().expect("finish").into_inner();

        let inspected = inspect(&bytes).expect("inspect");
        assert!(matches!(
            unseal(&bytes, &inspected, PASSPHRASE),
            Err(PackageError::HashMismatch)
        ));
    }

    #[test]
    fn refuses_an_unknown_format_or_protocol_version() {
        let key = signing_key();
        for mutate in [
            (|manifest: &mut Manifest| manifest.format_version = 99) as fn(&mut Manifest),
            |manifest: &mut Manifest| manifest.entry.proto = 99,
        ] {
            let mut manifest = manifest_for(&key);
            mutate(&mut manifest);
            let manifest_bytes = serde_json::to_vec_pretty(&manifest).expect("json");
            let signature = key.sign(&manifest_bytes);
            let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
            let options = zip::write::SimpleFileOptions::default();
            for (name, data) in [
                (MANIFEST_ENTRY, manifest_bytes.as_slice()),
                (SIGNATURE_ENTRY, signature.to_bytes().as_slice()),
                (PAYLOAD_ENTRY, payload().as_slice()),
            ] {
                writer.start_file(name, options).expect("start");
                writer.write_all(data).expect("write");
            }
            let bytes = writer.finish().expect("finish").into_inner();
            assert!(matches!(inspect(&bytes), Err(PackageError::Unsupported(_))));
        }
    }

    #[test]
    fn extraction_is_confined_to_allowed_roots() {
        let mut files = BTreeMap::new();
        files.insert("bin/linux/plugin".to_string(), b"x".to_vec());
        let payload_zip = build_payload_zip(&files).expect("payload");

        let dest = std::env::temp_dir().join(format!("dfplugin-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dest);
        let written = extract_payload(&payload_zip, &dest).expect("extract");
        assert_eq!(written, vec!["bin/linux/plugin".to_string()]);
        assert!(dest.join("bin/linux/plugin").exists());
        let _ = std::fs::remove_dir_all(&dest);

        assert!(!payload_entry_allowed("../escape"));
        assert!(!payload_entry_allowed("/etc/passwd"));
        assert!(!payload_entry_allowed("bin/../../escape"));
        assert!(!payload_entry_allowed("other/file"));
        assert!(payload_entry_allowed("assets/logo.png"));
        assert!(payload_entry_allowed("README.md"));
    }

    #[test]
    fn build_refuses_a_payload_entry_outside_the_allowed_roots() {
        let mut files = BTreeMap::new();
        files.insert("elsewhere/plugin".to_string(), b"x".to_vec());
        assert!(matches!(
            build_payload_zip(&files),
            Err(PackageError::Invalid(_))
        ));
    }
}
