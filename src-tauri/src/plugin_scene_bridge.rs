//! Scene data for plugin jobs, fetched from the UI (read contract v1, `20`).
//!
//! The scene lives in the renderer; Rust keeps no copy. For each read the host
//! emits [`SCENE_REQUEST_EVENT`] with a unique request id, and the renderer
//! answers through the `plugin_scene_answer` command. An answer that arrives
//! late, twice, or for an id nobody waits for is dropped.
//!
//! The renderer also sends a fingerprint of the scene. Rust turns fingerprints
//! into `sceneRevision` numbers ([`Revisions`]): the number goes up whenever the
//! fingerprint changes. Numbers restart with each program start, so they only
//! compare together with `hostSessionId`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, SyncSender};
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use dragonfruit_plugin_sdk::read::{codes, limits};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Host → renderer: "send the scene (or only its fingerprint)".
pub const SCENE_REQUEST_EVENT: &str = "dragonfruit://plugin-scene-request";
/// Upper bound for a fingerprint; it is compared, never interpreted.
const MAX_FINGERPRINT_CHARS: usize = 512;

/// What the host needs from the renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Want {
    /// The whole `sceneReadResult` body plus the fingerprint.
    Scene,
    /// Only the fingerprint (end-of-job "stale" check).
    Fingerprint,
    Mesh,
}

/// Payload of [`SCENE_REQUEST_EVENT`].
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SceneRequest {
    pub request_id: String,
    pub job_id: String,
    pub want: Want,
}

/// What the renderer delivered.
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub fingerprint: String,
    /// The scene object for `Want::Scene`; `None` for a fingerprint only.
    pub scene: Option<Value>,
}

/// Why no snapshot came back. `code` is one of the nine read error codes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceError {
    pub code: String,
    pub message: String,
    pub retryable: bool,
}

impl SourceError {
    pub fn new(code: &str, message: impl Into<String>, retryable: bool) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            retryable,
        }
    }
}

/// Where a job's scene data comes from: the renderer in the app, a fake in tests.
pub trait SceneSource: Send + Sync {
    fn mesh(&self, _job: &str, _model: &str, _fingerprint: &str, _timeout: Duration) -> Result<Snapshot, SourceError> {
        Err(internal("mesh source unavailable"))
    }
    fn cancel_mesh(&self, _job: &str) {}
    fn snapshot(&self, job_id: &str, want: Want, timeout: Duration) -> Result<Snapshot, SourceError>;
}

/// Renderer answer as sent to `plugin_scene_answer`, before checks.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnswerBody {
    #[serde(default)]
    fingerprint: Option<String>,
    #[serde(default)]
    scene: Option<Value>,
    #[serde(default)]
    error: Option<AnswerError>,
    mesh: Option<Value>,
}

#[derive(Debug, Deserialize)]
struct AnswerError {
    code: String,
    #[serde(default)]
    message: String,
}

/// Open renderer requests, keyed by request id.
pub struct SceneBridge {
    pending: Mutex<HashMap<String, (Want, SyncSender<Result<Snapshot, SourceError>>)>>,
    next: AtomicU64,
}

/// The app's bridge; tests make their own.
pub static BRIDGE: LazyLock<SceneBridge> = LazyLock::new(SceneBridge::new);

/// Outcome of an answer, for the renderer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AnswerStatus {
    /// Delivered to the waiting job.
    Accepted,
    /// Nobody waits for this id (late, duplicate or foreign); dropped.
    Discarded,
    /// The answer was unusable (too large, not JSON, no fingerprint). The
    /// waiting job gets an `internal` read error.
    Rejected,
}

impl SceneBridge {
    pub fn new() -> Self {
        Self {
            pending: Mutex::new(HashMap::new()),
            next: AtomicU64::new(1),
        }
    }

