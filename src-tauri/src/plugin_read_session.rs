//! Job sessions for protocol-3 plugins ("Mit Plugin analysieren").
//!
//! One process per job, ended afterwards (pattern of `import_with_plugin`).
//! Only here may a plugin ask for data: `sceneRead` is answered from a
//! [`SceneSource`], `meshRead` requires a separate grant (`hostApi` 2). In encode,
//! import, preview and network sessions any request stays a protocol error.
//!
//! Every write goes through a writer thread with a deadline, so a plugin that
//! stops reading cannot hang the host. Reads have deadlines, the whole job has
//! 30 minutes, a cancel gets 2 s, then the process and its children are ended.
//! At most one job runs at a time.

#[path = "plugin_mesh_read.rs"]
mod mesh;

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use dragonfruit_plugin_package as package;
use dragonfruit_plugin_sdk as sdk;
use sdk::read::{codes, limits};
use serde::Serialize;
use serde_json::{json, Value};

use crate::plugin_scene_bridge::{self as bridge, Revisions, SceneSource, Want};
use crate::plugin_sideload;
use crate::plugin_sideload_runtime::{self as runtime, FrameStream};

/// Host → renderer: `{ jobId, done, total }`.
pub const JOB_PROGRESS_EVENT: &str = "dragonfruit://plugin-job-progress";
/// Host → renderer: a [`JobResult`], exactly once per started job.
pub const JOB_RESULT_EVENT: &str = "dragonfruit://plugin-job-result";
/// Host → renderer (actions contract v2): one checked result block,
/// `{ jobId, index, block }`, before the job's [`JOB_RESULT_EVENT`]. One event
/// per block (at most 1 MiB each), never all blocks in one event.
pub const JOB_BLOCK_EVENT: &str = "dragonfruit://plugin-job-block";
/// Host features of the actions contract this RayCraft serves.
pub const ACTIONS_HOST_FEATURES: [&str; 1] = [sdk::actions::FEATURE_ACTIONS];

/// Deadlines of one job. [`Limits::default`] is the contract; tests shorten them.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub handshake: Duration,
    pub job: Duration,
    pub scene_read: Duration,
    pub write: Duration,
    pub cancel_grace: Duration,
    /// Quiet time after `ready`: a request before the job is a protocol error.
    pub before_job: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            handshake: runtime::HANDSHAKE_TIMEOUT,
            job: limits::JOB_TIMEOUT,
            scene_read: limits::SCENE_READ_TIMEOUT,
            write: Duration::from_secs(15),
            cancel_grace: limits::CANCEL_GRACE,
            before_job: Duration::from_millis(100),
        }
    }
}

/// How a job ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Outcome {
    /// The plugin sent a valid `jobDone` (its `status` may still be failed).
    Done,
    Cancelled,
    /// No usable end: see `failure`.
    Failed,
}

/// Why a job has no `jobDone`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum FailureKind {
    /// Not started: protocol, `hostApi`, capability, not installed.
    Refused,
    /// Could not start or the handshake failed.
    Start,
    /// The process ended during the job.
    Crash,
    /// Handshake or job deadline passed.
    Timeout,
    /// The plugin did not read what the host wrote.
    NotReading,
    /// The plugin broke the protocol (second open request, request outside
    /// the job, invalid `jobDone`, unexpected message, `error`).
    Protocol,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub kind: FailureKind,
    /// Host text (English, for the log and as detail), never from the plugin
    /// unless it says "plugin error".
    pub message: String,
    /// Actions contract v2 host code (`result-too-large`, `too-many-blocks`).
    /// Absent for every v1 failure, so the v1 shape is unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// What became of a job's result blocks (actions contract v2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockCounts {
    /// Sent to the UI as [`JOB_BLOCK_EVENT`].
    pub shown: u32,
    /// Unknown type or a later step's type: not shown.
    pub hidden: u32,
    /// Broke the contract (`invalid-block`): dropped.
    pub invalid: u32,
}

/// Payload of [`JOB_BLOCK_EVENT`].
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BlockEvent {
    pub job_id: String,
    /// Order of arrival among the shown blocks, from 0.
    pub index: u32,
    pub block: Value,
}

/// What a job is: the v1 `analyze` job or an action of contract v2.
pub struct JobSpec {
    /// `analyze`, `action` or `choices`.
    pub kind: String,
    pub params: Value,
    /// Offer `actions2` (the manifest's menu is valid).
    pub actions2: bool,
    /// Scope none / choices: no reads offered, every read refused.
    pub sceneless: bool,
    /// The action's own deadline; the job takes the shorter one.
    pub timeout: Option<Duration>,
    pub on_block: Box<dyn Fn(BlockEvent) + Send + Sync>,
}

impl std::fmt::Debug for JobSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobSpec")
            .field("kind", &self.kind)
            .field("params", &self.params)
            .field("actions2", &self.actions2)
            .field("sceneless", &self.sceneless)
            .field("timeout", &self.timeout)
            .finish_non_exhaustive()
    }
}

impl JobSpec {
    /// The v1 job: `analyze` over the whole scene, nothing new offered.
    pub fn analyze() -> Self {
        Self {
            kind: sdk::read::JOB_KIND_ANALYZE.to_string(),
            params: job_params(),
            actions2: false,
            sceneless: false,
            timeout: None,
            on_block: Box::new(|_| {}),
        }
    }
}

/// `jobDone.summary` after the contract check. `title`, `message` and warning
/// texts are statements of the plugin: show them as plain text, never as HTML
/// or link.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    /// `ok`, `partial` or `failed`.
    pub status: String,
    pub code: Option<String>,
    /// `code` is one of the nine read codes or `unsupported-scope`,
    /// `no-models`, `analysis-failed`. Otherwise show a general error with `message`.
    pub code_known: bool,
    pub title: String,
    pub message: String,
    pub models_total: Option<u64>,
    pub models_processed: u64,
    pub warnings: Vec<Warning>,
    pub result_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Warning {
    pub code: String,
    pub message: String,
    pub model_id: Option<String>,
}

/// Payload of [`JOB_RESULT_EVENT`].
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobResult {
    pub job_id: String,
    pub plugin_id: String,
    pub outcome: Outcome,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary: Option<Summary>,
    pub scene_revision: Option<u64>,
    pub host_session_id: String,
    /// `true`: the scene changed after the revision the result is based on
    /// ("veraltet"). `false`: unchanged. `null`: not checked (revision null,
    /// no `jobDone`, or the UI did not answer).
    pub stale: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub failure: Option<Failure>,
    /// Actions contract v2 only; absent in v1 jobs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocks: Option<BlockCounts>,
}

impl JobResult {
    fn new(job_id: &str, plugin_id: &str) -> Self {
        Self {
            job_id: job_id.to_string(),
            plugin_id: plugin_id.to_string(),
            outcome: Outcome::Failed,
            summary: None,
            scene_revision: None,
            host_session_id: bridge::host_session_id().to_string(),
            stale: None,
            failure: None,
            blocks: None,
        }
    }

    fn failed(mut self, kind: FailureKind, message: impl Into<String>) -> Self {
        let message = message.into();
        // A limit of the actions contract names its code first (see `handle`).
        let code = [sdk::actions::codes::RESULT_TOO_LARGE, sdk::actions::codes::TOO_MANY_BLOCKS]
            .into_iter()
            .find(|code| message.starts_with(&format!("{code}:")))
            .map(str::to_string);
        self.outcome = Outcome::Failed;
        self.failure = Some(Failure { kind, message, code });
        self
    }
}

