//! Read contract v1: `raycraft.sceneRead` / `raycraft.meshRead` (protocol 3).
//!
//! The plugin asks, the host answers, and only inside a job (`job` … `jobDone`).
//! Shapes follow `uebergabe/20_lesevertrag_v1.md`; unknown fields are ignored
//! everywhere, so a later host may add fields without breaking a plugin.
//!
//! ```json
//! {"type":"job","id":7,"jobId":"…","kind":"analyze","params":{"scope":{"kind":"all"}}}
//! {"type":"sceneRead","id":1,"contract":"raycraft.sceneRead","contractVersion":1}
//! {"type":"meshRead","id":2,"contract":"raycraft.meshRead","contractVersion":1,
//!  "modelId":"m-1","sceneRevision":42,"space":"model","maxChunkBytes":1048576}
//! {"type":"progress","id":7,"done":1,"total":3}
//! {"type":"jobDone","id":7,"sceneRevision":42,"summary":{…}}
//! {"type":"jobCancel","id":7}   →   {"type":"jobCancelled","id":7}
//! ```

use serde::{Deserialize, Serialize};

pub const SCENE_READ_CONTRACT: &str = "raycraft.sceneRead";
pub const MESH_READ_CONTRACT: &str = "raycraft.meshRead";
/// Contract version this SDK asks for and understands.
pub const READ_CONTRACT_VERSION: u32 = 1;
/// `hello.features` names a protocol-3 host offers.
pub const FEATURE_SCENE_READ: &str = "sceneRead";
pub const FEATURE_MESH_READ: &str = "meshRead";
/// `hostApi` levels of the manifest: 1 = scene only (beta.10), 2 = also meshes.
pub const HOST_API_SCENE_READ: u32 = 1;
pub const HOST_API_MESH_READ: u32 = 2;
/// The only job kind beta.10 sends.
pub const JOB_KIND_ANALYZE: &str = "analyze";

/// Limits of contract v1. Sizes in bytes.
pub mod limits {
    use std::time::Duration;
    /// A `sceneRead`/`meshRead` request frame.
    pub const MAX_REQUEST_BYTES: usize = 64 * 1024;
    /// A `sceneReadResult`/`meshReadResult`/`readError` JSON frame.
    pub const MAX_RESULT_HEADER_BYTES: usize = 1024 * 1024;
    /// One bulk chunk: the frame cap minus its kind byte.
    pub const MAX_CHUNK_BYTES: u64 = 67_108_863;
    /// Smallest `maxChunkBytes` a plugin may ask for.
    pub const MIN_CHUNK_BYTES: u64 = 64;
    /// One mesh, all chunks together.
    pub const MAX_MESH_BYTES: u64 = 2 * 1024 * 1024 * 1024;
    /// The whole `jobDone` message.
    pub const MAX_JOB_DONE_BYTES: usize = 64 * 1024;
    pub const MAX_TITLE_CHARS: usize = 120;
    pub const MAX_MESSAGE_CHARS: usize = 2000;
    pub const MAX_WARNINGS: usize = 50;
    /// Host deadlines.
    pub const SCENE_READ_TIMEOUT: Duration = Duration::from_secs(15);
    pub const MESH_READ_TIMEOUT: Duration = Duration::from_secs(300);
    pub const JOB_TIMEOUT: Duration = Duration::from_secs(30 * 60);
    /// `jobCancel` → `jobCancelled`, after that the host ends the process.
    pub const CANCEL_GRACE: Duration = Duration::from_secs(2);
}

/// Error and warning codes. Strings, not an enum: a later host may add codes,
/// and the contract says to show an unknown one as a general error.
pub mod codes {
    pub const UNKNOWN_MODEL: &str = "unknown-model";
    pub const STALE_REVISION: &str = "stale-revision";
    pub const MESH_TOO_LARGE: &str = "mesh-too-large";
    pub const NOT_PERMITTED: &str = "not-permitted";
    pub const UNSUPPORTED_CONTRACT_VERSION: &str = "unsupported-contract-version";
    pub const NO_SCENE: &str = "no-scene";
    pub const GEOMETRY_PENDING: &str = "geometry-pending";
    pub const INVALID_REQUEST: &str = "invalid-request";
    pub const INTERNAL: &str = "internal";
    /// The nine `readError` codes.
    pub const READ_ERROR_CODES: [&str; 9] = [
        UNKNOWN_MODEL,
        STALE_REVISION,
        MESH_TOO_LARGE,
        NOT_PERMITTED,
        UNSUPPORTED_CONTRACT_VERSION,
        NO_SCENE,
        GEOMETRY_PENDING,
        INVALID_REQUEST,
        INTERNAL,
    ];
    /// Plugin's own `jobDone` codes.
    pub const UNSUPPORTED_SCOPE: &str = "unsupported-scope";
    pub const NO_MODELS: &str = "no-models";
    pub const ANALYSIS_FAILED: &str = "analysis-failed";
    /// Warning codes.
    pub const GEOMETRY_UNAVAILABLE: &str = "geometry-unavailable";
    pub const GEOMETRY_REDUCED: &str = "geometry-reduced";
    pub const UNKNOWN_PLATE: &str = "unknown-plate";
    pub const UNBAKED_MODIFIERS: &str = "unbaked-modifiers";
}

// ---------------------------------------------------------------- job ----

/// One job as the plugin sees it.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct JobRequest {
    /// Message id: `progress`, `jobDone` and `jobCancelled` carry it.
    pub id: u64,
    /// Globally unique job id (for result files and logs).
    pub job_id: String,
    pub kind: String,
    pub params: serde_json::Value,
}