    /// Emits one request through `emit` and waits up to `timeout` for its answer.
    pub fn ask(
        &self,
        job_id: &str,
        want: Want,
        timeout: Duration,
        emit: &dyn Fn(&SceneRequest) -> Result<(), String>,
    ) -> Result<Snapshot, SourceError> {
        let request_id = format!(
            "{}-r{}",
            host_session_id(),
            self.next.fetch_add(1, Ordering::Relaxed)
        );
        let (sender, receiver) = mpsc::sync_channel(1);
        self.pending
            .lock()
            .map_err(|_| internal("scene bridge lock poisoned"))?
            .insert(request_id.clone(), (want, sender));
        let request = SceneRequest {
            request_id: request_id.clone(),
            job_id: job_id.to_string(),
            want,
        };
        let outcome = match emit(&request) {
            Err(error) => Err(internal(format!("the scene request could not be sent: {error}"))),
            Ok(()) => match receiver.recv_timeout(timeout) {
                Ok(result) => result,
                Err(RecvTimeoutError::Timeout) => Err(SourceError::new(
                    codes::INTERNAL,
                    format!("RayCraft did not provide the scene within {} s", timeout.as_secs()),
                    true,
                )),
                Err(RecvTimeoutError::Disconnected) => Err(internal("the scene request was dropped")),
            },
        };
        self.close_request(&request_id, receiver, outcome)
    }

    fn close_request(
        &self,
        id: &str,
        receiver: mpsc::Receiver<Result<Snapshot, SourceError>>,
        outcome: Result<Snapshot, SourceError>,
    ) -> Result<Snapshot, SourceError> {
        // Serialize expiry with try_send. An accepted mesh belongs to the job
        // even if recv_timeout returned just before the sender won the lock.
        self.pending.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
        receiver.try_recv().unwrap_or(outcome)
    }

    /// Delivers the renderer's answer `payload` (JSON text) for `request_id`.
    pub fn answer(&self, request_id: &str, payload: &str) -> AnswerStatus {
        let Some(want) = self.pending.lock().ok()
            .and_then(|pending| pending.get(request_id).map(|(want, _)| *want))
        else {
            return AnswerStatus::Discarded;
        };
        // Parse outside the lock. Expiry or a duplicate may win meanwhile.
        let parsed = parse_answer(want, payload);
        let Ok(mut pending) = self.pending.lock() else {
            return AnswerStatus::Discarded;
        };
        let Some((_, sender)) = pending.remove(request_id) else {
            return AnswerStatus::Discarded;
        };
        let status = if parsed.is_ok() {
            AnswerStatus::Accepted
        } else {
            AnswerStatus::Rejected
        };
        // Keep the pending lock through the nonblocking send.
        match sender.try_send(parsed) {
            Ok(()) => status,
            Err(_) => AnswerStatus::Discarded,
        }
    }

    #[cfg(test)]
    pub fn pending_count(&self) -> usize {
        self.pending.lock().map(|pending| pending.len()).unwrap_or(0)
    }
}

fn internal(message: impl Into<String>) -> SourceError {
    SourceError::new(codes::INTERNAL, message, false)
}

/// Checks one renderer answer: at most 1 MiB, JSON, a fingerprint, and for a
/// scene request a scene object. An `error` with one of the nine read codes is
/// passed on; any other code becomes `internal`.
fn parse_answer(want: Want, payload: &str) -> Result<Snapshot, SourceError> {
    if payload.len() > limits::MAX_RESULT_HEADER_BYTES {
        return Err(internal(format!(
            "the scene is {} bytes; at most {} are allowed",
            payload.len(),
            limits::MAX_RESULT_HEADER_BYTES
        )));
    }
    let body: AnswerBody =
        serde_json::from_str(payload).map_err(|error| internal(format!("unreadable scene answer: {error}")))?;
    if let Some(error) = body.error {
        let known = codes::READ_ERROR_CODES.contains(&error.code.as_str());
        let code = if known { error.code.as_str() } else { codes::INTERNAL };
        let retryable = matches!(code, codes::GEOMETRY_PENDING | codes::NO_SCENE);
        return Err(SourceError::new(code, truncate(&error.message, limits::MAX_MESSAGE_CHARS), retryable));
    }
    let fingerprint = body
        .fingerprint
        .filter(|value| !value.is_empty() && value.chars().count() <= MAX_FINGERPRINT_CHARS)
        .ok_or_else(|| internal("the scene answer has no usable fingerprint"))?;
    let scene = match want {
        Want::Fingerprint => None,
        Want::Mesh => Some(body.mesh.ok_or_else(|| internal("missing mesh handle"))?),
        Want::Scene => match body.scene {
            Some(scene @ Value::Object(_)) => Some(scene),
            _ => return Err(internal("the scene answer has no scene object")),
        },
    };
    Ok(Snapshot { fingerprint, scene })
}