/// What a job needs besides the plugin.
pub struct JobContext {
    pub source: Arc<dyn SceneSource>,
    pub revisions: Arc<Revisions>,
    /// Asked before every request; `false` answers `not-permitted` without
    /// asking the source.
    pub mesh_permitted: Box<dyn Fn() -> bool + Send + Sync>,
    pub permitted: Box<dyn Fn() -> bool + Send + Sync>,
    pub cancel: Arc<AtomicBool>,
    pub on_progress: Box<dyn Fn(u32, u32) + Send + Sync>,
    pub limits: Limits,
}

/// Why plugin `manifest` cannot run a job, or `None`.
pub fn job_block(manifest: &package::Manifest) -> Option<String> {
    if let Some(reason) = plugin_sideload::startup_block(manifest) {
        return Some(reason);
    }
    if manifest.entry.proto < 3 {
        return Some(format!(
            "protocol {} has no jobs (a read plugin needs protocol 3)",
            manifest.entry.proto
        ));
    }
    if !manifest.capabilities.contains(&package::Capability::SceneRead) {
        return Some("the package does not declare sceneRead".to_string());
    }
    None
}

/// `job.params` in beta.10: always the whole scene without hidden models.
pub fn job_params() -> Value {
    json!({ "scope": { "kind": "all" }, "includeHidden": false })
}

// ------------------------------------------------------------ process ----