impl JobRequest {
    pub fn new(id: u64, job_id: &str, kind: &str, params: serde_json::Value) -> Self {
        Self {
            id,
            job_id: job_id.to_string(),
            kind: kind.to_string(),
            params,
        }
    }

    /// The job's scope. Empty params or no `scope`: everything visible.
    pub fn scope(&self) -> JobScope {
        let include_hidden = self
            .params
            .get("includeHidden")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let Some(scope) = self.params.get("scope") else {
            return JobScope::All { include_hidden };
        };
        let ids = |key: &str| -> Vec<String> {
            scope
                .get(key)
                .and_then(serde_json::Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        match scope.get("kind").and_then(serde_json::Value::as_str) {
            Some("all") => JobScope::All { include_hidden },
            Some("plates") => JobScope::Plates {
                plate_ids: ids("plateIds"),
                include_hidden,
            },
            Some("models") => JobScope::Models {
                model_ids: ids("modelIds"),
            },
            // Actions contract v2 only: the job needs no scene.
            Some("none") => JobScope::NoScene,
            other => JobScope::Unsupported {
                kind: other.unwrap_or("").to_string(),
            },
        }
    }
}

/// `job.params.scope`. A work order, not an access limit.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum JobScope {
    All { include_hidden: bool },
    Plates { plate_ids: Vec<String>, include_hidden: bool },
    /// Explicit choice: hidden models count. No plate-wide totals.
    Models { model_ids: Vec<String> },
    /// `{"kind":"none"}` (actions contract v2): the action needs no scene. The
    /// host offers no reads in such a job and refuses them with `not-permitted`.
    NoScene,
    /// Unknown `kind`: compute nothing, `failed` with `unsupported-scope`.
    Unsupported { kind: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub enum JobStatus {
    /// Everything computed; warnings allowed.
    Ok,
    /// Only part of it.
    Partial,
    /// No usable result; `code` is required.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct JobWarning {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub model_id: Option<String>,
}

impl JobWarning {
    pub fn new(code: &str, message: &str, model_id: Option<&str>) -> Self {
        Self {
            code: code.to_string(),
            message: message.to_string(),
            model_id: model_id.map(str::to_string),
        }
    }
}

/// `jobDone.summary`. Plain text only; RayCraft shows it as the plugin's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct JobSummary {
    pub status: JobStatus,
    /// Required for `failed`, otherwise `null`.
    pub code: Option<String>,
    pub title: String,
    pub message: String,
    /// `null` when the scene was never read.
    pub models_total: Option<u64>,
    pub models_processed: u64,
    #[serde(default)]
    pub warnings: Vec<JobWarning>,
    /// Id of the result in the plugin's data directory, never a path.
    #[serde(default)]
    pub result_id: Option<String>,
}

impl JobSummary {
    fn with(status: JobStatus, code: Option<&str>, title: &str, message: &str) -> Self {
        Self {
            status,
            code: code.map(str::to_string),
            title: title.to_string(),
            message: message.to_string(),
            models_total: None,
            models_processed: 0,
            warnings: Vec::new(),
            result_id: None,
        }
    }
    pub fn ok(title: &str, message: &str) -> Self {
        Self::with(JobStatus::Ok, None, title, message)
    }
    pub fn partial(title: &str, message: &str) -> Self {
        Self::with(JobStatus::Partial, None, title, message)
    }
    pub fn failed(code: &str, title: &str, message: &str) -> Self {
        Self::with(JobStatus::Failed, Some(code), title, message)
    }
}

/// How a plugin's `job` ended.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum JobOutcome {
    /// Sent as `jobDone`. `scene_revision` is the last revision read
    /// successfully; `None` only with `failed`.
    Done {
        scene_revision: Option<u64>,
        summary: JobSummary,
    },
    /// The plugin saw the host's `jobCancel` (`HostLink::is_cancelled`). If the
    /// host never cancelled, the SDK reports `failed` instead.
    Cancelled,
}

fn truncate_chars(text: &mut String, max: usize) -> bool {
    match text.char_indices().nth(max) {
        Some((cut, _)) => {
            text.truncate(cut);
            true
        }
        None => false,
    }
}

fn is_plain_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 120
        && id
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
        && !id.contains("..")
}

/// Brings a plugin's `jobDone` inside the contract, so a careless plugin still
/// sends a message RayCraft accepts. Returns what was corrected.
pub fn normalize_job_done(scene_revision: &mut Option<u64>, summary: &mut JobSummary) -> Vec<String> {
    normalize_job_done_with(scene_revision, summary, false)
}