fn truncate(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// `hostSessionId`: one per program start.
pub fn host_session_id() -> &'static str {
    static ID: LazyLock<String> = LazyLock::new(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0);
        format!("hs-{:x}-{:x}", nanos, std::process::id())
    });
    &ID
}

/// Turns scene fingerprints into revision numbers: same fingerprint, same
/// number; a new one counts up.
pub struct Revisions {
    inner: Mutex<(Option<String>, u64)>,
}

impl Revisions {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new((None, 0)),
        }
    }

    /// The revision of `fingerprint`, counting up when it differs from the
    /// last one seen.
    pub fn observe(&self, fingerprint: &str) -> u64 {
        let Ok(mut inner) = self.inner.lock() else {
            return 0;
        };
        if inner.0.as_deref() != Some(fingerprint) {
            inner.0 = Some(fingerprint.to_string());
            inner.1 += 1;
        }
        inner.1
    }
}

/// The renderer as a [`SceneSource`], reached through [`BRIDGE`].
pub struct AppSceneSource<R: tauri::Runtime> {
    pub app: tauri::AppHandle<R>,
}

impl<R: tauri::Runtime> SceneSource for AppSceneSource<R> {
    fn mesh(&self, job: &str, model: &str, fingerprint: &str, timeout: Duration) -> Result<Snapshot, SourceError> {
        use tauri::Emitter as _;
        BRIDGE.ask(job, Want::Mesh, timeout, &|request| {
            self.app.emit(SCENE_REQUEST_EVENT, serde_json::json!({
                "requestId": request.request_id, "jobId": job, "want":"mesh",
                "modelId":model, "fingerprint":fingerprint
            })).map_err(|error| error.to_string())
        })
    }

    fn cancel_mesh(&self, job: &str) {
        use tauri::Emitter as _;
        let _ = self.app.emit("dragonfruit://plugin-mesh-cancel", job);
    }

    fn snapshot(&self, job_id: &str, want: Want, timeout: Duration) -> Result<Snapshot, SourceError> {
        use tauri::Emitter as _;
        BRIDGE.ask(job_id, want, timeout, &|request| {
            self.app
                .emit(SCENE_REQUEST_EVENT, request)
                .map_err(|error| error.to_string())
        })
    }
}