/// Ends a process and everything it started.
#[cfg(windows)]
mod tree {
    use std::ffi::c_void;
    use std::os::windows::io::AsRawHandle;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateJobObjectW(attributes: *mut c_void, name: *const u16) -> *mut c_void;
        fn AssignProcessToJobObject(job: *mut c_void, process: *mut c_void) -> i32;
        fn TerminateJobObject(job: *mut c_void, exit_code: u32) -> i32;
        fn SetInformationJobObject(job: *mut c_void, class: i32, info: *const c_void, length: u32) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
    }

    /// `JobObjectExtendedLimitInformation`.
    const EXTENDED_LIMIT_INFORMATION: i32 = 9;
    /// `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
    const KILL_ON_JOB_CLOSE: u32 = 0x2000;

    /// `JOBOBJECT_BASIC_LIMIT_INFORMATION` (x64 and x86 layout via usize).
    #[repr(C)]
    #[derive(Default)]
    struct BasicLimits {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    /// `IO_COUNTERS`.
    #[repr(C)]
    #[derive(Default)]
    struct IoCounters([u64; 6]);

    /// `JOBOBJECT_EXTENDED_LIMIT_INFORMATION`.
    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimits {
        basic: BasicLimits,
        io: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    fn set_limit_flags(job: *mut c_void, flags: u32) -> bool {
        let info = ExtendedLimits {
            basic: BasicLimits { limit_flags: flags, ..Default::default() },
            ..Default::default()
        };
        // SAFETY: `info` is a correctly laid out JOBOBJECT_EXTENDED_LIMIT_INFORMATION
        // that outlives the call; `job` is a job handle owned by the caller.
        unsafe {
            SetInformationJobObject(
                job,
                EXTENDED_LIMIT_INFORMATION,
                &info as *const ExtendedLimits as *const c_void,
                std::mem::size_of::<ExtendedLimits>() as u32,
            ) != 0
        }
    }

    /// A Windows job object holding the plugin; children inherit it.
    ///
    /// The job carries KILL_ON_JOB_CLOSE while the plugin works: when RayCraft
    /// ends for any reason (closed, crashed, killed), Windows closes the handle
    /// and ends the plugin with everything it started. [`ProcessTree::release`]
    /// lifts that after a clean end, so a program the plugin started on purpose
    /// (a dashboard, say) outlives the job.
    pub struct ProcessTree(*mut c_void);
    // SAFETY: a job handle may be used from any thread.
    unsafe impl Send for ProcessTree {}

    impl ProcessTree {
        pub fn prepare(_command: &mut std::process::Command) {}

        pub fn adopt(child: &std::process::Child) -> Option<Self> {
            // SAFETY: plain Win32 calls on handles owned here or by `child`.
            unsafe {
                let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
                if job.is_null() {
                    return None;
                }
                if !set_limit_flags(job, KILL_ON_JOB_CLOSE) {
                    log::warn!("[plugin-job] KILL_ON_JOB_CLOSE could not be set; children may outlive RayCraft");
                }
                if AssignProcessToJobObject(job, child.as_raw_handle() as *mut c_void) == 0 {
                    CloseHandle(job);
                    return None;
                }
                Some(Self(job))
            }
        }

        pub fn kill(&self) {
            // SAFETY: the handle is valid until drop.
            unsafe {
                TerminateJobObject(self.0, 1);
            }
        }

        /// After a clean end: closing the handle no longer ends what is left.
        pub fn release(&self) {
            set_limit_flags(self.0, 0);
        }
    }

    impl Drop for ProcessTree {
        fn drop(&mut self) {
            // SAFETY: closing our own handle. Unless `release` ran, this ends
            // every process still in the job (KILL_ON_JOB_CLOSE).
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}

#[cfg(unix)]
mod tree {
    /// The plugin's own process group.
    pub struct ProcessTree(u32);

    impl ProcessTree {
        pub fn prepare(command: &mut std::process::Command) {
            use std::os::unix::process::CommandExt as _;
            command.process_group(0);
        }

        pub fn adopt(child: &std::process::Child) -> Option<Self> {
            Some(Self(child.id()))
        }

        /// Nothing to lift: a process group is not ended when RayCraft ends.
        pub fn release(&self) {}

        pub fn kill(&self) {
            let _ = std::process::Command::new("kill")
                .arg("-KILL")
                .arg(format!("-{}", self.0))
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status();
        }
    }
}

use tree::ProcessTree;

/// A failure inside the session loop.
type Fail = (FailureKind, String);

struct Writer {
    frames: Option<Sender<(sdk::FrameKind, Vec<u8>)>>,
    acks: Receiver<Result<(), String>>,
}

impl Writer {
    fn spawn(mut stdin: std::process::ChildStdin) -> Self {
        let (frames, jobs) = mpsc::channel::<(sdk::FrameKind, Vec<u8>)>();
        let (ack, acks) = mpsc::channel();
        std::thread::spawn(move || {
            for (kind, payload) in jobs {
                let result = sdk::write_frame(&mut stdin, kind, &payload)
                    .and_then(|_| stdin.flush().map_err(Into::into))
                    .map_err(|error| error.to_string());
                let failed = result.is_err();
                if ack.send(result).is_err() || failed {
                    return;
                }
            }
        });
        Self {
            frames: Some(frames),
            acks,
        }
    }

    /// Writes one JSON frame and waits at most `deadline` for it to go out.
    fn send_json(&mut self, payload: Vec<u8>, deadline: Duration) -> Result<(), Fail> {
        self.send_frame(sdk::FrameKind::Json, payload, deadline)
    }

    fn send_frame(&mut self, kind: sdk::FrameKind, payload: Vec<u8>, deadline: Duration) -> Result<(), Fail> {
        let sender = self
            .frames
            .as_ref()
            .ok_or((FailureKind::NotReading, "the writer is closed".to_string()))?;
        sender
            .send((kind, payload))
            .map_err(|_| (FailureKind::Crash, "the plugin's input is closed".to_string()))?;
        match self.acks.recv_timeout(deadline) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err((FailureKind::Crash, format!("writing to the plugin failed: {error}"))),
            Err(RecvTimeoutError::Timeout) => Err((
                FailureKind::NotReading,
                format!("the plugin did not read its input within {} s", deadline.as_secs_f32()),
            )),
            Err(RecvTimeoutError::Disconnected) => {
                Err((FailureKind::Crash, "the plugin's input is closed".to_string()))
            }
        }
    }

    fn send<T: Serialize>(&mut self, message: &T, deadline: Duration) -> Result<(), Fail> {
        let payload = serde_json::to_vec(message)
            .map_err(|error| (FailureKind::Protocol, format!("encode failed: {error}")))?;
        self.send_json(payload, deadline)
    }
}

struct Process {
    child: Child,
    tree: Option<ProcessTree>,
    writer: Writer,
    frames: FrameStream,
}

impl Process {
    fn spawn(root: &Path, plugin_id: &str, manifest: &package::Manifest) -> Result<Self, String> {
        let plugin_dir = runtime::startable_dir(root, plugin_id, manifest)?;
        let executable = runtime::resolve_executable(&plugin_dir.join("payload"))?;
        let mut command = Command::new(&executable);
        #[cfg(test)]
        runtime::TEST_ARGS.with(|args| {
            command.args(args.borrow().iter());
        });
        match plugin_sideload::ensure_data_dir(root, plugin_id) {
            Ok(data_dir) => {
                command.env(plugin_sideload::DATA_DIR_ENV, data_dir);
            }
            Err(error) => log::warn!("[plugin-job] {plugin_id}: no data dir: {error}"),
        }
        ProcessTree::prepare(&mut command);
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| format!("failed to start '{}': {error}", executable.display()))?;
        let tree = ProcessTree::adopt(&child);
        if tree.is_none() {
            log::warn!("[plugin-job] {plugin_id}: children of the plugin cannot be tracked");
        }
        let (Some(stdin), Some(stdout)) = (child.stdin.take(), child.stdout.take()) else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("the plugin's pipes are unavailable".to_string());
        };
        if let Some(stderr) = child.stderr.take() {
            runtime::forward_stderr(stderr, plugin_id.to_string());
        }
        Ok(Self {
            child,
            tree,
            writer: Writer::spawn(stdin),
            frames: runtime::spawn_reader(stdout),
        })
    }

    /// Next frame within `wait`; `Ok(None)` on a quiet `wait`.
    fn next(&self, wait: Duration) -> Result<Option<sdk::Frame>, Fail> {
        match self.frames.recv_timeout(wait) {
            Ok(Ok(Some(frame))) => Ok(Some(frame)),
            Ok(Ok(None)) | Err(RecvTimeoutError::Disconnected) => {
                Err((FailureKind::Crash, "the plugin ended during the job".to_string()))
            }
            Ok(Err(error)) => Err((FailureKind::Protocol, format!("unreadable frame: {error}"))),
            Err(RecvTimeoutError::Timeout) => Ok(None),
        }
    }

    /// Graceful: `shutdown`, then up to 500 ms for the exit, reporting any
    /// message that still arrives. Not graceful: end the whole tree at once.
    /// Returns frames seen while waiting and whether the process is gone.
    fn close(mut self, graceful: bool) -> (Vec<sdk::Frame>, bool) {
        let mut late = Vec::new();
        if graceful {
            let _ = self.writer.send(&sdk::HostMessage::Shutdown, Duration::from_millis(500));
            self.writer.frames = None;
            let deadline = Instant::now() + Duration::from_millis(500);
            while Instant::now() < deadline {
                match self.frames.recv_timeout(Duration::from_millis(20)) {
                    Ok(Ok(Some(frame))) => late.push(frame),
                    Ok(Ok(None)) | Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => {
                        if self.child.try_wait().ok().flatten().is_some() {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if self.child.try_wait().ok().flatten().is_some() {
                            break;
                        }
                    }
                }
            }
        }
        if self.child.try_wait().ok().flatten().is_none() {
            if let Some(tree) = &self.tree {
                tree.kill();
            }
            let _ = self.child.kill();
        } else if !graceful {
            // The plugin is gone; anything it started goes with it.
            if let Some(tree) = &self.tree {
                tree.kill();
            }
        } else if let Some(tree) = &self.tree {
            // A clean end: what the plugin started on purpose may stay.
            tree.release();
        }
        let _ = self.child.wait();
        let gone = self.child.try_wait().ok().flatten().is_some();
        (late, gone)
    }
}

// ---------------------------------------------------------------- run ----

static NEXT_JOB: AtomicU64 = AtomicU64::new(1);

/// A new, world-unique job id: host session plus a counter.
pub fn new_job_id() -> String {
    format!("{}-j{}", bridge::host_session_id(), NEXT_JOB.fetch_add(1, Ordering::Relaxed))
}

/// Runs one job of plugin `plugin_id` to its end and returns the result
/// ([`JobSpec::analyze`] = the v1 job). Never panics on plugin behaviour; the
/// process is gone when this returns.
pub fn run_job_spec(
    root: &Path,
    plugin_id: &str,
    manifest: &package::Manifest,
    job_id: &str,
    ctx: &JobContext,
    spec: &JobSpec,
) -> JobResult {
    run_job_inner(root, plugin_id, manifest, job_id, ctx, spec).0
}

/// [`run_job`] plus whether the process was confirmed gone (tests).
fn run_job_inner(
    root: &Path,
    plugin_id: &str,
    manifest: &package::Manifest,
    job_id: &str,
    ctx: &JobContext,
    spec: &JobSpec,
) -> (JobResult, bool) {
    let result = JobResult::new(job_id, plugin_id);
    if let Some(reason) = job_block(manifest) {
        return (result.failed(FailureKind::Refused, format!("plugin '{plugin_id}' cannot run a job: {reason}")), true);
    }
    let mut process = match Process::spawn(root, plugin_id, manifest) {
        Ok(process) => process,
        Err(error) => return (result.failed(FailureKind::Start, error), true),
    };
    let mut session = Session {
        ctx,
        spec,
        blocks: sdk::actions::BlockBudget::default(),
        counts: BlockCounts::default(),
        scene_models: std::collections::HashSet::new(),
        job_id,
        seq: NEXT_JOB.fetch_add(1, Ordering::Relaxed),
        served: HashMap::new(),
        models: HashMap::new(),
        mesh_offered: false,
        job_deadline: Instant::now() + ctx.limits.job,
        cancel_sent: None,
    };
    let ended = session.drive(&mut process, manifest);
    let graceful = matches!(ended, Ok(End::Done { .. }));
    let (late, gone) = process.close(graceful);
    let result = JobResult {
        blocks: spec.actions2.then_some(session.counts),
        ..result
    };
    let result = match ended {
        Ok(End::Done { revision, summary }) => {
            if let Some(kind) = late.iter().find_map(|frame| late_violation(frame)) {
                result.failed(FailureKind::Protocol, format!("the plugin sent {kind} after jobDone"))
            } else {
                let stale = session.stale_check(revision);
                JobResult {
                    outcome: Outcome::Done,
                    summary: Some(summary),
                    scene_revision: revision,
                    stale,
                    ..result
                }
            }
        }
        Ok(End::Cancelled) => JobResult {
            outcome: Outcome::Cancelled,
            ..result
        },
        Err((kind, message)) => {
            if session.cancel_sent.is_some() && kind != FailureKind::Protocol {
                // Ending the process was the cancel's last step.
                JobResult {
                    outcome: Outcome::Cancelled,
                    ..result
                }
            } else {
                result.failed(kind, message)
            }
        }
    };
    (result, gone)
}

fn late_violation(frame: &sdk::Frame) -> Option<&'static str> {
    let message: Value = serde_json::from_slice(&frame.payload).ok()?;
    match message.get("type").and_then(Value::as_str)? {
        "jobDone" => Some("a second jobDone"),
        "sceneRead" | "meshRead" => Some("a request"),
        "resultBlock" => Some("a result block"),
        _ => None,
    }
}