/// [`normalize_job_done`] for a job that never needs the scene (actions
/// contract v2: `kind: "choices"`, or `kind: "action"` with scope `none`).
/// There `sceneRevision: null` is allowed with every status.
pub fn normalize_job_done_with(
    scene_revision: &mut Option<u64>,
    summary: &mut JobSummary,
    sceneless: bool,
) -> Vec<String> {
    let mut fixed = Vec::new();
    if !sceneless && scene_revision.is_none() && summary.status != JobStatus::Failed {
        summary.status = JobStatus::Failed;
        summary.code = Some(codes::ANALYSIS_FAILED.to_string());
        fixed.push("sceneRevision null is only allowed with failed".to_string());
    }
    match (summary.status, summary.code.is_some()) {
        (JobStatus::Failed, false) => {
            summary.code = Some(codes::ANALYSIS_FAILED.to_string());
            fixed.push("failed without code".to_string());
        }
        (JobStatus::Ok | JobStatus::Partial, true) => {
            summary.code = None;
            fixed.push("code is only for failed".to_string());
        }
        _ => {}
    }
    if summary.title.trim().is_empty() {
        summary.title = match summary.status {
            JobStatus::Ok => "Analysis finished",
            JobStatus::Partial => "Analysis partly finished",
            JobStatus::Failed => "Analysis failed",
        }
        .to_string();
        fixed.push("empty title".to_string());
    }
    if truncate_chars(&mut summary.title, limits::MAX_TITLE_CHARS) {
        fixed.push("title longer than 120 characters".to_string());
    }
    if summary.message.trim().is_empty() {
        summary.message = summary.title.clone();
        fixed.push("empty message".to_string());
    }
    if truncate_chars(&mut summary.message, limits::MAX_MESSAGE_CHARS) {
        fixed.push("message longer than 2000 characters".to_string());
    }
    if summary.models_total.is_none() && summary.models_processed != 0 {
        summary.models_processed = 0;
        fixed.push("modelsProcessed without modelsTotal".to_string());
    }
    if let Some(total) = summary.models_total {
        if summary.models_processed > total {
            summary.models_processed = total;
            fixed.push("modelsProcessed above modelsTotal".to_string());
        }
    }
    if summary.warnings.len() > limits::MAX_WARNINGS {
        summary.warnings.truncate(limits::MAX_WARNINGS);
        fixed.push("more than 50 warnings".to_string());
    }
    for warning in &mut summary.warnings {
        if truncate_chars(&mut warning.message, limits::MAX_MESSAGE_CHARS) {
            fixed.push("warning message longer than 2000 characters".to_string());
        }
    }
    if let Some(id) = &summary.result_id {
        if !is_plain_id(id) {
            summary.result_id = None;
            fixed.push("resultId must be a plain id, not a path".to_string());
        }
    }
    // Headroom for `type`, `id` and `sceneRevision` around the summary.
    while serde_json::to_vec(summary).map(|bytes| bytes.len()).unwrap_or(0)
        > limits::MAX_JOB_DONE_BYTES - 128
        && !summary.warnings.is_empty()
    {
        summary.warnings.pop();
        if !fixed.iter().any(|item| item.starts_with("jobDone above")) {
            fixed.push("jobDone above 64 KiB, warnings dropped".to_string());
        }
    }
    fixed
}

/// Checks a raw `jobDone` message against the contract without fixing it.
/// Empty when it conforms. Used by the test host on any plugin's output.
pub fn check_job_done(message: &serde_json::Value, raw_len: usize) -> Vec<String> {
    check_job_done_with(message, raw_len, false)
}

/// [`check_job_done`] for a job that never needs the scene (see
/// [`normalize_job_done_with`]): `sceneRevision: null` is allowed with every status.
pub fn check_job_done_with(message: &serde_json::Value, raw_len: usize, sceneless: bool) -> Vec<String> {
    use serde_json::Value;
    let mut problems = Vec::new();
    if raw_len > limits::MAX_JOB_DONE_BYTES {
        problems.push(format!("jobDone is {raw_len} bytes, limit 65536"));
    }
    if !message.get("id").is_some_and(Value::is_u64) {
        problems.push("id missing or not a whole number".to_string());
    }
    let revision = message.get("sceneRevision");
    let revision_null = matches!(revision, None | Some(Value::Null));
    if !revision_null && !revision.is_some_and(Value::is_u64) {
        problems.push("sceneRevision must be a whole number or null".to_string());
    }
    let Some(summary) = message.get("summary").and_then(Value::as_object) else {
        problems.push("summary missing".to_string());
        return problems;
    };
    let status = summary.get("status").and_then(Value::as_str).unwrap_or("");
    if !matches!(status, "ok" | "partial" | "failed") {
        problems.push(format!("status '{status}' is not ok/partial/failed"));
    }
    if revision_null && status != "failed" && !sceneless {
        problems.push("sceneRevision null is only allowed with failed".to_string());
    }
    match summary.get("code") {
        Some(Value::String(code)) if status == "failed" && !code.is_empty() => {}
        Some(Value::Null) | None if status != "failed" => {}
        Some(Value::String(_)) if status != "failed" => {
            problems.push("code must be null unless failed".to_string())
        }
        _ if status == "failed" => problems.push("failed needs a code".to_string()),
        _ => problems.push("code must be a string or null".to_string()),
    }
    for (key, max) in [
        ("title", limits::MAX_TITLE_CHARS),
        ("message", limits::MAX_MESSAGE_CHARS),
    ] {
        match summary.get(key).and_then(Value::as_str) {
            Some(text) if !text.trim().is_empty() && text.chars().count() <= max => {
                if text.contains('<') && text.contains('>') {
                    problems.push(format!("{key} looks like HTML"));
                }
            }
            Some(text) if text.trim().is_empty() => problems.push(format!("{key} is empty")),
            Some(_) => problems.push(format!("{key} longer than {max} characters")),
            None => problems.push(format!("{key} missing")),
        }
    }
    let total = summary.get("modelsTotal");
    match total {
        Some(Value::Null) => {
            if summary.get("modelsProcessed").and_then(Value::as_u64) != Some(0) {
                problems.push("modelsTotal null needs modelsProcessed 0".to_string());
            }
        }
        Some(value) if value.is_u64() => {}
        _ => problems.push("modelsTotal must be a whole number or null".to_string()),
    }
    if !summary.get("modelsProcessed").is_some_and(Value::is_u64) {
        problems.push("modelsProcessed must be a whole number".to_string());
    }
    match summary.get("warnings").and_then(Value::as_array) {
        Some(list) => {
            if list.len() > limits::MAX_WARNINGS {
                problems.push(format!("{} warnings, at most 50", list.len()));
            }
            for warning in list {
                let ok = warning.get("code").is_some_and(Value::is_string)
                    && warning.get("message").is_some_and(Value::is_string)
                    && matches!(
                        warning.get("modelId"),
                        None | Some(Value::Null) | Some(Value::String(_))
                    );
                if !ok {
                    problems.push(format!("malformed warning {warning}"));
                }
            }
        }
        None => problems.push("warnings must be present (may be empty)".to_string()),
    }
    match summary.get("resultId") {
        None | Some(Value::Null) => {}
        Some(Value::String(id)) if is_plain_id(id) => {}
        Some(other) => problems.push(format!("resultId {other} is not a plain id")),
    }
    problems
}