/// Renderer → host: the answer to one [`SCENE_REQUEST_EVENT`]. `payload` is
/// JSON text: `{"fingerprint": "...", "scene": {...}}`, or for the fingerprint
/// only `{"fingerprint": "..."}`, or `{"error": {"code": "no-scene", "message": "..."}}`.
#[tauri::command]
pub fn plugin_scene_answer(request_id: String, payload: String) -> AnswerStatus {
    BRIDGE.answer(&request_id, &payload)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    fn answer_later(bridge: &Arc<SceneBridge>, delay: Duration, payload: &'static str) -> impl Fn(&SceneRequest) -> Result<(), String> {
        let bridge = bridge.clone();
        move |request: &SceneRequest| {
            let bridge = bridge.clone();
            let id = request.request_id.clone();
            std::thread::spawn(move || {
                std::thread::sleep(delay);
                bridge.answer(&id, payload);
            });
            Ok(())
        }
    }

    #[test]
    fn a_timely_answer_arrives_and_a_late_one_is_discarded() {
        let bridge = Arc::new(SceneBridge::new());
        let emit = answer_later(&bridge, Duration::from_millis(10), r#"{"fingerprint":"a","scene":{"models":[]}}"#);
        let snapshot = bridge.ask("job-1", Want::Scene, Duration::from_secs(5), &emit).expect("answer");
        assert_eq!(snapshot.fingerprint, "a");
        assert!(snapshot.scene.is_some());

        let seen = Arc::new(Mutex::new(String::new()));
        let seen_in = seen.clone();
        let error = bridge
            .ask("job-1", Want::Fingerprint, Duration::from_millis(50), &move |request| {
                *seen_in.lock().unwrap() = request.request_id.clone();
                Ok(())
            })
            .expect_err("nobody answers");
        assert_eq!(error.code, codes::INTERNAL);
        assert!(error.retryable);
        let late_id = seen.lock().unwrap().clone();
        assert_eq!(bridge.answer(&late_id, r#"{"fingerprint":"a"}"#), AnswerStatus::Discarded);
        assert_eq!(bridge.answer("foreign-id", r#"{"fingerprint":"a"}"#), AnswerStatus::Discarded);
        assert_eq!(bridge.pending_count(), 0);
    }

    #[test]
    fn mesh_at_timeout_has_exactly_one_owner() {
        let bridge = SceneBridge::new();
        let payload = r#"{"fingerprint":"f","mesh":{"meshId":42}}"#;
        for answer_first in [true, false] {
            let (tx, rx) = mpsc::sync_channel(1);
            bridge.pending.lock().unwrap().insert("id".into(), (Want::Mesh, tx));
            assert_eq!(rx.recv_timeout(Duration::ZERO), Err(RecvTimeoutError::Timeout));
            if answer_first {
                assert_eq!(bridge.answer("id", payload), AnswerStatus::Accepted);
            }
            let result = bridge.close_request("id", rx, Err(internal("timeout")));
            if answer_first {
                assert_eq!(result.unwrap().scene.unwrap()["meshId"], 42);
            } else {
                assert_eq!(result.unwrap_err().message, "timeout");
            }
            assert_eq!(bridge.answer("id", payload), AnswerStatus::Discarded);
            assert_eq!(bridge.pending_count(), 0);
        }
    }

    #[test]
    fn answers_are_checked() {
        let big = format!(r#"{{"fingerprint":"a","scene":{{"pad":"{}"}}}}"#, "x".repeat(limits::MAX_RESULT_HEADER_BYTES));
        assert!(parse_answer(Want::Scene, &big).expect_err("too big").message.contains("at most"));
        assert!(parse_answer(Want::Scene, "not json").is_err());
        assert!(parse_answer(Want::Scene, r#"{"scene":{}}"#).is_err(), "fingerprint is required");
        assert!(parse_answer(Want::Scene, r#"{"fingerprint":"a"}"#).is_err(), "scene is required");
        assert!(parse_answer(Want::Fingerprint, r#"{"fingerprint":"a"}"#).is_ok());
        let error = parse_answer(Want::Scene, r#"{"error":{"code":"no-scene","message":"leer"}}"#).expect_err("error");
        assert_eq!((error.code.as_str(), error.retryable), (codes::NO_SCENE, true));
        let error = parse_answer(Want::Scene, r#"{"error":{"code":"made-up"}}"#).expect_err("error");
        assert_eq!(error.code, codes::INTERNAL);
    }

    #[test]
    fn a_rejected_answer_ends_the_wait_with_internal() {
        let bridge = Arc::new(SceneBridge::new());
        let emit = answer_later(&bridge, Duration::from_millis(10), "{}");
        let error = bridge.ask("job", Want::Scene, Duration::from_secs(5), &emit).expect_err("rejected");
        assert_eq!(error.code, codes::INTERNAL);
    }

    #[test]
    fn revisions_count_up_only_on_change() {
        let revisions = Revisions::new();
        assert_eq!(revisions.observe("a"), 1);
        assert_eq!(revisions.observe("a"), 1);
        assert_eq!(revisions.observe("b"), 2);
        assert_eq!(revisions.observe("a"), 3);
        assert!(host_session_id().starts_with("hs-"));
        assert_eq!(host_session_id(), host_session_id());
    }
}