enum End {
    Done { revision: Option<u64>, summary: Summary },
    Cancelled,
}

struct Session<'c> {
    ctx: &'c JobContext,
    spec: &'c JobSpec,
    blocks: sdk::actions::BlockBudget,
    counts: BlockCounts,
    /// Every model id of every scene served in this job (block `modelId`s).
    scene_models: std::collections::HashSet<String>,
    job_id: &'c str,
    /// The `id` of the `job` message.
    seq: u64,
    /// Revisions handed to the plugin in this job, with their fingerprints.
    served: HashMap<u64, String>,
    models: HashMap<u64, HashMap<String, (u64, u64)>>,
    mesh_offered: bool,
    job_deadline: Instant,
    cancel_sent: Option<Instant>,
}

impl Session<'_> {
    fn drive(&mut self, process: &mut Process, manifest: &package::Manifest) -> Result<End, Fail> {
        let limits = self.ctx.limits;
        // Offer sceneRead only with the permission on; the SDK then answers
        // not-permitted itself, and a request anyway is still refused below.
        // A sceneless action (scope none, choices) gets no reads at all,
        // whatever the permission says (contract v2 §2.3).
        let mut features = if !self.spec.sceneless && (self.ctx.permitted)() {
            vec![sdk::read::FEATURE_SCENE_READ.to_string()]
        } else {
            Vec::new()
        };
        self.mesh_offered = !features.is_empty()
            && manifest.capabilities.contains(&package::Capability::MeshRead)
            && (self.ctx.mesh_permitted)();
        if self.mesh_offered {
            features.push(sdk::read::FEATURE_MESH_READ.to_string());
        }
        if self.spec.actions2 {
            features.push(sdk::actions::FEATURE_ACTIONS.to_string());
        }
        process
            .writer
            .send(&runtime::hello_with_features(manifest, features), limits.handshake)
            .map_err(|(kind, message)| (kind, format!("handshake: {message}")))?;
        let ready = match process.frames.recv_timeout(limits.handshake) {
            Ok(Ok(Some(frame))) => serde_json::from_slice::<sdk::PluginMessage>(&frame.payload)
                .map_err(|error| (FailureKind::Start, format!("unreadable ready message: {error}")))?,
            Ok(Ok(None)) | Err(RecvTimeoutError::Disconnected) => {
                return Err((FailureKind::Start, "the plugin ended before the handshake".to_string()))
            }
            Ok(Err(error)) => return Err((FailureKind::Start, error)),
            Err(RecvTimeoutError::Timeout) => {
                return Err((
                    FailureKind::Timeout,
                    format!("the plugin did not answer the handshake within {} s", limits.handshake.as_secs()),
                ))
            }
        };
        runtime::validate_ready(&ready, manifest).map_err(|error| (FailureKind::Start, error))?;

        // A request before the job is outside any job.
        if let Some(frame) = process.next(limits.before_job)? {
            return Err((FailureKind::Protocol, format!("message before the job: {}", describe(&frame))));
        }
        process.writer.send(
            &sdk::HostMessage::Job {
                id: self.seq,
                job_id: self.job_id.to_string(),
                kind: self.spec.kind.clone(),
                params: self.spec.params.clone(),
            },
            limits.write,
        )?;

        let job_limit = self.spec.timeout.map_or(limits.job, |own| own.min(limits.job));
        let job_deadline = Instant::now() + job_limit;
        self.job_deadline = job_deadline;
        loop {
            if let Some(end) = self.cancel_step(process)? {
                return Ok(end);
            }
            let now = Instant::now();
            if now >= job_deadline {
                return Err((
                    FailureKind::Timeout,
                    match job_limit.as_secs() {
                        secs if secs % 60 == 0 => format!("the job did not finish within {} min", secs / 60),
                        secs => format!("the job did not finish within {secs} s"),
                    },
                ));
            }
            let wait = job_deadline.saturating_duration_since(now).min(Duration::from_millis(50));
            let Some(frame) = process.next(wait)? else {
                continue;
            };
            if let Some(end) = self.handle(process, frame)? {
                return Ok(end);
            }
        }
    }

    /// Sends `jobCancel` once when asked; after the grace, the job is over.
    fn cancel_step(&mut self, process: &mut Process) -> Result<Option<End>, Fail> {
        match self.cancel_sent {
            None if self.ctx.cancel.load(Ordering::SeqCst) => {
                self.cancel_sent = Some(Instant::now());
                let message = sdk::HostMessage::JobCancel { id: self.seq };
                if process.writer.send(&message, self.ctx.limits.cancel_grace).is_err() {
                    return Ok(Some(End::Cancelled));
                }
                Ok(None)
            }
            Some(sent) if sent.elapsed() >= self.ctx.limits.cancel_grace => {
                Err((FailureKind::Timeout, "the plugin did not confirm the cancel within 2 s".to_string()))
            }
            _ => Ok(None),
        }
    }

    fn handle(&mut self, process: &mut Process, frame: sdk::Frame) -> Result<Option<End>, Fail> {
        if frame.kind != sdk::FrameKind::Json {
            return Err((FailureKind::Protocol, "unexpected bulk frame from the plugin".to_string()));
        }
        let message = serde_json::from_slice::<sdk::PluginMessage>(&frame.payload)
            .map_err(|error| (FailureKind::Protocol, format!("unreadable plugin message: {error}")))?;
        match message {
            sdk::PluginMessage::Progress { done, total, .. } => {
                (self.ctx.on_progress)(done, total);
                Ok(None)
            }
            sdk::PluginMessage::SceneRead(request) => {
                if self.cancel_sent.is_some() {
                    // The plugin will be ended shortly; no answer.
                    return Ok(None);
                }
                let reply = self.scene_read(process, &request, frame.payload.len())?;
                process.writer.send_json(reply, self.ctx.limits.write)?;
                Ok(None)
            }
            sdk::PluginMessage::MeshRead(request) => {
                if self.cancel_sent.is_some() {
                    return Ok(None);
                }
                self.mesh_read(process, &request, frame.payload.len())?;
                Ok(None)
            }
            sdk::PluginMessage::JobDone { id, scene_revision, .. } => {
                if id != self.seq {
                    return Err((FailureKind::Protocol, format!("jobDone for job {id}, expected {}", self.seq)));
                }
                let raw: Value = serde_json::from_slice(&frame.payload).unwrap_or(Value::Null);
                let summary = self.check_job_done(&raw, frame.payload.len(), scene_revision)?;
                Ok(Some(End::Done {
                    revision: scene_revision,
                    summary,
                }))
            }
            sdk::PluginMessage::ResultBlock { id, block } => {
                if !self.spec.actions2 {
                    return Err((FailureKind::Protocol, "resultBlock, but actions2 was not offered".to_string()));
                }
                if id != self.seq {
                    return Err((FailureKind::Protocol, format!("resultBlock for job {id}, expected {}", self.seq)));
                }
                self.result_block(frame.payload.len(), block)?;
                Ok(None)
            }
            sdk::PluginMessage::JobCancelled { id } => {
                if self.cancel_sent.is_some() && id == self.seq {
                    Ok(Some(End::Cancelled))
                } else {
                    Err((FailureKind::Protocol, "jobCancelled without a cancel".to_string()))
                }
            }
            sdk::PluginMessage::Error { code, message } => Err((
                FailureKind::Protocol,
                format!("plugin error {code}: {}", message.chars().take(500).collect::<String>()),
            )),
            other => Err((FailureKind::Protocol, format!("unexpected message in a job: {}", kind_of(&other)))),
        }
    }

    /// One `resultBlock`: the budget may end the job; a bad block is only
    /// dropped and counted, an unknown or later type only hidden.
    fn result_block(&mut self, raw_len: usize, block: Value) -> Result<(), Fail> {
        use sdk::actions::BlockVerdict;
        if let Err(code) = self.blocks.admit(raw_len) {
            return Err((
                FailureKind::Protocol,
                format!("{code}: block {} of {raw_len} bytes ({} bytes so far)", self.blocks.blocks + 1, self.blocks.bytes),
            ));
        }
        let id = block.get("id").and_then(Value::as_str).unwrap_or("").to_string();
        let ctx = sdk::actions::BlockContext {
            model_ids: Some(self.scene_models.clone()),
            choices_job: self.spec.kind == sdk::actions::JOB_KIND_CHOICES,
        };
        let verdict = if self.blocks.claim_id(&id) {
            sdk::actions::check_block(&block, &ctx)
        } else {
            BlockVerdict::Invalid(vec![format!("block id '{id}' used twice")])
        };
        match verdict {
            BlockVerdict::Valid(_) => {
                (self.spec.on_block)(BlockEvent { job_id: self.job_id.to_string(), index: self.counts.shown, block });
                self.counts.shown += 1;
            }
            BlockVerdict::Hidden(kind) => {
                log::info!("[plugin-job] block '{id}' of type '{kind}' hidden");
                self.counts.hidden += 1;
            }
            BlockVerdict::Invalid(problems) => {
                log::warn!("[plugin-job] {}: block '{id}' dropped: {}", sdk::actions::codes::INVALID_BLOCK, problems.join("; "));
                self.counts.invalid += 1;
            }
        }
        Ok(())
    }

    /// The answer to one `sceneRead`, as JSON bytes. While the source works,
    /// only `progress` may arrive; anything else is a second open request.
    fn check_open(&self, process: &Process) -> Result<(), Fail> {
        while let Some(frame) = process.next(Duration::ZERO)? {
            match serde_json::from_slice::<sdk::PluginMessage>(&frame.payload) {
                Ok(sdk::PluginMessage::Progress { done, total, .. }) if frame.kind == sdk::FrameKind::Json =>
                    (self.ctx.on_progress)(done, total),
                _ => return Err((FailureKind::Protocol, "only one open request during meshRead".into())),
            }
        }
        Ok(())
    }

    fn mesh_read(&mut self, process: &mut Process, r: &sdk::read::MeshReadRequest, len: usize) -> Result<(), Fail> {
        let deadline = self.job_deadline.min(Instant::now() + limits::MESH_READ_TIMEOUT);
        let write = self.ctx.limits.write;
        let error = |process: &mut Process, code: &str, msg: &str, retry| {
            process.writer.send_json(read_error_json(r.id, sdk::read::MESH_READ_CONTRACT, code, msg, retry), write)
        };
        if len > limits::MAX_REQUEST_BYTES {
            return error(process, codes::INVALID_REQUEST, "request above 64 KiB", false);
        }
        if let Some(reply) = contract_mismatch(r.id, &r.contract, r.contract_version, sdk::read::MESH_READ_CONTRACT) {
            return process.writer.send_json(reply, write);
        }
        if !self.mesh_offered || !(self.ctx.mesh_permitted)() {
            return error(process, codes::NOT_PERMITTED, "Reading model meshes is turned off.", false);
        }
        if let Err((code,msg)) = mesh::chunk_size(r) {
            return error(process, code, msg, false);
        }
        let Some(fp) = self.served.get(&r.scene_revision) else {
            return error(process, codes::INVALID_REQUEST, "sceneRevision not read by this job", false);
        };
        let Some(&(rev, tri)) = self.models.get(&r.scene_revision).and_then(|m| m.get(&r.model_id)) else {
            return error(process, codes::UNKNOWN_MODEL, "unknown model", false);
        };
        if let Err((code,msg)) = mesh::preflight(r, rev, tri) {
            return error(process, code, msg, false);
        }

        let source = self.ctx.source.clone();
        let job = self.job_id.to_owned();
        let model = r.model_id.clone();
        let fingerprint = fp.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            // Consume accepted handles even when the session has already ended.
            let result = source.mesh(&job, &model, &fingerprint, deadline.saturating_duration_since(Instant::now()))
                .and_then(|snapshot| {
                    let fail = || bridge::SourceError::new(codes::INTERNAL, "invalid mesh upload", false);
                    let handle = snapshot.scene.ok_or_else(fail)?;
                    let id = handle["meshId"].as_str().ok_or_else(fail)?;
                    let soup = crate::mesh_store::global().take_soup(id).map_err(|_| fail())?;
                    if handle["geometryRevision"].as_u64() != Some(rev) || handle["triangleCount"].as_u64() != Some(tri) {
                        return Err(fail());
                    }
                    Ok((snapshot.fingerprint, soup))
                });
            let _ = tx.send(result);
        });
        let (current, soup) = loop {
            if self.ctx.cancel.load(Ordering::SeqCst) || Instant::now() >= deadline {
                self.ctx.source.cancel_mesh(self.job_id);
                if self.ctx.cancel.load(Ordering::SeqCst) { return Ok(()); }
                return error(process, codes::INTERNAL, "mesh upload timed out", true);
            }
            if let Err(problem) = self.check_open(process) {
                self.ctx.source.cancel_mesh(self.job_id);
                return Err(problem);
            }
            match rx.recv_timeout(Duration::from_millis(10)) {
                Ok(Ok(data)) => break data,
                Ok(Err(e)) => return error(process, &e.code, &e.message, e.retryable),
                Err(RecvTimeoutError::Disconnected) => return error(process, codes::INTERNAL, "mesh source stopped", false),
                Err(RecvTimeoutError::Timeout) => {}
            }
        };
        if current != *fp {
            let mut e = sdk::read::ReadError::new(r.id, &r.contract, codes::STALE_REVISION, "scene changed", true);
            e.current_scene_revision = Some(self.ctx.revisions.observe(&current));
            return process.writer.send(&sdk::HostMessage::ReadError(e), write);
        }
        let mut violation = None;
        let encoded = mesh::encode(r, rev, tri, soup, || {
            if self.ctx.cancel.load(Ordering::SeqCst) || Instant::now() >= deadline {
                return Err((codes::INTERNAL, "mesh encoding interrupted"));
            }
            if let Err(problem) = self.check_open(process) {
                violation = Some(problem);
                return Err((codes::INTERNAL, "plugin stopped"));
            }
            Ok(())
        });
        if let Some(problem) = violation { return Err(problem); }
        if self.ctx.cancel.load(Ordering::SeqCst) { return Ok(()); }
        let out = match encoded {
            Ok(out) => out,
            Err((code,msg)) => return error(process, code, msg, false),
        };
        if !(self.ctx.mesh_permitted)() {
            return error(process, codes::NOT_PERMITTED, "Mesh permission withdrawn", false);
        }
        let remaining = || write.min(deadline.saturating_duration_since(Instant::now()));
        self.check_open(process)?;
        process.writer.send_json(out.header, remaining())?;
        for bytes in out.bulk.chunks(out.chunk) {
            if self.ctx.cancel.load(Ordering::SeqCst) { return Ok(()); }
            self.check_open(process)?;
            if Instant::now() >= deadline { return Err((FailureKind::Timeout, "mesh transfer timed out".into())); }
            process.writer.send_frame(sdk::FrameKind::Bulk, bytes.to_vec(), remaining())?;
        }
        Ok(())
    }

    fn scene_read(
        &mut self,
        process: &mut Process,
        request: &sdk::read::SceneReadRequest,
        raw_len: usize,
    ) -> Result<Vec<u8>, Fail> {
        let error = |code: &str, message: &str, retryable: bool| {
            read_error_json(request.id, sdk::read::SCENE_READ_CONTRACT, code, message, retryable)
        };
        if raw_len > limits::MAX_REQUEST_BYTES {
            return Ok(error(codes::INVALID_REQUEST, "request above 64 KiB", false));
        }
        if let Some(reply) = contract_mismatch(request.id, &request.contract, request.contract_version, sdk::read::SCENE_READ_CONTRACT) {
            return Ok(reply);
        }
        if self.spec.sceneless {
            return Ok(error(codes::NOT_PERMITTED, "This action needs no scene; RayCraft hands none out.", false));
        }
        if !(self.ctx.permitted)() {
            return Ok(error(codes::NOT_PERMITTED, "Reading the scene is turned off for this plugin in RayCraft.", false));
        }

        let (sender, receiver) = mpsc::channel();
        let source = self.ctx.source.clone();
        let job_id = self.job_id.to_string();
        let timeout = self.ctx.limits.scene_read;
        std::thread::spawn(move || {
            let _ = sender.send(source.snapshot(&job_id, Want::Scene, timeout));
        });
        // The source keeps its own deadline; one more second covers a source
        // that does not.
        let deadline = Instant::now() + timeout + Duration::from_secs(1);
        let snapshot = loop {
            match receiver.recv_timeout(Duration::from_millis(10)) {
                Ok(result) => break result,
                Err(RecvTimeoutError::Disconnected) => {
                    break Err(bridge::SourceError::new(codes::INTERNAL, "the scene source stopped", false))
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
            if Instant::now() >= deadline {
                break Err(bridge::SourceError::new(codes::INTERNAL, "RayCraft did not provide the scene in time", true));
            }
            if self.ctx.cancel.load(Ordering::SeqCst) {
                // Unanswered; the cancel follows in the main loop.
                return Ok(error(codes::INTERNAL, "the job was cancelled", false));
            }
            while let Some(frame) = process.next(Duration::ZERO)? {
                match serde_json::from_slice::<sdk::PluginMessage>(&frame.payload) {
                    Ok(sdk::PluginMessage::Progress { done, total, .. }) if frame.kind == sdk::FrameKind::Json => {
                        (self.ctx.on_progress)(done, total)
                    }
                    _ => {
                        return Err((
                            FailureKind::Protocol,
                            format!("{} while a sceneRead was still open (only one open request)", describe(&frame)),
                        ))
                    }
                }
            }
        };
        let snapshot = match snapshot {
            Ok(snapshot) => snapshot,
            Err(failure) => return Ok(error(&failure.code, &failure.message, failure.retryable)),
        };
        let Some(Value::Object(mut scene)) = snapshot.scene else {
            return Ok(error(codes::INTERNAL, "the scene answer has no scene", false));
        };
        let revision = self.ctx.revisions.observe(&snapshot.fingerprint);
        for (key, value) in [
            ("type", json!("sceneReadResult")),
            ("id", json!(request.id)),
            ("contract", json!(sdk::read::SCENE_READ_CONTRACT)),
            ("contractVersion", json!(sdk::read::READ_CONTRACT_VERSION)),
            ("appVersion", json!(env!("CARGO_PKG_VERSION"))),
            ("hostSessionId", json!(bridge::host_session_id())),
            ("sceneRevision", json!(revision)),
        ] {
            scene.insert(key.to_string(), value);
        }
        let scene = Value::Object(scene);
        if let Err(problem) = serde_json::from_value::<sdk::read::SceneReadResult>(scene.clone()) {
            log::warn!("[plugin-job] scene snapshot does not match the contract: {problem}");
            return Ok(error(codes::INTERNAL, "RayCraft's scene snapshot is malformed", false));
        }
        let bytes = serde_json::to_vec(&scene).unwrap_or_default();
        if bytes.len() > limits::MAX_RESULT_HEADER_BYTES {
            return Ok(error(codes::INTERNAL, "the scene is larger than 1 MiB", false));
        }
        for model in scene["models"].as_array().into_iter().flatten() {
            if let Some(id) = model["modelId"].as_str() {
                self.scene_models.insert(id.to_string());
            }
        }
        if self.mesh_offered {
            let models = scene["models"].as_array().into_iter().flatten().filter_map(|m| {
                Some((m["modelId"].as_str()?.to_owned(), (m["geometryRevision"].as_u64()?, m["triangleCount"].as_u64()?)))
            }).collect();
            self.models.insert(revision, models);
        }
        self.served.insert(revision, snapshot.fingerprint);
        Ok(bytes)
    }

    /// Checks `jobDone` like the contract does. Texts are kept as the plugin
    /// sent them; the UI shows them as plain text.
    fn check_job_done(&self, raw: &Value, raw_len: usize, revision: Option<u64>) -> Result<Summary, Fail> {
        let problems: Vec<String> = sdk::read::check_job_done_with(raw, raw_len, self.spec.sceneless)
            .into_iter()
            // Shown as plain text anyway; angle brackets are no reason to drop a result.
            .filter(|problem| !problem.ends_with("looks like HTML"))
            .collect();
        if !problems.is_empty() {
            return Err((FailureKind::Protocol, format!("invalid jobDone: {}", problems.join("; "))));
        }
        if let Some(revision) = revision {
            if !self.served.contains_key(&revision) {
                return Err((
                    FailureKind::Protocol,
                    format!("jobDone names sceneRevision {revision}, which this job never served"),
                ));
            }
        }
        let summary = &raw["summary"];
        let text = |key: &str| summary.get(key).and_then(Value::as_str).unwrap_or("").to_string();
        let code = summary.get("code").and_then(Value::as_str).map(str::to_string);
        let code_known = code.as_deref().is_none_or(|code| {
            codes::READ_ERROR_CODES.contains(&code)
                || [codes::UNSUPPORTED_SCOPE, codes::NO_MODELS, codes::ANALYSIS_FAILED].contains(&code)
                || (self.spec.actions2 && sdk::actions::codes::PLUGIN_CODES.contains(&code))
        });
        let warnings = summary
            .get("warnings")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .map(|warning| Warning {
                        code: warning["code"].as_str().unwrap_or("").to_string(),
                        message: warning["message"].as_str().unwrap_or("").to_string(),
                        model_id: warning.get("modelId").and_then(Value::as_str).map(str::to_string),
                    })
                    .collect()
            })
            .unwrap_or_default();
        Ok(Summary {
            status: text("status"),
            code,
            code_known,
            title: text("title"),
            message: text("message"),
            models_total: summary.get("modelsTotal").and_then(Value::as_u64),
            models_processed: summary.get("modelsProcessed").and_then(Value::as_u64).unwrap_or(0),
            warnings,
            result_id: summary.get("resultId").and_then(Value::as_str).map(str::to_string),
        })
    }

    /// After `jobDone`: has the scene changed since the revision the result
    /// is based on? `None` for revision null or no answer.
    fn stale_check(&self, revision: Option<u64>) -> Option<bool> {
        let served = self.served.get(&revision?)?;
        match self.ctx.source.snapshot(self.job_id, Want::Fingerprint, self.ctx.limits.scene_read) {
            Ok(now) => {
                self.ctx.revisions.observe(&now.fingerprint);
                Some(&now.fingerprint != served)
            }
            Err(error) => {
                log::info!("[plugin-job] stale check skipped: {}", error.message);
                None
            }
        }
    }
}