// -------------------------------------------------------------- scene ----

/// `sceneRead` (plugin → host).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SceneReadRequest {
    pub id: u64,
    pub contract: String,
    pub contract_version: u32,
}

impl SceneReadRequest {
    pub fn new(id: u64) -> Self {
        Self {
            id,
            contract: SCENE_READ_CONTRACT.to_string(),
            contract_version: READ_CONTRACT_VERSION,
        }
    }
}

fn default_true() -> bool {
    true
}

/// `sceneReadResult` (host → plugin).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SceneReadResult {
    pub id: u64,
    pub contract: String,
    pub contract_version: u32,
    #[serde(default)]
    pub app_version: String,
    /// Revisions count per program start: compare only with this id.
    #[serde(default)]
    pub host_session_id: String,
    pub scene_revision: u64,
    #[serde(default)]
    pub units: String,
    #[serde(default)]
    pub coordinate_system: String,
    #[serde(default)]
    pub plate_origin_mode: String,
    #[serde(default)]
    pub plates: Vec<Plate>,
    #[serde(default)]
    pub printer: Printer,
    #[serde(default)]
    pub resin: Resin,
    /// All models, hidden ones with `visible: false`.
    #[serde(default)]
    pub models: Vec<SceneModel>,
    #[serde(default)]
    pub supports: Supports,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Plate {
    pub plate_id: String,
    pub index: u32,
    /// Plate-local = world − offsetMm.
    pub offset_mm: [f64; 2],
    pub bounds_mm: Bounds2,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Bounds2 {
    pub min: [f64; 2],
    pub max: [f64; 2],
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Printer {
    /// `null` for a user's own printer.
    pub preset_id: Option<String>,
    pub profile_id: Option<String>,
    pub display: Display,
    /// X and Y may differ (say 14 and 19 µm).
    pub pixel_size_um: Xy,
    pub build_volume_mm: BuildVolume,
}

impl Printer {
    /// Plate size in mm: `buildVolumeMm`, or resolution × pixel size.
    pub fn plate_size_mm(&self) -> [f64; 2] {
        [
            self.build_volume_mm.width.unwrap_or(
                self.display.resolution_x as f64 * self.pixel_size_um.x / 1000.0,
            ),
            self.build_volume_mm.depth.unwrap_or(
                self.display.resolution_y as f64 * self.pixel_size_um.y / 1000.0,
            ),
        ]
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Display {
    pub resolution_x: u32,
    pub resolution_y: u32,
    pub mirror_x: bool,
    pub mirror_y: bool,
    pub output_format: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Xy {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Xyz {
    pub x: f64,
    pub y: f64,
    pub z: f64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct BuildVolume {
    pub width: Option<f64>,
    pub depth: Option<f64>,
    pub height: Option<f64>,
}

/// Effective resin values for the output format, local edits included.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Resin {
    pub profile_id: Option<String>,
    pub name: Option<String>,
    pub brand: Option<String>,
    pub resin_family: Option<String>,
    pub layer_height_mm: Option<f64>,
    pub normal_exposure_sec: Option<f64>,
    pub bottom_exposure_sec: Option<f64>,
    pub bottom_layer_count: Option<u32>,
    pub scale_compensation_pct: Option<Xyz>,
    pub bottom_tolerance_mm: Option<f64>,
    pub lift_distance_mm: Option<f64>,
    pub lift_speed_mm_min: Option<f64>,
    pub retract_speed_mm_min: Option<f64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Supports {
    /// Supports and rafts are their own state, not in the model mesh.
    pub included_in_mesh: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SceneModel {
    pub model_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_true")]
    pub visible: bool,
    #[serde(default)]
    pub plate_id: Option<String>,
    pub geometry_revision: u64,
    /// `null` until the welded count is known (after `meshRead`).
    #[serde(default)]
    pub vertex_count: Option<u64>,
    #[serde(default)]
    pub triangle_count: u64,
    #[serde(default)]
    pub transform: Transform,
    /// Always `null` in v1: the plugin computes its own analysis.
    #[serde(default)]
    pub analysis: Option<serde_json::Value>,
    /// Large binary STL loaded reduced; slicing uses the same reduced mesh.
    #[serde(default)]
    pub geometry_reduced: bool,
    #[serde(default)]
    pub original_triangle_count: Option<u64>,
    /// Hollowing etc. only applied at output: the cavity is not in the mesh.
    #[serde(default)]
    pub unbaked_modifiers: bool,
    #[serde(default)]
    pub resin_profile_id: Option<String>,
}

/// `w = T(pos)·Rz·Ry·Rx·S·(v − centerOffset)`; `modelToWorld` column-major.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Transform {
    pub position_mm: [f64; 3],
    pub rotation_rad: [f64; 3],
    pub rotation_convention: String,
    pub scale: [f64; 3],
    pub center_offset_mm: [f64; 3],
    pub model_to_world: [f64; 16],
    pub matrix_order: String,
    /// `det(S) < 0`: swap index 2 and 3 for outward world normals.
    pub mirrored: bool,
}

impl Transform {
    /// A model-space point in world mm, through `modelToWorld`.
    pub fn apply(&self, point: [f64; 3]) -> [f64; 3] {
        let m = &self.model_to_world;
        [
            m[0] * point[0] + m[4] * point[1] + m[8] * point[2] + m[12],
            m[1] * point[0] + m[5] * point[1] + m[9] * point[2] + m[13],
            m[2] * point[0] + m[6] * point[1] + m[10] * point[2] + m[14],
        ]
    }

    /// `modelToWorld` recomputed from the parts (extrinsic XYZ), column-major.
    /// A plugin can compare it with the host's matrix.
    pub fn composed_matrix(&self) -> [f64; 16] {
        let [rx, ry, rz] = self.rotation_rad;
        let (sx, cx) = rx.sin_cos();
        let (sy, cy) = ry.sin_cos();
        let (sz, cz) = rz.sin_cos();
        // R = Rz·Ry·Rx (row-major r[row][col]).
        let r = [
            [cz * cy, cz * sy * sx - sz * cx, cz * sy * cx + sz * sx],
            [sz * cy, sz * sy * sx + cz * cx, sz * sy * cx - cz * sx],
            [-sy, cy * sx, cy * cx],
        ];
        let s = self.scale;
        let c = self.center_offset_mm;
        let p = self.position_mm;
        let mut out = [0.0; 16];
        for row in 0..3 {
            let mut translation = p[row];
            for col in 0..3 {
                let value = r[row][col] * s[col];
                out[col * 4 + row] = value;
                translation -= value * c[col];
            }
            out[12 + row] = translation;
        }
        out[15] = 1.0;
        out
    }
}

// --------------------------------------------------------------- mesh ----

/// `meshRead` (plugin → host).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MeshReadRequest {
    pub id: u64,
    pub contract: String,
    pub contract_version: u32,
    pub model_id: String,
    /// The revision the plugin read; a newer scene answers `stale-revision`.
    pub scene_revision: u64,
    /// v1 hosts serve `model` only; `world` is `invalid-request`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    /// 64 … 67 108 863; the host may cut smaller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_chunk_bytes: Option<u64>,
}

impl MeshReadRequest {
    pub fn new(id: u64, model_id: &str, scene_revision: u64, max_chunk_bytes: Option<u64>) -> Self {
        Self {
            id,
            contract: MESH_READ_CONTRACT.to_string(),
            contract_version: READ_CONTRACT_VERSION,
            model_id: model_id.to_string(),
            scene_revision,
            space: Some("model".to_string()),
            max_chunk_bytes,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct BufferView {
    pub dtype: String,
    pub components: u32,
    pub byte_offset: u64,
    pub byte_length: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct ChunkDecl {
    pub chunk_index: u64,
    pub byte_offset: u64,
    pub byte_length: u64,
    pub sha256: String,
}

/// `meshReadResult` header; `chunkCount` bulk frames follow in order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct MeshReadResult {
    pub id: u64,
    pub contract: String,
    pub contract_version: u32,
    pub model_id: String,
    pub scene_revision: u64,
    pub geometry_revision: u64,
    #[serde(default)]
    pub space: String,
    #[serde(default)]
    pub units: String,
    #[serde(default)]
    pub byte_order: String,
    pub vertex_count: u64,
    pub triangle_count: u64,
    pub positions: BufferView,
    pub indices: BufferView,
    pub bulk_bytes: u64,
    pub bulk_sha256: String,
    pub chunk_count: u64,
    pub chunks: Vec<ChunkDecl>,
    /// Optional. RayCraft does not send it (see [`mesh_read_header`]): the
    /// positions are in model space, place them with the scene model's
    /// `transform.modelToWorld`. A host may add it; it then equals the scene's.
    #[serde(default)]
    pub transform: Option<Transform>,
}

/// The `meshReadResult` header exactly as RayCraft sends it, before the
/// hashes: every `sha256` and `bulkSha256` are 64 zeros for the sender to
/// fill in. RayCraft and the test host both build the header here, so the
/// test data cannot drift from what the real host sends. There is no
/// `transform`: positions are model space (`space: "model"`, millimetres,
/// welded little-endian f32 XYZ, then u32 triangle indices).
///
/// `position_bytes` is 12 × vertex count; `chunk_bytes` the chunk size the
/// sender cuts the bulk into. With zero positions it is a lower bound of the
/// final header (more vertices can only widen numbers and add chunks).
pub fn mesh_read_header(
    request: &MeshReadRequest,
    geometry_revision: u64,
    triangle_count: u64,
    position_bytes: u64,
    chunk_bytes: u64,
) -> Result<serde_json::Value, (&'static str, &'static str)> {
    const LARGE: (&str, &str) = (codes::MESH_TOO_LARGE, "mesh exceeds 2 GiB");
    const SMALL: (&str, &str) = (codes::INVALID_REQUEST, "maxChunkBytes too small for this mesh; use at least 1048576");
    let index_bytes = triangle_count.checked_mul(12).ok_or(LARGE)?;
    let bytes = index_bytes.checked_add(position_bytes).ok_or(LARGE)?;
    if bytes > limits::MAX_MESH_BYTES {
        return Err(LARGE);
    }
    if chunk_bytes == 0 {
        return Err(SMALL);
    }
    let count = bytes.div_ceil(chunk_bytes);
    // Even just the mandatory hex digits would exceed the JSON budget.
    if count * 64 > limits::MAX_RESULT_HEADER_BYTES as u64 {
        return Err(SMALL);
    }
    let zeros = "0".repeat(64);
    let chunks: Vec<_> = (0..count)
        .map(|i| serde_json::json!({"chunkIndex":i,"byteOffset":i*chunk_bytes,"byteLength":chunk_bytes.min(bytes-i*chunk_bytes),"sha256":zeros}))
        .collect();
    let value = serde_json::json!({"type":"meshReadResult","id":request.id,"contract":request.contract,"contractVersion":request.contract_version,
        "modelId":request.model_id,"sceneRevision":request.scene_revision,"geometryRevision":geometry_revision,"space":"model","units":"mm","byteOrder":"little-endian",
        "vertexCount":position_bytes/12,"triangleCount":triangle_count,
        "positions":{"dtype":"f32","components":3,"byteOffset":0,"byteLength":position_bytes},
        "indices":{"dtype":"u32","components":3,"byteOffset":position_bytes,"byteLength":index_bytes},
        "bulkBytes":bytes,"bulkSha256":zeros,"chunkCount":count,"chunks":chunks});
    if serde_json::to_vec(&value).map(|b| b.len()).unwrap_or(usize::MAX) > limits::MAX_RESULT_HEADER_BYTES {
        return Err(SMALL);
    }
    Ok(value)
}

fn is_hex_sha(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Everything about a `meshReadResult` header that can be checked before the
/// chunks arrive. `Err` names the first problem.
pub fn check_mesh_header(result: &MeshReadResult) -> Result<(), String> {
    if result.contract != MESH_READ_CONTRACT || result.contract_version != READ_CONTRACT_VERSION {
        return Err(format!(
            "contract {} v{} (expected {MESH_READ_CONTRACT} v1)",
            result.contract, result.contract_version
        ));
    }
    if result.space != "model" {
        return Err(format!("space '{}' (v1 serves model only)", result.space));
    }
    if result.byte_order != "little-endian" {
        return Err(format!("byteOrder '{}'", result.byte_order));
    }
    if result.vertex_count > u32::MAX as u64 {
        return Err("more vertices than u32 indices can address".to_string());
    }
    let positions = result
        .vertex_count
        .checked_mul(12)
        .ok_or("vertexCount overflows")?;
    let indices = result
        .triangle_count
        .checked_mul(12)
        .ok_or("triangleCount overflows")?;
    let p = &result.positions;
    if p.dtype != "f32" || p.components != 3 || p.byte_offset != 0 || p.byte_length != positions {
        return Err(format!("positions view {p:?} does not match vertexCount"));
    }
    let i = &result.indices;
    if i.dtype != "u32" || i.components != 3 || i.byte_offset != positions || i.byte_length != indices
    {
        return Err(format!("indices view {i:?} does not match triangleCount"));
    }
    if result.bulk_bytes != positions + indices {
        return Err("bulkBytes is not positions + indices".to_string());
    }
    if result.bulk_bytes > limits::MAX_MESH_BYTES {
        return Err("mesh above 2 GiB".to_string());
    }
    if !is_hex_sha(&result.bulk_sha256) {
        return Err("bulkSha256 is not 64 lower-case hex digits".to_string());
    }
    if result.chunk_count != result.chunks.len() as u64 {
        return Err("chunkCount does not match chunks".to_string());
    }
    let mut offset = 0u64;
    for (index, chunk) in result.chunks.iter().enumerate() {
        if chunk.chunk_index != index as u64 || chunk.byte_offset != offset {
            return Err(format!("chunk {index} is out of order or leaves a gap"));
        }
        if chunk.byte_length == 0 || chunk.byte_length > limits::MAX_CHUNK_BYTES {
            return Err(format!("chunk {index} has {} bytes", chunk.byte_length));
        }
        if !is_hex_sha(&chunk.sha256) {
            return Err(format!("chunk {index} sha256 is not hex"));
        }
        offset += chunk.byte_length;
    }
    if offset != result.bulk_bytes {
        return Err("chunks do not add up to bulkBytes".to_string());
    }
    Ok(())
}

/// One model's welded mesh, checked: every chunk and the total hash matched
/// and every index names a vertex. Coordinates are in the model's file space;
/// world = `transform.apply(position)`.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct MeshData {
    pub result: MeshReadResult,
    bulk: Vec<u8>,
}

impl MeshData {
    /// Checks `bulk` against `result` (lengths, hashes, index range).
    pub fn new(result: MeshReadResult, bulk: Vec<u8>) -> Result<Self, String> {
        check_mesh_header(&result)?;
        if bulk.len() as u64 != result.bulk_bytes {
            return Err("bulk length does not match bulkBytes".to_string());
        }
        for chunk in &result.chunks {
            let part = &bulk[chunk.byte_offset as usize..(chunk.byte_offset + chunk.byte_length) as usize];
            if crate::sha256::sha256_hex(part) != chunk.sha256 {
                return Err(format!("chunk {} sha256 mismatch", chunk.chunk_index));
            }
        }
        if crate::sha256::sha256_hex(&bulk) != result.bulk_sha256 {
            return Err("bulkSha256 mismatch".to_string());
        }
        let mesh = Self { result, bulk };
        let vertices = mesh.vertex_count() as u32;
        for triangle in 0..mesh.triangle_count() {
            if mesh.triangle(triangle).iter().any(|index| *index >= vertices) {
                return Err(format!("triangle {triangle} names a vertex past vertexCount"));
            }
        }
        Ok(mesh)
    }

    pub fn vertex_count(&self) -> usize {
        self.result.vertex_count as usize
    }

    pub fn triangle_count(&self) -> usize {
        self.result.triangle_count as usize
    }

    pub fn position(&self, index: usize) -> [f32; 3] {
        let at = index * 12;
        let read = |offset: usize| {
            f32::from_le_bytes(self.bulk[at + offset..at + offset + 4].try_into().expect("4 bytes"))
        };
        [read(0), read(4), read(8)]
    }

    /// Indices as stored; for a mirrored transform swap the 2nd and 3rd.
    pub fn triangle(&self, index: usize) -> [u32; 3] {
        let at = self.result.indices.byte_offset as usize + index * 12;
        let read = |offset: usize| {
            u32::from_le_bytes(self.bulk[at + offset..at + offset + 4].try_into().expect("4 bytes"))
        };
        [read(0), read(4), read(8)]
    }

    pub fn bulk(&self) -> &[u8] {
        &self.bulk
    }
}

// -------------------------------------------------------------- error ----

/// `readError` (host → plugin): the answer to a request that failed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ReadError {
    pub id: u64,
    #[serde(default)]
    pub contract: String,
    #[serde(default)]
    pub contract_version: u32,
    pub code: String,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub retryable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_scene_revision: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_vertices: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub supported_versions: Option<Vec<u32>>,
}

impl ReadError {
    pub fn new(id: u64, contract: &str, code: &str, message: &str, retryable: bool) -> Self {
        Self {
            id,
            contract: contract.to_string(),
            contract_version: READ_CONTRACT_VERSION,
            code: code.to_string(),
            message: message.to_string(),
            retryable,
            current_scene_revision: None,
            limit_vertices: None,
            limit_bytes: None,
            supported_versions: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data_dir() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/read_data")
    }

    #[test]
    fn scope_defaults_and_kinds() {
        let job = |params: serde_json::Value| JobRequest::new(1, "j", "analyze", params);
        assert_eq!(
            job(serde_json::Value::Null).scope(),
            JobScope::All { include_hidden: false }
        );
        assert_eq!(
            job(serde_json::json!({"includeHidden": true})).scope(),
            JobScope::All { include_hidden: true }
        );
        assert_eq!(
            job(serde_json::json!({"scope":{"kind":"plates","plateIds":["p-1"]}})).scope(),
            JobScope::Plates { plate_ids: vec!["p-1".into()], include_hidden: false }
        );
        assert_eq!(
            job(serde_json::json!({"scope":{"kind":"models","modelIds":["m-1"]},"includeHidden":false})).scope(),
            JobScope::Models { model_ids: vec!["m-1".into()] }
        );
        assert_eq!(
            job(serde_json::json!({"scope":{"kind":"layers"}})).scope(),
            JobScope::Unsupported { kind: "layers".into() }
        );
    }

    #[test]
    fn the_contract_example_job_done_conforms() {
        let text = r#"{ "type": "jobDone", "id": 7, "sceneRevision": 42,
          "summary": { "status": "partial", "code": null, "title": "2 von 3 Modellen geprüft",
            "message": "Kurzer Text für den Nutzer.", "modelsTotal": 3, "modelsProcessed": 2,
            "warnings": [{ "code": "geometry-reduced", "message": "…", "modelId": "m-0001-box" }],
            "resultId": "2026-12-28-0001" } }"#;
        let value: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(check_job_done(&value, text.len()), Vec::<String>::new());
        let parsed: JobSummary = serde_json::from_value(value["summary"].clone()).unwrap();
        assert_eq!(parsed.status, JobStatus::Partial);
        assert_eq!(parsed.warnings[0].model_id.as_deref(), Some("m-0001-box"));
    }

    #[test]
    fn normalize_brings_a_careless_summary_inside_the_contract() {
        let mut summary = JobSummary::ok("", "");
        summary.title = "x".repeat(500);
        summary.models_processed = 4;
        summary.result_id = Some("C:\\results\\a.json".into());
        summary.warnings = (0..80)
            .map(|index| JobWarning::new("w", &"y".repeat(3000), Some(&format!("m-{index}"))))
            .collect();
        let mut revision = None;
        let fixed = normalize_job_done(&mut revision, &mut summary);
        assert!(!fixed.is_empty());
        let message = serde_json::json!({"type":"jobDone","id":1,"sceneRevision":revision,"summary":summary});
        let raw = serde_json::to_vec(&message).unwrap();
        assert_eq!(check_job_done(&message, raw.len()), Vec::<String>::new(), "{fixed:?}");
        assert_eq!(summary.status, JobStatus::Failed);
        assert_eq!(summary.code.as_deref(), Some(codes::ANALYSIS_FAILED));
        assert!(raw.len() <= limits::MAX_JOB_DONE_BYTES);
    }

    #[test]
    fn check_job_done_names_contract_breaks() {
        let bad = serde_json::json!({"type":"jobDone","id":1,"sceneRevision":null,
            "summary":{"status":"ok","code":"x","title":"","message":"m","modelsTotal":null,"modelsProcessed":2,"resultId":"../a"}});
        let problems = check_job_done(&bad, 100);
        for needle in ["null is only", "code must be null", "title is empty", "modelsProcessed 0", "warnings must", "resultId"] {
            assert!(problems.iter().any(|p| p.contains(needle)), "{needle}: {problems:?}");
        }
    }

    #[test]
    fn composed_matrix_matches_the_example_scene() {
        let text = std::fs::read_to_string(data_dir().join("scene_read_response.json")).unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
        value.as_object_mut().unwrap().remove("type");
        let scene: SceneReadResult = serde_json::from_value(value).unwrap();
        assert_eq!(scene.models.len(), 4);
        for model in &scene.models {
            let ours = model.transform.composed_matrix();
            for (a, b) in ours.iter().zip(model.transform.model_to_world.iter()) {
                assert!((a - b).abs() < 1e-6, "{}: {ours:?}", model.model_id);
            }
        }
        assert_eq!(scene.printer.plate_size_mm(), [138.24, 77.76]);
        assert!(!scene.supports.included_in_mesh);
        assert!(scene.models.iter().all(|model| model.analysis.is_none()));
    }

    /// The test data's headers are the ones [`mesh_read_header`] builds (the
    /// function RayCraft sends with): same fields, same values, no `transform`.
    #[test]
    fn example_mesh_headers_are_what_the_host_builds() {
        let dir = data_dir();
        for index in 1..=4 {
            let text = std::fs::read_to_string(dir.join(format!("mesh_read_response_{index}.json"))).unwrap();
            let mut want: serde_json::Value = serde_json::from_str(&text).unwrap();
            let request = MeshReadRequest::new(
                want["id"].as_u64().unwrap(),
                want["modelId"].as_str().unwrap(),
                want["sceneRevision"].as_u64().unwrap(),
                None,
            );
            let chunk = want["chunks"][0]["byteLength"].as_u64().unwrap();
            let mut got = mesh_read_header(
                &request,
                want["geometryRevision"].as_u64().unwrap(),
                want["triangleCount"].as_u64().unwrap(),
                want["positions"]["byteLength"].as_u64().unwrap(),
                chunk,
            )
            .unwrap();
            for (index, part) in want["chunks"].as_array_mut().unwrap().iter_mut().enumerate() {
                part.as_object_mut().unwrap().remove("bulkFile");
                got["chunks"][index]["sha256"] = part["sha256"].clone();
            }
            got["bulkSha256"] = want["bulkSha256"].clone();
            assert_eq!(got, want, "mesh_read_response_{index}.json");
        }
    }

    #[test]
    fn example_meshes_verify_and_match_expected_values() {
        let dir = data_dir();
        let expected: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("expected_values.json")).unwrap()).unwrap();
        let tolerance = expected["tolerance"].as_f64().unwrap();
        let mut scene: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(dir.join("scene_read_response.json")).unwrap()).unwrap();
        scene.as_object_mut().unwrap().remove("type");
        let scene: SceneReadResult = serde_json::from_value(scene).unwrap();
        for index in 1..=4 {
            let text = std::fs::read_to_string(dir.join(format!("mesh_read_response_{index}.json"))).unwrap();
            let raw: serde_json::Value = serde_json::from_str(&text).unwrap();
            let mut bulk = Vec::new();
            for chunk in raw["chunks"].as_array().unwrap() {
                bulk.extend(std::fs::read(dir.join(chunk["bulkFile"].as_str().unwrap())).unwrap());
            }
            let result: MeshReadResult = serde_json::from_value(raw).unwrap();
            let mesh = MeshData::new(result, bulk).expect("example mesh verifies");
            let want = &expected["models"][&mesh.result.model_id];
            assert_eq!(mesh.vertex_count() as u64, want["vertexCount"].as_u64().unwrap());
            // Like the host: no transform in the header, the scene model places the mesh.
            assert!(mesh.result.transform.is_none());
            let model = scene.models.iter().find(|m| m.model_id == mesh.result.model_id).unwrap();
            let transform = model.transform.clone();
            let mut min = [f64::MAX; 3];
            let mut max = [f64::MIN; 3];
            for vertex in 0..mesh.vertex_count() {
                let p = mesh.position(vertex);
                let w = transform.apply([p[0] as f64, p[1] as f64, p[2] as f64]);
                for axis in 0..3 {
                    min[axis] = min[axis].min(w[axis]);
                    max[axis] = max[axis].max(w[axis]);
                }
            }
            for axis in 0..3 {
                assert!((min[axis] - want["bboxWorldMm"]["min"][axis].as_f64().unwrap()).abs() < tolerance);
                assert!((max[axis] - want["bboxWorldMm"]["max"][axis].as_f64().unwrap()).abs() < tolerance);
            }
        }
    }

    #[test]
    fn a_header_with_a_gap_or_wrong_view_is_refused() {
        let text = std::fs::read_to_string(data_dir().join("mesh_read_response_2.json")).unwrap();
        let good: MeshReadResult = serde_json::from_str(&text).unwrap();
        check_mesh_header(&good).expect("example header");
        let mut gap = good.clone();
        gap.chunks[1].byte_offset += 1;
        assert!(check_mesh_header(&gap).unwrap_err().contains("gap"));
        let mut view = good.clone();
        view.positions.dtype = "f64".into();
        assert!(check_mesh_header(&view).is_err());
        let mut world = good;
        world.space = "world".into();
        assert!(check_mesh_header(&world).is_err());
    }

    #[test]
    fn read_error_examples_parse_with_all_nine_codes() {
        let text = std::fs::read_to_string(data_dir().join("errors.json")).unwrap();
        let errors: Vec<ReadError> = serde_json::from_str(&text).unwrap();
        let mut seen: Vec<&str> = errors.iter().map(|error| error.code.as_str()).collect();
        seen.sort();
        let mut all = codes::READ_ERROR_CODES.to_vec();
        all.sort();
        assert_eq!(seen, all);
    }
}