fn read_error_json(id: u64, contract: &str, code: &str, message: &str, retryable: bool) -> Vec<u8> {
    let error = sdk::read::ReadError::new(id, contract, code, message, retryable);
    serde_json::to_vec(&sdk::HostMessage::ReadError(error)).unwrap_or_default()
}

fn contract_mismatch(id: u64, contract: &str, version: u32, expected: &str) -> Option<Vec<u8>> {
    if contract == expected && version == sdk::read::READ_CONTRACT_VERSION {
        return None;
    }
    let mut error = sdk::read::ReadError::new(
        id,
        expected,
        codes::UNSUPPORTED_CONTRACT_VERSION,
        &format!("RayCraft serves {expected} version 1"),
        false,
    );
    error.supported_versions = Some(vec![sdk::read::READ_CONTRACT_VERSION]);
    serde_json::to_vec(&sdk::HostMessage::ReadError(error)).ok()
}

fn kind_of(message: &sdk::PluginMessage) -> String {
    serde_json::to_value(message)
        .ok()
        .and_then(|value| value.get("type").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_else(|| "?".to_string())
}

fn describe(frame: &sdk::Frame) -> String {
    if frame.kind != sdk::FrameKind::Json {
        return "a bulk frame".to_string();
    }
    serde_json::from_slice::<Value>(&frame.payload)
        .ok()
        .and_then(|value| value.get("type").and_then(Value::as_str).map(|kind| format!("'{kind}'")))
        .unwrap_or_else(|| "an unreadable message".to_string())
}

// ------------------------------------------------------------- tauri ----

struct ActiveJob {
    job_id: String,
    plugin_id: String,
    cancel: Arc<AtomicBool>,
}

static ACTIVE: Mutex<Option<ActiveJob>> = Mutex::new(None);

/// Answer of `plugin_job_start`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobStarted {
    pub job_id: String,
    pub host_session_id: String,
}

/// The running job, if any.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveJobView {
    pub job_id: String,
    pub plugin_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ProgressPayload<'a> {
    job_id: &'a str,
    done: u32,
    total: u32,
}

/// Starts "Mit Plugin analysieren" for an installed plugin. Returns at once;
/// progress and the result arrive as events. Refused (Err) when another job
/// runs or the plugin cannot run a job.
#[tauri::command]
pub fn plugin_job_start<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    plugin_id: String,
) -> Result<JobStarted, String> {
    start_job(app, plugin_id, |_, _| Ok(JobSpec::analyze()))
}

/// Answer of `plugin_actions_menu`.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionsMenuView {
    /// `none` (no `actions` field: v1 plugin), `invalid`
    /// (`actions-manifest-invalid`: no menu, the package stays) or `ok`.
    pub state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub menu: Option<sdk::actions::Menu>,
    /// Why the field is unusable (English, for the detail text).
    pub problems: Vec<String>,
    /// Host features this RayCraft serves (`actions2`, …).
    pub host_features: Vec<&'static str>,
}

/// The checked menu of plugin `manifest` for this host.
pub fn actions_view(manifest: &package::Manifest) -> ActionsMenuView {
    let (state, menu, problems) = match package::actions_menu(manifest, &ACTIONS_HOST_FEATURES) {
        None => ("none", None, Vec::new()),
        Some(Ok(menu)) => ("ok", Some(menu), Vec::new()),
        Some(Err(problems)) => {
            log::warn!("[plugin-job] {}: {}: {}", manifest.id, sdk::actions::codes::ACTIONS_MANIFEST_INVALID, problems.join("; "));
            ("invalid", None, problems)
        }
    };
    ActionsMenuView { state, menu, problems, host_features: ACTIONS_HOST_FEATURES.to_vec() }
}

/// The menu an installed plugin declares (actions contract v2).
#[tauri::command]
pub fn plugin_actions_menu<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    plugin_id: String,
) -> Result<ActionsMenuView, String> {
    let root: PathBuf = plugin_sideload::plugin_root(&app)?;
    let manifest = plugin_sideload::installed_manifest(&root, &plugin_id)
        .ok_or_else(|| format!("plugin '{plugin_id}' is not installed or not readable"))?;
    Ok(actions_view(&manifest))
}

/// What the UI asks for when it starts an action.
#[derive(Debug, Clone, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionStart {
    pub action_id: String,
    #[serde(default)]
    pub options: Value,
    /// `{ "kind": "all" | "plates" | "models" | "none", … }`; absent = the
    /// action's default scope.
    #[serde(default)]
    pub scope: Option<Value>,
    #[serde(default)]
    pub include_hidden: bool,
    #[serde(default)]
    pub locale: Option<String>,
    /// Only after the user's click in this form (contract §5.2).
    #[serde(default)]
    pub attachments: Value,
    #[serde(default)]
    pub scene_revision_at_start: Option<u64>,
}

fn locale_of(locale: Option<&str>) -> &'static str {
    if locale == Some("de") { "de" } else { "en" }
}

fn menu_action(manifest: &package::Manifest, action_id: &str) -> Result<sdk::actions::MenuAction, String> {
    let view = actions_view(manifest);
    let Some(menu) = view.menu else {
        return Err(format!("{}: {}", sdk::actions::codes::ACTIONS_MANIFEST_INVALID, view.problems.join("; ")));
    };
    let action = menu.action(action_id).cloned().ok_or_else(|| format!("{}: '{action_id}'", sdk::actions::codes::UNKNOWN_ACTION))?;
    if let Some(reason) = &action.locked {
        return Err(format!("action '{action_id}' is locked: {reason}"));
    }
    Ok(action)
}

/// The checked scope of an action start.
fn action_scope(action: &sdk::actions::MenuAction, scope: Option<&Value>) -> Result<Value, String> {
    if action.sceneless() {
        return Ok(json!({ "kind": "none" }));
    }
    let scope = scope.cloned().unwrap_or_else(|| json!({ "kind": action.default_scope }));
    let kind = scope.get("kind").and_then(Value::as_str).unwrap_or("");
    if !action.scopes.iter().any(|allowed| allowed == kind) {
        return Err(format!("{}: scope '{kind}' is not allowed for '{}'", codes::INVALID_REQUEST, action.id));
    }
    let ids = |key: &str| -> Result<Vec<Value>, String> {
        let list = scope.get(key).and_then(Value::as_array).ok_or_else(|| format!("scope {kind} needs {key}"))?;
        if list.len() > 10_000 || list.iter().any(|id| id.as_str().is_none_or(|id| id.is_empty() || id.len() > 200)) {
            return Err(format!("scope {key} must be at most 10000 plain ids"));
        }
        Ok(list.clone())
    };
    Ok(match kind {
        "plates" => json!({ "kind": "plates", "plateIds": ids("plateIds")? }),
        "models" => json!({ "kind": "models", "modelIds": ids("modelIds")? }),
        _ => json!({ "kind": "all" }),
    })
}

/// The [`JobSpec`] of an action start, checked like the contract says.
pub fn action_spec(manifest: &package::Manifest, start: &ActionStart) -> Result<JobSpec, String> {
    let action = menu_action(manifest, &start.action_id)?;
    let options = sdk::actions::check_options(&action, &start.options)
        .map_err(|problems| format!("{}: {}", sdk::actions::codes::INVALID_OPTIONS, problems.join("; ")))?;
    sdk::actions::check_attachments(&action, &start.attachments)
        .map_err(|problem| format!("{}: {problem}", sdk::actions::codes::INVALID_ATTACHMENT))?;
    let scope = action_scope(&action, start.scope.as_ref())?;
    let attachments = start.attachments.as_array().cloned().unwrap_or_default();
    Ok(JobSpec {
        kind: sdk::actions::JOB_KIND_ACTION.to_string(),
        params: sdk::actions::action_params(
            &action.id,
            options,
            scope,
            start.include_hidden && !action.sceneless(),
            start.scene_revision_at_start,
            bridge::host_session_id(),
            locale_of(start.locale.as_deref()),
            attachments,
        ),
        actions2: true,
        sceneless: action.sceneless(),
        timeout: Some(Duration::from_secs(action.timeout_s)),
        on_block: Box::new(|_| {}),
    })
}

/// The [`JobSpec`] of a `choices` job for option `option_id` (`plugin.list`).
pub fn choices_spec(manifest: &package::Manifest, action_id: &str, option_id: &str, locale: Option<&str>) -> Result<JobSpec, String> {
    let action = menu_action(manifest, action_id)?;
    let option = action
        .options
        .iter()
        .find(|option| option["id"] == option_id && option["source"] == "plugin.list")
        .ok_or_else(|| format!("{}: option '{option_id}' is no plugin.list choice", codes::INVALID_REQUEST))?;
    Ok(JobSpec {
        kind: sdk::actions::JOB_KIND_CHOICES.to_string(),
        params: json!({
            "scope": { "kind": "none" },
            "action": action.id,
            "option": option_id,
            "listId": option["listId"],
            "locale": locale_of(locale),
        }),
        actions2: true,
        sceneless: true,
        timeout: Some(sdk::actions::limits::CHOICES_TIMEOUT),
        on_block: Box::new(|_| {}),
    })
}

/// Starts one action of a plugin's menu (actions contract v2). Refused (Err)
/// before any process starts when the menu, the options, the attachments or
/// the scope do not check out. Blocks arrive as [`JOB_BLOCK_EVENT`].
#[tauri::command]
pub fn plugin_action_start<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    plugin_id: String,
    start: ActionStart,
) -> Result<JobStarted, String> {
    start_job(app, plugin_id, move |manifest, _| action_spec(manifest, &start))
}

/// Starts a short `choices` job that lists the entries of a `plugin.list`
/// option (15 s). The UI keeps the list per action until the next run of an
/// `input`/`history` action or "Refresh" (contract §3.1).
#[tauri::command]
pub fn plugin_choices_start<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    plugin_id: String,
    action_id: String,
    option_id: String,
    locale: Option<String>,
) -> Result<JobStarted, String> {
    start_job(app, plugin_id, move |manifest, _| choices_spec(manifest, &action_id, &option_id, locale.as_deref()))
}

/// Shared start of every job: checks, the one-job lock, the thread.
fn start_job<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    plugin_id: String,
    spec_for: impl FnOnce(&package::Manifest, &str) -> Result<JobSpec, String>,
) -> Result<JobStarted, String> {
    let root: PathBuf = plugin_sideload::plugin_root(&app)?;
    let manifest = plugin_sideload::installed_manifest(&root, &plugin_id)
        .ok_or_else(|| format!("plugin '{plugin_id}' is not installed or not readable"))?;
    if let Some(reason) = job_block(&manifest) {
        return Err(format!("plugin '{plugin_id}' cannot run a job: {reason}"));
    }
    let mut spec = spec_for(&manifest, &plugin_id)?;
    let job_id = new_job_id();
    let cancel = Arc::new(AtomicBool::new(false));
    {
        let mut active = ACTIVE.lock().map_err(|_| "job lock poisoned".to_string())?;
        if let Some(running) = active.as_ref() {
            return Err(format!("a job of '{}' is already running", running.plugin_id));
        }
        *active = Some(ActiveJob {
            job_id: job_id.clone(),
            plugin_id: plugin_id.clone(),
            cancel: cancel.clone(),
        });
    }
    let started = JobStarted {
        job_id: job_id.clone(),
        host_session_id: bridge::host_session_id().to_string(),
    };
    std::thread::spawn(move || {
        use tauri::Emitter as _;
        let mesh_root = root.clone();
        let mesh_id = plugin_id.clone();
        let permission_root = root.clone();
        let permission_id = plugin_id.clone();
        let progress_app = app.clone();
        let progress_job = job_id.clone();
        let block_app = app.clone();
        spec.on_block = Box::new(move |event| {
            let _ = block_app.emit(JOB_BLOCK_EVENT, &event);
        });
        let ctx = JobContext {
            source: Arc::new(bridge::AppSceneSource { app: app.clone() }),
            revisions: app_revisions(),
            mesh_permitted: Box::new(move || plugin_sideload::permission_for(&mesh_root, &mesh_id, "meshRead").granted),
            permitted: Box::new(move || plugin_sideload::read_permitted(&permission_root, &permission_id)),
            cancel,
            on_progress: Box::new(move |done, total| {
                let _ = progress_app.emit(
                    JOB_PROGRESS_EVENT,
                    ProgressPayload {
                        job_id: &progress_job,
                        done,
                        total,
                    },
                );
            }),
            limits: Limits::default(),
        };
        let result = run_job_spec(&root, &plugin_id, &manifest, &job_id, &ctx, &spec);
        if let Some(failure) = &result.failure {
            log::warn!("[plugin-job] {plugin_id}: {:?}: {}", failure.kind, failure.message);
        }
        if let Ok(mut active) = ACTIVE.lock() {
            *active = None;
        }
        let _ = app.emit(JOB_RESULT_EVENT, &result);
    });
    Ok(started)
}

/// The app-wide revision counter, shared by all jobs of this program start.
fn app_revisions() -> Arc<Revisions> {
    static SHARED: std::sync::LazyLock<Arc<Revisions>> = std::sync::LazyLock::new(|| Arc::new(Revisions::new()));
    SHARED.clone()
}

/// Asks the running job `job_id` to stop: `jobCancel`, 2 s, then the process
/// and its children are ended. `false` when no such job runs.
#[tauri::command]
pub fn plugin_job_cancel(job_id: String) -> bool {
    let Ok(active) = ACTIVE.lock() else {
        return false;
    };
    match active.as_ref() {
        Some(running) if running.job_id == job_id => {
            running.cancel.store(true, Ordering::SeqCst);
            true
        }
        _ => false,
    }
}

/// The running job, so a reloaded UI can show it.
#[tauri::command]
pub fn plugin_job_active() -> Option<ActiveJobView> {
    ACTIVE.lock().ok()?.as_ref().map(|running| ActiveJobView {
        job_id: running.job_id.clone(),
        plugin_id: running.plugin_id.clone(),
    })
}

/// Cancels a running job on app exit; its thread ends the process.
pub fn cancel_all() {
    if let Ok(active) = ACTIVE.lock() {
        if let Some(running) = active.as_ref() {
            running.cancel.store(true, Ordering::SeqCst);
        }
    }
}

#[cfg(test)]
mod tests;
